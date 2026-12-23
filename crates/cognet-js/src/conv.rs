//! Numbers to text and back, by the language's rules.

use crate::string::{Flat, JsStr};

/// The value of digits in a base; exact for powers of two.
pub fn parse_radix(s: &str, base: u32) -> f64 {
    let digits = s.bytes().map(|b| (b as char).to_digit(36).unwrap_or(0));
    if base == 10 {
        return s.parse().unwrap_or(f64::NAN);
    }
    if !base.is_power_of_two() {
        return digits.fold(0.0, |v, d| v * base as f64 + d as f64);
    }
    let bits = base.trailing_zeros();
    let (mut m, mut shift, mut sticky) = (0u64, 0i32, false);
    for d in digits {
        for i in (0..bits).rev() {
            let bit = (d >> i) & 1;
            if m >> 62 == 0 {
                m = m << 1 | bit as u64;
            } else {
                sticky |= bit == 1;
                shift += 1;
            }
        }
    }
    let v = (m | sticky as u64) as f64;
    if shift > 1100 {
        return f64::INFINITY;
    }
    v * 2f64.powi(shift)
}

/// The shortest digits that mean `v` (positive and finite), and where the
/// point goes: `0.DIGITS × 10^n`.
pub fn shortest(v: f64) -> (String, i32) {
    let s = format!("{v:e}");
    let (m, e) = s.split_once('e').expect("an exponent");
    let digits: String = m.chars().filter(|c| *c != '.').collect();
    (digits, e.parse::<i32>().expect("a number") + 1)
}

pub fn number_to_string(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if v.fract() == 0.0 && v.abs() < 1e15 {
        return (v as i64).to_string();
    }
    let (d, n) = shortest(v.abs());
    let k = d.len() as i32;
    let mut s = String::new();
    if v < 0.0 {
        s.push('-');
    }
    if k <= n && n <= 21 {
        s.push_str(&d);
        s.extend(std::iter::repeat_n('0', (n - k) as usize));
    } else if 0 < n && n <= 21 {
        s.push_str(&d[..n as usize]);
        s.push('.');
        s.push_str(&d[n as usize..]);
    } else if -6 < n && n <= 0 {
        s.push_str("0.");
        s.extend(std::iter::repeat_n('0', -n as usize));
        s.push_str(&d);
    } else {
        s.push_str(&d[..1]);
        if k > 1 {
            s.push('.');
            s.push_str(&d[1..]);
        }
        s.push_str(if n > 0 { "e+" } else { "e-" });
        s.push_str(&(n - 1).abs().to_string());
    }
    s
}

fn is_blank(c: u16) -> bool {
    crate::lexer::is_space(c as u32) || crate::lexer::is_line_end(c as u32)
}

/// Where the text of `s` begins and ends without white space around it.
pub fn trimmed(s: &JsStr, start: bool, end: bool) -> (usize, usize) {
    let (mut a, mut b) = (0, s.len());
    while start && a < b && is_blank(s.at(a)) {
        a += 1;
    }
    while end && b > a && is_blank(s.at(b - 1)) {
        b -= 1;
    }
    (a, b)
}

