//! `transform` and its kin, after layout: they move and turn boxes without
//! changing the space these take.
//!
//! A box that only moves is really moved, with all that is in it, so that
//! everybody who asks where it is needs to know nothing else. Of one that is
//! turned or sized the layout keeps the matrix, and everything in it stays
//! where it was laid out: painting, clicking and measuring apply the matrix.

use super::{px, Dimensions, Layer, LayoutBox, LayoutTree, Rect};
use crate::dom::{Document, NodeId};
use crate::style::visual::{back_at, Matrix, Outline, RefBox};
use crate::style::Styles;
use std::collections::HashMap;

/// A box that is turned, sized or seen in perspective.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turned {
    /// From where the box was laid out to where it is seen, within the box
    /// around it.
    pub matrix: Matrix,
    /// It shares the space of its parent (`transform-style: preserve-3d`),
    /// instead of being painted onto it.
    pub deep: bool,
    /// Its children share its space.
    pub holds: bool,
    /// It can only be seen from the front.
    pub hides_back: bool,
}

/// The perspective that a box's parent looks at it with, and whether the
/// parent shares its space.
#[derive(Clone, Copy, Default)]
struct Above {
    view: Option<Matrix>,
    deep: bool,
}

struct Mover<'a> {
    styles: &'a Styles,
    turned: HashMap<NodeId, Turned>,
    outlines: HashMap<NodeId, Outline>,
    /// By how much which box was moved now, with all that is in it.
    moved: Vec<(NodeId, f32, f32)>,
}

impl Mover<'_> {
    fn matrix(&mut self, node: NodeId, rect: Rect, above: Above) -> Option<Matrix> {
        let st = self.styles.get(node)?;
        let v = st.visual.as_ref();
        let moves = v.is_some_and(|v| v.moves());
        if !moves {
            // Even one that isn't turned itself is seen in perspective when
            // its parent is deep.
            let holds = v.is_some_and(|v| v.deep) && above.view.is_some();
            if !above.deep && !holds {
                return None;
            }
        }
        let own = v.map_or(Matrix::ONE, |v| v.matrix(rect.width, rect.height));
        let m = Matrix::shift(rect.x, rect.y, 0.0)
            .times(&own)
            .times(&Matrix::shift(-rect.x, -rect.y, 0.0));
        Some(match above.view {
            Some(view) => view.times(&m),
            None => m,
        })
    }

    /// What the children of this box are seen with.
    fn view(&self, node: NodeId, rect: Rect) -> Above {
        let v = self.styles.get(node).and_then(|s| s.visual.as_ref());
        let Some(v) = v else {
            return Above::default();
        };
        let view = v.perspective.map(|d| {
            use crate::style::Size::Percent;
            let (x, y) = v
                .perspective_origin
                .clone()
                .unwrap_or((Percent(50.0), Percent(50.0)));
            let x = rect.x + x.resolve(rect.width).unwrap_or(0.0);
            let y = rect.y + y.resolve(rect.height).unwrap_or(0.0);
            Matrix::shift(x, y, 0.0)
                .times(&Matrix::seen_from(d))
                .times(&Matrix::shift(-x, -y, 0.0))
        });
        Above { view, deep: v.deep }
    }

    fn put(&mut self, node: NodeId, matrix: Matrix, above: Above) {
        let v = self.styles.get(node).and_then(|s| s.visual.as_ref());
        self.turned.insert(
            node,
            Turned {
                matrix,
                deep: above.deep,
                holds: v.is_some_and(|v| v.deep),
                hides_back: v.is_some_and(|v| v.hides_back),
            },
        );
    }

    fn go(&mut self, b: &mut LayoutBox, above: Above, around: super::Around) {
        let mut below = Above::default();
        if let Some(n) = b.node {
            let mut at = b.dims.border_box();
            at.x -= b.moved.0;
            at.y -= b.moved.1;
            let m = self.matrix(n, at, above);
            let whole = m.and_then(|m| m.only_moves()).filter(|_| {
                let v = self.styles.get(n).and_then(|s| s.visual.as_ref());
                !above.deep && v.is_none_or(|v| !v.deep)
            });
            if let (Some(m), None) = (m, whole) {
                self.put(n, m, above);
            }
            let to = whole.unwrap_or((0.0, 0.0));
            let (dx, dy) = (to.0 - b.moved.0, to.1 - b.moved.1);
            if dx != 0.0 || dy != 0.0 {
                b.translate(dx, dy);
                b.moved = to;
                self.moved.push((n, dx, dy));
            }
            if m.is_some()
                || self
                    .styles
                    .get(n)
                    .is_some_and(|s| s.makes_layer() || s.stacks)
            {
                if matches!(b.layer, Layer::Normal | Layer::Float) {
                    let z = self.styles.get(n).map_or(0, |s| s.level());
                    b.layer = Layer::Positioned { z };
                }
                b.notes.retain(|n| !n.starts_with(NOTE));
                match (m, whole) {
                    (Some(_), Some(_)) => b.notes.push(format!(
                        "{NOTE} it by ({}, {}) without changing the space it takes",
                        px(to.0),
                        px(to.1)
                    )),
                    (Some(m), None) if m != Matrix::ONE => b.notes.push(format!(
                        "{NOTE} it by {} without changing the space it takes",
                        m.css()
                    )),
                    _ => {}
                }
            }
            below = self.view(n, b.dims.border_box());
            if let Some(o) = outline(self.styles, n, &b.dims) {
                self.outlines.insert(n, o);
            }
        }
        for l in &b.lines {
            for f in &l.fragments {
                if f.image_content.is_some() {
                    let dims = Dimensions {
                        content: f.rect,
                        ..Default::default()
                    };
                    if let Some(o) = outline(self.styles, f.owner, &dims) {
                        self.outlines.insert(f.owner, o);
                    }
                    if let Some(m) = self.matrix(f.owner, f.rect, below) {
                        self.put(f.owner, m, below);
                    }
                }
            }
        }
        // What is seen in perspective is turned, too.
        let all = below.view.is_some() || below.deep;
        let which = match all {
            true => (0..b.children.len()).collect(),
            false => around.of(b),
        };
        for i in which {
            // Boxes without an element pass on what they are in.
            self.go(b.children.edit(i), below, around);
        }
    }
}

