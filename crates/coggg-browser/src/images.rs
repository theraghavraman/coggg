//! Image loading for `<img>` and background images: URL resolution,
//! fetching with the page's fetch and redirect policy, decoding (PNG, JPEG,
//! GIF, WebP, AVIF and SVG) and the limits that keep a page from
//! exhausting memory or time. The result is an engine
//! [`ImageSet`](coggg_engine::image::ImageSet); sizing and painting are the
//! engine's job.

use crate::net::{Fetcher, NavError};
use crate::referrer::Policy;
use crate::Page;
use coggg_engine::image::{AnimFrame, ImageEntry, ImageFormat, ImageSet, ImageStatus, RgbaImage};
use coggg_engine::NodeId;
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use url::Url;

/// Limits on image work.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageLimits {
    /// Encoded bytes read for one image.
    pub max_bytes: u64,
    /// Largest width or height accepted, checked from the header before
    /// decoding.
    pub max_dimension: u32,
    /// Largest width × height of one image.
    pub max_pixels: u64,
    /// Most `<img>` elements loaded per page; the rest fail with a reason.
    pub max_images: usize,
    /// Total encoded bytes per page.
    pub max_total_bytes: u64,
    /// Total decoded pixels per page.
    pub max_total_pixels: u64,
}

impl Default for ImageLimits {
    fn default() -> Self {
        ImageLimits {
            max_bytes: 10 * 1024 * 1024,
            max_dimension: 8192,
            max_pixels: 16_777_216,
            max_images: 1000,
            max_total_bytes: 40 * 1024 * 1024,
            max_total_pixels: 100_000_000,
        }
    }
}

/// One image to load.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageRequest {
    pub node: NodeId,
    pub url: Url,
    /// Its own word on what the server may know of the page.
    pub policy: Option<Policy>,
}

/// Whether what the page shows somewhere depends on the window (`srcset`).
pub fn has_choices(page: &Page) -> bool {
    let doc = &page.styled.doc;
    let loose = doc.loose_images.iter().copied();
    let mut all = doc.find_shown("img").into_iter().chain(loose);
    all.any(|n| coggg_engine::choice::has_choices(doc, n))
}

