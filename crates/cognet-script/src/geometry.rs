//! Where everything on a page is, for scripts that ask.

use cognet_engine::dom::{Document, NodeId};
use cognet_engine::layout::{Layer, LayoutBox, LayoutTree};
use cognet_engine::style::Styles;
use cognet_engine::Rendering;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// The outcome of a layout, as scripts see it.
#[derive(Clone, Debug)]
pub struct Geometry {
    /// Border boxes, in document coordinates: x, y, width, height. An
    /// element inside lines of text has the box around all its parts.
    pub rects: HashMap<NodeId, [f32; 4]>,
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
            fixed: HashSet::new(),
            scroll_max: r.layout.scrollers.iter().map(|s| (s.node, s.max)).collect(),
            height: r.layout.height,
            styles: r.styles.clone(),
            layout: r.layout.clone(),
        };
        if let Some(root) = &r.layout.root {
            g.add(root, false);
        }
        g
    }

    fn add(&mut self, b: &LayoutBox, fixed: bool) {
        let fixed = fixed || matches!(b.layer, Layer::Fixed { .. });
        if let Some(n) = b.node {
            let r = b.dims.border_box();
            self.rects.insert(n, [r.x, r.y, r.width, r.height]);
            if fixed {
                self.fixed.insert(n);
            }
        }
        for part in b.lines.iter().flat_map(|l| &l.inline_boxes) {
            let r = part.rect;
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
        for c in &b.children {
            self.add(c, fixed);
        }
    }
}
