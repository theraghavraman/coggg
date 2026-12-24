//! Fills triangles: which pixels they cover, what the fragment shader makes
//! of these, and what becomes of what was there. The picture is cut into
//! strips that all of the processor's cores work through.

use crate::exec::{run, Patience};
use crate::ir::*;
use crate::tex::{compares, srgb_table, to_srgb, Bound, Texels};
use std::sync::Mutex;

/// Something to draw into. Row 0 is the lowest.
pub struct Target {
    pub width: usize,
    pub height: usize,
    /// 1, or 4 for smooth edges.
    pub samples: usize,
    pub colors: Vec<Option<Surface>>,
    pub depth: Option<Vec<f32>>,
    pub stencil: Option<Vec<u8>>,
}

pub struct Surface {
    pub texels: Texels,
    pub srgb: bool,
    /// Which of red, green, blue and alpha it has.
    pub has: [bool; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    pub func: u32,
    pub reference: u8,
    pub mask: u8,
    pub write: u8,
    /// If it fails, if the depth does, and if all is well.
    pub ops: [u32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blend {
    /// Of source and destination, for colours and for alpha.
    pub from: [u32; 2],
    pub to: [u32; 2],
    pub how: [u32; 2],
    pub color: [f32; 4],
}

#[derive(Clone, Debug)]
pub struct State {
    pub viewport: [i32; 4],
    pub range: [f32; 2],
    pub scissor: Option<[i32; 4]>,
    /// Whether front and back sides are left out.
    pub cull: [bool; 2],
    pub ccw: bool,
    pub depth: Option<(u32, bool)>,
    pub stencil: Option<[Face; 2]>,
    pub blend: Option<Blend>,
    pub mask: [bool; 4],
    pub offset: Option<[f32; 2]>,
    pub alpha_to_coverage: bool,
}

/// Corners after the vertex shader: for each `x, y, z, w` and then what goes
/// to the fragment shader.
pub struct Corners {
    pub stride: usize,
    pub data: Vec<f32>,
}

/// How the fragment shader gets what corners have.
pub struct Inputs {
    /// For each value: its column, and whether it is the last corner's.
    pub cols: Vec<(Col, bool)>,
    /// Where in a corner `gl_PointCoord` is, for points.
    pub point: Option<usize>,
}

struct Tri {
    /// `a x + b y + c` for each side, in 256ths of a pixel; not below 0
    /// inside.
    sides: [[i64; 3]; 3],
    /// The pixels it may cover: from, and up to.
    from: [i32; 2],
    to: [i32; 2],
    origin: [f32; 2],
    /// At the origin, and by how much more a pixel to the right and up.
    z: [f32; 3],
    w: [f32; 3],
    planes: usize,
    front: bool,
}

const SUB: f32 = 256.0;
/// Coordinates beyond this are cut off, in pixels.
const FAR: f32 = 8192.0;
const STRIP: usize = 16;

/// Where in a pixel its samples are, in 256ths.
const ONE: [[i64; 2]; 1] = [[128, 128]];
const FOUR: [[i64; 2]; 4] = [[96, 32], [224, 96], [32, 160], [160, 224]];

pub struct Job<'a> {
    pub state: &'a State,
    pub code: &'a Code,
    /// Its columns with constants and uniforms in place.
    pub ready: &'a [Column],
    pub textures: &'a [Option<Bound<'a>>],
    pub inputs: &'a Inputs,
    pub left: Patience,
}

/// Cut a triangle where it leaves what can be seen, and note what is left.
struct Setup<'a> {
    state: &'a State,
    corners: &'a Corners,
    clip: [i32; 4],
    tris: Vec<Tri>,
    planes: Vec<[f32; 3]>,
    flat: Vec<bool>,
}

