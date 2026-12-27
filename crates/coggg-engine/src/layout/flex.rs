//! Flex layout: CSS Flexible Box Layout.
//!
//! Supported: all four `flex-direction` values, `flex-wrap` (`nowrap`,
//! `wrap`, `wrap-reverse`), `flex-grow`, `flex-shrink` and `flex-basis`
//! (with the `flex` and `flex-flow` shorthands), `order`, `row-gap` /
//! `column-gap`, `justify-content`, `align-items`, `align-self`,
//! `align-content`, auto margins, `min-*` / `max-*` sizes and the
//! automatic minimum size of flex items. Lengths are resolved with the
//! freeze-and-repeat loop of CSS Flexbox §9.7. The contents of each item
//! are laid out by the ordinary block and inline code.
//!
//! The numbers the algorithm used for each item are kept in
//! [`FlexItemInfo`] on the item's box, so the inspector reports the actual
//! layout pass rather than recomputing it.

use super::align::{self, Put, Sides, StaticAt};
use super::{inline, size};
use super::{
    layout_block, AbsPending, BoxKind, BuildBlock, BuildChild, Ctx, Dimensions, Layer, LayoutBox,
    Rect,
};
use crate::dom::NodeId;
use crate::style::{
    fmt_size, format_px as px, ComputedStyle, ContentAlign, FlexDirection, FlexWrap, ItemAlign,
    Property, Safety, Size, SizeKey, Sizes,
};

/// What the flex algorithm computed for one item.
#[derive(Clone, Debug, PartialEq)]
pub struct FlexItemInfo {
    /// The flex container.
    pub container: NodeId,
    pub direction: FlexDirection,
    /// 0-based position among the container's items (after `order`), and
    /// their count.
    pub index: usize,
    pub item_count: usize,
    /// 0-based flex line, and the number of lines.
    pub line: usize,
    pub line_count: usize,
    /// The container's inner size along the main axis, when definite
    /// (always for rows; for columns only with a fixed `height`).
    pub available_main: Option<f32>,
    /// Gap between adjacent items, and the total of the gaps on this line.
    pub gap: f32,
    pub total_gaps: f32,
    /// Where the flex base size came from, in words.
    pub basis_source: String,
    /// Flex base size (content box, along the main axis).
    pub flex_base: f32,
    /// The base size clamped by the min and max sizes.
    pub hypothetical: f32,
    /// Minimum main size, and where it came from.
    pub min_main: f32,
    pub min_source: String,
    /// Maximum main size (`None` when there is none).
    pub max_main: Option<f32>,
    /// Margins, borders and padding along the main axis (auto margins
    /// count as 0 here).
    pub main_extras: f32,
    /// Sum of the line's outer hypothetical sizes.
    pub sum_outer_bases: f32,
    /// Available main size minus outer sizes and gaps, before flexing
    /// (negative when the items overflow).
    pub free_space: f32,
    pub grow: f32,
    pub total_grow: f32,
    pub shrink: f32,
    /// flex-shrink × flex base size, and its total over the line.
    pub scaled_shrink: f32,
    pub total_scaled_shrink: f32,
    /// Pixels added by growing (positive) or taken by shrinking (negative).
    pub share: f32,
    /// Set when a min or max size stopped the item from flexing further.
    pub clamp_note: Option<String>,
    /// Final content-box size along the main axis.
    pub main_size: f32,
    /// `main_size` plus `main_extras`.
    pub outer_main: f32,
    /// Main-axis placement (justify-content or auto margins), if notable.
    pub main_note: Option<String>,
    /// Cross-axis note (stretching or alignment), if any.
    pub cross_note: Option<String>,
}

impl FlexItemInfo {
    /// The item's share of the free space as a fraction (0..=1).
    pub fn share_fraction(&self) -> f32 {
        if self.share > 0.0 && self.total_grow > 0.0 {
            self.grow / self.total_grow.max(1.0)
        } else if self.share < 0.0 && self.total_scaled_shrink > 0.0 {
            self.scaled_shrink / self.total_scaled_shrink
        } else {
            0.0
        }
    }

    pub fn axis_size_name(&self) -> &'static str {
        if self.direction.is_row() {
            "width"
        } else {
            "height"
        }
    }
}

pub(crate) struct FlexOutput {
    pub children: Vec<LayoutBox>,
    pub content_height: f32,
    /// The height the items need by themselves.
    pub natural: f32,
    pub notes: Vec<String>,
}

fn ratio_text(grows: &[f32]) -> String {
    grows
        .iter()
        .map(|g| format!("{g}"))
        .collect::<Vec<_>>()
        .join(" : ")
}

/// One flex item while the algorithm runs.
struct Item<'a> {
    child: &'a BuildChild,
    st: Option<&'a ComputedStyle>,
    sz: Option<Sizes>,
    /// Resolved margins (top, right, bottom, left); `None` is `auto`.
    margin: [Option<f32>; 4],
    main_extras: f32,
    cross_extras: f32,
    base: f32,
    basis_source: String,
    min: f32,
    min_source: String,
    max: f32,
    hyp: f32,
    grow: f32,
    shrink: f32,
    align: ItemAlign,
    safety: Safety,
    lb: Option<LayoutBox>,
    main: f32,
    clamp_note: Option<String>,
}

