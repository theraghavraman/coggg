//! Animations that nobody can see: those of boxes that are hidden, cut off
//! or far away from the part of the page that shows. While only such ones
//! run, the page needs no new pictures. Whenever that isn't certain, the
//! answer is that something may be seen.

use crate::animate::{Anim, Easing};
use crate::dom::{Document, NodeId};
use crate::layout::{Layer, LayoutBox, LayoutTree, Rect};
use crate::style::visual::{self, Em, Move};
use crate::style::{ComputedStyle, Position, Property, Styles};
use std::collections::HashSet;

/// Shadows, outlines and letters stick out of their boxes, but not further
/// than this.
const AROUND: f32 = 300.0;

/// Whether none of the animations that run can change what `view` shows (in
/// the page's coordinates), as long as nothing else happens.
pub fn all_unseen(doc: &Document, styles: &Styles, layout: &LayoutTree, view: Rect) -> bool {
    let motion = doc.motion.lock();
    let now = motion.now;
    let running: Vec<&Anim> = motion.anims.values().filter(|a| a.runs(now)).collect();
    let nodes: HashSet<NodeId> = running.iter().filter_map(|a| a.node).collect();
    let look = Look {
        doc,
        styles,
        layout,
        view,
        running: &running,
    };
    nodes.into_iter().all(|n| look.unseen(n))
}

struct Look<'a> {
    doc: &'a Document,
    styles: &'a Styles,
    layout: &'a LayoutTree,
    view: Rect,
    running: &'a [&'a Anim],
}

/// How far an animation can take a box from where it is laid out.
#[derive(Clone, Copy)]
struct Way {
    shift: f32,
    size: f32,
}

