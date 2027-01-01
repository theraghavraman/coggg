//! The picture of the page is kept from one drawing to the next (4.0).
//!
//! What changed is found by comparing what there is to paint now with what
//! was painted last time. Only the parts of the picture where something is
//! different are drawn again, and when the page is scrolled, the rows that
//! stay in view are moved. What lies over the page and doesn't scroll with
//! it (fixed boxes, the selection, scroll bars) is drawn on top each time.

use super::paint::{end_of, Brush};
use super::*;
use coggg_engine::display::{DisplayItem, DisplayList};
use tiny_skia::Pixmap;

/// The page as it was drawn last.
pub(crate) struct Kept {
    pixmap: Pixmap,
    /// Where on the window it is, in screen pixels.
    at: (i32, i32),
    scale: f32,
    /// How far the page was scrolled, in screen pixels.
    scroll: (i32, i32),
    /// What could be seen of the page's list.
    seen: DisplayList,
}

/// More parts than this are drawn as fewer, larger ones.
const MOST_PARTS: usize = 8;
/// When so many things are different, the page is drawn anew.
const MOST_CHANGES: usize = 400;
/// How far ahead to look for something that comes next in both lists.
const AHEAD: usize = 24;

/// Part of the kept picture, in its pixels: left, top, right, bottom.
type Part = [i32; 4];

fn area(p: &Part) -> i64 {
    i64::from((p[2] - p[0]).max(0)) * i64::from((p[3] - p[1]).max(0))
}

fn around(a: &Part, b: &Part) -> Part {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

fn meet(a: &Part, b: &Part) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// An item, or a whole group.
type Unit = std::ops::Range<usize>;

fn units(items: &[DisplayItem]) -> Vec<Unit> {
    let mut all = Vec::new();
    let mut i = 0;
    while i < items.len() {
        let from = i;
        i += 1;
        if matches!(items[from].paint, Paint::Begin(_)) {
            i = (end_of(items, i) + 1).min(items.len());
        }
        all.push(from..i);
    }
    all
}

/// Whether it can look different though the list is the same: moving
/// pictures, canvases, films and pages in frames.
fn is_live(items: &[DisplayItem]) -> bool {
    items.iter().any(|i| match &i.paint {
        Paint::Frame { .. } | Paint::Controls { .. } => true,
        Paint::Image { image, .. } => image.live.is_some() || !image.frames.is_empty(),
        _ => false,
    })
}

/// How far a group in it looks at what is around it (`backdrop-filter`).
fn looks_behind(items: &[DisplayItem]) -> Option<f32> {
    let behind = items.iter().filter_map(|i| match &i.paint {
        Paint::Begin(g) => g.behind.as_ref(),
        _ => None,
    });
    behind
        .map(|(filters, ..)| filters.iter().map(|f| f.reach()).sum())
        .reduce(f32::max)
}

fn same_item(a: (&DisplayList, &DisplayItem), b: (&DisplayList, &DisplayItem)) -> bool {
    let (l, a) = a;
    let (m, b) = b;
    let paint = match (&a.paint, &b.paint) {
        (
            Paint::Image { rect, image },
            Paint::Image {
                rect: r2,
                image: i2,
            },
        ) => rect == r2 && std::sync::Arc::ptr_eq(image, i2),
        (a, b) => a == b,
    };
    let clip = match (a.clip, b.clip) {
        (None, None) => true,
        (Some(c), Some(d)) => {
            c.rect == d.rect && {
                let (p, q) = (l.rounds_of(a.clip), m.rounds_of(b.clip));
                let shape = |l: &DisplayList, n: u32| {
                    let r = &l.rounds[n as usize - 1];
                    (r.rect, r.radii)
                };
                p.len() == q.len() && p.iter().zip(&q).all(|(x, y)| shape(l, *x) == shape(m, *y))
            }
        }
        _ => false,
    };
    paint && clip && a.node == b.node
}

/// Where the two lists paint something else: what is in one of them only.
/// Nothing if that is too much to look at.
fn changes(old: &DisplayList, new: &DisplayList) -> Option<Vec<Rect>> {
    let (a, b) = (units(&old.items), units(&new.items));
    let same = |x: &Unit, y: &Unit| {
        x.len() == y.len()
            && (old.items[x.clone()].iter())
                .zip(&new.items[y.clone()])
                .all(|(p, q)| same_item((old, p), (new, q)))
    };
    let start = a.iter().zip(&b).take_while(|(x, y)| same(x, y)).count();
    let (a, b) = (&a[start..], &b[start..]);
    let ends = a.iter().rev().zip(b.iter().rev());
    let end = ends.take_while(|(x, y)| same(x, y)).count();
    let (a, b) = (&a[..a.len() - end], &b[..b.len() - end]);
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if out.len() > MOST_CHANGES {
            return None;
        }
        let (x, y) = (a.get(i), b.get(j));
        if let (Some(x), Some(y)) = (x, y) {
            if same(x, y) {
                (i, j) = (i + 1, j + 1);
                continue;
            }
        }
        // The next thing that is in both.
        let near = |k: &usize| -> Option<(usize, usize)> {
            let gone = a.get(i + k).zip(y).is_some_and(|(x, y)| same(x, y));
            let come = x.zip(b.get(j + k)).is_some_and(|(x, y)| same(x, y));
            match (gone, come) {
                (true, _) => Some((*k, 0)),
                (_, true) => Some((0, *k)),
                _ => None,
            }
        };
        let (p, q) = match (x, y) {
            (Some(_), Some(_)) => (1..AHEAD).find_map(|k| near(&k)).unwrap_or((1, 1)),
            (Some(_), None) => (1, 0),
            _ => (0, 1),
        };
        out.extend(a[i..i + p].iter().map(|u| old.items[u.start].reach()));
        out.extend(b[j..j + q].iter().map(|u| new.items[u.start].reach()));
        (i, j) = (i + p, j + q);
    }
    Some(out)
}

