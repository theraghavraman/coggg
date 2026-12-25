//! Fonts a page brings along with `@font-face` (2.3).
//!
//! The browser crate fetches and unpacks the files; this module picks the
//! file for each text the way CSS Fonts does (family, slant, weight, range of
//! characters), measures and kerns its letters and draws them. The files are
//! read with `ttf-parser`; the shapes are filled here.

use crate::css::FontFaceRule;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock, Weak};
use ttf_parser::{Face, GlyphId, OutlineBuilder, Tag};

/// Ids of faces that come with pages start here (see [`crate::text`]).
pub const WEB_FACES: usize = 1 << 24;

/// A font file, checked and unpacked.
#[derive(Debug)]
pub struct FontData {
    bytes: Vec<u8>,
    upem: f32,
    /// Heights above and below the baseline, and the gap between lines, in
    /// parts of the font's size.
    ascent: f32,
    descent: f32,
    gap: f32,
    /// The weights a variable font can take.
    weights: Option<(f32, f32)>,
}

impl FontData {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Read a TrueType or OpenType file.
    pub fn parse(bytes: Vec<u8>) -> Result<FontData, String> {
        let face = Face::parse(&bytes, 0).map_err(|e| e.to_string())?;
        let upem = face.units_per_em() as f32;
        if upem < 16.0 || face.number_of_glyphs() == 0 {
            return Err("the font is damaged".into());
        }
        let sane = |v: i16| (v as f32 / upem).clamp(-4.0, 4.0);
        let weights = face
            .variation_axes()
            .into_iter()
            .find(|a| a.tag == Tag::from_bytes(b"wght"))
            .map(|a| (a.min_value, a.max_value));
        Ok(FontData {
            upem,
            ascent: sane(face.ascender()),
            descent: -sane(face.descender()),
            gap: sane(face.line_gap()).max(0.0),
            weights,
            bytes,
        })
    }
}

/// A font file as one text uses it.
#[derive(Debug)]
pub struct Cut {
    pub id: usize,
    data: Arc<FontData>,
    /// Weight to set on a variable font.
    weight: Option<f32>,
    /// Made bolder here, because the family has no bold.
    embolden: bool,
    /// Slanted here, because the family has no italic.
    pub slant: bool,
    /// Characters it is for; empty means all.
    ranges: Vec<(u32, u32)>,
}

/// A drawn character: its size and place in whole pixels, and how much of
/// each pixel it covers.
#[derive(Clone, Debug, Default)]
pub struct Glyph {
    /// From the pen to the left edge.
    pub x: i32,
    /// From the baseline up to the bottom edge.
    pub y: i32,
    pub width: usize,
    pub height: usize,
    pub coverage: Vec<u8>,
}

/// A piece of a letter's outline, in parts of the font's size, `y` upwards.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

struct Segs {
    k: f32,
    out: Vec<Seg>,
}

impl OutlineBuilder for Segs {
    fn move_to(&mut self, x: f32, y: f32) {
        self.out.push(Seg::Move(x * self.k, y * self.k));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.out.push(Seg::Line(x * self.k, y * self.k));
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        let k = self.k;
        self.out.push(Seg::Quad(a * k, b * k, x * k, y * k));
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        let k = self.k;
        self.out
            .push(Seg::Cubic(a * k, b * k, c * k, d * k, x * k, y * k));
    }
    fn close(&mut self) {
        self.out.push(Seg::Close);
    }
}

/// A letter as `face` draws it, `scale` pixels for each of its units.
pub(crate) fn draw(face: &Face, glyph: u16, scale: f32) -> Option<Glyph> {
    let mut lines = Lines {
        scale,
        ..Default::default()
    };
    face.outline_glyph(GlyphId(glyph), &mut lines)?;
    lines.fill()
}

/// The shape of a letter in `face`.
pub(crate) fn outline(face: &Face, glyph: u16) -> Vec<Seg> {
    let mut segs = Segs {
        k: 1.0 / (face.units_per_em() as f32).max(16.0),
        out: Vec::new(),
    };
    face.outline_glyph(GlyphId(glyph), &mut segs);
    segs.out
}

