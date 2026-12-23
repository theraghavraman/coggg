//! Paths, as scripts build them, and the matrix they go through.

use tiny_skia::{Path, PathBuilder};

/// `x' = a·x + c·y + e`, `y' = b·x + d·y + f`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Matrix {
    pub const ONE: Matrix = Matrix::new([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    pub const fn new(m: [f64; 6]) -> Matrix {
        let [a, b, c, d, e, f] = m;
        Matrix { a, b, c, d, e, f }
    }

    pub fn moved(x: f64, y: f64) -> Matrix {
        Matrix::new([1.0, 0.0, 0.0, 1.0, x, y])
    }

    pub fn scaled(x: f64, y: f64) -> Matrix {
        Matrix::new([x, 0.0, 0.0, y, 0.0, 0.0])
    }

    pub fn parts(&self) -> [f64; 6] {
        [self.a, self.b, self.c, self.d, self.e, self.f]
    }

    /// This matrix after `first`.
    pub fn after(&self, first: &Matrix) -> Matrix {
        let (m, n) = (self, first);
        Matrix {
            a: m.a * n.a + m.c * n.b,
            b: m.b * n.a + m.d * n.b,
            c: m.a * n.c + m.c * n.d,
            d: m.b * n.c + m.d * n.d,
            e: m.a * n.e + m.c * n.f + m.e,
            f: m.b * n.e + m.d * n.f + m.f,
        }
    }

    pub fn at(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    pub fn det(&self) -> f64 {
        self.a * self.d - self.b * self.c
    }

    pub fn inverse(&self) -> Option<Matrix> {
        let det = self.det();
        if !det.is_finite() || det.abs() < 1e-12 {
            return None;
        }
        let m = Matrix {
            a: self.d / det,
            b: -self.b / det,
            c: -self.c / det,
            d: self.a / det,
            e: (self.c * self.f - self.d * self.e) / det,
            f: (self.b * self.e - self.a * self.f) / det,
        };
        m.parts().iter().all(|v| v.is_finite()).then_some(m)
    }

    /// Neither turned nor slanted.
    pub fn is_upright(&self) -> bool {
        self.b.abs() < 1e-9 && self.c.abs() < 1e-9
    }

    pub(crate) fn skia(&self) -> tiny_skia::Transform {
        let [a, b, c, d, e, f] = self.parts().map(|v| v as f32);
        tiny_skia::Transform::from_row(a, b, c, d, e, f)
    }
}

type Pt = (f64, f64);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Seg {
    Move(Pt),
    Line(Pt),
    Quad(Pt, Pt),
    Cubic(Pt, Pt, Pt),
    Close,
}

/// Places further away than this are pulled closer: nothing shows there, and
/// the arithmetic of filling stays exact.
const FAR: f64 = 1e6;

/// Most pieces one path may have.
const MOST: usize = 4_000_000;

/// A path. Points are kept as they are after the matrix in force when they
/// were added.
#[derive(Clone, Debug, Default)]
pub struct Shape {
    segs: Vec<Seg>,
    /// Where the current part began, and where the pen is.
    start: Pt,
    pen: Option<Pt>,
}

fn near(p: Pt) -> Pt {
    (p.0.clamp(-FAR, FAR), p.1.clamp(-FAR, FAR))
}

impl Shape {
    pub fn is_empty(&self) -> bool {
        self.segs.is_empty()
    }

    fn push(&mut self, s: Seg) {
        if self.segs.len() < MOST {
            self.segs.push(s);
        }
    }

    pub fn move_to(&mut self, m: &Matrix, x: f64, y: f64) {
        let p = near(m.at(x, y));
        if let Some(Seg::Move(last)) = self.segs.last_mut() {
            *last = p;
        } else {
            self.push(Seg::Move(p));
        }
        self.start = p;
        self.pen = Some(p);
    }

    /// The pen, put down at `p` if it is nowhere yet.
    fn begin(&mut self, m: &Matrix, x: f64, y: f64) {
        match (self.pen, self.segs.last()) {
            (None, _) => self.move_to(m, x, y),
            // After a `close`, a new part starts where the last one did.
            (Some(p), Some(Seg::Close)) => self.push(Seg::Move(p)),
            _ => {}
        }
    }

    pub fn line_to(&mut self, m: &Matrix, x: f64, y: f64) {
        self.begin(m, x, y);
        let p = near(m.at(x, y));
        self.push(Seg::Line(p));
        self.pen = Some(p);
    }

    pub fn quad_to(&mut self, m: &Matrix, v: [f64; 4]) {
        self.begin(m, v[0], v[1]);
        let p = near(m.at(v[2], v[3]));
        self.push(Seg::Quad(near(m.at(v[0], v[1])), p));
        self.pen = Some(p);
    }

    pub fn cubic_to(&mut self, m: &Matrix, v: [f64; 6]) {
        self.begin(m, v[0], v[1]);
        let p = near(m.at(v[4], v[5]));
        let (a, b) = (near(m.at(v[0], v[1])), near(m.at(v[2], v[3])));
        self.push(Seg::Cubic(a, b, p));
        self.pen = Some(p);
    }

    pub fn close(&mut self) {
        if self.pen.is_some() && !matches!(self.segs.last(), Some(Seg::Close)) {
            self.push(Seg::Close);
            self.pen = Some(self.start);
        }
    }

    pub fn rect(&mut self, m: &Matrix, x: f64, y: f64, w: f64, h: f64) {
        self.move_to(m, x, y);
        self.line_to(m, x + w, y);
        self.line_to(m, x + w, y + h);
        self.line_to(m, x, y + h);
        self.close();
        self.move_to(m, x, y);
    }

    /// Radii are (across, down) for the corners from the top left, clockwise.
    pub fn round_rect(&mut self, m: &Matrix, r: [f64; 4], radii: [(f64, f64); 4]) {
        let [mut x, mut y, mut w, mut h] = r;
        let [mut tl, mut tr, mut br, mut bl] = radii;
        if w < 0.0 {
            (x, w) = (x + w, -w);
            std::mem::swap(&mut tl, &mut tr);
            std::mem::swap(&mut bl, &mut br);
        }
        if h < 0.0 {
            (y, h) = (y + h, -h);
            std::mem::swap(&mut tl, &mut bl);
            std::mem::swap(&mut tr, &mut br);
        }
        // Corners that don't fit all shrink alike.
        let fit = |have: f64, want: f64| if want > have { have / want } else { 1.0 };
        let k = fit(w, tl.0 + tr.0)
            .min(fit(w, bl.0 + br.0))
            .min(fit(h, tl.1 + bl.1))
            .min(fit(h, tr.1 + br.1));
        let [tl, tr, br, bl] = [tl, tr, br, bl].map(|c| (c.0 * k, c.1 * k));
        // How far the handles of a quarter circle reach.
        let o = 1.0 - 0.552_284_749_831;
        self.move_to(m, x + tl.0, y);
        self.line_to(m, x + w - tr.0, y);
        self.cubic_to(
            m,
            [x + w - tr.0 * o, y, x + w, y + tr.1 * o, x + w, y + tr.1],
        );
        self.line_to(m, x + w, y + h - br.1);
        self.cubic_to(
            m,
            [
                x + w,
                y + h - br.1 * o,
                x + w - br.0 * o,
                y + h,
                x + w - br.0,
                y + h,
            ],
        );
        self.line_to(m, x + bl.0, y + h);
        self.cubic_to(
            m,
            [x + bl.0 * o, y + h, x, y + h - bl.1 * o, x, y + h - bl.1],
        );
        self.line_to(m, x, y + tl.1);
        self.cubic_to(m, [x, y + tl.1 * o, x + tl.0 * o, y, x + tl.0, y]);
        self.close();
        self.move_to(m, x, y);
    }

    /// `arc` and `ellipse`: a line to where it begins, then the arc.
    pub fn ellipse(
        &mut self,
        m: &Matrix,
        center: Pt,
        radii: Pt,
        turn: f64,
        (from, to): (f64, f64),
        backwards: bool,
    ) {
        use std::f64::consts::TAU;
        let sweep = to - from;
        // Ends that meet after a whole turn, whichever way, are a circle.
        let rest = sweep.rem_euclid(TAU);
        let sweep = match backwards {
            _ if sweep == 0.0 => 0.0,
            false if sweep >= TAU || rest == 0.0 => TAU,
            true if sweep <= -TAU || rest == 0.0 => -TAU,
            false => rest,
            true => rest - TAU,
        };
        let (sin, cos) = turn.sin_cos();
        // The unit circle, put where the ellipse is.
        let place = Matrix::new([
            radii.0 * cos,
            radii.0 * sin,
            -radii.1 * sin,
            radii.1 * cos,
            center.0,
            center.1,
        ]);
        let first = place.at(from.cos(), from.sin());
        if self.pen.is_none() {
            self.move_to(m, first.0, first.1);
        } else {
            self.line_to(m, first.0, first.1);
        }
        let full = m.after(&place);
        self.unit_arc(&full, from, sweep);
    }

    /// Part of the unit circle, from the pen on.
    fn unit_arc(&mut self, m: &Matrix, from: f64, sweep: f64) {
        let n = (sweep.abs() / std::f64::consts::FRAC_PI_2 - 1e-9)
            .ceil()
            .max(0.0) as usize;
        if n == 0 {
            return;
        }
        let step = sweep / n as f64;
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        let mut a = from;
        for _ in 0..n {
            let b = a + step;
            let ((s0, c0), (s1, c1)) = (a.sin_cos(), b.sin_cos());
            self.cubic_to(
                m,
                [
                    c0 - k * s0,
                    s0 + k * c0,
                    c1 + k * s1,
                    s1 - k * c1,
                    c1,
                    s1,
                ],
            );
            a = b;
        }
    }

    pub fn arc_to(&mut self, m: &Matrix, p1: Pt, p2: Pt, r: f64) {
        self.begin(m, p1.0, p1.1);
        let pen = self.pen.unwrap_or_default();
        let Some(back) = m.inverse() else { return };
        let p0 = back.at(pen.0, pen.1);
        let (a, b) = ((p0.0 - p1.0, p0.1 - p1.1), (p2.0 - p1.0, p2.1 - p1.1));
        let (la, lb) = (a.0.hypot(a.1), b.0.hypot(b.1));
        let cross = a.0 * b.1 - a.1 * b.0;
        if la < 1e-9 || lb < 1e-9 || r == 0.0 || cross.abs() < 1e-9 * la * lb {
            self.line_to(m, p1.0, p1.1);
            return;
        }
        let (a, b) = ((a.0 / la, a.1 / la), (b.0 / lb, b.1 / lb));
        let half = ((a.0 * b.0 + a.1 * b.1).clamp(-1.0, 1.0)).acos() / 2.0;
        let along = r / half.tan();
        let (t0, t1) = (
            (p1.0 + a.0 * along, p1.1 + a.1 * along),
            (p1.0 + b.0 * along, p1.1 + b.1 * along),
        );
        let mid = (a.0 + b.0, a.1 + b.1);
        let lm = mid.0.hypot(mid.1);
        let out = r / half.sin();
        let c = (p1.0 + mid.0 / lm * out, p1.1 + mid.1 / lm * out);
        let from = (t0.1 - c.1).atan2(t0.0 - c.0);
        let to = (t1.1 - c.1).atan2(t1.0 - c.0);
        self.line_to(m, t0.0, t0.1);
        self.ellipse(m, c, (r, r), 0.0, (from, to), cross > 0.0);
    }

    /// All of `other`, through `m`.
    pub fn add(&mut self, other: &Shape, m: &Matrix) {
        let p = |p: Pt| near(m.at(p.0, p.1));
        for s in &other.segs {
            self.push(match *s {
                Seg::Move(a) => Seg::Move(p(a)),
                Seg::Line(a) => Seg::Line(p(a)),
                Seg::Quad(a, b) => Seg::Quad(p(a), p(b)),
                Seg::Cubic(a, b, c) => Seg::Cubic(p(a), p(b), p(c)),
                Seg::Close => Seg::Close,
            });
        }
        if let Some(pen) = other.pen {
            self.pen = Some(p(pen));
            self.start = p(other.start);
        }
    }

    pub(crate) fn letters(&mut self, m: &Matrix, segs: &[cognet_engine::webfont::Seg]) {
        use cognet_engine::webfont::Seg as L;
        for s in segs {
            let f = |v: f32| v as f64;
            match *s {
                L::Move(x, y) => self.move_to(m, f(x), f(y)),
                L::Line(x, y) => self.line_to(m, f(x), f(y)),
                L::Quad(a, b, x, y) => self.quad_to(m, [a, b, x, y].map(f)),
                L::Cubic(a, b, c, d, x, y) => self.cubic_to(m, [a, b, c, d, x, y].map(f)),
                L::Close => self.close(),
            }
        }
    }

    /// As the filling code wants it.
    pub(crate) fn path(&self) -> Option<Path> {
        let mut b = PathBuilder::with_capacity(self.segs.len(), self.segs.len() * 2);
        for s in &self.segs {
            let f = |p: Pt| (p.0 as f32, p.1 as f32);
            match *s {
                Seg::Move(p) => b.move_to(f(p).0, f(p).1),
                Seg::Line(p) => b.line_to(f(p).0, f(p).1),
                Seg::Quad(a, p) => b.quad_to(f(a).0, f(a).1, f(p).0, f(p).1),
                Seg::Cubic(a, c, p) => {
                    b.cubic_to(f(a).0, f(a).1, f(c).0, f(c).1, f(p).0, f(p).1)
                }
                Seg::Close => b.close(),
            }
        }
        b.finish()
    }

    /// The four sides, if it is one upright rectangle: left, top, right,
    /// bottom.
    pub(crate) fn as_rect(&self) -> Option<[f64; 4]> {
        let mut pts = [(0.0, 0.0); 5];
        let mut n = 0;
        for (i, s) in self.segs.iter().enumerate() {
            match *s {
                Seg::Move(p) if i == 0 => pts[0] = p,
                Seg::Line(p) if n < 4 => {
                    n += 1;
                    pts[n] = p;
                }
                Seg::Close if n >= 3 => {}
                // `rect` leaves the pen at its corner.
                Seg::Move(_) if i + 1 == self.segs.len() && n >= 3 => {}
                _ => return None,
            }
        }
        if n < 3 || n == 4 && pts[4] != pts[0] {
            return None;
        }
        let [a, b, c, d, _] = pts;
        let across = a.1 == b.1 && b.0 == c.0 && c.1 == d.1 && d.0 == a.0;
        let down = a.0 == b.0 && b.1 == c.1 && c.0 == d.0 && d.1 == a.1;
        (across || down).then(|| [a.0.min(c.0), a.1.min(c.1), a.0.max(c.0), a.1.max(c.1)])
    }

    /// Whether a point lies in it.
    pub fn contains(&self, x: f64, y: f64, even_odd: bool) -> bool {
        self.path()
            .is_some_and(|p| path_contains(&p, x, y, even_odd))
    }

    /// Straight lines and curves from a script's list, or from SVG's way of
    /// writing paths. What is wrong ends it, as SVG says.
    pub fn from_svg(d: &str) -> Shape {
        let mut s = Shape::default();
        svg(&mut s, d);
        s
    }
}

/// Counts how often the outline goes round the point.
pub(crate) fn path_contains(path: &Path, x: f64, y: f64, even_odd: bool) -> bool {
    use tiny_skia::PathSegment as S;
    let mut wind = 0i64;
    let mut on_edge = false;
    let mut line = |a: Pt, b: Pt| {
        let cross = (b.0 - a.0) * (y - a.1) - (x - a.0) * (b.1 - a.1);
        let within = |v: f64, p: f64, q: f64| v >= p.min(q) && v <= p.max(q);
        if cross == 0.0 && within(x, a.0, b.0) && within(y, a.1, b.1) {
            on_edge = true;
        }
        if a.1 <= y && b.1 > y && cross > 0.0 {
            wind += 1;
        } else if a.1 > y && b.1 <= y && cross < 0.0 {
            wind -= 1;
        }
    };
    let f = |p: tiny_skia::Point| (p.x as f64, p.y as f64);
    let (mut pen, mut start) = ((0.0, 0.0), (0.0, 0.0));
    for s in path.segments() {
        match s {
            S::MoveTo(p) => {
                line(pen, start);
                pen = f(p);
                start = pen;
            }
            S::LineTo(p) => {
                line(pen, f(p));
                pen = f(p);
            }
            S::QuadTo(a, p) => {
                let (p0, a, p) = (pen, f(a), f(p));
                for i in 1..=16 {
                    let t = i as f64 / 16.0;
                    let u = 1.0 - t;
                    let q = (
                        u * u * p0.0 + 2.0 * u * t * a.0 + t * t * p.0,
                        u * u * p0.1 + 2.0 * u * t * a.1 + t * t * p.1,
                    );
                    line(pen, q);
                    pen = q;
                }
            }
            S::CubicTo(a, b, p) => {
                let (p0, a, b, p) = (pen, f(a), f(b), f(p));
                for i in 1..=24 {
                    let t = i as f64 / 24.0;
                    let u = 1.0 - t;
                    let at = |p0: f64, a: f64, b: f64, p: f64| {
                        u * u * u * p0 + 3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t * p
                    };
                    let q = (at(p0.0, a.0, b.0, p.0), at(p0.1, a.1, b.1, p.1));
                    line(pen, q);
                    pen = q;
                }
            }
            S::Close => {
                line(pen, start);
                pen = start;
            }
        }
    }
    line(pen, start);
    on_edge || if even_odd { wind % 2 != 0 } else { wind != 0 }
}

/// Reads the numbers of an SVG path.
struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn blank(&mut self) {
        while matches!(self.b.get(self.at), Some(c) if c.is_ascii_whitespace() || *c == b',') {
            self.at += 1;
        }
    }

    fn command(&mut self) -> Option<u8> {
        self.blank();
        let c = *self.b.get(self.at)?;
        c.is_ascii_alphabetic().then(|| {
            self.at += 1;
            c
        })
    }

    fn more(&mut self) -> bool {
        self.blank();
        matches!(self.b.get(self.at), Some(b'0'..=b'9' | b'.' | b'+' | b'-'))
    }

    fn number(&mut self) -> Option<f64> {
        self.blank();
        let begin = self.at;
        let is = |at: usize, set: &[u8]| self.b.get(at).is_some_and(|c| set.contains(c));
        let mut at = begin + is(begin, b"+-") as usize;
        let digits = |mut at: usize| {
            while matches!(self.b.get(at), Some(b'0'..=b'9')) {
                at += 1;
            }
            at
        };
        at = digits(at);
        if is(at, b".") {
            at = digits(at + 1);
        }
        if is(at, b"eE") {
            let exp = at + 1 + is(at + 1, b"+-") as usize;
            let end = digits(exp);
            if end > exp {
                at = end;
            }
        }
        let text = std::str::from_utf8(&self.b[begin..at]).ok()?;
        let v = text.parse::<f64>().ok().filter(|v| v.is_finite())?;
        self.at = at;
        Some(v)
    }

    fn flag(&mut self) -> Option<bool> {
        self.blank();
        let c = *self.b.get(self.at)?;
        self.at += 1;
        match c {
            b'0' => Some(false),
            b'1' => Some(true),
            _ => None,
        }
    }

    fn numbers<const N: usize>(&mut self) -> Option<[f64; N]> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = self.number()?;
        }
        Some(out)
    }
}