/// Find the page's `<img>` elements and the posters of its films, resolve
/// their `src` against the page's
/// base URL (honouring `<base href>`) and build the initial image set:
/// `Pending` for each image to load, `Failed` for those that can't be.
pub fn plan_images(page: &Page) -> (ImageSet, Vec<ImageRequest>) {
    let doc = &page.styled.doc;
    let mut set = ImageSet::default();
    let mut requests = Vec::new();
    // Those a script holds without showing them count too.
    let loose = doc.loose_images.iter().copied();
    let index = doc.index();
    let images = index.live.iter().copied().chain(loose);
    let poster = |n: NodeId| {
        let e = doc.element(n).filter(|e| e.tag == "video");
        e.is_some_and(|e| e.attr("poster").is_some_and(|p| !p.trim().is_empty()))
    };
    for node in images.filter(|&n| doc.tag(n) == Some("img") || poster(n)) {
        if set.get(node).is_some() {
            continue;
        }
        let src = if poster(node) {
            let e = doc.element(node);
            e.and_then(|e| e.attr("poster"))
                .unwrap_or("")
                .trim()
                .to_string()
        } else {
            let now = page.images.get(node).map(|e| e.src.as_str());
            let c = coggg_engine::choice::choose(doc, node, &page.view, now);
            if let Some(d) = c.as_ref().map(|c| c.density).filter(|d| *d != 1.0) {
                set.density.insert(node, d);
            }
            c.map_or(String::new(), |c| c.src)
        };
        if src.is_empty() {
            set.insert(
                node,
                ImageEntry {
                    src,
                    url: None,
                    status: ImageStatus::Failed("the img element has no src or srcset".into()),
                },
            );
            continue;
        }
        let (url, status) = match resolve_src(page, &src) {
            Ok(u) => (Some(u), ImageStatus::Pending),
            Err(why) => (None, ImageStatus::Failed(why)),
        };
        if let Some(u) = &url {
            requests.push(ImageRequest {
                node,
                url: u.clone(),
                policy: doc
                    .element(node)
                    .and_then(|e| e.attr("referrerpolicy"))
                    .and_then(Policy::named),
            });
        }
        set.insert(
            node,
            ImageEntry {
                src,
                url: url.map(|u| u.to_string()),
                status,
            },
        );
    }
    // Background images and masks: resolved against the style sheet they came from
    // (or the page), one request per address. At the page's own width: at any
    // other, each change by a script would be styled twice, and as a whole.
    let styles = page.styled.styles_now();
    for &node in &index.live {
        let Some(bg) = styles
            .get(node)
            .and_then(|s| s.background_image.as_ref().or(s.background_mask()).cloned())
        else {
            continue;
        };
        let resolved = if bg
            .url
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("data:")
        {
            resolve_src(page, &bg.url)
        } else {
            let base = bg
                .base
                .as_deref()
                .and_then(|b| Url::parse(b).ok())
                .unwrap_or_else(|| page.base_url());
            base.join(bg.url.trim())
                .map_err(|e| format!("\"{}\" is not a valid URL ({e})", bg.url))
                .and_then(|u| match u.scheme() {
                    "http" | "https" | "blob" | "file" | "coggg" | crate::extensions::SCHEME => {
                        Ok(u)
                    }
                    s => Err(format!("images from \"{s}:\" addresses are not supported")),
                })
        };
        let (url, status) = match resolved {
            Ok(u) => (Some(u), ImageStatus::Pending),
            Err(why) => (None, ImageStatus::Failed(why)),
        };
        if let Some(u) = &url {
            if !requests.iter().any(|r| r.url == *u) {
                requests.push(ImageRequest {
                    node,
                    url: u.clone(),
                    policy: None,
                });
            }
        }
        set.backgrounds.insert(
            node,
            ImageEntry {
                src: bg.url.clone(),
                url: url.map(|u| u.to_string()),
                status,
            },
        );
    }
    // Inline <svg> elements are drawn right away: nothing to fetch.
    crate::inline_svg::add_inline_svgs(doc, &styles, page.view.ratio, &page.images, &mut set);
    (set, requests)
}

/// Resolve an image `src` against the page's base URL.
pub fn resolve_src(page: &Page, src: &str) -> Result<Url, String> {
    if src.trim_start().to_ascii_lowercase().starts_with("data:") {
        if src.len() > crate::net::MAX_DATA_URL_BYTES {
            return Err("the data: URL is longer than CoGgg accepts".into());
        }
        return Url::parse(src.trim()).map_err(|e| format!("the data: URL is not valid ({e})"));
    }
    let url = page
        .base_url()
        .join(src.trim())
        .map_err(|e| format!("the src \"{src}\" is not a valid URL ({e})"))?;
    match url.scheme() {
        "http" | "https" | "blob" | "file" | "coggg" | crate::extensions::SCHEME => Ok(url),
        s => Err(format!("images from \"{s}:\" addresses are not supported")),
    }
}

fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(ImageFormat::Jpeg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(ImageFormat::Gif)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(ImageFormat::WebP)
    } else if crate::avif::is_avif(bytes) {
        Some(ImageFormat::Avif)
    } else if looks_like_svg(bytes) {
        Some(ImageFormat::Svg)
    } else {
        None
    }
}

/// SVG is text: an `<svg` element near the start, after any XML
/// declaration, comments or doctype.
fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(4096)];
    let Ok(text) =
        std::str::from_utf8(head).or_else(|e| std::str::from_utf8(&head[..e.valid_up_to()]))
    else {
        return false;
    };
    let t = text.trim_start_matches('\u{feff}').trim_start();
    (t.starts_with('<') || t.starts_with("<?xml")) && t.contains("<svg")
}

