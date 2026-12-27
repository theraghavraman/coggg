//! How wide and how high boxes are (CSS Sizing 3 and 4): what the words
//! `min-content`, `fit-content` and `stretch` stand for, what a box asks of
//! the one around it, and `aspect-ratio`.
//!
//! All numbers are of content boxes unless they say otherwise;
//! [`ComputedStyle::sizes`] has taken padding and borders off for boxes
//! with `box-sizing: border-box`.

use super::{flex, grid, horizontal_extras, inline, table};
use super::{BuildBlock, BuildChild, Ctx, WidthKey};
use crate::style::{Clear, ComputedStyle, Display, Float, Overflow, Size, SizeKey, Sizes};

/// The width that goes with a content height by `aspect-ratio`. The ratio
/// is that of the box `box-sizing` names.
pub(crate) fn ratio_width(st: &ComputedStyle, cb_w: f32, h: f32) -> Option<f32> {
    let r = st.aspect_ratio.filter(|r| r.ratio > 0.0)?;
    if !st.border_box || r.auto {
        return Some(h * r.ratio);
    }
    let (across, down) = st.inner_edges(cb_w);
    Some(((h + down) * r.ratio - across).max(0.0))
}

/// The height that goes with a content width.
pub(crate) fn ratio_height(st: &ComputedStyle, cb_w: f32, w: f32) -> Option<f32> {
    let r = st.aspect_ratio.filter(|r| r.ratio > 0.0)?;
    if !st.border_box || r.auto {
        return Some(w / r.ratio);
    }
    let (across, down) = st.inner_edges(cb_w);
    Some(((w + across) / r.ratio - down).max(0.0))
}

/// Whether what sticks out of a box can't be scrolled to: its content then
/// has a say in how small it can be.
pub(crate) fn shows_all(st: &ComputedStyle) -> bool {
    !matches!(st.overflow(), Overflow::Hidden | Overflow::Scroll)
}

/// The width of what is in a box when it is as narrow as it can be without
/// anything sticking out, or (`max`) when nothing wraps. The box's own
/// `width` and the like have no part in it.
pub(crate) fn own_width(ctx: &Ctx, b: &BuildBlock, max: bool, depth: usize) -> f32 {
    ctx.width_of(Some(WidthKey::block(b, max)), || {
        measure(ctx, b, max, depth)
    })
}

/// The width one of the sizing properties stands for; `None` for `auto` (or
/// `none`). `free` is what is left of the containing block's `cb_w` beside
/// the box's own edges.
pub(crate) fn width_for(
    ctx: &Ctx,
    b: &BuildBlock,
    s: &Size,
    (cb_w, free): (f32, f32),
    depth: usize,
) -> Option<f32> {
    let own = |max| own_width(ctx, b, max, depth);
    match s {
        Size::Auto => None,
        Size::Key(SizeKey::Min) => Some(own(false)),
        Size::Key(SizeKey::Max | SizeKey::Content) => Some(own(true)),
        Size::Key(SizeKey::Fit) => Some(free.max(own(false)).min(own(true))),
        Size::Key(SizeKey::Stretch) => Some(free.max(0.0)),
        Size::FitIn(most) => {
            let most = most.resolve_size(cb_w).unwrap_or(0.0);
            Some(most.max(own(false)).min(own(true)))
        }
        s => s.resolve_size(cb_w),
    }
}

/// Room left beside a box's margins, borders and padding.
pub(crate) fn free_width(st: &ComputedStyle, cb_w: f32) -> f32 {
    let (extras, margins) = horizontal_extras(st, cb_w);
    cb_w - extras - margins
}

/// The width of a block in the normal flow.
pub(crate) fn block_width(ctx: &Ctx, b: &BuildBlock, cb_w: f32, depth: usize) -> f32 {
    let st = ctx.box_style(b);
    let sz = st.sizes(cb_w);
    let room = (cb_w, free_width(st, cb_w));
    let set = width_for(ctx, b, &sz.width, room, depth);
    let by_ratio = set.is_none() && st.aspect_ratio.is_some();
    let w = set
        .or_else(|| width_from_height(ctx, b, &sz, cb_w, depth))
        .unwrap_or(room.1.max(0.0));
    clamp_width(ctx, b, &sz, w, room, by_ratio, depth)
}

