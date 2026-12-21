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
    let ItemKind::Edge { start, pad } = it.kind else {
        return 0.0;
    };
    let st = ctx.style(it.owner);
    let side = if start { 3 } else { 1 };
    if pad {
        st.padding[side].resolve(base).unwrap_or(0.0) + st.used_border()[side]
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
    let toks = tokenize(ctx, items);
    let fonts: Vec<FontSpec> = items.iter().map(|it| ctx.font(it.owner)).collect();
    let wraps = |item: usize| ctx.style(items[item].owner).white_space.wraps();
    let mut best = 0.0f32;
    let mut run = 0.0f32;
    for t in &toks {
        match t {
            Tok::Word { item, text } => run += ctx.measurer.width(text, &fonts[*item]),
            Tok::Space { item } => {
                if wraps(*item) {
                    best = best.max(run);
                    run = 0.0;
                } else {
                    run += ctx.measurer.width(" ", &fonts[*item]);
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
                let extra = st.padding[1].resolve(0.0).unwrap_or(0.0)
                    + st.padding[3].resolve(0.0).unwrap_or(0.0)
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
        let w = self.measure(item, text);
        self.cur_w += w;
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
        let total: f32 = cluster.iter().map(|(i, t)| self.measure(*i, t)).sum();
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
                let w = self.measure(*i, &s);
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
/// `text-align`. Returns the lines and their total height.
pub(crate) fn layout_lines(
    ctx: &Ctx,
    items: &[InlineItem],
    block: NodeId,
    x: f32,
    y: f32,
    width: f32,
) -> (Vec<LineBox>, f32) {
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
            let st = ctx.style(it.owner);
            let avail = if width >= 1.0e6 { 1.0e6 } else { width };
            let forced = if ctx.is_image(b.node)
                || st.display == crate::style::Display::Table
                || st.width.resolve(avail).is_some()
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
            if !matches!(it.kind, ItemKind::Replaced) {
                return None;
            }
            let info = ctx.size_image(it.owner, Some(width), None);
            let st = ctx.style(it.owner);
            let pad: [f32; 4] =
                std::array::from_fn(|i| st.padding[i].resolve(width).unwrap_or(0.0));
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
    let measuring = width >= 1.0e6;
    let band_fn = |i: usize| -> (f32, f32) {
        if measuring {
            return (0.0, width);
        }
        ctx.float_band(y + i as f32 * line_est, line_est, x, width)
    };
    let first = band_fn(0);
    let mut br = Breaker {
        ctx,
        items,
        fonts,
        replaced,
        edges: items
            .iter()
            .map(|it| edge_width(ctx, it, width.min(1.0e6)))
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
                let cluster_w: f32 = cluster.iter().map(|(it, t)| br.measure(*it, t)).sum();
                let space_w = pending_space.map(|s| br.measure(s, " ")).unwrap_or(0.0);
                if br.cur.is_empty() {
                    br.place_cluster(&cluster, wraps);
                } else if !wraps || br.cur_w + space_w + cluster_w <= br.width + 0.01 {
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

    let mut deco_cache: HashMap<NodeId, TextDecoration> = HashMap::new();
    let mut out = Vec::new();
    let mut top = y;
    for (li, (mut pieces, end)) in lines.into_iter().zip(ends).enumerate() {
        let (band_off, band_w) = bands.get(li).copied().unwrap_or((0.0, width));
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
        let mut measured = Vec::new();
        for p in &pieces {
            let font = fonts[p.item];
            let st = ctx.style(items[p.item].owner);
            if p.text == EDGE {
                measured.push((
                    br_edges[p.item],
                    crate::text::VMetrics {
                        ascent: 0.0,
                        descent: 0.0,
                    },
                ));
                continue;
            }
            if let (Some(r), true) = (&replaced[p.item], p.text == OBJ) {
                // The image's bottom margin edge sits on the baseline (a
                // control's text baseline does).
                max_a = max_a.max(r.outer_h - r.below);
                max_d = max_d.max(r.below);
                measured.push((
                    r.outer_w,
                    crate::text::VMetrics {
                        ascent: r.outer_h - r.below,
                        descent: r.below,
                    },
                ));
                continue;
            }
            let vm = ctx.measurer.metrics(&font);
            let half = (st.line_height_px() - (vm.ascent + vm.descent)) / 2.0;
            max_a = max_a.max(vm.ascent + half);
            max_d = max_d.max(vm.descent + half);
            let w = ctx.measurer.width(&p.text, &font);
            measured.push((w, vm));
        }
        let line_h = max_a + max_d;
        let baseline = top + max_a;
        let line_w: f32 = measured.iter().map(|(w, _)| *w).sum();
        let offset = match bst.text_align {
            TextAlign::Left | TextAlign::Justify => 0.0,
            TextAlign::Center => ((width - line_w) / 2.0).max(0.0),
            TextAlign::Right => (width - line_w).max(0.0),
        };
        let mut pen = x + offset;
        let mut fragments = Vec::new();
        for (p, (w, vm)) in pieces.iter().zip(measured) {
            let it = &items[p.item];
            let owner = it.owner;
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
                    if !measuring {
                        let mut placed = lb.clone();
                        let old = placed.dims.border_box();
                        placed.translate(border_box.x - old.x, border_box.y - old.y);
                        ctx.inline_blocks.borrow_mut().push(placed);
                    }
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
            rect: Rect::new(x, top, width, line_h),
            baseline,
            fragments,
            inline_boxes,
            end,
        });
        top += line_h;
    }
    (out, top - y)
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
