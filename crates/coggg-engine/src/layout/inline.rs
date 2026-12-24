//! Inline layout: whitespace processing, greedy line breaking, vertical
//! alignment on the baseline and `text-align`.

use super::{Ctx, Fragment, InlineBox, InlineItem, ItemKind, LineBox, LineEnd, Rect};
use crate::dom::NodeId;
use crate::style::{TextAlign, TextDecoration};
use crate::text::FontSpec;
use std::collections::HashMap;

#[derive(Debug, Clone)]
enum Tok {
    Word {
        item: usize,
        text: String,
    },
    /// A collapsible space (break opportunity, dropped at line edges).
    Space {
        item: usize,
    },
    /// A preserved space (`pre`, `pre-wrap`): always painted.
    Hard {
        item: usize,
        text: String,
    },
    Break,
    /// An inline image: one atomic box, with break opportunities around it.
    Replaced {
        item: usize,
    },
    /// The start or end edge of an inline element: room for its margin,
    /// or its padding and border, glued to the content beside it.
    Edge {
        item: usize,
        start: bool,
    },
}

/// Placeholder text for an inline element's edge.
const EDGE: &str = "\u{E000}";

/// Width of an inline element's start or end edge on the line.
fn edge_width(ctx: &Ctx, it: &InlineItem, base: f32) -> f32 {
    let (start, pad) = match it.kind {
        ItemKind::Edge { start, pad } => (start, pad),
        ItemKind::MarkerSpace => return super::marker_space(ctx, it.owner),
        _ => return 0.0,
    };
    let st = ctx.style(it.owner);
    let side = if start { 3 } else { 1 };
    if pad {
        st.padding[side].resolve_size(base).unwrap_or(0.0) + st.used_border()[side]
    } else {
        st.margin[side].resolve(base).unwrap_or(0.0)
    }
}

/// Placeholder text for an image piece.
const OBJ: &str = "\u{FFFC}";

/// Box geometry of an inline image.
#[derive(Debug, Clone, Copy)]
struct ReplacedBox {
    /// Margin-box size on the line.
    outer_w: f32,
    outer_h: f32,
    /// top, right, bottom, left
    margin: [f32; 4],
    /// Padding + border per side.
    inset: [f32; 4],
    content_w: f32,
    content_h: f32,
    /// How far the bottom margin edge hangs below the baseline: 0 for an
    /// image; a one-line control lines its text up with the line's text.
    below: f32,
}

#[derive(Debug, Clone)]
struct Piece {
    item: usize,
    text: String,
}

fn tokenize(ctx: &Ctx, items: &[InlineItem]) -> Vec<Tok> {
    let mut toks: Vec<Tok> = Vec::new();
    for (idx, it) in items.iter().enumerate() {
        match &it.kind {
            ItemKind::Break => toks.push(Tok::Break),
            ItemKind::Replaced | ItemKind::InlineBlock(_) => toks.push(Tok::Replaced { item: idx }),
            ItemKind::Edge { start, .. } => toks.push(Tok::Edge {
                item: idx,
                start: *start,
            }),
            ItemKind::MarkerSpace | ItemKind::Mark { .. } => toks.push(Tok::Edge {
                item: idx,
                start: true,
            }),
            ItemKind::Text(t) => {
                let ws = ctx.style(it.owner).white_space;
                for c in t.chars() {
                    let is_space = matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c');
                    if c == '\n' && ws.preserves_newlines() {
                        toks.push(Tok::Break);
                        continue;
                    }
                    if is_space {
                        if ws.collapses_spaces() {
                            if !matches!(toks.last(), Some(Tok::Space { .. })) {
                                toks.push(Tok::Space { item: idx });
                            }
                        } else {
                            let text = if c == '\t' { "    " } else { " " };
                            toks.push(Tok::Hard {
                                item: idx,
                                text: text.into(),
                            });
                        }
                        continue;
                    }
                    match toks.last_mut() {
                        Some(Tok::Word { item, text }) if *item == idx => text.push(c),
                        _ => toks.push(Tok::Word {
                            item: idx,
                            text: c.to_string(),
                        }),
                    }
                }
            }
        }
    }
    toks
}

