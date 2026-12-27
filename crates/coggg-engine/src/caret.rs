//! Where a caret can stand (4.1).
//!
//! Text that is edited in a page is reached by places in the document: a
//! text and a number of UTF-16 units into it, or an element and a number of
//! children. On the screen a caret stands between two letters of a line. The
//! layout knows the letters it shows, but not where each comes from: spaces
//! have become one, or none, and `text-transform` has changed others. This
//! module puts the two next to each other again ([`Rows`]), and moves a
//! caret about: by letters, words and lines, and to a point.
//!
//! [`Rows::of`] looks at one element that is edited, or at the whole page.

use crate::dom::{Document, NodeData, NodeId};
use crate::layout::{LayoutBox, LayoutTree, LineEnd, Rect};
use crate::style::{Styles, TextAlign};
use crate::text::TextMeasurer;
use std::collections::HashMap;

/// A place in the document, as scripts name it. `up`: at the end of a line
/// that goes on below, not at the beginning of the next, which is the same
/// place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Spot {
    pub node: NodeId,
    pub at: usize,
    pub up: bool,
}

impl Spot {
    pub fn new(node: NodeId, at: usize) -> Spot {
        Spot {
            node,
            at,
            up: false,
        }
    }

    fn same(&self, o: &Spot) -> bool {
        (self.node, self.at) == (o.node, o.at)
    }
}

/// One place a caret can stand in a line.
#[derive(Clone, Copy, Debug)]
struct Stop {
    node: NodeId,
    at: usize,
    x: f32,
    y: f32,
    height: f32,
    /// There is something between this one and the one before it.
    apart: bool,
    /// The letter after it.
    next: Option<char>,
}

/// One line.
#[derive(Clone, Debug)]
struct Row {
    rect: Rect,
    /// The line below goes on with the same text.
    goes_on: bool,
    /// The block it is in.
    block: NodeId,
    stops: std::ops::Range<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct Rows {
    rows: Vec<Row>,
    stops: Vec<Stop>,
}

/// How far to go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Letter,
    Word,
    /// A line up or down.
    Line,
    /// To the end of the line.
    LineEnd,
    /// To the end of the paragraph.
    Block,
    /// To the end of all there is.
    All,
}

impl Document {
    /// Whether what is in `n` can be edited.
    pub fn is_editable(&self, n: NodeId) -> bool {
        self.editing(n).is_some()
    }

    /// The `contenteditable` that counts for `n`: `None` where nothing can be
    /// edited, else whether only plain text can.
    fn editing(&self, n: NodeId) -> Option<bool> {
        let mut at = Some(n);
        while let Some(n) = at {
            if let Some(v) = self.element(n).and_then(|e| e.attr("contenteditable")) {
                if v.eq_ignore_ascii_case("plaintext-only") {
                    return Some(true);
                }
                if v.is_empty() || v.eq_ignore_ascii_case("true") {
                    return Some(false);
                }
                if v.eq_ignore_ascii_case("false") {
                    return None;
                }
            }
            at = self.parent(n);
        }
        (self.state.design && self.is_attached(n)).then_some(false)
    }

    /// The outermost element that is edited together with `n`: it has the
    /// keyboard while someone types in it.
    pub fn editing_host(&self, n: NodeId) -> Option<NodeId> {
        self.editing(n)?;
        let mut host = None;
        let mut at = Some(n);
        while let Some(n) = at.filter(|n| self.is_editable(*n)) {
            if self.element(n).is_some() {
                host = Some(n);
            }
            at = self.parent(n);
        }
        host
    }

    /// Whether only plain text can be typed into `host`.
    pub fn edits_plainly(&self, host: NodeId) -> bool {
        self.editing(host) == Some(true)
    }

    /// Which of its parent's children `n` is.
    pub fn place_in_parent(&self, n: NodeId) -> Option<(NodeId, usize)> {
        let p = self.parent(n)?;
        let list = &self.node(p).children;
        Some((p, list.iter().position(|c| *c == n)?))
    }
}

/// Follows a text through the lines it is shown in.
pub(crate) struct Trail {
    /// Each character of the text, and the UTF-16 units before it.
    chars: Vec<(char, usize)>,
    len: usize,
    i: usize,
}

