//! The page's rendered text, in document order, with where each character
//! is drawn. Built from the layout tree, so it contains exactly the text
//! that is painted: `display: none` and visually hidden elements are not in
//! it, and image alt text is not either.
//!
//! The text is split into runs, one per block of inline content. Within a
//! run, line boxes are joined back the way the source had them: a space for
//! a wrap at a space, a newline for `<br>` or a preserved newline (`pre`),
//! nothing for a word split across lines. That makes a run's characters,
//! and so a [`TextPos`], independent of where lines wrap: a selection made
//! in a wide window covers the same text after a resize or an image load.
//!
//! Used by text selection (positions, highlight rectangles, copied text)
//! and by find in page.

use crate::dom::NodeId;
use crate::layout::{BoxKind, LayoutBox, LayoutTree, LineEnd, Rect};
use crate::text::{FontSpec, TextMeasurer};

/// A position between two characters of the page text: the run (named by
/// the text node its first fragment came from, which survives re-layout)
/// and a character offset into it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextPos {
    pub key: NodeId,
    pub offset: usize,
}

#[derive(Clone, Debug)]
struct Frag {
    rect: Rect,
    font: FontSpec,
    text: String,
    owner: NodeId,
}

#[derive(Clone, Debug)]
struct Line {
    rect: Rect,
    /// First char of this line in the run.
    start: usize,
    /// Fragments of this line (indexes into `Run::frags`).
    frags: std::ops::Range<usize>,
}

const INSERTED: (u32, u32) = (u32::MAX, 0);

/// One block's text.
#[derive(Clone, Debug)]
pub struct Run {
    pub key: NodeId,
    pub chars: Vec<char>,
    /// Per char: its fragment, and the byte it begins at there; `INSERTED`
    /// for a character inserted where a line wrapped. A page has many.
    origin: Vec<(u32, u32)>,
    frags: Vec<Frag>,
    lines: Vec<Line>,
    pub top: f32,
    pub bottom: f32,
    pub line_height: f32,
    /// The table row and cell the run is in (numbered in document order),
    /// so copied tables keep their rows: a tab between cells, a newline
    /// between rows.
    cell: Option<(usize, usize)>,
}

impl Run {
    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }
}

#[derive(Clone, Debug, Default)]
pub struct TextMap {
    pub runs: Vec<Run>,
}

/// The text of a layout, put together when it is first asked for (4.0).
#[derive(Debug)]
pub struct TextOf {
    layout: std::sync::Arc<LayoutTree>,
    map: std::cell::OnceCell<TextMap>,
}

impl TextOf {
    pub fn new(layout: &std::sync::Arc<LayoutTree>) -> TextOf {
        TextOf {
            layout: layout.clone(),
            map: Default::default(),
        }
    }
}

impl std::ops::Deref for TextOf {
    type Target = TextMap;
    fn deref(&self) -> &TextMap {
        self.map.get_or_init(|| TextMap::build(&self.layout))
    }
}

/// Where `collect` is in the tree: the innermost table row and cell, and
/// counters that number them.
#[derive(Default)]
struct Walk {
    rows: usize,
    cells: usize,
    cell: Option<(usize, usize)>,
}

fn collect(b: &LayoutBox, out: &mut Vec<Run>, w: &mut Walk) {
    // A button's label is not part of the page's text, as in other browsers.
    if b.kind == BoxKind::Button {
        return;
    }
    let saved = w.cell;
    match b.kind {
        BoxKind::TableRow => {
            w.rows += 1;
            w.cell = Some((w.rows, 0));
        }
        BoxKind::TableCell => {
            w.cells += 1;
            // A cell outside a generated row still gets a row of its own.
            let row = match w.cell {
                Some((r, _)) => r,
                None => {
                    w.rows += 1;
                    w.rows
                }
            };
            w.cell = Some((row, w.cells));
        }
        _ => {}
    }
    if !b.lines.is_empty() {
        let mut run = Run {
            key: NodeId(usize::MAX),
            chars: Vec::new(),
            origin: Vec::new(),
            frags: Vec::new(),
            lines: Vec::new(),
            top: f32::INFINITY,
            bottom: f32::NEG_INFINITY,
            line_height: 0.0,
            cell: w.cell.filter(|&(_, c)| c != 0),
        };
        let mut key = None;
        let n = b.lines.len();
        for (li, line) in b.lines.iter().enumerate() {
            let start = run.chars.len();
            let f0 = run.frags.len();
            // In the order they are read.
            let mut parts: Vec<_> = line.fragments.iter().collect();
            parts.sort_by_key(|f| f.order);
            for f in parts {
                if f.image_content.is_some() || f.text.is_empty() {
                    continue;
                }
                key.get_or_insert(f.source);
                let fi = run.frags.len();
                run.frags.push(Frag {
                    rect: f.rect,
                    font: f.font,
                    text: f.text.clone(),
                    owner: f.owner,
                });
                for (bi, c) in f.text.char_indices() {
                    run.chars.push(c);
                    run.origin.push((fi as u32, bi as u32));
                }
            }
            let end = run.chars.len();
            run.lines.push(Line {
                rect: line.rect,
                start,
                frags: f0..run.frags.len(),
            });
            run.top = run.top.min(line.rect.y);
            run.bottom = run.bottom.max(line.rect.bottom());
            run.line_height = run.line_height.max(line.rect.height);
            if li + 1 < n {
                match line.end {
                    LineEnd::Hard => {
                        run.chars.push('\n');
                        run.origin.push(INSERTED);
                    }
                    LineEnd::Wrap | LineEnd::Last if end > start => {
                        run.chars.push(' ');
                        run.origin.push(INSERTED);
                    }
                    _ => {}
                }
            }
        }
        if let Some(k) = key {
            run.key = k;
            out.push(run);
        }
    }
    for c in &b.children {
        collect(c, out, w);
    }
    w.cell = saved;
}