fn check_dims(w: u32, h: u32, limits: &ImageLimits) -> Result<(), String> {
    if w == 0 || h == 0 {
        return Err("the image has zero width or height".into());
    }
    if w > limits.max_dimension || h > limits.max_dimension {
        return Err(format!(
            "the image is {w}×{h} px; CoGgg decodes images up to {} px on a side",
            limits.max_dimension
        ));
    }
    if w as u64 * h as u64 > limits.max_pixels {
        return Err(format!(
            "the image has {} pixels; CoGgg decodes up to {} pixels per image",
            w as u64 * h as u64,
            limits.max_pixels
        ));
    }
    Ok(())
}

/// Decode PNG or JPEG bytes into RGBA, checking dimensions from the header
/// before allocating pixel memory.
pub fn decode(bytes: &[u8], limits: &ImageLimits) -> Result<RgbaImage, String> {
    match sniff(bytes) {
        Some(ImageFormat::Png) => decode_png(bytes, limits),
        Some(ImageFormat::Jpeg) => decode_jpeg(bytes, limits),
        Some(ImageFormat::Gif) => decode_gif(bytes, limits),
        Some(ImageFormat::WebP) => decode_webp(bytes, limits),
        Some(ImageFormat::Svg) => decode_svg(bytes, limits, SVG_DENSITY),
        Some(ImageFormat::Avif) => {
            let s = crate::avif::decode(bytes, limits, &|w, h| check_dims(w, h, limits))?;
            let frame = AnimFrame {
                pixels: s.rgba,
                delay_ms: 0,
            };
            let format = ImageFormat::Avif;
            finish_animation(s.width, s.height, vec![frame], format, bytes.len())
        }
        Some(ImageFormat::Canvas) | None => Err(
            "the data is not an image CoGgg can decode (PNG, JPEG, GIF, WebP, AVIF or SVG)".into(),
        ),
    }
}

fn png_error(e: png::DecodingError) -> String {
    match e {
        png::DecodingError::IoError(_) => {
            "the PNG file ends before its image data is complete".into()
        }
        png::DecodingError::Format(_) => {
            "the file starts like a PNG, but its data is damaged and can't be decoded".into()
        }
        png::DecodingError::LimitsExceeded => {
            "the PNG needs more memory to decode than CoGgg allows for one image".into()
        }
        other => format!("the PNG could not be decoded ({other})"),
    }
}

fn jpeg_error(e: jpeg_decoder::Error) -> String {
    match e {
        jpeg_decoder::Error::Format(_) => {
            "the file starts like a JPEG, but its data is damaged and can't be decoded".into()
        }
        jpeg_decoder::Error::Unsupported(f) => {
            format!("this kind of JPEG is not supported ({f:?})")
        }
        jpeg_decoder::Error::Io(_) => "the JPEG file ends before its image data is complete".into(),
        other => format!("the JPEG could not be decoded ({other})"),
    }
}

/// Width and height from a PNG's IHDR chunk, read before the decoder runs
/// so oversized images are refused without reading further.
fn png_header_dims(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    Some((w, h))
}

fn decode_png(bytes: &[u8], limits: &ImageLimits) -> Result<RgbaImage, String> {
    if let Some((w, h)) = png_header_dims(bytes) {
        check_dims(w, h, limits)?;
    }
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: (limits.max_pixels as usize).saturating_mul(8),
        },
    );
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(png_error)?;
    let (w, h) = (reader.info().width, reader.info().height);
    check_dims(w, h, limits)?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut buf).map_err(png_error)?;
    let n = (w * h) as usize;
    let data = &buf[..frame.buffer_size()];
    let mut pixels = Vec::with_capacity(n * 4);
    match frame.color_type {
        png::ColorType::Rgba => pixels.extend_from_slice(&data[..n * 4]),
        png::ColorType::Rgb => {
            for px in data.as_chunks::<3>().0.iter().take(n) {
                pixels.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for px in data.as_chunks::<2>().0.iter().take(n) {
                pixels.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
        }
        png::ColorType::Grayscale => {
            for &g in data.iter().take(n) {
                pixels.extend_from_slice(&[g, g, g, 255]);
            }
        }
        png::ColorType::Indexed => return Err("the PNG palette could not be expanded".into()),
    }
    if pixels.len() != n * 4 {
        return Err("the PNG ended before all pixels were read".into());
    }
    let has_alpha = pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 255);
    Ok(RgbaImage {
        width: w,
        height: h,
        pixels,
        format: ImageFormat::Png,
        encoded_bytes: bytes.len(),
        has_alpha,
        density: 1,
        frames: Vec::new(),
        live: None,
    })
}