/// Move the picture by so many pixels. What comes into view is left as it is.
fn shift(p: &mut Pixmap, dx: i32, dy: i32) {
    let (w, h) = (p.width() as i32, p.height() as i32);
    let row = |y: i32| (y * w * 4) as usize;
    let data = p.data_mut();
    let n = ((w - dx.abs()) * 4) as usize;
    let (from, to) = ((-dx).max(0) as usize * 4, dx.max(0) as usize * 4);
    let rows = 0..h - dy.abs();
    let mut one = |k: i32| {
        let (a, b) = match dy > 0 {
            true => (k, k + dy),
            false => (k - dy, k),
        };
        data.copy_within(row(a) + from..row(a) + from + n, row(b) + to);
    };
    match dy > 0 {
        true => rows.rev().for_each(&mut one),
        false => rows.for_each(&mut one),
    }
}

/// Copy the part `p` of `from`, which begins at `(x, y)` of `to`.
fn copy(from: &Pixmap, to: &mut Pixmap, (x, y): (i32, i32)) {
    let (fw, fh) = (from.width() as i32, from.height() as i32);
    let (tw, th) = (to.width() as i32, to.height() as i32);
    let (x0, x1) = (x.max(0), (x + fw).min(tw));
    if x0 >= x1 {
        return;
    }
    let n = ((x1 - x0) * 4) as usize;
    for r in 0..fh {
        if (0..th).contains(&(y + r)) {
            let a = ((r * fw + x0 - x) * 4) as usize;
            let b = (((y + r) * tw + x0) * 4) as usize;
            to.data_mut()[b..b + n].copy_from_slice(&from.data()[a..a + n]);
        }
    }
}

