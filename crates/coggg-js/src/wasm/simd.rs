//! Vectors of 128 bits. Written so that the compiler can use the machine's
//! own vectors.

use super::num::*;
use std::array::from_fn;

macro_rules! lanes {
    ($($get:ident $put:ident $t:ty, $n:literal, $b:literal;)*) => {
        $(
            #[inline(always)]
            fn $get(v: u128) -> [$t; $n] {
                let b = v.to_le_bytes();
                from_fn(|i| <$t>::from_le_bytes(from_fn(|k| b[i * $b + k])))
            }
            #[inline(always)]
            fn $put(v: [$t; $n]) -> u128 {
                let mut b = [0; 16];
                for i in 0..$n {
                    let x = v[i].to_le_bytes();
                    for k in 0..$b {
                        b[i * $b + k] = x[k];
                    }
                }
                u128::from_le_bytes(b)
            }
        )*
    };
}

lanes! {
    i8s of_i8s i8, 16, 1;
    u8s of_u8s u8, 16, 1;
    i16s of_i16s i16, 8, 2;
    u16s of_u16s u16, 8, 2;
    i32s of_i32s i32, 4, 4;
    u32s of_u32s u32, 4, 4;
    i64s of_i64s i64, 2, 8;
    u64s of_u64s u64, 2, 8;
    f32s of_f32s f32, 4, 4;
    f64s of_f64s f64, 2, 8;
}

#[inline(always)]
fn map<T: Copy, U, const N: usize>(a: [T; N], f: impl Fn(T) -> U) -> [U; N] {
    from_fn(|i| f(a[i]))
}
#[inline(always)]
fn zip<T: Copy, U, const N: usize>(a: [T; N], b: [T; N], f: impl Fn(T, T) -> U) -> [U; N] {
    from_fn(|i| f(a[i], b[i]))
}

/// All ones or all zeros.
macro_rules! mask {
    ($t:ty, $b:expr) => {
        if $b {
            !0 as $t
        } else {
            0 as $t
        }
    };
}

fn sat8(v: i16) -> i8 {
    v.clamp(-128, 127) as i8
}
fn sat_u8(v: i16) -> u8 {
    v.clamp(0, 255) as u8
}
fn sat16(v: i32) -> i16 {
    v.clamp(-32768, 32767) as i16
}
fn sat_u16(v: i32) -> u16 {
    v.clamp(0, 65535) as u16
}

