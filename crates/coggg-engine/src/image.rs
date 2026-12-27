//! Image data handed to the engine. Decoding and fetching live in the
//! browser crate; the engine only sees decoded pixels (or why there are
//! none) keyed by the `<img>` element's [`NodeId`], and owns sizing,
//! placement, painting, hit testing and the inspector's account of them.

use crate::dom::NodeId;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Gif,
    WebP,
    Avif,
    Svg,
    /// What a script draws.
    Canvas,
}

impl ImageFormat {
    pub fn name(self) -> &'static str {
        match self {
            ImageFormat::Png => "PNG",
            ImageFormat::Jpeg => "JPEG",
            ImageFormat::Gif => "GIF",
            ImageFormat::WebP => "WebP",
            ImageFormat::Avif => "AVIF",
            ImageFormat::Svg => "SVG",
            ImageFormat::Canvas => "canvas",
        }
    }
}

/// One frame of an animated image: the whole canvas after the frame is
/// drawn, and how long it stays.
#[derive(Clone, PartialEq, Eq)]
pub struct AnimFrame {
    pub pixels: Vec<u8>,
    pub delay_ms: u32,
}

/// The pixels of a `<canvas>`: RGBA, 8 bits per channel, premultiplied
/// alpha, rows top to bottom.
#[derive(Clone, Debug, Default)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Pixels {
    pub fn new(width: u32, height: u32) -> Pixels {
        Pixels {
            width,
            height,
            data: vec![0; width as usize * height as usize * 4],
        }
    }

    pub fn is_empty(&self) -> bool {
        let n = self.width as usize * self.height as usize * 4;
        n == 0 || self.data.len() < n
    }
}

/// [`Pixels`] that scripts change while the page shows them.
#[derive(Clone, Default)]
pub struct Live(Arc<Mutex<Pixels>>);

impl Live {
    pub fn new(p: Pixels) -> Live {
        Live(Arc::new(Mutex::new(p)))
    }

    pub fn get(&self) -> MutexGuard<'_, Pixels> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn same(&self, other: &Live) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// As a picture of the page.
    pub fn image(&self) -> RgbaImage {
        let (width, height) = {
            let p = self.get();
            (p.width, p.height)
        };
        RgbaImage {
            has_alpha: true,
            live: Some(self.clone()),
            ..RgbaImage::still(width, height, Vec::new(), ImageFormat::Canvas)
        }
    }
}

impl PartialEq for Live {
    fn eq(&self, other: &Live) -> bool {
        self.same(other)
    }
}

impl Eq for Live {}

impl std::fmt::Debug for Live {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let p = self.get();
        write!(f, "Live({}×{})", p.width, p.height)
    }
}

/// Decoded pixels: RGBA, 8 bits per channel, straight (not premultiplied)
/// alpha, rows top to bottom.
#[derive(Clone, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub format: ImageFormat,
    /// Size of the encoded file in bytes.
    pub encoded_bytes: usize,
    /// True when some pixel is not fully opaque.
    pub has_alpha: bool,
    /// Pixels per CSS pixel: 1 for bitmaps; vector images are rasterized
    /// at 2× so they stay sharp on high-density screens.
    pub density: u32,
    /// The frames of an animated GIF or WebP (empty for a still image;
    /// `pixels` is always the first frame).
    pub frames: Vec<AnimFrame>,
    /// For a `<canvas>`: what it shows now, instead of `pixels`.
    pub live: Option<Live>,
}

impl RgbaImage {
    /// This picture used as a mask: `color` wherever it is opaque.
    pub fn tinted(&self, color: crate::css::values::Color) -> RgbaImage {
        let mut pixels = self.pixels.clone();
        for p in pixels.chunks_mut(4) {
            let a = (p[3] as u32 * color.a as u32 + 127) / 255;
            p.copy_from_slice(&[color.r, color.g, color.b, a as u8]);
        }
        RgbaImage {
            density: self.density,
            encoded_bytes: self.encoded_bytes,
            has_alpha: true,
            ..RgbaImage::still(self.width, self.height, pixels, self.format)
        }
    }

    /// A still image with the given pixels.
    pub fn still(width: u32, height: u32, pixels: Vec<u8>, format: ImageFormat) -> RgbaImage {
        let has_alpha = pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 255);
        RgbaImage {
            width,
            height,
            pixels,
            format,
            encoded_bytes: 0,
            has_alpha,
            density: 1,
            frames: Vec::new(),
            live: None,
        }
    }

    /// Size in CSS pixels (the raster size divided by the density).
    pub fn css_size(&self) -> (u32, u32) {
        let d = self.density.max(1);
        ((self.width + d / 2) / d, (self.height + d / 2) / d)
    }

    pub fn is_animated(&self) -> bool {
        self.frames.len() > 1
    }

    /// Total length of one loop of the animation, in ms.
    pub fn loop_ms(&self) -> u64 {
        self.frames.iter().map(|f| f.delay_ms.max(20) as u64).sum()
    }

    /// The pixels to show `elapsed_ms` after the animation started, and
    /// how many ms until the next frame (`None` for a still image).
    pub fn frame_at(&self, elapsed_ms: u64) -> (&[u8], Option<u64>) {
        if !self.is_animated() {
            return (&self.pixels, None);
        }
        let total = self.loop_ms().max(1);
        let mut t = elapsed_ms % total;
        for f in &self.frames {
            let d = f.delay_ms.max(20) as u64;
            if t < d {
                return (&f.pixels, Some(d - t));
            }
            t -= d;
        }
        (&self.frames[0].pixels, Some(1))
    }
}

