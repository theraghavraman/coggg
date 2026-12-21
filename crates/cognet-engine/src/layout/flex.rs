//! Flex layout: a single-line subset of CSS Flexbox.
//!
//! Supported: `flex-direction: row | column`, fixed-length `row-gap` /
//! `column-gap` (`gap`), `flex-basis` (`auto`, length, percentage) and
//! `flex-grow`. Items never shrink (`flex-shrink` is ignored), never wrap
//! (`flex-wrap` is ignored), are stretched in the cross direction when their
//! cross size is `auto` (`align-items: stretch`, the default), and are packed
//! at the start (`justify-content: flex-start`). The contents of each item
//! are laid out by the ordinary block and inline code.
//!
//! The numbers the algorithm used for each item are kept in
//! [`FlexItemInfo`] on the item's box, so the inspector reports the actual
//! layout pass rather than recomputing it.

use super::inline;
use super::{
    horizontal_extras, layout_block, BoxKind, BuildBlock, BuildChild, Ctx, Dimensions, Layer,
    LayoutBox, Rect,
};
use crate::dom::NodeId;
use crate::style::{format_px as px, Display, FlexDirection, Size};

/// What the flex algorithm computed for one item.
#[derive(Clone, Debug, PartialEq)]
pub struct FlexItemInfo {
    /// The flex container.
    pub container: NodeId,
    pub direction: FlexDirection,
    /// 0-based position among the container's items, and their count.
    pub index: usize,
    pub item_count: usize,
    /// The container's inner size along the main axis, when definite
    /// (always for rows; for columns only with a fixed `height`).
    pub available_main: Option<f32>,
    /// Gap between adjacent items, and the total of all gaps.
    pub gap: f32,
    pub total_gaps: f32,
    /// Where the flex base size came from, in words.
    pub basis_source: String,
    /// Flex base size (content box, along the main axis).
    pub flex_base: f32,
    /// Margins, borders and padding along the main axis.
    pub main_extras: f32,
    /// Sum of all items' outer base sizes.
    pub sum_outer_bases: f32,
    /// Available main size minus outer bases and gaps (negative when the
    /// items overflow).
    pub free_space: f32,
    pub grow: f32,
    pub total_grow: f32,
    /// Pixels of positive free space given to this item.
    pub share: f32,
    /// Final content-box size along the main axis.
    pub main_size: f32,
    /// `main_size` plus `main_extras`.
    pub outer_main: f32,
    /// Cross-axis note (stretching), if any.
    pub cross_note: Option<String>,
}

impl FlexItemInfo {
    /// The item's share of the free space as a fraction (0..=1).
    pub fn share_fraction(&self) -> f32 {
        if self.total_grow > 0.0 && self.free_space > 0.0 {
            self.grow / self.total_grow.max(1.0)
        } else {
            0.0
        }
    }

