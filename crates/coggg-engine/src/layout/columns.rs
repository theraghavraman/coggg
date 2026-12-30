//! Multi-column layout (`columns`, `column-count`, `column-width`): the
//! content is laid out as one long column first, and then cut into pieces
//! that are put side by side.

use super::{layout_block, px, BoxKind, BuildBlock, BuildChild, Ctx, Kids, Layer, LayoutBox, Rect};
use crate::dom::NodeId;
use crate::style::visual::{Breaks, Columns};
use crate::style::{ComputedStyle, Display, Overflow};

pub(super) struct Out {
    pub children: Vec<LayoutBox>,
    pub height: f32,
    /// Where lines between columns go.
    pub rules: Vec<Rect>,
    pub notes: Vec<String>,
}

/// How many columns there are, and how wide each is.
pub(super) fn shape(c: &Columns, gap: f32, room: f32) -> (u32, f32) {
    let fits = |w: f32| (((room + gap) / (w.max(1.0) + gap)).floor() as u32).max(1);
    let n = match (c.count, c.width) {
        (Some(n), Some(w)) => n.min(fits(w)),
        (Some(n), None) => n,
        (None, Some(w)) => fits(w),
        (None, None) => 1,
    }
    .clamp(1, 1000);
    let w = ((room - gap * (n - 1) as f32) / n as f32).max(0.0);
    (n, w)
}

/// What may not be cut in the long column, where it must be cut, and the
/// gaps between boxes that vanish at a cut.
#[derive(Default)]
struct Flow {
    whole: Vec<(f32, f32)>,
    forced: Vec<f32>,
    gaps: Vec<(f32, f32)>,
}

const NEAR: f32 = 0.05;

impl Flow {
    fn breaks(ctx: &Ctx, b: &LayoutBox) -> Breaks {
        let st = b.node.and_then(|n| ctx.styles.get(n));
        st.and_then(|s| s.visual.as_ref())
            .map_or(Breaks::default(), |v| v.breaks)
    }

    fn read(&mut self, ctx: &Ctx, b: &LayoutBox) {
        let bb = b.dims.border_box();
        let st = b.node.and_then(|n| ctx.styles.get(n));
        let one = st.is_some_and(|s| {
            ctx.is_image(b.node.unwrap_or(NodeId(0)))
                || s.overflow() == Overflow::Scroll
                || (s.inline_level && s.display != Display::Table)
                || s.is_floated()
                || s.visual.as_ref().is_some_and(|v| v.breaks.avoid_inside)
                || s.makes_layer()
        }) || matches!(b.kind, BoxKind::Button);
        if one {
            self.whole.push((bb.y, bb.bottom()));
            return;
        }
        // Its own edges stay with what is next to them.
        let d = &b.dims;
        if d.padding.top + d.border.top > 0.0 {
            self.whole.push((bb.y, d.content.y));
        }
        if d.padding.bottom + d.border.bottom > 0.0 {
            self.whole.push((d.content.bottom(), bb.bottom()));
        }
        let (least_top, least_end) = st.map_or((2, 2), |s| (s.orphans, s.widows));
        let n = b.lines.len();
        for (i, l) in b.lines.iter().enumerate() {
            let mut end = l.rect.bottom();
            // So many lines stay together at the top and the bottom.
            let left = n - i - 1;
            let tied = i + 1 < least_top as usize || left < least_end as usize;
            if tied && left > 0 {
                end = b.lines[i + 1].rect.y + NEAR * 2.0;
            }
            self.whole.push((l.rect.y, end));
        }
        let across =
            st.is_some_and(|s| matches!(s.display, Display::Flex | Display::Grid | Display::Table));
        let mut last: Option<(f32, Breaks)> = None;
        for c in &b.children {
            let cb = c.dims.border_box();
            if matches!(c.layer, Layer::Positioned { .. } | Layer::Fixed { .. })
                && c.node
                    .and_then(|n| ctx.styles.get(n))
                    .is_some_and(|s| s.is_out_of_flow())
            {
                continue;
            }
            self.read(ctx, c);
            if c.layer == Layer::Float || across {
                continue;
            }
            let how = Self::breaks(ctx, c);
            if let Some((end, before)) = last {
                if cb.y > end + NEAR {
                    self.gaps.push((end, cb.y));
                }
                if how.before || before.after {
                    self.forced.push(cb.y);
                } else if how.avoid_before || before.avoid_after {
                    self.whole.push((end - NEAR * 2.0, cb.y + NEAR * 2.0));
                }
            } else if how.before {
                self.forced.push(cb.y);
            }
            last = Some((cb.bottom(), how));
        }
    }