impl Item<'_> {
    fn auto(&self, side: usize) -> bool {
        self.margin[side].is_none()
    }

    /// It is made as large as its line across the main axis.
    fn stretches(&self, ctx: &Ctx, row: bool) -> bool {
        let ((_, _), (cs, ce)) = sides(row);
        let auto = self.sz.as_ref().is_none_or(|s| {
            if !row {
                return s.width == Size::Auto;
            }
            // `stretch` is `auto` while the container's height isn't known.
            let around = || ctx.heights.borrow().last().copied().flatten();
            s.height == Size::Auto || s.height == Size::Key(SizeKey::Stretch) && around().is_none()
        });
        let small = matches!(self.child, BuildChild::Block(b) if ctx.is_small_control(b.node));
        matches!(self.align, ItemAlign::Stretch | ItemAlign::Normal)
            && auto
            && !small
            && !self.auto(cs)
            && !self.auto(ce)
    }

    /// How wide what is in it is, at least or at most.
    fn own(&self, ctx: &Ctx, b: &BuildBlock, max: bool, depth: usize) -> f32 {
        match self.child {
            BuildChild::Block(cb) => size::own_width(ctx, cb, max, depth + 1),
            BuildChild::Inline(i) if max => inline_max_width(ctx, i, b.node),
            BuildChild::Inline(i) => inline::min_content_width(ctx, i),
        }
    }
}

/// Sides of the margin array along each axis: (start, end).
fn sides(row: bool) -> ((usize, usize), (usize, usize)) {
    if row {
        ((3, 1), (0, 2))
    } else {
        ((0, 2), (3, 1))
    }
}

pub(crate) fn anonymous_box(lines: Vec<super::LineBox>, w: f32, h: f32) -> LayoutBox {
    LayoutBox {
        node: None,
        kind: BoxKind::Anonymous,
        dims: Dimensions {
            content: Rect::new(0.0, 0.0, w, h),
            ..Default::default()
        },
        children: Default::default(),
        lines,
        marker: None,
        notes: vec!["Anonymous flex item wrapping text".into()],
        flex_item: None,
        border_colors: None,
        layer: Layer::Normal,
        stuck: (0.0, 0.0),
        moved: (0.0, 0.0),
        cut: (false, false),
        rules: Vec::new(),
        whole: Default::default(),
        area: None,
        fit: super::Fit {
            own: h,
            natural: h,
            done: h,
            ..Default::default()
        },
    }
}

/// How wide a run of inline content is when nothing wraps.
pub(crate) fn inline_max_width(ctx: &Ctx, items: &[super::InlineItem], node: NodeId) -> f32 {
    ctx.width_of(super::WidthKey::run(items, true), || {
        let (lines, _) = inline::layout_lines(ctx, items, node, 0.0, 0.0, inline::MEASURING, true);
        let longest = lines.iter().map(|l| l.rect.width).fold(0.0, f32::max);
        longest + inline::floats_width(ctx, items)
    })
}

/// The first baseline inside a laid-out box (absolute y), if it has text.
fn first_baseline(lb: &LayoutBox) -> Option<f32> {
    if let Some(l) = lb.lines.first() {
        return Some(l.baseline);
    }
    lb.children
        .kids()
        .iter()
        .filter(|k| k.arc().layer == Layer::Normal)
        .find_map(|k| Some(first_baseline(k.arc())? + k.by().1))
}

fn outer_cross(lb: &LayoutBox, row: bool) -> f32 {
    let mb = lb.dims.margin_box();
    if row {
        mb.height
    } else {
        mb.width
    }
}

struct LineInfo {
    items: Vec<usize>,
    sum_outer: f32,
    gaps: f32,
    free: f32,
    grow_mode: bool,
    total_grow: f32,
    total_scaled: f32,
    cross: f32,
    /// How far the first and the last baselines of those aligned by them are
    /// from the top and the bottom of their margin boxes.
    first: (f32, f32),
    last: (f32, f32),
}

/// Resolve the flexible lengths of one line (CSS Flexbox §9.7).
fn resolve_line(items: &mut [Item], idx: &[usize], avail: Option<f32>, gap: f32) -> LineInfo {
    let gaps = gap * idx.len().saturating_sub(1) as f32;
    let sum_outer: f32 = idx
        .iter()
        .map(|&i| items[i].hyp + items[i].main_extras)
        .sum();
    let mut info = LineInfo {
        items: idx.to_vec(),
        sum_outer,
        gaps,
        free: 0.0,
        grow_mode: true,
        total_grow: idx.iter().map(|&i| items[i].grow).sum(),
        total_scaled: idx.iter().map(|&i| items[i].shrink * items[i].base).sum(),
        cross: 0.0,
        first: (0.0, 0.0),
        last: (0.0, 0.0),
    };
    let Some(avail) = avail else {
        for &i in idx {
            items[i].main = items[i].hyp;
        }
        return info;
    };
    info.free = avail - sum_outer - gaps;
    let grow_mode = info.free > 0.0;
    info.grow_mode = grow_mode;
    let factor = |it: &Item| if grow_mode { it.grow } else { it.shrink };
    let mut frozen: Vec<bool> = Vec::with_capacity(idx.len());
    let mut target: Vec<f32> = Vec::with_capacity(idx.len());
    for &i in idx {
        let it = &items[i];
        let freeze = factor(it) == 0.0
            || (grow_mode && it.base > it.hyp)
            || (!grow_mode && it.base < it.hyp);
        frozen.push(freeze);
        target.push(if freeze { it.hyp } else { it.base });
    }
    let bases: Vec<f32> = idx.iter().map(|&i| items[i].base).collect();
    let extras: Vec<f32> = idx.iter().map(|&i| items[i].main_extras).collect();
    let space = |frozen: &[bool], target: &[f32]| -> f32 {
        let used: f32 = (0..bases.len())
            .map(|k| (if frozen[k] { target[k] } else { bases[k] }) + extras[k])
            .sum();
        avail - gaps - used
    };
    let initial_free = space(&frozen, &target);
    for _ in 0..=idx.len() {
        if frozen.iter().all(|f| *f) {
            break;
        }
        let mut remaining = space(&frozen, &target);
        let sum_f: f32 = idx
            .iter()
            .enumerate()
            .filter(|(k, _)| !frozen[*k])
            .map(|(_, &i)| factor(&items[i]))
            .sum();
        if sum_f < 1.0 {
            let scaled = initial_free * sum_f;
            if scaled.abs() < remaining.abs() {
                remaining = scaled;
            }
        }
        let sum_scaled: f32 = idx
            .iter()
            .enumerate()
            .filter(|(k, _)| !frozen[*k])
            .map(|(_, &i)| items[i].shrink * items[i].base)
            .sum();
        let mut unclamped = target.clone();
        for (k, &i) in idx.iter().enumerate() {
            if frozen[k] {
                continue;
            }
            let it = &items[i];
            unclamped[k] = if grow_mode {
                if sum_f > 0.0 {
                    it.base + remaining * it.grow / sum_f
                } else {
                    it.base
                }
            } else if sum_scaled > 0.0 {
                it.base + remaining * (it.shrink * it.base) / sum_scaled
            } else {
                it.base
            };
        }
        let mut total_violation = 0.0;
        let mut violation = vec![0.0f32; idx.len()];
        for (k, &i) in idx.iter().enumerate() {
            if frozen[k] {
                continue;
            }
            let it = &items[i];
            let clamped = unclamped[k].min(it.max).max(it.min).max(0.0);
            violation[k] = clamped - unclamped[k];
            total_violation += violation[k];
            target[k] = clamped;
        }
        for (k, &i) in idx.iter().enumerate() {
            if frozen[k] {
                continue;
            }
            let freeze = if total_violation.abs() < 0.001 {
                true
            } else if total_violation > 0.0 {
                violation[k] > 0.0
            } else {
                violation[k] < 0.0
            };
            if freeze {
                frozen[k] = true;
                let it = &mut items[i];
                if violation[k] > 0.001 {
                    it.clamp_note = Some(format!(
                        "Its minimum size ({}, {}) stopped it shrinking to {}",
                        px(it.min),
                        it.min_source,
                        px(unclamped[k])
                    ));
                } else if violation[k] < -0.001 {
                    it.clamp_note = Some(format!(
                        "Its maximum size ({}) stopped it growing to {}",
                        px(it.max),
                        px(unclamped[k])
                    ));
                }
            }
        }
    }
    for (k, &i) in idx.iter().enumerate() {
        items[i].main = target[k];
    }
    info
}