/// Min-content width of a run of inline content: the widest piece that
/// can't be broken (a word, an image, or a whole line where white-space
/// doesn't wrap).
pub(crate) fn min_content_width(ctx: &Ctx, items: &[InlineItem]) -> f32 {
    ctx.width_of(super::WidthKey::run(items, false), || {
        measure_min_content(ctx, items)
    })
}

/// The line width [`layout_lines`] is given to find out how wide the content
/// is by itself. Each line's `rect` is then as wide as what is on it.
pub(crate) const MEASURING: f32 = 1.0e7;

fn measure_min_content(ctx: &Ctx, items: &[InlineItem]) -> f32 {
    let toks = tokenize(ctx, items);
    let fonts: Vec<FontSpec> = items.iter().map(|it| ctx.font(it.owner)).collect();
    let wraps = |item: usize| ctx.style(items[item].owner).white_space.wraps();
    let mut best = 0.0f32;
    let mut run = 0.0f32;
    // A space that doesn't wrap counts between two things, not at an end of
    // the line.
    let mut space = 0.0f32;
    for t in &toks {
        if !matches!(t, Tok::Space { .. } | Tok::Break) {
            run += std::mem::take(&mut space);
        }
        match t {
            Tok::Word { item, text } => run += ctx.measurer.width(text, &fonts[*item]),
            Tok::Space { item } => {
                if wraps(*item) {
                    best = best.max(run);
                    run = 0.0;
                } else if run > 0.0 {
                    space = ctx.measurer.width(" ", &fonts[*item]);
                }
            }
            Tok::Hard { item, text } => {
                if wraps(*item) {
                    best = best.max(run);
                    run = 0.0;
                } else {
                    run += ctx.measurer.width(text, &fonts[*item]);
                }
            }
            Tok::Break => {
                best = best.max(run);
                run = 0.0;
                space = 0.0;
            }
            Tok::Edge { item, .. } => run += edge_width(ctx, &items[*item], 0.0),
            Tok::Replaced { item } => {
                let it = &items[*item];
                let st = ctx.style(it.owner);
                if let ItemKind::InlineBlock(b) = &it.kind {
                    let (ex, mg) = super::horizontal_extras(st, 0.0);
                    let w = if let crate::style::Size::Px(w) = st.width {
                        w + ex + mg
                    } else {
                        super::min_content_width(ctx, b, 1) + ex + mg
                    };
                    if wraps(*item) {
                        best = best.max(run).max(w);
                        run = 0.0;
                    } else {
                        run += w;
                    }
                    continue;
                }
                let info = ctx.size_image(it.owner, None, None);
                let b = st.used_border();
                let extra = st.padding[1].resolve_size(0.0).unwrap_or(0.0)
                    + st.padding[3].resolve_size(0.0).unwrap_or(0.0)
                    + b[1]
                    + b[3]
                    + st.margin[1].resolve(0.0).unwrap_or(0.0)
                    + st.margin[3].resolve(0.0).unwrap_or(0.0);
                let w = info.width + extra;
                if wraps(*item) {
                    best = best.max(run).max(w);
                    run = 0.0;
                } else {
                    run += w;
                }
            }
        }
    }
    best.max(run)
}

/// Where `vertical-align` puts something on its line.
#[derive(Clone, Copy, Debug)]
enum Place {
    /// Its baseline is this far above the line's.
    Raised(f32),
    Top,
    Bottom,
}

