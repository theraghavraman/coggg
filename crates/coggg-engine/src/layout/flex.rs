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

use super::inline;
use super::{
    horizontal_extras, layout_block, AbsPending, BoxKind, BuildBlock, BuildChild, Ctx, Dimensions,
    Layer, LayoutBox, Rect,
};
use crate::dom::NodeId;
use crate::style::{
    fmt_size, format_px as px, ComputedStyle, ContentAlign, Display, FlexDirection, FlexWrap,
    ItemAlign, Overflow, Position, Size,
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
    pub notes: Vec<String>,
}

/// Max-content width of a block's contents (content box).
pub(crate) fn max_content_width(ctx: &Ctx, b: &BuildBlock, depth: usize) -> f32 {
    let key = super::WidthKey::block(b, true);
    ctx.width_of(Some(key), || measure_max_content(ctx, b, depth))
}

fn measure_max_content(ctx: &Ctx, b: &BuildBlock, depth: usize) -> f32 {
    if b.anon_table {
        return super::table::table_intrinsic(
            ctx,
            &super::table::TableSrc::Anonymous {
                parent: b.node,
                children: &b.children,
            },
            depth,
        )
        .1;
    }
    if ctx.is_image(b.node) {
        return ctx.size_image(b.node, None, None).width;
    }
    let st = ctx.box_style(b);
    if st.display == Display::Table {
        let (ex, _) = horizontal_extras(st, 0.0);
        return (super::table::table_intrinsic(ctx, &super::table::TableSrc::Element(b), depth).1
            - ex)
            .max(0.0);
    }
    if let Size::Px(w) = st.width {
        return super::clamp_px(st, w);
    }
    if depth > crate::html::MAX_DEPTH {
        return 0.0;
    }
    if st.display == Display::Grid {
        return super::clamp_px(st, super::grid::intrinsic_width(ctx, b, depth, true));
    }
    let mut widths = Vec::new();
    let row = st.display == Display::Flex && st.flex_direction.is_row();
    // Floats, and the lines beside them, are side by side until something
    // clears them or starts a new line. (Text as wide as it gets, and
    // floats to the left and right of it.)
    let (mut left, mut right, mut line) = (0.0f32, 0.0f32, 0.0f32);
    for child in &b.children {
        let cst = match child {
            BuildChild::Block(cb) if !cb.anon_table => Some(ctx.style(cb.node)),
            _ => None,
        };
        if cst.is_some_and(|s| s.is_out_of_flow()) {
            continue;
        }
        match child {
            BuildChild::Block(cb) => {
                let (extras, margins) = if cb.anon_table {
                    (0.0, 0.0)
                } else {
                    horizontal_extras(ctx.style(cb.node), 0.0)
                };
                let w = max_content_width(ctx, cb, depth + 1) + extras + margins;
                if st.display == Display::Flex {
                    widths.push(w);
                    continue;
                }
                if let Some(s) = cst {
                    use crate::style::Clear;
                    if s.clear != Clear::None {
                        widths.push(left + right + line);
                        line = 0.0;
                        if s.clear != Clear::Right {
                            left = 0.0;
                        }
                        if s.clear != Clear::Left {
                            right = 0.0;
                        }
                    }
                    match s.float {
                        crate::style::Float::Left => left += w,
                        crate::style::Float::Right => right += w,
                        crate::style::Float::None => {}
                    }
                    if s.is_floated() {
                        continue;
                    }
                }
                widths.push(left + right + line);
                // One that keeps clear of floats goes beside them.
                let beside = cst.is_none_or(|s| {
                    s.overflow != Overflow::Visible
                        || matches!(s.display, Display::Flex | Display::Grid | Display::Table)
                });
                widths.push(if beside { left + right + w } else { w });
                (left, right, line) = (0.0, 0.0, 0.0);
            }
            BuildChild::Inline(items) => {
                let w = inline_max_width(ctx, items, b.node);
                if st.display == Display::Flex {
                    widths.push(w);
                } else {
                    line = line.max(w);
                }
            }
        }
    }
    if st.display != Display::Flex {
        widths.push(left + right + line);
    }
    let w = if row {
        let gaps = st.gaps(0.0, None).1 * widths.len().saturating_sub(1) as f32;
        widths.iter().sum::<f32>() + gaps
    } else {
        widths.into_iter().fold(0.0, f32::max)
    };
    super::clamp_px(st, w)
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
    lb: Option<LayoutBox>,
    main: f32,
    clamp_note: Option<String>,
}

