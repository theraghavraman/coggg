//! The boxes in a box (4.0).
//!
//! A box that is laid out again and comes out the same is not copied: old
//! and new layouts share it. That is why moving a box doesn't touch what is
//! in it, but only notes how far that has to move, too. Whoever looks at a
//! box finds it where it is: it is put there when it is first looked at.

use super::LayoutBox;
use std::sync::{Arc, Mutex, OnceLock};

/// A box and how far it is from where it says it is.
#[derive(Clone, Debug)]
pub struct Kid {
    b: Arc<LayoutBox>,
    by: (f32, f32),
    /// The box in its place, once somebody has asked for it.
    there: OnceLock<Arc<LayoutBox>>,
}

#[derive(Clone, Debug, Default)]
pub struct Kids(Vec<Kid>);

/// How far a box and all that is in it reach, whether something cuts it off
/// or not.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Most {
    pub left: f32,
    pub right: f32,
    pub bottom: f32,
    /// From where to where there is anything, the signs of lists included.
    pub seen: (f32, f32),
}

/// Where a box was put last, and the box put there.
type Seat = ((f32, f32), Arc<LayoutBox>);

/// What is known of a box as a whole once it is finished.
#[derive(Debug, Default)]
pub(crate) struct Whole {
    pub most: Option<Most>,
    /// Where it was put last, and the box as it is there.
    seat: Mutex<Option<Seat>>,
    /// The box with some notes more, or in another layer.
    more: Mutex<Option<More>>,
    /// How much text and how many boxes are in it.
    pub weight: usize,
    /// Something in it is painted apart from it: floats and positioned
    /// boxes.
    pub layered: bool,
    /// How it is painted. Shared with the same box in other places.
    pub paint: Arc<std::sync::OnceLock<Painted>>,
}

/// What a small box and all that is in it are painted with.
#[derive(Debug)]
pub(crate) struct Painted {
    /// Where the box was.
    pub at: (f32, f32),
    pub items: Vec<crate::display::DisplayItem>,
}

type More = (Vec<String>, Option<super::Layer>, Arc<LayoutBox>);

impl Clone for Whole {
    /// A copy is made to be changed.
    fn clone(&self) -> Whole {
        Whole::default()
    }
}

impl Kid {
    pub fn new(mut b: LayoutBox) -> Kid {
        let bb = b.dims.border_box();
        let mut m = Most {
            left: bb.x,
            right: bb.right(),
            bottom: bb.bottom(),
            seen: (bb.y, bb.bottom()),
        };
        let mut see = |from: f32, to: f32| {
            m.seen = (m.seen.0.min(from), m.seen.1.max(to));
        };
        for l in &b.lines {
            see(l.rect.y, l.rect.bottom());
        }
        if let Some(k) = &b.marker {
            see(k.rect.y, k.rect.bottom());
        }
        for k in &b.children.0 {
            if let Some(o) = k.b.whole.most {
                see(o.seen.0 + k.by.1, o.seen.1 + k.by.1);
            }
        }
        for l in &b.lines {
            let parts = l.fragments.iter().map(|f| f.rect);
            for r in parts.chain(l.inline_boxes.iter().map(|i| i.rect)) {
                m.left = m.left.min(r.x);
                m.right = m.right.max(r.right());
            }
            m.bottom = m.bottom.max(l.rect.bottom());
        }
        let parts = b
            .lines
            .iter()
            .map(|l| l.fragments.len() + l.inline_boxes.len());
        let mut weight = parts.sum::<usize>() + 1;
        let mut layered = false;
        for k in &b.children.0 {
            weight += k.b.whole.weight.max(1);
            layered |= k.b.whole.layered || k.b.layer != super::Layer::Normal;
            if let Some(o) = k.b.whole.most {
                m.left = m.left.min(o.left + k.by.0);
                m.right = m.right.max(o.right + k.by.0);
                m.bottom = m.bottom.max(o.bottom + k.by.1);
            }
        }
        b.whole = Whole {
            most: Some(m),
            seat: Mutex::default(),
            more: Mutex::default(),
            weight,
            layered,
            paint: Arc::default(),
        };
        Kid::shared(Arc::new(b), (0.0, 0.0))
    }

    pub fn shared(b: Arc<LayoutBox>, by: (f32, f32)) -> Kid {
        Kid {
            b,
            by,
            there: OnceLock::new(),
        }
    }

    /// The box in its place. What was put in the same place last time is the
    /// very same box again.
    pub fn there(&self) -> &Arc<LayoutBox> {
        if self.by == (0.0, 0.0) {
            return &self.b;
        }
        self.there.get_or_init(|| {
            let known = &self.b.whole;
            let mut seat = known.seat.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((at, b)) = &*seat {
                if *at == self.by {
                    return b.clone();
                }
            }
            let mut b = (*self.b).clone();
            b.whole = Whole {
                most: known.most,
                weight: known.weight,
                layered: known.layered,
                paint: known.paint.clone(),
                ..Whole::default()
            };
            b.translate(self.by.0, self.by.1);
            let b = Arc::new(b);
            *seat = Some((self.by, b.clone()));
            b
        })
    }

    pub fn arc(&self) -> &Arc<LayoutBox> {
        &self.b
    }

