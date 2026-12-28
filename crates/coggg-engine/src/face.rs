//! One font file as text is measured and drawn with it.
//!
//! Only what is asked for is read from the file, when it is asked for: a
//! font for Chinese has tens of thousands of letters, of which a page shows
//! a handful.

use crate::shape::Bytes;
use crate::webfont::{self, Glyph, Seg};
use std::rc::Rc;
use ttf_parser::{kern, Face, GlyphId};

self_cell::self_cell!(
    struct Held {
        owner: Bytes,
        #[covariant]
        dependent: Face,
    }
);

/// Characters up to here are found without a search.
const NEAR: usize = 0x180;

/// A font file, checked. It keeps the file, not the letters.
pub struct Letters {
    held: Held,
    upem: f32,
    near: [u16; NEAR],
    kerns: Kerns,
}

/// The pairs of the font's `kern` table, by the letter that comes first.
#[derive(Default)]
struct Kerns {
    /// Where those of each letter begin in `pairs`, and one more.
    from: Vec<u32>,
    pairs: Vec<(u16, i16)>,
}

impl Kerns {
    fn of(face: &Face) -> Option<Kerns> {
        let mut tables = face.tables().kern?.subtables.into_iter();
        let table = tables.find_map(|t| match t.format {
            kern::Format::Format0(p) if t.horizontal => Some(p.pairs),
            _ => None,
        })?;
        let mut all: Vec<(u32, i16)> = table.into_iter().map(|p| (p.pair, p.value)).collect();
        all.sort_by_key(|p| p.0);
        let first = |g: u32| all.partition_point(|p| p.0 >> 16 < g) as u32;
        Some(Kerns {
            from: (0..=u32::from(face.number_of_glyphs()))
                .map(first)
                .collect(),
            pairs: all.iter().map(|p| (p.0 as u16, p.1)).collect(),
        })
    }

    fn between(&self, a: u16, b: u16) -> i16 {
        let (Some(from), Some(to)) = (
            self.from.get(usize::from(a)),
            self.from.get(usize::from(a) + 1),
        ) else {
            return 0;
        };
        let of = &self.pairs[*from as usize..*to as usize];
        of.iter().rev().find(|p| p.0 == b).map_or(0, |p| p.1)
    }
}

impl Letters {
    /// Font number `index` of a file.
    pub fn new(bytes: Bytes, index: u32) -> Option<Letters> {
        let held = Held::try_new(bytes, |b| Face::parse(b.get(), index)).ok()?;
        let face = held.borrow_dependent();
        let of = |i: usize| {
            let g = char::from_u32(i as u32).and_then(|c| face.glyph_index(c));
            g.map_or(0, |g| g.0)
        };
        Some(Letters {
            near: std::array::from_fn(of),
            upem: f32::from(face.units_per_em()),
            kerns: Kerns::of(face).unwrap_or_default(),
            held,
        })
    }

    fn face(&self) -> &Face<'_> {
        self.held.borrow_dependent()
    }

    /// The file, if it is one of the computer's.
    pub(crate) fn file(&self) -> Option<&Rc<Vec<u8>>> {
        match self.held.borrow_owner() {
            Bytes::File(f) => Some(f),
            _ => None,
        }
    }

    /// The letter it has for `c`; 0 is the one for what it lacks.
    pub fn lookup_glyph_index(&self, c: char) -> u16 {
        match self.near.get(c as usize) {
            Some(g) => *g,
            None => self.face().glyph_index(c).map_or(0, |g| g.0),
        }
    }

    /// How wide `c` is, in parts of the font's size.
    pub fn advance(&self, c: char) -> f32 {
        let g = GlyphId(self.lookup_glyph_index(c));
        f32::from(self.face().glyph_hor_advance(g).unwrap_or(0)) / self.upem
    }

    /// How much closer `b` goes when it follows `a`, going by the font's
    /// `kern` table, in parts of the font's size.
    pub fn kern(&self, a: char, b: char) -> f32 {
        let (a, b) = (self.lookup_glyph_index(a), self.lookup_glyph_index(b));
        f32::from(self.kerns.between(a, b)) / self.upem
    }

    /// Heights above and below the baseline, in parts of the font's size.
    pub fn heights(&self) -> (f32, f32) {
        let of = |v: i16| f32::from(v) / self.upem;
        (of(self.face().ascender()), -of(self.face().descender()))
    }

    /// Draw a letter at `px` pixels.
    pub fn draw(&self, glyph: u16, px: f32) -> Glyph {
        if px <= 0.0 {
            return Glyph::default();
        }
        webfont::draw(self.face(), glyph, px / self.upem).unwrap_or_default()
    }

    /// A letter's shape, in parts of the font's size, `y` upwards.
    pub fn outline(&self, glyph: u16) -> Vec<Seg> {
        webfont::outline(self.face(), glyph)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::BUNDLED;

    #[test]
    fn letters_are_read_when_they_are_asked_for() {
        let f = Letters::new(Bytes::Built(BUNDLED[0]), 0).unwrap();
        assert!(f.lookup_glyph_index('A') != 0);
        assert!(f.lookup_glyph_index('Ж') != 0);
        assert_eq!(f.lookup_glyph_index('你'), 0);
        // Arial's widths: an `i` is 0.222 of the size, a `W` 0.944.
        assert!((f.advance('i') - 0.222).abs() < 0.001);
        assert!((f.advance('W') - 0.944).abs() < 0.001);
        assert!(f.kern('A', 'V') < -0.05);
        assert_eq!(f.kern('H', 'H'), 0.0);
        let (up, down) = f.heights();
        assert!((up - 0.905).abs() < 0.001 && (down - 0.212).abs() < 0.001);
        let i = f.draw(f.lookup_glyph_index('I'), 20.0);
        assert_eq!((i.y, i.height), (0, 14));
        assert!(i.coverage.contains(&255));
        assert!(f.draw(f.lookup_glyph_index(' '), 20.0).coverage.is_empty());
        assert!(!f.outline(f.lookup_glyph_index('I')).is_empty());
    }
}
