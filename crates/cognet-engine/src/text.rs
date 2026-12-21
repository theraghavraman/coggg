//! Text measurement. Layout only needs advance widths and vertical metrics,
//! so it talks to fonts through [`TextMeasurer`]. [`FontSet`] measures with
//! the bundled DejaVu faces via `fontdue` (the same faces the shell
//! rasterizes); [`FixedMeasurer`] is a deterministic stand-in for tests.

use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontSpec {
    pub size: f32,
    pub bold: bool,
    pub mono: bool,
    /// Italic or oblique: drawn as the regular face slanted by 14°
    /// (synthesized oblique). Advances are unchanged.
    pub italic: bool,
}

impl FontSpec {
    pub fn face_index(&self) -> usize {
        if self.mono {
            2
        } else if self.bold {
            1
        } else {
            0
        }
    }
}

/// Vertical font metrics in px for a given size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VMetrics {
    pub ascent: f32,
    pub descent: f32,
}

pub trait TextMeasurer {
    fn width(&self, text: &str, font: &FontSpec) -> f32;
    fn metrics(&self, font: &FontSpec) -> VMetrics;
}

/// Every character is `0.5 × size` wide; ascent 0.8, descent 0.2 of size.
/// Used by layout tests so expected positions are easy to compute.
pub struct FixedMeasurer;

impl TextMeasurer for FixedMeasurer {
    fn width(&self, text: &str, font: &FontSpec) -> f32 {
        text.chars().count() as f32 * font.size * 0.5
    }
    fn metrics(&self, font: &FontSpec) -> VMetrics {
        VMetrics {
            ascent: font.size * 0.8,
            descent: font.size * 0.2,
        }
    }
}

pub const SANS_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/DejaVuSans.ttf");
pub const SANS_BOLD: &[u8] = include_bytes!("../../../assets/fonts/DejaVuSans-Bold.ttf");
pub const MONO_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/DejaVuSansMono.ttf");

const REF_SIZE: f32 = 1000.0;

/// The bundled font faces: sans regular, sans bold and monospace.
pub struct FontSet {
    pub faces: Vec<fontdue::Font>,
    advances: RefCell<HashMap<(usize, char), f32>>,
}

impl Default for FontSet {
    fn default() -> Self {
        Self::new()
    }
}

impl FontSet {
    pub fn new() -> FontSet {
        let load = |bytes: &[u8]| {
            fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default())
                .expect("bundled font parses")
        };
        FontSet {
            faces: vec![load(SANS_REGULAR), load(SANS_BOLD), load(MONO_REGULAR)],
            advances: RefCell::new(HashMap::new()),
        }
    }

    pub fn face(&self, font: &FontSpec) -> &fontdue::Font {
        &self.faces[font.face_index()]
    }

    fn advance(&self, face: usize, c: char) -> f32 {
        if let Some(a) = self.advances.borrow().get(&(face, c)) {
            return *a;
        }
        let a = self.faces[face].metrics(c, REF_SIZE).advance_width;
        self.advances.borrow_mut().insert((face, c), a);
        a
    }

    /// Per-character pen positions (x offsets) for `text`, including
    /// kerning, so painting places glyphs exactly where layout measured.
    pub fn positions(&self, text: &str, font: &FontSpec) -> Vec<(char, f32)> {
        let face = font.face_index();
        let scale = font.size / REF_SIZE;
        let mut x = 0.0;
        let mut prev: Option<char> = None;
        let mut out = Vec::with_capacity(text.len());
        for c in text.chars() {
            if let Some(p) = prev {
                if let Some(k) = self.faces[face].horizontal_kern(p, c, font.size) {
                    x += k;
                }
            }
            out.push((c, x));
            x += self.advance(face, c) * scale;
            prev = Some(c);
        }
        out
    }
}

impl TextMeasurer for FontSet {
    fn width(&self, text: &str, font: &FontSpec) -> f32 {
        let face = font.face_index();
        let scale = font.size / REF_SIZE;
        let mut w = 0.0;
        let mut prev: Option<char> = None;
        for c in text.chars() {
            if let Some(p) = prev {
                if let Some(k) = self.faces[face].horizontal_kern(p, c, font.size) {
                    w += k;
                }
            }
            w += self.advance(face, c) * scale;
            prev = Some(c);
        }
        w
    }

    fn metrics(&self, font: &FontSpec) -> VMetrics {
        match self.face(font).horizontal_line_metrics(font.size) {
            Some(m) => VMetrics {
                ascent: m.ascent,
                descent: -m.descent,
            },
            None => VMetrics {
                ascent: font.size * 0.8,
                descent: font.size * 0.2,
            },
        }
    }
}
