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
}

impl ImageFormat {
    pub fn name(self) -> &'static str {
        match self {
            ImageFormat::Png => "PNG",
            ImageFormat::Jpeg => "JPEG",
        }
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
}

impl std::fmt::Debug for RgbaImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "RgbaImage({}×{} {}, {} bytes)",
            self.width,
            self.height,
            self.format.name(),
            self.encoded_bytes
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

    /// Every entry, `<img>` elements and background images alike.
    pub fn all_mut(&mut self) -> impl Iterator<Item = &mut ImageEntry> {
        self.entries
            .values_mut()
            .chain(self.backgrounds.values_mut())
    }
}