/// Work out `vertical-align` for an item: its own and that of the inline
/// elements around it, each relative to its parent. `boxed` gives the height
/// above and below the baseline of an image, control or inline-block.
///
/// Also returns how far the inline elements around it reach above and below
/// the line's baseline: each is at least one line of its own text tall.
fn placement(
    ctx: &Ctx,
    it: &InlineItem,
    block: NodeId,
    boxed: Option<(f32, f32)>,
) -> (Place, (f32, f32)) {
    use crate::style::VerticalAlign as V;
    let inside = it.path.iter().copied();
    // An inline-block isn't in its own path.
    let own = (boxed.is_some() && it.path.last() != Some(&it.owner)).then_some(it.owner);
    let mut raised = 0.0;
    let mut reach = (0.0f32, 0.0f32);
    let mut parent = block;
    for n in inside.chain(own) {
        let st = ctx.style(n);
        let (pst, pvm) = (ctx.style(parent), ctx.measurer.metrics(&ctx.font(parent)));
        // Height of the element above and below its own baseline.
        let (a, d) = match boxed {
            Some(b) if n == it.owner => b,
            _ => {
                let vm = ctx.measurer.metrics(&ctx.font(n));
                let half = (st.line_height_px() - (vm.ascent + vm.descent)) / 2.0;
                (vm.ascent + half, vm.descent + half)
            }
        };
        raised += match st.vertical_align {
            V::Baseline => 0.0,
            V::Top => return (Place::Top, reach),
            V::Bottom => return (Place::Bottom, reach),
            // The middle of the box half an x-height above the baseline.
            V::Middle => pst.font_size * 0.25 - (a - d) / 2.0,
            V::Sub => -(pst.font_size / 5.0 + 1.0),
            V::Super => pst.font_size / 3.0 + 1.0,
            V::TextTop => pvm.ascent - a,
            V::TextBottom => d - pvm.descent,
            V::Raise(px) => px,
            V::RaisePart(p) => p * st.line_height_px(),
        };
        if boxed.is_none() || n != it.owner {
            reach = (reach.0.max(a + raised), reach.1.max(d - raised));
        }
        parent = n;
    }
    (Place::Raised(raised), reach)
}

struct Breaker<'a, 'b> {
    ctx: &'a Ctx<'b>,
    items: &'a [InlineItem],
    fonts: Vec<FontSpec>,
    replaced: Vec<Option<ReplacedBox>>,
    /// Width of each edge item (0 for other items).
    edges: Vec<f32>,
    width: f32,
    /// Space left by floats for each line: (offset, width); `band` gives
    /// the space for the line with a given index.
    bands: Vec<(f32, f32)>,
    band: &'a dyn Fn(usize) -> (f32, f32),
    lines: Vec<Vec<Piece>>,
    ends: Vec<LineEnd>,
    cur: Vec<Piece>,
    cur_w: f32,
}

impl Breaker<'_, '_> {
    /// How much longer the line gets with `text` at its end. Kerning with
    /// the character before it counts, as it does when the line is drawn.
    fn added(&self, before: Option<(usize, char)>, item: usize, text: &str) -> f32 {
        match before {
            Some((i, c)) if i == item && text != EDGE && self.replaced[item].is_none() => {
                self.measure(item, &format!("{c}{text}"))
                    - self.measure(item, c.encode_utf8(&mut [0; 4]))
            }
            _ => self.measure(item, text),
        }
    }

    /// The item and character at the end of the line.
    fn last_char(&self) -> Option<(usize, char)> {
        let p = self.cur.last()?;
        Some((p.item, p.text.chars().next_back()?))
    }

    /// How much longer the line gets with a space and `cluster` at its end.
    fn cluster_width(&self, space: Option<usize>, cluster: &[(usize, String)]) -> f32 {
        let mut last = self.last_char();
        let mut w = 0.0;
        if let Some(s) = space {
            w += self.added(last, s, " ");
            last = Some((s, ' '));
        }
        for (i, t) in cluster {
            w += self.added(last, *i, t);
            last = t.chars().next_back().map(|c| (*i, c));
        }
        w
    }

    fn measure(&self, item: usize, text: &str) -> f32 {
        if text == EDGE {
            return self.edges[item];
        }
        match &self.replaced[item] {
            Some(r) if text == OBJ => r.outer_w,
            _ => self.ctx.measurer.width(text, &self.fonts[item]),
        }
    }

    fn push_piece(&mut self, item: usize, text: &str) {
        self.cur_w += self.added(self.last_char(), item, text);
        match self.cur.last_mut() {
            Some(p) if p.item == item => p.text.push_str(text),
            _ => self.cur.push(Piece {
                item,
                text: text.to_string(),
            }),
        }
    }

    fn finish_line(&mut self, end: LineEnd) {
        let line = std::mem::take(&mut self.cur);
        self.lines.push(line);
        self.ends.push(end);
        self.cur_w = 0.0;
        let next = (self.band)(self.lines.len());
        self.bands.push(next);
        self.width = next.1;
    }

