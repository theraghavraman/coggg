//! Whole numbers of any size: a sign and digits in base 2^32.

use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BigInt {
    neg: bool,
    /// Lowest digit first, no zeros at the end; empty is zero.
    mag: Vec<u32>,
}

/// Most bits a number may have (as in other engines, about a billion).
pub const MAX_BITS: u64 = 1 << 30;

fn trim(v: &mut Vec<u32>) {
    while v.last() == Some(&0) {
        v.pop();
    }
}

fn cmp_mag(a: &[u32], b: &[u32]) -> Ordering {
    a.len()
        .cmp(&b.len())
        .then_with(|| a.iter().rev().cmp(b.iter().rev()))
}

fn add_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (a, b) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let mut out = Vec::with_capacity(a.len() + 1);
    let mut carry = 0u64;
    for (i, x) in a.iter().enumerate() {
        let s = *x as u64 + b.get(i).copied().unwrap_or(0) as u64 + carry;
        out.push(s as u32);
        carry = s >> 32;
    }
    if carry > 0 {
        out.push(carry as u32);
    }
    out
}

/// `a - b`, where `a` is not smaller.
fn sub_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(a.len());
    let mut borrow = 0i64;
    for (i, x) in a.iter().enumerate() {
        let mut d = *x as i64 - b.get(i).copied().unwrap_or(0) as i64 - borrow;
        borrow = (d < 0) as i64;
        if d < 0 {
            d += 1 << 32;
        }
        out.push(d as u32);
    }
    trim(&mut out);
    out
}

fn mul_school(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = vec![0u32; a.len() + b.len()];
    for (i, x) in a.iter().enumerate() {
        let mut carry = 0u64;
        for (j, y) in b.iter().enumerate() {
            let t = *x as u64 * *y as u64 + out[i + j] as u64 + carry;
            out[i + j] = t as u32;
            carry = t >> 32;
        }
        out[i + b.len()] = carry as u32;
    }
    trim(&mut out);
    out
}

/// Karatsuba's way for large numbers.
fn mul_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    if a.is_empty() || b.is_empty() {
        return Vec::new();
    }
    let short = a.len().min(b.len());
    if short < 40 {
        return mul_school(a, b);
    }
    let half = a.len().max(b.len()).div_ceil(2);
    let split = |v: &[u32]| {
        let at = half.min(v.len());
        let mut low = v[..at].to_vec();
        trim(&mut low);
        (low, v[at..].to_vec())
    };
    let ((a0, a1), (b0, b1)) = (split(a), split(b));
    let low = mul_mag(&a0, &b0);
    let high = mul_mag(&a1, &b1);
    let mid = mul_mag(&add_mag(&a0, &a1), &add_mag(&b0, &b1));
    let mid = sub_mag(&sub_mag(&mid, &low), &high);
    let mut out = vec![0u32; a.len() + b.len() + 1];
    let mut put = |v: &[u32], at: usize| {
        let mut carry = 0u64;
        let mut i = 0;
        while i < v.len() || carry > 0 {
            let s = out[at + i] as u64 + v.get(i).copied().unwrap_or(0) as u64 + carry;
            out[at + i] = s as u32;
            carry = s >> 32;
            i += 1;
        }
    };
    put(&low, 0);
    put(&mid, half);
    put(&high, half * 2);
    trim(&mut out);
    out
}

fn div_small(a: &[u32], d: u32) -> (Vec<u32>, u32) {
    let mut q = vec![0; a.len()];
    let mut r = 0u64;
    for i in (0..a.len()).rev() {
        let t = r << 32 | a[i] as u64;
        q[i] = (t / d as u64) as u32;
        r = t % d as u64;
    }
    trim(&mut q);
    (q, r as u32)
}

fn shl_mag(a: &[u32], n: u64) -> Vec<u32> {
    if a.is_empty() {
        return Vec::new();
    }
    let (words, bits) = ((n / 32) as usize, (n % 32) as u32);
    let mut out = vec![0; words];
    if bits == 0 {
        out.extend_from_slice(a);
        return out;
    }
    let mut carry = 0;
    for x in a {
        out.push(x << bits | carry);
        carry = x >> (32 - bits);
    }
    if carry > 0 {
        out.push(carry);
    }
    out
}

