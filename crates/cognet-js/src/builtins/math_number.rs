//! `Math`, `Number` and `Boolean`.

use super::*;
use crate::bigint::BigInt;
use crate::conv;
use crate::object::{f64_to_half, half_to_f64};
use crate::ops::power;

pub fn setup(vm: &mut Vm) {
    let m = vm.new_object();
    let g = vm.global;
    vm.def(g, n::C_MATH, m, WC);
    vm.add_tag(m, "Math");
    use std::f64::consts as c;
    for (name, v) in [
        ("E", c::E),
        ("LN10", c::LN_10),
        ("LN2", c::LN_2),
        ("LOG10E", c::LOG10_E),
        ("LOG2E", c::LOG2_E),
        ("PI", c::PI),
        ("SQRT1_2", c::FRAC_1_SQRT_2),
        ("SQRT2", c::SQRT_2),
    ] {
        let k = vm.atom(name);
        vm.def(m, k, v, 0);
    }
    vm.add_fns(
        m,
        &[
            ("abs", 1, |vm, a| one(vm, a, f64::abs)),
            ("acos", 1, |vm, a| one(vm, a, f64::acos)),
            ("acosh", 1, |vm, a| one(vm, a, f64::acosh)),
            ("asin", 1, |vm, a| one(vm, a, f64::asin)),
            ("asinh", 1, |vm, a| {
                one(vm, a, |x| if x == 0.0 { x } else { x.asinh() })
            }),
            ("atan", 1, |vm, a| one(vm, a, f64::atan)),
            ("atanh", 1, |vm, a| {
                one(vm, a, |x| if x == 0.0 { x } else { x.atanh() })
            }),
            ("atan2", 2, |vm, a| two(vm, a, f64::atan2)),
            ("cbrt", 1, |vm, a| one(vm, a, f64::cbrt)),
            ("ceil", 1, |vm, a| one(vm, a, f64::ceil)),
            ("clz32", 1, |vm, a| {
                one(vm, a, |x| (conv::to_int32(x) as u32).leading_zeros() as f64)
            }),
            ("cos", 1, |vm, a| one(vm, a, f64::cos)),
            ("cosh", 1, |vm, a| one(vm, a, f64::cosh)),
            ("exp", 1, |vm, a| one(vm, a, f64::exp)),
            ("expm1", 1, |vm, a| one(vm, a, f64::exp_m1)),
            ("f16round", 1, |vm, a| {
                one(vm, a, |x| half_to_f64(f64_to_half(x)))
            }),
            ("floor", 1, |vm, a| one(vm, a, f64::floor)),
            ("fround", 1, |vm, a| one(vm, a, |x| x as f32 as f64)),
            ("hypot", 2, hypot),
            ("imul", 2, |vm, a| {
                two(vm, a, |x, y| {
                    conv::to_int32(x).wrapping_mul(conv::to_int32(y)) as f64
                })
            }),
            ("log", 1, |vm, a| one(vm, a, f64::ln)),
            ("log10", 1, |vm, a| one(vm, a, f64::log10)),
            ("log1p", 1, |vm, a| one(vm, a, f64::ln_1p)),
            ("log2", 1, |vm, a| one(vm, a, f64::log2)),
            ("max", 2, |vm, a| extreme(vm, a, true)),
            ("min", 2, |vm, a| extreme(vm, a, false)),
            ("pow", 2, |vm, a| two(vm, a, power)),
            ("random", 0, random),
            ("round", 1, |vm, a| one(vm, a, round)),
            ("sign", 1, |vm, a| {
                one(vm, a, |x| {
                    if x == 0.0 || x.is_nan() {
                        x
                    } else {
                        x.signum()
                    }
                })
            }),
            ("sin", 1, |vm, a| one(vm, a, f64::sin)),
            ("sinh", 1, |vm, a| one(vm, a, f64::sinh)),
            ("sqrt", 1, |vm, a| one(vm, a, f64::sqrt)),
            ("sumPrecise", 1, sum_precise),
            ("tan", 1, |vm, a| one(vm, a, f64::tan)),
            ("tanh", 1, |vm, a| one(vm, a, f64::tanh)),
            ("trunc", 1, |vm, a| one(vm, a, f64::trunc)),
        ],
    );

    let c = vm.add_class("Number", 1, number, P::Number);
    for (name, v) in [
        ("EPSILON", f64::EPSILON),
        ("MAX_SAFE_INTEGER", 9007199254740991.0),
        ("MAX_VALUE", f64::MAX),
        ("MIN_SAFE_INTEGER", -9007199254740991.0),
        ("MIN_VALUE", 5e-324),
        ("NaN", f64::NAN),
        ("NEGATIVE_INFINITY", f64::NEG_INFINITY),
        ("POSITIVE_INFINITY", f64::INFINITY),
    ] {
        let k = vm.atom(name);
        vm.def(c, k, v, 0);
    }
    vm.add_fns(
        c,
        &[
            ("isFinite", 1, |vm, a| {
                Ok(vm.arg(a, 0).num().is_some_and(f64::is_finite).into())
            }),
            ("isInteger", 1, |vm, a| Ok(is_whole(&vm.arg(a, 0)).into())),
            ("isNaN", 1, |vm, a| {
                Ok(vm.arg(a, 0).num().is_some_and(f64::is_nan).into())
            }),
            ("isSafeInteger", 1, |vm, a| {
                let v = vm.arg(a, 0);
                let small = v.num().is_some_and(|x| x.abs() <= 9007199254740991.0);
                Ok((is_whole(&v) && small).into())
            }),
        ],
    );
    let g = vm.global;
    for (name, length, f) in [
        ("parseFloat", 1, parse_float as NativeFn),
        ("parseInt", 2, parse_int),
    ] {
        let f = vm.add_fn(g, name, length, f);
        let k = vm.atom(name);
        vm.def(c, k, f, WC);
    }
    vm.add_fns(
        g,
        &[
            ("isFinite", 1, |vm, a| {
                let v = vm.arg(a, 0);
                Ok(vm.to_number(&v)?.is_finite().into())
            }),
            ("isNaN", 1, |vm, a| {
                let v = vm.arg(a, 0);
                Ok(vm.to_number(&v)?.is_nan().into())
            }),
        ],
    );
    let p = vm.heap.proto(P::Number);
    vm.add_fns(
        p,
        &[
            ("toExponential", 1, to_exponential),
            ("toFixed", 1, to_fixed),
            ("toLocaleString", 0, to_locale_string),
            ("toPrecision", 1, to_precision),
            ("toString", 1, to_string),
            ("valueOf", 0, |vm, a| {
                Ok(Value::Num(this_num(vm, a, "valueOf")?))
            }),
        ],
    );

    vm.add_class("Boolean", 1, boolean, P::Boolean);
    let p = vm.heap.proto(P::Boolean);
    vm.add_fns(
        p,
        &[
            ("toString", 0, |vm, a| {
                Ok(if this_bool(vm, a, "toString")? {
                    "true"
                } else {
                    "false"
                }
                .into())
            }),
            (
                "valueOf",
                0,
                |vm, a| Ok(this_bool(vm, a, "valueOf")?.into()),
            ),
        ],
    );
}