    /// Place an unbreakable cluster of words, splitting it by characters only
    /// when it cannot fit on an empty line.
    fn place_cluster(&mut self, cluster: &[(usize, String)], wraps: bool) {
        let total = self.cluster_width(None, cluster);
        if !wraps || self.cur_w + total <= self.width + 0.01 {
            for (i, t) in cluster {
                self.push_piece(*i, t);
            }
            return;
        }
        // Emergency break: character by character.
        for (i, t) in cluster {
            for c in t.chars() {
                let s = c.to_string();
                let w = self.added(self.last_char(), *i, &s);
                if !self.cur.is_empty() && self.cur_w + w > self.width + 0.01 {
                    self.finish_line(LineEnd::MidWord);
                }
                self.push_piece(*i, &s);
            }
        }
    }
}

/// Break `items` into line boxes starting at (`x`, `y`), `width` wide.
/// `block` is the block container whose style supplies the strut and
/// `text-align`; `first_of_block` when its first line is among them, which
/// `text-indent` moves. Returns the lines and their total height.
pub(crate) fn layout_lines(
    ctx: &Ctx,
    items: &[InlineItem],
    block: NodeId,
    x: f32,
    y: f32,
    width: f32,
    first_of_block: bool,
) -> (Vec<LineBox>, f32) {
    let measuring = width >= MEASURING;
    let toks = tokenize(ctx, items);
    let fonts: Vec<FontSpec> = items.iter().map(|it| ctx.font(it.owner)).collect();
    // Inline-blocks are laid out on their own first (shrink-to-fit unless
    // they have a width), then placed on the line like an image.
    let blocks: Vec<Option<super::LayoutBox>> = items
        .iter()
        .map(|it| {
            let ItemKind::InlineBlock(b) = &it.kind else {
                return None;
            };
            if measuring {
                return None;
            }
            let st = ctx.style(it.owner);
            let avail = width;
            let forced = if ctx.is_image(b.node)
                || st.display == crate::style::Display::Table
                || st.width.resolve_size(avail).is_some()
            {
                None
            } else {
                Some((
                    super::shrink_to_fit(ctx, b, avail, 1),
                    "shrink-to-fit: an inline-block with width auto is as wide as its content needs, up to the line".to_string(),
                ))
            };
            Some(super::layout_block(ctx, b, 0.0, avail, 0.0, 1, forced))
        })
        .collect();
    // Size inline images against the line width (their containing block).
    let replaced: Vec<Option<ReplacedBox>> = items
        .iter()
        .enumerate()
        .map(|(idx, it)| {
            if let Some(lb) = &blocks[idx] {
                let d = &lb.dims;
                let mb = d.margin_box();
                let bb = d.border_box();
                // Baseline: the last line box inside, else the bottom
                // margin edge.
                let below = match last_baseline(lb) {
                    Some(b) if ctx.style(it.owner).overflow == crate::style::Overflow::Visible => {
                        (mb.bottom() - b).max(0.0)
                    }
                    _ => 0.0,
                };
                return Some(ReplacedBox {
                    below,
                    outer_w: mb.width,
                    outer_h: mb.height,
                    margin: [d.margin.top, d.margin.right, d.margin.bottom, d.margin.left],
                    inset: [
                        d.content.y - bb.y,
                        bb.right() - d.content.right(),
                        bb.bottom() - d.content.bottom(),
                        d.content.x - bb.x,
                    ],
                    content_w: d.content.width,
                    content_h: d.content.height,
                });
            }
            if let (ItemKind::InlineBlock(b), true) = (&it.kind, measuring) {
                // Only its width matters.
                let st = ctx.style(it.owner);
                let (extras, margins) = super::horizontal_extras(st, 0.0);
                return Some(ReplacedBox {
                    below: 0.0,
                    outer_w: super::shrink_to_fit(ctx, b, 1.0e6, 1) + extras + margins,
                    outer_h: 0.0,
                    margin: [0.0; 4],
                    inset: [0.0; 4],
                    content_w: 0.0,
                    content_h: 0.0,
                });
            }
            if !matches!(it.kind, ItemKind::Replaced) {
                return None;
            }
            // Percentages don't count towards the content's own width.
            let (around, width) = if measuring {
                (None, 0.0)
            } else {
                (Some(width), width)
            };
            let info = ctx.size_image(it.owner, around, None);
            let st = ctx.style(it.owner);
            let pad: [f32; 4] =
                std::array::from_fn(|i| st.padding[i].resolve_size(width).unwrap_or(0.0));
            let b = st.used_border();
            let margin: [f32; 4] =
                std::array::from_fn(|i| st.margin[i].resolve(width).unwrap_or(0.0));
            let inset: [f32; 4] = std::array::from_fn(|i| pad[i] + b[i]);
            let below = match &info.control {
                Some(c)
                    if c.lines.len() == 1
                        && c.rows.is_empty()
                        && c.kind != crate::forms::ControlType::TextArea =>
                {
                    let text_top = (info.height - c.line_height) / 2.0;
                    (info.height - text_top - c.baseline).max(0.0) + inset[2] + margin[2]
                }
                _ => 0.0,
            };
            Some(ReplacedBox {
                below,
                outer_w: info.width + inset[1] + inset[3] + margin[1] + margin[3],
                outer_h: info.height + inset[0] + inset[2] + margin[0] + margin[2],
                margin,
                inset,
                content_w: info.width,
                content_h: info.height,
            })
        })
        .collect();
    // Strut from the block container.
    let bst = ctx.style(block);
    let bfont = ctx.font(block);
    let bvm = ctx.measurer.metrics(&bfont);
    let blh = bst.line_height_px();
    let bhalf = (blh - (bvm.ascent + bvm.descent)) / 2.0;
    let (strut_a, strut_d) = (bvm.ascent + bhalf, bvm.descent + bhalf);

    // Floats beside the lines: each line's space is looked up at the height
    // it will have if every line is one strut tall. Intrinsic-size
    // measurements (huge widths) ignore floats.
    let line_est = (strut_a + strut_d).max(1.0);
    let band_fn = |i: usize| -> (f32, f32) {
        if measuring {
            return (0.0, width);
        }
        ctx.float_band(y + i as f32 * line_est, line_est, x, width)
    };
    let mut first = band_fn(0);
    if first_of_block && bst.text_indent != crate::style::Size::Px(0.0) {
        let around = if measuring { 0.0 } else { width };
        let indent = bst.text_indent.resolve(around).unwrap_or(0.0);
        first = (first.0 + indent, first.1 - indent);
    }
    let mut br = Breaker {
        ctx,
        items,
        fonts,
        replaced,
        edges: items
            .iter()
            .map(|it| edge_width(ctx, it, if measuring { 0.0 } else { width }))
            .collect(),
        width: first.1,
        bands: vec![first],
        band: &band_fn,
        lines: Vec::new(),
        ends: Vec::new(),
        cur: Vec::new(),
        cur_w: 0.0,
    };

    // Whether the next token that isn't an edge is a word: a start edge
    // before a word belongs to the word's cluster.
    let word_follows = |from: usize| {
        toks[from..]
            .iter()
            .find(|t| !matches!(t, Tok::Edge { .. }))
            .is_some_and(|t| matches!(t, Tok::Word { .. }))
    };
    let mut pending_space: Option<usize> = None;
    // Start edges waiting for the content they open.
    let mut prefix: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        match &toks[i] {
            Tok::Edge { item, start } => {
                let item = *item;
                if *start {
                    if word_follows(i) {
                        // Taken with the word's cluster below.
                        let mut j = i;
                        let mut cluster = Vec::new();
                        while let Some(Tok::Edge { item, .. }) = toks.get(j) {
                            cluster.push(*item);
                            j += 1;
                        }
                        prefix.extend(cluster);
                        i = j;
                        continue;
                    }
                    prefix.push(item);
                } else {
                    for p in std::mem::take(&mut prefix) {
                        br.push_piece(p, EDGE);
                    }
                    br.push_piece(item, EDGE);
                }
                i += 1;
            }
            Tok::Break => {
                for p in std::mem::take(&mut prefix) {
                    br.push_piece(p, EDGE);
                }
                br.finish_line(LineEnd::Hard);
                pending_space = None;
                i += 1;
            }
            Tok::Space { item } => {
                if !br.cur.is_empty() {
                    pending_space = Some(*item);
                }
                i += 1;
            }
            Tok::Hard { item, text } => {
                if let Some(s) = pending_space.take() {
                    br.push_piece(s, " ");
                }
                let (item, text) = (*item, text.clone());
                for p in std::mem::take(&mut prefix) {
                    br.push_piece(p, EDGE);
                }
                br.push_piece(item, &text);
                i += 1;
            }
            Tok::Replaced { item } => {
                let item = *item;
                let pre = std::mem::take(&mut prefix);
                let w = br.measure(item, OBJ) + pre.iter().map(|p| br.edges[*p]).sum::<f32>();
                let space_w = pending_space.map(|s| br.measure(s, " ")).unwrap_or(0.0);
                let wraps = ctx.style(br.items[item].owner).white_space.wraps();
                if !br.cur.is_empty() {
                    if !wraps || br.cur_w + space_w + w <= br.width + 0.01 {
                        if let Some(s) = pending_space {
                            br.push_piece(s, " ");
                        }
                    } else {
                        br.finish_line(LineEnd::Wrap);
                    }
                }
                for p in pre {
                    br.push_piece(p, EDGE);
                }
                br.push_piece(item, OBJ);
                pending_space = None;
                i += 1;
            }
            Tok::Word { .. } => {
                let mut cluster: Vec<(usize, String)> = std::mem::take(&mut prefix)
                    .into_iter()
                    .map(|p| (p, EDGE.to_string()))
                    .collect();
                let first_word = i;
                loop {
                    match toks.get(i) {
                        Some(Tok::Word { item, text }) => cluster.push((*item, text.clone())),
                        // An end edge sticks to the word before it; a start
                        // edge joins only a word right after it.
                        Some(Tok::Edge { item, start: false }) => {
                            cluster.push((*item, EDGE.into()))
                        }
                        Some(Tok::Edge { item, start: true }) if word_follows(i) => {
                            cluster.push((*item, EDGE.into()))
                        }
                        _ => break,
                    }
                    i += 1;
                }
                let Tok::Word {
                    item: word_item, ..
                } = &toks[first_word]
                else {
                    unreachable!()
                };
                let wraps = ctx.style(br.items[*word_item].owner).white_space.wraps();
                let cluster_w = br.cluster_width(pending_space, &cluster);
                if br.cur.is_empty() {
                    br.place_cluster(&cluster, wraps);
                } else if !wraps || br.cur_w + cluster_w <= br.width + 0.01 {
                    if let Some(s) = pending_space {
                        br.push_piece(s, " ");
                    }
                    br.place_cluster(&cluster, wraps);
                } else {
                    br.finish_line(LineEnd::Wrap);
                    br.place_cluster(&cluster, wraps);
                }
                pending_space = None;
            }
        }
    }
    for p in std::mem::take(&mut prefix) {
        br.push_piece(p, EDGE);
    }
    if !br.cur.is_empty() {
        br.finish_line(LineEnd::Last);
    }
    let lines = std::mem::take(&mut br.lines);
    let ends = std::mem::take(&mut br.ends);
    let bands = std::mem::take(&mut br.bands);
    let fonts = br.fonts;
    let replaced = br.replaced;
    let br_edges = br.edges;

    let quirks = ctx.quirks;
    let mut deco_cache: HashMap<NodeId, TextDecoration> = HashMap::new();
    let mut out = Vec::new();
    let mut top = y;
    for (li, (mut pieces, end)) in lines.into_iter().zip(ends).enumerate() {
        let (band_off, band_w) = bands.get(li).copied().unwrap_or((0.0, width));
        let edge = x;
        let (x, width) = (x + band_off, band_w);
        // Trim trailing collapsible space (before any closing edges).
        if let Some(last) = pieces.iter_mut().rev().find(|p| p.text != EDGE) {
            let ws = ctx.style(items[last.item].owner).white_space;
            if ws.collapses_spaces() {
                let trimmed = last.text.trim_end_matches(' ').to_string();
                last.text = trimmed;
            }
        }
        pieces.retain(|p| !p.text.is_empty());

        let mut max_a = strut_a;
        let mut max_d = strut_d;
        // Each piece's width, glyph area and place, and its height above and
        // below its own baseline.
        let mut measured = Vec::new();
        // Heights of the pieces aligned to the line's top or bottom.
        let (mut top_h, mut bottom_h) = (0.0f32, 0.0f32);
        for p in &pieces {
            let font = fonts[p.item];
            let st = ctx.style(items[p.item].owner);
            let is_box = p.text == OBJ && replaced[p.item].is_some();
            let (w, vm, a, d) = if p.text == EDGE {
                let none = crate::text::VMetrics {
                    ascent: 0.0,
                    descent: 0.0,
                };
                (br_edges[p.item], none, 0.0, 0.0)
            } else if let (Some(r), true) = (&replaced[p.item], is_box) {
                // The image's bottom margin edge sits on the baseline (a
                // control's text baseline does).
                let (a, d) = (r.outer_h - r.below, r.below);
                let vm = crate::text::VMetrics {
                    ascent: a,
                    descent: d,
                };
                (r.outer_w, vm, a, d)
            } else {
                let vm = ctx.measurer.metrics(&font);
                let half = (st.line_height_px() - (vm.ascent + vm.descent)) / 2.0;
                let w = ctx.measurer.width(&p.text, &font);
                (w, vm, vm.ascent + half, vm.descent + half)
            };
            let (place, reach) = placement(ctx, &items[p.item], block, is_box.then_some((a, d)));
            // In quirks mode only text counts.
            if p.text != EDGE && !(is_box && quirks) {
                max_a = max_a.max(reach.0);
                max_d = max_d.max(reach.1);
            }
            match place {
                Place::Raised(r) if p.text != EDGE => {
                    max_a = max_a.max(a + r);
                    max_d = max_d.max(d - r);
                }
                Place::Raised(_) => {}
                Place::Top => top_h = top_h.max(a + d),
                Place::Bottom => bottom_h = bottom_h.max(a + d),
            }
            measured.push((w, vm, place, a, d));
        }
        max_d = max_d.max(top_h - max_a);
        max_a = max_a.max(bottom_h - max_d);
        let line_h = max_a + max_d;
        let line_baseline = top + max_a;
        let line_w: f32 = measured.iter().map(|m| m.0).sum();
        let offset = match bst.text_align {
            // At the far end of a line millions of pixels wide, positions are
            // rounded to whole pixels and the width measured is wrong.
            _ if measuring => 0.0,
            TextAlign::Left | TextAlign::Justify => 0.0,
            TextAlign::Center => ((width - line_w) / 2.0).max(0.0),
            TextAlign::Right => (width - line_w).max(0.0),
        };
        let mut pen = x + offset;
        let mark = |p: &Piece| matches!(items[p.item].kind, ItemKind::Mark { .. });
        // Marks alone don't make a line.
        let empty = !pieces.is_empty() && end != LineEnd::Hard && pieces.iter().all(mark);
        let mut fragments = Vec::new();
        for (p, (w, vm, place, a, d)) in pieces.iter().zip(measured) {
            let it = &items[p.item];
            let owner = it.owner;
            if let ItemKind::Mark { block } = it.kind {
                if measuring {
                } else if !block {
                    ctx.mark(it.source, pen, top);
                } else {
                    let below = if fragments.is_empty() { 0.0 } else { line_h };
                    ctx.mark(it.source, edge, top + below);
                }
                continue;
            }
            // This piece's own baseline.
            let baseline = match place {
                Place::Raised(r) => line_baseline - r,
                Place::Top => top + a,
                Place::Bottom => top + line_h - d,
            };
            if p.text == EDGE {
                // Room for the element's margin or padding: an empty
                // fragment as tall as its text, so the inline box covers it.
                let evm = ctx.measurer.metrics(&fonts[p.item]);
                fragments.push(Fragment {
                    source: it.source,
                    owner,
                    inline_path: it.path.clone(),
                    rect: Rect::new(pen, baseline - evm.ascent, w, evm.ascent + evm.descent),
                    baseline,
                    text: String::new(),
                    font: fonts[p.item],
                    color: ctx.style(owner).color,
                    decoration: TextDecoration::default(),
                    image_content: None,
                });
                pen += w;
                continue;
            }
            if let (Some(r), true) = (&replaced[p.item], p.text == OBJ) {
                let border_box = Rect::new(
                    pen + r.margin[3],
                    baseline + r.below - r.margin[2] - (r.content_h + r.inset[0] + r.inset[2]),
                    r.content_w + r.inset[1] + r.inset[3],
                    r.content_h + r.inset[0] + r.inset[2],
                );
                let content = Rect::new(
                    border_box.x + r.inset[3],
                    border_box.y + r.inset[0],
                    r.content_w,
                    r.content_h,
                );
                let is_block = blocks[p.item].is_some();
                if let Some(lb) = &blocks[p.item] {
                    let mut placed = lb.clone();
                    let old = placed.dims.border_box();
                    placed.translate(border_box.x - old.x, border_box.y - old.y);
                    ctx.inline_blocks.borrow_mut().push(placed);
                }
                fragments.push(Fragment {
                    source: it.source,
                    owner,
                    inline_path: it.path.clone(),
                    rect: border_box,
                    baseline,
                    text: String::new(),
                    font: fonts[p.item],
                    color: ctx.style(owner).color,
                    decoration: TextDecoration::default(),
                    // An inline-block paints itself (its box is a child of
                    // the block holding the line).
                    image_content: (!is_block).then_some(content),
                });
                pen += w;
                continue;
            }
            let decoration = *deco_cache.entry(owner).or_insert_with(|| {
                ctx.doc
                    .element_path(owner)
                    .into_iter()
                    .filter_map(|n| ctx.styles.get(n))
                    .fold(TextDecoration::default(), |acc, s| {
                        acc.union(s.text_decoration)
                    })
            });
            fragments.push(Fragment {
                source: it.source,
                owner,
                inline_path: it.path.clone(),
                rect: Rect::new(pen, baseline - vm.ascent, w, vm.ascent + vm.descent),
                baseline,
                text: p.text.clone(),
                font: fonts[p.item],
                color: ctx.style(owner).color,
                decoration,
                image_content: None,
            });
            pen += w;
        }
        if empty {
            continue;
        }
        if bst.ellipsis && bst.overflow != crate::style::Overflow::Visible && line_w > width + 0.5 {
            cut_with_ellipsis(ctx, &mut fragments, x + width);
        }
        // Inline boxes: union of fragment rects per inline element.
        let mut inline_boxes: Vec<InlineBox> = Vec::new();
        for f in &fragments {
            for &n in &f.inline_path {
                match inline_boxes.iter_mut().find(|b| b.node == n) {
                    Some(b) => b.rect = b.rect.union(&f.rect),
                    None => inline_boxes.push(InlineBox {
                        node: n,
                        rect: f.rect,
                    }),
                }
            }
        }
        out.push(LineBox {
            rect: Rect::new(
                x,
                top,
                if measuring { line_w + band_off } else { width },
                line_h,
            ),
            baseline: line_baseline,
            fragments,
            inline_boxes,
            end,
        });
        top += line_h;
    }
    (out, top - y)
}