/// Those with one operand. A number as the result is in the low bits.
pub fn v1(op: u8, a: u128) -> u128 {
    match op {
        15 => of_u8s([a as u8; 16]),
        16 => of_u16s([a as u16; 8]),
        17 | 19 => of_u32s([a as u32; 4]),
        18 | 20 => of_u64s([a as u64; 2]),
        77 => !a,
        83 => (a != 0) as u128,
        94 => {
            let v = f64s(a);
            of_f32s([quiet32(v[0] as f32), quiet32(v[1] as f32), 0.0, 0.0])
        }
        95 => {
            let v = f32s(a);
            of_f64s([quiet64(v[0] as f64), quiet64(v[1] as f64)])
        }
        96 => of_i8s(map(i8s(a), i8::wrapping_abs)),
        97 => of_i8s(map(i8s(a), i8::wrapping_neg)),
        98 => of_u8s(map(u8s(a), |v| v.count_ones() as u8)),
        99 => u8s(a).iter().all(|v| *v != 0) as u128,
        100 => bits(&map(i8s(a), |v| v < 0)),
        103..=106 => of_f32s(map(f32s(a), |v| round32(op - 103, v))),
        116 | 117 => of_f64s(map(f64s(a), |v| round64(op - 116, v))),
        122 => of_f64s(map(f64s(a), |v| round64(2, v))),
        148 => of_f64s(map(f64s(a), |v| round64(3, v))),
        124 => {
            let v = i8s(a);
            of_i16s(from_fn(|i| v[2 * i] as i16 + v[2 * i + 1] as i16))
        }
        125 => {
            let v = u8s(a);
            of_u16s(from_fn(|i| v[2 * i] as u16 + v[2 * i + 1] as u16))
        }
        126 => {
            let v = i16s(a);
            of_i32s(from_fn(|i| v[2 * i] as i32 + v[2 * i + 1] as i32))
        }
        127 => {
            let v = u16s(a);
            of_u32s(from_fn(|i| v[2 * i] as u32 + v[2 * i + 1] as u32))
        }
        128 => of_i16s(map(i16s(a), i16::wrapping_abs)),
        129 => of_i16s(map(i16s(a), i16::wrapping_neg)),
        131 => u16s(a).iter().all(|v| *v != 0) as u128,
        132 => bits(&map(i16s(a), |v| v < 0)),
        135 | 136 => {
            let v = i8s(a);
            of_i16s(from_fn(|i| v[i + (op as usize - 135) * 8] as i16))
        }
        137 | 138 => {
            let v = u8s(a);
            of_u16s(from_fn(|i| v[i + (op as usize - 137) * 8] as u16))
        }
        160 => of_i32s(map(i32s(a), i32::wrapping_abs)),
        161 => of_i32s(map(i32s(a), i32::wrapping_neg)),
        163 => u32s(a).iter().all(|v| *v != 0) as u128,
        164 => bits(&map(i32s(a), |v| v < 0)),
        167 | 168 => {
            let v = i16s(a);
            of_i32s(from_fn(|i| v[i + (op as usize - 167) * 4] as i32))
        }
        169 | 170 => {
            let v = u16s(a);
            of_u32s(from_fn(|i| v[i + (op as usize - 169) * 4] as u32))
        }
        192 => of_i64s(map(i64s(a), i64::wrapping_abs)),
        193 => of_i64s(map(i64s(a), i64::wrapping_neg)),
        195 => u64s(a).iter().all(|v| *v != 0) as u128,
        196 => bits(&map(i64s(a), |v| v < 0)),
        199 | 200 => {
            let v = i32s(a);
            of_i64s(from_fn(|i| v[i + (op as usize - 199) * 2] as i64))
        }
        201 | 202 => {
            let v = u32s(a);
            of_u64s(from_fn(|i| v[i + (op as usize - 201) * 2] as u64))
        }
        224 => of_u32s(map(u32s(a), |v| v & 0x7fff_ffff)),
        225 => of_u32s(map(u32s(a), |v| v ^ 0x8000_0000)),
        227 => of_f32s(map(f32s(a), f32::sqrt)),
        236 => of_u64s(map(u64s(a), |v| v & !(1 << 63))),
        237 => of_u64s(map(u64s(a), |v| v ^ (1 << 63))),
        239 => of_f64s(map(f64s(a), f64::sqrt)),
        248 => of_i32s(map(f32s(a), |v| v as i32)),
        249 => of_u32s(map(f32s(a), |v| v as u32)),
        250 => of_f32s(map(i32s(a), |v| v as f32)),
        251 => of_f32s(map(u32s(a), |v| v as f32)),
        252 => {
            let v = f64s(a);
            of_i32s([v[0] as i32, v[1] as i32, 0, 0])
        }
        253 => {
            let v = f64s(a);
            of_u32s([v[0] as u32, v[1] as u32, 0, 0])
        }
        254 => {
            let v = i32s(a);
            of_f64s([v[0] as f64, v[1] as f64])
        }
        255 => {
            let v = u32s(a);
            of_f64s([v[0] as f64, v[1] as f64])
        }
        _ => unreachable!("vector instruction {op}"),
    }
}

fn bits(all: &[bool]) -> u128 {
    let bit = |(i, b): (usize, &bool)| (*b as u128) << i;
    all.iter().enumerate().map(bit).sum()
}

macro_rules! compare {
    ($get:ident, $a:expr, $b:expr, $put:ident, $t:ty, $o:tt) => {
        $put(zip($get($a), $get($b), |x, y| mask!($t, x $o y)))
    };
}