impl BrowserApp {
    /// Draw the part of the page that scrolls, as far as it isn't kept.
    /// `window` is what can be seen of it, `scroll` in screen pixels.
    pub(crate) fn draw_flow(
        &mut self,
        canvas: &mut Canvas,
        dl: &DisplayList,
        scroll: (i32, i32),
        brush: &mut Brush,
    ) {
        let s = canvas.scale;
        let window = brush.window;
        let edge = |v: f32| crate::canvas::snap(v * s) as i32;
        let at = (edge(window.x), edge(window.y));
        let size = (edge(window.right()) - at.0, edge(window.bottom()) - at.1);
        let old = self.kept.take();
        if size.0 <= 0 || size.1 <= 0 {
            return;
        }
        let (ox, oy) = (brush.ox, brush.oy);
        let shown = Rect::new(window.x - ox, window.y - oy, window.width, window.height);
        // What of the page's list can be seen now.
        let mut seen = DisplayList {
            items: Vec::new(),
            fixed: Vec::new(),
            rounds: dl.rounds.clone(),
            ..*dl
        };
        let mut i = 0;
        while i < dl.items.len() {
            let from = i;
            i += 1;
            if matches!(dl.items[from].paint, Paint::Begin(_)) {
                i = (end_of(&dl.items, i) + 1).min(dl.items.len());
            }
            let first = &dl.items[from];
            if !first.is_far(&shown) && first.reach().intersects(&shown) {
                seen.items.extend_from_slice(&dl.items[from..i]);
            }
        }
        let old = old.filter(|k| {
            let p = &k.pixmap;
            k.at == at
                && (p.width() as i32, p.height() as i32) == size
                && k.scale == s
                && k.seen.canvas == dl.canvas
        });
        let parts = old.as_ref().and_then(|k| {
            let by = (k.scroll.0 - scroll.0, k.scroll.1 - scroll.1);
            self.parts(k, &seen, by, brush, s)
        });
        let mut kept = match (old, parts) {
            (Some(mut k), Some(parts)) => {
                let by = (k.scroll.0 - scroll.0, k.scroll.1 - scroll.1);
                if by != (0, 0) {
                    shift(&mut k.pixmap, by.0, by.1);
                }
                for p in &parts {
                    let mut own = canvas.child((p[2] - p[0]) as u32, (p[3] - p[1]) as u32, s);
                    own.clear(rgb(0xffffff));
                    let (w, h) = own.logical_size();
                    let all = Rect::new(0.0, 0.0, w, h);
                    own.fill_rect(all, dl.canvas, all);
                    let (dx, dy) = ((at.0 + p[0]) as f32 / s, (at.1 + p[1]) as f32 / s);
                    let mut b = Brush {
                        ox: ox - dx,
                        oy: oy - dy,
                        window: all,
                        stretch: Some(1.0),
                        ..*brush
                    };
                    self.draw_items(&mut own, &seen, &seen.items, &mut b);
                    brush.next_frame = b.next_frame;
                    copy(&own.pixmap, &mut k.pixmap, (p[0], p[1]));
                    canvas.take_back(own);
                }
                self.drawn_parts = parts.iter().map(area).sum::<i64>() as u64;
                // A film or a page in a frame may show its next picture
                // between the two drawings, so only what stays still is
                // compared.
                if coggg_engine::checks_quick() && !is_live(&seen.items) {
                    self.draw_whole(canvas, &seen, brush);
                    check(&k.pixmap, &canvas.pixmap, at, &parts);
                }
                copy(&k.pixmap, &mut canvas.pixmap, at);
                k
            }
            (old, _) => {
                self.draw_whole(canvas, &seen, brush);
                self.drawn_parts = size.0 as u64 * size.1 as u64;
                let pixmap = match old {
                    Some(k) => k.pixmap,
                    None => match Pixmap::new(size.0 as u32, size.1 as u32) {
                        Some(p) => p,
                        None => return,
                    },
                };
                let mut k = Kept {
                    pixmap,
                    at,
                    scale: s,
                    scroll,
                    seen: DisplayList::default(),
                };
                copy(&canvas.pixmap, &mut k.pixmap, (-at.0, -at.1));
                k
            }
        };
        kept.scroll = scroll;
        kept.seen = seen;
        self.kept = Some(kept);
    }

    fn draw_whole(&mut self, canvas: &mut Canvas, dl: &DisplayList, brush: &mut Brush) {
        canvas.fill_rect(brush.window, dl.canvas, brush.window);
        brush.stretch = Some(1.0);
        self.draw_items(canvas, dl, &dl.items, brush);
        brush.stretch = None;
    }

