//! Sines, powers and the like, without branches, so that the processor does
//! several at once. Good to about the last digit or two of a float, which is
//! more than graphics cards promise.

use std::f32::consts::{FRAC_PI_2, PI};

#[inline(always)]
fn flip(v: f32, on: bool) -> f32 {
    f32::from_bits(v.to_bits() ^ ((on as u32) << 31))
}

/// Sine of `x` minus `turns` half circles.
#[inline(always)]
fn sine(x: f32, turns: f32) -> f32 {
    let r = x - turns * 3.140_625 - turns * 9.676_536e-4;
    let r2 = r * r;
    let p = 2.606_161_5e-6;
    let p = p * r2 - 1.980_948_2e-4;
    let p = p * r2 + 8.333_066_5e-3;
    let p = p * r2 - 0.166_666_57;
    let s = r + r * r2 * p;
    let odd = floor(turns * 0.5) * 2.0 != turns;
    flip(s, odd)
}

/// The nearest whole number; for others than very large ones.
#[inline(always)]
fn nearest(v: f32) -> f32 {
    // Adding this leaves no room for a fraction.
    const BIG: f32 = 12_582_912.0;
    (v + BIG) - BIG
}

/// The same as in Rust's library, but without a call for each.
#[inline(always)]
pub fn floor(x: f32) -> f32 {
    let r = nearest(x);
    let r = if r > x { r - 1.0 } else { r };
    if x.abs() < 4_194_304.0 {
        r
    } else {
        x
    }
}

/// A whole number, already without a fraction, as an integer; anything for
/// very large ones.
#[inline(always)]
pub fn whole(x: f32) -> i32 {
    const BIG: f32 = 12_582_912.0;
    ((x + BIG).to_bits() as i32).wrapping_sub(BIG.to_bits() as i32)
}

#[inline(always)]
pub fn round(x: f32) -> f32 {
    if x.abs() < 4_194_304.0 {
        nearest(x)
    } else {
        x
    }
}

#[inline(always)]
pub fn sin(x: f32) -> f32 {
    sine(x, nearest(x * (1.0 / PI)))
}

#[inline(always)]
pub fn cos(x: f32) -> f32 {
    // Half a turn further than the closest quarter.
    let q = nearest(x * (1.0 / PI) - 0.5);
    let half = q + 0.5;
    let r = x - half * 3.140_625 - half * 9.676_536e-4;
    let r2 = r * r;
    let p = 2.606_161_5e-6;
    let p = p * r2 - 1.980_948_2e-4;
    let p = p * r2 + 8.333_066_5e-3;
    let p = p * r2 - 0.166_666_57;
    let s = r + r * r2 * p;
    let odd = floor(q * 0.5) * 2.0 != q;
    flip(s, !odd)
}

#[inline(always)]
pub fn exp2(x: f32) -> f32 {
    let x = if x > 128.0 { 128.0 } else { x };
    let x = if x < -150.0 { -150.0 } else { x };
    let i = nearest(x);
    let r = x - i;
    let p = 1.525_273_4e-4;
    let p = p * r + 1.339_887_4e-3;
    let p = p * r + 9.618_437e-3;
    let p = p * r + 5.550_332_5e-2;
    let p = p * r + 0.240_226_5;
    let p = p * r + std::f32::consts::LN_2;
    let p = p * r + 1.0;
    // In two steps, for very small and very large ones.
    let half = floor(i * 0.5);
    let power = |e: f32| f32::from_bits(((e as i32 + 127) << 23) as u32);
    p * power(half) * power(i - half)
}

#[inline(always)]
pub fn log2(x: f32) -> f32 {
    let small = x < 1.175_494_4e-38;
    let y = if small { x * 8_388_608.0 } else { x };
    let bits = y.to_bits() as i32;
    let e = (bits - 0x3f35_04f3) >> 23;
    let m = f32::from_bits((bits - (e << 23)) as u32) - 1.0;
    let e = e as f32 - if small { 23.0 } else { 0.0 };
    let z = m * m;
    let p = 7.037_683_6e-2;
    let p = p * m - 0.115_146_1;
    let p = p * m + 0.116_769_99;
    let p = p * m - 0.124_201_41;
    let p = p * m + 0.142_493_23;
    let p = p * m - 0.166_680_57;
    let p = p * m + 0.200_007_14;
    let p = p * m - 0.249_999_94;
    let p = p * m + 0.333_333_3;
    let ln = m * z * p - 0.5 * z + m;
    let r = ln * std::f32::consts::LOG2_E + e;
    let r = if x == 0.0 { f32::NEG_INFINITY } else { r };
    let r = if x == f32::INFINITY { x } else { r };
    if x < 0.0 {
        f32::NAN
    } else {
        r
    }
}

#[inline(always)]
pub fn pow(x: f32, y: f32) -> f32 {
    if x == 0.0 && y > 0.0 {
        0.0
    } else {
        exp2(y * log2(x))
    }
}

#[inline(always)]
pub fn atan2(y: f32, x: f32) -> f32 {
    let (ax, ay) = (x.abs(), y.abs());
    let (big, small) = if ax > ay { (ax, ay) } else { (ay, ax) };
    let q = if big == 0.0 { 0.0 } else { small / big };
    let z = q * q;
    let p = 2.823_639e-3;
    let p = p * z - 1.595_690_3e-2;
    let p = p * z + 4.250_499e-2;
    let p = p * z - 7.489_009e-2;
    let p = p * z + 0.106_347_93;
    let p = p * z - 0.142_027_36;
    let p = p * z + 0.199_926_96;
    let p = p * z - 0.333_331_02;
    let a = q + q * z * p;
    let a = if ax > ay { a } else { FRAC_PI_2 - a };
    let a = if x < 0.0 { PI - a } else { a };
    let a = if big == 0.0 { 0.0 } else { a };
    flip(a, y < 0.0)
}

#[inline(always)]
pub fn asin(x: f32) -> f32 {
    // By way of the tangent, which has no steep ends.
    atan2(x, ((1.0 - x) * (1.0 + x)).sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_good_as_floats_are() {
        let near = |a: f32, b: f64, by: f64, what: &str| {
            let e = (a as f64 - b).abs();
            assert!(
                e <= by * b.abs().max(1.0) || a as f64 == b,
                "{what}: {a} {b}"
            );
        };
        for i in -20_000..20_000 {
            let x = i as f32 * 0.002_37;
            let d = x as f64;
            near(sin(x), d.sin(), 6e-7, "sin");
            near(cos(x), d.cos(), 6e-7, "cos");
            near(exp2(x * 0.5), (d * 0.5).exp2(), 4e-7, "exp2");
            near(atan2(x, 0.7), d.atan2(0.7f32 as f64), 9e-7, "atan");
            near(atan2(x, -0.7), d.atan2(-0.7f32 as f64), 9e-7, "atan");
            if i > 0 {
                near(log2(x), d.log2(), 5e-7, "log2");
                near(pow(x, 2.2), d.powf(2.2f32 as f64), 3e-6, "pow");
            }
            if x.abs() <= 1.0 {
                near(asin(x), d.asin(), 1e-6, "asin");
            }
        }
        assert_eq!(
            (pow(0.0, 2.0), exp2(0.0), exp2(3.0), log2(8.0)),
            (0.0, 1.0, 8.0, 3.0)
        );
        assert_eq!(
            (log2(0.0), exp2(-200.0), atan2(0.0, 0.0)),
            (f32::NEG_INFINITY, 0.0, 0.0)
        );
        assert_eq!((atan2(1.0, 0.0), atan2(0.0, -1.0)), (FRAC_PI_2, PI));
    }
}