impl Cut {
    fn covers(&self, c: char) -> bool {
        let c = c as u32;
        self.ranges.is_empty() || self.ranges.iter().any(|r| r.0 <= c && c <= r.1)
    }

    fn with<T>(&self, f: impl FnOnce(&Face) -> T) -> Option<T> {
        let mut face = Face::parse(&self.data.bytes, 0).ok()?;
        if let Some(w) = self.weight {
            face.set_variation(Tag::from_bytes(b"wght"), w);
        }
        Some(f(&face))
    }

    /// The file, and the weight set on it, to read its rules from.
    pub fn source(&self) -> (Arc<FontData>, Option<f32>) {
        (self.data.clone(), self.weight)
    }

    /// The letter it draws for `c`; 0 is the one for what it lacks.
    pub fn glyph(&self, c: char) -> u16 {
        self.with(|f| f.glyph_index(c).map_or(0, |g| g.0))
            .unwrap_or(0)
    }

    pub fn has(&self, c: char) -> bool {
        self.with(|f| f.glyph_index(c).is_some()).unwrap_or(false)
    }

    /// Width of `c` in parts of the font's size.
    pub fn advance(&self, c: char) -> f32 {
        self.with(|f| {
            let g = f.glyph_index(c).unwrap_or(GlyphId(0));
            f.glyph_hor_advance(g).unwrap_or(0) as f32 / self.data.upem
        })
        .unwrap_or(0.0)
    }

    /// How much closer (or further apart) `b` goes when it follows `a`, in
    /// parts of the font's size.
    pub fn kern(&self, a: char, b: char) -> f32 {
        self.with(|f| {
            let (Some(a), Some(b)) = (f.glyph_index(a), f.glyph_index(b)) else {
                return 0;
            };
            pair_kern(f, a, b).unwrap_or(0)
        })
        .unwrap_or(0) as f32
            / self.data.upem
    }

    /// The shape of a letter, in parts of the font's size.
    pub fn outline(&self, glyph: u16) -> Vec<Seg> {
        self.with(|f| outline(f, glyph)).unwrap_or_default()
    }

    /// Draw a letter at `px` pixels.
    pub fn draw(&self, glyph: u16, px: f32) -> Glyph {
        self.with(|f| {
            let mut glyph = draw(f, glyph, px / self.data.upem)?;
            if self.embolden {
                embolden(&mut glyph, px / 24.0);
            }
            Some(glyph)
        })
        .flatten()
        .unwrap_or_default()
    }
}

/// The adjustment between two letters: from the font's `GPOS` table, or its
/// older `kern` table.
fn pair_kern(face: &Face, a: GlyphId, b: GlyphId) -> Option<i16> {
    use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
    if let Some(gpos) = face.tables().gpos {
        let script = [b"latn", b"DFLT"]
            .into_iter()
            .find_map(|t| gpos.scripts.find(Tag::from_bytes(t)))
            .or_else(|| gpos.scripts.get(0));
        let features = script.and_then(|s| s.default_language.or_else(|| s.languages.get(0)));
        let kern = features?.feature_indices.into_iter().find_map(|i| {
            let f = gpos.features.get(i)?;
            (f.tag == Tag::from_bytes(b"kern")).then_some(f)
        });
        if let Some(kern) = kern {
            for i in kern.lookup_indices {
                let Some(lookup) = gpos.lookups.get(i) else {
                    continue;
                };
                for sub in lookup.subtables.into_iter::<PositioningSubtable>() {
                    let PositioningSubtable::Pair(pair) = sub else {
                        continue;
                    };
                    let Some(at) = pair.coverage().get(a) else {
                        continue;
                    };
                    let value = match pair {
                        PairAdjustment::Format1 { sets, .. } => sets.get(at).and_then(|s| s.get(b)),
                        PairAdjustment::Format2 {
                            classes, matrix, ..
                        } => matrix.get((classes.0.get(a), classes.1.get(b))),
                    };
                    // The first subtable that knows the pair decides.
                    if let Some((first, _)) = value {
                        return Some(first.x_advance);
                    }
                }
            }
            return Some(0);
        }
    }
    let kern = face.tables().kern?;
    kern.subtables
        .into_iter()
        .filter(|t| t.horizontal && !t.variable)
        .find_map(|t| t.glyphs_kerning(a, b))
}

