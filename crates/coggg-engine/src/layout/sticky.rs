//! `position: sticky` (2.3): a box laid out in its place that moves along
//! with what is scrolled, as far as the box around it reaches.

use super::Rect;
use super::{BoxKind, Layer, LayoutBox, LayoutTree};
use crate::dom::{Document, NodeId};
use crate::style::{Display, Overflow, Position, Size, Styles};
use std::collections::HashMap;

/// Top and bottom of an area, or its left and right.
type Span = (f32, f32);
/// Its left and right, and its top and bottom.
type Area = (Span, Span);

struct Walk<'a> {
    doc: &'a Document,
    styles: &'a Styles,
    clips: &'a mut HashMap<NodeId, Rect>,
    /// (element, how far its box moved now)
    moved: Vec<(NodeId, (f32, f32))>,
    found: bool,
    around: super::Around<'a>,
}

impl LayoutTree {
    /// Put the page's sticky boxes where they belong with the page scrolled
    /// by `scroll` (across and down) in a `window` of this size. Returns
    /// whether any moved.
    pub fn stick(
        &mut self,
        doc: &Document,
        styles: &Styles,
        scroll: (f32, f32),
        window: (f32, f32),
    ) -> bool {
        let Some(root) = &mut self.root else {
            return false;
        };
        let around = self.around.clone();
        let mut w = Walk {
            doc,
            styles,
            clips: &mut self.clips,
            moved: Vec::new(),
            found: false,
            around: super::Around(&around),
        };
        let page = (
            (scroll.0, scroll.0 + window.0),
            (scroll.1, scroll.1 + window.1),
        );
        let all = (f32::MIN, f32::MAX);
        w.children(root, page, (all, all), window);
        let (moved, found) = (w.moved, w.found);
        self.sticky = found;
        for s in &mut self.scrollers {
            if let Some((_, by)) = moved.iter().rev().find(|m| m.0 == s.node) {
                s.rect.x += by.0;
                s.rect.y += by.1;
            }
        }
        !moved.is_empty()
    }
}

impl Walk<'_> {
    /// Place the sticky boxes in `b`. `port` is the visible part of what
    /// scrolls around it, and `within` the area of the block (or table) that
    /// contains it.
    fn children(&mut self, b: &mut LayoutBox, port: Area, within: Area, window: (f32, f32)) {
        let style = b.node.and_then(|n| self.styles.get(n));
        let c = b.dims.content;
        let content = ((c.x, c.right()), (c.y, c.bottom()));
        // Rows and cells are held by their table.
        let part = matches!(b.kind, BoxKind::TableRow)
            || style.is_some_and(|s| s.display.is_table_part() && s.display != Display::TableCell);
        let within = if b.node.is_none() || part {
            within
        } else {
            content
        };
        let page = b
            .node
            .is_none_or(|n| matches!(self.doc.tag(n), Some("html" | "body")));
        let port = match style.map(|s| s.overflow()) {
            // It scrolls by itself, or could if a script told it to.
            Some(Overflow::Hidden | Overflow::Scroll) if !page => {
                let p = b.dims.padding_box();
                ((p.x, p.right()), (p.y, p.bottom()))
            }
            _ => port,
        };
        for i in self.around.of(b) {
            let c = b.children.edit(i);
            let port = if matches!(c.layer, Layer::Fixed { .. }) {
                ((0.0, window.0), (0.0, window.1))
            } else {
                port
            };
            let st = c.node.and_then(|n| self.styles.get(n));
            if let Some(st) = st.filter(|s| s.position == Position::Sticky) {
                self.found = true;
                if c.layer == Layer::Normal {
                    // Table cells, which come over the rows they pass.
                    c.layer = Layer::Positioned { z: st.level() };
                }
                let within = (within.0, c.area.unwrap_or(within.1));
                let mut natural = c.dims.border_box();
                natural.x -= c.stuck.0;
                natural.y -= c.stuck.1;
                let margin = c.dims.margin;
                let by = (
                    along(
                        (natural.x, natural.right()),
                        port.0,
                        within.0,
                        (margin.left, margin.right),
                        (&st.left, &st.right),
                    ),
                    along(
                        (natural.y, natural.bottom()),
                        port.1,
                        within.1,
                        (margin.top, margin.bottom),
                        (&st.top, &st.bottom),
                    ),
                );
                let more = (by.0 - c.stuck.0, by.1 - c.stuck.1);
                if more.0.abs() > 0.01 || more.1.abs() > 0.01 {
                    let area = c.area;
                    self.shift(c, more);
                    // The box moves; its place in the grid doesn't.
                    c.area = area;
                    c.stuck = by;
                }
            }
            self.children(c, port, within, window);
        }
    }

    fn shift(&mut self, b: &mut LayoutBox, by: (f32, f32)) {
        b.translate(by.0, by.1);
        let (clips, moved) = (&mut *self.clips, &mut self.moved);
        b.walk(&mut |b| {
            if let Some(n) = b.node {
                if let Some(r) = clips.get_mut(&n) {
                    r.x += by.0;
                    r.y += by.1;
                }
                moved.push((n, by));
            }
        });
    }
}

/// How far a box at `natural` moves along one axis to stay in `port`, without
/// leaving `within`: `near` is its `top` or `left`, `far` the other one.
fn along(
    natural: Span,
    port: Span,
    within: Span,
    margin: (f32, f32),
    (near, far): (&Size, &Size),
) -> f32 {
    let room = port.1 - port.0;
    let mut by = 0.0;
    if let Some(b) = far.resolve(room) {
        let lowest = within.0 + margin.0 - natural.0;
        by = (port.1 - b - natural.1).max(lowest).min(0.0);
    }
    if let Some(t) = near.resolve(room) {
        let highest = within.1 - margin.1 - natural.1;
        let on = (port.0 + t - natural.0).min(highest);
        if on > 0.0 {
            by = on;
        }
    }
    by
}