/// Draw triangles, three corners each. Returns whether anything was drawn.
pub fn triangles(
    job: &Job,
    corners: &Corners,
    list: &[[u32; 3]],
    faces: bool,
    t: &mut Target,
) -> bool {
    let [vx, vy, vw, vh] = job.state.viewport;
    let mut clip = [
        vx.max(0),
        vy.max(0),
        (vx + vw).min(t.width as i32),
        (vy + vh).min(t.height as i32),
    ];
    if let Some([x, y, w, h]) = job.state.scissor {
        clip = [
            clip[0].max(x),
            clip[1].max(y),
            clip[2].min(x.saturating_add(w)),
            clip[3].min(y.saturating_add(h)),
        ];
    }
    if clip[0] >= clip[2] || clip[1] >= clip[3] {
        return false;
    }
    let mut s = Setup {
        state: job.state,
        corners,
        clip,
        tris: Vec::with_capacity(list.len()),
        planes: Vec::new(),
        flat: job.inputs.cols.iter().map(|c| c.1).collect(),
    };
    s.flat.resize(corners.stride - 4, false);
    for l in list {
        s.triangle(*l, faces);
    }
    if s.tris.is_empty() {
        return false;
    }
    let area = |t: &Tri| (t.to[0] - t.from[0]) as usize * (t.to[1] - t.from[1]) as usize;
    let work: usize = s.tris.iter().map(area).sum::<usize>() + s.tris.len() * 40;
    let from = s.tris.iter().map(|t| t.from[1]).min().unwrap_or(0) as usize / STRIP;
    let to = (s.tris.iter().map(|t| t.to[1]).max().unwrap_or(0) as usize).div_ceil(STRIP);
    // Which triangles each strip has to do with.
    let mut lists = vec![Vec::new(); to - from];
    for (i, t) in s.tris.iter().enumerate() {
        for l in
            &mut lists[t.from[1] as usize / STRIP - from..(t.to[1] as usize).div_ceil(STRIP) - from]
        {
            l.push(i as u32);
        }
    }
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let threads = cores
        .min(work * job.code.ops.len().max(20) / 2_000_000 + 1)
        .min(lists.len());
    let strips = t.strips(from, to);
    let next = Mutex::new(strips.into_iter().zip(lists));
    let work = || {
        let mut w = Work {
            job,
            s: &s,
            samples: 1,
            r: job.ready.to_vec(),
            quads: Vec::with_capacity(16),
            drawn: false,
            left: job.left,
        };
        loop {
            let Some((mut strip, list)) = next.lock().unwrap_or_else(|e| e.into_inner()).next()
            else {
                return w.drawn;
            };
            if w.left.look() {
                return w.drawn;
            }
            w.samples = strip.samples;
            w.strip(&list, &mut strip);
        }
    };
    if threads <= 1 {
        return work();
    }
    std::thread::scope(|scope| {
        let all: Vec<_> = (1..threads).map(|_| scope.spawn(work)).collect();
        let mut drawn = work();
        for t in all {
            drawn |= t.join().unwrap_or(false);
        }
        drawn
    })
}