/// Put an item laid out before back where [`layout_flex`] first had it: at
/// the origin, with its own height and without its share of auto margins.
fn start_over(lb: &mut LayoutBox, auto_margins: [bool; 4]) {
    for (side, auto) in auto_margins.into_iter().enumerate() {
        if auto {
            set_margin(lb, side, 0.0);
        }
    }
    let mb = lb.dims.margin_box();
    lb.translate(-mb.x, -mb.y);
    lb.dims.content.height = lb.fit.own;
    lb.layer = Layer::Normal;
    lb.notes
        .retain(|n| !n.starts_with(STRETCHED) && !n.contains(BY_CONTAINER));
}

const STRETCHED: &str = "Stretched from";
const BY_CONTAINER: &str = "set by the flex container (flex base";

/// The sides of a flex container along its main and its cross axis, for an
/// item with a direction of its own.
fn axes(st: &ComputedStyle, own_rtl: bool) -> (Sides, Sides) {
    let row = st.flex_direction.is_row();
    let turn = |s: Sides, yes: bool| Sides {
        flow: if yes { 1.0 - s.flow } else { s.flow },
        ..s
    };
    let across = Sides::across(st.rtl, own_rtl);
    let (main, cross) = if row {
        (across, Sides::DOWN)
    } else {
        (Sides::DOWN, across)
    };
    (
        turn(main, st.flex_direction.is_reverse()),
        turn(cross, st.flex_wrap == FlexWrap::WrapReverse),
    )
}

/// Where in the content box of a flex or grid container `st` an absolutely
/// positioned child would be: as if it was there alone.
pub(crate) fn static_place(_ctx: &Ctx, st: &ComputedStyle, child: &ComputedStyle) -> StaticAt {
    let of = |own: Option<ItemAlign>, own_p, all: ItemAlign, all_p| match own {
        Some(a) => (a, child.safeties.of(own_p)),
        None => (all, st.safeties.of(all_p)),
    };
    let (a, safety) = of(
        child.align_self,
        Property::AlignSelf,
        st.align_items,
        Property::AlignItems,
    );
    let (across, down) = if st.display == crate::style::Display::Grid {
        let (j, js) = of(
            child.justify_self,
            Property::JustifySelf,
            st.justify_items,
            Property::JustifyItems,
        );
        (
            align::item(j, js, Sides::across(st.rtl, child.rtl)),
            align::item(a, safety, Sides::DOWN),
        )
    } else {
        let (main, cross) = axes(st, child.rtl);
        let main = align::alone(
            st.justify_content,
            st.safeties.of(Property::JustifyContent),
            main,
        );
        let cross = align::item(a, safety, cross);
        if st.flex_direction.is_row() {
            (main, cross)
        } else {
            (cross, main)
        }
    };
    StaticAt {
        across,
        down,
        ..StaticAt::point(NodeId(0), 0.0, 0.0)
    }
}

/// How far the first (or last) baseline of a box is from the top of its
/// margin box, and from its bottom. Without one, its bottom border stands
/// in.
pub(crate) fn baselines(lb: &LayoutBox, last: bool) -> (f32, f32) {
    let mb = lb.dims.margin_box();
    let at = match last {
        true => inline::last_baseline(lb),
        false => first_baseline(lb),
    };
    let at = at.unwrap_or(lb.dims.border_box().bottom());
    (at - mb.y, mb.bottom() - at)
}