/// Those with two operands; for shifts the second is a number.
pub fn v2(op: u8, a: u128, b: u128) -> u128 {
    let n = b as u32;
    match op {
        14 => {
            let (v, i) = (u8s(a), u8s(b));
            of_u8s(map(i, |i| v.get(i as usize).copied().unwrap_or(0)))
        }
        35 => compare!(u8s, a, b, of_u8s, u8, ==),
        36 => compare!(u8s, a, b, of_u8s, u8, !=),
        37 => compare!(i8s, a, b, of_u8s, u8, <),
        38 => compare!(u8s, a, b, of_u8s, u8, <),
        39 => compare!(i8s, a, b, of_u8s, u8, >),
        40 => compare!(u8s, a, b, of_u8s, u8, >),
        41 => compare!(i8s, a, b, of_u8s, u8, <=),
        42 => compare!(u8s, a, b, of_u8s, u8, <=),
        43 => compare!(i8s, a, b, of_u8s, u8, >=),
        44 => compare!(u8s, a, b, of_u8s, u8, >=),
        45 => compare!(u16s, a, b, of_u16s, u16, ==),
        46 => compare!(u16s, a, b, of_u16s, u16, !=),
        47 => compare!(i16s, a, b, of_u16s, u16, <),
        48 => compare!(u16s, a, b, of_u16s, u16, <),
        49 => compare!(i16s, a, b, of_u16s, u16, >),
        50 => compare!(u16s, a, b, of_u16s, u16, >),
        51 => compare!(i16s, a, b, of_u16s, u16, <=),
        52 => compare!(u16s, a, b, of_u16s, u16, <=),
        53 => compare!(i16s, a, b, of_u16s, u16, >=),
        54 => compare!(u16s, a, b, of_u16s, u16, >=),
        55 => compare!(u32s, a, b, of_u32s, u32, ==),
        56 => compare!(u32s, a, b, of_u32s, u32, !=),
        57 => compare!(i32s, a, b, of_u32s, u32, <),
        58 => compare!(u32s, a, b, of_u32s, u32, <),
        59 => compare!(i32s, a, b, of_u32s, u32, >),
        60 => compare!(u32s, a, b, of_u32s, u32, >),
        61 => compare!(i32s, a, b, of_u32s, u32, <=),
        62 => compare!(u32s, a, b, of_u32s, u32, <=),
        63 => compare!(i32s, a, b, of_u32s, u32, >=),
        64 => compare!(u32s, a, b, of_u32s, u32, >=),
        65 => compare!(f32s, a, b, of_u32s, u32, ==),
        66 => compare!(f32s, a, b, of_u32s, u32, !=),
        67 => compare!(f32s, a, b, of_u32s, u32, <),
        68 => compare!(f32s, a, b, of_u32s, u32, >),
        69 => compare!(f32s, a, b, of_u32s, u32, <=),
        70 => compare!(f32s, a, b, of_u32s, u32, >=),
        71 => compare!(f64s, a, b, of_u64s, u64, ==),
        72 => compare!(f64s, a, b, of_u64s, u64, !=),
        73 => compare!(f64s, a, b, of_u64s, u64, <),
        74 => compare!(f64s, a, b, of_u64s, u64, >),
        75 => compare!(f64s, a, b, of_u64s, u64, <=),
        76 => compare!(f64s, a, b, of_u64s, u64, >=),
        78 => a & b,
        79 => a & !b,
        80 => a | b,
        81 => a ^ b,
        101 => {
            let (x, y) = (i16s(a), i16s(b));
            of_i8s(from_fn(|i| sat8(if i < 8 { x[i] } else { y[i - 8] })))
        }
        102 => {
            let (x, y) = (i16s(a), i16s(b));
            of_u8s(from_fn(|i| sat_u8(if i < 8 { x[i] } else { y[i - 8] })))
        }
        107 => of_u8s(map(u8s(a), |v| v << (n & 7))),
        108 => of_i8s(map(i8s(a), |v| v >> (n & 7))),
        109 => of_u8s(map(u8s(a), |v| v >> (n & 7))),
        110 => of_u8s(zip(u8s(a), u8s(b), u8::wrapping_add)),
        111 => of_i8s(zip(i8s(a), i8s(b), i8::saturating_add)),
        112 => of_u8s(zip(u8s(a), u8s(b), u8::saturating_add)),
        113 => of_u8s(zip(u8s(a), u8s(b), u8::wrapping_sub)),
        114 => of_i8s(zip(i8s(a), i8s(b), i8::saturating_sub)),
        115 => of_u8s(zip(u8s(a), u8s(b), u8::saturating_sub)),
        118 => of_i8s(zip(i8s(a), i8s(b), Ord::min)),
        119 => of_u8s(zip(u8s(a), u8s(b), Ord::min)),
        120 => of_i8s(zip(i8s(a), i8s(b), Ord::max)),
        121 => of_u8s(zip(u8s(a), u8s(b), Ord::max)),
        123 => of_u8s(zip(u8s(a), u8s(b), |x, y| {
            ((x as u16 + y as u16 + 1) >> 1) as u8
        })),
        130 => of_i16s(zip(i16s(a), i16s(b), |x, y| {
            sat16((x as i32 * y as i32 + 0x4000) >> 15)
        })),
        133 => {
            let (x, y) = (i32s(a), i32s(b));
            of_i16s(from_fn(|i| sat16(if i < 4 { x[i] } else { y[i - 4] })))
        }
        134 => {
            let (x, y) = (i32s(a), i32s(b));
            of_u16s(from_fn(|i| sat_u16(if i < 4 { x[i] } else { y[i - 4] })))
        }
        139 => of_u16s(map(u16s(a), |v| v << (n & 15))),
        140 => of_i16s(map(i16s(a), |v| v >> (n & 15))),
        141 => of_u16s(map(u16s(a), |v| v >> (n & 15))),
        142 => of_u16s(zip(u16s(a), u16s(b), u16::wrapping_add)),
        143 => of_i16s(zip(i16s(a), i16s(b), i16::saturating_add)),
        144 => of_u16s(zip(u16s(a), u16s(b), u16::saturating_add)),
        145 => of_u16s(zip(u16s(a), u16s(b), u16::wrapping_sub)),
        146 => of_i16s(zip(i16s(a), i16s(b), i16::saturating_sub)),
        147 => of_u16s(zip(u16s(a), u16s(b), u16::saturating_sub)),
        149 => of_u16s(zip(u16s(a), u16s(b), u16::wrapping_mul)),
        150 => of_i16s(zip(i16s(a), i16s(b), Ord::min)),
        151 => of_u16s(zip(u16s(a), u16s(b), Ord::min)),
        152 => of_i16s(zip(i16s(a), i16s(b), Ord::max)),
        153 => of_u16s(zip(u16s(a), u16s(b), Ord::max)),
        155 => of_u16s(zip(u16s(a), u16s(b), |x, y| {
            ((x as u32 + y as u32 + 1) >> 1) as u16
        })),
        156 | 157 => {
            let (x, y, k) = (i8s(a), i8s(b), (op as usize - 156) * 8);
            of_i16s(from_fn(|i| x[i + k] as i16 * y[i + k] as i16))
        }
        158 | 159 => {
            let (x, y, k) = (u8s(a), u8s(b), (op as usize - 158) * 8);
            of_u16s(from_fn(|i| x[i + k] as u16 * y[i + k] as u16))
        }
        171 => of_u32s(map(u32s(a), |v| v << (n & 31))),
        172 => of_i32s(map(i32s(a), |v| v >> (n & 31))),
        173 => of_u32s(map(u32s(a), |v| v >> (n & 31))),
        174 => of_u32s(zip(u32s(a), u32s(b), u32::wrapping_add)),
        177 => of_u32s(zip(u32s(a), u32s(b), u32::wrapping_sub)),
        181 => of_u32s(zip(u32s(a), u32s(b), u32::wrapping_mul)),
        182 => of_i32s(zip(i32s(a), i32s(b), Ord::min)),
        183 => of_u32s(zip(u32s(a), u32s(b), Ord::min)),
        184 => of_i32s(zip(i32s(a), i32s(b), Ord::max)),
        185 => of_u32s(zip(u32s(a), u32s(b), Ord::max)),
        186 => {
            let (x, y) = (i16s(a), i16s(b));
            of_i32s(from_fn(|i| {
                let k = 2 * i;
                (x[k] as i32 * y[k] as i32).wrapping_add(x[k + 1] as i32 * y[k + 1] as i32)
            }))
        }
        188 | 189 => {
            let (x, y, k) = (i16s(a), i16s(b), (op as usize - 188) * 4);
            of_i32s(from_fn(|i| x[i + k] as i32 * y[i + k] as i32))
        }
        190 | 191 => {
            let (x, y, k) = (u16s(a), u16s(b), (op as usize - 190) * 4);
            of_u32s(from_fn(|i| x[i + k] as u32 * y[i + k] as u32))
        }
        203 => of_u64s(map(u64s(a), |v| v << (n & 63))),
        204 => of_i64s(map(i64s(a), |v| v >> (n & 63))),
        205 => of_u64s(map(u64s(a), |v| v >> (n & 63))),
        206 => of_u64s(zip(u64s(a), u64s(b), u64::wrapping_add)),
        209 => of_u64s(zip(u64s(a), u64s(b), u64::wrapping_sub)),
        213 => of_u64s(zip(u64s(a), u64s(b), u64::wrapping_mul)),
        214 => compare!(u64s, a, b, of_u64s, u64, ==),
        215 => compare!(u64s, a, b, of_u64s, u64, !=),
        216 => compare!(i64s, a, b, of_u64s, u64, <),
        217 => compare!(i64s, a, b, of_u64s, u64, >),
        218 => compare!(i64s, a, b, of_u64s, u64, <=),
        219 => compare!(i64s, a, b, of_u64s, u64, >=),
        220 | 221 => {
            let (x, y, k) = (i32s(a), i32s(b), (op as usize - 220) * 2);
            of_i64s(from_fn(|i| x[i + k] as i64 * y[i + k] as i64))
        }
        222 | 223 => {
            let (x, y, k) = (u32s(a), u32s(b), (op as usize - 222) * 2);
            of_u64s(from_fn(|i| x[i + k] as u64 * y[i + k] as u64))
        }
        228 => of_f32s(zip(f32s(a), f32s(b), |x, y| x + y)),
        229 => of_f32s(zip(f32s(a), f32s(b), |x, y| x - y)),
        230 => of_f32s(zip(f32s(a), f32s(b), |x, y| x * y)),
        231 => of_f32s(zip(f32s(a), f32s(b), |x, y| x / y)),
        232 => of_f32s(zip(f32s(a), f32s(b), min32)),
        233 => of_f32s(zip(f32s(a), f32s(b), max32)),
        234 => of_f32s(zip(f32s(a), f32s(b), |x, y| if y < x { y } else { x })),
        235 => of_f32s(zip(f32s(a), f32s(b), |x, y| if x < y { y } else { x })),
        240 => of_f64s(zip(f64s(a), f64s(b), |x, y| x + y)),
        241 => of_f64s(zip(f64s(a), f64s(b), |x, y| x - y)),
        242 => of_f64s(zip(f64s(a), f64s(b), |x, y| x * y)),
        243 => of_f64s(zip(f64s(a), f64s(b), |x, y| x / y)),
        244 => of_f64s(zip(f64s(a), f64s(b), min64)),
        245 => of_f64s(zip(f64s(a), f64s(b), max64)),
        246 => of_f64s(zip(f64s(a), f64s(b), |x, y| if y < x { y } else { x })),
        247 => of_f64s(zip(f64s(a), f64s(b), |x, y| if x < y { y } else { x })),
        _ => unreachable!("vector instruction {op}"),
    }
}