impl Setup<'_> {
    fn triangle(&mut self, l: [u32; 3], faces: bool) {
        let n = self.corners.stride;
        let at = |i: u32| &self.corners.data[i as usize * n..(i as usize + 1) * n];
        let v = l.map(at);
        let out = |c: &[f32]| {
            let (x, y, z, w) = (c[0], c[1], c[2], c[3]);
            // Bits for each plane it is beyond; the sides only far out.
            let far = w * 16.0;
            (z < -w) as u32
                | ((z > w) as u32) << 1
                | ((w <= 1e-6) as u32) << 2
                | ((x < -far) as u32) << 3
                | ((x > far) as u32) << 4
                | ((y < -far) as u32) << 5
                | ((y > far) as u32) << 6
        };
        let sides = |c: &[f32]| {
            let (x, y, w) = (c[0], c[1], c[3]);
            (x < -w) as u32 | ((x > w) as u32) << 1 | ((y < -w) as u32) << 2 | ((y > w) as u32) << 3
        };
        if v.iter().any(|c| c[..4].iter().any(|x| !x.is_finite())) {
            return;
        }
        let o = v.map(out);
        if o[0] & o[1] & o[2] != 0
            || faces && v.iter().map(|c| sides(c)).fold(!0, |a, b| a & b) != 0
        {
            return;
        }
        let last = v[2].to_vec();
        if o[0] | o[1] | o[2] == 0 {
            let v = v.map(|c| c.to_vec());
            return self.put(&v[0], &v[1], &v[2], &last, faces);
        }
        let mut poly: Vec<Vec<f32>> = v.iter().map(|c| c.to_vec()).collect();
        let away: [&dyn Fn(&[f32]) -> f32; 7] = [
            &|c| c[3] - 1e-6,
            &|c| c[2] + c[3],
            &|c| c[3] - c[2],
            &|c| c[0] + 16.0 * c[3],
            &|c| 16.0 * c[3] - c[0],
            &|c| c[1] + 16.0 * c[3],
            &|c| 16.0 * c[3] - c[1],
        ];
        for f in away {
            let mut new = Vec::with_capacity(poly.len() + 1);
            for i in 0..poly.len() {
                let (a, b) = (&poly[i], &poly[(i + 1) % poly.len()]);
                let (da, db) = (f(a), f(b));
                if da >= 0.0 {
                    new.push(a.clone());
                }
                if (da >= 0.0) != (db >= 0.0) {
                    let t = da / (da - db);
                    new.push(a.iter().zip(b).map(|(a, b)| a + (b - a) * t).collect());
                }
            }
            poly = new;
            if poly.len() < 3 {
                return;
            }
        }
        for i in 1..poly.len() - 1 {
            self.put(&poly[0], &poly[i], &poly[i + 1], &last, faces);
        }
    }

    fn put(&mut self, a: &[f32], b: &[f32], c: &[f32], last: &[f32], faces: bool) {
        let [vx, vy, vw, vh] = self.state.viewport.map(|v| v as f32);
        let [near, far] = self.state.range;
        let v = [a, b, c];
        let iw = v.map(|c| 1.0 / c[3]);
        let x = [0, 1, 2].map(|i| (v[i][0] * iw[i] + 1.0) * 0.5 * vw + vx);
        let y = [0, 1, 2].map(|i| (v[i][1] * iw[i] + 1.0) * 0.5 * vh + vy);
        let z = [0, 1, 2].map(|i| (v[i][2] * iw[i] * (far - near) + far + near) * 0.5);
        if x.iter().chain(&y).any(|p| p.abs() > FAR * 4.0) {
            return;
        }
        let sub = |v: f32| (v * SUB).round_ties_even() as i64;
        let (px, py) = (x.map(sub), y.map(sub));
        let area = (px[1] - px[0]) * (py[2] - py[0]) - (px[2] - px[0]) * (py[1] - py[0]);
        if area == 0 {
            return;
        }
        let front = !faces || (area > 0) == self.state.ccw;
        if faces && self.state.cull[!front as usize] {
            return;
        }
        // Counter-clockwise from here on.
        let o: [usize; 3] = if area > 0 { [0, 1, 2] } else { [0, 2, 1] };
        let (px, py) = (o.map(|i| px[i]), o.map(|i| py[i]));
        let floor = |v: i64| (v >> 8) as i32;
        let from = [
            floor(px.into_iter().min().unwrap_or(0)),
            floor(py.into_iter().min().unwrap_or(0)),
        ];
        let to = [
            floor(px.into_iter().max().unwrap_or(0)) + 1,
            floor(py.into_iter().max().unwrap_or(0)) + 1,
        ];
        let from = [from[0].max(self.clip[0]), from[1].max(self.clip[1])];
        let to = [to[0].min(self.clip[2]), to[1].min(self.clip[3])];
        if from[0] >= to[0] || from[1] >= to[1] {
            return;
        }
        let sides = std::array::from_fn(|i| {
            let j = (i + 1) % 3;
            let (dx, dy) = (px[j] - px[i], py[j] - py[i]);
            // A pixel right on the line belongs to one of the two that share
            // it: the one below or to the left.
            let mine = dy < 0 || dy == 0 && dx > 0;
            let c = dy * px[i] - dx * py[i] - !mine as i64;
            [-dy, dx, c]
        });
        // How a value changes over the picture, from its three.
        let origin = [x[0], y[0]];
        let (x1, y1) = (x[1] - x[0], y[1] - y[0]);
        let (x2, y2) = (x[2] - x[0], y[2] - y[0]);
        let det = x1 * y2 - x2 * y1;
        if det == 0.0 {
            return;
        }
        let by = 1.0 / det;
        let plane = |v: [f32; 3]| {
            let (a, b) = (v[1] - v[0], v[2] - v[0]);
            [v[0], (a * y2 - b * y1) * by, (b * x1 - a * x2) * by]
        };
        let mut zp = plane(z);
        if let Some([factor, units]) = self.state.offset.filter(|_| faces) {
            zp[0] += zp[1].abs().max(zp[2].abs()) * factor + units / 16_777_216.0;
        }
        let planes = self.planes.len();
        for (k, flat) in self.flat.iter().enumerate() {
            let k = k + 4;
            self.planes.push(if *flat {
                [last[k], 0.0, 0.0]
            } else {
                plane([a[k] * iw[0], b[k] * iw[1], c[k] * iw[2]])
            });
        }
        self.tris.push(Tri {
            sides,
            from,
            to,
            origin,
            z: zp,
            w: plane(iw),
            planes,
            front,
        });
    }
}

/// Some rows of a target.
struct Strip<'a> {
    y: usize,
    rows: usize,
    width: usize,
    samples: usize,
    colors: Vec<Option<Part<'a>>>,
    depth: Option<&'a mut [f32]>,
    stencil: Option<&'a mut [u8]>,
}

struct Part<'a> {
    texels: Pixels<'a>,
    srgb: bool,
    has: [bool; 4],
}