/// Lay out the items of flex container `b`, whose content box is `at` (its
/// height doesn't count: `definite_height` is the one known, if any).
/// `old` has the items' boxes when this is done again for another height;
/// they are used again as long as their width stays.
pub(crate) fn layout_flex(
    ctx: &Ctx,
    b: &BuildBlock,
    at: Rect,
    definite_height: Option<f32>,
    depth: usize,
    old: Vec<LayoutBox>,
) -> FlexOutput {
    let (x, y, width) = (at.x, at.y, at.width);
    let again = !old.is_empty();
    let mut old: Vec<Option<LayoutBox>> = old.into_iter().map(Some).collect();
    let st = ctx.style(b.node);
    let dir = st.flex_direction;
    let row = dir.is_row();
    let multi = st.flex_wrap != FlexWrap::NoWrap;
    // The height that percentages are of.
    let around = ctx.heights.borrow().last().copied().flatten();
    let (row_gap, column_gap) = st.gaps(width, around);
    let (main_gap, cross_gap) = if row {
        (column_gap, row_gap)
    } else {
        (row_gap, column_gap)
    };
    let avail_main = if row { Some(width) } else { definite_height };
    let cross_def = if row { definite_height } else { Some(width) };
    let ((ms, me), (cs, ce)) = sides(row);

    // Absolutely positioned children are not flex items: they wait for
    // their containing block.
    let mut order: Vec<(i32, usize)> = Vec::new();
    for (i, c) in b.children.iter().enumerate() {
        let mut ord = 0;
        if let BuildChild::Block(cb) = c {
            if !cb.anon_table {
                let cst = ctx.style(cb.node);
                if cst.is_out_of_flow() {
                    if !again {
                        ctx.wait(AbsPending {
                            block: cb.clone(),
                            at: StaticAt::point(cb.node, x, y),
                        });
                    }
                    continue;
                }
                ord = cst.order;
            }
        }
        order.push((ord, i));
    }
    order.sort();
    let reordered = order.windows(2).any(|w| w[0].1 > w[1].1);

    // Flex base sizes, min and max sizes, hypothetical sizes.
    let mut items: Vec<Item> = Vec::with_capacity(order.len());
    for &(_, ci) in &order {
        let child = &b.children[ci];
        let ist = match child {
            BuildChild::Block(cb) if !cb.anon_table => Some(ctx.style(cb.node)),
            _ => None,
        };
        let margin: [Option<f32>; 4] = match ist {
            Some(s) => std::array::from_fn(|k| s.margin[k].resolve(width)),
            None => [Some(0.0); 4],
        };
        let m = |k: usize| margin[k].unwrap_or(0.0);
        let (across, down) = ist.map_or((0.0, 0.0), |s| s.inner_edges(width));
        let (main_pb, cross_pb) = if row { (across, down) } else { (down, across) };
        let (align, safety) = match ist.and_then(|s| Some((s, s.align_self?))) {
            Some((s, a)) => (a, s.safeties.of(Property::AlignSelf)),
            None => (st.align_items, st.safeties.of(Property::AlignItems)),
        };
        let mut it = Item {
            child,
            st: ist,
            sz: ist.map(|s| s.sizes(width)),
            margin,
            main_extras: m(ms) + m(me) + main_pb,
            cross_extras: m(cs) + m(ce) + cross_pb,
            base: 0.0,
            basis_source: String::new(),
            min: 0.0,
            min_source: "min-size is 0".into(),
            max: f32::INFINITY,
            hyp: 0.0,
            grow: ist.map_or(0.0, |s| s.flex_grow),
            shrink: ist.map_or(1.0, |s| s.flex_shrink),
            align,
            safety,
            lb: None,
            main: 0.0,
            clamp_note: None,
        };
        let had = old.get_mut(items.len()).and_then(Option::take);
        if row {
            size_in_row(
                ctx,
                b,
                &mut it,
                (width, cross_def.filter(|_| !multi)),
                depth,
            );
            if let Some(o) = had {
                old[items.len()] = Some(o);
            }
        } else {
            size_in_column(ctx, b, &mut it, (width, multi), had, depth);
        }
        it.hyp = it.base.min(it.max).max(it.min).max(0.0);
        items.push(it);
    }
    let n = items.len();

    // Collect the items into lines.
    let mut line_idx: Vec<Vec<usize>> = Vec::new();
    let mut cur: Vec<usize> = Vec::new();
    let mut used = 0.0;
    for (i, it) in items.iter().enumerate() {
        let outer = it.hyp + it.main_extras;
        if multi && !cur.is_empty() {
            if let Some(a) = avail_main {
                if used + main_gap + outer > a + 0.01 {
                    line_idx.push(std::mem::take(&mut cur));
                    used = 0.0;
                }
            }
        }
        if !cur.is_empty() {
            used += main_gap;
        }
        used += outer;
        cur.push(i);
    }
    if !cur.is_empty() {
        line_idx.push(cur);
    }
    let mut lines: Vec<LineInfo> = line_idx
        .iter()
        .map(|idx| resolve_line(&mut items, idx, avail_main, main_gap))
        .collect();

    // Main sizes are known: lay out row items at their width, and give
    // column items their height.
    for (i, it) in items.iter_mut().enumerate() {
        let main = it.main;
        if row {
            let same = |o: &LayoutBox| (o.dims.content.width - main).abs() < 0.01;
            let lb = match it.child {
                _ if old.get(i).and_then(Option::as_ref).is_some_and(same)
                    && !(it.st.is_some_and(super::by_height)
                        && matches!(it.child, BuildChild::Block(b) if ctx.keeps_size(b.node))) =>
                {
                    let mut o = old[i].take().expect("checked");
                    start_over(&mut o, std::array::from_fn(|k| it.margin[k].is_none()));
                    // Parts of the container's height, now that it is known.
                    if let (Some(s), BuildChild::Block(cb)) = (it.st, it.child) {
                        if super::by_height(s) {
                            let h = super::again_height(ctx, s, &o, width);
                            super::fit_height(ctx, cb, &mut o, h, depth + 1);
                        }
                    }
                    o
                }
                BuildChild::Block(cb) => {
                    let share = main - it.base;
                    let why = if share > 0.01 {
                        format!(
                            "set by the flex container: flex base {} + {} share of the free space",
                            px(it.base),
                            px(share)
                        )
                    } else if share < -0.01 {
                        format!(
                            "set by the flex container: flex base {} shrunk by {}",
                            px(it.base),
                            px(-share)
                        )
                    } else {
                        format!(
                            "set by the flex container: its hypothetical size ({})",
                            px(main)
                        )
                    };
                    layout_block(ctx, cb, 0.0, width, 0.0, depth + 1, Some((main, why)))
                }
                BuildChild::Inline(inl) => text_item(ctx, inl, b.node, main),
            };
            it.lb = Some(lb);
        } else if let Some(lb) = it.lb.as_mut() {
            if (lb.dims.content.height - main).abs() > 0.01 {
                lb.notes.push(format!(
                    "Height {}: set by the flex container (flex base {}{})",
                    px(main),
                    px(it.base),
                    if main > it.base {
                        format!(" + {} share of the free space", px(main - it.base))
                    } else {
                        format!(" shrunk by {}", px(it.base - main))
                    }
                ));
            }
            fit_item(ctx, it.child, lb, main, around.is_some(), depth);
        }
    }

    // Cross sizes of the lines.
    let by_baseline = |it: &Item| -> Option<bool> {
        let last = match it.align {
            ItemAlign::Baseline => false,
            ItemAlign::LastBaseline => true,
            _ => return None,
        };
        (row && !it.auto(cs) && !it.auto(ce)).then_some(last)
    };
    for line in lines.iter_mut() {
        let mut max_outer = 0.0f32;
        for &i in &line.items {
            let Some(lb) = items[i].lb.as_ref() else {
                continue;
            };
            match by_baseline(&items[i]) {
                Some(last) => {
                    let (a, d) = baselines(lb, last);
                    let all = if last {
                        &mut line.last
                    } else {
                        &mut line.first
                    };
                    *all = (all.0.max(a), all.1.max(d));
                }
                None => max_outer = max_outer.max(outer_cross(lb, row)),
            }
        }
        line.cross = max_outer
            .max(line.first.0 + line.first.1)
            .max(line.last.0 + line.last.1);
    }
    let gaps_between = cross_gap * lines.len().saturating_sub(1) as f32;
    let natural_cross: f32 = lines.iter().map(|l| l.cross).sum::<f32>() + gaps_between;
    if !multi {
        if let (Some(c), Some(line)) = (cross_def, lines.first_mut()) {
            line.cross = c;
        }
    }
    let lines_total: f32 = lines.iter().map(|l| l.cross).sum::<f32>() + gaps_between;
    let container_cross = cross_def.unwrap_or(lines_total);

    // align-content: share the container's spare cross space among lines.
    let (main_sides, cross_sides) = axes(st, false);
    let mut line_pos = Vec::with_capacity(lines.len());
    {
        let mut free = if multi {
            container_cross - lines_total
        } else {
            0.0
        };
        let stretch = matches!(
            st.align_content,
            ContentAlign::Stretch | ContentAlign::Normal
        );
        if multi && stretch && free > 0.0 && !lines.is_empty() {
            let add = free / lines.len() as f32;
            for l in lines.iter_mut() {
                l.cross += add;
            }
            free = 0.0;
        }
        let (lead, between) = if multi {
            let safety = st.safeties.of(Property::AlignContent);
            align::content(st.align_content, safety, cross_sides, free, lines.len())
        } else {
            (0.0, 0.0)
        };
        let mut p = lead;
        for l in &lines {
            line_pos.push(p);
            p += l.cross + cross_gap + between;
        }
    }

    // Stretch items whose cross size is auto.
    for line in &lines {
        for &i in &line.items {
            let it = &mut items[i];
            if !it.stretches(ctx, row) {
                continue;
            }
            let mut target = (line.cross - it.cross_extras).max(0.0);
            let lb = it.lb.as_mut().unwrap();
            if let (Some(s), Some(sz), BuildChild::Block(cb)) = (it.st, &it.sz, it.child) {
                target = if row {
                    ctx.clamp_height(s, sz, target, lb.fit.natural, width)
                } else {
                    let room = (width, width - it.cross_extras);
                    size::clamp_width(ctx, cb, sz, target, room, false, depth + 1)
                };
            }
            if row {
                let before = lb.dims.content.height;
                if (target - before).abs() > 0.01 {
                    lb.notes.push(format!(
                        "{STRETCHED} {} to {} tall to fill the flex line (align-items: stretch)",
                        px(before),
                        px(target)
                    ));
                }
                fit_item(ctx, it.child, lb, target, true, depth);
            } else if (lb.dims.content.width - target).abs() > 0.01 {
                if let BuildChild::Block(cb) = it.child {
                    let why = "stretched to fill the flex line (align-items: stretch)".into();
                    let mut nb =
                        layout_block(ctx, cb, 0.0, width, 0.0, depth + 1, Some((target, why)));
                    fit_item(ctx, it.child, &mut nb, it.main, around.is_some(), depth);
                    *lb = nb;
                } else {
                    lb.dims.content.width = target;
                }
            }
        }
    }

    // Place the items: main axis by line, then cross axis.
    let longest = |of: &dyn Fn(&Item) -> f32| {
        let line = |l: &LineInfo| l.items.iter().map(|&i| of(&items[i])).sum::<f32>() + l.gaps;
        lines.iter().map(line).fold(0.0, f32::max)
    };
    let main_len = avail_main.unwrap_or_else(|| longest(&|i| i.main + i.main_extras));
    let natural = if row {
        natural_cross
    } else {
        longest(&|i| i.hyp + i.main_extras)
    };
    let mut children: Vec<Option<LayoutBox>> = (0..n).map(|_| None).collect();
    let line_count = lines.len();
    for (li, line) in lines.iter().enumerate() {
        let outer_main: Vec<f32> = line
            .items
            .iter()
            .map(|&i| items[i].main + items[i].main_extras)
            .collect();
        let free = main_len - outer_main.iter().sum::<f32>() - line.gaps;
        let auto_count: usize = line
            .items
            .iter()
            .map(|&i| items[i].auto(ms) as usize + items[i].auto(me) as usize)
            .sum();
        let auto_share = if free > 0.0 && auto_count > 0 {
            free / auto_count as f32
        } else {
            0.0
        };
        let (lead, between) = if auto_share > 0.0 {
            (0.0, 0.0)
        } else {
            let safety = st.safeties.of(Property::JustifyContent);
            align::content(
                st.justify_content,
                safety,
                main_sides,
                free,
                line.items.len(),
            )
        };
        let line_phys = if cross_sides.flow > 0.5 {
            container_cross - line_pos[li] - line.cross
        } else {
            line_pos[li]
        };
        let mut pos = lead;
        for (k, &i) in line.items.iter().enumerate() {
            let baseline = by_baseline(&items[i]);
            let it = &mut items[i];
            let mut lb = it.lb.take().unwrap();
            // Main axis.
            let mut main_note = None;
            let mut outer = outer_main[k];
            if auto_share > 0.0 {
                let mut parts = Vec::new();
                for side in [ms, me] {
                    if it.auto(side) {
                        set_margin(&mut lb, side, auto_share);
                        outer += auto_share;
                        parts.push(side_name(side));
                    }
                }
                if !parts.is_empty() {
                    main_note = Some(format!(
                        "Auto margin ({}) takes {} of the line's free space",
                        parts.join(" and "),
                        px(auto_share)
                    ));
                }
            } else if free.abs() > 0.01 && st.justify_content != ContentAlign::Normal {
                main_note = Some(format!(
                    "Placed by justify-content: {} ({} of free space on its line)",
                    st.justify_content.css(),
                    px(free)
                ));
            }
            let main_phys = if main_sides.flow > 0.5 {
                main_len - pos - outer
            } else {
                pos
            };
            pos += outer + main_gap + between;

            // Cross axis.
            let oc = outer_cross(&lb, row);
            let lf = line.cross - oc;
            let mut cross_note = None;
            let cross_auto = it.auto(cs) as usize + it.auto(ce) as usize;
            let own_rtl = it.st.map_or(st.rtl, |s| s.rtl);
            let own_sides = axes(st, own_rtl).1;
            let offset = if cross_auto > 0 && lf > 0.0 {
                let share = lf / cross_auto as f32;
                for side in [cs, ce] {
                    if it.auto(side) {
                        set_margin(&mut lb, side, share);
                    }
                }
                cross_note = Some(format!(
                    "Auto margin in the cross direction takes {} of the line's spare space",
                    px(lf)
                ));
                0.0
            } else if cross_auto > 0 {
                Put::at(own_sides.start).offset(lf)
            } else if let Some(last) = baseline {
                let (asc, desc) = baselines(&lb, last);
                let (a, d) = if last { line.last } else { line.first };
                if last == (own_sides.flow > 0.5) {
                    a - asc
                } else {
                    lf - (d - desc)
                }
            } else {
                align::item(it.align, it.safety, own_sides).offset(lf)
            };
            let stretch = matches!(it.align, ItemAlign::Stretch | ItemAlign::Normal);
            if cross_note.is_none() && !stretch && lf.abs() > 0.01 {
                cross_note = Some(format!(
                    "Aligned by {}: {}",
                    if it.st.and_then(|s| s.align_self).is_some() {
                        "align-self"
                    } else {
                        "align-items"
                    },
                    it.align.css()
                ));
            } else if stretch {
                cross_note = cross_note.or_else(|| {
                    lb.notes
                        .iter()
                        .rev()
                        .find(|n| n.starts_with(STRETCHED))
                        .cloned()
                        .or_else(|| {
                            (!row).then(|| "Width fills the line (align-items: stretch)".into())
                        })
                });
            }
            let cross_phys = line_phys + offset;

            let (tx, ty) = if row {
                (x + main_phys, y + cross_phys)
            } else {
                (x + cross_phys, y + main_phys)
            };
            let mb = lb.dims.margin_box();
            lb.translate(tx - mb.x, ty - mb.y);
            let share = it.main - it.base;
            lb.flex_item = Some(Box::new(FlexItemInfo {
                container: b.node,
                direction: dir,
                index: i,
                item_count: n,
                line: li,
                line_count,
                available_main: avail_main,
                gap: main_gap,
                total_gaps: line.gaps,
                basis_source: it.basis_source.clone(),
                flex_base: it.base,
                hypothetical: it.hyp,
                min_main: it.min,
                min_source: it.min_source.clone(),
                max_main: it.max.is_finite().then_some(it.max),
                main_extras: it.main_extras,
                sum_outer_bases: line.sum_outer,
                free_space: line.free,
                grow: it.grow,
                total_grow: line.total_grow,
                shrink: it.shrink,
                scaled_shrink: it.shrink * it.base,
                total_scaled_shrink: line.total_scaled,
                share,
                clamp_note: it.clamp_note.clone(),
                main_size: it.main,
                outer_main: it.main + it.main_extras,
                main_note,
                cross_note,
            }));
            if let Some(c) = it.clamp_note.as_ref().filter(|c| !lb.notes.contains(c)) {
                lb.notes.push(c.clone());
            }
            children[i] = Some(lb);
        }
    }

    let content_height = if row { container_cross } else { main_len };
    let grows: Vec<f32> = items.iter().map(|i| i.grow).collect();
    let mut notes = vec![format!(
        "Flex container ({}{}): {n} item(s) on {} line(s), gap {}",
        dir.css(),
        match st.flex_wrap {
            FlexWrap::NoWrap => "",
            FlexWrap::Wrap => ", wrap",
            FlexWrap::WrapReverse => ", wrap-reverse",
        },
        line_count.max(1),
        px(main_gap)
    )];
    if reordered {
        notes.push("The order property changes the order the items are laid out in".into());
    }
    let axis = if row { "width" } else { "height" };
    for (li, l) in lines.iter().enumerate() {
        let label = if line_count > 1 {
            format!("Line {}: ", li + 1)
        } else {
            String::new()
        };
        match avail_main {
            Some(a) => {
                notes.push(format!(
                    "{label}available {axis} {}; items' outer hypothetical sizes add up to {}, leaving {} of free space",
                    px(a),
                    px(l.sum_outer),
                    px(l.free)
                ));
                if l.free > 0.0 && l.items.iter().any(|&i| items[i].grow > 0.0) {
                    let g: Vec<f32> = l.items.iter().map(|&i| grows[i]).collect();
                    notes.push(format!(
                        "{label}free space is shared by flex-grow in the ratio {}",
                        ratio_text(&g)
                    ));
                } else if l.free < 0.0 {
                    if l.items.iter().any(|&i| items[i].shrink > 0.0) {
                        notes.push(format!(
                            "{label}items overflow by {}, so they shrink in proportion to flex-shrink × flex base size",
                            px(-l.free)
                        ));
                    } else {
                        notes.push(format!(
                            "{label}items overflow by {} and none of them may shrink",
                            px(-l.free)
                        ));
                    }
                }
            }
            None => notes.push(format!(
                "{label}height is auto, so there is no free space to grow into: items keep their hypothetical heights"
            )),
        }
    }
    if st.justify_content != ContentAlign::Normal {
        notes.push(format!("justify-content: {}", st.justify_content.css()));
    }
    if st.align_items != ItemAlign::Normal {
        notes.push(format!("align-items: {}", st.align_items.css()));
    }
    if multi && st.align_content != ContentAlign::Normal {
        notes.push(format!("align-content: {}", st.align_content.css()));
    }
    FlexOutput {
        children: children.into_iter().flatten().collect(),
        content_height,
        natural,
        notes,
    }
}

