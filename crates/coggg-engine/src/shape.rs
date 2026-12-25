//! From characters to the letters a font draws for them: Arabic letters that
//! join, Hindi vowel signs that stand before their consonant, marks above
//! and below, ligatures. The fonts say how; `rustybuzz` reads that. Here
//! texts are cut into parts of one direction, one script and one font.

use crate::webfont::FontData;
use rustybuzz::ttf_parser::Tag;
use rustybuzz::{Direction, Feature, ShapePlan, UnicodeBuffer};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

/// Where a font file's bytes are.
pub enum Bytes {
    Built(&'static [u8]),
    File(Rc<Vec<u8>>),
    Page(Arc<FontData>),
}

impl Bytes {
    fn get(&self) -> &[u8] {
        match self {
            Bytes::Built(b) => b,
            Bytes::File(b) => b,
            Bytes::Page(d) => d.bytes(),
        }
    }
}

type Face<'a> = rustybuzz::Face<'a>;

self_cell::self_cell!(
    struct Held {
        owner: Bytes,
        #[covariant]
        dependent: Face,
    }
);

/// A font whose rules about letters have been read.
pub struct Shaper {
    held: Held,
    upem: f32,
    plans: RefCell<HashMap<(bool, Script, bool), Rc<ShapePlan>>>,
}

/// A letter (or what several became), in parts of the font's size.
#[derive(Clone, Copy, Debug)]
pub struct Letter {
    pub face: usize,
    pub id: u16,
    /// From the word's left edge; `y` upwards.
    pub x: f32,
    pub y: f32,
    pub advance: f32,
    /// The byte its characters begin at.
    pub at: usize,
}

/// A word as it is drawn, from left to right.
#[derive(Debug, Default)]
pub struct Word {
    pub letters: Vec<Letter>,
    pub width: f32,
}

impl Shaper {
    pub fn new(bytes: Bytes, index: u32, weight: Option<f32>) -> Option<Shaper> {
        let held = Held::try_new(bytes, |b| {
            let mut face = Face::from_slice(b.get(), index).ok_or(())?;
            if let Some(w) = weight {
                face.set_variation(Tag::from_bytes(b"wght"), w);
            }
            Ok::<_, ()>(face)
        })
        .ok()?;
        let upem = held.borrow_dependent().units_per_em().max(16) as f32;
        Some(Shaper {
            held,
            upem,
            plans: Default::default(),
        })
    }

    pub fn has(&self, c: char) -> bool {
        self.held.borrow_dependent().glyph_index(c).is_some()
    }

    /// Whether the font has rules for what becomes of its letters.
    pub fn has_rules(&self) -> bool {
        let t = self.held.borrow_dependent().tables();
        let gsub = t.gsub.is_some_and(|g| !g.lookups.is_empty());
        gsub || t.morx.is_some()
    }

