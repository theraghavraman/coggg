//! Comparing two layouts of the same page, for `COGGG_CHECK_QUICK=1`.

use super::{LayoutBox, LayoutTree, Rect};
use crate::display::{DisplayItem, DisplayList, Paint};
use crate::dom::{Document, NodeId};

/// Moving a box by a sum of many numbers comes out a little differently
/// than adding them up in its place.
const NEAR: f32 = 0.15;

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= NEAR.max(a.abs() * 2e-6) || a == b
}

fn rects(a: &Rect, b: &Rect) -> bool {
    near(a.x, b.x) && near(a.y, b.y) && near(a.width, b.width) && near(a.height, b.height)
}

impl LayoutTree {
    /// The first difference between this layout and `o`.
    pub fn differs(&self, o: &LayoutTree, doc: &Document) -> Option<String> {
        if let (Some(a), Some(b)) = (&self.root, &o.root) {
            if let Some(d) = boxes(a, b, doc) {
                return Some(d);
            }
        }
        if self.root.is_some() != o.root.is_some() {
            return Some("one has no boxes".into());
        }
        if !near(self.width, o.width) || !near(self.height, o.height) {
            let of = |t: &LayoutTree| format!("{} x {}", t.width, t.height);
            return Some(format!("the page is {} instead of {}", of(self), of(o)));
        }
        let name = |n: &NodeId| format!("{} ({})", doc.label(*n), n.0);
        for (n, a) in &o.images {
            let size = |i: &super::ImageLayoutInfo| (i.width, i.height, i.control.is_some());
            type Of = (f32, f32, bool);
            let same = |a: Of, b: Of| near(a.0, b.0) && near(a.1, b.1) && a.2 == b.2;
            match self.images.get(n) {
                None => return Some(format!("nothing is known of the picture {}", name(n))),
                Some(b) if !same(size(a), size(b)) => {
                    return Some(format!(
                        "{} is {:?} instead of {:?}",
                        name(n),
                        size(b),
                        size(a)
                    ))
                }
                _ => {}
            }
        }
        if let Some(n) = self.images.keys().find(|n| !o.images.contains_key(n)) {
            return Some(format!("{} is a picture no longer", name(n)));
        }
        // Written out in hundredths of a pixel.
        let track = |a: &String, b: &String| {
            let of = |s: &String| -> Vec<Result<f32, String>> {
                let one = |w: &str| w.trim_end_matches("px").parse().map_err(|_| w.to_string());
                s.split(' ').map(one).collect()
            };
            let (a, b) = (of(a), of(b));
            a.len() == b.len()
                && a.iter().zip(&b).all(|(a, b)| match (a, b) {
                    (Ok(a), Ok(b)) => near(*a, *b),
                    (a, b) => a == b,
                })
        };
        let same = self.tracks.len() == o.tracks.len()
            && self.tracks.iter().all(|(n, a)| {
                let b = o.tracks.get(n);
                b.is_some_and(|b| track(&a.0, &b.0) && track(&a.1, &b.1))
            });
        if !same {
            return Some(format!(
                "tracks: {:?} instead of {:?}",
                self.tracks, o.tracks
            ));
        }
        // Elements that a script has made and put nowhere have no place.
        let place = |t: &LayoutTree, i: usize| t.order.get(i).copied().unwrap_or(0);
        if (0..self.order.len().max(o.order.len())).any(|i| place(self, i) != place(o, i)) {
            return Some("elements are in another order".into());
        }
        if self.intangible != o.intangible {
            return Some("other elements are intangible".into());
        }
        if self.sticky != o.sticky || self.turned.len() != o.turned.len() {
            return Some("other boxes stick or are turned".into());
        }
        if self.outlines.len() != o.outlines.len() {
            return Some("other boxes have an outline".into());
        }
        for (n, r) in &o.clips {
            if !self.clips.get(n).is_some_and(|s| rects(s, r)) {
                return Some(format!("{} clips to {:?}", name(n), self.clips.get(n)));
            }
        }
        if self.clips.len() != o.clips.len() {
            return Some("too much is cut off".into());
        }
        if self.scrollers.len() != o.scrollers.len() {
            return Some("other boxes scroll".into());
        }
        for (a, b) in self.scrollers.iter().zip(&o.scrollers) {
            let of = |s: &super::Scroller| [s.offset, s.max, s.offset_x, s.min_x, s.max_x];
            let same = of(a).iter().zip(of(b)).all(|(a, b)| near(*a, b));
            if a.node != b.node || !rects(&a.rect, &b.rect) || !same {
                return Some(format!("{a:?} instead of {b:?}"));
            }
        }
        None
    }
}