/// The box around text that lies in a flex or grid container by itself.
pub(crate) fn text_item(ctx: &Ctx, items: &[super::InlineItem], node: NodeId, w: f32) -> LayoutBox {
    let mark = ctx.inline_mark();
    let (lines, h) = inline::layout_lines(ctx, items, node, 0.0, 0.0, w, true);
    let mut a = anonymous_box(lines, w, h);
    a.children = ctx.take_inline_blocks(mark).into();
    a.fit.statics = ctx.marked.take();
    a
}

/// `flex-basis` for the content box, or what it stands for if it is `auto`.
fn basis<'a>(it: &'a Item, main: &'a Size, inner: f32) -> (std::borrow::Cow<'a, Size>, bool) {
    use std::borrow::Cow;
    match it.st.map(|s| (&s.flex_basis, s.border_box)) {
        None | Some((Size::Auto, _)) => (Cow::Borrowed(main), false),
        Some((s, true)) => (Cow::Owned(s.within(inner)), true),
        Some((s, false)) => (Cow::Borrowed(s), true),
    }
}

/// The flex base size of an item in a row, and between what its width has to
/// be. `cross`: the height of the container's only line, if it is known.
fn size_in_row(
    ctx: &Ctx,
    b: &BuildBlock,
    it: &mut Item,
    (width, cross): (f32, Option<f32>),
    depth: usize,
) {
    let (Some(s), Some(sz), BuildChild::Block(cb)) = (it.st, it.sz.clone(), it.child) else {
        it.base = it.own(ctx, b, true, depth);
        it.basis_source = format!("anonymous text item: max-content width ({})", px(it.base));
        it.min = it.own(ctx, b, false, depth);
        it.min_source = "the longest word of the text".into();
        return;
    };
    let room = (width, width - it.main_extras);
    let of = |s: &Size| size::width_for(ctx, cb, s, room, depth + 1);
    // Its height, as far as it is known before the width.
    let known_h = ctx.height_for(s, &sz.height, width).or_else(|| {
        let h = cross.filter(|_| it.stretches(ctx, true))? - it.cross_extras;
        Some(h.max(0.0))
    });
    let known_h = known_h.map(|h| ctx.clamp_height(s, &sz, h, h, width));
    let shaped = known_h.and_then(|h| size::ratio_width(s, width, h));

    let inner = s.inner_edges(width).0;
    let (basis, by_basis) = basis(it, &sz.width, inner);
    let name = match (by_basis, &*basis) {
        (true, _) => "flex-basis".to_string(),
        (false, Size::Auto) => "flex-basis and width are auto".into(),
        _ => "flex-basis is auto, so the width property is used".into(),
    };
    let (base, why) = match &*basis {
        Size::Auto | Size::Key(SizeKey::Content) => match shaped {
            Some(w) => (
                w,
                format!("{name}: its height times the aspect-ratio ({})", px(w)),
            ),
            None => {
                let w = it.own(ctx, b, true, depth);
                (
                    w,
                    format!(
                        "{name}, so the content's max-content width ({}) is used",
                        px(w)
                    ),
                )
            }
        },
        v => {
            let w = of(v).unwrap_or(0.0);
            let why = match v {
                Size::Px(_) => format!("{name}: {}", px(w)),
                v => format!(
                    "{name}: {} with {} of room in the container",
                    fmt_size(v, "auto"),
                    px(width)
                ),
            };
            (w, why)
        }
    };
    it.max = of(&sz.max_width).unwrap_or(f32::INFINITY);
    if sz.min_width != Size::Auto {
        it.min = of(&sz.min_width).unwrap_or(0.0);
        it.min_source = format!("min-width: {}", fmt_size(&s.min_width, "auto"));
    } else if size::shows_all(s) {
        let mut least = it.own(ctx, b, false, depth);
        if s.aspect_ratio.is_some() {
            let of = |v: &Size| ctx.height_for(s, v, width);
            let of = |v: &Size| of(v).and_then(|h| size::ratio_width(s, width, h));
            least = of(&sz.max_height).map_or(least, |m| least.min(m));
            least = of(&sz.min_height).map_or(least, |m| least.max(m));
        }
        if let (false, Some(w)) = (sz.width.is_key(), of(&sz.width)) {
            least = least.min(w);
        }
        it.min = least.min(it.max);
        it.min_source = format!(
            "min-width is auto, so the content's min-content width ({}) is the floor",
            px(it.min)
        );
    }
    (it.base, it.basis_source) = (base, why);
}