    /// Where a column of height `h` that begins at `from` ends, and where
    /// the next one begins. The third is how much more height would change
    /// that.
    fn cut(&self, from: f32, h: f32) -> (f32, f32, f32) {
        let mut end = from + h;
        let forced = |end: f32| {
            let f = self.forced.iter().copied().filter(|f| *f > from + NEAR);
            f.filter(|f| *f <= end + NEAR).fold(f32::MAX, f32::min)
        };
        let f = forced(end);
        if f < f32::MAX {
            return (f, f, f32::MAX);
        }
        // Out of everything that can't be cut.
        for _ in 0..1000 {
            let mut moved = false;
            for (a, b) in &self.whole {
                if *a < end - NEAR && *b > end + NEAR && *a > from + NEAR {
                    end = *a;
                    moved = true;
                }
            }
            if !moved {
                break;
            }
        }
        let mut next = end;
        for (a, b) in &self.gaps {
            if *a <= end + NEAR && *b > end - NEAR {
                next = next.max(*b);
                end = end.min(*a);
            }
        }
        let short = (self.whole.iter())
            .filter(|(a, b)| b > a && (*a >= end - NEAR || *a <= from + NEAR))
            .map(|(_, b)| b - (from + h))
            .filter(|s| *s > NEAR)
            .fold(f32::MAX, f32::min);
        if end <= from + NEAR {
            // It is taller than a column: then it sticks out.
            let tall = self.whole.iter().filter(|(a, _)| *a <= from + NEAR);
            let tall = tall.map(|w| w.1).fold(from + h.max(1.0), f32::max);
            (end, next) = (tall, tall);
        }
        (end, next, short)
    }

    /// The pieces of a flow from `top` to `bottom`, and how much more height
    /// would make them other ones.
    fn pieces(&self, (top, bottom): (f32, f32), h: f32, most: usize) -> (Vec<(f32, f32)>, f32) {
        let mut out = Vec::new();
        let mut from = top;
        let mut short = f32::MAX;
        while from < bottom - NEAR || out.is_empty() {
            if out.len() >= most {
                out.push((from, bottom));
                break;
            }
            let forced = self
                .forced
                .iter()
                .any(|f| *f > from + NEAR && *f < bottom - NEAR);
            if from + h >= bottom - NEAR && !forced {
                out.push((from, bottom));
                break;
            }
            let (end, next, s) = self.cut(from, h);
            short = short.min(s);
            out.push((from, end));
            from = next.max(from + NEAR);
        }
        (out, short)
    }
}