/// `bitselect`
pub fn select(a: u128, b: u128, mask: u128) -> u128 {
    (a & mask) | (b & !mask)
}

/// Where the standard leaves a choice, these do what the exact ones do.
pub fn relaxed2(op: u8, a: u128, b: u128) -> u128 {
    match op {
        0x00 => v2(14, a, b),
        0x0d => v2(232, a, b),
        0x0e => v2(233, a, b),
        0x0f => v2(244, a, b),
        0x10 => v2(245, a, b),
        0x11 => v2(130, a, b),
        _ => dot(a, b),
    }
}

/// `i16x8.relaxed_dot_i8x16_i7x16_s`
fn dot(a: u128, b: u128) -> u128 {
    let (x, y) = (i8s(a), i8s(b));
    of_i16s(from_fn(|i| {
        let k = 2 * i;
        (x[k] as i16 * y[k] as i16).wrapping_add(x[k + 1] as i16 * y[k + 1] as i16)
    }))
}

pub fn relaxed3(op: u8, a: u128, b: u128, c: u128) -> u128 {
    match op {
        0x05 | 0x06 => {
            let (x, y, z) = (f32s(a), f32s(b), f32s(c));
            let sign = if op == 6 { -1.0 } else { 1.0 };
            of_f32s(from_fn(|i| sign * x[i] * y[i] + z[i]))
        }
        0x07 | 0x08 => {
            let (x, y, z) = (f64s(a), f64s(b), f64s(c));
            let sign = if op == 8 { -1.0 } else { 1.0 };
            of_f64s(from_fn(|i| sign * x[i] * y[i] + z[i]))
        }
        0x09..=0x0c => select(a, b, c),
        _ => {
            let (x, z) = (i16s(dot(a, b)), i32s(c));
            of_i32s(from_fn(|i| {
                (x[2 * i] as i32 + x[2 * i + 1] as i32).wrapping_add(z[i])
            }))
        }
    }
}