impl DisplayList {
    /// The first difference between this list and `o`.
    pub fn differs(&self, o: &DisplayList) -> Option<String> {
        if (self.canvas, self.painted) != (o.canvas, o.painted) {
            return Some("another background".into());
        }
        for (a, b) in [(&self.items, &o.items), (&self.fixed, &o.fixed)] {
            if let Some((a, b)) = a.iter().zip(b).find(|(a, b)| !self.same_item(o, a, b)) {
                return Some(format!("{a:?} instead of {b:?}"));
            }
            if a.len() != b.len() {
                return Some(format!("{} items instead of {}", a.len(), b.len()));
            }
        }
        None
    }

    fn same_item(&self, o: &DisplayList, a: &DisplayItem, b: &DisplayItem) -> bool {
        // The numbers of round clips can differ, what they say can't.
        let rounds = |l: &DisplayList, i: &DisplayItem| -> Vec<(Rect, [f32; 4])> {
            let all = l.rounds_of(i.clip).into_iter();
            all.map(|r| &l.rounds[r as usize - 1])
                .map(|r| (r.rect, r.radii))
                .collect()
        };
        let clips = match (&a.clip, &b.clip) {
            (Some(x), Some(y)) => {
                let (p, q) = (rounds(self, a), rounds(o, b));
                rects(&x.rect, &y.rect)
                    && p.len() == q.len()
                    && p.iter()
                        .zip(&q)
                        .all(|(p, q)| rects(&p.0, &q.0) && p.1 == q.1)
            }
            (a, b) => a.is_none() && b.is_none(),
        };
        clips
            && a.node == b.node
            && rects(&a.bounds(), &b.bounds())
            && std::mem::discriminant(&a.paint) == std::mem::discriminant(&b.paint)
            && match (&a.paint, &b.paint) {
                (
                    Paint::Text {
                        x,
                        baseline,
                        text,
                        font,
                        color,
                    },
                    Paint::Text {
                        x: x2,
                        baseline: b2,
                        text: t2,
                        font: f2,
                        color: c2,
                    },
                ) => near(*x, *x2) && near(*baseline, *b2) && (text, font, color) == (t2, f2, c2),
                (Paint::Rect { color, .. }, Paint::Rect { color: c2, .. }) => color == c2,
                (
                    Paint::RoundedRect { radii, color, .. },
                    Paint::RoundedRect {
                        radii: r2,
                        color: c2,
                        ..
                    },
                ) => (radii, color) == (r2, c2),
                (
                    Paint::RoundedBorder {
                        radii,
                        widths,
                        color,
                        ..
                    },
                    Paint::RoundedBorder {
                        radii: r2,
                        widths: w2,
                        color: c2,
                        ..
                    },
                ) => (radii, widths, color) == (r2, w2, c2),
                (Paint::Begin(a), Paint::Begin(b)) => {
                    (a.opacity, &a.filters, a.blend) == (b.opacity, &b.filters, b.blend)
                        && a.matrix.is_some() == b.matrix.is_some()
                }
                _ => true,
            }
    }
}