fn is_whole(v: &Value) -> bool {
    matches!(v, Value::Num(x) if x.is_finite() && x.fract() == 0.0)
}

#[inline]
fn one(vm: &mut Vm, a: Args, f: impl Fn(f64) -> f64) -> Res<Value> {
    let x = match vm.arg(a, 0) {
        Value::Num(x) => x,
        v => vm.to_number(&v)?,
    };
    Ok(Value::Num(f(x)))
}

fn two(vm: &mut Vm, a: Args, f: impl Fn(f64, f64) -> f64) -> Res<Value> {
    let (x, y) = (vm.arg(a, 0), vm.arg(a, 1));
    let x = vm.to_number(&x)?;
    let y = vm.to_number(&y)?;
    Ok(Value::Num(f(x, y)))
}

/// To the nearest whole number; halves go up.
pub fn round(x: f64) -> f64 {
    let r = x.floor();
    let r = if x - r >= 0.5 { r + 1.0 } else { r };
    r.copysign(x)
}

/// The larger of two numbers, or the smaller one.
pub fn larger(a: f64, b: f64, max: bool) -> f64 {
    let better = if max { b > a } else { b < a };
    // -0 is smaller than 0 here.
    let zero = b == 0.0 && a == 0.0 && b.is_sign_negative() != max;
    if b.is_nan() || (!a.is_nan() && (better || zero)) {
        b
    } else {
        a
    }
}