/// The shape that `clip-path` cuts out of a box.
fn outline(styles: &Styles, node: NodeId, dims: &Dimensions) -> Option<Outline> {
    let st = styles.get(node)?;
    let c = st.visual.as_ref()?.clip.as_ref()?;
    let bb = dims.border_box();
    let r = match c.of {
        RefBox::Border => bb,
        RefBox::Padding => dims.padding_box(),
        RefBox::Content => dims.content,
        RefBox::Margin => dims.margin_box(),
    };
    // The box's corners, grown or shrunk by how far the reference box is
    // from its border box (the larger of the two sides at each corner).
    let away = [
        (r.x - bb.x).max(r.y - bb.y),
        (bb.right() - r.right()).max(r.y - bb.y),
        (bb.right() - r.right()).max(bb.bottom() - r.bottom()),
        (r.x - bb.x).max(bb.bottom() - r.bottom()),
    ];
    let radii: [f32; 4] = std::array::from_fn(|i| {
        let own = st.border_radius[i]
            .resolve(bb.width)
            .unwrap_or(0.0)
            .max(0.0);
        if own > 0.0 {
            (own - away[i]).max(0.0)
        } else {
            0.0
        }
    });
    Some(c.outline_round(r.x, r.y, r.width, r.height, radii))
}

const NOTE: &str = "transform moves";

pub(super) fn apply(
    styles: &Styles,
    root: &mut LayoutBox,
    around: super::Around,
) -> (HashMap<NodeId, Turned>, HashMap<NodeId, Outline>) {
    let mut m = Mover {
        styles,
        turned: HashMap::new(),
        outlines: HashMap::new(),
        moved: Vec::new(),
    };
    m.go(root, Above::default(), around);
    (m.turned, m.outlines)
}

impl LayoutTree {
    /// These have to be looked at from now on when something moves.
    pub(crate) fn look_at(&mut self, doc: &Document, nodes: &std::collections::HashSet<NodeId>) {
        if nodes.iter().any(|n| !self.around.contains(n)) {
            let all = std::sync::Arc::make_mut(&mut self.around);
            for n in nodes {
                let mut at = Some(*n);
                while let Some(n) = at.filter(|n| all.insert(*n)) {
                    at = doc.flat_parent(n);
                }
            }
        }
    }