fn svg(s: &mut Shape, d: &str) -> Option<()> {
    let one = &Matrix::ONE;
    let mut r = Reader {
        b: d.as_bytes(),
        at: 0,
    };
    let mut pen = (0.0, 0.0);
    let mut start = pen;
    // The last handle, for the smooth curves that go on from it.
    let mut handle: Option<(u8, Pt)> = None;
    let mut cmd = r.command()?;
    if !matches!(cmd, b'm' | b'M') {
        return None;
    }
    loop {
        let rel = cmd.is_ascii_lowercase();
        let base = if rel { pen } else { (0.0, 0.0) };
        let up = cmd.to_ascii_uppercase();
        let mut now = None;
        match up {
            b'M' => {
                let [x, y] = r.numbers()?;
                pen = (base.0 + x, base.1 + y);
                start = pen;
                s.move_to(one, pen.0, pen.1);
            }
            b'L' => {
                let [x, y] = r.numbers()?;
                pen = (base.0 + x, base.1 + y);
                s.line_to(one, pen.0, pen.1);
            }
            b'H' => {
                pen.0 = base.0 + r.number()?;
                s.line_to(one, pen.0, pen.1);
            }
            b'V' => {
                pen.1 = base.1 + r.number()?;
                s.line_to(one, pen.0, pen.1);
            }
            b'C' | b'S' => {
                let first = if up == b'C' {
                    let [x, y] = r.numbers()?;
                    (base.0 + x, base.1 + y)
                } else {
                    match handle {
                        Some((b'C', h)) => (2.0 * pen.0 - h.0, 2.0 * pen.1 - h.1),
                        _ => pen,
                    }
                };
                let [a, b, x, y] = r.numbers()?;
                let h = (base.0 + a, base.1 + b);
                pen = (base.0 + x, base.1 + y);
                now = Some((b'C', h));
                s.cubic_to(one, [first.0, first.1, h.0, h.1, pen.0, pen.1]);
            }
            b'Q' | b'T' => {
                let h = if up == b'Q' {
                    let [x, y] = r.numbers()?;
                    (base.0 + x, base.1 + y)
                } else {
                    match handle {
                        Some((b'Q', h)) => (2.0 * pen.0 - h.0, 2.0 * pen.1 - h.1),
                        _ => pen,
                    }
                };
                let [x, y] = r.numbers()?;
                pen = (base.0 + x, base.1 + y);
                now = Some((b'Q', h));
                s.quad_to(one, [h.0, h.1, pen.0, pen.1]);
            }
            b'A' => {
                let [rx, ry, turn] = r.numbers()?;
                let (large, sweep) = (r.flag()?, r.flag()?);
                let [x, y] = r.numbers()?;
                let to = (base.0 + x, base.1 + y);
                svg_arc(s, pen, (rx.abs(), ry.abs()), turn.to_radians(), large, sweep, to);
                pen = to;
            }
            b'Z' => {
                s.close();
                pen = start;
            }
            _ => return None,
        }
        handle = now;
        if up != b'Z' && r.more() {
            // More points after a move are lines.
            cmd = match cmd {
                b'm' => b'l',
                b'M' => b'L',
                c => c,
            };
            continue;
        }
        cmd = r.command()?;
    }
}