    /// What of the kept picture has to be drawn again once it has moved by
    /// `by`, or nothing if that is about all of it.
    fn parts(
        &self,
        k: &Kept,
        new: &DisplayList,
        by: (i32, i32),
        brush: &Brush,
        s: f32,
    ) -> Option<Vec<Part>> {
        let (w, h) = (k.pixmap.width() as i32, k.pixmap.height() as i32);
        if by.0.abs() >= w || by.1.abs() >= h {
            return None;
        }
        let part = |r: Rect| -> Option<Part> {
            let x = |v: f32| (v + brush.ox) * s - k.at.0 as f32;
            let y = |v: f32| (v + brush.oy) * s - k.at.1 as f32;
            let p = [
                (x(r.x).floor() as i32 - 1).max(0),
                (y(r.y).floor() as i32 - 1).max(0),
                (x(r.right()).ceil() as i32 + 1).min(w),
                (y(r.bottom()).ceil() as i32 + 1).min(h),
            ];
            (area(&p) > 0).then_some(p)
        };
        let mut parts: Vec<Part> = Vec::new();
        parts.extend((by.1 > 0).then_some([0, 0, w, by.1]));
        parts.extend((by.1 < 0).then_some([0, h + by.1, w, h]));
        parts.extend((by.0 > 0).then_some([0, 0, by.0, h]));
        parts.extend((by.0 < 0).then_some([w + by.0, 0, w, h]));
        parts.extend(changes(&k.seen, new)?.into_iter().filter_map(part));
        let mut wide = Vec::new();
        for (list, now) in [(&k.seen, false), (new, true)] {
            for u in units(&list.items) {
                let r = list.items[u.start].reach();
                if is_live(&list.items[u.clone()]) {
                    parts.extend(part(r));
                }
                if let Some(e) = looks_behind(&list.items[u.clone()]).filter(|_| now) {
                    let r = Rect::new(r.x - e, r.y - e, r.width + 2.0 * e, r.height + 2.0 * e);
                    wide.extend(part(r));
                }
            }
        }
        // Parts that overlap, or are next to each other, are one.
        let mut i = 0;
        while i < parts.len() {
            let near = |j: &usize| {
                let (a, b) = (&parts[i], &parts[*j]);
                area(&around(a, b)) <= area(a) + area(b) + 4096
            };
            match (0..parts.len()).filter(|j| *j != i).find(near) {
                Some(j) => {
                    parts[i] = around(&parts[i], &parts[j]);
                    parts.swap_remove(j);
                    i = 0;
                }
                None => i += 1,
            }
        }
        while parts.len() > MOST_PARTS {
            let last = parts.pop()?;
            let more = |p: &Part| area(&around(p, &last)) - area(p);
            let best = parts.iter_mut().min_by_key(|p| more(p))?;
            *best = around(best, &last);
        }
        // A box that shows what is behind it, only blurred, is drawn as a
        // whole and in one part, or not at all.
        let mut again = true;
        while std::mem::take(&mut again) {
            for w in &wide {
                let (with, apart): (Vec<Part>, Vec<Part>) = parts.iter().partition(|p| meet(w, p));
                let all = with.iter().fold(*w, |a, p| around(&a, p));
                if !with.is_empty() && with != [all] {
                    parts = apart;
                    parts.push(all);
                    again = true;
                }
            }
        }
        let all: i64 = parts.iter().map(area).sum();
        (all * 10 < i64::from(w) * i64::from(h) * 8).then_some(parts)
    }
}

/// Whether the kept picture is as if all was drawn again. The edges of
/// slanted and round shapes may be a little lighter or darker: how they are
/// worked out depends on where the picture ends.
fn check(kept: &Pixmap, all: &Pixmap, at: (i32, i32), parts: &[Part]) {
    let (w, h) = (kept.width() as i32, kept.height() as i32);
    let mut edges = 0;
    for y in 0..h {
        for x in 0..w {
            let (Some(a), Some(b)) = (
                kept.pixel(x as u32, y as u32),
                all.pixel((x + at.0) as u32, (y + at.1) as u32),
            ) else {
                continue;
            };
            let far = a.red().abs_diff(b.red());
            let far = far.max(a.green().abs_diff(b.green()));
            let far = far.max(a.blue().abs_diff(b.blue()));
            edges += i32::from(far > 16);
            assert!(
                far < 100 && edges < 500 + w * h / 200,
                "quick drawing differs at {x}, {y}: {a:?} instead of {b:?}, parts {parts:?}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coggg_engine::display::{DisplayItem, Paint};

    #[test]
    fn a_film_or_a_frame_counts_as_live_and_a_box_does_not() {
        let item = |paint| DisplayItem {
            node: None,
            paint,
            clip: None,
        };
        let rect = Rect::new(0.0, 0.0, 320.0, 180.0);
        assert!(is_live(&[item(Paint::Frame { rect })]));
        assert!(is_live(&[item(Paint::Controls { rect })]));
        assert!(!is_live(&[]));
    }
}