/// `w` within `min-width` and `max-width`, and within what `min-height` and
/// `max-height` make of them where the width follows the height
/// (`by_ratio`).
pub(crate) fn clamp_width(
    ctx: &Ctx,
    b: &BuildBlock,
    sz: &Sizes,
    w: f32,
    room: (f32, f32),
    by_ratio: bool,
    depth: usize,
) -> f32 {
    let st = ctx.box_style(b);
    let mut most = width_for(ctx, b, &sz.max_width, room, depth);
    let mut least = width_for(ctx, b, &sz.min_width, room, depth);
    if st.aspect_ratio.is_some() && by_ratio {
        let of = |s: &Size| ctx.height_for(st, s, room.0);
        let of = |s: &Size| of(s).and_then(|h| ratio_width(st, room.0, h));
        let own = most;
        if let Some(m) = of(&sz.max_height) {
            let m = least.map_or(m, |x| x.max(m));
            most = Some(most.map_or(m, |x| x.min(m)));
        }
        if let Some(m) = of(&sz.min_height) {
            let m = own.map_or(m, |x| x.min(m));
            least = Some(least.unwrap_or(0.0).max(m));
        }
    }
    let w = most.map_or(w, |m| w.min(m));
    least.map_or(w, |m| w.max(m))
}

/// The width a box takes that doesn't fill its containing block: a float,
/// an absolutely positioned box, an inline-block.
pub(crate) fn shrink_to_fit(ctx: &Ctx, b: &BuildBlock, avail: f32, depth: usize) -> f32 {
    if b.anon_table {
        let (min, max) = (
            own_width(ctx, b, false, depth),
            own_width(ctx, b, true, depth),
        );
        return avail.max(min).min(max).max(0.0);
    }
    let st = ctx.box_style(b);
    let sz = st.sizes(avail);
    let room = (avail, free_width(st, avail));
    if let Some(w) = width_for(ctx, b, &sz.width, room, depth) {
        return clamp_width(ctx, b, &sz, w, room, false, depth);
    }
    if let Some(w) = width_from_height(ctx, b, &sz, avail, depth) {
        return clamp_width(ctx, b, &sz, w, room, true, depth);
    }
    let fit = Size::Key(SizeKey::Fit);
    let w = width_for(ctx, b, &fit, room, depth).unwrap_or(0.0);
    clamp_width(ctx, b, &sz, w, room, true, depth)
}

/// The width of a box with `width: auto` whose height is known, by
/// `aspect-ratio`. It is no narrower than its content, unless that is cut
/// off.
pub(crate) fn width_from_height(
    ctx: &Ctx,
    b: &BuildBlock,
    sz: &Sizes,
    cb_w: f32,
    depth: usize,
) -> Option<f32> {
    let st = ctx.box_style(b);
    st.aspect_ratio?;
    let h = ctx.height_for(st, &sz.height, cb_w)?;
    let h = ctx.clamp_height(st, sz, h, h, cb_w);
    let w = ratio_width(st, cb_w, h)?;
    Some(least_by_content(ctx, b, sz, w, cb_w, depth))
}

fn least_by_content(ctx: &Ctx, b: &BuildBlock, sz: &Sizes, w: f32, cb_w: f32, depth: usize) -> f32 {
    if sz.min_width != Size::Auto || !shows_all(ctx.box_style(b)) {
        return w;
    }
    let most = sz.max_width.resolve_size(cb_w).unwrap_or(f32::INFINITY);
    w.max(own_width(ctx, b, false, depth).min(most))
}

/// What a box asks for when the one around it goes by its content: its
/// content box's width, with `width`, `min-width` and `max-width` counted
/// in. Percentages of what isn't known yet are left out.
pub(crate) fn asked_width(ctx: &Ctx, b: &BuildBlock, max: bool, depth: usize) -> f32 {
    let own = |max| own_width(ctx, b, max, depth);
    if b.anon_table || ctx.is_image(b.node) {
        return own(max);
    }
    let st = ctx.box_style(b);
    if st.display == Display::Table {
        return own(max);
    }
    let sz = st.sizes(0.0);
    let of = |s: &Size| match s {
        Size::Px(v) => Some(*v),
        Size::Key(SizeKey::Min) => Some(own(false)),
        Size::Key(SizeKey::Max) => Some(own(true)),
        Size::FitIn(m) => match **m {
            Size::Px(m) => Some(m.max(own(false)).min(own(true))),
            _ => None,
        },
        _ => None,
    };
    let known = |s: &Size| match s {
        Size::Px(h) => Some(*h),
        _ => None,
    };
    let mut follows = false;
    let w = of(&sz.width).unwrap_or_else(|| {
        follows = st.aspect_ratio.is_some();
        let h = known(&sz.height).filter(|_| follows);
        let h = h.map(|h| {
            let h = known(&sz.max_height).map_or(h, |m| h.min(m));
            known(&sz.min_height).map_or(h, |m| h.max(m))
        });
        match h.and_then(|h| ratio_width(st, 0.0, h)) {
            Some(w) => least_by_content(ctx, b, &sz, w, 0.0, depth),
            None => own(max),
        }
    });
    let (mut most, mut least) = (of(&sz.max_width), of(&sz.min_width));
    if follows {
        let by = |s: &Size| known(s).and_then(|h| ratio_width(st, 0.0, h));
        if let Some(m) = by(&sz.max_height) {
            most = Some(most.map_or(m, |x| x.min(m)));
        }
        if let Some(m) = by(&sz.min_height) {
            least = Some(least.unwrap_or(0.0).max(m));
        }
    }
    let w = most.map_or(w, |m| w.min(m));
    least.map_or(w, |m| w.max(m))
}

