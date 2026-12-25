//! Where everything on a page is, for scripts that ask.

use coggg_engine::dom::{Document, NodeId};
use coggg_engine::layout::{Layer, LayoutBox, LayoutTree, Rect};
use coggg_engine::style::visual::Matrix;
use coggg_engine::style::Styles;
use coggg_engine::Rendering;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// The outcome of a layout, as scripts see it.
#[derive(Clone, Debug)]
pub struct Geometry {
    /// Border boxes, in document coordinates: x, y, width, height. An
    /// element inside lines of text has the box around all its parts.
    /// `transform` has been applied: it is the box around what is seen.
    pub rects: HashMap<NodeId, [f32; 4]>,
    /// The same without `transform`, where that is something else.
    pub laid: HashMap<NodeId, [f32; 4]>,
    /// Elements in a `position: fixed` box, whose place is in the window.
    pub fixed: HashSet<NodeId>,
    /// How far boxes that scroll can.
    pub scroll_max: HashMap<NodeId, f32>,
    /// The page's height.
    pub height: f32,
    pub styles: Arc<Styles>,
    pub layout: Arc<LayoutTree>,
}

/// Lays out a document that a script is changing; `None` if it can't.
#[derive(Clone)]
pub struct Measure(pub Rc<LayOut>);

type LayOut = dyn Fn(&mut Document) -> Option<Geometry>;

impl std::fmt::Debug for Measure {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Measure")
    }
}

impl Geometry {
    pub fn of(r: &Rendering) -> Geometry {
        let mut g = Geometry {
            rects: HashMap::new(),
            laid: HashMap::new(),
            fixed: HashSet::new(),
            scroll_max: r.layout.scrollers.iter().map(|s| (s.node, s.max)).collect(),
            height: r.layout.height,
            styles: r.styles.clone(),
            layout: r.layout.clone(),
        };
        if let Some(root) = &r.layout.root {
            g.add(root, false, None, (0.0, 0.0));
        }
        g
    }

    /// `with`: what the boxes around this one are turned by; `moved`: how far
    /// they have been moved.
    fn add(&mut self, b: &LayoutBox, fixed: bool, with: Option<Matrix>, moved: (f32, f32)) {
        let fixed = fixed || matches!(b.layer, Layer::Fixed { .. });
        let moved = (moved.0 + b.moved.0, moved.1 + b.moved.1);
        let layout = self.layout.clone();
        let turned = |n: NodeId, with: Option<Matrix>| match (layout.turned.get(&n), with) {
            (None, with) => with,
            (Some(t), None) => Some(t.matrix),
            (Some(t), Some(m)) if t.deep => Some(m.times(&t.matrix)),
            (Some(t), Some(m)) => Some(m.pressed().times(&t.matrix)),
        };
        let with = b.node.map_or(with, |n| turned(n, with));
        let mut nodes = Vec::new();
        if let Some(n) = b.node {
            nodes.push(n);
            let mut r = b.dims.border_box();
            // A box in several columns is there more than once.
            if let Some(o) = self
                .rects
                .get(&n)
                .filter(|_| !layout.turned.contains_key(&n))
            {
                r = r.union(&Rect::new(o[0], o[1], o[2], o[3]));
            }
            self.rects.insert(n, [r.x, r.y, r.width, r.height]);
            if fixed {
                self.fixed.insert(n);
            }
        }
        for part in b.lines.iter().flat_map(|l| &l.inline_boxes) {
            let r = part.rect;
            if !nodes.contains(&part.node) {
                nodes.push(part.node);
            }
            let all = self
                .rects
                .entry(part.node)
                .or_insert([r.x, r.y, r.width, r.height]);
            let (right, bottom) = (all[0] + all[2], all[1] + all[3]);
            all[0] = all[0].min(r.x);
            all[1] = all[1].min(r.y);
            all[2] = right.max(r.right()) - all[0];
            all[3] = bottom.max(r.bottom()) - all[1];
            if fixed {
                self.fixed.insert(part.node);
            }
        }
        for (i, n) in nodes.into_iter().enumerate() {
            let own = b.node.is_some() && i == 0;
            let with = if own { with } else { turned(n, with) };
            if with.is_none() && moved == (0.0, 0.0) {
                continue;
            }
            let Some(r) = self.rects.get_mut(&n) else {
                continue;
            };
            self.laid
                .insert(n, [r[0] - moved.0, r[1] - moved.1, r[2], r[3]]);
            if let Some(m) = with {
                let s = m.around(Rect::new(r[0], r[1], r[2], r[3]));
                *r = [s.x, s.y, s.width, s.height];
            }
        }
        for c in &b.children {
            self.add(c, fixed, with, moved);
        }
    }
}