    /// Animations have changed how boxes are moved, and nothing else.
    pub(crate) fn move_again(&mut self, styles: &Styles) {
        let Some(root) = &mut self.root else { return };
        let mut m = Mover {
            styles,
            turned: HashMap::new(),
            outlines: HashMap::new(),
            moved: Vec::new(),
        };
        m.go(root, Above::default(), super::Around(&self.around));
        let (moved, turned) = (m.moved, m.turned);
        self.outlines = m.outlines;
        self.turned = turned;
        for (n, dx, dy) in moved {
            let Some(b) = root.find(n) else { continue };
            b.walk(&mut |b| {
                let Some(n) = b.node else { return };
                if let Some(r) = self.clips.get_mut(&n) {
                    r.x += dx;
                    r.y += dy;
                }
                if let Some(s) = self.scrollers.iter_mut().find(|s| s.node == n) {
                    s.rect.x += dx;
                    s.rect.y += dy;
                }
            });
        }
    }

    /// From where things in `node`'s box (with `own`, the box itself too)
    /// are laid out to where they are seen on the page. `None` if that is
    /// the same.
    pub fn matrix_of(&self, doc: &Document, node: NodeId, own: bool) -> Option<Matrix> {
        if self.turned.is_empty() {
            return None;
        }
        let mut all: Option<Matrix> = None;
        let mut at = if own {
            Some(node)
        } else {
            doc.flat_parent(node)
        };
        while let Some(n) = at {
            if let Some(t) = self.turned.get(&n) {
                let m = all.map_or(t.matrix, |a| t.matrix.times(&a));
                all = Some(if t.deep { m } else { m.pressed() });
            }
            at = doc.flat_parent(n);
        }
        all
    }

    /// The rectangle around what `rect`, laid out in `node`'s box, is seen
    /// as.
    pub fn seen(&self, doc: &Document, node: NodeId, rect: Rect) -> Rect {
        match self.matrix_of(doc, node, true) {
            Some(m) => m.around(rect),
            None => rect,
        }
    }

    /// Where a point of the page is among what was laid out in `node`'s box.
    pub fn unseen(&self, doc: &Document, node: NodeId, x: f32, y: f32) -> (f32, f32) {
        let m = self.matrix_of(doc, node, true).and_then(|m| m.back());
        m.and_then(|m| back_at(&m, x, y)).unwrap_or((x, y))
    }
}

impl Matrix {
    /// From a 3 × 3 matrix, row by row, as [`Matrix::back`] gives it.
    pub fn from_plane(p: &[f32; 9]) -> Matrix {
        let mut m = Matrix::ONE;
        for (i, at) in [0, 4, 12, 1, 5, 13, 3, 7, 15].into_iter().enumerate() {
            m.0[at] = p[i];
        }
        m
    }

    /// Flat again, as painted onto the page.
    pub fn pressed(&self) -> Matrix {
        let mut m = self.0;
        for i in [2, 6, 8, 9, 11, 14] {
            m[i] = 0.0;
        }
        m[10] = 1.0;
        Matrix(m)
    }

    /// The smallest rectangle around what becomes of `r`.
    pub fn around(&self, r: Rect) -> Rect {
        // What is behind the eye is cut off.
        let m = &self.0;
        let mut corners = Vec::with_capacity(8);
        let four = [
            (r.x, r.y),
            (r.right(), r.y),
            (r.right(), r.bottom()),
            (r.x, r.bottom()),
        ];
        let w = |p: (f32, f32)| m[3] * p.0 + m[7] * p.1 + m[15];
        const NEAR: f32 = 0.01;
        for i in 0..4 {
            let (a, b) = (four[i], four[(i + 1) % 4]);
            let (wa, wb) = (w(a), w(b));
            if wa >= NEAR {
                corners.push(a);
            }
            if (wa >= NEAR) != (wb >= NEAR) {
                let t = (NEAR - wa) / (wb - wa);
                corners.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            }
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in corners {
            let (x, y) = self.point(p.0, p.1);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        if x0 > x1 {
            return Rect::new(0.0, 0.0, 0.0, 0.0);
        }
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    /// How far from the eye the middle of `r` is: larger is nearer.
    pub fn depth(&self, r: Rect) -> f32 {
        let m = &self.0;
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        m[2] * x + m[6] * y + m[14]
    }
}