    pub fn by(&self) -> (f32, f32) {
        self.by
    }

    /// Whether something in it is painted apart from it.
    pub fn is_layered(&self) -> bool {
        self.b.whole.layered || self.b.layer != super::Layer::Normal
    }

    /// Whether anything in it is at this height, as long as nothing there is
    /// turned.
    pub fn is_at(&self, y: f32) -> bool {
        let y = y - self.by.1;
        let most = self.b.whole.most.as_ref();
        most.is_none_or(|m| y >= m.seen.0 - 1.0 && y <= m.seen.1 + 1.0)
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        self.by.0 += dx;
        self.by.1 += dy;
        self.there = OnceLock::new();
    }

    /// The box itself, in its place.
    pub fn into_box(self) -> LayoutBox {
        let mut b = Arc::try_unwrap(self.b).unwrap_or_else(|b| (*b).clone());
        if self.by != (0.0, 0.0) {
            b.translate(self.by.0, self.by.1);
        }
        b
    }

    /// Notes to add to the box, and the layer it is in. The same box with
    /// the same additions is the same again.
    pub fn add(&mut self, notes: Vec<String>, layer: Option<super::Layer>) {
        if notes.is_empty() && layer.is_none_or(|l| l == self.b.layer) {
            return;
        }
        let mut more = self.b.whole.more.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((n, l, b)) = &*more {
            if *n == notes && *l == layer {
                let b = b.clone();
                drop(more);
                self.b = b;
                return;
            }
        }
        let mut b = (*self.b).clone();
        b.notes.extend(notes.iter().cloned());
        b.layer = layer.unwrap_or(b.layer);
        let b = Kid::new(b).b;
        *more = Some((notes, layer, b.clone()));
        drop(more);
        self.b = b;
    }

    /// The box, to be changed.
    fn edit(&mut self) -> &mut LayoutBox {
        let by = std::mem::take(&mut self.by);
        self.there = OnceLock::new();
        let b = Arc::make_mut(&mut self.b);
        // What it will hold isn't known: that is said with the most care.
        b.whole = Whole {
            layered: true,
            ..Whole::default()
        };
        if by != (0.0, 0.0) {
            b.translate(by.0, by.1);
        }
        b
    }
}

impl Kids {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn push(&mut self, b: LayoutBox) {
        self.0.push(Kid::new(b));
    }

    pub fn push_kid(&mut self, k: Kid) {
        self.0.push(k);
    }

    pub fn truncate(&mut self, n: usize) {
        self.0.truncate(n);
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        for k in &mut self.0 {
            k.translate(dx, dy);
        }
    }

    pub fn translate_one(&mut self, i: usize, dx: f32, dy: f32) {
        self.0[i].translate(dx, dy);
    }

    /// A box that was changed is finished.
    pub fn done(&mut self, i: usize) {
        let k = self.0[i].clone();
        self.0[i] = Kid::new(k.into_box());
    }

    /// The boxes and how far each still has to move.
    pub fn kids(&self) -> &[Kid] {
        &self.0
    }

    /// The boxes of a finished layout, each in its place.
    pub fn iter(&self) -> Iter<'_> {
        Iter(self.0.iter())
    }

    pub fn first(&self) -> Option<&LayoutBox> {
        self.iter().next()
    }

    pub fn last(&self) -> Option<&LayoutBox> {
        self.iter().next_back()
    }

    /// One of the boxes, to be changed.
    pub fn edit(&mut self, i: usize) -> &mut LayoutBox {
        self.0[i].edit()
    }
}

pub struct Iter<'a>(std::slice::Iter<'a, Kid>);

impl<'a> Iterator for Iter<'a> {
    type Item = &'a LayoutBox;
    fn next(&mut self) -> Option<&'a LayoutBox> {
        self.0.next().map(|k| &**k.there())
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl DoubleEndedIterator for Iter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back().map(|k| &**k.there())
    }
}

impl ExactSizeIterator for Iter<'_> {}

impl<'a> IntoIterator for &'a Kids {
    type Item = &'a LayoutBox;
    type IntoIter = Iter<'a>;
    fn into_iter(self) -> Iter<'a> {
        self.iter()
    }
}

impl From<Vec<LayoutBox>> for Kids {
    fn from(v: Vec<LayoutBox>) -> Kids {
        Kids(v.into_iter().map(Kid::new).collect())
    }
}

impl FromIterator<LayoutBox> for Kids {
    fn from_iter<T: IntoIterator<Item = LayoutBox>>(iter: T) -> Kids {
        Kids(iter.into_iter().map(Kid::new).collect())
    }
}

impl Extend<LayoutBox> for Kids {
    fn extend<T: IntoIterator<Item = LayoutBox>>(&mut self, iter: T) {
        self.0.extend(iter.into_iter().map(Kid::new));
    }
}

impl From<Kids> for Vec<LayoutBox> {
    fn from(k: Kids) -> Vec<LayoutBox> {
        k.0.into_iter().map(Kid::into_box).collect()
    }
}

impl std::ops::Index<usize> for Kids {
    type Output = LayoutBox;
    fn index(&self, i: usize) -> &LayoutBox {
        self.0[i].there()
    }
}