fn shr_mag(a: &[u32], n: u64) -> Vec<u32> {
    let (words, bits) = ((n / 32) as usize, (n % 32) as u32);
    if words >= a.len() {
        return Vec::new();
    }
    let a = &a[words..];
    if bits == 0 {
        return a.to_vec();
    }
    let mut out: Vec<u32> = (0..a.len())
        .map(|i| a[i] >> bits | a.get(i + 1).map_or(0, |h| h << (32 - bits)))
        .collect();
    trim(&mut out);
    out
}

/// Knuth's long division.
fn div_mag(a: &[u32], b: &[u32]) -> (Vec<u32>, Vec<u32>) {
    if cmp_mag(a, b) == Ordering::Less {
        return (Vec::new(), a.to_vec());
    }
    if b.len() == 1 {
        let (q, r) = div_small(a, b[0]);
        return (q, if r == 0 { Vec::new() } else { vec![r] });
    }
    let shift = b[b.len() - 1].leading_zeros() as u64;
    let b = shl_mag(b, shift);
    let mut r = shl_mag(a, shift);
    if r.len() == a.len() {
        r.push(0);
    }
    let n = b.len();
    let m = r.len() - n;
    let mut q = vec![0u32; m];
    let (top, second) = (b[n - 1] as u64, b[n - 2] as u64);
    for j in (0..m).rev() {
        let num = (r[j + n] as u64) << 32 | r[j + n - 1] as u64;
        let (mut qh, mut rh) = (num / top, num % top);
        while qh >> 32 != 0 || qh * second > (rh << 32 | r[j + n - 2] as u64) {
            qh -= 1;
            rh += top;
            if rh >> 32 != 0 {
                break;
            }
        }
        let (mut borrow, mut carry) = (0i64, 0u64);
        for i in 0..n {
            let p = qh * b[i] as u64 + carry;
            carry = p >> 32;
            let t = r[i + j] as i64 - borrow - (p & 0xFFFF_FFFF) as i64;
            r[i + j] = t as u32;
            borrow = (t < 0) as i64;
        }
        let t = r[j + n] as i64 - borrow - carry as i64;
        r[j + n] = t as u32;
        if t < 0 {
            qh -= 1;
            let mut c = 0u64;
            for i in 0..n {
                let s = r[i + j] as u64 + b[i] as u64 + c;
                r[i + j] = s as u32;
                c = s >> 32;
            }
            r[j + n] = (r[j + n] as u64 + c) as u32;
        }
        q[j] = qh as u32;
    }
    trim(&mut q);
    trim(&mut r);
    (q, shr_mag(&r, shift))
}

impl BigInt {
    fn new(neg: bool, mut mag: Vec<u32>) -> BigInt {
        trim(&mut mag);
        BigInt {
            neg: neg && !mag.is_empty(),
            mag,
        }
    }

    pub fn is_zero(&self) -> bool {
        self.mag.is_empty()
    }

    pub fn is_negative(&self) -> bool {
        self.neg
    }

    pub fn from_i64(v: i64) -> BigInt {
        let m = v.unsigned_abs();
        Self::new(v < 0, vec![m as u32, (m >> 32) as u32])
    }

    pub fn from_u64(m: u64) -> BigInt {
        Self::new(false, vec![m as u32, (m >> 32) as u32])
    }

    /// The low 64 bits, as two's complement has them.
    pub fn to_u64(&self) -> u64 {
        let g = |i: usize| self.mag.get(i).copied().unwrap_or(0) as u64;
        let m = g(0) | g(1) << 32;
        if self.neg {
            m.wrapping_neg()
        } else {
            m
        }
    }

    pub fn bits(&self) -> u64 {
        match self.mag.last() {
            None => 0,
            Some(t) => self.mag.len() as u64 * 32 - t.leading_zeros() as u64,
        }
    }

