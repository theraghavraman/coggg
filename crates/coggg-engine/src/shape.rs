//! From characters to the letters a font draws for them: Arabic letters that
//! join, Hindi vowel signs that stand before their consonant, marks above
//! and below, ligatures. The fonts say how; `rustybuzz` reads that. Here
//! texts are cut into parts of one direction, one script and one font.

use crate::style::visual::LineBreak;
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
    pub(crate) fn get(&self) -> &[u8] {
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

/// Between which letters a line may end.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    /// `line-break: anywhere`: between any two.
    pub any: bool,
    /// `word-break: break-all`: letters count as Chinese ones.
    pub all: bool,
    /// `word-break: keep-all`: between no two letters.
    pub keep: bool,
    pub strictness: LineBreak,
    /// The text is said to be Chinese or Japanese.
    pub cjk: bool,
}

impl Rules {
    pub const USUAL: Rules = Rules {
        any: false,
        all: false,
        keep: false,
        strictness: LineBreak::Auto,
        cjk: false,
    };

    /// The letter whose rules `c` follows.
    fn stand_in(&self, c: char) -> char {
        use LineBreak as L;
        const PLAIN: char = '字';
        if self.all && c.is_alphanumeric() {
            return PLAIN;
        }
        let easy = matches!(self.strictness, L::Loose | L::Normal);
        let loose = self.strictness == L::Loose;
        match c {
            // Small kana and the sign that makes a vowel long.
            'ぁ'
            | 'ぃ'
            | 'ぅ'
            | 'ぇ'
            | 'ぉ'
            | 'っ'
            | 'ゃ'
            | 'ゅ'
            | 'ょ'
            | 'ゎ'
            | 'ゕ'
            | 'ゖ'
            | 'ァ'
            | 'ィ'
            | 'ゥ'
            | 'ェ'
            | 'ォ'
            | 'ッ'
            | 'ャ'
            | 'ュ'
            | 'ョ'
            | 'ヮ'
            | 'ヵ'
            | 'ヶ'
            | 'ー'
            | '\u{31f0}'..='\u{31ff}'
            | '\u{ff67}'..='\u{ff70}'
                if easy =>
            {
                PLAIN
            }
            // Dashes of theirs.
            '\u{301c}' | '\u{30a0}' if easy && self.cjk => PLAIN,
            '\u{2010}' | '\u{2013}' if easy && self.cjk => PLAIN,
            // Signs that repeat a letter, and dots that belong together.
            '々' | '〻' | 'ゝ' | 'ゞ' | 'ヽ' | 'ヾ' | '\u{2025}' | '\u{2026}' if loose => {
                PLAIN
            }
            // Points in the middle, exclamation marks, and what stands
            // before or after a number.
            '・' | '：' | '；' | '･' | '‼' | '⁇' | '⁈' | '⁉' | '！' | '？' | '\u{b0}' | '‰'
            | '′' | '″' | '℃' | '％' | '￠' | '%' | '\u{a2}' | '№' | '￡' | '￥' | '＄' | '€'
            | '$' | '\u{a3}' | '\u{a5}' | '±'
                if loose && self.cjk =>
            {
                PLAIN
            }
            c => c,
        }
    }
}

/// Where a line may end within a word: the bytes to break before, and
/// whether a hyphen shows there.
pub fn breaks_in(word: &str, r: &Rules) -> Vec<(usize, bool)> {
    if r.any {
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
    if ascii && !r.all {
        return out;
    }
    // By the rules of Unicode (UAX #14), with some letters taken for others.
    let mut like = String::with_capacity(word.len());
    let mut from: std::collections::HashMap<usize, usize> = Default::default();
    for (i, c) in word.char_indices() {
        from.insert(like.len(), i);
        like.push(r.stand_in(c));
    }
    for (at, _) in unicode_linebreak::linebreaks(&like) {
        let Some(&i) = from.get(&at).filter(|i| **i > 0) else {
            continue;
        };
        let (Some(before), Some(next)) = (word[..i].chars().next_back(), word[i..].chars().next())
        else {
            continue;
        };
        if !r.all && before.is_ascii() && next.is_ascii() {
            continue;
        }
        if r.keep && before.is_alphanumeric() && next.is_alphanumeric() {
            continue;
        }
        out.push((i, before == '\u{ad}'));
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Whether a line may end between a letter and a picture beside it.
pub fn breaks_beside_box(c: char, before: bool) -> bool {
    // A no-break space does not hold a picture or other box to the text
    // beside it (CSS Text 3, 5.1), as narrower joiners do.
    if c.is_ascii_alphanumeric() || c == '\u{a0}' {
        return true;
    }
    let pair = match before {
        true => format!("{c}字"),
        false => format!("字{c}"),
    };
    let at = pair.char_indices().nth(1).map_or(0, |c| c.0);
    let fits = unicode_linebreak::linebreaks(&pair).any(|(i, _)| i == at);
    fits
}

/// A Chinese or Japanese letter or sign, which stands without spaces.
pub fn is_wide(c: char) -> bool {
    matches!(c as u32,
        0x2E80..=0x303E | 0x3041..=0x3130 | 0x3190..=0x31FF | 0x3220..=0x3247 | 0x3250..=0x4DBF
        | 0x4E00..=0xA4CF | 0xF900..=0xFAFF | 0xFE30..=0xFE6F | 0xFF01..=0xFF9F | 0xFFE0..=0xFFE6
        | 0x20000..=0x3FFFD)
}
