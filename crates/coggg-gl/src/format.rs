//! What WebGL calls the ways to keep a pixel, and how pixels come and go.

use crate::tex::{to_srgb, Level, Texels};

/// The channels a format has, and which of the ways here it is kept in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kept {
    Byte,
    Float,
    Int,
    Depth,
}

pub const ALPHA: u32 = 0x1906;
pub const RGB: u32 = 0x1907;
pub const RGBA: u32 = 0x1908;
pub const LUMINANCE: u32 = 0x1909;
pub const LUMINANCE_ALPHA: u32 = 0x190a;
pub const DEPTH: u32 = 0x1902;
pub const DEPTH_STENCIL: u32 = 0x84f9;
const RED: u32 = 0x1903;
const RG: u32 = 0x8227;
const RED_INTEGER: u32 = 0x8d94;
const RG_INTEGER: u32 = 0x8228;
const RGB_INTEGER: u32 = 0x8d98;
const RGBA_INTEGER: u32 = 0x8d99;

pub const BYTE: u32 = 0x1401;
pub const FLOAT: u32 = 0x1406;
pub const HALF: u32 = 0x140b;
pub const HALF_OES: u32 = 0x8d61;

/// `(how it is kept, sRGB, which channels)`, for a format as a texture or
/// renderbuffer has it.
pub fn kept(format: u32) -> Option<(Kept, bool, [bool; 4])> {
    use Kept::*;
    const R: [bool; 4] = [true, false, false, false];
    const G: [bool; 4] = [true, true, false, false];
    const B: [bool; 4] = [true, true, true, false];
    const A: [bool; 4] = [true; 4];
    Some(match format {
        ALPHA => (Byte, false, [false, false, false, true]),
        RGB | LUMINANCE | 0x8051 | 0x8d62 => (Byte, false, B),
        RGBA | LUMINANCE_ALPHA | 0x8058 | 0x8056 | 0x8057 => (Byte, false, A),
        0x8c40 | 0x8c41 => (Byte, true, B),
        0x8c42 | 0x8c43 => (Byte, true, A),
        RED | 0x8229 => (Byte, false, R),
        RG | 0x822b => (Byte, false, G),
        // Small floats, and those with more than eight bits.
        0x822d | 0x822e | 0x8f94 => (Float, false, R),
        0x822f | 0x8230 | 0x8f95 => (Float, false, G),
        0x881b | 0x8815 | 0x8c3a | 0x8c3d | 0x8f96 => (Float, false, B),
        0x881a | 0x8814 | 0x8059 | 0x8f97 => (Float, false, A),
        0x8231..=0x8236 => (Int, false, R),
        0x8237..=0x823c => (Int, false, G),
        0x8d7d | 0x8d8f | 0x8d77 | 0x8d89 | 0x8d71 | 0x8d83 => (Int, false, B),
        0x8d7c | 0x8d8e | 0x8d76 | 0x8d88 | 0x8d70 | 0x8d82 | 0x906f => (Int, false, A),
        DEPTH | DEPTH_STENCIL | 0x81a5 | 0x81a6 | 0x8cac | 0x88f0 | 0x8cad => (Depth, false, R),
        _ => return None,
    })
}

/// How many values a pixel has in a `format` that scripts give or take.
pub fn channels(format: u32) -> Option<usize> {
    Some(match format {
        ALPHA | LUMINANCE | RED | RED_INTEGER | DEPTH | DEPTH_STENCIL => 1,
        LUMINANCE_ALPHA | RG | RG_INTEGER => 2,
        RGB | RGB_INTEGER | 0x8c40 => 3,
        RGBA | RGBA_INTEGER | 0x8c42 => 4,
        _ => return None,
    })
}

/// Bytes of one pixel.
pub fn pixel_size(format: u32, ty: u32) -> Option<usize> {
    let n = channels(format)?;
    Some(match ty {
        0x1400 | BYTE => n,
        0x1402 | 0x1403 | HALF | HALF_OES => 2 * n,
        0x1404 | 0x1405 | FLOAT => 4 * n,
        0x8033 | 0x8034 | 0x8363 => 2,
        0x8368 | 0x8c3b | 0x8c3e | 0x84fa => 4,
        0x8dad => 8,
        _ => return None,
    })
}