/// Smear a glyph to the right by `by` pixels.
fn embolden(g: &mut Glyph, by: f32) {
    let extra = by.ceil() as usize;
    if extra == 0 || g.width == 0 {
        return;
    }
    let width = g.width + extra;
    let mut out = vec![0u8; width * g.height];
    for y in 0..g.height {
        let row = &g.coverage[y * g.width..][..g.width];
        for (x, &c) in row.iter().enumerate() {
            for k in 0..=extra {
                let part = (by - k as f32 + 1.0).clamp(0.0, 1.0);
                let o = &mut out[y * width + x + k];
                *o = (*o).max((c as f32 * part) as u8);
            }
        }
    }
    (g.width, g.coverage) = (width, out);
}

/// A glyph's outline as straight lines, in pixels, up being positive.
#[derive(Default)]
struct Lines {
    scale: f32,
    start: (f32, f32),
    at: (f32, f32),
    lines: Vec<((f32, f32), (f32, f32))>,
}

/// Largest glyph drawn, in pixels on a side.
const MAX_SIDE: f32 = 4096.0;

impl Lines {
    fn scaled(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.scale, y * self.scale)
    }

    fn to(&mut self, p: (f32, f32)) {
        self.lines.push((self.at, p));
        self.at = p;
    }

    /// Steps for a curve whose control points are `size` pixels apart.
    fn steps(size: f32) -> usize {
        (size.sqrt() * 1.5).clamp(2.0, 48.0) as usize
    }

    /// Fill the outline: each line adds the area to its right, with a sign
    /// for its direction (the accumulation method of Raph Levien's font-rs).
    fn fill(&self) -> Option<Glyph> {
        let points = self.lines.iter().flat_map(|l| [l.0, l.1]);
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (x, y) in points {
            if !x.is_finite() || !y.is_finite() {
                return None;
            }
            (x0, x1) = (x0.min(x), x1.max(x));
            (y0, y1) = (y0.min(y), y1.max(y));
        }
        if self.lines.is_empty() || x1 - x0 > MAX_SIDE || y1 - y0 > MAX_SIDE {
            return None;
        }
        let (left, bottom, top) = (x0.floor(), y0.floor(), y1.ceil());
        let width = (x1.ceil() - left).max(1.0) as usize;
        let height = (top - bottom).max(1.0) as usize;
        // Two columns more, so nothing runs into the next row.
        let stride = width + 2;
        let mut area = vec![0.0f32; stride * height];
        for &(a, b) in &self.lines {
            let flip = |p: (f32, f32)| (p.0 - left, top - p.1);
            let (a, b) = (flip(a), flip(b));
            if a.1 == b.1 {
                continue;
            }
            let (sign, a, b) = if a.1 < b.1 { (1.0, a, b) } else { (-1.0, b, a) };
            let slope = (b.0 - a.0) / (b.1 - a.1);
            let mut x = a.0;
            for y in a.1.max(0.0) as usize..(b.1.ceil() as usize).min(height) {
                let row = &mut area[y * stride..][..stride];
                let dy = (y as f32 + 1.0).min(b.1) - (y as f32).max(a.1);
                let next = x + slope * dy;
                line_in_row(row, x, next, dy * sign);
                x = next;
            }
        }
        let mut coverage = Vec::with_capacity(width * height);
        for row in area.chunks_exact(stride) {
            let mut sum = 0.0;
            for v in &row[..width] {
                sum += v;
                coverage.push((sum.abs().min(1.0) * 255.0 + 0.5) as u8);
            }
        }
        Some(Glyph {
            x: left as i32,
            y: bottom as i32,
            width,
            height,
            coverage,
        })
    }
}