/// The part of a box between two heights of the long column. `last`: what
/// has no height at the very end belongs to it.
fn slice(
    b: &LayoutBox,
    from: f32,
    to: f32,
    whole: &dyn Fn(&LayoutBox) -> bool,
) -> Option<LayoutBox> {
    let bb = b.dims.border_box();
    let has = |y: f32| y >= from - NEAR && y < to - NEAR;
    let starts = has(bb.y);
    if whole(b) || bb.height <= NEAR && b.children.is_empty() && b.lines.is_empty() {
        return starts.then(|| b.clone());
    }
    let inside = bb.y >= from - NEAR && bb.bottom() <= to + NEAR;
    let mut deep = false;
    b.walk(&mut |x| {
        let r = x.dims.border_box();
        deep |= r.y < from - NEAR || r.bottom() > to + NEAR;
    });
    if inside && !deep {
        return Some(b.clone());
    }
    let children: Kids = b
        .children
        .iter()
        .filter_map(|c| slice(c, from, to, whole))
        .collect();
    let lines: Vec<_> = b.lines.iter().filter(|l| has(l.rect.y)).cloned().collect();
    let overlaps = bb.y < to - NEAR && bb.bottom() > from + NEAR;
    if !overlaps && children.is_empty() && lines.is_empty() {
        return None;
    }
    let mut p = b.clone();
    p.children = children;
    p.lines = lines;
    let d = &mut p.dims;
    if bb.y < from - NEAR {
        // It goes on from the column before.
        let gone = d.border.top + d.padding.top;
        d.border.top = 0.0;
        d.padding.top = 0.0;
        d.margin.top = 0.0;
        let top = from.min(bb.bottom());
        d.content.height -= top - (bb.y + gone);
        d.content.y = top;
        p.cut.0 = true;
        p.marker = None;
    }
    if bb.bottom() > to + NEAR {
        let end = to.max(d.content.y);
        d.border.bottom = 0.0;
        d.padding.bottom = 0.0;
        d.margin.bottom = 0.0;
        d.content.height = end - d.content.y;
        p.cut.1 = true;
    }
    d.content.height = d.content.height.max(0.0);
    let n = p.children.len();
    p.fit.flow = n;
    p.fit.tag = 0;
    p.fit.statics.retain(|s| has(s.y));
    p.rules.clear();
    Some(p)
}

/// Whether the element goes over all columns.
fn spans(ctx: &Ctx, c: &BuildChild) -> bool {
    match c {
        BuildChild::Block(b) if !b.anon_table => {
            let st = ctx.style(b.node);
            !st.is_floated()
                && !st.is_out_of_flow()
                && st.visual.as_ref().is_some_and(|v| v.spans_columns)
        }
        _ => false,
    }
}

/// Lay out the content of `b` in columns.
#[allow(clippy::too_many_arguments)]
/// The longest length browsers keep, in pixels (2^25, less a 64th).
const LONGEST: f32 = 33_554_431.0;