fn svg_arc(s: &mut Shape, from: Pt, r: Pt, turn: f64, large: bool, sweep: bool, to: Pt) {
    use std::f64::consts::TAU;
    let one = &Matrix::ONE;
    if from == to {
        return;
    }
    if r.0 == 0.0 || r.1 == 0.0 {
        s.line_to(one, to.0, to.1);
        return;
    }
    let (sin, cos) = turn.sin_cos();
    let half = ((from.0 - to.0) / 2.0, (from.1 - to.1) / 2.0);
    let p = (
        cos * half.0 + sin * half.1,
        -sin * half.0 + cos * half.1,
    );
    let (mut rx, mut ry) = r;
    let need = (p.0 / rx).powi(2) + (p.1 / ry).powi(2);
    if need > 1.0 {
        rx *= need.sqrt();
        ry *= need.sqrt();
    }
    let q = (rx * p.1).powi(2) + (ry * p.0).powi(2);
    let k = (((rx * ry).powi(2) - q) / q).max(0.0).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let c = (k * rx * p.1 / ry, -k * ry * p.0 / rx);
    let center = (
        cos * c.0 - sin * c.1 + (from.0 + to.0) / 2.0,
        sin * c.0 + cos * c.1 + (from.1 + to.1) / 2.0,
    );
    let a = ((p.1 - c.1) / ry).atan2((p.0 - c.0) / rx);
    let b = ((-p.1 - c.1) / ry).atan2((-p.0 - c.0) / rx);
    let mut by = b - a;
    if sweep && by < 0.0 {
        by += TAU;
    } else if !sweep && by > 0.0 {
        by -= TAU;
    }
    let place = Matrix::new([rx * cos, rx * sin, -ry * sin, ry * cos, center.0, center.1]);
    s.begin(one, from.0, from.1);
    s.unit_arc(&place, a, by);
}