pub fn from_half(h: u16) -> f32 {
    let (s, e, m) = ((h as u32 >> 15) << 31, h as u32 >> 10 & 31, h as u32 & 1023);
    let v = match e {
        0 => m as f32 * 5.960_464_5e-8,
        31 if m == 0 => f32::INFINITY,
        31 => f32::NAN,
        _ => f32::from_bits((e + 112) << 23 | m << 13),
    };
    f32::from_bits(v.to_bits() | s)
}

pub fn to_half(v: f32) -> u16 {
    let b = v.to_bits();
    let s = (b >> 16 & 0x8000) as u16;
    let a = f32::from_bits(b & 0x7fff_ffff);
    if a.is_nan() {
        return s | 0x7e00;
    }
    if a >= 65520.0 {
        return s | 0x7c00;
    }
    if a < 6.103_515_6e-5 {
        return s | (a * 16_777_216.0).round_ties_even() as u16;
    }
    let r = a.to_bits() + 0xfff + (b >> 13 & 1);
    s | ((r >> 13) - (112 << 10)) as u16
}

/// How scripts keep the rows they give or take.
#[derive(Clone, Copy, Debug)]
pub struct Rows {
    pub align: usize,
    pub length: usize,
    pub skip_pixels: usize,
    pub skip_rows: usize,
    pub image_height: usize,
    pub skip_images: usize,
    pub flip: bool,
    pub multiply: bool,
}

impl Default for Rows {
    fn default() -> Self {
        Rows {
            align: 4,
            length: 0,
            skip_pixels: 0,
            skip_rows: 0,
            image_height: 0,
            skip_images: 0,
            flip: false,
            multiply: false,
        }
    }
}

impl Rows {
    /// Bytes from one row to the next, and from one image to the next.
    fn steps(&self, w: usize, h: usize, pixel: usize) -> (usize, usize) {
        let row = if self.length > 0 { self.length } else { w };
        let row = (row * pixel).div_ceil(self.align) * self.align;
        let high = if self.image_height > 0 {
            self.image_height
        } else {
            h
        };
        (row, row * high)
    }

    fn first(&self, w: usize, h: usize, pixel: usize) -> usize {
        let (row, image) = self.steps(w, h, pixel);
        self.skip_images * image + self.skip_rows * row + self.skip_pixels * pixel
    }

    /// Bytes that a picture takes.
    pub fn needs(&self, w: usize, h: usize, d: usize, pixel: usize) -> usize {
        if w == 0 || h == 0 || d == 0 {
            return 0;
        }
        let (row, image) = self.steps(w, h, pixel);
        self.first(w, h, pixel) + (d - 1) * image + (h - 1) * row + w * pixel
    }
}