fn is_gap(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

/// What takes no room, and may have been left out of a line.
fn is_nothing(c: char) -> bool {
    matches!(c, '\u{ad}')
}

impl Trail {
    pub(crate) fn new(text: &str) -> Trail {
        let mut at = 0;
        let chars = text
            .chars()
            .map(|c| {
                let own = (c, at);
                at += c.len_utf16();
                own
            })
            .collect();
        Trail {
            chars,
            len: at,
            i: 0,
        }
    }

    fn here(&self) -> usize {
        self.chars.get(self.i).map_or(self.len, |c| c.1)
    }

    /// The places in the text that the characters of `shown`, a part of a
    /// line, begin at, by their bytes, and where the last of them ends.
    pub(crate) fn follow(&mut self, shown: &str) -> Vec<(usize, usize)> {
        let mut out = Vec::with_capacity(shown.len() + 1);
        let mut skip = 0;
        for (b, c) in shown.char_indices() {
            if skip > 0 {
                // The rest of a tab, or of a letter that became two.
                skip -= 1;
                let last = out.last().map_or(self.here(), |l: &(usize, usize)| l.1);
                out.push((b, last));
                continue;
            }
            if c == ' ' {
                while self.chars.get(self.i).is_some_and(|c| is_nothing(c.0)) {
                    self.i += 1;
                }
                out.push((b, self.here()));
                if self.chars.get(self.i).is_some_and(|c| c.0 == '\t')
                    && shown[b..].starts_with("    ")
                {
                    skip = 3;
                }
                self.i += 1;
                continue;
            }
            while let Some((s, _)) = self.chars.get(self.i) {
                let left_out = is_gap(*s) || is_nothing(*s);
                if !left_out || *s == c {
                    break;
                }
                self.i += 1;
            }
            out.push((b, self.here()));
            if let Some((s, _)) = self.chars.get(self.i) {
                if *s != c {
                    let big = s.to_uppercase();
                    if big.clone().next() == Some(c) {
                        skip = big.count() - 1;
                    }
                }
            }
            self.i += 1;
        }
        out.push((shown.len(), self.here()));
        out
    }

    /// The line ended at a line break in the text.
    fn next_line(&mut self) {
        let rest = &self.chars[self.i.min(self.chars.len())..];
        if let Some(n) = rest.iter().position(|c| c.0 == '\n') {
            self.i += n + 1;
        }
    }
}

struct Walk<'a> {
    doc: &'a Document,
    styles: &'a Styles,
    measurer: &'a dyn TextMeasurer,
    /// Only what is in this element.
    within: Option<NodeId>,
    trails: HashMap<NodeId, Trail>,
    out: Rows,
}

impl Rows {
    /// The lines of what is edited in `within`, or of all of the page.
    pub fn of(
        doc: &Document,
        styles: &Styles,
        layout: &LayoutTree,
        measurer: &dyn TextMeasurer,
        within: Option<NodeId>,
    ) -> Rows {
        Rows::of_part(doc, styles, layout, measurer, within, None)
    }

    /// The box around two places that has all the lines between them, for
    /// [`Rows::of_part`]: a paragraph, mostly.
    pub fn part_around(
        doc: &Document,
        layout: &LayoutTree,
        within: Option<NodeId>,
        a: NodeId,
        b: NodeId,
    ) -> Option<NodeId> {
        let up = std::iter::successors(Some(a), |n| doc.parent(*n).filter(|_| Some(*n) != within));
        up.into_iter()
            .find(|n| doc.contains(*n, b) && layout.find(*n).is_some())
    }

    /// Only the lines in the box of `part`. That is much less work in a long
    /// text, and enough for a caret that doesn't leave it.
    pub fn of_part(
        doc: &Document,
        styles: &Styles,
        layout: &LayoutTree,
        measurer: &dyn TextMeasurer,
        within: Option<NodeId>,
        part: Option<NodeId>,
    ) -> Rows {
        let mut walk = Walk {
            doc,
            styles,
            measurer,
            within,
            trails: HashMap::new(),
            out: Rows::default(),
        };
        let from = match part.or(within) {
            // An element within a line has no box of its own.
            Some(n) => std::iter::successors(Some(n), |n| doc.parent(*n))
                .find_map(|n| layout.find(n))
                .or(layout.root.as_ref()),
            None => layout.root.as_ref(),
        };
        if let Some(b) = from {
            walk.add(b, doc.root());
        }
        walk.out
    }