pub fn shuffle(a: u128, b: u128, lanes: u128) -> u128 {
    let (a, b) = (u8s(a), u8s(b));
    of_u8s(map(u8s(lanes), |i| {
        let i = i as usize & 31;
        if i < 16 {
            a[i]
        } else {
            b[i - 16]
        }
    }))
}

/// Read a lane, or replace it by `v`.
pub fn lane(op: u8, a: u128, lane: u32, v: u64) -> u128 {
    let put = |bits: u32| {
        let mask = ((1u128 << bits) - 1) << (lane * bits);
        (a & !mask) | (((v as u128) << (lane * bits)) & mask)
    };
    match op {
        21 => (a >> (lane * 8)) as i8 as i32 as u32 as u128,
        22 => (a >> (lane * 8)) as u8 as u128,
        24 => (a >> (lane * 16)) as i16 as i32 as u32 as u128,
        25 => (a >> (lane * 16)) as u16 as u128,
        27 | 31 => (a >> (lane * 32)) as u32 as u128,
        29 | 33 => (a >> (lane * 64)) as u64 as u128,
        23 => put(8),
        26 => put(16),
        28 | 32 => put(32),
        _ => put(64),
    }
}

/// How many bytes a memory instruction reads or writes.
pub fn size(op: u8) -> usize {
    match op {
        0 | 11 => 16,
        1..=6 | 10 | 87 | 91 | 93 => 8,
        7 | 84 | 88 => 1,
        8 | 85 | 89 => 2,
        _ => 4,
    }
}

/// What a memory instruction makes of the bytes `v` that it read; `old` is
/// the vector whose lane it replaces.
pub fn loaded(op: u8, v: u128, old: u128, at: u32) -> u128 {
    match op {
        0 | 92 | 93 => v,
        1 => v1(135, v),
        2 => v1(137, v),
        3 => v1(167, v),
        4 => v1(169, v),
        5 => v1(199, v),
        6 => v1(201, v),
        7 => v1(15, v),
        8 => v1(16, v),
        9 => v1(17, v),
        10 => v1(18, v),
        84 => lane(23, old, at, v as u64),
        85 => lane(26, old, at, v as u64),
        86 => lane(28, old, at, v as u64),
        _ => lane(30, old, at, v as u64),
    }
}

/// What a memory instruction writes.
pub fn stored(op: u8, v: u128, at: u32) -> u128 {
    if op == 11 {
        v
    } else {
        v >> (at * 8 * size(op) as u32)
    }
}