/// `text-overflow: ellipsis`: end the line with `…` before `edge`, leaving
/// out what doesn't fit.
fn cut_with_ellipsis(ctx: &Ctx, fragments: &mut Vec<Fragment>, edge: f32) {
    let Some(i) = fragments.iter().position(|f| f.rect.right() > edge) else {
        return;
    };
    // The piece that crosses the edge, or one before it when `…` alone
    // doesn't fit there.
    for i in (0..=i).rev() {
        let f = &fragments[i];
        if f.image_content.is_some() || (f.text.is_empty() && i > 0) {
            continue;
        }
        let room = edge - f.rect.x;
        let fits = |t: &str| ctx.measurer.width(t, &f.font) <= room;
        let ends = f.text.char_indices().map(|(n, _)| n).collect::<Vec<_>>();
        let kept = ends
            .partition_point(|&n| fits(&format!("{}…", f.text[..n].trim_end())))
            .checked_sub(1);
        if let Some(k) = kept.or((i == 0).then_some(0)) {
            let end = ends.get(k).copied().unwrap_or(0);
            let text = format!("{}…", f.text[..end].trim_end());
            let w = ctx.measurer.width(&text, &f.font);
            let f = &mut fragments[i];
            f.rect.width = w;
            f.text = text;
            fragments.truncate(i + 1);
            return;
        }
    }
}

/// The baseline of the last line box inside `lb` (absolute y).
fn last_baseline(lb: &super::LayoutBox) -> Option<f32> {
    for c in lb.children.iter().rev() {
        if c.layer == super::Layer::Normal {
            if let Some(b) = last_baseline(c) {
                return Some(b);
            }
        }
    }
    lb.lines.last().map(|l| l.baseline)
}