fn extreme(vm: &mut Vm, a: Args, max: bool) -> Res<Value> {
    let mut best = if max {
        f64::NEG_INFINITY
    } else {
        f64::INFINITY
    };
    for i in 0..a.n {
        let v = vm.arg(a, i);
        let x = vm.to_number(&v)?;
        best = larger(best, x, max);
    }
    Ok(Value::Num(best))
}

fn hypot(vm: &mut Vm, a: Args) -> Res<Value> {
    let mut all = Vec::with_capacity(a.n);
    for i in 0..a.n {
        let v = vm.arg(a, i);
        all.push(vm.to_number(&v)?.abs());
    }
    if all.iter().any(|x| x.is_infinite()) {
        return Ok(Value::Num(f64::INFINITY));
    }
    if all.iter().any(|x| x.is_nan()) {
        return Ok(Value::NAN);
    }
    if let [x, y] = all[..] {
        return Ok(Value::Num(x.hypot(y)));
    }
    let max = all.iter().copied().fold(0.0, f64::max);
    if max == 0.0 {
        return Ok(Value::Num(0.0));
    }
    // Kahan's sum keeps what the roundings lose.
    let (mut sum, mut lost) = (0.0, 0.0);
    for x in all {
        let r = x / max;
        let y = r * r - lost;
        let t = sum + y;
        lost = (t - sum) - y;
        sum = t;
    }
    Ok(Value::Num(f64::sqrt(sum) * max))
}

fn random(vm: &mut Vm, _: Args) -> Res<Value> {
    // SplitMix64
    vm.random = vm.random.wrapping_add(0x9E3779B97F4A7C15);
    let mut z = vm.random;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
    z ^= z >> 31;
    Ok(Value::Num((z >> 11) as f64 / (1u64 << 53) as f64))
}

/// The exact sum, rounded once: numbers are added as whole multiples of the
/// smallest there is.
fn sum_precise(vm: &mut Vm, a: Args) -> Res<Value> {
    let list = vm.arg(a, 0);
    if list.is_nullish() {
        return vm.type_error("Math.sumPrecise requires an iterable");
    }
    // Digits of 32 bits with room to spare.
    let mut sum = vec![0i64; 70];
    let (mut plus, mut minus, mut nan) = (false, false, false);
    let mut all_minus_zero = true;
    let mut count = 0u32;
    let settle = |sum: &mut Vec<i64>| {
        let mut carry = 0i64;
        for d in sum.iter_mut() {
            let v = *d + carry;
            *d = v & 0xFFFF_FFFF;
            carry = v >> 32;
        }
        if let Some(d) = sum.last_mut() {
            *d += carry << 32;
        }
    };
    vm.iterate(&list, |vm, v| {
        let Value::Num(x) = v else {
            let v = vm.show(&v);
            return vm.type_error(&format!("{v} is not a number"));
        };
        if x.is_nan() {
            nan = true;
        } else if x.is_infinite() {
            if x > 0.0 {
                plus = true;
            } else {
                minus = true;
            }
        } else if x != 0.0 {
            all_minus_zero = false;
            let bits = x.to_bits();
            let e = (bits >> 52 & 0x7FF) as usize;
            let m = bits & ((1 << 52) - 1) | if e > 0 { 1 << 52 } else { 0 };
            let shift = e.max(1) - 1;
            let wide = (m as u128) << (shift % 32);
            for i in 0..3 {
                let d = (wide >> (32 * i) & 0xFFFF_FFFF) as i64;
                sum[shift / 32 + i] += if x < 0.0 { -d } else { d };
            }
            count += 1;
            if count == 1 << 30 {
                settle(&mut sum);
                count = 0;
            }
        } else if x.is_sign_positive() {
            all_minus_zero = false;
        }
        Ok(())
    })?;
    if nan || (plus && minus) {
        return Ok(Value::NAN);
    }
    if plus || minus {
        let v = if plus {
            f64::INFINITY
        } else {
            f64::NEG_INFINITY
        };
        return Ok(Value::Num(v));
    }
    if all_minus_zero {
        return Ok(Value::Num(-0.0));
    }
    settle(&mut sum);
    let mut big = BigInt::from_i64(0);
    for d in sum.iter().rev() {
        big = big.shl(32).add(&BigInt::from_i64(*d));
    }
    let negative = big.is_negative();
    let big = if negative { big.neg() } else { big };
    let bits = big.bits();
    let tiny = 5e-324;
    let v = if bits <= 53 {
        big.to_f64() * tiny
    } else {
        // 53 digits, one to round by, and one that says "and more".
        let shift = bits - 55u64.min(bits);
        let top = big.shr(shift);
        let rest = top.shl(shift).compare(&big) != std::cmp::Ordering::Equal;
        let top = (top.to_u64() | rest as u64) as f64;
        let e = shift as i32 - 1074;
        // In two steps, as 2^-1074 is not exact enough by itself.
        top * 2f64.powi(e / 2) * 2f64.powi(e - e / 2)
    };
    Ok(Value::Num(if negative { -v } else { v }))
}

