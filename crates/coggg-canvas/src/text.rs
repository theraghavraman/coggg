//! Letters on a canvas.

use crate::paint::{self, Area};
use crate::shape::{Matrix, Shape};
use crate::{Canvas, Style, With};
use coggg_engine::text::{FontSet, FontSpec, TextMeasurer};
use coggg_engine::webfont::Glyph;
use std::collections::HashMap;
use std::rc::Rc;
use tiny_skia::{BlendMode, FillRule};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Baseline {
    Top,
    Hanging,
    Middle,
    Alphabetic,
    Ideographic,
    Bottom,
}

/// The fonts, and letters drawn before.
pub struct Letters {
    pub fonts: Rc<FontSet>,
    drawn: HashMap<(usize, u16, u32), Rc<Glyph>>,
}

impl Letters {
    pub fn new(fonts: Rc<FontSet>) -> Letters {
        Letters {
            fonts,
            drawn: HashMap::new(),
        }
    }

    fn glyph(&mut self, face: usize, id: u16, px: u32) -> Rc<Glyph> {
        if self.drawn.len() > 10_000 {
            self.drawn.clear();
        }
        let fonts = &self.fonts;
        let g = self.drawn.entry((face, id, px));
        g.or_insert_with(|| Rc::new(fonts.draw(face, id, px as f32 / 4.0)))
            .clone()
    }
}

/// What `measureText` says, in px: how wide, and how far it reaches from
/// where it is put to the left, right, up and down; and how far its font does.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Measured {
    pub width: f64,
    pub left: f64,
    pub right: f64,
    pub up: f64,
    pub down: f64,
    pub font_up: f64,
    pub font_down: f64,
    /// Where the other baselines lie above the one the text is on.
    pub hanging: f64,
    pub alphabetic: f64,
    pub ideographic: f64,
}

/// Slant of letters whose font has no italic: tan 14°.
const SLANT: f64 = 0.249;

impl Canvas {
    /// How far below the place given the letters' own baseline is.
    fn drop(&self, up: f64, down: f64, size: f64) -> f64 {
        match self.st.baseline {
            Baseline::Alphabetic => 0.0,
            Baseline::Top => up,
            Baseline::Hanging => up * 0.8,
            Baseline::Middle => (up - down) / 2.0,
            Baseline::Ideographic | Baseline::Bottom => -down,
        }
        .clamp(-size * 4.0, size * 4.0)
    }

    fn heights(&self, letters: &Letters) -> (f64, f64) {
        let m = letters.fonts.metrics(&self.st.font);
        (m.ascent as f64, m.descent as f64)
    }

    pub fn measure(&self, letters: &Letters, text: &str) -> Measured {
        let font = self.st.font;
        let width = letters.fonts.width(text, &font) as f64;
        let (up, down) = self.heights(letters);
        let drop = self.drop(up, down, font.size as f64);
        let from = self.shift(width);
        let mut shape = Shape::default();
        self.outlines(letters, text, &Matrix::moved(from, drop), &mut shape);
        let b = shape.path().map(|p| p.bounds());
        let side = |f: fn(&tiny_skia::Rect) -> f32| b.as_ref().map_or(0.0, |b| f(b) as f64);
        Measured {
            width,
            left: -side(|b| b.left()),
            right: side(|b| b.right()),
            up: -side(|b| b.top()),
            down: side(|b| b.bottom()),
            font_up: up - drop,
            font_down: down + drop,
            hanging: up * 0.8 - drop,
            alphabetic: -drop,
            ideographic: -down - drop,
        }
    }

    fn shift(&self, width: f64) -> f64 {
        match self.st.align {
            Align::Left => 0.0,
            Align::Center => -width / 2.0,
            Align::Right => -width,
        }
    }

    fn outlines(&self, letters: &Letters, text: &str, m: &Matrix, out: &mut Shape) {
        let font = self.st.font;
        let size = font.size as f64;
        for l in letters.fonts.letters(text, &font) {
            let (face, x) = (l.face, l.x);
            let lean = if letters.fonts.slants(face, &font) {
                size * SLANT
            } else {
                0.0
            };
            // Letters are measured upwards.
            let place = m.after(&Matrix::new([
                size,
                0.0,
                lean,
                -size,
                x as f64,
                -l.y as f64,
            ]));
            out.letters(&place, &letters.fonts.outline(face, l.glyph));
        }
    }

