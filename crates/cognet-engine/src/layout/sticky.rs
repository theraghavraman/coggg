//! `position: sticky` (2.3): a box laid out in its place that moves along
//! with what is scrolled, as far as the box around it reaches.

use super::Rect;
use super::{BoxKind, Layer, LayoutBox, LayoutTree};
use crate::dom::{Document, NodeId};
use crate::style::{Display, Overflow, Position, Styles};
use std::collections::HashMap;

/// Top and bottom of an area.
type Span = (f32, f32);

struct Walk<'a> {
    doc: &'a Document,
    styles: &'a Styles,
    clips: &'a mut HashMap<NodeId, Rect>,
    /// (element, how far its box moved now)
    moved: Vec<(NodeId, f32)>,
    found: bool,
}

impl LayoutTree {
    /// Put the page's sticky boxes where they belong with the page scrolled
    /// to `scroll` in a window `height` tall. Returns whether any moved.
    pub fn stick(&mut self, doc: &Document, styles: &Styles, scroll: f32, height: f32) -> bool {
        let Some(root) = &mut self.root else {
            return false;
        };
        let mut w = Walk {
            doc,
            styles,
            clips: &mut self.clips,
            moved: Vec::new(),
            found: false,
        };
        let page = (scroll, scroll + height);
        w.children(root, page, (f32::MIN, f32::MAX), height);
        let (moved, found) = (w.moved, w.found);
        self.sticky = found;
        for s in &mut self.scrollers {
            if let Some((_, dy)) = moved.iter().rev().find(|m| m.0 == s.node) {
                s.rect.y += dy;
            }
        }
        !moved.is_empty()
    }
}

impl Walk<'_> {
    /// Place the sticky boxes in `b`. `port` is the visible part of what
    /// scrolls around it, and `within` the area of the block (or table) that
    /// contains it.
    fn children(&mut self, b: &mut LayoutBox, port: Span, within: Span, window: f32) {
        let style = b.node.and_then(|n| self.styles.get(n));
        let content = (b.dims.content.y, b.dims.content.bottom());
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
        let port = match style.map(|s| s.overflow) {
            // It scrolls by itself, or could if a script told it to.
            Some(Overflow::Hidden | Overflow::Scroll) if !page => {
                let p = b.dims.padding_box();
                (p.y, p.bottom())
            }
            _ => port,
        };
        for c in &mut b.children {
            let port = if matches!(c.layer, Layer::Fixed { .. }) {
                (0.0, window)
            } else {
                port
            };
            let st = c.node.and_then(|n| self.styles.get(n));
            if let Some(st) = st.filter(|s| s.position == Position::Sticky) {
                self.found = true;
                if c.layer == Layer::Normal {
                    // Table cells, which come over the rows they pass.
                    c.layer = Layer::Positioned {
                        z: st.z_index.unwrap_or(0),
                    };
                }
                let within = c.area.unwrap_or(within);
                let mut natural = c.dims.border_box();
                natural.y -= c.stuck;
                let room = port.1 - port.0;
                let margin = c.dims.margin;
                let mut dy = 0.0;
                if let Some(b) = st.bottom.resolve(room) {
                    let lowest = within.0 + margin.top - natural.y;
                    dy = (port.1 - b - natural.bottom()).max(lowest).min(0.0);
                }
                if let Some(t) = st.top.resolve(room) {
                    let highest = within.1 - margin.bottom - natural.bottom();
                    let down = (port.0 + t - natural.y).min(highest);
                    if down > 0.0 {
                        dy = down;
                    }
                }
                if (dy - c.stuck).abs() > 0.01 {
                    let area = c.area;
                    self.shift(c, dy - c.stuck);
                    // The box moves; its place in the grid doesn't.
                    c.area = area;
                    c.stuck = dy;
                }
            }
            self.children(c, port, within, window);
        }
    }

    fn shift(&mut self, b: &mut LayoutBox, dy: f32) {
        b.translate(0.0, dy);
        let (clips, moved) = (&mut *self.clips, &mut self.moved);
        b.walk(&mut |b| {
            if let Some(n) = b.node {
                if let Some(r) = clips.get_mut(&n) {
                    r.y += dy;
                }
                moved.push((n, dy));
            }
        });
    }
}