impl TextMap {
    pub fn build(layout: &LayoutTree) -> TextMap {
        let mut runs = Vec::new();
        if let Some(root) = &layout.root {
            collect(root, &mut runs, &mut Walk::default());
        }
        TextMap { runs }
    }

    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    /// Run index and clamped offset of a position, if its run still exists.
    pub fn resolve(&self, p: TextPos) -> Option<(usize, usize)> {
        let i = self.runs.iter().position(|r| r.key == p.key)?;
        Some((i, p.offset.min(self.runs[i].chars.len())))
    }

    fn pos(&self, run: usize, offset: usize) -> TextPos {
        TextPos {
            key: self.runs[run].key,
            offset,
        }
    }

    /// The first and last positions of the page text (Select All).
    pub fn all(&self) -> Option<(TextPos, TextPos)> {
        let last = self.runs.len().checked_sub(1)?;
        Some((self.pos(0, 0), self.pos(last, self.runs[last].chars.len())))
    }

    /// `a` and `b` in document order, resolved. `None` if either run is gone
    /// or the range is empty.
    pub fn ordered(&self, a: TextPos, b: TextPos) -> Option<((usize, usize), (usize, usize))> {
        let (ra, rb) = (self.resolve(a)?, self.resolve(b)?);
        let (s, e) = if ra <= rb { (ra, rb) } else { (rb, ra) };
        (s != e).then_some((s, e))
    }

    /// Char x positions (boundaries) of a fragment, from its left edge.
    fn boundaries(f: &Frag, measurer: &dyn TextMeasurer) -> Vec<(usize, f32)> {
        measurer.stops(&f.text, &f.font)
    }

    /// The text position closest to document point (`x`, `y`): the nearest
    /// line vertically, then the nearest character boundary on it. Points
    /// beside a line select its start or end, as in other browsers.
    pub fn position_at(&self, x: f32, y: f32, measurer: &dyn TextMeasurer) -> Option<TextPos> {
        let mut best: Option<(f32, f32, usize, usize)> = None; // (dy, dx, run, line)
        for (ri, run) in self.runs.iter().enumerate() {
            for (li, line) in run.lines.iter().enumerate() {
                if line.frags.is_empty() {
                    continue;
                }
                let frags = || run.frags[line.frags.clone()].iter();
                let top = line.rect.y;
                let bottom = line.rect.bottom();
                let dy = if y < top {
                    top - y
                } else if y > bottom {
                    y - bottom
                } else {
                    0.0
                };
                let l = frags().map(|f| f.rect.x).fold(f32::INFINITY, f32::min);
                let r = frags().map(|f| f.rect.right()).fold(0.0, f32::max);
                let dx = if x < l {
                    l - x
                } else if x > r {
                    x - r
                } else {
                    0.0
                };
                let better = match best {
                    None => true,
                    Some((bdy, bdx, ..)) => dy < bdy - 0.01 || (dy - bdy).abs() <= 0.01 && dx < bdx,
                };
                if better {
                    best = Some((dy, dx, ri, li));
                }
            }
        }
        let (_, _, ri, li) = best?;
        let run = &self.runs[ri];
        let line = &run.lines[li];
        // Above all the text: its start; below it: its end.
        if ri == 0 && y < line.rect.y && li == 0 {
            return Some(self.pos(0, 0));
        }
        if ri + 1 == self.runs.len() && li + 1 == run.lines.len() && y > line.rect.bottom() {
            return Some(self.pos(ri, run.chars.len()));
        }
        let mut best_off = line.start;
        let mut best_d = f32::INFINITY;
        for fi in line.frags.clone() {
            let f = &run.frags[fi];
            for (bi, bx) in Self::boundaries(f, measurer) {
                let d = (f.rect.x + bx - x).abs();
                if d < best_d {
                    best_d = d;
                    best_off = self.offset_of(ri, fi, bi);
                }
            }
        }
        Some(self.pos(ri, best_off))
    }

