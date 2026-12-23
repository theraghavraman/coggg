//! Lines no wider than a pixel, drawn directly: how much of each pixel they
//! cover is worked out along the line, a row or column at a time.

use tiny_skia::{Path, PathSegment};

type Pt = (f32, f32);

/// Curves as straight pieces, and all of a path as such.
pub fn pieces(path: &Path, mut line: impl FnMut(Pt, Pt)) {
    let p = |p: tiny_skia::Point| (p.x, p.y);
    let (mut pen, mut start) = ((0.0, 0.0), (0.0, 0.0));
    // As many pieces as keep each within a fraction of a pixel.
    let count = |bend: f32| ((bend.abs().sqrt() * 1.6).ceil() as usize).clamp(1, 200);
    for s in path.segments() {
        match s {
            PathSegment::MoveTo(a) => {
                pen = p(a);
                start = pen;
            }
            PathSegment::LineTo(a) => {
                line(pen, p(a));
                pen = p(a);
            }
            PathSegment::QuadTo(a, b) => {
                let (o, a, b) = (pen, p(a), p(b));
                let n = count((o.0 - 2.0 * a.0 + b.0).hypot(o.1 - 2.0 * a.1 + b.1));
                for i in 1..=n {
                    let t = i as f32 / n as f32;
                    let u = 1.0 - t;
                    let at = |o: f32, a: f32, b: f32| u * u * o + 2.0 * u * t * a + t * t * b;
                    let q = (at(o.0, a.0, b.0), at(o.1, a.1, b.1));
                    line(pen, q);
                    pen = q;
                }
            }
            PathSegment::CubicTo(a, b, c) => {
                let (o, a, b, c) = (pen, p(a), p(b), p(c));
                let bend = (o.0 - 2.0 * a.0 + b.0).hypot(o.1 - 2.0 * a.1 + b.1)
                    + (a.0 - 2.0 * b.0 + c.0).hypot(a.1 - 2.0 * b.1 + c.1);
                let n = count(bend * 1.5);
                for i in 1..=n {
                    let t = i as f32 / n as f32;
                    let u = 1.0 - t;
                    let at = |o: f32, a: f32, b: f32, c: f32| {
                        u * u * u * o + 3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t * c
                    };
                    let q = (at(o.0, a.0, b.0, c.0), at(o.1, a.1, b.1, c.1));
                    line(pen, q);
                    pen = q;
                }
            }
            PathSegment::Close => {
                line(pen, start);
                pen = start;
            }
        }
    }
}

/// One straight line, `width` wide and `more` longer at each end: calls `put`
/// with pixels between (0, 0) and `size` and how much of them it covers.
pub fn line(
    (a, b): (Pt, Pt),
    width: f32,
    more: f32,
    size: (i32, i32),
    mut put: impl FnMut(i32, i32, f32),
) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx.hypot(dy);
    if !len.is_finite() || len == 0.0 && more == 0.0 {
        return;
    }
    // Along the longer way: `u` goes there, `v` across.
    let steep = dy.abs() > dx.abs();
    let turn = |p: Pt| if steep { (p.1, p.0) } else { p };
    let (mut a, mut b) = (turn(a), turn(b));
    if a.0 > b.0 {
        std::mem::swap(&mut a, &mut b);
    }
    let run = b.0 - a.0;
    let slope = if run > 0.0 { (b.1 - a.1) / run } else { 0.0 };
    // One pixel along covers this much of the line, and it is that much
    // wider seen straight across.
    let lean = (1.0 + slope * slope).sqrt();
    let half = width * lean / 2.0;
    let (from, to) = (a.0 - more / lean, b.0 + more / lean);
    let (most_u, most_v) = if steep { (size.1, size.0) } else { size };
    let first = from.floor().max(0.0) as i32;
    let last = to.ceil().min(most_u as f32) as i32;
    for u in first..last {
        let along = (to.min(u as f32 + 1.0) - from.max(u as f32)).min(1.0);
        if along <= 0.0 {
            continue;
        }
        let v = a.1 + (u as f32 + 0.5 - a.0) * slope;
        let (low, high) = (v - half, v + half);
        let mut i = low.floor().max(0.0) as i32;
        let end = high.ceil().min(most_v as f32) as i32;
        while i < end {
            let c = (high.min(i as f32 + 1.0) - low.max(i as f32)) * along;
            if c > 0.0 {
                if steep {
                    put(i, u, c);
                } else {
                    put(u, i, c);
                }
            }
            i += 1;
        }
    }
}