/// A line that crosses `d` of a row's height while going from `a` to `b`.
fn line_in_row(row: &mut [f32], a: f32, b: f32, d: f32) {
    let mut add = |i: usize, v: f32| {
        if let Some(c) = row.get_mut(i) {
            *c += v;
        }
    };
    let (x0, x1) = (a.min(b).max(0.0), a.max(b).max(0.0));
    let first = x0.floor();
    let (i0, i1) = (first as usize, x1.ceil() as usize);
    if i1 <= i0 + 1 {
        let middle = 0.5 * (x0 + x1) - first;
        add(i0, d - d * middle);
        add(i0 + 1, d * middle);
        return;
    }
    let s = 1.0 / (x1 - x0);
    let into = x0 - first;
    let start = 0.5 * s * (1.0 - into) * (1.0 - into);
    let out = x1 - x1.ceil() + 1.0;
    let end = 0.5 * s * out * out;
    add(i0, d * start);
    if i1 == i0 + 2 {
        add(i0 + 1, d * (1.0 - start - end));
    } else {
        let second = s * (1.5 - into);
        add(i0 + 1, d * (second - start));
        for i in i0 + 2..i1 - 1 {
            add(i, d * s);
        }
        let last = second + (i1 - i0 - 3) as f32 * s;
        add(i1 - 1, d * (1.0 - last - end));
    }
    add(i1, d * end);
}

impl OutlineBuilder for Lines {
    fn move_to(&mut self, x: f32, y: f32) {
        self.start = self.scaled(x, y);
        self.at = self.start;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.to(self.scaled(x, y));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, b, c) = (self.at, self.scaled(x1, y1), self.scaled(x, y));
        let size = (a.0 - b.0).abs() + (a.1 - b.1).abs() + (b.0 - c.0).abs() + (b.1 - c.1).abs();
        let n = Self::steps(size);
        for i in 1..n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let at = |a: f32, b: f32, c: f32| u * u * a + 2.0 * u * t * b + t * t * c;
            self.to((at(a.0, b.0, c.0), at(a.1, b.1, c.1)));
        }
        self.to(c);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let a = self.at;
        let (b, c, d) = (self.scaled(x1, y1), self.scaled(x2, y2), self.scaled(x, y));
        let far = |p: (f32, f32), q: (f32, f32)| (p.0 - q.0).abs() + (p.1 - q.1).abs();
        let n = Self::steps(far(a, b) + far(b, c) + far(c, d));
        for i in 1..n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let at = |a: f32, b: f32, c: f32, d: f32| {
                u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
            };
            self.to((at(a.0, b.0, c.0, d.0), at(a.1, b.1, c.1, d.1)));
        }
        self.to(d);
    }

    fn close(&mut self) {
        self.to(self.start);
    }
}

/// The files that draw one family in one weight and slant.
#[derive(Debug)]
pub struct WebFont {
    pub id: u32,
    pub cuts: Vec<Arc<Cut>>,
}

impl WebFont {
    /// The file that draws `c`, if one has it.
    pub fn cut_for(&self, c: char) -> Option<&Arc<Cut>> {
        self.cuts.iter().find(|k| k.covers(c) && k.has(c))
    }

    /// The file lines are measured by: the one with the space.
    pub fn first(&self) -> &Cut {
        let first = self.cuts.iter().find(|k| k.covers(' '));
        first.unwrap_or(&self.cuts[0])
    }

    /// Heights above and below the baseline in parts of the font's size.
    pub fn heights(&self) -> (f32, f32) {
        let d = &self.first().data;
        (d.ascent, d.descent)
    }

    /// `line-height: normal` in parts of the font's size.
    pub fn line(&self) -> f32 {
        let d = &self.first().data;
        d.ascent + d.descent + d.gap
    }
}