    /// From a number without a part after the point.
    pub fn from_f64(v: f64) -> Option<BigInt> {
        if !v.is_finite() || v.fract() != 0.0 {
            return None;
        }
        let b = v.abs().to_bits();
        let e = (b >> 52) as i64;
        if e == 0 {
            return Some(BigInt::default());
        }
        let m = (b & ((1 << 52) - 1)) | 1 << 52;
        let whole = Self::from_u64(m);
        let s = e - 1075;
        let mag = if s >= 0 {
            shl_mag(&whole.mag, s as u64)
        } else {
            shr_mag(&whole.mag, -s as u64)
        };
        Some(Self::new(v < 0.0, mag))
    }

    /// The nearest number, halves to even.
    pub fn to_f64(&self) -> f64 {
        let bits = self.bits();
        let v = if bits <= 64 {
            let g = |i: usize| self.mag.get(i).copied().unwrap_or(0) as u64;
            (g(0) | g(1) << 32) as f64
        } else if bits > 1024 {
            f64::INFINITY
        } else {
            let s = bits - 64;
            let top = shr_mag(&self.mag, s);
            let rest = shl_mag(&top, s) != self.mag;
            let m = top[0] as u64 | (top[1] as u64) << 32 | rest as u64;
            m as f64 * 2f64.powi(s as i32)
        };
        if self.neg {
            -v
        } else {
            v
        }
    }

    /// Digits in a base, all of them valid.
    pub fn parse_digits(s: &str, base: u32) -> BigInt {
        // Join halves of the text, so that long numbers don't take forever.
        fn join(d: &[u32], base: u32) -> Vec<u32> {
            if d.len() <= 200 {
                let mut mag: Vec<u32> = Vec::new();
                for x in d {
                    let mut carry = *x as u64;
                    for w in &mut mag {
                        let t = *w as u64 * base as u64 + carry;
                        *w = t as u32;
                        carry = t >> 32;
                    }
                    if carry > 0 {
                        mag.push(carry as u32);
                    }
                }
                return mag;
            }
            let low = d.len() / 2;
            let (h, l) = d.split_at(d.len() - low);
            let p = BigInt::from_u64(base as u64).pow(low as u32);
            add_mag(&mul_mag(&join(h, base), &p.mag), &join(l, base))
        }
        let d: Vec<u32> = s.chars().filter_map(|c| c.to_digit(base)).collect();
        Self::new(false, join(&d, base))
    }

    /// `12`, `0xff`, `0o17`, `0b1`.
    pub fn parse_literal(s: &str) -> BigInt {
        let b = s.as_bytes();
        let base = match b.get(1).map(|c| c | 32) {
            Some(b'x') if b[0] == b'0' => 16,
            Some(b'o') if b[0] == b'0' => 8,
            Some(b'b') if b[0] == b'0' => 2,
            _ => return Self::parse_digits(s, 10),
        };
        Self::parse_digits(&s[2..], base)
    }

    /// `BigInt("…")`, white space around it already gone.
    pub fn parse(s: &str) -> Option<BigInt> {
        if s.is_empty() {
            return Some(BigInt::default());
        }
        let b = s.as_bytes();
        let prefixed = b.len() > 1 && b[0] == b'0' && !b[1].is_ascii_digit();
        if prefixed {
            let base = match b[1] | 32 {
                b'x' => 16,
                b'o' => 8,
                b'b' => 2,
                _ => return None,
            };
            let rest = s.get(2..)?;
            let ok = !rest.is_empty() && rest.chars().all(|c| c.is_digit(base));
            return ok.then(|| Self::parse_digits(rest, base));
        }
        let (neg, d) = match b[0] {
            b'-' => (true, &s[1..]),
            b'+' => (false, &s[1..]),
            _ => (false, s),
        };
        if d.is_empty() || !d.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let v = Self::parse_digits(d, 10);
        Some(Self::new(neg, v.mag))
    }