impl Look<'_> {
    fn of(&self, n: NodeId) -> impl Iterator<Item = &&Anim> {
        self.running.iter().filter(move |a| a.node == Some(n))
    }

    fn moves(&self, n: NodeId) -> bool {
        let frames = self.of(n).flat_map(|a| a.frames.iter());
        let mut names = frames.flat_map(|f| f.values.iter());
        names.any(|v| Property::from_name(&v.0).is_none_or(turns))
    }

    fn unseen(&self, n: NodeId) -> bool {
        // It isn't shown at all.
        let Some(st) = self.styles.get(n) else {
            return true;
        };
        let names = self.of(n).flat_map(|a| a.frames.iter());
        let names = names.flat_map(|f| f.values.iter().map(|v| v.0.as_str()));
        if names
            .map(Property::from_name)
            .any(|p| !p.is_some_and(stays_in_place))
        {
            return false;
        }
        self.hidden(n, st) || self.away(n, st)
    }

    /// All of it is invisible, and what animates it doesn't change that.
    fn hidden(&self, n: NodeId, st: &ComputedStyle) -> bool {
        // Layout leaves out what is only there for screen readers.
        let left_out = |s: &ComputedStyle| {
            s.visually_hidden().is_some() || s.visual.as_ref().is_some_and(|v| v.skips)
        };
        if st.visually_hidden().is_some() {
            return true;
        }
        let mut up = self.doc.flat_parent(n);
        while let Some(p) = up {
            let clear = |s: &ComputedStyle| s.opacity <= 0.0 || left_out(s);
            if self.styles.get(p).is_some_and(clear) {
                return true;
            }
            up = self.doc.flat_parent(p);
        }
        let shown = |n: &NodeId| self.styles.get(*n).is_some_and(|s| !s.invisible);
        st.invisible && !self.doc.flat_descendants(n).iter().any(shown)
    }

    /// It is, and stays, where nobody can see it.
    fn away(&self, n: NodeId, st: &ComputedStyle) -> bool {
        // The page's background is everywhere, however small its box is.
        if matches!(self.doc.tag(n), Some("html" | "body")) {
            return false;
        }
        let Some(b) = self.layout.find(n) else {
            return false;
        };
        // What is placed against a box further out isn't in this one.
        let apart = |k: &NodeId| match self.styles.get(*k).map(|s| s.position) {
            Some(Position::Fixed) => !st.holds_fixed(),
            Some(Position::Absolute) => !st.holds_fixed() && !st.is_positioned(),
            _ => false,
        };
        if (self.doc.flat_descendants(n).iter()).any(|k| *k != n && apart(k)) {
            return false;
        }
        let Some(mut at) = self.reach(b) else {
            return false;
        };
        if self.moves(n) {
            match self.anywhere(n, st, b, at) {
                Some(r) => at = r,
                None => return false,
            }
        } else if let Some(t) = self.layout.turned.get(&n) {
            at = t.matrix.around(at);
        }
        // Out through all it is in: that may cut it off or move it.
        let mut own = st;
        let mut up = self.doc.flat_parent(n);
        while let Some(p) = up {
            up = self.doc.flat_parent(p);
            let Some(ps) = self.styles.get(p) else {
                continue;
            };
            if self.moves(p) {
                return false;
            }
            let holds = match own.position {
                Position::Fixed => ps.holds_fixed(),
                Position::Absolute => ps.holds_fixed() || ps.is_positioned(),
                _ => true,
            };
            let page = matches!(self.doc.tag(p), Some("html" | "body"));
            if holds {
                own = ps;
                if let Some(c) = self.layout.clips.get(&p).filter(|_| !page) {
                    match at.intersection(c) {
                        Some(r) => at = r,
                        None => return true,
                    }
                }
            }
            if let Some(t) = self.layout.turned.get(&p) {
                at = t.matrix.pressed().around(at);
            }
        }
        // What is fixed doesn't scroll with the page.
        let view = match own.position {
            Position::Fixed => Rect::new(0.0, 0.0, self.view.width, self.view.height),
            _ => self.view,
        };
        let near = Rect::new(
            view.x - AROUND,
            view.y - AROUND,
            view.width + 2.0 * AROUND,
            view.height + 2.0 * AROUND,
        );
        let corners = [at.x, at.y, at.right(), at.bottom()];
        corners.iter().all(|v| v.is_finite()) && !at.intersects(&near)
    }

    /// Around a box and all that is in it. `None` if some of that may be
    /// anywhere.
    fn reach(&self, b: &LayoutBox) -> Option<Rect> {
        let mut all = b.dims.border_box();
        let mut free = false;
        b.walk(&mut |b| {
            free |= matches!(b.layer, Layer::Fixed { .. });
            if let Some(st) = b.node.and_then(|n| self.styles.get(n)) {
                free |= far_out(st);
            }
            all = all.union(&b.dims.border_box());
            for l in &b.lines {
                let parts = l.fragments.iter().map(|f| f.rect);
                for r in parts.chain(l.inline_boxes.iter().map(|i| i.rect)) {
                    all = all.union(&r);
                }
            }
            if let Some(m) = &b.marker {
                all = all.union(&m.rect);
            }
        });
        // What is turned in it can be larger, but not than this.
        let turned = |n: &NodeId| self.layout.turned.contains_key(n);
        let own = b.node;
        let more = !self.layout.turned.is_empty() && {
            let mut any = false;
            b.walk(&mut |b| any |= b.node != own && b.node.as_ref().is_some_and(turned));
            any
        };
        (!free && !more).then_some(all)
    }

    /// Around all places where its animations can take it.
    fn anywhere(&self, n: NodeId, st: &ComputedStyle, b: &LayoutBox, at: Rect) -> Option<Rect> {
        let v = st.visual.as_ref();
        let turned = self.layout.turned.get(&n);
        let mut up = self.doc.flat_parent(n).and_then(|p| self.styles.get(p));
        let eye = up.take().and_then(|s| s.visual.as_ref());
        if turned.is_some_and(|t| t.deep) || eye.is_some_and(|v| v.perspective.is_some() || v.deep)
        {
            return None;
        }
        let mut place = b.dims.border_box();
        let laid = |r: Rect| Rect::new(r.x - b.moved.0, r.y - b.moved.1, r.width, r.height);
        place = laid(place);
        let at = laid(at);
        let half = crate::style::Size::Percent(50.0);
        let origin = v.and_then(|v| v.origin.clone());
        let (ox, oy, _) = origin.unwrap_or((half.clone(), half, 0.0));
        let ox = place.x + ox.resolve(place.width)?;
        let oy = place.y + oy.resolve(place.height)?;
        let far = |a: f32, b: f32, o: f32| (a - o).abs().max((b - o).abs());
        let (dx, dy) = (far(at.x, at.right(), ox), far(at.y, at.bottom(), oy));
        let mut way = Way {
            shift: dx.hypot(dy),
            size: 1.0,
        };
        // What the style says without its animations, and with them.
        let own = self.styles.node(n)?;
        for s in [Some(&*own.computed), own.base.as_deref()] {
            if let Some(v) = s.and_then(|s| s.visual.as_ref()) {
                way.add(&v.before, place)?;
                way.add(&v.transform, place)?;
            }
        }
        let em = Em {
            own: st.font_size,
            root: self.root_font_size(),
        };
        for a in self.of(n) {
            if a.accumulates || goes_over(&a.timing.easing) {
                return None;
            }
            for f in a.frames.iter() {
                if goes_over(&f.easing) {
                    return None;
                }
                for (name, value) in &f.values {
                    let value = value.trim().to_ascii_lowercase();
                    match name.as_str() {
                        "transform" => way.add(&visual::parse_transform(&value, em)?, place)?,
                        "translate" | "scale" | "rotate" if value != "none" => {
                            way.add(&[visual::single_move(name, &value, em)?], place)?
                        }
                        _ => {}
                    }
                }
            }
        }
        let r = way.shift * way.size;
        Some(Rect::new(ox - r, oy - r, 2.0 * r, 2.0 * r))
    }

    fn root_font_size(&self) -> f32 {
        let root = self.doc.document_element();
        let root = root.and_then(|r| self.styles.get(r));
        root.map_or(16.0, |r| r.font_size)
    }
}

