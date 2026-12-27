//! Hit testing: which element is at a point in document coordinates.
//!
//! What is painted on top wins: positioned boxes by their `z-index`, then
//! floats, then ordinary content, where text wins over the boxes behind it,
//! later siblings over earlier ones, and descendants are checked even when
//! they overflow their parent. Anonymous boxes defer to their parent element.
//! What is invisible or has `pointer-events: none` lets clicks through.

use crate::dom::{Document, NodeId};
use crate::layout::{Layer, LayoutBox, LayoutTree};
use crate::style::visual::{back_at, Matrix};

/// The element under (`x`, `y`), in document coordinates.
pub fn hit_test(layout: &LayoutTree, x: f32, y: f32) -> Option<NodeId> {
    hit_test_scrolled(layout, x, y, 0.0)
}

/// Like [`hit_test`] for a page scrolled by `scroll` px: `position: fixed`
/// boxes stay in the window, so they are tested at `y - scroll`, first.
pub fn hit_test_scrolled(layout: &LayoutTree, x: f32, y: f32, scroll: f32) -> Option<NodeId> {
    hit_test_at(layout, (x, y), (0.0, scroll))
}

/// The same for a page scrolled across and down.
pub fn hit_test_at(layout: &LayoutTree, at: (f32, f32), scroll: (f32, f32)) -> Option<NodeId> {
    let hit = look(layout, at, scroll, false);
    if crate::checks_quick() {
        let whole = look(layout, at, scroll, true);
        assert_eq!(hit, whole, "quick look at {at:?} differs");
    }
    hit
}

/// All elements there that can be hit, the one on top first.
pub fn hit_all(layout: &LayoutTree, (x, y): (f32, f32), scroll: (f32, f32)) -> Vec<NodeId> {
    let found = std::cell::RefCell::new(Vec::new());
    let Some(root) = layout.root.as_ref() else {
        return Vec::new();
    };
    let mut fixed = Vec::new();
    collect_fixed(root, &mut fixed);
    fixed.sort_by_key(|(z, _)| *z);
    let at = |x, y| Hit {
        all: false,
        found: Some(&found),
        layout,
        x,
        y,
        space: None,
    };
    for (_, f) in fixed.iter().rev() {
        at(x - scroll.0, y - scroll.1).stack(f);
    }
    at(x, y).stack(root);
    let mut found = found.into_inner();
    // The page itself is everywhere.
    if let Some(n) = root.node.filter(|n| !found.contains(n)) {
        found.push(n);
    }
    found
}

fn look(layout: &LayoutTree, (x, y): (f32, f32), scroll: (f32, f32), all: bool) -> Option<NodeId> {
    let root = layout.root.as_ref()?;
    let mut fixed = Vec::new();
    collect_fixed(root, &mut fixed);
    fixed.sort_by_key(|(z, _)| *z);
    let at = |x, y| Hit {
        all,
        found: None,
        layout,
        x,
        y,
        space: None,
    };
    for (_, f) in fixed.iter().rev() {
        if let Some(n) = at(x - scroll.0, y - scroll.1).stack(f) {
            return Some(n);
        }
    }
    at(x, y).stack(root).or(root.node)
}

/// The innermost scrolling box at (`x`, `y`) that can still scroll by `dy`
/// (down when positive), in document coordinates.
pub fn scroller_at(layout: &LayoutTree, x: f32, y: f32, dy: f32) -> Option<NodeId> {
    layout
        .scrollers
        .iter()
        .rev()
        .find(|s| {
            s.by_hand.1
                && s.rect.contains(x, y)
                && ((dy > 0.0 && s.offset < s.max - 0.5) || (dy < 0.0 && s.offset > 0.5))
        })
        .map(|s| s.node)
}

/// The innermost box there that can still scroll by `dx` (to the right when
/// positive).
pub fn scroller_across(layout: &LayoutTree, x: f32, y: f32, dx: f32) -> Option<NodeId> {
    let can = |s: &crate::layout::Scroller| {
        (dx > 0.0 && s.offset_x < s.max_x - 0.5) || (dx < 0.0 && s.offset_x > s.min_x + 0.5)
    };
    let mut all = layout.scrollers.iter().rev();
    all.find(|s| s.by_hand.0 && s.rect.contains(x, y) && can(s))
        .map(|s| s.node)
}

fn collect_fixed<'a>(b: &'a LayoutBox, out: &mut Vec<(i32, &'a LayoutBox)>) {
    let layered = b.children.kids().iter().filter(|k| k.is_layered());
    for c in layered.map(|k| &**k.there()) {
        if let Layer::Fixed { z } = c.layer {
            out.push((z, c));
        }
        collect_fixed(c, out);
    }
}

/// Looks for what is on top at a point, in the reverse of the order things
/// are painted in (see `paint_stack` in `display.rs`).
struct Hit<'a> {
    /// Look into every box, to check that nothing is passed over.
    all: bool,
    /// All that is hit goes here, and the search goes on.
    found: Option<&'a std::cell::RefCell<Vec<NodeId>>>,
    layout: &'a LayoutTree,
    x: f32,
    y: f32,
    /// In a box that is turned: the matrix up to here, and the point as it
    /// was before.
    space: Option<(Matrix, (f32, f32))>,
}

/// What a box makes of the point that is looked at.
enum Inner<'a> {
    /// It isn't turned.
    Same,
    /// Nothing of it can be there.
    Gone,
    Turned(Hit<'a>),
}