fn boxes(a: &LayoutBox, b: &LayoutBox, doc: &Document) -> Option<String> {
    let name = |x: &LayoutBox| match x.node {
        Some(n) => format!("{} ({})", doc.label(n), n.0),
        None => {
            let all = x.lines.iter().flat_map(|l| &l.fragments);
            let text: String = all.map(|f| f.text.as_str()).collect();
            format!("a box without an element ({text:?})")
        }
    };
    let say = |what: String| Some(format!("{}: {what}", name(b)));
    if a.node != b.node || a.kind != b.kind {
        return say(format!("{} is in its place", name(a)));
    }
    // What is wrong inside says more than what comes of it outside.
    if a.children.len() == b.children.len() {
        let mut all = a.children.iter().zip(&b.children);
        if let Some(d) = all.find_map(|(a, b)| boxes(a, b, doc)) {
            return match b.node {
                Some(n) => Some(format!("{d}, in {} ({})", doc.label(n), n.0)),
                None => Some(d),
            };
        }
    }
    let (p, q) = (&a.dims, &b.dims);
    let edges = |d: &super::Dimensions| {
        [d.padding, d.border, d.margin].map(|e| [e.top, e.right, e.bottom, e.left])
    };
    let same = edges(p)
        .iter()
        .flatten()
        .zip(edges(q).iter().flatten())
        .all(|(a, b)| near(*a, *b));
    if !rects(&p.content, &q.content) || !same {
        return say(format!("{p:?} instead of {q:?}"));
    }
    if a.layer != b.layer || a.cut != b.cut || a.border_colors != b.border_colors {
        return say(format!("layer {:?} instead of {:?}", a.layer, b.layer));
    }
    let offs = [a.stuck.0, a.stuck.1, a.moved.0, a.moved.1];
    let ofs = [b.stuck.0, b.stuck.1, b.moved.0, b.moved.1];
    if !offs.iter().zip(&ofs).all(|(a, b)| near(*a, *b)) {
        return say(format!("moved by {offs:?} instead of {ofs:?}"));
    }
    if a.marker.is_some() != b.marker.is_some() {
        return say("its marker".into());
    }
    if let (Some(x), Some(y)) = (&a.marker, &b.marker) {
        if x.text != y.text || !rects(&x.rect, &y.rect) || x.color != y.color || x.font != y.font {
            return say(format!("marker {x:?} instead of {y:?}"));
        }
    }
    if a.lines.len() != b.lines.len() {
        return say(format!(
            "{} lines instead of {}",
            a.lines.len(),
            b.lines.len()
        ));
    }
    for (x, y) in a.lines.iter().zip(&b.lines) {
        let mut same = rects(&x.rect, &y.rect)
            && near(x.baseline, y.baseline)
            && x.end == y.end
            && x.fragments.len() == y.fragments.len()
            && x.inline_boxes.len() == y.inline_boxes.len();
        same &= x.fragments.iter().zip(&y.fragments).all(|(f, g)| {
            (f.source, f.owner, &f.inline_path, &f.text)
                == (g.source, g.owner, &g.inline_path, &g.text)
                && (f.font, f.color, f.decoration, f.order)
                    == (g.font, g.color, g.decoration, g.order)
                && rects(&f.rect, &g.rect)
                && near(f.baseline, g.baseline)
        });
        let mut all = x.inline_boxes.iter().zip(&y.inline_boxes);
        same &= all.all(|(f, g)| f.node == g.node && rects(&f.rect, &g.rect));
        if !same {
            return say(format!("a line {x:?} instead of {y:?}"));
        }
    }
    if a.children.len() != b.children.len() {
        let of = |x: &LayoutBox| x.children.iter().map(name).collect::<Vec<_>>();
        return say(format!("has {:?} in it instead of {:?}", of(a), of(b)));
    }
    // Numbers in the notes are rounded: those can differ by the last digit.
    let words = |x: &LayoutBox| -> Vec<String> {
        let no_digits = |n: &String| {
            n.chars()
                .filter(|c| !c.is_ascii_digit() && *c != '.')
                .collect()
        };
        x.notes.iter().map(no_digits).collect()
    };
    if words(a) != words(b) {
        return say(format!("notes {:?} instead of {:?}", a.notes, b.notes));
    }
    None
}
