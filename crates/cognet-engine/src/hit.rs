//! Hit testing: which element is at a point in document coordinates.
//!
//! Text fragments win over the boxes behind them, later siblings win over
//! earlier ones, and descendants are checked even when they overflow their
//! parent. Anonymous boxes defer to their parent element.

use crate::dom::{Document, NodeId};
use crate::layout::{LayoutBox, LayoutTree};

/// The element under (`x`, `y`), in document coordinates.
pub fn hit_test(layout: &LayoutTree, x: f32, y: f32) -> Option<NodeId> {
    hit_test_scrolled(layout, x, y, 0.0)
}

/// Like [`hit_test`] for a page scrolled by `scroll` px: `position: fixed`
/// boxes stay in the window, so they are tested at `y - scroll`, first.
pub fn hit_test_scrolled(layout: &LayoutTree, x: f32, y: f32, scroll: f32) -> Option<NodeId> {
    let root = layout.root.as_ref()?;
    let mut fixed = Vec::new();
    collect_fixed(root, &mut fixed);
    let no_clips: &[(NodeId, crate::layout::Rect)] = &[];
    for f in fixed.iter().rev() {
        if let Some(n) = hit_box_clipped(f, x, y - scroll, true, no_clips) {
            return Some(n);
        }
    }
    let clips: Vec<(NodeId, crate::layout::Rect)> =
        layout.scrollers.iter().map(|s| (s.node, s.rect)).collect();
    hit_box_clipped(root, x, y, false, &clips).or(root.node)
}

/// The innermost scrolling box at (`x`, `y`) that can still scroll by `dy`
/// (down when positive), in document coordinates.
pub fn scroller_at(layout: &LayoutTree, x: f32, y: f32, dy: f32) -> Option<NodeId> {
    layout
        .scrollers
        .iter()
        .rev()
        .find(|s| {
            s.rect.contains(x, y)
                && ((dy > 0.0 && s.offset < s.max - 0.5) || (dy < 0.0 && s.offset > 0.5))
        })
        .map(|s| s.node)
}

fn collect_fixed<'a>(b: &'a LayoutBox, out: &mut Vec<&'a LayoutBox>) {
    for c in &b.children {
        if matches!(c.layer, crate::layout::Layer::Fixed { .. }) {
            out.push(c);
        } else {
            collect_fixed(c, out);
        }
    }
}

fn hit_box_clipped(
    b: &LayoutBox,
    x: f32,
    y: f32,
    top: bool,
    clips: &[(NodeId, crate::layout::Rect)],
) -> Option<NodeId> {
    if !top && matches!(b.layer, crate::layout::Layer::Fixed { .. }) {
        return None;
    }
    // Content scrolled out of a scrolling box can't be clicked.
    let outside = b
        .node
        .and_then(|n| clips.iter().find(|(c, _)| *c == n))
        .is_some_and(|(_, r)| !r.contains(x, y));
    if outside {
        return b.node.filter(|_| b.dims.border_box().contains(x, y));
    }
    for c in b.children.iter().rev() {
        if let Some(n) = hit_box_clipped(c, x, y, false, clips) {
            return Some(n);
        }
    }
    for line in b.lines.iter().rev() {
        if y >= line.rect.y && y < line.rect.bottom() {
            for f in line.fragments.iter().rev() {
                if x >= f.rect.x && x < f.rect.right() {
                    return Some(f.owner);
                }
            }
        }
    }
    if let Some(m) = &b.marker {
        if m.rect.contains(x, y) {
            return b.node;
        }
    }
    if b.node.is_some() && b.dims.border_box().contains(x, y) {
        return b.node;
    }
    None
}

/// The nearest `<a href>` at or above `node`, with its raw `href`.
pub fn link_at(doc: &Document, node: NodeId) -> Option<(NodeId, String)> {
    let mut cur = Some(node);
    while let Some(n) = cur {
        if let Some(el) = doc.element(n) {
            if el.tag == "a" {
                if let Some(h) = el.attr("href") {
                    return Some((n, h.trim().to_string()));
                }
            }
        }
        cur = doc.parent(n);
    }
    None
}