enum Pixels<'a> {
    Byte(&'a mut [[u8; 4]]),
    Float(&'a mut [[f32; 4]]),
    Int(&'a mut [[u32; 4]]),
}

impl Target {
    fn strips(&mut self, from: usize, to: usize) -> Vec<Strip<'_>> {
        let (width, samples, height) = (self.width, self.samples, self.height);
        let one = STRIP * width * samples;
        let mut all: Vec<Strip> = (from..to)
            .map(|i| Strip {
                y: i * STRIP,
                rows: STRIP.min(height - i * STRIP),
                width,
                samples,
                colors: Vec::new(),
                depth: None,
                stencil: None,
            })
            .collect();
        if let Some(d) = &mut self.depth {
            for (s, d) in all.iter_mut().zip(d.chunks_mut(one).skip(from)) {
                s.depth = Some(d);
            }
        }
        if let Some(d) = &mut self.stencil {
            for (s, d) in all.iter_mut().zip(d.chunks_mut(one).skip(from)) {
                s.stencil = Some(d);
            }
        }
        for c in &mut self.colors {
            let Some(c) = c else {
                all.iter_mut().for_each(|s| s.colors.push(None));
                continue;
            };
            let (srgb, has) = (c.srgb, c.has);
            let part = |texels| Some(Part { texels, srgb, has });
            match &mut c.texels {
                Texels::Byte(v) => {
                    for (s, p) in all.iter_mut().zip(v.chunks_mut(one).skip(from)) {
                        s.colors.push(part(Pixels::Byte(p)));
                    }
                }
                Texels::Float(v) => {
                    for (s, p) in all.iter_mut().zip(v.chunks_mut(one).skip(from)) {
                        s.colors.push(part(Pixels::Float(p)));
                    }
                }
                Texels::Int(v) => {
                    for (s, p) in all.iter_mut().zip(v.chunks_mut(one).skip(from)) {
                        s.colors.push(part(Pixels::Int(p)));
                    }
                }
                Texels::Depth(_) => all.iter_mut().for_each(|s| s.colors.push(None)),
            }
        }
        all
    }
}

/// Two by two pixels of a triangle.
#[derive(Clone, Copy)]
struct Quad {
    x: i32,
    y: i32,
    tri: u32,
    /// Four bits for each pixel.
    cover: u16,
}

struct Work<'a> {
    job: &'a Job<'a>,
    s: &'a Setup<'a>,
    samples: usize,
    r: Vec<Column>,
    quads: Vec<Quad>,
    drawn: bool,
    left: Patience,
}

