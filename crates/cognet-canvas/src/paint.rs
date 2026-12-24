//! What shapes are filled with besides one colour: gradients, patterns and
//! pictures, worked out for every pixel they cover.

use crate::shape::Matrix;
use cognet_engine::css::values::Color;
use cognet_engine::image::Pixels;
use std::rc::Rc;

/// A part of the canvas in whole pixels: left, top, right, bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Area {
    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Area {
        Area { x0, y0, x1, y1 }
    }

    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    pub fn meet(&self, o: &Area) -> Area {
        Area {
            x0: self.x0.max(o.x0),
            y0: self.y0.max(o.y0),
            x1: self.x1.min(o.x1),
            y1: self.y1.min(o.y1),
        }
    }

    pub fn holds(&self, o: &Area) -> bool {
        o.x0 >= self.x0 && o.y0 >= self.y0 && o.x1 <= self.x1 && o.y1 <= self.y1
    }

    pub fn width(&self) -> usize {
        (self.x1 - self.x0).max(0) as usize
    }

    pub fn height(&self) -> usize {
        (self.y1 - self.y0).max(0) as usize
    }

    /// The whole pixels these sides touch.
    pub fn around(x0: f64, y0: f64, x1: f64, y1: f64) -> Area {
        let whole = |v: f64| v.clamp(-1e9, 1e9) as i32;
        Area {
            x0: whole(x0.floor()),
            y0: whole(y0.floor()),
            x1: whole(x1.ceil()),
            y1: whole(y1.ceil()),
        }
    }
}

/// A picture with premultiplied pixels.
pub type Picture = Pixels;

/// From pixels whose colours don't have their opacity in them yet.
pub fn from_straight(width: u32, height: u32, mut data: Vec<u8>) -> Picture {
    for p in data.as_chunks_mut::<4>().0 {
        premultiply(p);
    }
    Picture {
        width,
        height,
        data,
    }
}

