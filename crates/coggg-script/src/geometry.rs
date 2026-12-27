//! Where everything on a page is, for scripts that ask.

use coggg_engine::dom::{Document, NodeId};
use coggg_engine::layout::{Layer, LayoutBox, LayoutTree, Rect};
use coggg_engine::style::visual::Matrix;
use coggg_engine::style::Styles;
use coggg_engine::Rendering;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// Something about elements, by their numbers.
#[derive(Clone, Debug)]
pub struct ByNode<T>(Vec<Option<T>>);

impl<T> Default for ByNode<T> {
    fn default() -> ByNode<T> {
        ByNode(Vec::new())
    }
}

impl<T> ByNode<T> {
    pub fn get(&self, n: &NodeId) -> Option<&T> {
        self.0.get(n.0)?.as_ref()
    }

    fn get_mut(&mut self, n: &NodeId) -> Option<&mut T> {
        self.0.get_mut(n.0)?.as_mut()
    }

    fn insert(&mut self, n: NodeId, t: T) {
        if self.0.len() <= n.0 {
            self.0.resize_with(n.0 + 1, || None);
        }
        self.0[n.0] = Some(t);
    }
}

/// Where each element is.
#[derive(Clone, Debug, Default)]
pub struct Places {
    /// Border boxes, in document coordinates: x, y, width, height. An
    /// element inside lines of text has the box around all its parts.
    /// `transform` has been applied: it is the box around what is seen.
    pub rects: ByNode<[f32; 4]>,
    /// The same without `transform`, where that is something else.
    pub laid: ByNode<[f32; 4]>,
    /// Elements in a `position: fixed` box, whose place is in the window.
    pub fixed: HashSet<NodeId>,
}

/// The outcome of a layout, as scripts see it. The [`Places`] are looked up
/// in the layout when the first of them is asked for (4.0).
#[derive(Clone, Debug)]
pub struct Geometry {
    places: std::cell::OnceCell<Places>,
    /// How far boxes that scroll can.
    pub scroll_max: HashMap<NodeId, f32>,
    /// How far to the left (0 or less) and to the right.
    pub scroll_across: HashMap<NodeId, (f32, f32)>,
    /// The page's height and width.
    pub height: f32,
    pub width: f32,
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
        Geometry {
            places: Default::default(),
            scroll_max: r.layout.scrollers.iter().map(|s| (s.node, s.max)).collect(),
            scroll_across: (r.layout.scrollers.iter())
                .map(|s| (s.node, (s.min_x, s.max_x)))
                .collect(),
            height: r.layout.height,
            width: r.layout.width,
            styles: r.styles.clone(),
            layout: r.layout.clone(),
        }
    }
}

impl std::ops::Deref for Geometry {
    type Target = Places;
    fn deref(&self) -> &Places {
        self.places.get_or_init(|| {
            let mut all = Places::default();
            if let Some(root) = &self.layout.root {
                all.add(&self.layout, (root, (0.0, 0.0)), false, None, (0.0, 0.0));
            }
            all
        })
    }
}

impl Places {
    /// `by`: how far the box is from where it says it is; `with`: what the
    /// boxes around this one are turned by; `moved`: how far
    /// they have been moved.
    fn add(
        &mut self,
        layout: &LayoutTree,
        (b, by): (&LayoutBox, (f32, f32)),
        fixed: bool,
        with: Option<Matrix>,
        moved: (f32, f32),
    ) {
        let fixed = fixed || matches!(b.layer, Layer::Fixed { .. });
        let moved = (moved.0 + b.moved.0, moved.1 + b.moved.1);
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
            r.x += by.0;
            r.y += by.1;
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
            let r = Rect::new(r.x + by.0, r.y + by.1, r.width, r.height);
            if !nodes.contains(&part.node) {
                nodes.push(part.node);
            }
            if self.rects.get(&part.node).is_none() {
                self.rects.insert(part.node, [r.x, r.y, r.width, r.height]);
            }
            let Some(all) = self.rects.get_mut(&part.node) else {
                continue;
            };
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
        for k in b.children.kids() {
            let by = (by.0 + k.by().0, by.1 + k.by().1);
            self.add(layout, (k.arc(), by), fixed, with, moved);
        }
    }
}