impl<'a> Hit<'a> {
    fn inside(&self, n: NodeId) -> Inner<'a> {
        let Some(t) = self.layout.turned.get(&n) else {
            return Inner::Same;
        };
        let (m, at) = match self.space {
            Some((m, at)) if t.deep => (m.times(&t.matrix), at),
            _ => (t.matrix, (self.x, self.y)),
        };
        if t.hides_back && m.shows_back() {
            return Inner::Gone;
        }
        let back = m.back().and_then(|b| back_at(&b, at.0, at.1));
        match back {
            Some((x, y)) => Inner::Turned(Hit {
                all: self.all,
                found: self.found,
                layout: self.layout,
                x,
                y,
                space: Some((m, at)),
            }),
            None => Inner::Gone,
        }
    }

    /// Outside of what `clip-path` leaves of the element.
    fn cut_away(&self, n: NodeId) -> bool {
        let outline = self.layout.outlines.get(&n);
        outline.is_some_and(|o| !o.contains(self.x, self.y))
    }

    /// `b` and what is in it, with the positioned boxes and floats it
    /// paints over its ordinary content.
    fn stack(&self, b: &'a LayoutBox) -> Option<NodeId> {
        if let Some(n) = b.node {
            match self.inside(n) {
                Inner::Same => {}
                Inner::Gone => return None,
                Inner::Turned(h) => return h.layers(b),
            }
        }
        self.layers(b)
    }

    fn layers(&self, b: &'a LayoutBox) -> Option<NodeId> {
        if b.node.is_some_and(|n| self.cut_away(n)) {
            return None;
        }
        let (mut floats, mut positioned) = (Vec::new(), Vec::new());
        self.collect(b, &mut floats, &mut positioned);
        positioned.sort_by_key(|(z, b)| (*z, self.layout.place(b)));
        let below = positioned.partition_point(|(z, _)| *z < 0);
        let (below, above) = positioned.split_at(below);
        let boxes =
            |list: &[(i32, &'a LayoutBox)]| list.iter().rev().find_map(|(_, b)| self.stack(b));
        boxes(above)
            .or_else(|| floats.iter().rev().find_map(|b| self.stack(b)))
            .or_else(|| self.flow(b))
            .or_else(|| boxes(below))
    }

    /// Content that is cut off or scrolled away can't be clicked.
    fn cut_off(&self, b: &LayoutBox) -> bool {
        b.node
            .and_then(|n| self.layout.clips.get(&n))
            .is_some_and(|r| !r.contains(self.x, self.y))
    }

    /// The floats and positioned boxes `b`'s stack paints on their own.
    fn collect(
        &self,
        b: &'a LayoutBox,
        floats: &mut Vec<&'a LayoutBox>,
        positioned: &mut Vec<(i32, &'a LayoutBox)>,
    ) {
        if self.cut_off(b) {
            return;
        }
        let layered = b.children.kids().iter().filter(|k| k.is_layered());
        for c in layered.map(|k| &**k.there()) {
            match c.layer {
                Layer::Normal => self.collect(c, floats, positioned),
                Layer::Float => floats.push(c),
                Layer::Positioned { z } => positioned.push((z, c)),
                Layer::Fixed { .. } => {}
            }
        }
    }

    /// `n`, unless clicks go through it.
    fn solid(&self, n: NodeId) -> Option<NodeId> {
        let n = (!self.layout.intangible.contains(&n)).then_some(n)?;
        let Some(found) = self.found else {
            return Some(n);
        };
        let mut found = found.borrow_mut();
        if !found.contains(&n) {
            found.push(n);
        }
        None
    }

    /// The ordinary content of `b`, and `b` itself.
    fn flow(&self, b: &LayoutBox) -> Option<NodeId> {
        let (x, y) = (self.x, self.y);
        let own = || {
            b.node
                .filter(|_| b.dims.border_box().contains(x, y))
                .and_then(|n| self.solid(n))
        };
        if self.cut_off(b) {
            return own();
        }
        // What is turned, or cut off, can be elsewhere.
        let turns = |n: Option<NodeId>| n.is_some_and(|n| self.layout.around.contains(&n));
        let ordinary = b.children.kids().iter().rev().filter(|k| {
            let c = k.arc();
            c.layer == Layer::Normal
                && (turns(c.node) || c.node.is_none() || k.is_at(y) || self.all)
        });
        if let Some(n) = ordinary.map(|k| k.there()).find_map(|c| self.flow(c)) {
            return Some(n);
        }
        for line in b.lines.iter().rev() {
            // Pictures that are turned can be anywhere.
            for f in line.fragments.iter().filter(|f| f.image_content.is_some()) {
                if let Inner::Turned(h) = self.inside(f.owner) {
                    if f.rect.contains(h.x, h.y) && !h.cut_away(f.owner) {
                        if let Some(n) = self.solid(f.owner) {
                            return Some(n);
                        }
                    }
                }
            }
            if y >= line.rect.y && y < line.rect.bottom() {
                let at = |f: &&crate::layout::Fragment| {
                    x >= f.rect.x
                        && x < f.rect.right()
                        && !self.layout.turned.contains_key(&f.owner)
                        && !self.cut_away(f.owner)
                };
                let hit = line.fragments.iter().rev().filter(at);
                if let Some(n) = hit.filter_map(|f| self.solid(f.owner)).next() {
                    return Some(n);
                }
                if self.found.is_some() {
                    // The elements in lines around those, from inside out.
                    let inner = line.inline_boxes.iter().rev();
                    for i in inner.filter(|i| i.rect.contains(x, y)) {
                        self.solid(i.node);
                    }
                }
            }
        }
        if b.marker.as_ref().is_some_and(|m| m.rect.contains(x, y)) {
            return b.node.and_then(|n| self.solid(n));
        }
        own()
    }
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
        cur = doc.flat_parent(n);
    }
    None
}