pub fn premultiply(p: &mut [u8; 4]) {
    let a = p[3] as u32;
    if a != 255 {
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
}

pub fn straighten(p: &mut [u8; 4]) {
    let a = p[3] as u32;
    if a != 255 && a != 0 {
        for c in &mut p[..3] {
            *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Along {
    Line {
        from: (f64, f64),
        to: (f64, f64),
    },
    Circles {
        from: (f64, f64, f64),
        to: (f64, f64, f64),
    },
    Round {
        angle: f64,
        center: (f64, f64),
    },
}

/// How finely a gradient's colours are worked out.
const STEPS: usize = 1024;

#[derive(Clone, Debug)]
pub struct Gradient {
    along: Along,
    /// Its colours from one end to the other, premultiplied.
    colors: Vec<[u8; 4]>,
}

impl Gradient {
    pub fn new(along: Along, stops: &[(f64, Color)]) -> Gradient {
        let mut stops = stops.to_vec();
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut colors = Vec::new();
        if let (Some(first), Some(last)) = (stops.first(), stops.last()) {
            let mut at = 0;
            for i in 0..STEPS {
                let t = i as f64 / (STEPS - 1) as f64;
                while at < stops.len() && stops[at].0 <= t {
                    at += 1;
                }
                let c = if at == 0 {
                    first.1
                } else if at == stops.len() {
                    last.1
                } else {
                    let (a, b) = (stops[at - 1], stops[at]);
                    let k = (t - a.0) / (b.0 - a.0);
                    let mix = |p: u8, q: u8| (p as f64 + (q as f64 - p as f64) * k).round() as u8;
                    Color {
                        r: mix(a.1.r, b.1.r),
                        g: mix(a.1.g, b.1.g),
                        b: mix(a.1.b, b.1.b),
                        a: mix(a.1.a, b.1.a),
                    }
                };
                let mut p = [c.r, c.g, c.b, c.a];
                premultiply(&mut p);
                colors.push(p);
            }
        }
        Gradient { along, colors }
    }

    /// Whether it paints anything at all.
    fn is_nothing(&self) -> bool {
        self.colors.is_empty()
            || match self.along {
                Along::Line { from, to } => from == to,
                Along::Circles { from, to } => from == to,
                Along::Round { .. } => false,
            }
    }

    fn at(&self, t: f64) -> [u8; 4] {
        let i = (t.clamp(0.0, 1.0) * (STEPS - 1) as f64).round() as usize;
        self.colors[i]
    }

    /// Colours for `area` of the canvas; `back` leads from there to where
    /// the gradient was made.
    fn shade(&self, back: &Matrix, area: &Area, out: &mut [u8]) {
        if self.is_nothing() {
            return;
        }
        let row = area.width() * 4;
        if let Along::Line { from, to } = self.along {
            let d = (to.0 - from.0, to.1 - from.1);
            let k = (STEPS - 1) as f64 / (d.0 * d.0 + d.1 * d.1);
            let step = ((back.a * d.0 + back.b * d.1) * k) as f32;
            for (i, line) in out.chunks_exact_mut(row.max(4)).enumerate() {
                let y = (area.y0 + i as i32) as f64 + 0.5;
                let (px, py) = back.at(area.x0 as f64 + 0.5, y);
                let t = (((px - from.0) * d.0 + (py - from.1) * d.1) * k) as f32 + 0.5;
                let line = line.as_chunks_mut::<4>().0;
                if step == 0.0 {
                    line.fill(self.colors[(t as usize).min(STEPS - 1)]);
                    continue;
                }
                for (x, p) in line.iter_mut().enumerate() {
                    // A number too small or large for it becomes the nearest.
                    let at = (t + x as f32 * step) as u32 as usize;
                    *p = self.colors[at.min(STEPS - 1)];
                }
            }
            return;
        }
        for (i, line) in out.chunks_exact_mut(row.max(4)).enumerate() {
            let y = (area.y0 + i as i32) as f64 + 0.5;
            let (mut px, mut py) = back.at(area.x0 as f64 + 0.5, y);
            for p in line.as_chunks_mut::<4>().0 {
                if let Some(t) = self.place(px, py) {
                    *p = self.at(t);
                }
                px += back.a;
                py += back.b;
            }
        }
    }

    fn place(&self, x: f64, y: f64) -> Option<f64> {
        match self.along {
            Along::Line { from, to } => {
                let d = (to.0 - from.0, to.1 - from.1);
                Some(((x - from.0) * d.0 + (y - from.1) * d.1) / (d.0 * d.0 + d.1 * d.1))
            }
            Along::Circles { from, to } => {
                // The largest t whose circle goes through the point.
                let (cx, cy, cr) = (to.0 - from.0, to.1 - from.1, to.2 - from.2);
                let (px, py) = (x - from.0, y - from.1);
                let a = cx * cx + cy * cy - cr * cr;
                let b = px * cx + py * cy + from.2 * cr;
                let c = px * px + py * py - from.2 * from.2;
                let fits = |t: f64| from.2 + t * cr >= 0.0;
                if a.abs() < 1e-9 {
                    if b == 0.0 {
                        return None;
                    }
                    return Some(c / (2.0 * b)).filter(|t| fits(*t));
                }
                let root = b * b - a * c;
                if root < 0.0 {
                    return None;
                }
                let root = root.sqrt();
                let (p, q) = ((b + root) / a, (b - root) / a);
                let (hi, lo) = if p > q { (p, q) } else { (q, p) };
                [hi, lo].into_iter().find(|t| fits(*t))
            }
            Along::Round { angle, center } => {
                use std::f64::consts::TAU;
                let a = (y - center.1).atan2(x - center.0) - angle;
                Some((a / TAU).rem_euclid(1.0))
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Pattern {
    pub picture: Rc<Picture>,
    pub across: bool,
    pub down: bool,
    /// What `setTransform` gave it.
    pub matrix: Matrix,
}

#[derive(Clone, Debug)]
pub enum Style {
    Color(Color),
    Gradient(Rc<Gradient>),
    Pattern(Rc<Pattern>),
}

/// A picture or part of one, laid out by a matrix from its own pixels to the
/// canvas's.
pub struct Laid<'a> {
    pub picture: &'a Picture,
    /// The part to use: left, top, width, height in its pixels.
    pub part: [f64; 4],
    pub place: Matrix,
    pub smooth: bool,
}

/// One pixel between four, `fx` and `fy` in 256ths.
fn between(a: &[u8], b: &[u8], c: &[u8], d: &[u8], fx: u32, fy: u32) -> [u8; 4] {
    let mut out = [0; 4];
    let (gx, gy) = (256 - fx, 256 - fy);
    for k in 0..4 {
        let top = a[k] as u32 * gx + b[k] as u32 * fx;
        let low = c[k] as u32 * gx + d[k] as u32 * fx;
        out[k] = ((top * gy + low * fy + 0x8000) >> 16) as u8;
    }
    out
}

impl Laid<'_> {
    /// How many of the picture's pixels go into one of the canvas's.
    fn shrinks(&self) -> (f64, f64) {
        let m = &self.place;
        let (x, y) = (m.a.hypot(m.b), m.c.hypot(m.d));
        (1.0 / x.max(1e-6), 1.0 / y.max(1e-6))
    }

    /// The same made smaller first, if much smaller is asked for: picking
    /// single pixels out of many flickers.
    pub fn reduced(&self) -> Option<(Picture, [f64; 4], Matrix)> {
        let (sx, sy) = self.shrinks();
        let kx = (sx.floor() as usize).clamp(1, self.part[2].max(1.0) as usize);
        let ky = (sy.floor() as usize).clamp(1, self.part[3].max(1.0) as usize);
        if !self.smooth || kx < 2 && ky < 2 {
            return None;
        }
        let [x, y, w, h] = self.part;
        let whole = Area::around(x, y, x + w, y + h).meet(&Area::new(
            0,
            0,
            self.picture.width as i32,
            self.picture.height as i32,
        ));
        if whole.is_empty() {
            return None;
        }
        let (sw, sh) = (whole.width(), whole.height());
        let (nw, nh) = (sw.div_ceil(kx), sh.div_ceil(ky));
        let mut data = vec![0u8; nw * nh * 4];
        let from = self.picture.width as usize * 4;
        let mut sums = vec![[0u32; 4]; nw];
        for (j, line) in data.chunks_exact_mut(nw * 4).enumerate() {
            sums.fill([0; 4]);
            let rows = j * ky..((j + 1) * ky).min(sh);
            let tall = rows.len() as u32;
            for r in rows {
                let at = (whole.y0 as usize + r) * from + whole.x0 as usize * 4;
                let src = &self.picture.data[at..at + sw * 4];
                for (sum, block) in sums.iter_mut().zip(src.chunks(kx * 4)) {
                    for p in block.as_chunks::<4>().0 {
                        for k in 0..4 {
                            sum[k] += p[k] as u32;
                        }
                    }
                }
            }
            for (i, (p, sum)) in line
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(&sums)
                .enumerate()
            {
                let wide = (sw - i * kx).min(kx) as u32;
                let n = wide * tall;
                *p = sum.map(|v| ((v + n / 2) / n) as u8);
            }
        }
        let (kx, ky) = (kx as f64, ky as f64);
        let (ox, oy) = (whole.x0 as f64, whole.y0 as f64);
        let part = [(x - ox) / kx, (y - oy) / ky, w / kx, h / ky];
        let place = self
            .place
            .after(&Matrix::moved(ox, oy))
            .after(&Matrix::scaled(kx, ky));
        let picture = Picture {
            width: nw as u32,
            height: nh as u32,
            data,
        };
        Some((picture, part, place))
    }

    /// The whole pixels that may be used.
    fn limits(&self) -> Area {
        let [x, y, w, h] = self.part;
        let all = Area::new(0, 0, self.picture.width as i32, self.picture.height as i32);
        Area::around(x + 1e-6, y + 1e-6, x + w - 1e-6, y + h - 1e-6).meet(&all)
    }

    /// Its pixels for `area` of the canvas, however it is turned.
    pub fn shade(&self, area: &Area, out: &mut [u8]) {
        let (Some(back), lim) = (self.place.inverse(), self.limits()) else {
            return;
        };
        if lim.is_empty() || area.is_empty() {
            return;
        }
        let pic = self.picture;
        let texel = |x: i32, y: i32| {
            let x = x.clamp(lim.x0, lim.x1 - 1) as usize;
            let y = y.clamp(lim.y0, lim.y1 - 1) as usize;
            let i = (y * pic.width as usize + x) * 4;
            &pic.data[i..i + 4]
        };
        for (i, line) in out.chunks_exact_mut(area.width() * 4).enumerate() {
            let y = (area.y0 + i as i32) as f64 + 0.5;
            let (mut u, mut v) = back.at(area.x0 as f64 + 0.5, y);
            for p in line.as_chunks_mut::<4>().0 {
                if self.smooth {
                    let (fu, fv) = (u - 0.5, v - 0.5);
                    let (x, y) = (fu.floor(), fv.floor());
                    let fx = ((fu - x) * 256.0) as u32;
                    let fy = ((fv - y) * 256.0) as u32;
                    let (x, y) = (x as i32, y as i32);
                    *p = between(
                        texel(x, y),
                        texel(x.saturating_add(1), y),
                        texel(x, y.saturating_add(1)),
                        texel(x.saturating_add(1), y.saturating_add(1)),
                        fx,
                        fy,
                    );
                } else {
                    p.copy_from_slice(texel(u.floor() as i32, v.floor() as i32));
                }
                u += back.a;
                v += back.b;
            }
        }
    }

    /// For one row of an upright picture: which pixels lie to the left and
    /// right of each of the canvas's from `from` on, and how far between.
    fn columns(
        at: f64,
        step: f64,
        from: i32,
        n: usize,
        lim: (i32, i32),
        smooth: bool,
    ) -> Vec<(u32, u32, u32)> {
        let keep = |x: i32| x.clamp(lim.0, lim.1 - 1) as u32;
        (0..n)
            .map(|i| {
                let u = (from as f64 + i as f64 + 0.5 - at) * step;
                if !smooth {
                    let x = keep(u.floor() as i32);
                    return (x, x, 0);
                }
                let u = u - 0.5;
                let x = u.floor();
                let f = ((u - x) * 256.0) as u32;
                let x = x as i32;
                (keep(x), keep(x.saturating_add(1)), f)
            })
            .collect()
    }

    /// The same for an upright picture, faster: calls `row` with each row of
    /// `area`.
    pub fn rows(&self, area: &Area, row: &mut dyn FnMut(i32, &[u8])) {
        let lim = self.limits();
        let m = &self.place;
        if lim.is_empty() || area.is_empty() || m.a == 0.0 || m.d == 0.0 {
            return;
        }
        let pic = self.picture;
        let wide = pic.width as usize * 4;
        let n = area.width();
        // Neither moved by part of a pixel nor scaled: the rows as they are.
        let near = |v: f64| (v - v.round()).abs() < 1.0 / 512.0;
        let exact = (m.a - 1.0).abs() < 1e-6 && (m.d - 1.0).abs() < 1e-6 && near(m.e) && near(m.f);
        if exact {
            let (dx, dy) = (m.e.round() as i32, m.f.round() as i32);
            let (from, to) = (area.x0 - dx, area.x1 - dx);
            if from >= lim.x0 && to <= lim.x1 {
                for y in area.y0..area.y1 {
                    let sy = (y - dy).clamp(lim.y0, lim.y1 - 1) as usize;
                    let at = sy * wide + from as usize * 4;
                    row(y, &pic.data[at..at + n * 4]);
                }
                return;
            }
        }
        let smooth = self.smooth && !exact;
        let cols = Laid::columns(m.e, 1.0 / m.a, area.x0, n, (lim.x0, lim.x1), smooth);
        let lines = Laid::columns(
            m.f,
            1.0 / m.d,
            area.y0,
            area.height(),
            (lim.y0, lim.y1),
            smooth,
        );
        let mut line = vec![0u8; n * 4];
        for (i, &(top, low, fy)) in lines.iter().enumerate() {
            let a = &pic.data[top as usize * wide..][..wide];
            let b = &pic.data[low as usize * wide..][..wide];
            for (p, &(l, r, fx)) in line.as_chunks_mut::<4>().0.iter_mut().zip(&cols) {
                let (l, r) = (l as usize * 4, r as usize * 4);
                *p = if fx == 0 && fy == 0 {
                    [a[l], a[l + 1], a[l + 2], a[l + 3]]
                } else {
                    between(
                        &a[l..l + 4],
                        &a[r..r + 4],
                        &b[l..l + 4],
                        &b[r..r + 4],
                        fx,
                        fy,
                    )
                };
            }
            row(area.y0 + i as i32, &line);
        }
    }
}

impl Pattern {
    fn shade(&self, back: &Matrix, area: &Area, smooth: bool, out: &mut [u8]) {
        let pic = &*self.picture;
        let Some(own) = self.matrix.inverse() else {
            return;
        };
        if pic.is_empty() || area.is_empty() {
            return;
        }
        let back = own.after(back);
        let (w, h) = (pic.width as i32, pic.height as i32);
        let texel = |x: i32, y: i32| -> [u8; 4] {
            let x = if self.across { x.rem_euclid(w) } else { x };
            let y = if self.down { y.rem_euclid(h) } else { y };
            if x < 0 || y < 0 || x >= w || y >= h {
                return [0; 4];
            }
            let i = (y as usize * w as usize + x as usize) * 4;
            [
                pic.data[i],
                pic.data[i + 1],
                pic.data[i + 2],
                pic.data[i + 3],
            ]
        };
        let near = |v: f64| (v - v.round()).abs() < 1.0 / 512.0;
        let whole = back.is_upright() && back.a == 1.0 && back.d == 1.0;
        let smooth = smooth && !(whole && near(back.e) && near(back.f));
        for (i, line) in out.chunks_exact_mut(area.width() * 4).enumerate() {
            let y = (area.y0 + i as i32) as f64 + 0.5;
            let (mut u, mut v) = back.at(area.x0 as f64 + 0.5, y);
            for p in line.as_chunks_mut::<4>().0 {
                *p = if smooth {
                    let (fu, fv) = (u - 0.5, v - 0.5);
                    let (x, y) = (fu.floor(), fv.floor());
                    let fx = ((fu - x) * 256.0) as u32;
                    let fy = ((fv - y) * 256.0) as u32;
                    let (x, y) = (x as i32, y as i32);
                    let (x1, y1) = (x.saturating_add(1), y.saturating_add(1));
                    between(
                        &texel(x, y),
                        &texel(x1, y),
                        &texel(x, y1),
                        &texel(x1, y1),
                        fx,
                        fy,
                    )
                } else {
                    texel((u + 1e-6).floor() as i32, (v + 1e-6).floor() as i32)
                };
                u += back.a;
                v += back.b;
            }
        }
    }
}

impl Style {
    /// Its colours for `area`; `back` leads from the canvas to where the
    /// shape was drawn.
    pub fn shade(&self, back: &Matrix, area: &Area, smooth: bool, out: &mut [u8]) {
        match self {
            Style::Color(c) => {
                let mut p = [c.r, c.g, c.b, c.a];
                premultiply(&mut p);
                for q in out.as_chunks_mut::<4>().0 {
                    *q = p;
                }
            }
            Style::Gradient(g) => g.shade(back, area, out),
            Style::Pattern(p) => p.shade(back, area, smooth, out),
        }
    }
}

const HALF: u32 = 0x00ff_00ff;

/// All four parts of a pixel by `k` 255ths, two at a time.
#[inline(always)]
fn times(p: u32, k: u32) -> u32 {
    let a = (p & HALF) * k + 0x0080_0080;
    let b = ((p >> 8) & HALF) * k + 0x0080_0080;
    let a = ((a + ((a >> 8) & HALF)) >> 8) & HALF;
    let b = (b + ((b >> 8) & HALF)) & !HALF;
    a | b
}

/// One pixel over another. The parts of `s` are never more than its opacity,
/// so nothing overflows; those of a broken picture are cut off.
#[inline(always)]
fn lay(d: &mut [u8; 4], s: u32) {
    let below = times(u32::from_le_bytes(*d), 255 - (s >> 24));
    let (a, over) = s.overflowing_add(below);
    if over {
        let (s, b) = (s.to_le_bytes(), below.to_le_bytes());
        *d = std::array::from_fn(|k| s[k].saturating_add(b[k]));
    } else {
        *d = a.to_le_bytes();
    }
}

/// Lay `src` over `dst`, both premultiplied, `src` at `alpha` in 256ths.
pub fn over(dst: &mut [u8], src: &[u8], alpha: u32) {
    let pairs = dst.as_chunks_mut::<4>().0.iter_mut();
    let pairs = pairs.zip(src.as_chunks::<4>().0);
    if alpha >= 256 {
        for (d, s) in pairs {
            match s[3] {
                255 => *d = *s,
                0 => {}
                _ => lay(d, u32::from_le_bytes(*s)),
            }
        }
        return;
    }
    let k = (alpha * 255 + 128) >> 8;
    for (d, s) in pairs {
        if s[3] != 0 {
            lay(d, times(u32::from_le_bytes(*s), k));
        }
    }
}

/// The same where each pixel is covered by its own share, in 256ths.
pub fn over_covered(dst: &mut [u8], src: &[u8], alpha: u32, cover: impl Iterator<Item = u32>) {
    let pairs = dst.as_chunks_mut::<4>().0.iter_mut();
    let pairs = pairs.zip(src.as_chunks::<4>().0);
    for ((d, s), c) in pairs.zip(cover) {
        let k = (alpha * c * 255 + 0x8000) >> 16;
        if s[3] != 0 && k != 0 {
            lay(d, times(u32::from_le_bytes(*s), k));
        }
    }
}