// ---- Number ----

fn number(vm: &mut Vm, a: Args) -> Res<Value> {
    let x = if a.n == 0 {
        0.0
    } else {
        let v = vm.arg(a, 0);
        match vm.to_numeric(&v)? {
            Value::Big(b) => b.to_f64(),
            v => v.num().unwrap_or(f64::NAN),
        }
    };
    if a.target.is_none() {
        return Ok(Value::Num(x));
    }
    let p = vm.new_proto(a, P::Number)?;
    Ok(Value::Obj(vm.alloc(Some(p), Kind::Num(x))))
}

fn boolean(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0).truthy();
    if a.target.is_none() {
        return Ok(v.into());
    }
    let p = vm.new_proto(a, P::Boolean)?;
    Ok(Value::Obj(vm.alloc(Some(p), Kind::Bool(v))))
}

fn this_num(vm: &mut Vm, a: Args, name: &str) -> Res<f64> {
    match vm.this(a) {
        Value::Num(x) => return Ok(x),
        Value::Obj(o) => {
            if let Kind::Num(x) = vm.heap.obj(o).kind {
                return Ok(x);
            }
        }
        _ => {}
    }
    vm.type_error(&format!(
        "Number.prototype.{name} requires that 'this' be a Number"
    ))
}

fn this_bool(vm: &mut Vm, a: Args, name: &str) -> Res<bool> {
    match vm.this(a) {
        Value::Bool(x) => return Ok(x),
        Value::Obj(o) => {
            if let Kind::Bool(x) = vm.heap.obj(o).kind {
                return Ok(x);
            }
        }
        _ => {}
    }
    vm.type_error(&format!(
        "Boolean.prototype.{name} requires that 'this' be a Boolean"
    ))
}

fn parse_float(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    if let Value::Num(x) = v {
        // Its text means the same number, but for -0.
        return Ok(Value::Num(if x == 0.0 { 0.0 } else { x }));
    }
    let s = vm.to_str(&v)?;
    Ok(Value::Num(conv::parse_float(&s)))
}

fn parse_int(vm: &mut Vm, a: Args) -> Res<Value> {
    let (v, r) = (vm.arg(a, 0), vm.arg(a, 1));
    if let (Value::Num(x), true) = (&v, r.is_undefined()) {
        if x.fract() == 0.0 && x.abs() < 1e20 {
            return Ok(Value::Num(x + 0.0));
        }
    }
    let s = vm.to_str(&v)?;
    let r = vm.to_int32(&r)?;
    Ok(Value::Num(conv::parse_int(&s, r)))
}