/// One pixel that a script gave, as floats or, for whole numbers, their bits.
fn read(format: u32, ty: u32, p: &[u8]) -> [f32; 4] {
    let mut v = [0.0f32; 4];
    let two = |i: usize| u16::from_le_bytes([p[i], p[i + 1]]);
    let four = |i: usize| u32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]]);
    let n = channels(format).unwrap_or(4);
    let whole = matches!(
        format,
        RED_INTEGER | RG_INTEGER | RGB_INTEGER | RGBA_INTEGER
    );
    match ty {
        0x8033 => {
            let t = two(0) as u32;
            v = [12, 8, 4, 0].map(|s| (t >> s & 15) as f32 / 15.0);
        }
        0x8034 => {
            let t = two(0) as u32;
            v = [11, 6, 1, 0].map(|s| (t >> s & 31) as f32 / 31.0);
            v[3] = (t & 1) as f32;
        }
        0x8363 => {
            let t = two(0) as u32;
            v = [
                (t >> 11) as f32 / 31.0,
                (t >> 5 & 63) as f32 / 63.0,
                (t & 31) as f32 / 31.0,
                1.0,
            ];
        }
        0x8368 => {
            let t = four(0);
            let c = [t & 1023, t >> 10 & 1023, t >> 20 & 1023, t >> 30];
            v = if whole {
                c.map(f32::from_bits)
            } else {
                [
                    c[0] as f32 / 1023.0,
                    c[1] as f32 / 1023.0,
                    c[2] as f32 / 1023.0,
                    c[3] as f32 / 3.0,
                ]
            };
        }
        0x8c3b => {
            let t = four(0);
            // Six bits after the point, or five; the exponent like a half's.
            v[0] = from_half(((t & 0x7ff) << 4) as u16);
            v[1] = from_half(((t >> 11 & 0x7ff) << 4) as u16);
            v[2] = from_half(((t >> 22) << 5) as u16);
            v[3] = 1.0;
        }
        0x8c3e => {
            let t = four(0);
            let by = 2f32.powi((t >> 27) as i32 - 24);
            v = [t & 511, t >> 9 & 511, t >> 18 & 511, 0].map(|c| c as f32 * by);
            v[3] = 1.0;
        }
        0x84fa => v[0] = (four(0) >> 8) as f32 / 16_777_215.0,
        0x8dad => v[0] = f32::from_bits(four(0)),
        _ => {
            for (i, v) in v.iter_mut().enumerate().take(n) {
                *v = match (ty, whole) {
                    (BYTE, false) => p[i] as f32 * (1.0 / 255.0),
                    (BYTE, true) => f32::from_bits(p[i] as u32),
                    (0x1400, false) => (p[i] as i8 as f32 / 127.0).max(-1.0),
                    (0x1400, true) => f32::from_bits(p[i] as i8 as i32 as u32),
                    (0x1403, false) => two(2 * i) as f32 / 65535.0,
                    (0x1403, true) => f32::from_bits(two(2 * i) as u32),
                    (0x1402, false) => (two(2 * i) as i16 as f32 / 32767.0).max(-1.0),
                    (0x1402, true) => f32::from_bits(two(2 * i) as i16 as i32 as u32),
                    (HALF | HALF_OES, _) => from_half(two(2 * i)),
                    (0x1405, false) => (four(4 * i) as f64 / u32::MAX as f64) as f32,
                    _ => f32::from_bits(four(4 * i)),
                };
            }
        }
    }
    let one = if whole { f32::from_bits(1) } else { 1.0 };
    match format {
        ALPHA => [0.0, 0.0, 0.0, v[0]],
        LUMINANCE => [v[0], v[0], v[0], 1.0],
        LUMINANCE_ALPHA => [v[0], v[0], v[0], v[1]],
        RED | RED_INTEGER => [v[0], 0.0, 0.0, one],
        RG | RG_INTEGER => [v[0], v[1], 0.0, one],
        RGB | RGB_INTEGER | 0x8c40 => [v[0], v[1], v[2], one],
        _ => v,
    }
}

fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Pixels a script gave, as `internal` keeps them. `data` is long enough.
pub fn unpack(
    internal: u32,
    (format, ty): (u32, u32),
    data: &[u8],
    [w, h, d]: [usize; 3],
    rows: &Rows,
) -> Option<Level> {
    let (kept, srgb, has) = kept(internal)?;
    let pixel = pixel_size(format, ty)?;
    let (row, image) = rows.steps(w, h, pixel);
    let first = rows.first(w, h, pixel);
    let n = w * h * d;
    let mut texels = match kept {
        Kept::Byte => Texels::Byte(Vec::with_capacity(n)),
        Kept::Float => Texels::Float(Vec::with_capacity(n)),
        Kept::Int => Texels::Int(Vec::with_capacity(n)),
        Kept::Depth => Texels::Depth(Vec::with_capacity(n)),
    };
    let simple = ty == BYTE && format == RGBA && has == [true; 4] && !rows.multiply;
    for z in 0..d {
        for y in 0..h {
            let y = if rows.flip { h - 1 - y } else { y };
            let at = first + z * image + y * row;
            let line = &data[at..at + w * pixel];
            if let (Texels::Byte(t), true) = (&mut texels, simple) {
                t.extend(line.chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]]));
                continue;
            }
            for p in line.chunks_exact(pixel) {
                let mut c = read(format, ty, p);
                if rows.multiply {
                    (0..3).for_each(|k| c[k] *= c[3]);
                }
                for k in 0..4 {
                    if !has[k] && kept != Kept::Depth {
                        c[k] = match (k, kept) {
                            (3, Kept::Int) => f32::from_bits(1),
                            (3, _) => 1.0,
                            _ => 0.0,
                        };
                    }
                }
                match &mut texels {
                    Texels::Byte(t) => t.push(c.map(byte)),
                    Texels::Float(t) => t.push(c),
                    Texels::Int(t) => t.push(c.map(f32::to_bits)),
                    Texels::Depth(t) => t.push(c[0]),
                }
            }
        }
    }
    Some(Level {
        width: w as u32,
        height: h as u32,
        depth: d as u32,
        format: internal,
        srgb,
        texels,
        mark: Default::default(),
    })
}