/// [`asked_width`] with padding, borders and margins.
fn asked_outer(ctx: &Ctx, b: &BuildBlock, max: bool, depth: usize) -> f32 {
    asked_width(ctx, b, max, depth) + around(ctx, b)
}

/// Padding, borders and margins on both sides.
fn around(ctx: &Ctx, b: &BuildBlock) -> f32 {
    if b.anon_table {
        return 0.0;
    }
    let (extras, margins) = horizontal_extras(ctx.style(b.node), 0.0);
    extras + margins
}

fn measure(ctx: &Ctx, b: &BuildBlock, max: bool, depth: usize) -> f32 {
    if b.anon_table {
        let src = table::TableSrc::Anonymous {
            parent: b.node,
            children: &b.children,
        };
        let w = table::table_intrinsic(ctx, &src, depth);
        return if max { w.1 } else { w.0 };
    }
    let st = ctx.box_style(b);
    if ctx.is_image(b.node) {
        // A picture sized by a percentage (`max-width: 100%` and the like)
        // can be squeezed to nothing (CSS Sizing 3, 5.2.2).
        if !max && (st.width.is_relative() || st.max_width.is_relative()) {
            return 0.0;
        }
        return ctx.size_image(b.node, None, None).width;
    }
    if st.display == Display::Table {
        let (ex, _) = horizontal_extras(st, 0.0);
        let w = table::table_intrinsic(ctx, &table::TableSrc::Element(b), depth);
        return (if max { w.1 } else { w.0 } - ex).max(0.0);
    }
    if depth > crate::html::MAX_DEPTH {
        return 0.0;
    }
    let c = st.contained();
    if c.width {
        return c.own.0.unwrap_or(0.0);
    }
    match st.display {
        Display::Grid => grid::intrinsic_width(ctx, b, depth, max),
        Display::Flex => measure_flex(ctx, b, max, depth),
        _ => measure_block(ctx, b, max, depth, (0.0, 0.0)),
    }
}

/// What a flex item asks of a row that goes by its content. One that can't
/// grow (or shrink) to the size it asks for has its flex base size.
fn asked_in_row(ctx: &Ctx, b: &BuildBlock, max: bool, depth: usize) -> f32 {
    let asked = asked_width(ctx, b, max, depth);
    if b.anon_table || ctx.is_image(b.node) {
        return asked;
    }
    let st = ctx.style(b.node);
    if st.flex_basis == Size::Auto && st.width == Size::Auto {
        // The base size is the max-content size.
        if max || st.flex_shrink > 0.0 {
            return asked;
        }
    }
    let sz = st.sizes(0.0);
    let own = |max| own_width(ctx, b, max, depth);
    let of = |s: &Size| match s {
        Size::Px(_) | Size::Key(_) | Size::FitIn(_) => {
            width_for(ctx, b, s, (0.0, f32::INFINITY), depth).filter(|w| w.is_finite())
        }
        _ => None,
    };
    let across = st.inner_edges(0.0).0;
    let basis = match &st.flex_basis {
        Size::Auto => sz.width.clone(),
        s if st.border_box => s.within(across),
        s => s.clone(),
    };
    let base = of(&basis).unwrap_or_else(|| own(true));
    let stuck = (asked > base && st.flex_grow == 0.0) || (asked < base && st.flex_shrink == 0.0);
    if !stuck {
        return asked;
    }
    let least = match &sz.min_width {
        Size::Auto if shows_all(st) => {
            let set = of(&sz.width).unwrap_or(f32::INFINITY);
            own(false).min(set)
        }
        s => of(s).unwrap_or(0.0),
    };
    let most = of(&sz.max_width).unwrap_or(f32::INFINITY);
    base.min(most).max(least)
}

fn measure_flex(ctx: &Ctx, b: &BuildBlock, max: bool, depth: usize) -> f32 {
    let st = ctx.box_style(b);
    let row = st.flex_direction.is_row();
    let one_line = st.flex_wrap == crate::style::FlexWrap::NoWrap;
    let mut widths = Vec::new();
    for child in &b.children {
        match child {
            BuildChild::Block(c) if !c.anon_table && ctx.style(c.node).is_out_of_flow() => {}
            BuildChild::Block(c) if row && (max || one_line) => {
                let w = asked_in_row(ctx, c, max, depth + 1);
                widths.push(w + around(ctx, c));
            }
            BuildChild::Block(c) => widths.push(asked_outer(ctx, c, max, depth + 1)),
            BuildChild::Inline(items) if max => {
                widths.push(flex::inline_max_width(ctx, items, b.node))
            }
            BuildChild::Inline(items) => widths.push(inline::min_content_width(ctx, items)),
        }
    }
    if row && (max || one_line) {
        let gaps = st.gaps(0.0, None).1 * widths.len().saturating_sub(1) as f32;
        return (widths.iter().sum::<f32>() + gaps).max(0.0);
    }
    widths.into_iter().fold(0.0, f32::max)
}