fn to_string(vm: &mut Vm, a: Args) -> Res<Value> {
    let x = this_num(vm, a, "toString")?;
    let r = vm.arg(a, 0);
    let r = if r.is_undefined() {
        10.0
    } else {
        vm.to_integer(&r)?
    };
    if !(2.0..=36.0).contains(&r) {
        return vm.range_error("toString() radix must be between 2 and 36");
    }
    if r == 10.0 || !x.is_finite() {
        return Ok(Value::Str(vm.num_str(x)));
    }
    Ok(conv::to_radix(x, r as u32).into())
}

fn to_fixed(vm: &mut Vm, a: Args) -> Res<Value> {
    let x = this_num(vm, a, "toFixed")?;
    let v = vm.arg(a, 0);
    let p = vm.to_integer(&v)?;
    if !(0.0..=100.0).contains(&p) {
        return vm.range_error("toFixed() digits argument must be between 0 and 100");
    }
    if !x.is_finite() || x.abs() >= 1e21 {
        return Ok(Value::Str(vm.num_str(x)));
    }
    Ok(conv::to_fixed(x, p as usize).into())
}

fn to_exponential(vm: &mut Vm, a: Args) -> Res<Value> {
    let x = this_num(vm, a, "toExponential")?;
    let v = vm.arg(a, 0);
    let p = vm.to_integer(&v)?;
    if !x.is_finite() {
        return Ok(Value::Str(vm.num_str(x)));
    }
    if !(0.0..=100.0).contains(&p) {
        return vm.range_error("toExponential() argument must be between 0 and 100");
    }
    let places = (!v.is_undefined()).then_some(p as usize);
    Ok(conv::to_exponential(x, places).into())
}

fn to_precision(vm: &mut Vm, a: Args) -> Res<Value> {
    let x = this_num(vm, a, "toPrecision")?;
    let v = vm.arg(a, 0);
    if v.is_undefined() {
        return Ok(Value::Str(vm.num_str(x)));
    }
    let p = vm.to_integer(&v)?;
    if !x.is_finite() {
        return Ok(Value::Str(vm.num_str(x)));
    }
    if !(1.0..=100.0).contains(&p) {
        return vm.range_error("toPrecision() argument must be between 1 and 100");
    }
    Ok(conv::to_precision(x, p as usize).into())
}

/// `1234567.891` as `1,234,567.891`.
pub fn grouped(s: &str) -> String {
    let (sign, s) = match s.strip_prefix('-') {
        Some(s) => ("-", s),
        None => ("", s),
    };
    let (whole, rest) = s.split_at(s.find('.').unwrap_or(s.len()));
    let mut out = String::from(sign);
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out + rest
}

/// As in American English; `Intl` isn't part of the engine.
fn to_locale_string(vm: &mut Vm, a: Args) -> Res<Value> {
    let x = this_num(vm, a, "toLocaleString")?;
    if x.is_nan() {
        return Ok("NaN".into());
    }
    if x.is_infinite() {
        return Ok(if x > 0.0 { "∞" } else { "-∞" }.into());
    }
    let (mut least, mut most) = (0, 3);
    if let Value::Obj(o) = vm.arg(a, 1) {
        let min = vm.get_str(o, "minimumFractionDigits")?;
        let max = vm.get_str(o, "maximumFractionDigits")?;
        if !min.is_undefined() {
            least = vm.to_integer(&min)?.clamp(0.0, 100.0) as usize;
            most = most.max(least);
        }
        if !max.is_undefined() {
            most = vm.to_integer(&max)?.clamp(0.0, 100.0) as usize;
            least = least.min(most);
        }
    }
    let mut s = if x.abs() < 1e21 {
        conv::to_fixed(x, most)
    } else {
        BigInt::from_f64(x)
            .map(|b| b.to_radix(10))
            .unwrap_or_default()
    };
    if let Some(dot) = s.find('.') {
        while s.ends_with('0') && s.len() - dot - 1 > least {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    Ok(grouped(&s).into())
}