/// An empty picture of a format.
pub fn blank(internal: u32, [w, h, d]: [usize; 3]) -> Option<Level> {
    let (kept, srgb, has) = kept(internal)?;
    let n = w * h * d;
    let a = !has[3];
    let texels = match kept {
        Kept::Byte => Texels::Byte(vec![[0, 0, 0, if a { 255 } else { 0 }]; n]),
        Kept::Float => Texels::Float(vec![[0.0, 0.0, 0.0, if a { 1.0 } else { 0.0 }]; n]),
        Kept::Int => Texels::Int(vec![[0, 0, 0, a as u32]; n]),
        Kept::Depth => Texels::Depth(vec![0.0; n]),
    };
    Some(Level {
        width: w as u32,
        height: h as u32,
        depth: d as u32,
        format: internal,
        srgb,
        texels,
        mark: Default::default(),
    })
}

/// Write one pixel the way a script wants it. For whole numbers `c` are bits.
pub fn pack(format: u32, ty: u32, c: [u32; 4], out: &mut [u8]) {
    let f = c.map(f32::from_bits);
    let whole = matches!(
        format,
        RED_INTEGER | RG_INTEGER | RGB_INTEGER | RGBA_INTEGER
    );
    let n = channels(format).unwrap_or(4);
    let f = if format == ALPHA { [f[3]; 4] } else { f };
    match ty {
        0x8033 | 0x8034 | 0x8363 => {
            let q = |v: f32, m: f32| (v.clamp(0.0, 1.0) * m + 0.5) as u16;
            let v = match ty {
                0x8033 => {
                    q(f[0], 15.0) << 12 | q(f[1], 15.0) << 8 | q(f[2], 15.0) << 4 | q(f[3], 15.0)
                }
                0x8034 => {
                    q(f[0], 31.0) << 11 | q(f[1], 31.0) << 6 | q(f[2], 31.0) << 1 | q(f[3], 1.0)
                }
                _ => q(f[0], 31.0) << 11 | q(f[1], 63.0) << 5 | q(f[2], 31.0),
            };
            out[..2].copy_from_slice(&v.to_le_bytes());
        }
        _ => {
            for i in 0..n {
                match (ty, whole) {
                    (BYTE, false) => out[i] = byte(f[i]),
                    (BYTE | 0x1400, true) => out[i] = c[i] as u8,
                    (0x1400, false) => out[i] = (f[i].clamp(-1.0, 1.0) * 127.0).round() as i8 as u8,
                    (0x1402 | 0x1403, _) => {
                        out[2 * i..2 * i + 2].copy_from_slice(&(c[i] as u16).to_le_bytes())
                    }
                    (HALF | HALF_OES, _) => {
                        out[2 * i..2 * i + 2].copy_from_slice(&to_half(f[i]).to_le_bytes())
                    }
                    (FLOAT, _) => out[4 * i..4 * i + 4].copy_from_slice(&f[i].to_le_bytes()),
                    _ => out[4 * i..4 * i + 4].copy_from_slice(&c[i].to_le_bytes()),
                }
            }
        }
    }
}

/// A colour to be kept as sRGB.
pub fn srgb(c: [f32; 4]) -> [f32; 4] {
    [to_srgb(c[0]), to_srgb(c[1]), to_srgb(c[2]), c[3]]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves_go_there_and_back() {
        for h in 0..=u16::MAX {
            let f = from_half(h);
            if !f.is_nan() {
                assert_eq!(to_half(f), h, "{f}");
            }
        }
        assert_eq!(
            (to_half(1.0), to_half(1e9), to_half(0.1)),
            (0x3c00, 0x7c00, 0x2e66)
        );
    }

    #[test]
    fn rows_are_where_they_are_said_to_be() {
        let r = Rows::default();
        assert_eq!(r.needs(3, 2, 1, 3), 12 + 9);
        let data: Vec<u8> = (0..32).collect();
        let l = unpack(RGB, (RGB, BYTE), &data, [3, 2, 1], &r).unwrap();
        let Texels::Byte(t) = &l.texels else { panic!() };
        assert_eq!((t[0], t[3]), ([0, 1, 2, 255], [12, 13, 14, 255]));
        let f = Rows { flip: true, ..r };
        let l = unpack(LUMINANCE, (LUMINANCE, BYTE), &data, [3, 2, 1], &f).unwrap();
        let Texels::Byte(t) = &l.texels else { panic!() };
        assert_eq!(t[0], [4, 4, 4, 255]);
    }
}