/// The longest beginning of `s` that is a decimal number.
fn decimal_prefix(s: &[u8]) -> usize {
    let mut i = 0;
    if matches!(s.first(), Some(b'+' | b'-')) {
        i += 1;
    }
    let from = i;
    let run = |mut i: usize| {
        while s.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        i
    };
    i = run(i);
    let mut digits = i - from;
    if s.get(i) == Some(&b'.') {
        let j = run(i + 1);
        digits += j - i - 1;
        if digits > 0 {
            i = j;
        }
    }
    if digits == 0 {
        return 0;
    }
    if matches!(s.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(s.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        let k = run(j);
        if k > j {
            i = k;
        }
    }
    i
}

fn decimal(s: &[u8]) -> f64 {
    let mut t = String::from_utf8_lossy(s).into_owned();
    if t.ends_with('.') {
        t.pop();
    }
    t.replace(".e", "e")
        .replace(".E", "e")
        .parse()
        .unwrap_or(f64::NAN)
}

/// `Number(s)`
pub fn string_to_number(s: &JsStr) -> f64 {
    let Flat::L(b) = s.flat() else {
        // Only white space can be outside Latin-1.
        let (a, e) = trimmed(s, true, true);
        let t = s.slice(a, e);
        return match t.flat() {
            Flat::L(_) => string_to_number(&t),
            _ => f64::NAN,
        };
    };
    if b.len() == 1 && b[0].is_ascii_digit() {
        return (b[0] - b'0') as f64;
    }
    let (a, e) = trimmed(s, true, true);
    let b = &b[a..e];
    if b.is_empty() {
        return 0.0;
    }
    if b[0] == b'0' && b.len() > 2 {
        let base = match b[1] | 32 {
            b'x' => 16,
            b'o' => 8,
            b'b' => 2,
            _ => 0,
        };
        if base != 0 {
            let ok = b[2..].iter().all(|c| (*c as char).is_digit(base));
            let t = std::str::from_utf8(&b[2..]).unwrap_or("");
            return if ok { parse_radix(t, base) } else { f64::NAN };
        }
    }
    match b {
        b"Infinity" | b"+Infinity" => return f64::INFINITY,
        b"-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    if decimal_prefix(b) != b.len() {
        return f64::NAN;
    }
    decimal(b)
}

pub fn parse_float(s: &JsStr) -> f64 {
    let (a, e) = trimmed(s, true, false);
    // A number is ASCII: stop at the first character that isn't.
    let mut b = Vec::new();
    for i in a..e {
        let c = s.at(i);
        if c > 127 {
            break;
        }
        b.push(c as u8);
    }
    for (t, v) in [
        ("Infinity", f64::INFINITY),
        ("+Infinity", f64::INFINITY),
        ("-Infinity", f64::NEG_INFINITY),
    ] {
        if b.starts_with(t.as_bytes()) {
            return v;
        }
    }
    match decimal_prefix(&b) {
        0 => f64::NAN,
        n => decimal(&b[..n]),
    }
}

pub fn parse_int(s: &JsStr, radix: i32) -> f64 {
    let (mut i, e) = trimmed(s, true, false);
    let mut sign = 1.0;
    if i < e && (s.at(i) == b'-' as u16 || s.at(i) == b'+' as u16) {
        if s.at(i) == b'-' as u16 {
            sign = -1.0;
        }
        i += 1;
    }
    let mut radix = radix;
    if radix != 0 && !(2..=36).contains(&radix) {
        return f64::NAN;
    }
    if (radix == 0 || radix == 16) && i + 1 < e && s.at(i) == 48 && s.at(i + 1) | 32 == 120 {
        i += 2;
        radix = 16;
    }
    if radix == 0 {
        radix = 10;
    }
    let mut t = String::new();
    while i < e {
        let c = s.at(i);
        if c > 127 || !(c as u8 as char).is_digit(radix as u32) {
            break;
        }
        t.push(c as u8 as char);
        i += 1;
    }
    if t.is_empty() {
        return f64::NAN;
    }
    sign * parse_radix(&t, radix as u32)
}

#[inline]
pub fn to_int32(v: f64) -> i32 {
    let i = v as i32;
    if i as f64 == v {
        return i;
    }
    to_int32_slow(v)
}

fn to_int32_slow(v: f64) -> i32 {
    if !v.is_finite() {
        return 0;
    }
    let t = v.trunc();
    if t.abs() < 9.2e18 {
        return t as i64 as i32;
    }
    let m = t.rem_euclid(4294967296.0);
    m as u32 as i32
}

/// Without the part after the point; NaN is 0.
pub fn to_integer(v: f64) -> f64 {
    if v.is_nan() {
        0.0
    } else {
        v.trunc() + 0.0
    }
}

/// Every decimal digit of `v`, which has finitely many.
fn exact(v: f64) -> String {
    let s = format!("{v:.1100}");
    let s = s.trim_end_matches('0');
    s.trim_end_matches('.').to_string()
}

/// Round the decimal text `s` ("12.345") to `places` after the point, with
/// halves going up.
fn round_text(s: &str, places: usize) -> String {
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    let mut d: Vec<u8> = int.bytes().chain(frac.bytes()).collect();
    let keep = int.len() + places;
    while d.len() < keep {
        d.push(b'0');
    }
    let up = d.get(keep).is_some_and(|c| *c >= b'5');
    d.truncate(keep);
    let mut int_len = int.len();
    if up {
        let mut i = keep;
        loop {
            if i == 0 {
                d.insert(0, b'1');
                int_len += 1;
                break;
            }
            i -= 1;
            if d[i] == b'9' {
                d[i] = b'0';
            } else {
                d[i] += 1;
                break;
            }
        }
    }
    let t = String::from_utf8(d).expect("digits");
    if places == 0 {
        return t;
    }
    format!("{}.{}", &t[..int_len], &t[int_len..])
}

pub fn to_fixed(v: f64, places: usize) -> String {
    let s = round_text(&exact(v.abs()), places);
    let zero = s.bytes().all(|b| b == b'0' || b == b'.');
    if v < 0.0 && !zero {
        format!("-{s}")
    } else if v < 0.0 {
        format!("-{s}")
    } else {
        s
    }
}

/// `count` digits of `v` (positive), rounded with halves up, and the
/// exponent of the first.
fn significant(v: f64, count: usize) -> (String, i32) {
    let s = exact(v);
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
    let all = format!("{int}{frac}");
    let first = all.bytes().position(|b| b != b'0').unwrap_or(0);
    let mut e = int.len() as i32 - 1 - first as i32;
    let text = format!("{}.{}", &all[first..first + 1], &all[first + 1..]);
    let r = round_text(&text, count - 1).replace('.', "");
    let mut r = r;
    if r.len() > count {
        r.truncate(count);
        e += 1;
    }
    (r, e)
}

fn with_exponent(d: &str, e: i32) -> String {
    let sign = if e < 0 { '-' } else { '+' };
    let point = if d.len() > 1 { "." } else { "" };
    format!("{}{point}{}e{sign}{}", &d[..1], &d[1..], e.abs())
}

pub fn to_exponential(v: f64, places: Option<usize>) -> String {
    let a = v.abs();
    let (d, e) = match (a == 0.0, places) {
        (true, p) => ("0".repeat(p.unwrap_or(0) + 1), 0),
        (_, Some(p)) => significant(a, p + 1),
        (_, None) => {
            let (d, n) = shortest(a);
            (d, n - 1)
        }
    };
    let s = with_exponent(&d, e);
    if v < 0.0 {
        format!("-{s}")
    } else {
        s
    }
}

pub fn to_precision(v: f64, p: usize) -> String {
    let a = v.abs();
    let (d, e) = if a == 0.0 {
        ("0".repeat(p), 0)
    } else {
        significant(a, p)
    };
    let s = if e < -6 || e >= p as i32 {
        with_exponent(&d, e)
    } else if e == p as i32 - 1 {
        d
    } else if e >= 0 {
        format!("{}.{}", &d[..e as usize + 1], &d[e as usize + 1..])
    } else {
        format!("0.{}{d}", "0".repeat((-e - 1) as usize))
    };
    if v < 0.0 {
        format!("-{s}")
    } else {
        s
    }
}

/// `v.toString(radix)` for other bases than ten.
pub fn to_radix(v: f64, radix: u32) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    let digit = |d: u32| char::from_digit(d, radix).expect("a digit");
    let base = radix as f64;
    let mut int = v.abs().trunc();
    let mut frac = v.abs() - int;
    let mut out = Vec::new();
    // Half the distance to the next number: digits beyond say nothing.
    let next = f64::from_bits(v.abs().to_bits() + 1);
    let mut delta = (0.5 * (next - v.abs())).max(f64::from_bits(1));
    let mut tail = Vec::new();
    if frac >= delta {
        loop {
            frac *= base;
            delta *= base;
            let d = frac.trunc();
            tail.push(d as u32);
            frac -= d;
            if (frac > 0.5 || (frac == 0.5 && d as u32 & 1 == 1)) && frac + delta > 1.0 {
                // Round up, carrying over full digits.
                loop {
                    match tail.pop() {
                        None => {
                            int += 1.0;
                            break;
                        }
                        Some(d) if d + 1 < radix => {
                            tail.push(d + 1);
                            break;
                        }
                        Some(_) => {}
                    }
                }
                break;
            }
            if frac < delta {
                break;
            }
        }
    }
    // Digits beyond the number's precision are zeros.
    while int >= 9007199254740992.0 && (int / base).trunc() * base == int && int > 1e21 {
        int /= base;
        out.push('0');
    }
    loop {
        let r = int % base;
        out.push(digit(r as u32));
        int = (int - r) / base;
        if int <= 0.0 {
            break;
        }
    }
    if v < 0.0 {
        out.push('-');
    }
    let mut s: String = out.into_iter().rev().collect();
    if !tail.is_empty() {
        s.push('.');
        s.extend(tail.into_iter().map(digit));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_print_as_the_language_says() {
        for (v, s) in [
            (0.1 + 0.2, "0.30000000000000004"),
            (1e21, "1e+21"),
            (123456789012345680000.0, "123456789012345680000"),
            (1e-7, "1e-7"),
            (0.000001, "0.000001"),
            (-1.5e300, "-1.5e+300"),
            (5e-324, "5e-324"),
        ] {
            assert_eq!(number_to_string(v), s);
        }
        assert_eq!(to_fixed(2.5, 0), "3");
        assert_eq!(to_fixed(1.005, 2), "1.00");
        assert_eq!(to_fixed(0.000001, 7), "0.0000010");
        assert_eq!(to_precision(123.456, 4), "123.5");
        assert_eq!(to_precision(0.000001, 1), "0.000001");
        assert_eq!(to_precision(1e21, 3), "1.00e+21");
        assert_eq!(to_exponential(12345.0, Some(2)), "1.23e+4");
        assert_eq!(to_radix(255.0, 16), "ff");
        assert_eq!(to_radix(0.5, 2), "0.1");
        assert_eq!(string_to_number(&" 0x1F ".into()), 31.0);
        assert_eq!(string_to_number(&"1.e3".into()), 1000.0);
        assert!(string_to_number(&"1 2".into()).is_nan());
        assert_eq!(parse_float(&"3.14abc".into()), 3.14);
        assert_eq!(parse_int(&"  -0x10z".into(), 0), -16.0);
        assert_eq!(to_int32(4294967295.0), -1);
        assert_eq!(to_int32(1e25), -2147483648);
    }
}