fn decode_jpeg(bytes: &[u8], limits: &ImageLimits) -> Result<RgbaImage, String> {
    let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(bytes));
    decoder.set_max_decoding_buffer_size((limits.max_pixels as usize).saturating_mul(4));
    decoder.read_info().map_err(jpeg_error)?;
    let info = decoder.info().ok_or("the JPEG has no frame header")?;
    let (w, h) = (info.width as u32, info.height as u32);
    check_dims(w, h, limits)?;
    let data = decoder.decode().map_err(jpeg_error)?;
    let n = (w * h) as usize;
    let mut pixels = Vec::with_capacity(n * 4);
    match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => {
            for px in data.as_chunks::<3>().0.iter().take(n) {
                pixels.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        jpeg_decoder::PixelFormat::L8 => {
            for &g in data.iter().take(n) {
                pixels.extend_from_slice(&[g, g, g, 255]);
            }
        }
        jpeg_decoder::PixelFormat::L16 => {
            for px in data.as_chunks::<2>().0.iter().take(n) {
                pixels.extend_from_slice(&[px[0], px[0], px[0], 255]);
            }
        }
        jpeg_decoder::PixelFormat::CMYK32 => {
            for px in data.as_chunks::<4>().0.iter().take(n) {
                let k = px[3] as u32;
                let conv = |c: u8| ((c as u32 * k) / 255) as u8;
                pixels.extend_from_slice(&[conv(px[0]), conv(px[1]), conv(px[2]), 255]);
            }
        }
    }
    if pixels.len() != n * 4 {
        return Err("the JPEG ended before all pixels were read".into());
    }
    Ok(RgbaImage {
        width: w,
        height: h,
        pixels,
        format: ImageFormat::Jpeg,
        encoded_bytes: bytes.len(),
        has_alpha: false,
        density: 1,
        frames: Vec::new(),
        live: None,
    })
}

/// How many images load at the same time.
pub const PARALLEL_IMAGES: usize = 16;

/// What a page's images have used of its budget so far.
#[derive(Default)]
struct Used {
    bytes: u64,
    pixels: u64,
    count: usize,
}

/// Loads a page's images, up to [`PARALLEL_IMAGES`] at a time, within the
/// page budget, and shares the result between `<img>` elements with the
/// same URL.
pub struct ImageLoader {
    fetcher: Fetcher,
    limits: ImageLimits,
    used: Mutex<Used>,
    cache: Vec<(Url, ImageStatus)>,
    opts: crate::FetchOptions,
    policies: HashMap<Url, Policy>,
}

impl ImageLoader {
    pub fn new(fetcher: Fetcher, limits: ImageLimits) -> ImageLoader {
        ImageLoader {
            fetcher,
            limits,
            used: Mutex::default(),
            cache: Vec::new(),
            opts: Default::default(),
            policies: Default::default(),
        }
    }

    /// Load images for the page at `first_party` (third-party cookies are
    /// blocked); `reload` revalidates cached images.
    pub fn for_page(mut self, first_party: &Url, reload: bool) -> ImageLoader {
        self.opts = crate::FetchOptions {
            first_party: Some(first_party.clone()),
            reload,
            ..Default::default()
        };
        self
    }

    /// What single pictures have to say about [`crate::referrer`]s.
    pub fn with_policies(mut self, jobs: &[ImageRequest]) -> ImageLoader {
        let own = jobs.iter().filter_map(|j| Some((j.url.clone(), j.policy?)));
        self.policies = own.collect();
        self
    }

    /// Fetch and decode one image. Never panics; failures are statuses.
    pub fn load(&mut self, url: &Url) -> ImageStatus {
        if let Some((_, s)) = self.cache.iter().find(|(u, _)| u == url) {
            return s.clone();
        }
        let status = self.load_guarded(url);
        self.cache.push((url.clone(), status.clone()));
        status
    }