/// The fonts in use, by id. A page owns its fonts; when it goes, they do.
#[derive(Default)]
struct InUse {
    fonts: HashMap<u32, Weak<WebFont>>,
    cuts: HashMap<usize, Weak<Cut>>,
}

static IN_USE: RwLock<Option<InUse>> = RwLock::new(None);
static NEXT_FONT: AtomicU32 = AtomicU32::new(1);
static NEXT_CUT: AtomicUsize = AtomicUsize::new(WEB_FACES);

fn register(font: &Arc<WebFont>) {
    let mut lock = IN_USE.write().unwrap_or_else(|e| e.into_inner());
    let all = lock.get_or_insert_with(InUse::default);
    all.fonts.retain(|_, f| f.strong_count() > 0);
    all.cuts.retain(|_, c| c.strong_count() > 0);
    all.fonts.insert(font.id, Arc::downgrade(font));
    for c in &font.cuts {
        all.cuts.insert(c.id, Arc::downgrade(c));
    }
}

/// The font with this id, unless its page is gone.
pub fn font(id: u32) -> Option<Arc<WebFont>> {
    let lock = IN_USE.read().unwrap_or_else(|e| e.into_inner());
    lock.as_ref()?.fonts.get(&id)?.upgrade()
}

pub fn cut(id: usize) -> Option<Arc<Cut>> {
    let lock = IN_USE.read().unwrap_or_else(|e| e.into_inner());
    lock.as_ref()?.cuts.get(&id)?.upgrade()
}

/// A font file to fetch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontWanted {
    /// Which `@font-face` rule it is for (see [`WebFonts::arrived`]).
    pub rule: usize,
    /// The address as written, and the style sheet it is written in (`None`
    /// for a `<style>` element, where it counts from the page).
    pub src: String,
    pub sheet: Option<String>,
}

#[derive(Clone, Debug)]
enum State {
    /// The source to try next.
    Untried(usize),
    Loading(usize),
    Loaded(Arc<FontData>),
    Failed,
}

#[derive(Clone, Debug)]
struct Entry {
    rule: FontFaceRule,
    sheet: Option<String>,
    state: State,
}

/// A weight and slant of a family.
type Want = (String, u16, bool);

/// A page's `@font-face` rules and the files loaded for them.
#[derive(Clone, Debug, Default)]
pub struct WebFonts {
    entries: Vec<Entry>,
    made: HashMap<Want, Option<Arc<WebFont>>>,
    started: usize,
}

/// Most font files loaded for one page.
pub const MAX_PAGE_FONTS: usize = 40;