    pub fn is_empty(&self) -> bool {
        self.stops.is_empty()
    }

    fn spot(&self, i: usize) -> Spot {
        let s = &self.stops[i];
        let row = &self.rows[self.row_of(i)];
        // The same place begins the line below.
        let next = self.stops.get(i + 1);
        let twice = next.is_some_and(|n| (n.node, n.at) == (s.node, s.at));
        Spot {
            node: s.node,
            at: s.at,
            up: row.goes_on && i + 1 == row.stops.end && twice,
        }
    }

    fn row_of(&self, stop: usize) -> usize {
        self.rows.partition_point(|r| r.stops.end <= stop)
    }

    /// The stop for a place in the document.
    fn find(&self, doc: &Document, s: Spot) -> Option<usize> {
        let exact = |s: Spot| {
            let mut all = (0..self.stops.len()).filter(|i| {
                let t = &self.stops[*i];
                (t.node, t.at) == (s.node, s.at)
            });
            if s.up {
                all.next()
            } else {
                all.next_back()
            }
        };
        if let Some(i) = exact(s) {
            return Some(i);
        }
        if let NodeData::Text(_) = &doc.node(s.node).data {
            // A place among spaces that aren't shown.
            let own = || {
                let all = self.stops.iter().enumerate();
                all.filter(|(_, t)| t.node == s.node)
            };
            let before = own()
                .filter(|(_, t)| t.at <= s.at)
                .max_by_key(|(_, t)| t.at);
            let after = || own().min_by_key(|(_, t)| t.at);
            if let Some((i, _)) = before.or_else(after) {
                return Some(i);
            }
            let (p, i) = doc.place_in_parent(s.node)?;
            return self.find_near(doc, p, i);
        }
        self.find_near(doc, s.node, s.at)
    }

    /// The stop for a place between the children of an element: at the
    /// beginning of what comes after it, else at the end of what is before.
    fn find_near(&self, doc: &Document, n: NodeId, at: usize) -> Option<usize> {
        let kids = &doc.node(n).children;
        let is_in = |t: &Stop, k: NodeId| {
            doc.contains(k, t.node) || kids.get(t.at) == Some(&k) && t.node == n
        };
        for k in kids.iter().skip(at) {
            if let Some(i) = self.stops.iter().position(|t| is_in(t, *k)) {
                return Some(i);
            }
        }
        for (i, k) in kids.iter().enumerate().take(at).rev() {
            let end = |t: &Stop| doc.contains(*k, t.node) || (t.node, t.at) == (n, i + 1);
            if let Some(i) = self.stops.iter().rposition(end) {
                return Some(i);
            }
        }
        None
    }

    /// Where a caret at `s` is drawn: a line, 1 px wide.
    pub fn rect(&self, doc: &Document, s: Spot) -> Option<Rect> {
        let t = &self.stops[self.find(doc, s)?];
        Some(Rect::new(t.x, t.y, 1.0, t.height))
    }

    /// The place nearest to a point.
    pub fn at_point(&self, x: f32, y: f32) -> Option<Spot> {
        let away = |from: f32, to: f32, v: f32| (from - v).max(v - to).max(0.0);
        let row = self
            .rows
            .iter()
            .filter(|r| !r.stops.is_empty())
            .min_by(|a, b| {
                let far = |r: &Row| {
                    let s = &self.stops[r.stops.clone()];
                    let left = s.iter().map(|s| s.x).fold(f32::INFINITY, f32::min);
                    let right = s.iter().map(|s| s.x).fold(f32::NEG_INFINITY, f32::max);
                    (
                        away(r.rect.y, r.rect.bottom(), y),
                        away(r.rect.x.min(left), r.rect.right().max(right), x),
                    )
                };
                let (a, b) = (far(a), far(b));
                a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
            })?;
        Some(self.spot(self.nearest(row, x)?))
    }

    fn nearest(&self, row: &Row, x: f32) -> Option<usize> {
        row.stops.clone().min_by(|a, b| {
            let far = |i: &usize| (self.stops[*i].x - x).abs();
            far(a).total_cmp(&far(b))
        })
    }