/// The same in a column. An item's width comes first there: it is laid out
/// at it to find how high its content is. `had` is its box from before.
fn size_in_column(
    ctx: &Ctx,
    b: &BuildBlock,
    it: &mut Item,
    (width, multi): (f32, bool),
    had: Option<LayoutBox>,
    depth: usize,
) {
    let free = width - it.cross_extras;
    let room = (width, free);
    let fills = it.stretches(ctx, false) && !multi;
    let filled = || "fills the column container (align-items: stretch)".to_string();
    let anew = |mut o: LayoutBox, margin: &[Option<f32>; 4]| {
        start_over(&mut o, std::array::from_fn(|k| margin[k].is_none()));
        o
    };
    let (Some(s), Some(sz), BuildChild::Block(cb)) = (it.st, it.sz.clone(), it.child) else {
        let w = match fills {
            true => free,
            false => {
                let (min, max) = (it.own(ctx, b, false, depth), it.own(ctx, b, true, depth));
                free.max(min).min(max)
            }
        }
        .max(0.0);
        let lb = match (had, it.child) {
            (Some(o), _) => anew(o, &it.margin),
            (None, BuildChild::Inline(inl)) => text_item(ctx, inl, b.node, w),
            (None, BuildChild::Block(cb)) => {
                layout_block(ctx, cb, 0.0, width, 0.0, depth + 1, Some((w, filled())))
            }
        };
        it.base = lb.dims.content.height;
        it.min = it.base;
        it.basis_source = format!("anonymous text item: content height ({})", px(it.base));
        it.lb = Some(lb);
        return;
    };
    let inner = s.inner_edges(width).1;
    let (basis, by_basis) = basis(it, &sz.height, inner);
    let known = |v: &Size| ctx.height_for(s, v, width);
    let lb = match had {
        Some(o) => anew(o, &it.margin),
        None => {
            let set = size::width_for(ctx, cb, &sz.width, room, depth + 1);
            let shaped = || {
                s.aspect_ratio?;
                let h = known(&basis)?;
                size::ratio_width(s, width, ctx.clamp_height(s, &sz, h, h, width))
            };
            let (w, why, by_ratio) = if let Some(w) = set {
                let why = format!("width is {}", fmt_size(&s.width, "auto"));
                (w, why, false)
            } else if fills {
                (free.max(0.0), filled(), false)
            } else if let Some(w) = shaped() {
                (w, "its height times the aspect-ratio".into(), true)
            } else {
                let fit = Size::Key(SizeKey::Fit);
                let w = size::width_for(ctx, cb, &fit, room, depth + 1).unwrap_or(0.0);
                let why = format!("fit-content: as its content within {} available", px(free));
                (w, why, s.aspect_ratio.is_some())
            };
            let w = size::clamp_width(ctx, cb, &sz, w, room, by_ratio, depth + 1);
            let forced = Some((w, format!("Width {why}")));
            layout_block(ctx, cb, 0.0, width, 0.0, depth + 1, forced)
        }
    };
    let own = lb.fit.natural;
    let w = lb.dims.content.width;
    let shaped = size::ratio_height(s, width, w);
    let content = shaped.unwrap_or(own);
    let name = if by_basis { "flex-basis" } else { "height" };
    (it.base, it.basis_source) = match (&*basis, known(&basis)) {
        (v, Some(h)) => (h, format!("{name}: {} ({})", fmt_size(v, "auto"), px(h))),
        (v, None) if v.is_relative() => (
            content,
            format!(
                "{name}: a percentage of an auto height cannot be resolved, so the content height ({}) is used",
                px(content)
            ),
        ),
        _ => (
            content,
            format!(
                "flex-basis and height are auto, so the content height ({}) is used",
                px(content)
            ),
        ),
    };
    let of = |v: &Size| match v {
        Size::Key(SizeKey::Stretch) => known(v),
        v if v.is_key() => Some(own),
        v => known(v),
    };
    it.max = of(&sz.max_height).unwrap_or(f32::INFINITY);
    if sz.min_height != Size::Auto {
        it.min = of(&sz.min_height).unwrap_or(0.0);
        it.min_source = format!("min-height: {}", fmt_size(&s.min_height, "auto"));
    } else if size::shows_all(s) {
        let mut least = own;
        if shaped.is_some() {
            let by = |v: &Size| {
                v.resolve_size(width)
                    .and_then(|w| size::ratio_height(s, width, w))
            };
            least = by(&sz.max_width).map_or(least, |m| least.min(m));
            least = by(&sz.min_width).map_or(least, |m| least.max(m));
        }
        if let Some(h) = known(&sz.height) {
            least = least.min(h);
        }
        it.min = least.min(it.max);
        it.min_source = format!(
            "min-height is auto, so the content height ({}) is the floor",
            px(it.min)
        );
    }
    it.lb = Some(lb);
}

fn side_name(side: usize) -> &'static str {
    ["top", "right", "bottom", "left"][side]
}

/// Give an item its final height.
/// `known`: what is in the item can go by it.
fn fit_item(ctx: &Ctx, child: &BuildChild, lb: &mut LayoutBox, h: f32, known: bool, depth: usize) {
    ctx.soft.set(!known);
    match child {
        BuildChild::Block(cb) => super::fit_height(ctx, cb, lb, h, depth + 1),
        BuildChild::Inline(_) => lb.dims.content.height = h,
    }
    ctx.soft.set(false);
}

fn set_margin(lb: &mut LayoutBox, side: usize, v: f32) {
    match side {
        0 => lb.dims.margin.top = v,
        1 => lb.dims.margin.right = v,
        2 => lb.dims.margin.bottom = v,
        _ => lb.dims.margin.left = v,
    }
}
