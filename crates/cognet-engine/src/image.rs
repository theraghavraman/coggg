//! Image data handed to the engine. Decoding and fetching live in the
//! browser crate; the engine only sees decoded pixels (or why there are
//! none) keyed by the `<img>` element's [`NodeId`], and owns sizing,
//! placement, painting, hit testing and the inspector's account of them.

use crate::dom::NodeId;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Gif,
    WebP,
    Svg,
}

impl ImageFormat {
    pub fn name(self) -> &'static str {
        match self {
            ImageFormat::Png => "PNG",
            ImageFormat::Jpeg => "JPEG",
            ImageFormat::Gif => "GIF",
            ImageFormat::WebP => "WebP",
            ImageFormat::Svg => "SVG",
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
}

impl ImageSet {
    pub fn get(&self, node: NodeId) -> Option<&ImageEntry> {
        self.entries.get(&node)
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