    /// The parts of the lines from one place to another.
    pub fn rects(&self, doc: &Document, a: Spot, b: Spot) -> Vec<Rect> {
        let (Some(a), Some(b)) = (self.find(doc, a), self.find(doc, b)) else {
            return Vec::new();
        };
        let (a, b) = (a.min(b), a.max(b));
        let mut out: Vec<Rect> = Vec::new();
        for row in &self.rows[self.row_of(a)..=self.row_of(b)] {
            let (from, to) = (row.stops.start.max(a), (row.stops.end - 1).min(b));
            let mut fresh = true;
            for i in from..to {
                let (s, t) = (&self.stops[i], &self.stops[i + 1]);
                let (left, right) = (s.x.min(t.x), s.x.max(t.x));
                if right - left < 0.01 {
                    continue;
                }
                match out.last_mut() {
                    // Next to the last one.
                    Some(r)
                        if !fresh
                            && (r.y, r.height) == (s.y, s.height)
                            && left <= r.right() + 0.1
                            && right >= r.x - 0.1 =>
                    {
                        *r = r.union(&Rect::new(left, s.y, right - left, s.height));
                    }
                    _ => out.push(Rect::new(left, s.y, right - left, s.height)),
                }
                fresh = false;
            }
            // An empty line that is in it all the same.
            if row.stops.len() == 1 && row.stops.start >= a && row.stops.start < b {
                let s = &self.stops[row.stops.start];
                out.push(Rect::new(s.x, s.y, s.height * 0.3, s.height));
            }
        }
        out
    }

    /// The first of the stops that share a place on the screen with `i`:
    /// what is typed there goes on with what is before it.
    fn first_there(&self, mut i: usize) -> usize {
        while i > 0 && !self.stops[i].apart {
            i -= 1;
        }
        i
    }

    fn last_there(&self, mut i: usize) -> usize {
        while i + 1 < self.stops.len() && !self.stops[i + 1].apart {
            i += 1;
        }
        i
    }

    /// The stop one letter on.
    fn beside(&self, i: usize, on: bool) -> Option<usize> {
        if on {
            let j = self.last_there(i) + 1;
            (j < self.stops.len()).then_some(j)
        } else {
            Some(self.first_there(self.first_there(i).checked_sub(1)?))
        }
    }

    fn word(&self, i: usize, on: bool) -> usize {
        let row = |i: usize| self.rows[self.row_of(i)].block;
        let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        // The letter that a step goes over.
        let over = |from: usize, to: usize| {
            let first = if on { self.last_there(from) } else { to };
            let all = first..=self.last_there(first);
            all.filter_map(|i| self.stops[i].next).next_back()
        };
        let mut at = i;
        let mut inside = false;
        while let Some(j) = self.beside(at, on) {
            let word = is_word(over(at, j));
            // Another paragraph is another word.
            if inside && !word || row(j) != row(at) && at != i {
                break;
            }
            inside |= word;
            at = j;
        }
        at
    }

    /// The place `by` further on, or back. `x`: where a caret that goes up
    /// or down would like to be. `None` where there is nothing further.
    pub fn step(&self, doc: &Document, s: Spot, by: By, on: bool, x: Option<f32>) -> Option<Spot> {
        let i = self.find(doc, s)?;
        let r = self.row_of(i);
        let row = &self.rows[r];
        let j = match by {
            By::Letter => self.beside(i, on)?,
            By::Word => self.word(i, on),
            By::LineEnd if on => {
                let mut end = row.stops.end - 1;
                // Not after the space that the line was cut at.
                let cut = self.stops.get(end.wrapping_sub(1)).and_then(|s| s.next);
                if row.goes_on && end > row.stops.start && cut == Some(' ') && !self.twice(end) {
                    end -= 1;
                }
                end
            }
            By::LineEnd => row.stops.start,
            By::Line => {
                let x = x.unwrap_or(self.stops[i].x);
                let next = self.beyond(r, on, x)?;
                return Some(self.spot(self.nearest(&self.rows[next], x)?));
            }
            By::Block => {
                let of = |r: &Row| r.block == row.block;
                let edge = |i: usize| match on {
                    true => self.rows[i].stops.end - 1,
                    false => self.rows[i].stops.start,
                };
                let far = |from: usize| {
                    let block = self.rows[from].block;
                    let mut at = from;
                    let next = |at: usize| if on { at + 1 } else { at.wrapping_sub(1) };
                    while self.rows.get(next(at)).is_some_and(|r| r.block == block) {
                        at = next(at);
                    }
                    at
                };
                debug_assert!(of(row));
                edge(far(r))
            }
            By::All if on => self.stops.len() - 1,
            By::All => 0,
        };
        Some(self.spot(j))
    }