    /// Run char offset of byte `bi` in fragment `fi`.
    fn offset_of(&self, ri: usize, fi: usize, bi: usize) -> usize {
        let run = &self.runs[ri];
        let mut last_end = None;
        for (ci, ((f, from), c)) in run.origin.iter().zip(&run.chars).enumerate() {
            if *f as usize == fi {
                if *from as usize == bi {
                    return ci;
                }
                if *from as usize + c.len_utf8() == bi {
                    last_end = Some(ci + 1);
                }
            }
        }
        last_end.unwrap_or(0)
    }

    /// Highlight rectangles for the text between two positions: one per
    /// fragment piece, in document order.
    pub fn rects(&self, a: TextPos, b: TextPos, measurer: &dyn TextMeasurer) -> Vec<Rect> {
        let Some(((r0, o0), (r1, o1))) = self.ordered(a, b) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for ri in r0..=r1 {
            let run = &self.runs[ri];
            let s = if ri == r0 { o0 } else { 0 };
            let e = if ri == r1 { o1 } else { run.chars.len() };
            out.extend(self.run_rects(ri, s, e, measurer));
        }
        out
    }

    /// Rectangles for chars `s..e` of run `ri`.
    pub(crate) fn run_rects(
        &self,
        ri: usize,
        s: usize,
        e: usize,
        measurer: &dyn TextMeasurer,
    ) -> Vec<Rect> {
        let run = &self.runs[ri];
        let mut pieces: Vec<(usize, usize, usize)> = Vec::new();
        for ((fi, from), c) in run.origin[s..e].iter().zip(&run.chars[s..e]) {
            if *fi == INSERTED.0 {
                continue;
            }
            let (fi, from) = (*fi as usize, *from as usize);
            let to = from + c.len_utf8();
            match pieces.last_mut() {
                Some(p) if p.0 == fi => p.2 = to,
                _ => pieces.push((fi, from, to)),
            }
        }
        pieces
            .into_iter()
            .map(|(fi, bs, be)| {
                let f = &run.frags[fi];
                let stops = measurer.stops(&f.text, &f.font);
                let at = |b: usize| stops.iter().find(|s| s.0 == b).map_or(0.0, |s| s.1);
                let (a, b) = (at(bs), at(be));
                let (x0, x1) = (a.min(b), a.max(b));
                Rect::new(f.rect.x + x0, f.rect.y, (x1 - x0).max(1.0), f.rect.height)
            })
            .collect()
    }

    /// The element holding char `offset` of run `ri` (for find results).
    pub(crate) fn owner_at(&self, ri: usize, offset: usize) -> Option<NodeId> {
        let run = &self.runs[ri];
        let mut frags = run.origin[offset..].iter().map(|o| o.0);
        let first = frags.find(|fi| *fi != INSERTED.0)?;
        Some(run.frags[first as usize].owner)
    }

    /// The text between two positions, as it would be copied: runs joined
    /// by a newline, or a blank line where blocks are visibly apart (between
    /// paragraphs); line breaks and indentation inside `pre` kept. Table
    /// cells of one row are joined by a tab and rows by a newline, so a
    /// copied table pastes into a spreadsheet as a table.
    pub fn text(&self, a: TextPos, b: TextPos) -> String {
        let Some(((r0, o0), (r1, o1))) = self.ordered(a, b) else {
            return String::new();
        };
        let mut out = String::new();
        let mut prev: Option<&Run> = None;
        for (i, run) in self.runs[r0..=r1].iter().enumerate() {
            let ri = r0 + i;
            let s = if ri == r0 { o0 } else { 0 };
            let e = if ri == r1 { o1 } else { run.chars.len() };
            if let Some(p) = prev {
                match (p.cell, run.cell) {
                    // Next cell of the same table row.
                    (Some((pr, pc)), Some((r, c))) if pr == r && pc != c => out.push('\t'),
                    // Next row, or more text in the same cell.
                    (Some(_), Some(_)) => out.push('\n'),
                    _ => {
                        let gap = run.top - p.bottom;
                        let lh = p.line_height.max(run.line_height);
                        out.push_str(if gap > lh * 0.5 { "\n\n" } else { "\n" });
                    }
                }
            }
            out.extend(&run.chars[s..e]);
            prev = Some(run);
        }
        out
    }

    /// The word around a position (double-click), or `None` off a word.
    pub fn word_at(&self, p: TextPos) -> Option<(TextPos, TextPos)> {
        let (ri, off) = self.resolve(p)?;
        let chars = &self.runs[ri].chars;
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        // Prefer the char after the position, then the one before.
        let at = if off < chars.len() && is_word(chars[off]) {
            off
        } else if off > 0 && is_word(chars[off - 1]) {
            off - 1
        } else {
            return None;
        };
        let mut s = at;
        while s > 0 && is_word(chars[s - 1]) {
            s -= 1;
        }
        let mut e = at;
        while e < chars.len() && is_word(chars[e]) {
            e += 1;
        }
        Some((self.pos(ri, s), self.pos(ri, e)))
    }

    /// True when document point (`x`, `y`) is over painted text.
    pub fn over_text(&self, x: f32, y: f32) -> bool {
        self.runs
            .iter()
            .flat_map(|r| r.frags.iter())
            .any(|f| f.rect.contains(x, y))
    }
}