impl Way {
    /// These moves come on top of the others. `None` for those that can
    /// take it anywhere.
    fn add(&mut self, moves: &[Move], at: Rect) -> Option<()> {
        for m in moves {
            match m {
                Move::Translate(x, y, _) => {
                    self.shift += x.resolve(at.width)?.abs() + y.resolve(at.height)?.abs();
                }
                Move::Scale(x, y, _) => self.size *= x.abs().max(y.abs()).max(1.0),
                Move::Rotate(..) => {}
                Move::Skew(..) | Move::Matrix(_) | Move::Perspective(_) => return None,
            }
        }
        Some(())
    }
}

/// Whether the way from one step to the next leaves what is between them.
fn goes_over(e: &Easing) -> bool {
    let out = |v: f64| !(0.0..=1.0).contains(&v);
    match e {
        Easing::Cubic([_, a, _, b]) => out(*a) || out(*b),
        Easing::Points(all) => all.iter().any(|p| out(p.1)),
        Easing::Linear | Easing::Steps(..) => false,
    }
}

fn turns(p: Property) -> bool {
    use Property::*;
    matches!(p, Transform | Translate | Rotate | Scale)
}

/// Properties that change nothing outside of the box, or only take it
/// elsewhere.
fn stays_in_place(p: Property) -> bool {
    use Property::*;
    turns(p)
        || matches!(
            p,
            Opacity
                | Color
                | BackgroundColor
                | BackgroundPosition
                | BackgroundSize
                | BorderTopColor
                | BorderRightColor
                | BorderBottomColor
                | BorderLeftColor
                | ObjectPosition
        )
}

/// Whether what a box paints may reach further than [`AROUND`].
fn far_out(st: &ComputedStyle) -> bool {
    let text = st.text_shadow.iter().flat_map(|s| s.iter());
    let far = |s: &crate::style::effects::Shadow| {
        s.dx.abs().max(s.dy.abs()) + s.blur * 1.5 + s.spread.abs() > AROUND
    };
    let filters = st.visual.iter().flat_map(|v| v.filter.iter());
    st.box_shadow.iter().chain(text).any(far)
        || filters.map(|f| f.reach()).sum::<f32>() > AROUND
        || st.font_size > AROUND
}