    /// `fillText` and `strokeText`; `most` is the width it may take.
    pub fn text(
        &mut self,
        letters: &mut Letters,
        text: &str,
        (x, y): (f64, f64),
        most: Option<f64>,
        with: With,
    ) {
        let font: FontSpec = self.st.font;
        if text.is_empty() || most.is_some_and(|m| m <= 0.0) || font.size <= 0.0 {
            return;
        }
        let width = letters.fonts.width(text, &font) as f64;
        let squeeze = match most {
            Some(m) if width > m => m / width,
            _ => 1.0,
        };
        let (up, down) = self.heights(letters);
        let at = Matrix::moved(x + self.shift(width * squeeze), y)
            .after(&Matrix::scaled(squeeze, 1.0))
            .after(&Matrix::moved(0.0, self.drop(up, down, font.size as f64)));
        if with == With::Fill && squeeze == 1.0 && self.quick_text(letters, text, &at) {
            return;
        }
        let mut shape = Shape::default();
        self.outlines(letters, text, &self.st.matrix.after(&at), &mut shape);
        match with {
            With::Fill => self.paint(shape.path(), FillRule::Winding, with),
            With::Stroke => {
                let path = self.outline(&shape);
                self.paint(path, FillRule::Winding, with);
            }
        }
    }

    /// Upright text in one colour, with the letters the page itself uses.
    fn quick_text(&mut self, letters: &mut Letters, text: &str, at: &Matrix) -> bool {
        let m = self.st.matrix.after(at);
        let Style::Color(color) = self.st.fill else {
            return false;
        };
        let scale = m.a;
        let font = self.st.font;
        let px = font.size as f64 * scale;
        let plain = m.is_upright()
            && scale > 0.0
            && (m.a - m.d).abs() < 1e-6
            && px <= 200.0
            && self.st.blend == BlendMode::SourceOver
            && !self.casts_shadow();
        if !plain {
            return false;
        }
        let fonts = letters.fonts.clone();
        let laid = fonts.letters(text, &font);
        if laid.iter().any(|l| fonts.slants(l.face, &font)) {
            return false;
        }
        let key = (px * 4.0).round() as u32;
        let alpha = (color.a as f64 * self.st.alpha).round() as u32;
        let clip = self.st.clip.clone();
        let live = self.live.clone();
        let mut p = live.get();
        let wide = p.width as usize;
        for l in laid {
            let g = letters.glyph(l.face, l.glyph, key);
            let gx = (m.e + l.x as f64 * scale + g.x as f64).round();
            let gy = (m.f - l.y as f64 * scale - g.y as f64 - g.height as f64).round();
            if gx.abs() > 1e6 || gy.abs() > 1e6 {
                continue;
            }
            let (gx, gy) = (gx as i32, gy as i32);
            let own = Area::new(gx, gy, gx + g.width as i32, gy + g.height as i32);
            let area = own.meet(&clip.area);
            if area.is_empty() {
                continue;
            }
            for y in area.y0..area.y1 {
                let from = (y - gy) as usize * g.width + (area.x0 - gx) as usize;
                let cover = &g.coverage[from..from + area.width()];
                let at = y as usize * wide + area.x0 as usize;
                let row = &mut p.data[at * 4..][..area.width() * 4];
                for (i, (d, cov)) in row.as_chunks_mut::<4>().0.iter_mut().zip(cover).enumerate() {
                    let mut a = (*cov as u32 * alpha + 127) / 255;
                    if let Some(mask) = &clip.mask {
                        a = (a * mask.data()[at + i] as u32 + 127) / 255;
                    }
                    if a == 0 {
                        continue;
                    }
                    let mut q = [color.r, color.g, color.b, a as u8];
                    paint::premultiply(&mut q);
                    paint::over(d, &q, 256);
                }
            }
        }
        true
    }
}