    /// Load `urls`, starting them in order and several at once, and hand
    /// each result to `done` on this thread as it arrives (so a slow server
    /// holds up only its own images). Each address is loaded once.
    /// `wanted` is asked before each load; once it says no, the rest are
    /// left alone.
    pub fn load_all(
        &mut self,
        urls: &[Url],
        wanted: &(dyn Fn() -> bool + Sync),
        done: &mut dyn FnMut(&Url, ImageStatus),
    ) {
        let mut todo: Vec<&Url> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        for u in urls {
            if !seen.insert(u.as_str()) {
                continue;
            }
            match self.cache.iter().find(|(c, _)| c == u) {
                Some((_, s)) => done(u, s.clone()),
                None => todo.push(u),
            }
        }
        let next = AtomicUsize::new(0);
        let (tx, rx) = std::sync::mpsc::channel::<(usize, ImageStatus)>();
        let mut finished = Vec::new();
        std::thread::scope(|s| {
            for _ in 0..PARALLEL_IMAGES.min(todo.len()) {
                let tx = tx.clone();
                let (this, todo, next) = (&*self, &todo, &next);
                s.spawn(move || loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= todo.len() || !wanted() {
                        break;
                    }
                    if tx.send((i, this.load_guarded(todo[i]))).is_err() {
                        break;
                    }
                });
            }
            drop(tx);
            for (i, status) in rx {
                done(todo[i], status.clone());
                finished.push((todo[i].clone(), status));
            }
        });
        self.cache.append(&mut finished);
    }

    /// A damaged or hostile image must not take the page down: a bug in a
    /// decoder becomes a failed image.
    fn load_guarded(&self, url: &Url) -> ImageStatus {
        match crate::crash::guard("decoding an image", Some(url), || self.load_uncached(url)) {
            Ok(s) => s,
            Err(c) => ImageStatus::Failed(format!(
                "CoGgg hit a bug decoding this image ({})",
                c.detail
            )),
        }
    }

    fn used(&self) -> std::sync::MutexGuard<'_, Used> {
        self.used.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn load_uncached(&self, url: &Url) -> ImageStatus {
        let remaining = {
            let mut used = self.used();
            if used.count >= self.limits.max_images {
                return ImageStatus::Failed(format!(
                    "the page has more than {} images; the rest are not loaded",
                    self.limits.max_images
                ));
            }
            used.count += 1;
            self.limits.max_total_bytes.saturating_sub(used.bytes)
        };
        let over = || ImageStatus::Failed("the page's image download budget is used up".into());
        if remaining == 0 {
            return over();
        }
        let limit = self.limits.max_bytes.min(remaining);
        let opts = crate::FetchOptions {
            policy: self.policies.get(url).copied(),
            ..self.opts.clone()
        };
        let fetched = match self.fetcher.fetch_bytes_with(url, limit, &opts) {
            Ok(f) => f,
            Err(NavError::TooLarge) => {
                return ImageStatus::Failed(format!(
                    "the file is larger than {} KB, the most CoGgg reads for {}",
                    limit / 1024,
                    if limit < self.limits.max_bytes {
                        "this page's remaining image budget"
                    } else {
                        "one image"
                    }
                ))
            }
            Err(e) => return ImageStatus::Failed(format!("the file could not be fetched: {e}")),
        };
        {
            // Others may have finished meanwhile: check the total again.
            let mut used = self.used();
            used.bytes += fetched.bytes.len() as u64;
            if used.bytes > self.limits.max_total_bytes {
                return over();
            }
        }
        if fetched.status >= 400 {
            return ImageStatus::Failed(format!("the server answered HTTP {}", fetched.status));
        }
        match decode(&fetched.bytes, &self.limits) {
            Ok(img) => {
                let px = img.width as u64 * img.height as u64;
                let mut used = self.used();
                if used.pixels + px > self.limits.max_total_pixels {
                    return ImageStatus::Failed(
                        "the page's decoded-image budget is used up".into(),
                    );
                }
                used.pixels += px;
                ImageStatus::Loaded(Arc::new(img))
            }
            Err(why) => ImageStatus::Failed(why),
        }
    }
}