    fn twice(&self, i: usize) -> bool {
        let s = &self.stops[i];
        let next = self.stops.get(i + 1);
        next.is_some_and(|n| (n.node, n.at) == (s.node, s.at))
    }

    /// The line below line `r`, or above it: the nearest, and of several
    /// beside one another the one at `x`.
    fn beyond(&self, r: usize, on: bool, x: f32) -> Option<usize> {
        let own = self.rows[r].rect;
        let middle = |r: &Rect| r.y + r.height / 2.0;
        let gap = |o: &Rect| match on {
            true => middle(o) - middle(&own),
            false => middle(&own) - middle(o),
        };
        let clear = |o: &Rect| match on {
            true => middle(o) > own.bottom(),
            false => middle(o) < own.y,
        };
        let far = |o: &Rect| (o.x - x).max(x - o.right()).max(0.0);
        let rows = self.rows.iter().enumerate();
        rows.filter(|(_, o)| !o.stops.is_empty() && clear(&o.rect))
            .min_by(|(_, a), (_, b)| {
                let (p, q) = (gap(&a.rect), gap(&b.rect));
                if (p - q).abs() < own.height * 0.5 {
                    far(&a.rect).total_cmp(&far(&b.rect))
                } else {
                    p.total_cmp(&q)
                }
            })
            .map(|(i, _)| i)
    }

    /// The word at a place: from where to where.
    pub fn word_around(&self, doc: &Document, s: Spot) -> Option<(Spot, Spot)> {
        let i = self.find(doc, s)?;
        let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        let row = &self.rows[self.row_of(i)];
        let after = |i: usize| {
            let all = i..=self.last_there(i).min(row.stops.end - 1);
            is_word(all.filter_map(|i| self.stops[i].next).next_back())
        };
        let (mut from, mut to) = (self.first_there(i), i);
        while after(to) {
            to = self.beside(to, true)?;
        }
        while let Some(j) = self.beside(from, false).filter(|j| after(*j)) {
            from = j;
        }
        (from < to).then(|| (self.spot(from), self.spot(to)))
    }
}