    /// `text` in letters, added to `out` from `x` on; returns where it ends.
    /// `spaced`: letters stand apart, so there are no ligatures.
    #[allow(clippy::too_many_arguments)]
    fn shape(
        &self,
        face: usize,
        text: &str,
        from: usize,
        script: Script,
        rtl: bool,
        spaced: bool,
        mut x: f32,
        out: &mut Vec<Letter>,
    ) -> f32 {
        let font = self.held.borrow_dependent();
        let direction = if rtl {
            Direction::RightToLeft
        } else {
            Direction::LeftToRight
        };
        let tag = rustybuzz::Script::from_iso15924_tag(Tag::from_bytes(
            script
                .short_name()
                .as_bytes()
                .first_chunk::<4>()
                .unwrap_or(b"Zyyy"),
        ));
        let mut plans = self.plans.borrow_mut();
        let plan = plans.entry((rtl, script, spaced)).or_insert_with(|| {
            let off = |t: &[u8; 4]| Feature::new(Tag::from_bytes(t), 0, ..);
            let features = match spaced {
                true => vec![off(b"liga"), off(b"clig")],
                false => Vec::new(),
            };
            Rc::new(ShapePlan::new(font, direction, tag, None, &features))
        });
        let mut buffer = UnicodeBuffer::new();
        buffer.push_str(text);
        buffer.set_direction(direction);
        if let Some(t) = tag {
            buffer.set_script(t);
        }
        let done = rustybuzz::shape_with_plan(font, plan, buffer);
        for (info, p) in done.glyph_infos().iter().zip(done.glyph_positions()) {
            let part = |v: i32| v as f32 / self.upem;
            out.push(Letter {
                face,
                id: info.glyph_id as u16,
                x: x + part(p.x_offset),
                y: part(p.y_offset),
                advance: part(p.x_advance),
                at: from + info.cluster as usize,
            });
            x += part(p.x_advance);
        }
        x
    }
}

/// Characters that a font can't just draw one after the other.
pub fn is_complex(c: char) -> bool {
    let c = c as u32;
    if c < 0x300 {
        return false;
    }
    matches!(c,
        0x300..=0x36f
        | 0x483..=0x489
        | 0x590..=0x109f
        | 0x1100..=0x11ff
        | 0x135d..=0x135f
        | 0x1700..=0x18af
        | 0x1900..=0x1cff
        | 0x1dc0..=0x1dff
        | 0x200b..=0x200f
        | 0x202a..=0x202e
        | 0x2060..=0x206f
        | 0x20d0..=0x20ff
        | 0x2de0..=0x2dff
        | 0x302a..=0x302f
        | 0x3099..=0x309a
        | 0xa66f..=0xa67d
        | 0xa6f0..=0xa6f1
        | 0xa800..=0xab2f
        | 0xab70..=0xabff
        | 0xd7b0..=0xd7ff
        | 0xfb1d..=0xfdff
        | 0xfe00..=0xfe0f
        | 0xfe20..=0xfe2f
        | 0xfe70..=0xfeff
        | 0x10800..=0x11fff
        | 0x16a00..=0x16fff
        | 0x1bc00..=0x1bcff
        | 0x1e000..=0x1efff
        | 0x1f1e6..=0x1f1ff
        | 0x1f3fb..=0x1f3ff
        | 0xe0000..=0xe0fff)
}

/// Characters that say something about others and are never drawn.
pub fn is_unseen(c: char) -> bool {
    matches!(c as u32,
        0xad | 0x34f | 0x61c | 0x180b..=0x180e | 0x200b..=0x200f | 0x202a..=0x202e
        | 0x2060..=0x206f | 0xfe00..=0xfe0f | 0xfeff | 0xe0000..=0xe0fff)
}

/// Letters written from right to left, and signs that ask for it.
pub fn is_rtl(c: char) -> bool {
    matches!(c as u32,
        0x590..=0x8ff | 0x200f | 0x202b | 0x202e | 0x2067 | 0xfb1d..=0xfdff | 0xfe70..=0xfefc
        | 0x10800..=0x10fff | 0x1e800..=0x1efff)
}

/// The parts of `text` in the order they stand in from left to right, and
/// whether each is written from right to left.
pub fn in_order(text: &str, rtl: bool) -> Vec<(Range<usize>, bool)> {
    if !rtl && !text.chars().any(is_rtl) {
        return vec![(0..text.len(), false)];
    }
    let base = match rtl {
        true => unicode_bidi::Level::rtl(),
        false => unicode_bidi::Level::ltr(),
    };
    let info = unicode_bidi::BidiInfo::new(text, Some(base));
    let mut out = Vec::new();
    for p in &info.paragraphs {
        let (levels, runs) = info.visual_runs(p, p.range.clone());
        out.extend(runs.into_iter().map(|r| {
            let level = levels[r.start];
            (r, level.is_rtl())
        }));
    }
    out
}

/// `text`, all of one direction, in letters. `face` picks the font for a
/// character, and `font` reads one.
pub fn word(
    text: &str,
    rtl: bool,
    spaced: bool,
    face: &dyn Fn(char) -> usize,
    font: &dyn Fn(usize) -> Option<Rc<Shaper>>,
) -> Word {
    // Parts with one font and one script.
    let mut parts: Vec<(usize, Script, Range<usize>)> = Vec::new();
    for (at, cluster) in text.grapheme_indices(true) {
        let first = cluster.chars().next().unwrap_or(' ');
        let mut id = face(first);
        // Marks are drawn by the font of their letter, or both by one that
        // has them.
        let all = |id: usize| {
            let Some(f) = font(id) else { return false };
            cluster.chars().all(|c| is_unseen(c) || f.has(c))
        };
        if cluster.len() > first.len_utf8() && !all(id) {
            let others = cluster.chars().skip(1).filter(|c| !is_unseen(*c));
            let better = others.map(face).find(|id| all(*id));
            id = better.unwrap_or(id);
        }
        let script = cluster
            .chars()
            .map(|c| c.script())
            .find(|s| !matches!(s, Script::Common | Script::Inherited | Script::Unknown));
        let end = at + cluster.len();
        match parts.last_mut() {
            Some((f, s, r))
                if *f == id && (script.is_none() || *s == Script::Common || script == Some(*s)) =>
            {
                *s = script.unwrap_or(*s);
                r.end = end;
            }
            last => {
                let around = last.map_or(Script::Common, |l| l.1);
                parts.push((id, script.unwrap_or(around), at..end));
            }
        }
    }
    if rtl {
        parts.reverse();
    }
    let mut w = Word::default();
    for (id, script, r) in parts {
        let Some(f) = font(id) else { continue };
        w.width = f.shape(
            id,
            &text[r.clone()],
            r.start,
            script,
            rtl,
            spaced,
            w.width,
            &mut w.letters,
        );
    }
    w
}

/// Where a line may end within a word: the bytes to break before, and
/// whether a hyphen shows there.
pub fn breaks_in(word: &str, any: bool, keep: bool) -> Vec<(usize, bool)> {
    if any {
        let all = word.grapheme_indices(true).skip(1);
        return all.map(|(i, _)| (i, false)).collect();
    }
    let ascii = word.is_ascii();
    let mut out: Vec<(usize, bool)> = Vec::new();
    // Between plain letters as other browsers do it: after a hyphen that
    // isn't a minus sign, and after a question mark.
    let b = word.as_bytes();
    for i in 1..b.len() {
        let (c, next) = (b[i - 1], b[i]);
        let before = i.checked_sub(2).map(|k| b[k]);
        let wordy = |c: u8| c.is_ascii_alphanumeric() || c >= 0x80;
        let fits = match c {
            b'-' if next.is_ascii_digit() => before.is_some_and(|c| c.is_ascii_alphanumeric()),
            b'-' => before.is_some_and(wordy) && wordy(next),
            b'?' => next.is_ascii_alphanumeric(),
            _ => false,
        };
        if fits && word.is_char_boundary(i) {
            out.push((i, false));
        }
    }
    if !ascii {
        let mut before = '\0';
        let more = unicode_linebreak::linebreaks(word);
        let mut chars = word.char_indices().peekable();
        for (i, _) in more {
            while let Some((at, c)) = chars.next_if(|(at, _)| *at < i) {
                debug_assert!(at < i);
                before = c;
            }
            let next = chars.peek().map(|c| c.1);
            let Some(next) = next.filter(|_| i < word.len()) else {
                continue;
            };
            if before.is_ascii() && next.is_ascii() {
                continue;
            }
            let letters = before.is_alphabetic() && next.is_alphabetic();
            if keep && letters {
                continue;
            }
            out.push((i, before == '\u{ad}'));
        }
        out.sort_unstable();
        out.dedup();
    }
    out
}