/// Load every planned image and wait for all of them (headless use and
/// tests).
pub fn load_images_sync(fetcher: &Fetcher, page: &mut Page) {
    let mut loader =
        ImageLoader::new(fetcher.clone(), ImageLimits::default()).for_page(&page.url, false);
    let urls: Vec<Url> = std::mem::take(&mut page.image_requests)
        .into_iter()
        .map(|r| r.url)
        .collect();
    loader.load_all(&urls, &|| true, &mut |url, status| {
        page.set_image_status(url, status)
    });
}

/// Most frames kept from an animation, and the most decoded pixels across
/// all of them (frame count × canvas size).
pub const MAX_FRAMES: usize = 400;
pub const MAX_ANIMATION_PIXELS: u64 = 40_000_000;

fn finish_animation(
    width: u32,
    height: u32,
    mut frames: Vec<AnimFrame>,
    format: ImageFormat,
    encoded: usize,
) -> Result<RgbaImage, String> {
    if frames.is_empty() {
        return Err(format!("the {} has no frames", format.name()));
    }
    let first = frames[0].pixels.clone();
    if frames.len() == 1 {
        frames.clear();
    }
    let has_alpha = first.as_chunks::<4>().0.iter().any(|p| p[3] != 255)
        || frames
            .iter()
            .any(|f| f.pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 255));
    Ok(RgbaImage {
        width,
        height,
        pixels: first,
        format,
        encoded_bytes: encoded,
        has_alpha,
        density: 1,
        frames,
        live: None,
    })
}

fn decode_gif(bytes: &[u8], limits: &ImageLimits) -> Result<RgbaImage, String> {
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut dec = opts
        .read_info(Cursor::new(bytes))
        .map_err(|e| format!("the GIF could not be decoded ({e})"))?;
    let (w, h) = (dec.width() as u32, dec.height() as u32);
    check_dims(w, h, limits)?;
    let canvas_px = w as u64 * h as u64;
    let mut canvas = vec![0u8; (canvas_px * 4) as usize];
    let mut frames: Vec<AnimFrame> = Vec::new();
    loop {
        let frame = match dec.read_next_frame() {
            Ok(Some(f)) => f,
            Ok(None) => break,
            // A damaged tail: keep the frames that decoded.
            Err(_) if !frames.is_empty() => break,
            Err(e) => return Err(format!("the GIF could not be decoded ({e})")),
        };
        if frames.len() >= MAX_FRAMES
            || (frames.len() as u64 + 1) * canvas_px > MAX_ANIMATION_PIXELS
        {
            break;
        }
        let previous = (frame.dispose == gif::DisposalMethod::Previous).then(|| canvas.clone());
        let (fx, fy) = (frame.left as u32, frame.top as u32);
        let (fw, fh) = (frame.width as u32, frame.height as u32);
        for row in 0..fh {
            let y = fy + row;
            if y >= h {
                break;
            }
            for col in 0..fw {
                let x = fx + col;
                if x >= w {
                    break;
                }
                let si = ((row * fw + col) * 4) as usize;
                if si + 3 >= frame.buffer.len() || frame.buffer[si + 3] == 0 {
                    continue;
                }
                let di = ((y * w + x) * 4) as usize;
                canvas[di..di + 4].copy_from_slice(&frame.buffer[si..si + 4]);
            }
        }
        frames.push(AnimFrame {
            pixels: canvas.clone(),
            delay_ms: frame.delay as u32 * 10,
        });
        match frame.dispose {
            gif::DisposalMethod::Background => {
                for row in fy..(fy + fh).min(h) {
                    for col in fx..(fx + fw).min(w) {
                        let di = ((row * w + col) * 4) as usize;
                        canvas[di..di + 4].fill(0);
                    }
                }
            }
            gif::DisposalMethod::Previous => {
                if let Some(p) = previous {
                    canvas = p;
                }
            }
            _ => {}
        }
    }
    finish_animation(w, h, frames, ImageFormat::Gif, bytes.len())
}