impl Item<'_> {
    fn auto(&self, side: usize) -> bool {
        self.margin[side].is_none()
    }
    fn overflow_visible(&self) -> bool {
        self.st.is_none_or(|s| s.overflow == Overflow::Visible)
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
        children: Vec::new(),
        lines,
        marker: None,
        notes: vec!["Anonymous flex item wrapping text".into()],
        flex_item: None,
        border_colors: None,
        layer: Layer::Normal,
        stuck: 0.0,
        order: 0,
        area: None,
        fit: super::Fit {
            own: h,
            done: h,
            ..Default::default()
        },
    }
}

/// How wide a run of inline content is when nothing wraps.
pub(crate) fn inline_max_width(ctx: &Ctx, items: &[super::InlineItem], node: NodeId) -> f32 {
    ctx.width_of(super::WidthKey::run(items, true), || {
        let (lines, _) = inline::layout_lines(ctx, items, node, 0.0, 0.0, inline::MEASURING, true);
        lines.iter().map(|l| l.rect.width).fold(0.0, f32::max)
    })
}

/// The first baseline inside a laid-out box (absolute y), if it has text.
fn first_baseline(lb: &LayoutBox) -> Option<f32> {
    if let Some(l) = lb.lines.first() {
        return Some(l.baseline);
    }
    lb.children
        .iter()
        .filter(|c| c.layer == Layer::Normal)
        .find_map(first_baseline)
}

fn outer_cross(lb: &LayoutBox, row: bool) -> f32 {
    let mb = lb.dims.margin_box();
    if row {
        mb.height
    } else {
        mb.width
    }
}