impl Work<'_> {
    /// Depth is decided before the shader runs: it neither changes it nor
    /// takes pixels out.
    fn early(&self) -> bool {
        self.job.code.depth.is_none()
            && self.job.code.killed.is_none()
            && self.job.state.stencil.is_none()
            && !self.job.state.alpha_to_coverage
    }

    fn strip(&mut self, list: &[u32], strip: &mut Strip) {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            /// The same, eight values at once instead of four.
            #[target_feature(enable = "avx2")]
            fn eight(w: &mut Work, list: &[u32], strip: &mut Strip) {
                w.all(list, strip);
            }
            // SAFETY: only for processors that have been asked.
            #[allow(unsafe_code)]
            return unsafe { eight(self, list, strip) };
        }
        self.all(list, strip);
    }

    #[inline(always)]
    fn all(&mut self, list: &[u32], strip: &mut Strip) {
        for i in list {
            self.triangle(*i, strip);
        }
        self.shade(strip);
    }

    #[inline(always)]
    fn triangle(&mut self, i: u32, strip: &mut Strip) {
        let t = &self.s.tris[i as usize];
        let y0 = t.from[1].max(strip.y as i32);
        let y1 = t.to[1].min((strip.y + strip.rows) as i32);
        let spots: &[[i64; 2]] = if self.samples == 4 { &FOUR } else { &ONE };
        let all: u16 = if self.samples == 4 { 0xffff } else { 0x1111 };
        let early = self.early();
        for by in (y0 & !7..y1).step_by(8) {
            for bx in (t.from[0] & !7..t.to[0]).step_by(8) {
                // All of the 64 in, or all out?
                let (mut inside, mut outside) = (true, false);
                for [a, b, c] in t.sides {
                    let e = a * ((bx as i64) << 8) + b * ((by as i64) << 8) + c;
                    let (da, db) = (a * 2048, b * 2048);
                    outside |= e + da.max(0) + db.max(0) < 0;
                    inside &= e + da.min(0) + db.min(0) >= 0;
                }
                if outside {
                    continue;
                }
                let cut = bx < t.from[0] || by < y0 || bx + 8 > t.to[0] || by + 8 > y1;
                for k in 0..16 {
                    let (x, y) = (bx + (k & 3) * 2, by + (k >> 2) * 2);
                    let mut cover = all;
                    if !inside {
                        cover = 0;
                        for p in 0..4 {
                            let px = ((x + (p & 1)) as i64) << 8;
                            let py = ((y + (p >> 1)) as i64) << 8;
                            for (s, [sx, sy]) in spots.iter().enumerate() {
                                let (sx, sy) = (px + sx, py + sy);
                                let e = |[a, b, c]: [i64; 3]| a * sx + b * sy + c;
                                if e(t.sides[0]) | e(t.sides[1]) | e(t.sides[2]) >= 0 {
                                    cover |= 1 << (p as usize * 4 + s);
                                }
                            }
                        }
                    }
                    if cut {
                        for p in 0..4 {
                            let (px, py) = (x + (p & 1), y + (p >> 1));
                            if px < t.from[0] || px >= t.to[0] || py < y0 || py >= y1 {
                                cover &= !(15 << (p * 4));
                            }
                        }
                    }
                    if cover != 0 && early {
                        cover = self.depth(t, x, y, cover, strip);
                    }
                    if cover == 0 {
                        continue;
                    }
                    self.quads.push(Quad {
                        x,
                        y,
                        tri: i,
                        cover,
                    });
                    if self.quads.len() == N / 4 {
                        self.shade(strip);
                    }
                }
            }
        }
    }

    /// Which samples are in front of what is there; they are the new ones.
    fn depth(&self, t: &Tri, x: i32, y: i32, cover: u16, strip: &mut Strip) -> u16 {
        let (Some((func, write)), Some(d)) = (self.job.state.depth, &mut strip.depth) else {
            return cover;
        };
        let spots: &[[i64; 2]] = if self.samples == 4 { &FOUR } else { &ONE };
        let mut left = 0;
        for p in 0..4 {
            if cover >> (p * 4) & 15 == 0 {
                continue;
            }
            let (px, py) = (x + (p & 1), y + (p >> 1));
            let at = ((py as usize - strip.y) * strip.width + px as usize) * strip.samples;
            for (s, [sx, sy]) in spots.iter().enumerate() {
                let bit = 1 << (p as usize * 4 + s);
                if cover & bit == 0 {
                    continue;
                }
                let fx = px as f32 + *sx as f32 / SUB - t.origin[0];
                let fy = py as f32 + *sy as f32 / SUB - t.origin[1];
                let z = (t.z[0] + t.z[1] * fx + t.z[2] * fy).clamp(0.0, 1.0);
                if compares(func, z, d[at + s]) {
                    left |= bit;
                    if write {
                        d[at + s] = z;
                    }
                }
            }
        }
        left
    }

    /// Run the shader for the squares that are waiting.
    #[inline(always)]
    fn shade(&mut self, strip: &mut Strip) {
        if self.quads.is_empty() {
            return;
        }
        let quads = std::mem::take(&mut self.quads);
        let code = self.job.code;
        let (mut fx, mut fy, mut w) = ([0f32; N], [0f32; N], [1f32; N]);
        let mut iw = [0f32; N];
        // Of each square's triangle: where its planes are, and three numbers
        // for each pixel.
        let mut planes = [0usize; N / 4];
        let mut p3 = [[0f32; N]; 3];
        for (q, quad) in quads.iter().enumerate() {
            let t = &self.s.tris[quad.tri as usize];
            planes[q] = t.planes;
            let (x, y) = (
                quad.x as f32 + 0.5 - t.origin[0],
                quad.y as f32 + 0.5 - t.origin[1],
            );
            fx[q * 4..q * 4 + 4].copy_from_slice(&[x, x + 1.0, x, x + 1.0]);
            fy[q * 4..q * 4 + 4].copy_from_slice(&[y, y, y + 1.0, y + 1.0]);
            for (p, w) in p3.iter_mut().zip(t.w) {
                p[q * 4..q * 4 + 4].fill(w);
            }
        }
        for i in 0..N {
            iw[i] = p3[0][i] + p3[1][i] * fx[i] + p3[2][i] * fy[i];
            w[i] = 1.0 / iw[i];
        }
        let used = quads.len();
        let same = planes[..used].iter().all(|p| *p == planes[0]);
        let value = |k: usize, flat: bool, out: &mut Column| {
            let mut p3 = [[0f32; N]; 3];
            if same {
                let p = self.s.planes[planes[0] + k];
                p3 = p.map(|v| [v; N]);
            } else {
                for (q, at) in planes[..used].iter().enumerate() {
                    let p = self.s.planes[at + k];
                    for j in 0..3 {
                        p3[j][q * 4..q * 4 + 4].fill(p[j]);
                    }
                }
            }
            if flat {
                for i in 0..N {
                    out[i] = p3[0][i].to_bits();
                }
            } else {
                for i in 0..N {
                    out[i] = ((p3[0][i] + p3[1][i] * fx[i] + p3[2][i] * fy[i]) * w[i]).to_bits();
                }
            }
        };
        for (k, (col, flat)) in self.job.inputs.cols.iter().enumerate() {
            if *col != Col::MAX {
                value(k, *flat, &mut self.r[*col as usize]);
            }
        }
        if let Some(k) = self.job.inputs.point {
            // Lines and triangles have no such place.
            let has = self.s.flat.len() > k + 1;
            for (j, c) in code.point.iter().enumerate() {
                let out = &mut self.r[*c as usize];
                if has {
                    value(k + j, false, out);
                } else {
                    *out = [0; N];
                }
            }
        }
        let each = |f: &dyn Fn(&Tri, &Quad, usize) -> u32| -> Column {
            let mut out = [0u32; N];
            for (q, quad) in quads.iter().enumerate() {
                let t = &self.s.tris[quad.tri as usize];
                (0..4).for_each(|p| out[q * 4 + p] = f(t, quad, p));
            }
            out
        };
        if let [x, y, z, cw] = code.frag_coord[..] {
            self.r[x as usize] = each(&|_, q, p| ((q.x + (p as i32 & 1)) as f32 + 0.5).to_bits());
            self.r[y as usize] = each(&|_, q, p| ((q.y + (p as i32 >> 1)) as f32 + 0.5).to_bits());
            let mut zs = [0u32; N];
            for (q, quad) in quads.iter().enumerate() {
                let t = &self.s.tris[quad.tri as usize];
                for i in q * 4..q * 4 + 4 {
                    zs[i] = (t.z[0] + t.z[1] * fx[i] + t.z[2] * fy[i]).to_bits();
                }
            }
            self.r[z as usize] = zs;
            for i in 0..N {
                self.r[cw as usize][i] = iw[i].to_bits();
            }
        }
        if let Some(c) = code.front {
            self.r[c as usize] = each(&|t, _, _| if t.front { !0 } else { 0 });
        }
        run(
            &code.ops,
            code,
            &mut self.r,
            self.job.textures,
            &mut self.left,
        );
        self.write(&quads, strip);
        self.quads = quads;
        self.quads.clear();
    }

    #[inline(always)]
    fn write(&mut self, quads: &[Quad], strip: &mut Strip) {
        let code = self.job.code;
        let state = self.job.state;
        let n = strip.samples;
        // Which samples of each pixel, and where they are.
        let (mut cover, mut at) = ([0u8; N], [0u32; N]);
        for (q, quad) in quads.iter().enumerate() {
            let y = (quad.y as usize - strip.y) * strip.width;
            for p in 0..4 {
                cover[q * 4 + p] = (quad.cover >> (p * 4) & 15) as u8;
                at[q * 4 + p] =
                    ((y + strip.width * (p >> 1) + quad.x as usize + (p & 1)) * n) as u32;
            }
        }
        if let Some(k) = code.killed {
            let k = &self.r[k as usize];
            for i in 0..N {
                cover[i] = if k[i] != 0 { 0 } else { cover[i] };
            }
        }
        let port = |i: usize| {
            code.outputs
                .iter()
                .find(|p| p.location.unwrap_or(0) as usize == i)
        };
        if state.alpha_to_coverage && n > 1 {
            if let Some(a) = port(0).and_then(|p| p.cols.get(3)) {
                let a = &self.r[*a as usize];
                for i in 0..N {
                    let a = f32::from_bits(a[i]).clamp(0.0, 1.0);
                    cover[i] &= ((1u32 << (a * n as f32 + 0.5) as u32) - 1) as u8;
                }
            }
        }
        if !self.early() {
            let depth = code.depth.map(|d| self.r[d as usize]);
            for i in 0..N {
                if cover[i] != 0 {
                    let quad = &quads[i / 4];
                    let t = &self.s.tris[quad.tri as usize];
                    let z = depth.map(|d| f32::from_bits(d[i]).clamp(0.0, 1.0));
                    let p = [quad.x + (i as i32 & 1), quad.y + (i as i32 >> 1 & 1)];
                    cover[i] = self.late(t, z, p, at[i] as usize, cover[i] as u16, strip) as u8;
                }
            }
        }
        if cover == [0; N] {
            return;
        }
        self.drawn = true;
        for (i, target) in strip.colors.iter_mut().enumerate() {
            let (Some(target), Some(port)) = (target, port(i)) else {
                continue;
            };
            let mut c = [[0f32; N], [0f32; N], [0f32; N], [1f32; N]];
            for (c, col) in c.iter_mut().zip(&port.cols) {
                let r = &self.r[*col as usize];
                for i in 0..N {
                    c[i] = f32::from_bits(r[i]);
                }
            }
            let spot = Spot {
                at: &at,
                cover: &cover,
                n,
                state,
            };
            match &mut target.texels {
                Pixels::Byte(p) => spot.put(p, &mut c, target.srgb, target.has),
                Pixels::Float(p) => spot.put(p, &mut c, false, target.has),
                Pixels::Int(p) => {
                    for i in 0..N {
                        for s in (0..n).filter(|s| cover[i] >> s & 1 != 0) {
                            let p = &mut p[at[i] as usize + s];
                            for k in 0..4 {
                                if state.mask[k] {
                                    p[k] = if target.has[k] {
                                        c[k][i].to_bits()
                                    } else {
                                        (k == 3) as u32
                                    };
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Stencil and depth, after the shader.
    fn late(
        &self,
        t: &Tri,
        z: Option<f32>,
        [x, y]: [i32; 2],
        at: usize,
        cover: u16,
        strip: &mut Strip,
    ) -> u16 {
        let state = self.job.state;
        let spots: &[[i64; 2]] = if strip.samples == 4 { &FOUR } else { &ONE };
        let mut left = 0;
        for (s, [sx, sy]) in spots.iter().enumerate() {
            if cover >> s & 1 == 0 {
                continue;
            }
            let face = state.stencil.map(|f| f[!t.front as usize]);
            let change = |strip: &mut Strip, op: usize| {
                if let (Some(f), Some(st)) = (face, &mut strip.stencil) {
                    let old = st[at + s];
                    let new = match f.ops[op] {
                        0 => 0,
                        0x1e01 => f.reference,
                        0x1e02 => old.saturating_add(1),
                        0x1e03 => old.saturating_sub(1),
                        0x8507 => old.wrapping_add(1),
                        0x8508 => old.wrapping_sub(1),
                        0x150a => !old,
                        _ => old,
                    };
                    st[at + s] = old & !f.write | new & f.write;
                }
            };
            if let (Some(f), Some(st)) = (face, &strip.stencil) {
                let (a, b) = (f.reference & f.mask, st[at + s] & f.mask);
                if !compares(f.func, a as f32, b as f32) {
                    change(strip, 0);
                    continue;
                }
            }
            if let (Some((func, write)), Some(d)) = (state.depth, &mut strip.depth) {
                let z = z.unwrap_or_else(|| {
                    let fx = x as f32 + *sx as f32 / SUB - t.origin[0];
                    let fy = y as f32 + *sy as f32 / SUB - t.origin[1];
                    (t.z[0] + t.z[1] * fx + t.z[2] * fy).clamp(0.0, 1.0)
                });
                if !compares(func, z, d[at + s]) {
                    change(strip, 1);
                    continue;
                }
                if write {
                    d[at + s] = z;
                }
            }
            change(strip, 2);
            left |= 1 << s;
        }
        left
    }
}

type Floats = [f32; N];

/// Where 64 pixels go.
struct Spot<'a> {
    at: &'a [u32; N],
    cover: &'a [u8; N],
    n: usize,
    state: &'a State,
}

/// How a pixel is kept.
trait Cell: Copy + PartialEq + Default {
    /// Values from 0 to 1 only?
    const SHORT: bool;
    fn load(cells: &[Self; N], srgb: bool) -> [Floats; 4];
    fn make(c: &[Floats; 4], srgb: bool) -> [Self; N];
    fn one(k: usize, new: &mut Self, old: &Self);
}

impl Cell for [u8; 4] {
    const SHORT: bool = true;

    #[inline(always)]
    fn load(cells: &[Self; N], srgb: bool) -> [Floats; 4] {
        let mut out = [[0f32; N]; 4];
        for (k, o) in out.iter_mut().enumerate() {
            if srgb && k < 3 {
                let table = srgb_table();
                for i in 0..N {
                    o[i] = table[cells[i][k] as usize];
                }
            } else {
                for i in 0..N {
                    let word = u32::from_le_bytes(cells[i]);
                    o[i] = (word >> (8 * k) & 255) as i32 as f32 * (1.0 / 255.0);
                }
            }
        }
        out
    }

    #[inline(always)]
    fn make(c: &[Floats; 4], srgb: bool) -> [Self; N] {
        let mut raw = [0u32; N];
        for (k, c) in c.iter().enumerate() {
            for i in 0..N {
                let v = if srgb && k < 3 { to_srgb(c[i]) } else { c[i] };
                // This large number leaves the lowest bits for whole ones.
                let v = v.max(0.0).min(1.0) * 255.0 + 8_388_608.0;
                raw[i] |= (v.to_bits() & 255) << (8 * k);
            }
        }
        let mut out = [[0; 4]; N];
        for i in 0..N {
            out[i] = raw[i].to_le_bytes();
        }
        out
    }

    #[inline(always)]
    fn one(k: usize, new: &mut Self, old: &Self) {
        new[k] = old[k];
    }
}

impl Cell for [f32; 4] {
    const SHORT: bool = false;

    #[inline(always)]
    fn load(cells: &[Self; N], _: bool) -> [Floats; 4] {
        let mut out = [[0f32; N]; 4];
        for i in 0..N {
            for k in 0..4 {
                out[k][i] = cells[i][k];
            }
        }
        out
    }

    #[inline(always)]
    fn make(c: &[Floats; 4], _: bool) -> [Self; N] {
        let mut out = [[0f32; 4]; N];
        for i in 0..N {
            out[i] = [c[0][i], c[1][i], c[2][i], c[3][i]];
        }
        out
    }

    #[inline(always)]
    fn one(k: usize, new: &mut Self, old: &Self) {
        new[k] = old[k];
    }
}

impl Spot<'_> {
    /// Mix `c` with what is there, and leave what is behind the mask.
    #[inline(always)]
    fn put<C: Cell>(&self, p: &mut [C], c: &mut [Floats; 4], srgb: bool, has: [bool; 4]) {
        let (at, cover, n) = (self.at, self.cover, self.n);
        let ready = |c: &mut [Floats; 4]| {
            for (k, c) in c.iter_mut().enumerate() {
                if !has[k] {
                    *c = [(k == 3) as u32 as f32; N];
                }
            }
            C::make(c, srgb)
        };
        let Some(b) = &self.state.blend else {
            let new = ready(c);
            self.all(p, &new);
            return;
        };
        if C::SHORT {
            for c in c.iter_mut() {
                c.iter_mut().for_each(|v| *v = v.max(0.0).min(1.0));
            }
        }
        // Where all samples are the same once is enough.
        let rounds = if n > 1 {
            let same = |i: usize| {
                let p = &p[at[i] as usize..][..n];
                p.iter().all(|x| *x == p[0])
            };
            if (0..N).all(|i| cover[i] == 0 || same(i)) {
                1
            } else {
                n
            }
        } else {
            1
        };
        for s in 0..rounds {
            let mut old = [C::default(); N];
            for i in 0..N {
                if cover[i] != 0 {
                    old[i] = p[at[i] as usize + s];
                }
            }
            let mut d = C::load(&old, srgb);
            if !has[3] {
                d[3] = [1.0; N];
            }
            let mut mixed = blend(b, c, &d);
            let new = ready(&mut mixed);
            if rounds == 1 {
                self.all(p, &new);
            } else {
                self.store(p, &new, s);
            }
        }
    }

    /// To all samples that count.
    #[inline(always)]
    fn all<C: Cell>(&self, p: &mut [C], new: &[C; N]) {
        let whole = self.n == 4 && self.state.mask == [true; 4];
        if !whole {
            (0..self.n).for_each(|s| self.store(p, new, s));
            return;
        }
        for i in 0..N {
            let cover = self.cover[i];
            if cover == 0 {
                continue;
            }
            let at = self.at[i] as usize;
            let Some(p) = p[at..].first_chunk_mut::<4>() else {
                continue;
            };
            if cover == 15 {
                *p = [new[i]; 4];
            } else {
                for (s, p) in p.iter_mut().enumerate() {
                    if cover >> s & 1 != 0 {
                        *p = new[i];
                    }
                }
            }
        }
    }

    #[inline(always)]
    fn store<C: Cell>(&self, p: &mut [C], new: &[C; N], s: usize) {
        let mask = self.state.mask;
        for i in 0..N {
            if self.cover[i] >> s & 1 != 0 {
                let p = &mut p[self.at[i] as usize + s];
                let mut new = new[i];
                if mask != [true; 4] {
                    (0..4)
                        .filter(|k| !mask[*k])
                        .for_each(|k| C::one(k, &mut new, p));
                }
                *p = new;
            }
        }
    }
}

/// How much of the new or the old counts.
#[inline(always)]
fn factor(f: u32, k: usize, s: &[Floats; 4], d: &[Floats; 4], color: &[f32; 4]) -> Floats {
    let mut o = [0f32; N];
    let mut less = |c: &Floats| {
        for i in 0..N {
            o[i] = 1.0 - c[i];
        }
        o
    };
    match f {
        0 => [0.0; N],
        1 => [1.0; N],
        0x300 => s[k],
        0x301 => less(&s[k]),
        0x302 => s[3],
        0x303 => less(&s[3]),
        0x304 => d[3],
        0x305 => less(&d[3]),
        0x306 => d[k],
        0x307 => less(&d[k]),
        0x308 if k == 3 => [1.0; N],
        0x308 => {
            for i in 0..N {
                o[i] = s[3][i].min(1.0 - d[3][i]);
            }
            o
        }
        0x8001 => [color[k]; N],
        0x8002 => [1.0 - color[k]; N],
        0x8003 => [color[3]; N],
        _ => [1.0 - color[3]; N],
    }
}

#[inline(always)]
fn blend(b: &Blend, s: &[Floats; 4], d: &[Floats; 4]) -> [Floats; 4] {
    let mut out = [[0f32; N]; 4];
    for (k, o) in out.iter_mut().enumerate() {
        let a = (k == 3) as usize;
        let (x, y) = (&s[k], &d[k]);
        if matches!(b.how[a], 0x8007 | 0x8008) {
            for i in 0..N {
                o[i] = if b.how[a] == 0x8007 {
                    x[i].min(y[i])
                } else {
                    x[i].max(y[i])
                };
            }
            continue;
        }
        let (f, t) = (
            factor(b.from[a], k, s, d, &b.color),
            factor(b.to[a], k, s, d, &b.color),
        );
        let (f1, t1) = match b.how[a] {
            0x800a => (1.0, -1.0),
            0x800b => (-1.0, 1.0),
            _ => (1.0, 1.0),
        };
        for i in 0..N {
            o[i] = x[i] * f[i] * f1 + y[i] * t[i] * t1;
        }
    }
    out
}