    pub fn to_radix(&self, radix: u32) -> String {
        if self.is_zero() {
            return "0".into();
        }
        // Take the number apart in halves, down to pieces of 9 digits or so.
        fn put(mag: &[u32], radix: u32, chunk: u32, digits: usize, pad: usize, out: &mut String) {
            if mag.len() <= 30 {
                let mut parts = Vec::new();
                let mut m = mag.to_vec();
                while !m.is_empty() {
                    let (q, r) = div_small(&m, chunk);
                    parts.push(r);
                    m = q;
                }
                let mut s = Vec::new();
                let last = parts.len().saturating_sub(1);
                for (i, p) in parts.iter().enumerate() {
                    let mut p = *p;
                    for _ in 0..digits {
                        if p == 0 && i == last {
                            break;
                        }
                        s.push(char::from_digit(p % radix, radix).expect("a digit"));
                        p /= radix;
                    }
                }
                while s.len() < pad {
                    s.push('0');
                }
                out.extend(s.iter().rev());
                return;
            }
            let bits = mag.len() as f64 * 32.0;
            let low = (bits / (radix as f64).log2() / 2.0) as usize;
            let p = BigInt::from_u64(radix as u64).pow(low as u32);
            let (q, r) = div_mag(mag, &p.mag);
            put(&q, radix, chunk, digits, pad.saturating_sub(low), out);
            put(&r, radix, chunk, digits, low, out);
        }
        let (mut chunk, mut digits) = (radix, 1);
        while (chunk as u64) * (radix as u64) < 1 << 32 {
            chunk *= radix;
            digits += 1;
        }
        let mut out = String::new();
        put(&self.mag, radix, chunk, digits, 0, &mut out);
        let t = out.trim_start_matches('0');
        if self.neg {
            format!("-{t}")
        } else {
            t.to_string()
        }
    }

    pub fn neg(&self) -> BigInt {
        Self::new(!self.neg, self.mag.clone())
    }

    pub fn add(&self, o: &BigInt) -> BigInt {
        if self.neg == o.neg {
            return Self::new(self.neg, add_mag(&self.mag, &o.mag));
        }
        match cmp_mag(&self.mag, &o.mag) {
            Ordering::Less => Self::new(o.neg, sub_mag(&o.mag, &self.mag)),
            _ => Self::new(self.neg, sub_mag(&self.mag, &o.mag)),
        }
    }

    pub fn sub(&self, o: &BigInt) -> BigInt {
        self.add(&o.neg())
    }

    pub fn mul(&self, o: &BigInt) -> BigInt {
        Self::new(self.neg != o.neg, mul_mag(&self.mag, &o.mag))
    }

    /// Quotient and remainder, rounded toward zero. `o` isn't zero.
    pub fn div_rem(&self, o: &BigInt) -> (BigInt, BigInt) {
        let (q, r) = div_mag(&self.mag, &o.mag);
        (Self::new(self.neg != o.neg, q), Self::new(self.neg, r))
    }

    pub fn pow(&self, mut e: u32) -> BigInt {
        let mut out = Self::from_u64(1);
        let mut b = self.clone();
        while e > 0 {
            if e & 1 == 1 {
                out = out.mul(&b);
            }
            e >>= 1;
            if e > 0 {
                b = b.mul(&b);
            }
        }
        out
    }

    pub fn shl(&self, n: u64) -> BigInt {
        Self::new(self.neg, shl_mag(&self.mag, n))
    }

    /// Rounds down.
    pub fn shr(&self, n: u64) -> BigInt {
        let m = shr_mag(&self.mag, n);
        let lost = self.neg && shl_mag(&m, n) != self.mag;
        let v = Self::new(self.neg, m);
        if lost {
            if v.is_zero() {
                Self::from_i64(-1)
            } else {
                v.sub(&Self::from_u64(1))
            }
        } else {
            v
        }
    }

    /// Two's complement in `n` words.
    fn words(&self, n: usize) -> Vec<u32> {
        let mut v = self.mag.clone();
        v.resize(n, 0);
        if self.neg {
            let mut carry = true;
            for w in &mut v {
                let (x, c) = (!*w).overflowing_add(carry as u32);
                *w = x;
                carry = c;
            }
        }
        v
    }