/// Offsets for `n` boxes sharing `free` pixels: (leading space, space
/// between adjacent boxes).
fn distribute_space(how: ContentAlign, free: f32, n: usize) -> (f32, f32) {
    let n_f = n as f32;
    match how {
        ContentAlign::Start | ContentAlign::Stretch => (0.0, 0.0),
        ContentAlign::End => (free, 0.0),
        ContentAlign::Center => (free / 2.0, 0.0),
        ContentAlign::SpaceBetween => {
            if free > 0.0 && n > 1 {
                (0.0, free / (n_f - 1.0))
            } else {
                (0.0, 0.0)
            }
        }
        ContentAlign::SpaceAround => {
            if free > 0.0 && n > 0 {
                (free / n_f / 2.0, free / n_f)
            } else {
                (free / 2.0, 0.0)
            }
        }
        ContentAlign::SpaceEvenly => {
            if free > 0.0 && n > 0 {
                (free / (n_f + 1.0), free / (n_f + 1.0))
            } else {
                (free / 2.0, 0.0)
            }
        }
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
    max_ascent: f32,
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
        max_ascent: 0.0,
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
    let (row_gap, column_gap) = st.gaps(width, definite_height);
    let (main_gap, cross_gap) = if row {
        (column_gap, row_gap)
    } else {
        (row_gap, column_gap)
    };
    let avail_main = if row { Some(width) } else { definite_height };
    let cross_def = if row { definite_height } else { Some(width) };
    let ((ms, me), (cs, ce)) = sides(row);

    // Absolutely positioned children are not flex items: they wait for
    // their containing block, with the container's content box as their
    // static position.
    let mut order: Vec<(i32, usize)> = Vec::new();
    for (i, c) in b.children.iter().enumerate() {
        let mut ord = 0;
        if let BuildChild::Block(cb) = c {
            if !cb.anon_table {
                let cst = ctx.style(cb.node);
                if cst.is_out_of_flow() {
                    if again {
                        continue;
                    }
                    let pending = AbsPending {
                        block: cb.clone(),
                        static_x: x,
                        static_y: y,
                    };
                    let mut abs = ctx.abs.borrow_mut();
                    let list = if cst.position == Position::Fixed {
                        abs.first_mut()
                    } else {
                        abs.last_mut()
                    };
                    if let Some(l) = list {
                        l.push(pending);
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
        let pb: [f32; 4] = match ist {
            Some(s) => {
                let border = s.used_border();
                std::array::from_fn(|k| s.padding[k].resolve_size(width).unwrap_or(0.0) + border[k])
            }
            None => [0.0; 4],
        };
        let m = |k: usize| margin[k].unwrap_or(0.0);
        let main_extras = m(ms) + m(me) + pb[ms] + pb[me];
        let cross_extras = m(cs) + m(ce) + pb[cs] + pb[ce];
        let align = ist.and_then(|s| s.align_self).unwrap_or(st.align_items);
        let mut it = Item {
            child,
            st: ist,
            margin,
            main_extras,
            cross_extras,
            base: 0.0,
            basis_source: String::new(),
            min: 0.0,
            min_source: "min-size is 0".into(),
            max: f32::INFINITY,
            hyp: 0.0,
            grow: ist.map_or(0.0, |s| s.flex_grow),
            shrink: ist.map_or(1.0, |s| s.flex_shrink),
            align,
            lb: None,
            main: 0.0,
            clamp_note: None,
        };
        let cross_auto_margins = it.auto(cs) || it.auto(ce);
        if row {
            let content_max = match child {
                BuildChild::Block(cb) => max_content_width(ctx, cb, depth + 1),
                BuildChild::Inline(inl) => inline_max_width(ctx, inl, b.node),
            };
            let (base, src) = match ist.map(|s| (&s.flex_basis, &s.width)) {
                Some((Size::Px(v), _)) => (*v, format!("flex-basis: {}", px(*v))),
                Some((s @ (Size::Percent(_) | Size::Calc(..) | Size::Math(_)), _)) => (
                    s.resolve_size(width).unwrap_or(0.0),
                    format!(
                        "flex-basis: {} of the container's {} width",
                        fmt_size(s, "auto"),
                        px(width)
                    ),
                ),
                Some((Size::Auto, w)) => match w.resolve_size(width) {
                    Some(w) => (
                        w,
                        format!("flex-basis is auto, so the width property ({}) is used", px(w)),
                    ),
                    None if ist.is_some_and(|s| {
                        s.width_keyword == Some(crate::style::ContentWidth::Min)
                    }) =>
                    {
                        let min = match child {
                            BuildChild::Block(cb) => super::min_content_width(ctx, cb, depth + 1),
                            BuildChild::Inline(_) => content_max,
                        };
                        (min, format!("flex-basis is auto, so the width property (min-content, {}) is used", px(min)))
                    }
                    None => (
                        content_max,
                        format!(
                            "flex-basis and width are auto, so the content's max-content width ({}) is used",
                            px(content_max)
                        ),
                    ),
                },
                None => (
                    content_max,
                    format!("anonymous text item: max-content width ({})", px(content_max)),
                ),
            };
            it.base = base;
            it.basis_source = src;
            if let Some(s) = ist {
                if let Some(mx) = s.max_width.resolve_size(width) {
                    it.max = mx;
                }
            }
            match ist.map(|s| &s.min_width) {
                Some(Size::Auto) | None if it.overflow_visible() => {
                    let minc = match child {
                        BuildChild::Block(cb) => super::min_content_width(ctx, cb, depth + 1),
                        BuildChild::Inline(inl) => inline::min_content_width(ctx, inl),
                    };
                    let specified = ist.and_then(|s| s.width.resolve_size(width));
                    let v = specified.map_or(minc, |w| w.min(minc)).min(it.max);
                    it.min = v;
                    it.min_source = format!(
                        "min-width is auto, so the content's min-content width ({}) is the floor",
                        px(v)
                    );
                }
                Some(sz) => {
                    if let Some(v) = sz.resolve_size(width) {
                        it.min = v;
                        it.min_source = format!("min-width: {}", px(v));
                    }
                }
                None => {}
            }
        } else {
            // Columns: the cross size (width) comes first, then the item
            // is laid out at that width to find its content height.
            let avail_cross = (width - cross_extras).max(0.0);
            let explicit_w = ist.and_then(|s| s.width.resolve_size(width));
            let (cw, why) = if let Some(w) = explicit_w {
                (w, format!("set by the width property ({})", px(w)))
            } else if let (Some(k), BuildChild::Block(cb)) =
                (ist.and_then(|s| s.width_keyword), child)
            {
                (
                    super::content_width(ctx, cb, width, depth + 1),
                    format!("{} of its content", k.css()),
                )
            } else if align == ItemAlign::Stretch && !cross_auto_margins && !multi {
                (
                    avail_cross,
                    "fills the column container (align-items: stretch)".to_string(),
                )
            } else {
                let content_max = match child {
                    BuildChild::Block(cb) => max_content_width(ctx, cb, depth + 1),
                    BuildChild::Inline(inl) => inline_max_width(ctx, inl, b.node),
                };
                let w = content_max.min(avail_cross);
                (
                    w,
                    format!(
                        "fit-content: its max-content width ({}) within the {} available",
                        px(content_max),
                        px(avail_cross)
                    ),
                )
            };
            let cw = match ist {
                Some(s) => {
                    let mut w = cw;
                    if let Some(mx) = s.max_width.resolve_size(width) {
                        w = w.min(mx);
                    }
                    if let Some(mn) = s.min_width.resolve_size(width) {
                        w = w.max(mn);
                    }
                    w
                }
                None => cw,
            };
            let lb = match child {
                _ if old.get(items.len()).is_some_and(Option::is_some) => {
                    let mut o = old[items.len()].take().expect("checked");
                    start_over(&mut o, std::array::from_fn(|k| margin[k].is_none()));
                    o
                }
                BuildChild::Block(cb) => layout_block(
                    ctx,
                    cb,
                    0.0,
                    width,
                    0.0,
                    depth + 1,
                    Some((cw, format!("Width {why}"))),
                ),
                BuildChild::Inline(inl) => {
                    let mark = ctx.inline_mark();
                    let (lines, h) = inline::layout_lines(ctx, inl, b.node, 0.0, 0.0, cw, true);
                    let mut a = anonymous_box(lines, cw, h);
                    a.children = ctx.take_inline_blocks(mark);
                    a.fit.statics = ctx.marked.take();
                    a
                }
            };
            let content_h = lb.dims.content.height;
            let (base, src) = match (ist.map(|s| (&s.flex_basis, &s.height)), definite_height) {
                (Some((Size::Px(v), _)), _) => (*v, format!("flex-basis: {}", px(*v))),
                (Some((s, _)), Some(h)) if s.is_relative() => (
                    s.resolve_size(h).unwrap_or(0.0),
                    format!("flex-basis: a percentage of the container's {} height", px(h)),
                ),
                (Some((s, _)), None) if s.is_relative() => (
                    content_h,
                    format!(
                        "flex-basis: a percentage of an auto height cannot be resolved, so the content height ({}) is used",
                        px(content_h)
                    ),
                ),
                (Some((Size::Auto, Size::Px(h))), _) => (
                    *h,
                    format!("flex-basis is auto, so the height property ({}) is used", px(*h)),
                ),
                (Some(_), _) => (
                    content_h,
                    format!(
                        "flex-basis and height are auto, so the content height ({}) is used",
                        px(content_h)
                    ),
                ),
                (None, _) => (
                    content_h,
                    format!("anonymous text item: content height ({})", px(content_h)),
                ),
            };
            it.base = base;
            it.basis_source = src;
            if let Some(s) = ist {
                if let Some(mx) = s
                    .max_height
                    .resolve_size(definite_height.unwrap_or(f32::INFINITY))
                {
                    if mx.is_finite() {
                        it.max = mx;
                    }
                }
            }
            match ist.map(|s| &s.min_height) {
                Some(Size::Auto) | None if it.overflow_visible() => {
                    let v = content_h.min(it.max);
                    it.min = v;
                    it.min_source = format!(
                        "min-height is auto, so the content height ({}) is the floor",
                        px(v)
                    );
                }
                Some(sz) => {
                    if let Some(v) = sz.resolve_size(definite_height.unwrap_or(0.0)) {
                        it.min = v;
                        it.min_source = format!("min-height: {}", px(v));
                    }
                }
                None => {}
            }
            it.lb = Some(lb);
        }
        it.hyp = it.base.min(it.max).max(it.min);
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
                _ if old.get(i).and_then(Option::as_ref).is_some_and(same) => {
                    let mut o = old[i].take().expect("checked");
                    start_over(&mut o, std::array::from_fn(|k| it.margin[k].is_none()));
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
                BuildChild::Inline(inl) => {
                    let mark = ctx.inline_mark();
                    let (lines, h) = inline::layout_lines(ctx, inl, b.node, 0.0, 0.0, main, true);
                    let mut a = anonymous_box(lines, main, h);
                    a.children = ctx.take_inline_blocks(mark);
                    a.fit.statics = ctx.marked.take();
                    a
                }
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
            fit_item(ctx, it.child, lb, main, depth);
        }
    }

    // Cross sizes of the lines.
    let baseline_of = |it: &Item| -> Option<(f32, f32)> {
        if !row || it.align != ItemAlign::Baseline || it.auto(cs) || it.auto(ce) {
            return None;
        }
        let lb = it.lb.as_ref()?;
        let mb = lb.dims.margin_box();
        let asc = first_baseline(lb).map_or(mb.height, |bl| bl - mb.y);
        Some((asc, mb.height - asc))
    };
    for line in lines.iter_mut() {
        let mut max_outer = 0.0f32;
        let (mut max_asc, mut max_desc) = (0.0f32, 0.0f32);
        for &i in &line.items {
            match baseline_of(&items[i]) {
                Some((a, d)) => {
                    max_asc = max_asc.max(a);
                    max_desc = max_desc.max(d);
                }
                None => max_outer = max_outer.max(outer_cross(items[i].lb.as_ref().unwrap(), row)),
            }
        }
        line.cross = max_outer.max(max_asc + max_desc);
        line.max_ascent = max_asc;
    }
    if !multi {
        if let (Some(c), Some(line)) = (cross_def, lines.first_mut()) {
            line.cross = c;
        }
    }
    let lines_total: f32 = lines.iter().map(|l| l.cross).sum::<f32>()
        + cross_gap * lines.len().saturating_sub(1) as f32;
    let container_cross = cross_def.unwrap_or(lines_total);

    // align-content: share the container's spare cross space among lines.
    let mut line_pos = Vec::with_capacity(lines.len());
    {
        let free = if multi {
            container_cross - lines_total
        } else {
            0.0
        };
        if multi && st.align_content == ContentAlign::Stretch && free > 0.0 && !lines.is_empty() {
            let add = free / lines.len() as f32;
            for l in lines.iter_mut() {
                l.cross += add;
            }
        }
        let (lead, between) = if multi {
            distribute_space(st.align_content, free, lines.len())
        } else {
            (0.0, 0.0)
        };
        let mut p = lead;
        for l in &lines {
            line_pos.push(p);
            p += l.cross + cross_gap + between;
        }
    }
    let wrap_reverse = st.flex_wrap == FlexWrap::WrapReverse;

    // Stretch items whose cross size is auto.
    for line in &lines {
        for &i in &line.items {
            let it = &mut items[i];
            if it.align != ItemAlign::Stretch || it.auto(cs) || it.auto(ce) {
                continue;
            }
            let cross_size_auto = it.st.is_none_or(|s| {
                if row {
                    s.height == Size::Auto && !s.height_of_content
                } else {
                    s.width == Size::Auto && s.width_keyword.is_none()
                }
            });
            if !cross_size_auto {
                continue;
            }
            let mut target = (line.cross - it.cross_extras).max(0.0);
            if let Some(s) = it.st {
                let (mn, mx) = if row {
                    (
                        s.min_height.resolve_size(0.0),
                        s.max_height.resolve_size(f32::INFINITY),
                    )
                } else {
                    (
                        s.min_width.resolve_size(width),
                        s.max_width.resolve_size(width),
                    )
                };
                if let Some(mx) = mx.filter(|m| m.is_finite()) {
                    target = target.min(mx);
                }
                if let Some(mn) = mn {
                    target = target.max(mn);
                }
            }
            let lb = it.lb.as_mut().unwrap();
            if row {
                let before = lb.dims.content.height;
                if (target - before).abs() > 0.01 {
                    lb.dims.content.height = target;
                    lb.notes.push(format!(
                        "{STRETCHED} {} to {} tall to fill the flex line (align-items: stretch)",
                        px(before),
                        px(target)
                    ));
                }
            } else if (lb.dims.content.width - target).abs() > 0.01 {
                if let BuildChild::Block(cb) = it.child {
                    let mut nb = layout_block(
                        ctx,
                        cb,
                        0.0,
                        width,
                        0.0,
                        depth + 1,
                        Some((
                            target,
                            "stretched to fill the flex line (align-items: stretch)".into(),
                        )),
                    );
                    super::fit_height(ctx, cb, &mut nb, it.main, depth + 1);
                    *lb = nb;
                } else {
                    lb.dims.content.width = target;
                }
            }
        }
    }

    if row {
        // The items' heights are final: arrange what is in them.
        for it in items.iter_mut() {
            if let Some(lb) = it.lb.as_mut() {
                let h = lb.dims.content.height;
                fit_item(ctx, it.child, lb, h, depth);
            }
        }
    }

    // Place the items: main axis by line, then cross axis.
    let main_len = avail_main.unwrap_or_else(|| {
        lines
            .iter()
            .map(|l| {
                l.items
                    .iter()
                    .map(|&i| items[i].main + items[i].main_extras)
                    .sum::<f32>()
                    + l.gaps
            })
            .fold(0.0, f32::max)
    });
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
        let (lead, between) = if auto_count > 0 && free > 0.0 {
            (0.0, 0.0)
        } else {
            distribute_space(st.justify_content, free, line.items.len())
        };
        let line_phys = if wrap_reverse {
            container_cross - line_pos[li] - line.cross
        } else {
            line_pos[li]
        };
        let mut pos = lead;
        for (k, &i) in line.items.iter().enumerate() {
            let baseline = baseline_of(&items[i]);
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
            } else if free.abs() > 0.01 && st.justify_content != ContentAlign::Start {
                main_note = Some(format!(
                    "Placed by justify-content: {} ({} of free space on its line)",
                    st.justify_content.css(),
                    px(free)
                ));
            }
            let main_phys = if dir.is_reverse() {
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
            } else {
                let mut a = it.align;
                if wrap_reverse {
                    a = match a {
                        ItemAlign::Start | ItemAlign::Stretch => ItemAlign::End,
                        ItemAlign::End => ItemAlign::Start,
                        other => other,
                    };
                    if it.align == ItemAlign::Stretch && lf.abs() < 0.01 {
                        a = ItemAlign::Start;
                    }
                }
                match a {
                    ItemAlign::Start | ItemAlign::Stretch => 0.0,
                    ItemAlign::End => lf,
                    ItemAlign::Center => lf / 2.0,
                    ItemAlign::Baseline => match baseline {
                        Some((asc, _)) => line.max_ascent - asc,
                        None => 0.0,
                    },
                }
            };
            if cross_note.is_none() && it.align != ItemAlign::Stretch && lf.abs() > 0.01 {
                cross_note = Some(format!(
                    "Aligned by {}: {}",
                    if it.st.and_then(|s| s.align_self).is_some() {
                        "align-self"
                    } else {
                        "align-items"
                    },
                    it.align.css()
                ));
            } else if it.align == ItemAlign::Stretch {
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
    if st.justify_content != ContentAlign::Start {
        notes.push(format!("justify-content: {}", st.justify_content.css()));
    }
    if st.align_items != ItemAlign::Stretch {
        notes.push(format!("align-items: {}", st.align_items.css()));
    }
    if multi && st.align_content != ContentAlign::Stretch {
        notes.push(format!("align-content: {}", st.align_content.css()));
    }
    FlexOutput {
        children: children.into_iter().flatten().collect(),
        content_height,
        notes,
    }
}

fn side_name(side: usize) -> &'static str {
    ["top", "right", "bottom", "left"][side]
}

/// Give an item its final height.
fn fit_item(ctx: &Ctx, child: &BuildChild, lb: &mut LayoutBox, h: f32, depth: usize) {
    match child {
        BuildChild::Block(cb) => super::fit_height(ctx, cb, lb, h, depth + 1),
        BuildChild::Inline(_) => lb.dims.content.height = h,
    }
}

fn set_margin(lb: &mut LayoutBox, side: usize, v: f32) {
    match side {
        0 => lb.dims.margin.top = v,
        1 => lb.dims.margin.right = v,
        2 => lb.dims.margin.bottom = v,
        _ => lb.dims.margin.left = v,
    }
}