    pub fn axis_size_name(&self) -> &'static str {
        match self.direction {
            FlexDirection::Row => "width",
            FlexDirection::Column => "height",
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
    let st = ctx.style(b.node);
    if st.display == Display::Table {
        let (ex, _) = horizontal_extras(st, 0.0);
        return (super::table::table_intrinsic(ctx, &super::table::TableSrc::Element(b), depth).1
            - ex)
            .max(0.0);
    }
    if let Size::Px(w) = st.width {
        return w;
    }
    if depth > 64 {
        return 0.0;
    }
    let mut widths = Vec::new();
    for child in &b.children {
        match child {
            BuildChild::Block(cb) => {
                let (extras, margins) = if cb.anon_table {
                    (0.0, 0.0)
                } else {
                    horizontal_extras(ctx.style(cb.node), 0.0)
                };
                widths.push(max_content_width(ctx, cb, depth + 1) + extras + margins);
            }
            BuildChild::Inline(items) => {
                let (lines, _) = inline::layout_lines(ctx, items, b.node, 0.0, 0.0, 1.0e7);
                let w = lines
                    .iter()
                    .map(|l| l.fragments.iter().map(|f| f.rect.width).sum::<f32>())
                    .fold(0.0, f32::max);
                widths.push(w);
            }
        }
    }
    if st.display == Display::Flex && st.flex_direction == FlexDirection::Row {
        let gaps = st.column_gap * widths.len().saturating_sub(1) as f32;
        widths.iter().sum::<f32>() + gaps
    } else {
        widths.into_iter().fold(0.0, f32::max)
    }
}

fn ratio_text(grows: &[f32]) -> String {
    grows
        .iter()
        .map(|g| format!("{g}"))
        .collect::<Vec<_>>()
        .join(" : ")
}

struct Prepared {
    base: f32,
    basis_source: String,
    grow: f32,
    extras: f32,
}

/// Lay out the items of flex container `b` whose content box starts at
/// (`x`, `y`) and is `width` wide.
pub(crate) fn layout_flex(
    ctx: &Ctx,
    b: &BuildBlock,
    x: f32,
    y: f32,
    width: f32,
    definite_height: Option<f32>,
    depth: usize,
) -> FlexOutput {
    let st = ctx.style(b.node);
    match st.flex_direction {
        FlexDirection::Row => layout_row(ctx, b, x, y, width, depth),
        FlexDirection::Column => layout_column(ctx, b, x, y, width, definite_height, depth),
    }
}

fn distribute(
    prepared: &[Prepared],
    available: Option<f32>,
    gaps: f32,
) -> (f32, f32, f32, Vec<f32>) {
    let sum_outer: f32 = prepared.iter().map(|p| p.base + p.extras).sum();
    let free = available.map(|a| a - sum_outer - gaps).unwrap_or(0.0);
    let total_grow: f32 = prepared.iter().map(|p| p.grow).sum();
    // With a total flex-grow below 1, only that fraction of the free space
    // is handed out (CSS Flexbox §9.7).
    let shares = prepared
        .iter()
        .map(|p| {
            if free > 0.0 && total_grow > 0.0 {
                free * p.grow / total_grow.max(1.0)
            } else {
                0.0
            }
        })
        .collect();
    (sum_outer, free, total_grow, shares)
}

fn container_notes(
    dir: &str,
    n: usize,
    available: Option<f32>,
    gap: f32,
    sum_outer: f32,
    free: f32,
    grows: &[f32],
) -> Vec<String> {
    let mut notes = vec![format!(
        "Flex container ({dir}): {n} item(s) on a single line, gap {} ({} in total)",
        px(gap),
        px(gap * n.saturating_sub(1) as f32)
    )];
    match available {
        Some(a) => {
            notes.push(format!(
                "Available {}: {}; items' outer flex bases add up to {}, leaving {} of free space",
                if dir == "row" { "width" } else { "height" },
                px(a),
                px(sum_outer),
                px(free)
            ));
            if free > 0.0 && grows.iter().any(|g| *g > 0.0) {
                notes.push(format!(
                    "Free space is shared by flex-grow in the ratio {}",
                    ratio_text(grows)
                ));
            } else if free < 0.0 {
                notes.push(format!(
                    "Items overflow by {}: flex-shrink is not supported in Cognet, so items keep their base size",
                    px(-free)
                ));
            }
        }
        None => notes.push(
            "Height is auto, so there is no free space to grow into: items keep their base heights"
                .into(),
        ),
    }
    notes
}

fn layout_row(ctx: &Ctx, b: &BuildBlock, x: f32, y: f32, width: f32, depth: usize) -> FlexOutput {
    let st = ctx.style(b.node);
    let gap = st.column_gap;
    let n = b.children.len();
    let gaps = gap * n.saturating_sub(1) as f32;

    let prepared: Vec<Prepared> = b
        .children
        .iter()
        .map(|child| match child {
            BuildChild::Block(item) => {
                let ist = ctx.style(item.node);
                let (extras, margins) = horizontal_extras(ist, width);
                let (base, basis_source) = match ist.flex_basis {
                    Size::Px(v) => (v, format!("flex-basis: {}", px(v))),
                    Size::Percent(p) => (
                        p / 100.0 * width,
                        format!("flex-basis: {p}% of the container's {} width", px(width)),
                    ),
                    Size::Auto => match ist.width.resolve(width) {
                        Some(w) => (w, format!("flex-basis is auto, so the width property ({}) is used", px(w))),
                        None => {
                            let w = max_content_width(ctx, item, depth + 1);
                            (
                                w,
                                format!(
                                    "flex-basis and width are auto, so the content's max-content width ({}) is used",
                                    px(w)
                                ),
                            )
                        }
                    },
                };
                Prepared {
                    base,
                    basis_source,
                    grow: ist.flex_grow,
                    extras: extras + margins,
                }
            }
            BuildChild::Inline(items) => {
                let (lines, _) = inline::layout_lines(ctx, items, b.node, 0.0, 0.0, 1.0e7);
                let w = lines
                    .iter()
                    .map(|l| l.fragments.iter().map(|f| f.rect.width).sum::<f32>())
                    .fold(0.0, f32::max);
                Prepared {
                    base: w,
                    basis_source: format!("anonymous text item: max-content width ({})", px(w)),
                    grow: 0.0,
                    extras: 0.0,
                }
            }
        })
        .collect();

    let (sum_outer, free, total_grow, shares) = distribute(&prepared, Some(width), gaps);
    let grows: Vec<f32> = prepared.iter().map(|p| p.grow).collect();

    let mut children = Vec::new();
    let mut cursor = x;
    for (i, child) in b.children.iter().enumerate() {
        let p = &prepared[i];
        let main = p.base + shares[i];
        let mut lb = match child {
            BuildChild::Block(item) => {
                let why = if shares[i] > 0.0 {
                    format!(
                        "set by the flex container: flex base {} + {} share of the free space",
                        px(p.base),
                        px(shares[i])
                    )
                } else {
                    format!(
                        "set by the flex container: its flex base size ({})",
                        px(p.base)
                    )
                };
                layout_block(ctx, item, cursor, width, y, depth + 1, Some((main, why)))
            }
            BuildChild::Inline(items) => {
                let (lines, h) = inline::layout_lines(ctx, items, b.node, cursor, y, main);
                LayoutBox {
                    node: None,
                    kind: BoxKind::Anonymous,
                    dims: Dimensions {
                        content: Rect::new(cursor, y, main, h),
                        ..Default::default()
                    },
                    children: Vec::new(),
                    lines,
                    marker: None,
                    notes: vec!["Anonymous flex item wrapping text".into()],
                    flex_item: None,
                    border_colors: None,
                    layer: Layer::Normal,
                }
            }
        };
        lb.flex_item = Some(FlexItemInfo {
            container: b.node,
            direction: FlexDirection::Row,
            index: i,
            item_count: n,
            available_main: Some(width),
            gap,
            total_gaps: gaps,
            basis_source: p.basis_source.clone(),
            flex_base: p.base,
            main_extras: p.extras,
            sum_outer_bases: sum_outer,
            free_space: free,
            grow: p.grow,
            total_grow,
            share: shares[i],
            main_size: main,
            outer_main: main + p.extras,
            cross_note: None,
        });
        cursor += main + p.extras + gap;
        children.push(lb);
    }

    // Cross axis: the line is as tall as the tallest item; items whose
    // height is auto are stretched to it.
    let line_h = children
        .iter()
        .map(|c| c.dims.margin_box().height)
        .fold(0.0, f32::max);
    for (i, lb) in children.iter_mut().enumerate() {
        let BuildChild::Block(item) = &b.children[i] else {
            continue;
        };
        if ctx.style(item.node).height != Size::Auto {
            continue;
        }
        let d = &lb.dims;
        let target = line_h
            - d.margin.top
            - d.margin.bottom
            - d.padding.top
            - d.padding.bottom
            - d.border.top
            - d.border.bottom;
        if target > d.content.height + 0.01 {
            let before = d.content.height;
            lb.dims.content.height = target;
            let note = format!(
                "Stretched from {} to {} tall to match the tallest item (align-items: stretch)",
                px(before),
                px(target)
            );
            lb.notes.push(note.clone());
            if let Some(f) = &mut lb.flex_item {
                f.cross_note = Some(note);
            }
        }
    }

    FlexOutput {
        children,
        content_height: line_h,
        notes: container_notes("row", n, Some(width), gap, sum_outer, free, &grows),
    }
}

fn layout_column(
    ctx: &Ctx,
    b: &BuildBlock,
    x: f32,
    y: f32,
    width: f32,
    definite_height: Option<f32>,
    depth: usize,
) -> FlexOutput {
    let st = ctx.style(b.node);
    let gap = st.row_gap;
    let n = b.children.len();
    let gaps = gap * n.saturating_sub(1) as f32;

    // Lay out every item at the container's width first: that gives
    // content heights for `flex-basis: auto`.
    let mut boxes: Vec<LayoutBox> = b
        .children
        .iter()
        .map(|child| match child {
            BuildChild::Block(item) => layout_block(ctx, item, x, width, 0.0, depth + 1, None),
            BuildChild::Inline(items) => {
                let (lines, h) = inline::layout_lines(ctx, items, b.node, x, 0.0, width);
                LayoutBox {
                    node: None,
                    kind: BoxKind::Anonymous,
                    dims: Dimensions {
                        content: Rect::new(x, 0.0, width, h),
                        ..Default::default()
                    },
                    children: Vec::new(),
                    lines,
                    marker: None,
                    notes: vec!["Anonymous flex item wrapping text".into()],
                    flex_item: None,
                    border_colors: None,
                    layer: Layer::Normal,
                }
            }
        })
        .collect();

    let prepared: Vec<Prepared> = b
        .children
        .iter()
        .zip(&boxes)
        .map(|(child, lb)| {
            let d = &lb.dims;
            let extras = d.margin.top + d.margin.bottom + d.padding.top + d.padding.bottom + d.border.top + d.border.bottom;
            let content_h = d.content.height;
            match child {
                BuildChild::Block(item) => {
                    let ist = ctx.style(item.node);
                    let (base, basis_source) = match (ist.flex_basis, definite_height) {
                        (Size::Px(v), _) => (v, format!("flex-basis: {}", px(v))),
                        (Size::Percent(p), Some(h)) => (
                            p / 100.0 * h,
                            format!("flex-basis: {p}% of the container's {} height", px(h)),
                        ),
                        (Size::Percent(p), None) => (
                            content_h,
                            format!(
                                "flex-basis: {p}% of an auto height cannot be resolved, so the content height ({}) is used",
                                px(content_h)
                            ),
                        ),
                        (Size::Auto, _) => match ist.height {
                            Size::Px(h) => (h, format!("flex-basis is auto, so the height property ({}) is used", px(h))),
                            _ => (
                                content_h,
                                format!("flex-basis and height are auto, so the content height ({}) is used", px(content_h)),
                            ),
                        },
                    };
                    Prepared {
                        base,
                        basis_source,
                        grow: ist.flex_grow,
                        extras,
                    }
                }
                BuildChild::Inline(_) => Prepared {
                    base: content_h,
                    basis_source: format!("anonymous text item: content height ({})", px(content_h)),
                    grow: 0.0,
                    extras: 0.0,
                },
            }
        })
        .collect();

    let (sum_outer, free, total_grow, shares) = distribute(&prepared, definite_height, gaps);
    let grows: Vec<f32> = prepared.iter().map(|p| p.grow).collect();

    let mut cursor = y;
    for (i, lb) in boxes.iter_mut().enumerate() {
        let p = &prepared[i];
        let main = p.base + shares[i];
        if (lb.dims.content.height - main).abs() > 0.01 {
            lb.notes.push(format!(
                "Height {}: set by the flex container (flex base {} + {} share of the free space)",
                px(main),
                px(p.base),
                px(shares[i])
            ));
        }
        lb.dims.content.height = main;
        let target_y = cursor + lb.dims.margin.top + lb.dims.border.top + lb.dims.padding.top;
        let dy = target_y - lb.dims.content.y;
        lb.translate(0.0, dy);
        lb.flex_item = Some(FlexItemInfo {
            container: b.node,
            direction: FlexDirection::Column,
            index: i,
            item_count: n,
            available_main: definite_height,
            gap,
            total_gaps: gaps,
            basis_source: p.basis_source.clone(),
            flex_base: p.base,
            main_extras: p.extras,
            sum_outer_bases: sum_outer,
            free_space: free,
            grow: p.grow,
            total_grow,
            share: shares[i],
            main_size: main,
            outer_main: main + p.extras,
            cross_note: Some("Width fills the container (align-items: stretch)".into()),
        });
        cursor += main + p.extras + gap;
    }
    let content_height = if n > 0 { cursor - gap - y } else { 0.0 };
    FlexOutput {
        children: boxes,
        content_height,
        notes: container_notes("column", n, definite_height, gap, sum_outer, free, &grows),
    }
}
