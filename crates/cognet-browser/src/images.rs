//! Image loading for `<img>`: URL resolution, fetching with the page's
//! fetch and redirect policy, decoding (PNG via `png`, JPEG via
//! `jpeg-decoder`, nothing else) and the limits that keep a page from
//! exhausting memory or time. The result is an engine
//! [`ImageSet`](cognet_engine::image::ImageSet); sizing and painting are the
//! engine's job.

use crate::net::{Fetcher, NavError};
use crate::Page;
use cognet_engine::image::{ImageEntry, ImageFormat, ImageSet, ImageStatus, RgbaImage};
use cognet_engine::NodeId;
use std::io::Cursor;
use std::sync::Arc;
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
            max_images: 100,
            max_total_bytes: 40 * 1024 * 1024,
            max_total_pixels: 50_000_000,
        }
    }
}

/// One image to load.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageRequest {
    pub node: NodeId,
    pub url: Url,
}

/// Find the page's `<img>` elements, resolve their `src` against the page's
/// base URL (honouring `<base href>`) and build the initial image set:
/// `Pending` for each image to load, `Failed` for those that can't be.
pub fn plan_images(page: &Page) -> (ImageSet, Vec<ImageRequest>) {
    let doc = &page.styled.doc;
    let mut set = ImageSet::default();
    let mut requests = Vec::new();
    for node in doc.find_all("img") {
        let src = doc
            .element(node)
            .and_then(|e| e.attr("src"))
            .unwrap_or("")
            .trim()
            .to_string();
        if src.is_empty() {
            set.insert(
                node,
                ImageEntry {
                    src,
                    url: None,
                    status: ImageStatus::Failed("the img element has no src attribute".into()),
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
    // Background images: resolved against the style sheet they came from
    // (or the page), one request per address.
    let styles = page
        .styled
        .styles_at(cognet_engine::style::DEFAULT_VIEWPORT_WIDTH);
    for node in doc.descendants(doc.root()) {
        let Some(bg) = styles.get(node).and_then(|s| s.background_image.clone()) else {
            continue;
        };
        let resolved = if bg
            .url
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("data:")
        {
            Err("data: URLs are not supported".to_string())
        } else {
            let base = bg
                .base
                .as_deref()
                .and_then(|b| Url::parse(b).ok())
                .unwrap_or_else(|| page.base_url());
            base.join(bg.url.trim())
                .map_err(|e| format!("\"{}\" is not a valid URL ({e})", bg.url))
                .and_then(|u| match u.scheme() {
                    "http" | "https" | "file" | "cognet" => Ok(u),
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
    (set, requests)
}

/// Resolve an image `src` against the page's base URL.
pub fn resolve_src(page: &Page, src: &str) -> Result<Url, String> {
    if src.trim_start().to_ascii_lowercase().starts_with("data:") {
        return Err("data: URLs are not supported in Cognet 0.3".into());
    }
    let url = page
        .base_url()
        .join(src.trim())
        .map_err(|e| format!("the src \"{src}\" is not a valid URL ({e})"))?;
    match url.scheme() {
        "http" | "https" | "file" | "cognet" => Ok(url),
        s => Err(format!("images from \"{s}:\" addresses are not supported")),
    }
}

fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(ImageFormat::Jpeg)
    } else {
        None
    }
}

fn check_dims(w: u32, h: u32, limits: &ImageLimits) -> Result<(), String> {
    if w == 0 || h == 0 {
        return Err("the image has zero width or height".into());
    }
    if w > limits.max_dimension || h > limits.max_dimension {
        return Err(format!(
            "the image is {w}×{h} px; Cognet decodes images up to {} px on a side",
            limits.max_dimension
        ));
    }
    if w as u64 * h as u64 > limits.max_pixels {
        return Err(format!(
            "the image has {} pixels; Cognet decodes up to {} pixels per image",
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
        None => Err("the data is not a PNG or JPEG image (Cognet 0.3 supports only those)".into()),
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
            "the PNG needs more memory to decode than Cognet allows for one image".into()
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
            for px in data.chunks_exact(3).take(n) {
                pixels.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for px in data.chunks_exact(2).take(n) {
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
    let has_alpha = pixels.chunks_exact(4).any(|p| p[3] != 255);
    Ok(RgbaImage {
        width: w,
        height: h,
        pixels,
        format: ImageFormat::Png,
        encoded_bytes: bytes.len(),
        has_alpha,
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
            for px in data.chunks_exact(3).take(n) {
                pixels.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        jpeg_decoder::PixelFormat::L8 => {
            for &g in data.iter().take(n) {
                pixels.extend_from_slice(&[g, g, g, 255]);
            }
        }
        jpeg_decoder::PixelFormat::L16 => {
            for px in data.chunks_exact(2).take(n) {
                pixels.extend_from_slice(&[px[0], px[0], px[0], 255]);
            }
        }
        jpeg_decoder::PixelFormat::CMYK32 => {
            for px in data.chunks_exact(4).take(n) {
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
    })
}

/// Loads a page's images one after another within the page budget, and
/// shares the result between `<img>` elements with the same URL.
pub struct ImageLoader {
    fetcher: Fetcher,
    limits: ImageLimits,
    used_bytes: u64,
    used_pixels: u64,
    loaded: usize,
    cache: Vec<(Url, ImageStatus)>,
    opts: crate::FetchOptions,
}

impl ImageLoader {
    pub fn new(fetcher: Fetcher, limits: ImageLimits) -> ImageLoader {
        ImageLoader {
            fetcher,
            limits,
            used_bytes: 0,
            used_pixels: 0,
            loaded: 0,
            cache: Vec::new(),
            opts: Default::default(),
        }
    }

    /// Load images for the page at `first_party` (third-party cookies are
    /// blocked); `reload` revalidates cached images.
    pub fn for_page(mut self, first_party: &Url, reload: bool) -> ImageLoader {
        self.opts = crate::FetchOptions {
            first_party: Some(first_party.clone()),
            reload,
        };
        self
    }

    /// Fetch and decode one image. Never panics; failures are statuses.
    pub fn load(&mut self, url: &Url) -> ImageStatus {
        if let Some((_, s)) = self.cache.iter().find(|(u, _)| u == url) {
            return s.clone();
        }
        let status = self.load_uncached(url);
        self.cache.push((url.clone(), status.clone()));
        status
    }

    fn load_uncached(&mut self, url: &Url) -> ImageStatus {
        if self.loaded >= self.limits.max_images {
            return ImageStatus::Failed(format!(
                "the page has more than {} images; the rest are not loaded",
                self.limits.max_images
            ));
        }
        self.loaded += 1;
        let remaining = self.limits.max_total_bytes.saturating_sub(self.used_bytes);
        if remaining == 0 {
            return ImageStatus::Failed("the page's image download budget is used up".into());
        }
        let limit = self.limits.max_bytes.min(remaining);
        let fetched = match self.fetcher.fetch_bytes_with(url, limit, &self.opts) {
            Ok(f) => f,
            Err(NavError::TooLarge) => {
                return ImageStatus::Failed(format!(
                    "the file is larger than {} KB, the most Cognet reads for {}",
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
        self.used_bytes += fetched.bytes.len() as u64;
        if fetched.status >= 400 {
            return ImageStatus::Failed(format!("the server answered HTTP {}", fetched.status));
        }
        match decode(&fetched.bytes, &self.limits) {
            Ok(img) => {
                let px = img.width as u64 * img.height as u64;
                if self.used_pixels + px > self.limits.max_total_pixels {
                    return ImageStatus::Failed(
                        "the page's decoded-image budget is used up".into(),
                    );
                }
                self.used_pixels += px;
                ImageStatus::Loaded(Arc::new(img))
            }
            Err(why) => ImageStatus::Failed(why),
        }
    }
}

/// Load every planned image synchronously (headless use and tests).
pub fn load_images_sync(fetcher: &Fetcher, page: &mut Page) {
    let mut loader =
        ImageLoader::new(fetcher.clone(), ImageLimits::default()).for_page(&page.url, false);
    let requests = std::mem::take(&mut page.image_requests);
    for r in requests {
        let status = loader.load(&r.url);
        page.set_image_status(&r.url, status);
    }
}