pub(super) fn layout_columns(
    ctx: &Ctx,
    b: &BuildBlock,
    st: &ComputedStyle,
    c: &Columns,
    at: Rect,
    definite_h: Option<f32>,
    depth: usize,
) -> Out {
    let gap = if st.normal_gap {
        st.font_size
    } else {
        st.gaps(at.width, None).1
    };
    let (n, w) = shape(c, gap, at.width);
    let mut out = Out {
        children: Vec::new(),
        height: 0.0,
        rules: Vec::new(),
        notes: vec![format!(
            "columns: {n} column{} of {}, {} apart",
            if n == 1 { "" } else { "s" },
            px(w),
            px(gap)
        )],
    };
    let most = ctx.height_for(st, &st.sizes(at.width).max_height, at.width);
    let limit = match (definite_h, most) {
        (Some(h), Some(m)) => Some(h.min(m)),
        (h, m) => h.or(m),
    };
    let mut y = at.y;
    let mut rest: &[BuildChild] = &b.children;
    let mut margin: f32 = 0.0;
    while !rest.is_empty() {
        if spans(ctx, &rest[0]) {
            let BuildChild::Block(cb) = &rest[0] else {
                break;
            };
            let above = ctx.style(cb.node).margin[0]
                .resolve(at.width)
                .unwrap_or(0.0);
            // Its margins meet those of others that go over all columns.
            let top = y - margin.min(above).max(0.0);
            let lb = layout_block(ctx, cb, at.x, at.width, top, depth + 1, None);
            y = lb.dims.margin_box().bottom();
            margin = lb.dims.margin.bottom;
            out.children.push(lb);
            rest = &rest[1..];
            continue;
        }
        margin = 0.0;
        let len = rest
            .iter()
            .position(|c| spans(ctx, c))
            .unwrap_or(rest.len());
        let (these, after) = rest.split_at(len);
        rest = after;
        let part = BuildBlock {
            node: b.node,
            children: these.to_vec(),
            anon_table: false,
            anon_cell: Some(usize::MAX / 2),
        };
        let why = "the width of a column".to_string();
        let long = layout_block(ctx, &part, at.x, w, y, depth + 1, Some((w, why)));
        let top = y;
        // The last margin needs no room.
        let mut bottom = long.dims.content.bottom();
        let last = long
            .children
            .iter()
            .rev()
            .find(|c| c.layer == Layer::Normal);
        if let Some(c) = last.filter(|_| long.lines.is_empty()) {
            let end = c.dims.border_box().bottom();
            if bottom - end > 0.0 && bottom - end <= c.dims.margin.bottom + NEAR {
                bottom = end;
            }
        }
        let mut flow = Flow::default();
        flow.read(ctx, &long);
        // What sticks out at the bottom needs columns, too.
        for (_, b) in &flow.whole {
            bottom = bottom.max(*b);
        }
        // Browsers keep no length longer than this, so content further
        // down makes no more columns.
        bottom = bottom.min(top + LONGEST);
        let room = limit.map(|h| (h - (y - at.y)).max(0.0));
        let whole_h = bottom - top;
        let fill_auto = c.in_order && definite_h.is_some() && after.is_empty();
        let many = 1000;
        let mut h = room.unwrap_or(whole_h);
        if !fill_auto {
            // As low as can be with no more columns than there are.
            let mut low = (whole_h / n as f32).max(0.0);
            for _ in 0..500 {
                let (p, short) = flow.pieces((top, bottom), low, many);
                if p.len() <= n as usize || short == f32::MAX {
                    break;
                }
                low += short.max(0.1);
            }
            h = room.map_or(low, |r| low.min(r));
        }
        let (pieces, _) = flow.pieces((top, bottom), h.max(1.0), many);
        let atomic = |b: &LayoutBox| {
            let st = b.node.and_then(|n| ctx.styles.get(n));
            st.is_some_and(|s| {
                ctx.is_image(b.node.unwrap_or(NodeId(0)))
                    || s.overflow() == Overflow::Scroll
                    || s.inline_level
                    || s.makes_layer()
            }) || b.kind == BoxKind::Button
        };
        let count = pieces.len();
        let mut tallest: f32 = 0.0;
        for (i, (from, to)) in pieces.iter().enumerate() {
            let dx = i as f32 * (w + gap);
            let dy = top - from;
            tallest = tallest.max(to - from);
            let end = if i + 1 == count { f32::MAX } else { *to };
            // A negative margin can put something above all of it.
            let start = if i == 0 { f32::MIN } else { *from };
            // The part itself is only a frame around its content.
            let mut piece = long.clone();
            piece.children = long
                .children
                .iter()
                .filter_map(|c| slice(c, start, end, &atomic))
                .collect();
            let has = |y: f32| y >= start - NEAR && y < end - NEAR;
            piece.lines = long
                .lines
                .iter()
                .filter(|l| has(l.rect.y))
                .cloned()
                .collect();
            piece.fit.statics.retain(|s| has(s.y));
            piece.fit.flow = piece.children.len();
            piece.fit.tag = 0;
            piece.dims.content.y = *from;
            piece.dims.content.height = to - from;
            piece.notes = vec![format!("Column {} of {count}", i + 1)];
            piece.translate(dx, dy);
            out.children.push(piece);
        }
        let h = if fill_auto {
            room.unwrap_or(tallest)
        } else {
            tallest
        };
        for i in 1..count {
            let x = at.x + i as f32 * (w + gap) - gap / 2.0 - c.rule_width / 2.0;
            out.rules.push(Rect::new(x, top, c.rule_width, h));
        }
        y = top + h;
        if count > n as usize {
            out.notes.push(format!(
                "Its content needs {count} columns: {} of them stick out",
                count - n as usize
            ));
        }
    }
    out.height = y - at.y;
    out
}