impl std::fmt::Debug for RgbaImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "RgbaImage({}×{} {}, {} bytes, {} frame(s))",
            self.width,
            self.height,
            self.format.name(),
            self.encoded_bytes,
            self.frames.len().max(1)
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ImageStatus {
    /// Requested, not finished yet.
    Pending,
    Loaded(Arc<RgbaImage>),
    /// Fetching or decoding failed, or the image exceeded a limit.
    Failed(String),
}

/// What the page knows about one `<img>` element.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageEntry {
    /// The `src` attribute as written.
    pub src: String,
    /// The resolved absolute URL, when resolution succeeded.
    pub url: Option<String>,
    pub status: ImageStatus,
}

/// Images of one page, by `<img>` element. Cloning is cheap: pixels are
/// shared, so re-rendering at a new viewport width reuses them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImageSet {
    pub entries: HashMap<NodeId, ImageEntry>,
    /// `background-image` of elements, by element.
    pub backgrounds: HashMap<NodeId, ImageEntry>,
    /// Inline `<svg>` drawings already rasterized, by a hash of their
    /// markup, so equal icons share pixels and a script changing the page
    /// doesn't draw them all again (2.1).
    pub drawings: HashMap<u64, ImageStatus>,
    /// How large the layout has made each inline `<svg>`, where its style
    /// alone doesn't say (3.3).
    pub laid: HashMap<NodeId, (f32, f32)>,
    /// How many pixels make a CSS pixel in those whose `srcset` says so
    /// (3.9).
    pub density: HashMap<NodeId, f32>,
}

impl ImageSet {
    pub fn get(&self, node: NodeId) -> Option<&ImageEntry> {
        self.entries.get(&node)
    }

    /// Whether each element shows the very same pictures in both.
    /// The size of the picture `node` shows, in CSS pixels.
    pub fn natural_size(&self, node: NodeId, img: &RgbaImage) -> (u32, u32) {
        let (w, h) = img.css_size();
        match self.density.get(&node) {
            Some(d) => (
                (w as f32 / d).round().max(1.0) as u32,
                (h as f32 / d).round().max(1.0) as u32,
            ),
            None => (w, h),
        }
    }

    pub fn shows_the_same(&self, other: &ImageSet) -> bool {
        let same = |a: &ImageEntry, b: &ImageEntry| match (&a.status, &b.status) {
            (ImageStatus::Loaded(a), ImageStatus::Loaded(b)) => Arc::ptr_eq(a, b),
            (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
        };
        let all = |a: &HashMap<NodeId, ImageEntry>, b: &HashMap<NodeId, ImageEntry>| {
            a.len() == b.len() && a.iter().all(|(n, e)| b.get(n).is_some_and(|o| same(e, o)))
        };
        self.density == other.density
            && all(&self.entries, &other.entries)
            && all(&self.backgrounds, &other.backgrounds)
    }

    pub fn insert(&mut self, node: NodeId, entry: ImageEntry) {
        self.entries.insert(node, entry);
    }

    /// Number of entries still loading (images and backgrounds).
    pub fn pending(&self) -> usize {
        self.entries
            .values()
            .chain(self.backgrounds.values())
            .filter(|e| e.status == ImageStatus::Pending)
            .count()
    }

    /// The `<img>` elements that show the image at `url`.
    pub fn nodes_of(&self, url: &str) -> Vec<NodeId> {
        let shows = |e: &ImageEntry| e.url.as_deref() == Some(url);
        let mut out: Vec<NodeId> = self
            .entries
            .iter()
            .filter(|(_, e)| shows(e))
            .map(|(n, _)| *n)
            .collect();
        out.sort_by_key(|n| n.0);
        out
    }

    /// Every entry, `<img>` elements and background images alike.
    pub fn all(&self) -> impl Iterator<Item = &ImageEntry> {
        self.entries.values().chain(self.backgrounds.values())
    }

    /// Every entry, mutably.
    pub fn all_mut(&mut self) -> impl Iterator<Item = &mut ImageEntry> {
        self.entries
            .values_mut()
            .chain(self.backgrounds.values_mut())
    }
}