impl WebFonts {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Take the rules of the sheets in use, keeping what is loaded.
    pub fn set_rules<'a>(
        &mut self,
        rules: impl Iterator<Item = (&'a FontFaceRule, Option<&'a str>)>,
    ) {
        let mut old = std::mem::take(&mut self.entries);
        for (rule, sheet) in rules.take(2000) {
            let known = old
                .iter()
                .position(|e| e.rule == *rule && e.sheet.as_deref() == sheet);
            self.entries.push(match known {
                Some(i) => old.swap_remove(i),
                None => Entry {
                    rule: rule.clone(),
                    sheet: sheet.map(str::to_string),
                    state: State::Untried(0),
                },
            });
        }
        self.made.clear();
    }

    /// How many files are here.
    pub fn loaded(&self) -> usize {
        let here = |e: &&Entry| matches!(e.state, State::Loaded(_));
        self.entries.iter().filter(here).count()
    }

    pub fn has_family(&self, family: &str) -> bool {
        self.entries.iter().any(|e| e.rule.family == family)
    }

    /// The rules for `want`: those of the family that come closest in slant
    /// and weight. Often several, for different characters. Later rules come
    /// first.
    fn closest(&self, want: &Want) -> Vec<usize> {
        let (family, weight, italic) = want;
        let distance = |r: &FontFaceRule| {
            let w = *weight as f32;
            let (low, high) = r.weight;
            let off = if low <= w && w <= high {
                0.0
            } else {
                // Which way to look first depends on the weight wanted.
                let v = if w < low { low } else { high };
                let heavier = v > w;
                let first = match *weight {
                    ..400 => !heavier,
                    400..=500 if heavier => v <= 500.0,
                    400..=500 => false,
                    _ => heavier,
                };
                (v - w).abs() + if first { 0.0 } else { 2000.0 }
            };
            (r.italic != *italic, off)
        };
        let family = |e: &&Entry| e.rule.family == *family;
        let nearer = |a: &(bool, f32), b: &(bool, f32)| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1));
        let best = self
            .entries
            .iter()
            .filter(family)
            .map(|e| distance(&e.rule))
            .min_by(nearer);
        let Some(best) = best else {
            return Vec::new();
        };
        (0..self.entries.len())
            .rev()
            .filter(|&i| family(&&self.entries[i]) && distance(&self.entries[i].rule) == best)
            .collect()
    }

    /// The font that draws `want`, as far as it is loaded.
    pub fn font(&mut self, family: &str, weight: u16, italic: bool) -> Option<Arc<WebFont>> {
        let want = (family.to_string(), weight, italic);
        if let Some(f) = self.made.get(&want) {
            return f.clone();
        }
        let mut cuts = Vec::new();
        for i in self.closest(&want) {
            let e = &self.entries[i];
            let State::Loaded(data) = &e.state else {
                continue;
            };
            let axis = data
                .weights
                .map(|(low, high)| (weight as f32).clamp(low, high));
            let heaviest = data.weights.map_or(e.rule.weight.1, |w| w.1);
            cuts.push(Arc::new(Cut {
                id: NEXT_CUT.fetch_add(1, Ordering::Relaxed),
                data: data.clone(),
                weight: axis,
                embolden: weight >= 600 && heaviest < 600.0,
                slant: italic && !e.rule.italic,
                ranges: e.rule.ranges.clone(),
            }));
        }
        let font = (!cuts.is_empty()).then(|| {
            let id = NEXT_FONT.fetch_add(1, Ordering::Relaxed);
            let font = Arc::new(WebFont { id, cuts });
            register(&font);
            font
        });
        self.made.insert(want, font.clone());
        font
    }

    /// The files to fetch for `text` in `want`. Each is asked for once.
    pub fn wanted(
        &mut self,
        want: &Want,
        text: &std::collections::HashSet<char>,
    ) -> Vec<FontWanted> {
        let mut out = Vec::new();
        for i in self.closest(want) {
            if self.started >= MAX_PAGE_FONTS {
                break;
            }
            let e = &mut self.entries[i];
            let State::Untried(n) = e.state else {
                continue;
            };
            let ranges = &e.rule.ranges;
            let needed = ranges.is_empty()
                || text
                    .iter()
                    .any(|&c| ranges.iter().any(|r| r.0 <= c as u32 && c as u32 <= r.1));
            if !needed {
                continue;
            }
            let Some(src) = e.rule.sources.get(n) else {
                e.state = State::Failed;
                continue;
            };
            out.push(FontWanted {
                rule: i,
                src: src.clone(),
                sheet: e.sheet.clone(),
            });
            e.state = State::Loading(n);
            self.started += 1;
        }
        out
    }

    /// A file from [`WebFonts::wanted`] arrived, or couldn't be used: then
    /// the rule's next source is wanted.
    pub fn arrived(&mut self, wanted: &FontWanted, data: Option<Arc<FontData>>) {
        let entry = self.entries.iter_mut().find(|e| {
            matches!(e.state, State::Loading(n) if e.rule.sources.get(n) == Some(&wanted.src))
                && e.sheet == wanted.sheet
        });
        let Some(e) = entry else {
            return;
        };
        e.state = match (data, &e.state) {
            (Some(d), _) => State::Loaded(d),
            (None, State::Loading(n)) => State::Untried(n + 1),
            _ => State::Failed,
        };
        let family = e.rule.family.clone();
        self.made.retain(|k, _| k.0 != family);
    }
}