impl Walk<'_> {
    fn add(&mut self, b: &LayoutBox, block: NodeId) {
        let block = b.node.unwrap_or(block);
        for l in &b.lines {
            self.line(l, b, block);
        }
        for c in &b.children {
            self.add(c, block);
        }
    }

    /// The outermost element around `n` that can't be edited though what
    /// it is in can: a caret goes past it in one step.
    fn island(&self, n: NodeId) -> Option<NodeId> {
        let host = self.within?;
        if self.doc.is_editable(n) && self.doc.editing_host(n) == Some(host) {
            return None;
        }
        let mut found = None;
        let mut at = Some(n);
        while let Some(n) = at.filter(|n| *n != host) {
            if !self.doc.is_editable(n) || self.doc.editing_host(n) != Some(host) {
                found = Some(n);
            }
            at = self.doc.parent(n);
        }
        found
    }

    fn line(&mut self, l: &crate::layout::LineBox, b: &LayoutBox, block: NodeId) {
        let start = self.out.stops.len();
        let mut parts: Vec<_> = l.fragments.iter().collect();
        parts.sort_by_key(|f| f.order);
        // What was passed last as one thing.
        let mut whole: Option<NodeId> = None;
        for f in parts {
            if self.within.is_some_and(|w| !self.doc.contains(w, f.source)) {
                continue;
            }
            let island = self.island(f.source);
            let own_box = b.children.iter().any(|c| c.node == Some(f.source));
            let thing = f.image_content.is_some() || f.text.is_empty() && own_box;
            // An inline-block with text to edit has lines of its own.
            let opens = thing && island.is_none() && f.image_content.is_none();
            if opens && !self.doc.text_content(f.source).trim().is_empty() {
                continue;
            }
            if f.text.is_empty() && !thing {
                continue;
            }
            let atom = island.or(thing.then_some(f.source));
            if let Some(n) = atom {
                let Some((p, i)) = self.doc.place_in_parent(n) else {
                    continue;
                };
                let (y, height) = (f.rect.y, f.rect.height);
                if whole == Some(n) {
                    // More of the same.
                    if let Some(s) = self.out.stops.last_mut() {
                        s.x = s.x.max(f.rect.right());
                    }
                    continue;
                }
                whole = Some(n);
                for (at, x, apart) in [(i, f.rect.x, false), (i + 1, f.rect.right(), true)] {
                    self.put(
                        start,
                        Stop {
                            node: p,
                            at,
                            x,
                            y,
                            height,
                            apart,
                            next: None,
                        },
                    );
                }
                continue;
            }
            whole = None;
            let Some(places) = self.follow(f.source, &f.text) else {
                continue;
            };
            let xs = self.measurer.stops(&f.text, &f.font);
            let mut last: Option<(f32, usize)> = None;
            for (byte, at) in places {
                let Some(x) = xs.iter().find(|s| s.0 == byte).map(|s| s.1) else {
                    continue;
                };
                // Within a letter that is made of several characters, or that
                // stands for several.
                let end = byte == f.text.len();
                let inside = last.is_some_and(|(lx, la)| la == at || lx == x && !end);
                if inside {
                    continue;
                }
                self.put(
                    start,
                    Stop {
                        node: f.source,
                        at,
                        x: f.rect.x + x,
                        y: f.rect.y,
                        height: f.rect.height,
                        apart: last.is_some(),
                        next: f.text[byte..].chars().next(),
                    },
                );
                last = Some((x, at));
            }
        }
        if self.out.stops.len() == start {
            self.empty_line(l, start);
        }
        if let Some(n) = l.cut {
            if let Some(t) = self.trails.get_mut(&n) {
                t.next_line();
            } else if matches!(self.doc.node(n).data, NodeData::Text(_)) {
                self.follow(n, "");
                if let Some(t) = self.trails.get_mut(&n) {
                    t.next_line();
                }
            }
        }
        let stops = start..self.out.stops.len();
        if stops.is_empty() {
            return;
        }
        self.out.rows.push(Row {
            rect: l.rect,
            goes_on: matches!(l.end, LineEnd::Wrap | LineEnd::MidWord),
            block,
            stops,
        });
    }

    /// A line with nothing on it has a place all the same, before the line
    /// break that made it.
    fn empty_line(&mut self, l: &crate::layout::LineBox, start: usize) {
        let Some(n) = l.cut else { return };
        if self.within.is_some_and(|w| !self.doc.contains(w, n)) || self.island(n).is_some() {
            return;
        }
        let (node, at) = match &self.doc.node(n).data {
            NodeData::Text(_) => match self.follow(n, "") {
                Some(p) => (n, p[0].1),
                None => return,
            },
            NodeData::Element(e) if e.tag == "br" => match self.doc.place_in_parent(n) {
                Some(p) => p,
                None => return,
            },
            // An empty element that is edited.
            _ => (n, 0),
        };
        let of = match self.doc.element(n) {
            Some(e) if e.tag != "br" => Some(n),
            _ => self.doc.parent(n),
        };
        let style = of.and_then(|n| self.styles.get(n));
        let part = match style.map(|s| (s.text_align, s.rtl)) {
            Some((TextAlign::Center, _)) => 0.5,
            Some((TextAlign::Right, _) | (TextAlign::End, false) | (TextAlign::Start, true)) => 1.0,
            _ => 0.0,
        };
        self.put(
            start,
            Stop {
                node,
                at,
                x: l.rect.x + l.rect.width * part,
                y: l.rect.y,
                height: l.rect.height,
                apart: false,
                next: None,
            },
        );
    }

    fn follow(&mut self, n: NodeId, shown: &str) -> Option<Vec<(usize, usize)>> {
        let NodeData::Text(t) = &self.doc.node(n).data else {
            return None;
        };
        let trail = self.trails.entry(n).or_insert_with(|| Trail::new(t));
        Some(trail.follow(shown))
    }

    fn put(&mut self, row: usize, s: Stop) {
        let mut s = s;
        let first = self.out.stops.len() == row;
        if first {
            // The first of a line: only the very same place isn't apart.
            let own = Spot::new(s.node, s.at);
            let last = self.out.stops.last();
            s.apart = last.is_some_and(|l| !own.same(&Spot::new(l.node, l.at)));
        }
        self.out.stops.push(s);
    }
}
