//! Floats (CSS 2.1 §9.5) and the block formatting contexts that hold them.
//!
//! Each block formatting context keeps the floats placed in it, in document
//! coordinates. A float goes as high as it can (not above the current line
//! or an earlier float), as far left (or right) as it can, and moves down
//! past other floats until it fits. Line boxes in the same context are
//! shortened to the space between the floats beside them, and `clear` moves
//! a box below them.

use super::Rect;
use crate::style::Clear;

/// A line that begins where a float ends isn't beside it, also where the
/// sums that lead to the two places are rounded differently.
const TOUCH: f32 = 0.02;

#[derive(Clone, Debug)]
pub(crate) struct FloatBox {
    /// The float's margin box.
    pub rect: Rect,
    pub left: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct FloatCtx {
    pub boxes: Vec<FloatBox>,
}

impl FloatCtx {
    /// The horizontal space left between floats in the band `y0..y1`,
    /// within `lo..hi`.
    pub fn band(&self, y0: f32, y1: f32, lo: f32, hi: f32) -> (f32, f32) {
        let (l, r) = self.gap(y0, y1, lo, hi);
        (l, r.max(l))
    }

    /// The same, where the two sides can overlap: the end is before the
    /// start then.
    pub fn gap(&self, y0: f32, y1: f32, lo: f32, hi: f32) -> (f32, f32) {
        let mut l = lo;
        let mut r = hi;
        for f in &self.boxes {
            if f.rect.y < y1 - TOUCH && f.rect.bottom() > y0 + TOUCH && f.rect.height > 0.0 {
                if f.left {
                    l = l.max(f.rect.right());
                } else {
                    r = r.min(f.rect.x);
                }
            }
        }
        (l, r)
    }

    /// Where the next float below `y` ends.
    pub fn next_end(&self, y: f32) -> Option<f32> {
        let ends = self.boxes.iter().filter(|f| f.rect.height > 0.0);
        let ends = ends.map(|f| f.rect.bottom()).filter(|b| *b > y + TOUCH);
        ends.min_by(f32::total_cmp)
    }

    /// Bottom of the floats a `clear` value has to get past.
    pub fn clear_y(&self, clear: Clear) -> Option<f32> {
        self.boxes
            .iter()
            .filter(|f| match clear {
                Clear::None => false,
                Clear::Left => f.left,
                Clear::Right => !f.left,
                Clear::Both => true,
            })
            .map(|f| f.rect.bottom())
            .fold(None, |acc, b| Some(acc.map_or(b, |a: f32| a.max(b))))
    }

    /// Lowest float bottom, for a formatting context's height.
    pub fn bottom(&self) -> Option<f32> {
        self.clear_y(Clear::Both)
    }

    /// Place a float of margin-box size `w`×`h` no higher than `y_min`,
    /// within `lo..hi`. Returns its margin-box position.
    pub fn place(
        &mut self,
        w: f32,
        h: f32,
        left: bool,
        y_min: f32,
        lo: f32,
        hi: f32,
    ) -> (f32, f32) {
        // Not above the top of an earlier float.
        let mut y = self.boxes.iter().map(|f| f.rect.y).fold(y_min, f32::max);
        for _ in 0..200 {
            let (l, r) = self.gap(y, y + h.max(4.0 * TOUCH), lo, hi);
            if r - l >= w - 0.01 || (l <= lo + 0.01 && r >= hi - 0.01) {
                let x = if left { l } else { r - w };
                self.boxes.push(FloatBox {
                    rect: Rect::new(x, y, w, h),
                    left,
                });
                return (x, y);
            }
            // Move down to the next float bottom that frees some space.
            let next = self
                .boxes
                .iter()
                .filter(|f| f.rect.bottom() > y && f.rect.y < y + h.max(4.0 * TOUCH))
                .map(|f| f.rect.bottom())
                .fold(f32::INFINITY, f32::min);
            if !next.is_finite() {
                break;
            }
            y = next;
        }
        let x = if left { lo } else { hi - w };
        self.boxes.push(FloatBox {
            rect: Rect::new(x, y, w, h),
            left,
        });
        (x, y)
    }
}