    fn from_words(mut v: Vec<u32>) -> BigInt {
        let neg = v.last().is_some_and(|w| w >> 31 == 1);
        if neg {
            let mut carry = true;
            for w in &mut v {
                let (x, c) = (!*w).overflowing_add(carry as u32);
                *w = x;
                carry = c;
            }
        }
        Self::new(neg, v)
    }

    pub fn bitwise(&self, o: &BigInt, f: impl Fn(u32, u32) -> u32) -> BigInt {
        let n = self.mag.len().max(o.mag.len()) + 1;
        let (a, b) = (self.words(n), o.words(n));
        Self::from_words(a.iter().zip(&b).map(|(x, y)| f(*x, *y)).collect())
    }

    pub fn not(&self) -> BigInt {
        self.neg().sub(&Self::from_u64(1))
    }

    /// The lowest `bits` bits, as a number without or with a sign.
    pub fn wrap(&self, bits: u64, signed: bool) -> BigInt {
        if bits == 0 {
            return BigInt::default();
        }
        if self.bits() < bits && !(self.neg && !signed) {
            return self.clone();
        }
        if bits > self.bits() + 64 && signed {
            return self.clone();
        }
        let n = (bits / 32) as usize + 1;
        let mut w = self.words(n.max(self.mag.len() + 1));
        w.truncate(n);
        let top = (bits % 32) as u32;
        w[n - 1] &= if top == 0 { 0 } else { (1u32 << top) - 1 };
        let v = Self::new(false, w);
        let half = Self::from_u64(1).shl(bits - 1);
        if signed && v.compare(&half) != Ordering::Less {
            return v.sub(&Self::from_u64(1).shl(bits));
        }
        v
    }

    pub fn compare(&self, o: &BigInt) -> Ordering {
        match (self.neg, o.neg) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => cmp_mag(&self.mag, &o.mag),
            (true, true) => cmp_mag(&o.mag, &self.mag),
        }
    }

    pub fn compare_f64(&self, v: f64) -> Option<Ordering> {
        if v.is_nan() {
            return None;
        }
        if v.is_infinite() {
            return Some(if v > 0.0 {
                Ordering::Less
            } else {
                Ordering::Greater
            });
        }
        let whole = Self::from_f64(v.trunc())?;
        Some(self.compare(&whole).then_with(|| {
            let f = v.fract();
            0.0f64.partial_cmp(&f).unwrap_or(Ordering::Equal)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_numbers() {
        let a = BigInt::parse("123456789012345678901234567890").unwrap();
        let b = BigInt::parse("-987654321098765432109876543210").unwrap();
        assert_eq!(
            a.mul(&b).to_radix(10),
            "-121932631137021795226185032733622923332237463801111263526900"
        );
        let (q, r) = b.div_rem(&a);
        assert_eq!(
            (q.to_radix(10), r.to_radix(10)),
            ("-8".into(), "-9000000000900000000090".into())
        );
        let big = BigInt::from_u64(3).pow(5000);
        let s = big.to_radix(10);
        assert_eq!(s.len(), 2386);
        assert_eq!(BigInt::parse(&s), Some(big.clone()));
        let (q, r) = big.mul(&a).add(&a.sub(&BigInt::from_u64(1))).div_rem(&a);
        assert_eq!((q, r), (big, a.sub(&BigInt::from_u64(1))));
        assert_eq!(BigInt::from_i64(-5).shr(1).to_radix(10), "-3");
        assert_eq!(BigInt::from_i64(-1).wrap(8, false).to_radix(10), "255");
        assert_eq!(BigInt::from_i64(200).wrap(8, true).to_radix(10), "-56");
        assert_eq!(
            BigInt::from_i64(-6)
                .bitwise(&BigInt::from_i64(11), |a, b| a & b)
                .to_radix(10),
            "10"
        );
        assert_eq!(
            BigInt::from_f64(1e25).unwrap().to_radix(10),
            "10000000000000000905969664"
        );
        assert_eq!(
            BigInt::parse("10000000000000000905969664")
                .unwrap()
                .to_f64(),
            1e25
        );
    }
}