fn decode_webp(bytes: &[u8], limits: &ImageLimits) -> Result<RgbaImage, String> {
    let err = |e: image_webp::DecodingError| format!("the WebP could not be decoded ({e})");
    let mut dec = image_webp::WebPDecoder::new(Cursor::new(bytes)).map_err(err)?;
    let (w, h) = dec.dimensions();
    check_dims(w, h, limits)?;
    let alpha = dec.has_alpha();
    let size = dec
        .output_buffer_size()
        .ok_or("the WebP is too large to decode")?;
    let mut buf = vec![0u8; size];
    let to_rgba = |buf: &[u8]| -> Vec<u8> {
        if alpha {
            buf.to_vec()
        } else {
            let mut out = Vec::with_capacity(buf.len() / 3 * 4);
            for px in buf.as_chunks::<3>().0 {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            out
        }
    };
    let canvas_px = w as u64 * h as u64;
    let mut frames = Vec::new();
    if dec.is_animated() {
        let n = dec.num_frames() as usize;
        for _ in 0..n {
            if frames.len() >= MAX_FRAMES
                || (frames.len() as u64 + 1) * canvas_px > MAX_ANIMATION_PIXELS
            {
                break;
            }
            match dec.read_frame(&mut buf) {
                Ok(delay) => frames.push(AnimFrame {
                    pixels: to_rgba(&buf),
                    delay_ms: delay,
                }),
                Err(_) if !frames.is_empty() => break,
                Err(e) => return Err(err(e)),
            }
        }
    } else {
        dec.read_image(&mut buf).map_err(err)?;
        frames.push(AnimFrame {
            pixels: to_rgba(&buf),
            delay_ms: 0,
        });
    }
    finish_animation(w, h, frames, ImageFormat::WebP, bytes.len())
}

/// Vector images are drawn at this many pixels per CSS pixel.
pub const SVG_DENSITY: u32 = 2;

/// Rasterize an SVG with `resvg`. Scripts, external files and embedded
/// raster images are never loaded.
pub(crate) fn decode_svg(
    bytes: &[u8],
    limits: &ImageLimits,
    density: u32,
) -> Result<RgbaImage, String> {
    use resvg::{tiny_skia, usvg};
    let mut opt = usvg::Options::default();
    // By default usvg opens files named by <image href>: never here.
    opt.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let mut tree = usvg::Tree::from_data(bytes, &opt)
        .map_err(|e| format!("the SVG could not be read ({e})"))?;
    // Its text is written as shapes first: the renderer has no fonts.
    if bytes.windows(5).any(|w| w == b"<text") {
        let size = (tree.size().width(), tree.size().height());
        let text = String::from_utf8_lossy(bytes);
        let more = crate::inline_svg::with_letters(&text, size);
        if let Some(t) = more.and_then(|t| usvg::Tree::from_str(&t, &opt).ok()) {
            tree = t;
        }
    }
    let size = tree.size();
    let (cw, ch) = (size.width().ceil(), size.height().ceil());
    if !(cw >= 1.0 && ch >= 1.0) {
        return Err("the SVG has zero width or height".into());
    }
    let (cw, ch) = (cw as u32, ch as u32);
    check_dims(cw, ch, limits)?;
    // At 1× when more doesn't fit the limits.
    let density = if check_dims(cw * density, ch * density, limits).is_ok() {
        density
    } else {
        1
    };
    let (pw, ph) = (cw * density, ch * density);
    let mut pixmap = tiny_skia::Pixmap::new(pw, ph).ok_or("the SVG is too large to draw")?;
    let transform =
        tiny_skia::Transform::from_scale(pw as f32 / size.width(), ph as f32 / size.height());
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    // tiny-skia keeps premultiplied alpha; the engine wants straight alpha.
    let mut pixels = pixmap.take();
    for px in pixels.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a != 0 && a != 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    let mut img = RgbaImage::still(pw, ph, pixels, ImageFormat::Svg);
    img.encoded_bytes = bytes.len();
    img.density = density;
    Ok(img)
}