/// Whether a block is as wide as its lines, floats before it included.
fn follows_floats(ctx: &Ctx, b: &BuildBlock) -> bool {
    let st = ctx.box_style(b);
    matches!(
        st.display,
        crate::style::Display::Block | crate::style::Display::ListItem
    ) && !ctx.is_image(b.node)
        && (&st.width, &st.max_width) == (&Size::Auto, &Size::Auto)
}

fn measure_block(ctx: &Ctx, b: &BuildBlock, max: bool, depth: usize, floats: (f32, f32)) -> f32 {
    let mut widest = 0.0f32;
    // Floats, and the lines beside them, are side by side until something
    // clears them or starts a new line. (Text as wide as it gets, and
    // floats to the left and right of it.)
    let (mut left, mut right, mut line) = (floats.0, floats.1, 0.0f32);
    for child in &b.children {
        let c = match child {
            BuildChild::Inline(items) => {
                match max {
                    true => line = line.max(flex::inline_max_width(ctx, items, b.node)),
                    false => widest = widest.max(inline::min_content_width(ctx, items)),
                }
                continue;
            }
            BuildChild::Block(c) => c,
        };
        let st = (!c.anon_table).then(|| ctx.style(c.node));
        if st.is_some_and(|s| s.is_out_of_flow()) {
            continue;
        }
        let w = asked_outer(ctx, c, max, depth + 1);
        if !max {
            widest = widest.max(w);
            continue;
        }
        if let Some(s) = st {
            if s.clear != Clear::None {
                widest = widest.max(left + right + line);
                line = 0.0;
                if s.clear != Clear::Right {
                    left = 0.0;
                }
                if s.clear != Clear::Left {
                    right = 0.0;
                }
            }
            match s.float {
                Float::Left => left += w,
                Float::Right => right += w,
                Float::None => {}
            }
            if s.is_floated() {
                continue;
            }
        }
        widest = widest.max(left + right + line);
        // One that keeps clear of floats goes beside them.
        let beside = st.is_none_or(|s| {
            !shows_all(s)
                || s.flow_root
                || matches!(s.display, Display::Flex | Display::Grid | Display::Table)
        });
        let floats = left + right;
        widest = widest.max(if beside {
            floats + w
        } else if floats > 0.0 && follows_floats(ctx, c) {
            // Its lines begin beside the floats.
            w.max(measure_block(ctx, c, true, depth + 1, (left, right)) + around(ctx, c))
        } else {
            w
        });
        (left, right, line) = (0.0, 0.0, 0.0);
    }
    widest.max(left + right + line)
}

impl Ctx<'_> {
    /// Whether a height property leaves a box without content empty.
    pub(crate) fn no_height(&self, s: &Size) -> bool {
        match s {
            Size::Key(SizeKey::Stretch) => {
                self.heights.borrow().last().copied().flatten().is_none()
            }
            Size::Auto | Size::Key(_) | Size::FitIn(_) => true,
            s => self.known_height(s).unwrap_or(0.0) == 0.0,
        }
    }

    /// A height property as content pixels. Percentages and `stretch` need a
    /// containing block whose height is known; the words for the content's
    /// height are `None`, like `auto`.
    pub(crate) fn height_for(&self, st: &ComputedStyle, s: &Size, cb_w: f32) -> Option<f32> {
        if *s != Size::Key(SizeKey::Stretch) {
            return self.known_height(s);
        }
        let around = self.heights.borrow().last().copied().flatten()?;
        let margin = |i: usize| st.margin[i].resolve(cb_w).unwrap_or(0.0);
        let down = st.inner_edges(cb_w).1;
        Some((around - margin(0) - margin(2) - down).max(0.0))
    }

    /// `h` within `min-height` and `max-height`; `own` is the height of the
    /// content, for those that go by it.
    pub(crate) fn clamp_height(
        &self,
        st: &ComputedStyle,
        sz: &Sizes,
        h: f32,
        own: f32,
        cb_w: f32,
    ) -> f32 {
        let of = |s: &Size| match s {
            Size::Key(SizeKey::Min | SizeKey::Max | SizeKey::Fit) | Size::FitIn(_) => Some(own),
            s => self.height_for(st, s, cb_w),
        };
        let h = of(&sz.max_height).map_or(h, |m| h.min(m));
        of(&sz.min_height).map_or(h, |m| h.max(m))
    }
}
