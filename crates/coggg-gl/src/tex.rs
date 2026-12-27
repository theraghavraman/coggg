//! Pictures that shaders read and that can be drawn into: how they are kept,
//! and how a colour is found between their pixels.

pub use crate::carded::Mark;
use crate::ir::N;
use crate::ty::Dim;

/// Pixels, four values each; or depths.
#[derive(Clone, Debug, PartialEq)]
pub enum Texels {
    Byte(Vec<[u8; 4]>),
    Float(Vec<[f32; 4]>),
    /// Whole numbers, with or without a sign.
    Int(Vec<[u32; 4]>),
    Depth(Vec<f32>),
}

impl Texels {
    pub fn len(&self) -> usize {
        match self {
            Texels::Byte(v) => v.len(),
            Texels::Float(v) => v.len(),
            Texels::Int(v) => v.len(),
            Texels::Depth(v) => v.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn like(&self, n: usize) -> Texels {
        match self {
            Texels::Byte(_) => Texels::Byte(vec![[0; 4]; n]),
            Texels::Float(_) => Texels::Float(vec![[0.0; 4]; n]),
            Texels::Int(_) => Texels::Int(vec![[0; 4]; n]),
            Texels::Depth(_) => Texels::Depth(vec![0.0; n]),
        }
    }
}

/// One size of a picture: a side of a cube, or all layers.
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    /// What WebGL calls its format.
    pub format: u32,
    /// Kept as sRGB.
    pub srgb: bool,
    pub texels: Texels,
    pub mark: Mark,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wrap {
    Repeat,
    Clamp,
    Mirror,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct How {
    pub wrap: [Wrap; 3],
    pub smooth_large: bool,
    pub smooth_small: bool,
    /// Between sizes: none, the nearest, or both.
    pub mip: Option<bool>,
    pub least: f32,
    pub most: f32,
    /// For shadows: what `reference ? depth` must be.
    pub compare: Option<u32>,
}

impl Default for How {
    fn default() -> Self {
        How {
            wrap: [Wrap::Repeat; 3],
            smooth_large: true,
            smooth_small: false,
            mip: Some(true),
            least: -1000.0,
            most: 1000.0,
            compare: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Texture {
    pub dim: Dim,
    /// For each size those of the six sides, or the one there is.
    pub levels: Vec<Vec<Option<Level>>>,
    pub how: How,
    pub base: usize,
    pub last: usize,
    /// All sizes were made at once and stay.
    pub fixed: bool,
}

/// A texture as a drawing uses it.
pub struct Bound<'a> {
    texture: &'a Texture,
    how: How,
    /// From the largest that counts to the smallest.
    first: usize,
    count: usize,
    /// These, the sides of each size together.
    all: Vec<&'a Level>,
}

/// Where 64 pixels look.
pub struct Look {
    pub at: [[f32; N]; 3],
    pub compare: Option<[f32; N]>,
    pub lod: Option<[f32; N]>,
    pub bias: Option<[f32; N]>,
    pub grad: Option<[[f32; N]; 6]>,
    pub offset: [i32; 3],
    /// Which of the four values are needed.
    pub want: [bool; 4],
}

fn from_srgb(v: u8) -> f32 {
    srgb_table()[v as usize]
}

pub fn srgb_table() -> &'static [f32; 256] {
    use std::sync::OnceLock;
    static ALL: OnceLock<[f32; 256]> = OnceLock::new();
    ALL.get_or_init(|| {
        std::array::from_fn(|i| {
            let c = i as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    })
}

/// How a value is kept as sRGB.
#[inline(always)]
pub fn to_srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * crate::math::pow(v, 1.0 / 2.4) - 0.055
    }
}

impl Level {
    pub fn color(&self, i: usize) -> [f32; 4] {
        match &self.texels {
            Texels::Byte(v) if self.srgb => {
                let [r, g, b, a] = v[i];
                [from_srgb(r), from_srgb(g), from_srgb(b), a as f32 / 255.0]
            }
            Texels::Byte(v) => v[i].map(|c| c as f32 * (1.0 / 255.0)),
            Texels::Float(v) => v[i],
            Texels::Int(v) => v[i].map(f32::from_bits),
            Texels::Depth(v) => [v[i], 0.0, 0.0, 1.0],
        }
    }
}

impl Texture {
    pub fn new(dim: Dim) -> Texture {
        Texture {
            dim,
            levels: Vec::new(),
            how: How::default(),
            base: 0,
            last: 1000,
            fixed: false,
        }
    }

    pub fn level(&self, side: usize, level: usize) -> Option<&Level> {
        self.levels.get(level)?.get(side)?.as_ref()
    }

    /// Put a level in its place.
    pub fn put(&mut self, side: usize, level: usize, mut l: Level) {
        l.mark = Mark::new();
        let sides = if self.dim == Dim::Cube { 6 } else { 1 };
        while self.levels.len() <= level {
            self.levels.push(vec![None; sides]);
        }
        self.levels[level][side] = Some(l);
    }

    /// Ready to be read, if all of it is there that is asked for.
    pub fn bind(&self, how: How) -> Option<Bound<'_>> {
        let sides = if self.dim == Dim::Cube { 6 } else { 1 };
        let first = self.level(0, self.base)?;
        let same = |level: usize, w: u32, h: u32, d: u32| {
            (0..sides).all(|s| {
                self.level(s, level).is_some_and(|l| {
                    (l.width, l.height, l.depth, l.format) == (w, h, d, first.format)
                })
            })
        };
        let (mut w, mut h, mut d) = (first.width, first.height, first.depth);
        if w == 0 || h == 0 || !same(self.base, w, h, d) {
            return None;
        }
        let whole = matches!(first.texels, Texels::Int(_));
        if whole && (how.smooth_large || how.smooth_small || how.mip == Some(true)) {
            return None;
        }
        let mut count = 1;
        if how.mip.is_some() {
            let flat = self.dim != Dim::D3;
            while self.base + count <= self.last && (w > 1 || h > 1 || !flat && d > 1) {
                (w, h) = ((w / 2).max(1), (h / 2).max(1));
                if !flat {
                    d = (d / 2).max(1);
                }
                if !same(self.base + count, w, h, d) {
                    if self.fixed {
                        break;
                    }
                    return None;
                }
                count += 1;
            }
        }
        let levels = (self.base..self.base + count)
            .flat_map(|n| (0..sides).filter_map(move |s| self.level(s, n)));
        let all: Vec<&Level> = levels.collect();
        if all.len() != count * sides {
            return None;
        }
        Some(Bound {
            texture: self,
            how,
            first: self.base,
            count,
            all,
        })
    }

    /// Make all smaller sizes from the largest.
    pub fn halve(&mut self) {
        let sides = if self.dim == Dim::Cube { 6 } else { 1 };
        for side in 0..sides {
            let mut n = self.base;
            while let Some(l) = self.level(side, n) {
                let flat = self.dim != Dim::D3;
                if n >= self.last || l.width <= 1 && l.height <= 1 && (flat || l.depth <= 1) {
                    break;
                }
                let new = l.half(flat);
                n += 1;
                self.put(side, n, new);
            }
        }
    }
}

impl Level {
    fn half(&self, flat: bool) -> Level {
        let (w, h) = (self.width as usize, self.height as usize);
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let nd = if flat {
            self.depth as usize
        } else {
            (self.depth as usize / 2).max(1)
        };
        let mut texels = self.texels.like(nw * nh * nd);
        let layers = |z: usize| {
            if flat || self.depth == 1 {
                [z, z]
            } else {
                [z * 2, z * 2 + 1]
            }
        };
        // With an odd number the last one counts too.
        let two = |i: usize, n: usize, from: usize| -> [usize; 2] {
            let a = i * from / n;
            [a, ((i + 1) * from / n - 1).max(a)]
        };
        let mut i = 0;
        for z in 0..nd {
            for y in 0..nh {
                let ys = two(y, nh, h);
                for x in 0..nw {
                    let xs = two(x, nw, w);
                    let mut sum = [0.0; 4];
                    for z in layers(z) {
                        for y in ys {
                            for x in xs {
                                let c = self.color((z * h + y) * w + x);
                                (0..4).for_each(|k| sum[k] += c[k]);
                            }
                        }
                    }
                    let c = sum.map(|s| s / 8.0);
                    match &mut texels {
                        Texels::Byte(v) => {
                            let put = |v: f32| (v * 255.0 + 0.5) as u8;
                            v[i] = if self.srgb {
                                [
                                    put(to_srgb(c[0])),
                                    put(to_srgb(c[1])),
                                    put(to_srgb(c[2])),
                                    put(c[3]),
                                ]
                            } else {
                                c.map(put)
                            };
                        }
                        Texels::Float(v) => v[i] = c,
                        Texels::Int(v) => v[i] = c.map(f32::to_bits),
                        Texels::Depth(v) => v[i] = c[0],
                    }
                    i += 1;
                }
            }
        }
        Level {
            width: nw as u32,
            height: nh as u32,
            depth: nd as u32,
            texels,
            ..*self
        }
    }
}

/// The side of a cube a direction leads to, and where on it.
#[inline(always)]
fn side(x: f32, y: f32, z: f32) -> (u32, f32, f32) {
    let (ax, ay, az) = (x.abs(), y.abs(), z.abs());
    let s = if az >= ax && az >= ay {
        4 + (z < 0.0) as u32
    } else if ay >= ax {
        2 + (y < 0.0) as u32
    } else {
        (x < 0.0) as u32
    };
    let (u, v) = on_side(s, x, y, z);
    (s, u, v)
}

#[inline(always)]
fn on_side(s: u32, x: f32, y: f32, z: f32) -> (f32, f32) {
    let (u, v, m) = match s {
        0 => (-z, -y, x.abs()),
        1 => (z, -y, x.abs()),
        2 => (x, z, y.abs()),
        3 => (x, -z, y.abs()),
        4 => (x, -y, z.abs()),
        _ => (-x, -y, z.abs()),
    };
    let m = if m == 0.0 { 1.0 } else { m };
    ((u / m + 1.0) * 0.5, (v / m + 1.0) * 0.5)
}

type Floats = [f32; N];
type Wholes = [i32; N];

/// Two neighbours along one direction, and how far it is to the second.
#[inline(always)]
fn along(
    p: &Floats,
    (size, wide): (&Floats, &Wholes),
    off: i32,
    how: Wrap,
    smooth: bool,
) -> ([Wholes; 2], Floats) {
    use crate::math::{floor, whole};
    let (mut a, mut b, mut t) = ([0; N], [0; N], [0.0; N]);
    let half = if smooth { 0.5 } else { 0.0 };
    macro_rules! each {
        (|$u:ident, $n:ident| $first:expr, |$i:ident, $m:ident| $wrap:expr) => {
            for k in 0..N {
                let ($u, $n) = (p[k], size[k]);
                let v = $first - half;
                let f = floor(v);
                t[k] = v - f;
                let $m = wide[k];
                let i = whole(f) + off;
                let last = $m - 1;
                a[k] = {
                    let $i = i;
                    ($wrap).max(0).min(last)
                };
                b[k] = {
                    let $i = i + 1;
                    ($wrap).max(0).min(last)
                };
            }
        };
    }
    match how {
        // Within the first one before anything else.
        Wrap::Repeat if off == 0 => each!(|u, n| (u - floor(u)) * n, |i, m| if i < 0 {
            i + m
        } else if i >= m {
            i - m
        } else {
            i
        }),
        Wrap::Repeat => each!(|u, n| (u - floor(u)) * n, |i, m| i.rem_euclid(m.max(1))),
        Wrap::Clamp => each!(|u, n| (u * n).max(-1e6).min(1e6), |i, m| i),
        Wrap::Mirror => each!(|u, n| (u * 0.5 - floor(u * 0.5)) * 2.0 * n, |i, m| {
            let i = if off == 0 {
                i
            } else {
                i.rem_euclid(2 * m.max(1))
            };
            if i < 0 {
                -1 - i
            } else if i >= m {
                2 * m - 1 - i
            } else {
                i
            }
        }),
    }
    ([a, b], t)
}

impl<'a> Bound<'a> {
    /// The first size that counts, and how many.
    pub fn range(&self) -> (usize, usize) {
        (self.first, self.count)
    }

    pub fn dim(&self) -> Dim {
        self.texture.dim
    }

    pub fn size(&self, lod: u32) -> [u32; 3] {
        let l = self.texture.level(0, self.first + lod as usize);
        l.map_or([0; 3], |l| [l.width, l.height, l.depth])
    }

    pub fn fetch(&self, at: [i32; 3], lod: u32) -> [u32; 4] {
        let Some(l) = self.texture.level(0, self.first + lod as usize) else {
            return [0; 4];
        };
        let inside = |v: i32, n: u32| v >= 0 && v < n as i32;
        if !inside(at[0], l.width) || !inside(at[1], l.height) || !inside(at[2], l.depth) {
            return [0; 4];
        }
        let i = (at[2] as usize * l.height as usize + at[1] as usize) * l.width as usize;
        l.color(i + at[0] as usize).map(f32::to_bits)
    }

    #[inline(always)]
    pub fn sample(&self, l: &Look, out: &mut [[u32; N]; 4]) {
        let cube = self.texture.dim == Dim::Cube;
        let mut at = l.at;
        let mut sides = [0u32; N];
        if cube {
            for i in 0..N {
                (sides[i], at[0][i], at[1][i]) = side(l.at[0][i], l.at[1][i], l.at[2][i]);
            }
            at[2] = [0.0; N];
        }
        let mut lods = [0.0; N];
        if let Some(v) = &l.lod {
            lods = *v;
        } else if self.count > 1 || self.how.smooth_large != self.how.smooth_small {
            self.lods(l, &at, &sides, &mut lods);
        }
        let (least, most) = (self.how.least, self.how.most.max(self.how.least));
        lods.iter_mut().for_each(|v| *v = v.max(least).min(most));
        // Which size, how much of the next, and whether neighbours count.
        let (mut first, mut part) = ([0u32; N], [0f32; N]);
        let last = self.count as u32 - 1;
        let large = lods.iter().filter(|v| **v <= 0.0).count();
        match self.how.mip {
            _ if large == N => {}
            None => {}
            Some(false) => {
                for i in 0..N {
                    first[i] = ((lods[i] + 0.499_999).max(0.0).min(1000.0) as i32 as u32).min(last);
                }
            }
            Some(true) => {
                for i in 0..N {
                    let v = lods[i].max(0.0).min(1000.0);
                    first[i] = (v as i32 as u32).min(last);
                    part[i] = if first[i] == last {
                        0.0
                    } else {
                        v - first[i] as f32
                    };
                }
            }
        }
        let (a, b) = (self.how.smooth_large, self.how.smooth_small);
        let mut c = [[0f32; N]; 4];
        if large == N || large == 0 || a == b {
            self.sizes(
                l,
                &at,
                &sides,
                &first,
                &part,
                if large == N { a } else { b },
                &mut c,
            );
        } else {
            let mut near = c;
            self.sizes(l, &at, &sides, &first, &part, a, &mut near);
            self.sizes(l, &at, &sides, &first, &part, b, &mut c);
            for (c, n) in c
                .iter_mut()
                .zip(&near)
                .zip(l.want)
                .filter(|c| c.1)
                .map(|c| c.0)
            {
                for i in 0..N {
                    c[i] = if lods[i] <= 0.0 { n[i] } else { c[i] };
                }
            }
        }
        for (o, c) in out
            .iter_mut()
            .zip(&c)
            .zip(l.want)
            .filter(|c| c.1)
            .map(|c| c.0)
        {
            for i in 0..N {
                o[i] = c[i].to_bits();
            }
        }
    }

    /// Which size fits, from how far apart neighbours look.
    #[inline(always)]
    fn lods(&self, l: &Look, at: &[Floats; 3], sides: &[u32; N], lods: &mut Floats) {
        let cube = self.texture.dim == Dim::Cube;
        let large = self.all[0];
        let size = [large.width as f32, large.height as f32, large.depth as f32];
        let dims = if self.texture.dim == Dim::D3 { 3 } else { 2 };
        const Q: usize = N / 4;
        // For each square: how much more to the right, and up.
        let mut far = [[0f32; Q]; 2];
        for q in 0..Q {
            let i = q * 4;
            let mut d = [[0f32; 3]; 2];
            match &l.grad {
                Some(g) if cube => {
                    let p = |k: usize| l.at[k][i];
                    for (n, d) in d.iter_mut().enumerate() {
                        let g = |k: usize| g[n * 3 + k][i];
                        let (u, v) = on_side(sides[i], p(0) + g(0), p(1) + g(1), p(2) + g(2));
                        *d = [u - at[0][i], v - at[1][i], 0.0];
                    }
                }
                Some(g) => {
                    // Only as good as it is for the first of the four.
                    d = [[g[0][i], g[1][i], g[2][i]], [g[3][i], g[4][i], g[5][i]]];
                }
                None if cube => {
                    for (n, d) in d.iter_mut().enumerate() {
                        let k = i + 1 + n;
                        let (u, v) = on_side(sides[i], l.at[0][k], l.at[1][k], l.at[2][k]);
                        *d = [u - at[0][i], v - at[1][i], 0.0];
                    }
                }
                None => {
                    for (n, d) in d.iter_mut().enumerate() {
                        for k in 0..dims {
                            d[k] = at[k][i + 1 + n] - at[k][i];
                        }
                    }
                }
            }
            for n in 0..2 {
                for k in 0..dims {
                    let v = d[n][k] * size[k];
                    far[n][q] += v * v;
                }
            }
        }
        let mut lod = [0f32; Q];
        for q in 0..Q {
            lod[q] = 0.5 * crate::math::log2(far[0][q].max(far[1][q]).max(1e-20));
        }
        for i in 0..N {
            lods[i] = lod[i / 4];
        }
        if let Some(b) = &l.bias {
            (0..N).for_each(|i| lods[i] += b[i]);
        }
    }

    /// The colours of a size, and of the next as far as it counts.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn sizes(
        &self,
        l: &Look,
        at: &[Floats; 3],
        sides: &[u32; N],
        first: &[u32; N],
        part: &Floats,
        smooth: bool,
        out: &mut [Floats; 4],
    ) {
        self.colors(l, at, sides, first, smooth, out);
        if part.iter().all(|p| *p <= 0.0) {
            return;
        }
        let last = self.count as u32 - 1;
        let next: [u32; N] = std::array::from_fn(|i| (first[i] + 1).min(last));
        let mut more = [[0f32; N]; 4];
        self.colors(l, at, sides, &next, smooth, &mut more);
        for (o, m) in out
            .iter_mut()
            .zip(&more)
            .zip(l.want)
            .filter(|c| c.1)
            .map(|c| c.0)
        {
            for i in 0..N {
                o[i] += (m[i] - o[i]) * part[i];
            }
        }
    }

    /// The colours of one size.
    #[inline(always)]
    fn colors(
        &self,
        l: &Look,
        at: &[Floats; 3],
        sides: &[u32; N],
        which: &[u32; N],
        smooth: bool,
        out: &mut [Floats; 4],
    ) {
        let dim = self.texture.dim;
        let per = if dim == Dim::Cube { 6 } else { 1 };
        let mut level = [0u32; N];
        for i in 0..N {
            level[i] = which[i] * per + sides[i];
        }
        let one = self.all[which[0] as usize * per as usize];
        let same = level.iter().fold(0, |a, l| a | (l ^ level[0])) == 0;
        let size = |l: &Level| [l.width as i32, l.height as i32, l.depth as i32];
        let mut wide = size(one).map(|v| [v; N]);
        if !same {
            for i in 0..N {
                let s = size(self.all[level[i] as usize]);
                (0..3).for_each(|k| wide[k][i] = s[k]);
            }
        }
        let mut size = [[0f32; N]; 3];
        for (s, w) in size.iter_mut().zip(&wide) {
            for i in 0..N {
                s[i] = w[i] as f32;
            }
        }
        let ways = if dim == Dim::Cube {
            [Wrap::Clamp; 3]
        } else {
            self.how.wrap
        };
        let (xs, tx) = along(&at[0], (&size[0], &wide[0]), l.offset[0], ways[0], smooth);
        let (ys, ty) = along(&at[1], (&size[1], &wide[1]), l.offset[1], ways[1], smooth);
        let mut zs = [[0i32; N]; 2];
        let mut tz = [0f32; N];
        if dim == Dim::D3 {
            (zs, tz) = along(&at[2], (&size[2], &wide[2]), l.offset[2], ways[2], smooth);
        } else if dim == Dim::Array {
            for i in 0..N {
                zs[0][i] = (at[2][i].round_ties_even() as i32)
                    .max(0)
                    .min(wide[2][i] - 1);
            }
        }
        let compare = l.compare.as_ref().zip(self.how.compare);
        let flat = Flat {
            b: self,
            level: &level,
            same,
            wide: &wide,
            places: [&xs, &ys],
            t: [&tx, &ty],
            compare,
            want: l.want,
        };
        if !smooth {
            let p = flat.row(0, &zs[0]);
            flat.read(&add(&p, &xs[0]), out);
            return;
        }
        flat.mix(&zs[0], out);
        if dim == Dim::Cube {
            self.over_edges(at, sides, which, compare, l.want, out);
        }
        if dim == Dim::D3 {
            let mut more = [[0f32; N]; 4];
            flat.mix(&zs[1], &mut more);
            for (o, m) in out
                .iter_mut()
                .zip(&more)
                .zip(l.want)
                .filter(|c| c.1)
                .map(|c| c.0)
            {
                for i in 0..N {
                    o[i] += (m[i] - o[i]) * tz[i];
                }
            }
        }
    }

    /// At the edges of a cube the neighbours are on other sides of it.
    fn over_edges(
        &self,
        at: &[Floats; 3],
        sides: &[u32; N],
        which: &[u32; N],
        compare: Option<(&Floats, u32)>,
        want: [bool; 4],
        out: &mut [Floats; 4],
    ) {
        for i in 0..N {
            let first = which[i] as usize * 6;
            let Some(l) = self.all.get(first + sides[i] as usize) else {
                continue;
            };
            let n = l.width as f32;
            let (x, y) = (at[0][i] * n - 0.5, at[1][i] * n - 0.5);
            let inside = |v: f32| v >= 0.0 && v < n - 1.0;
            if inside(x) && inside(y) || !(x + y).is_finite() {
                continue;
            }
            let (fx, fy) = (x.floor(), y.floor());
            let one = |x: f32, y: f32| -> Option<[f32; 4]> {
                let out = |v: f32| v < 0.0 || v >= n;
                if out(x) && out(y) {
                    return None;
                }
                let go = |v: f32| (v + 0.5) / n * 2.0 - 1.0;
                let d = from_side(sides[i], go(x), go(y));
                let (s, u, v) = side(d[0], d[1], d[2]);
                let l = self.all.get(first + s as usize)?;
                let w = l.width as usize;
                let cell = |v: f32| ((v * w as f32).max(0.0) as usize).min(w - 1);
                let mut c = l.color(cell(v) * w + cell(u));
                if let Some((r, how)) = compare {
                    let yes = compares(how, r[i].max(0.0).min(1.0), c[0]);
                    c = [yes as u32 as f32, 0.0, 0.0, 1.0];
                }
                Some(c)
            };
            let four = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
            let four = four.map(|[dx, dy]| one(fx + dx, fy + dy));
            // Three sides meet at a corner: what would be the fourth is
            // their mean.
            let sum = |k: usize| four.iter().flatten().map(|c| c[k]).sum::<f32>();
            let n = four.iter().flatten().count().max(1) as f32;
            for k in (0..4).filter(|k| want[*k]) {
                let c = four.map(|c| c.map_or_else(|| sum(k) / n, |c| c[k]));
                let (tx, ty) = (x - fx, y - fy);
                let top = c[0] + (c[1] - c[0]) * tx;
                let low = c[2] + (c[3] - c[2]) * tx;
                out[k][i] = top + (low - top) * ty;
            }
        }
    }
}

/// The way to a place of a side, from -1 to 1 each way: the reverse of
/// [`on_side`].
fn from_side(s: u32, u: f32, v: f32) -> [f32; 3] {
    match s {
        0 => [1.0, -v, -u],
        1 => [-1.0, -v, u],
        2 => [u, 1.0, v],
        3 => [u, -1.0, -v],
        4 => [u, -v, 1.0],
        _ => [-u, -v, -1.0],
    }
}

#[inline(always)]
fn add(a: &Wholes, b: &Wholes) -> Wholes {
    let mut p = [0; N];
    for i in 0..N {
        p[i] = a[i].wrapping_add(b[i]);
    }
    p
}

/// Texels of one layer for 64 pixels.
struct Flat<'a> {
    b: &'a Bound<'a>,
    /// Which size and side each looks at, and whether all look at one.
    level: &'a [u32; N],
    same: bool,
    wide: &'a [Wholes; 3],
    /// Each pixel's two columns and rows, and how far between them it is.
    places: [&'a [Wholes; 2]; 2],
    t: [&'a Floats; 2],
    compare: Option<(&'a Floats, u32)>,
    want: [bool; 4],
}

impl Flat<'_> {
    /// Where the texels of a row begin.
    #[inline(always)]
    fn row(&self, n: usize, z: &Wholes) -> Wholes {
        let (y, [w, h, _]) = (&self.places[1][n], self.wide);
        let mut p = [0; N];
        for i in 0..N {
            p[i] = z[i]
                .wrapping_mul(h[i])
                .wrapping_add(y[i])
                .wrapping_mul(w[i]);
        }
        p
    }

    #[inline(always)]
    fn words(&self, place: &Wholes, raw: &mut [u32; N]) {
        let one = self.b.all[self.level[0] as usize];
        if let (true, Texels::Byte(v)) = (self.same, &one.texels) {
            for i in 0..N {
                if let Some(t) = v.get(place[i] as u32 as usize) {
                    raw[i] = u32::from_le_bytes(*t);
                }
            }
            return;
        }
        for i in 0..N {
            if let Texels::Byte(v) = &self.b.all[self.level[i] as usize].texels {
                if let Some(t) = v.get(place[i] as u32 as usize) {
                    raw[i] = u32::from_le_bytes(*t);
                }
            }
        }
    }

    /// The mix of four neighbours.
    #[inline(always)]
    fn mix(&self, z: &Wholes, out: &mut [Floats; 4]) {
        let ([xs, _], [tx, ty]) = (self.places, self.t);
        let rows = [self.row(0, z), self.row(1, z)];
        let one = self.b.all[self.level[0] as usize];
        if matches!(one.texels, Texels::Byte(_)) && !one.srgb && self.compare.is_none() {
            let mut raw = [[0u32; N]; 4];
            for (k, raw) in raw.iter_mut().enumerate() {
                self.words(&add(&rows[k >> 1], &xs[k & 1]), raw);
            }
            let [a, b, c, d] = &raw;
            for (k, o) in out.iter_mut().enumerate().filter(|k| self.want[k.0]) {
                let part = |v: u32| (v >> (8 * k) & 255) as i32 as f32;
                for i in 0..N {
                    let (a, b, c, d) = (part(a[i]), part(b[i]), part(c[i]), part(d[i]));
                    let top = a + (b - a) * tx[i];
                    let low = c + (d - c) * tx[i];
                    o[i] = (top + (low - top) * ty[i]) * (1.0 / 255.0);
                }
            }
            return;
        }
        let mut four = [[[0f32; N]; 4]; 4];
        for (k, c) in four.iter_mut().enumerate() {
            self.read(&add(&rows[k >> 1], &xs[k & 1]), c);
        }
        for (k, o) in out.iter_mut().enumerate().filter(|k| self.want[k.0]) {
            let [a, b, c, d] = &four;
            let (a, b, c, d) = (&a[k], &b[k], &c[k], &d[k]);
            for i in 0..N {
                let top = a[i] + (b[i] - a[i]) * tx[i];
                let low = c[i] + (d[i] - c[i]) * tx[i];
                o[i] = top + (low - top) * ty[i];
            }
        }
    }

    /// Texels by their places.
    #[inline(always)]
    fn read(&self, place: &Wholes, c: &mut [Floats; 4]) {
        let want = self.want;
        let one = self.b.all[self.level[0] as usize];
        let of = |i: usize| {
            if self.same {
                one
            } else {
                self.b.all[self.level[i] as usize]
            }
        };
        let at = |i: usize| place[i] as u32 as usize;
        match &one.texels {
            Texels::Byte(_) => {
                let mut raw = [0u32; N];
                self.words(place, &mut raw);
                let plain = if one.srgb { 3 } else { 0 };
                for (k, c) in c.iter_mut().enumerate().filter(|k| want[k.0]) {
                    let by = 8 * k as u32;
                    if k < plain {
                        let table = srgb_table();
                        for i in 0..N {
                            c[i] = table[(raw[i] >> by & 255) as usize];
                        }
                    } else {
                        for i in 0..N {
                            c[i] = (raw[i] >> by & 255) as i32 as f32 * (1.0 / 255.0);
                        }
                    }
                }
            }
            Texels::Float(_) => {
                for i in 0..N {
                    if let Texels::Float(v) = &of(i).texels {
                        if let Some(t) = v.get(at(i)) {
                            (0..4).for_each(|k| c[k][i] = t[k]);
                        }
                    }
                }
            }
            Texels::Int(_) => {
                for i in 0..N {
                    if let Texels::Int(v) = &of(i).texels {
                        if let Some(t) = v.get(at(i)) {
                            (0..4).for_each(|k| c[k][i] = f32::from_bits(t[k]));
                        }
                    }
                }
            }
            Texels::Depth(_) => {
                if want[3] {
                    c[3] = [1.0; N];
                }
                for i in 0..N {
                    if let Texels::Depth(v) = &of(i).texels {
                        if let Some(t) = v.get(at(i)) {
                            c[0][i] = *t;
                        }
                    }
                }
            }
        }
        if let Some((r, how)) = self.compare {
            for i in 0..N {
                let yes = compares(how, r[i].max(0.0).min(1.0), c[0][i]);
                c[0][i] = yes as u32 as f32;
            }
            if want != [true, false, false, false] {
                (c[1], c[2], c[3]) = ([0.0; N], [0.0; N], [1.0; N]);
            }
        }
    }
}

/// `a` against `b` as one of WebGL's comparisons says.
#[inline(always)]
pub fn compares(how: u32, a: f32, b: f32) -> bool {
    match how {
        0x200 => false,
        0x201 => a < b,
        0x202 => a == b,
        0x203 => a <= b,
        0x204 => a > b,
        0x205 => a != b,
        0x206 => a >= b,
        _ => true,
    }
}

impl Level {
    /// A pixel by its bits: floats for all but whole numbers.
    pub fn bits(&self, i: usize) -> [u32; 4] {
        match &self.texels {
            Texels::Byte(v) => v[i].map(|c| (c as f32 * (1.0 / 255.0)).to_bits()),
            _ => self.color(i).map(f32::to_bits),
        }
    }

    pub fn set_bits(&mut self, i: usize, c: [u32; 4]) {
        let has = crate::format::kept(self.format).map_or([true; 4], |k| k.2);
        set(&mut self.texels, has, i, c);
    }

    /// Between four pixels.
    pub fn between(&self, x: f32, y: f32) -> [u32; 4] {
        let (w, h) = (self.width as i32, self.height as i32);
        let (fx, fy) = (x.floor(), y.floor());
        let at = |dx: i32, dy: i32| {
            let px = (fx as i32 + dx).clamp(0, w - 1);
            let py = (fy as i32 + dy).clamp(0, h - 1);
            self.bits((py * w + px) as usize).map(f32::from_bits)
        };
        let (a, b, c, d) = (at(0, 0), at(1, 0), at(0, 1), at(1, 1));
        let (tx, ty) = (x - fx, y - fy);
        std::array::from_fn(|k| {
            let top = a[k] + (b[k] - a[k]) * tx;
            let low = c[k] + (d[k] - c[k]) * tx;
            (top + (low - top) * ty).to_bits()
        })
    }

    /// One layer by itself.
    pub fn layer(&self, n: usize) -> Option<Level> {
        let one = self.width as usize * self.height as usize;
        if n >= self.depth as usize {
            return None;
        }
        let r = n * one..(n + 1) * one;
        let texels = match &self.texels {
            Texels::Byte(v) => Texels::Byte(v[r].to_vec()),
            Texels::Float(v) => Texels::Float(v[r].to_vec()),
            Texels::Int(v) => Texels::Int(v[r].to_vec()),
            Texels::Depth(v) => Texels::Depth(v[r].to_vec()),
        };
        Some(Level {
            depth: 1,
            texels,
            ..*self
        })
    }
}

impl Texture {
    /// Put a picture into a level, if there is room for it there.
    pub fn paste(&mut self, side: usize, level: usize, at: [i32; 3], new: &Level) -> Option<()> {
        let l = self.levels.get_mut(level)?.get_mut(side)?.as_mut()?;
        l.mark = Mark::new();
        let fits = |a: i32, n: u32, all: u32| a >= 0 && a as i64 + n as i64 <= all as i64;
        if !fits(at[0], new.width, l.width)
            || !fits(at[1], new.height, l.height)
            || !fits(at[2], new.depth, l.depth)
        {
            return None;
        }
        let (w, h) = (l.width as usize, l.height as usize);
        let n = new.width as usize;
        for z in 0..new.depth as usize {
            for y in 0..new.height as usize {
                let to = ((z + at[2] as usize) * h + y + at[1] as usize) * w + at[0] as usize;
                let from = (z * new.height as usize + y) * n;
                match (&mut l.texels, &new.texels) {
                    (Texels::Byte(a), Texels::Byte(b)) => {
                        a[to..to + n].copy_from_slice(&b[from..from + n])
                    }
                    (Texels::Float(a), Texels::Float(b)) => {
                        a[to..to + n].copy_from_slice(&b[from..from + n])
                    }
                    (Texels::Int(a), Texels::Int(b)) => {
                        a[to..to + n].copy_from_slice(&b[from..from + n])
                    }
                    (Texels::Depth(a), Texels::Depth(b)) => {
                        a[to..to + n].copy_from_slice(&b[from..from + n])
                    }
                    _ => return None,
                }
            }
        }
        Some(())
    }
}

fn set(t: &mut Texels, has: [bool; 4], i: usize, c: [u32; 4]) {
    let f = c.map(f32::from_bits);
    match t {
        Texels::Byte(v) => {
            for k in 0..4 {
                v[i][k] = if has[k] {
                    (f[k].clamp(0.0, 1.0) * 255.0 + 0.5) as u8
                } else if k == 3 {
                    255
                } else {
                    0
                };
            }
        }
        Texels::Float(v) => {
            v[i] = std::array::from_fn(|k| if has[k] { f[k] } else { (k == 3) as u32 as f32 })
        }
        Texels::Int(v) => {
            v[i] = std::array::from_fn(|k| if has[k] { c[k] } else { (k == 3) as u32 })
        }
        Texels::Depth(v) => v[i] = f[0],
    }
}

impl crate::raster::Surface {
    pub fn set_bits(&mut self, i: usize, c: [u32; 4]) {
        set(&mut self.texels, self.has, i, c);
    }

    /// One colour for all of some rows; only the channels in `mask`.
    pub fn wipe(
        &mut self,
        c: [u32; 4],
        mask: [bool; 4],
        rows: impl Iterator<Item = std::ops::Range<usize>>,
    ) {
        let c = if self.srgb && matches!(self.texels, Texels::Byte(_)) {
            crate::format::srgb(c.map(f32::from_bits)).map(f32::to_bits)
        } else {
            c
        };
        let mut one = self.texels.like(1);
        set(&mut one, self.has, 0, c);
        fn fill<T: Copy>(
            v: &mut [[T; 4]],
            c: [T; 4],
            mask: [bool; 4],
            rows: impl Iterator<Item = std::ops::Range<usize>>,
        ) {
            for r in rows {
                if mask == [true; 4] {
                    v[r].fill(c);
                } else {
                    for p in &mut v[r] {
                        (0..4).filter(|k| mask[*k]).for_each(|k| p[k] = c[k]);
                    }
                }
            }
        }
        match (&mut self.texels, one) {
            (Texels::Byte(v), Texels::Byte(c)) => fill(v, c[0], mask, rows),
            (Texels::Float(v), Texels::Float(c)) => fill(v, c[0], mask, rows),
            (Texels::Int(v), Texels::Int(c)) => fill(v, c[0], mask, rows),
            _ => {}
        }
    }
}
