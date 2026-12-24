//! JavaScript strings and names.
//!
//! A string is a sequence of 16-bit units. Text that fits is kept in one byte
//! per character (Latin-1). Joining long strings only notes the two halves
//! (a "rope"); the text is put together when somebody looks at it, so
//! building a string piece by piece in a loop stays fast.

use std::cell::{Cell, OnceCell};
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

/// The characters of a string. One text always has the same form: `W` only
/// if a unit is above 255.
#[derive(Debug, Clone)]
pub enum Flat {
    L(Box<[u8]>),
    W(Box<[u16]>),
}

const NO_ATOM: u32 = u32::MAX;
/// Longest string, in units.
pub const MAX_LEN: usize = (1 << 29) - 24;
/// Shorter results are copied instead of noted as two halves.
const ROPE_FROM: usize = 40;

struct Inner {
    len: u32,
    atom: Cell<u32>,
    flat: OnceCell<Flat>,
    rope: Cell<Option<Box<(JsStr, JsStr)>>>,
}

impl JsStr {
    /// Where its length is, in what it points to.
    #[cfg(feature = "jit")]
    pub(crate) const LENGTH_AT: usize = std::mem::offset_of!(Inner, len);
}

impl Drop for Inner {
    // Ropes can be very deep: take them apart without recursion.
    fn drop(&mut self) {
        let Some(b) = self.rope.take() else { return };
        let mut open = vec![b.0, b.1];
        while let Some(mut s) = open.pop() {
            if let Some(i) = Rc::get_mut(&mut s.0) {
                if let Some(b) = i.rope.take() {
                    open.push(b.0);
                    open.push(b.1);
                }
            }
        }
    }
}

/// A JavaScript string; copying one is cheap.
#[derive(Clone)]
pub struct JsStr(Rc<Inner>);

impl JsStr {
    fn from_flat(f: Flat) -> JsStr {
        let len = match &f {
            Flat::L(b) => b.len(),
            Flat::W(b) => b.len(),
        } as u32;
        JsStr(Rc::new(Inner {
            len,
            atom: Cell::new(NO_ATOM),
            flat: OnceCell::from(f),
            rope: Cell::new(None),
        }))
    }

    pub fn empty() -> JsStr {
        Self::from_flat(Flat::L(Box::new([])))
    }

    pub fn from_latin1(b: Vec<u8>) -> JsStr {
        Self::from_flat(Flat::L(b.into_boxed_slice()))
    }

    pub fn from_units(u: &[u16]) -> JsStr {
        if u.iter().all(|c| *c < 256) {
            Self::from_latin1(u.iter().map(|c| *c as u8).collect())
        } else {
            Self::from_flat(Flat::W(u.into()))
        }
    }

    pub fn from_code_point(c: u32) -> JsStr {
        if c < 256 {
            return Self::from_latin1(vec![c as u8]);
        }
        let mut v = Vec::with_capacity(2);
        push_code_point(&mut v, c);
        Self::from_units(&v)
    }

    pub fn len(&self) -> usize {
        self.0.len as usize
    }

    pub fn is_empty(&self) -> bool {
        self.0.len == 0
    }

    /// The characters, put together if that hasn't happened yet.
    pub fn flat(&self) -> &Flat {
        if let Some(f) = self.0.flat.get() {
            return f;
        }
        self.flatten()
    }

    #[cold]
    fn flatten(&self) -> &Flat {
        let halves = self.0.rope.take().expect("a string has text or halves");
        let total = self.len();
        let mut narrow: Vec<u8> = Vec::with_capacity(total);
        let mut wide: Vec<u16> = Vec::new();
        let mut is_wide = false;
        let mut open = vec![halves.1.clone(), halves.0.clone()];
        while let Some(s) = open.pop() {
            if let Some(f) = s.0.flat.get() {
                match f {
                    Flat::L(b) if !is_wide => narrow.extend_from_slice(b),
                    Flat::L(b) => wide.extend(b.iter().map(|c| *c as u16)),
                    Flat::W(b) => {
                        if !is_wide {
                            is_wide = true;
                            wide = Vec::with_capacity(total);
                            wide.extend(narrow.iter().map(|c| *c as u16));
                            narrow = Vec::new();
                        }
                        wide.extend_from_slice(b);
                    }
                }
            } else {
                let r = s.0.rope.take().expect("halves");
                open.push(r.1.clone());
                open.push(r.0.clone());
                s.0.rope.set(Some(r));
            }
        }
        drop(halves);
        self.0.flat.get_or_init(|| {
            if is_wide {
                Flat::W(wide.into_boxed_slice())
            } else {
                Flat::L(narrow.into_boxed_slice())
            }
        })
    }

    /// The unit at `i`, which must be inside the string.
    pub fn at(&self, i: usize) -> u16 {
        match self.flat() {
            Flat::L(b) => b[i] as u16,
            Flat::W(b) => b[i],
        }
    }

    pub fn get(&self, i: usize) -> Option<u16> {
        (i < self.len()).then(|| self.at(i))
    }

    /// The code point at `i` and how many units it takes.
    pub fn code_point_at(&self, i: usize) -> (u32, usize) {
        let a = self.at(i);
        if (0xD800..0xDC00).contains(&a) && i + 1 < self.len() {
            let b = self.at(i + 1);
            if (0xDC00..0xE000).contains(&b) {
                return (join_pair(a, b), 2);
            }
        }
        (a as u32, 1)
    }

    pub fn slice(&self, from: usize, to: usize) -> JsStr {
        if from == 0 && to == self.len() {
            return self.clone();
        }
        if from >= to {
            return Self::empty();
        }
        match self.flat() {
            Flat::L(b) => Self::from_latin1(b[from..to].to_vec()),
            Flat::W(b) => Self::from_units(&b[from..to]),
        }
    }

    /// `a + b`. The caller checks [`MAX_LEN`].
    pub fn concat(a: &JsStr, b: &JsStr) -> JsStr {
        if a.is_empty() {
            return b.clone();
        }
        if b.is_empty() {
            return a.clone();
        }
        let len = a.len() + b.len();
        if len < ROPE_FROM {
            if let (Flat::L(x), Flat::L(y)) = (a.flat(), b.flat()) {
                let mut v = Vec::with_capacity(len);
                v.extend_from_slice(x);
                v.extend_from_slice(y);
                return Self::from_latin1(v);
            }
            let mut v = Vec::with_capacity(len);
            a.push_to(&mut v);
            b.push_to(&mut v);
            return Self::from_flat(Flat::W(v.into_boxed_slice()));
        }
        JsStr(Rc::new(Inner {
            len: len as u32,
            atom: Cell::new(NO_ATOM),
            flat: OnceCell::new(),
            rope: Cell::new(Some(Box::new((a.clone(), b.clone())))),
        }))
    }

    pub fn push_to(&self, v: &mut Vec<u16>) {
        match self.flat() {
            Flat::L(b) => v.extend(b.iter().map(|c| *c as u16)),
            Flat::W(b) => v.extend_from_slice(b),
        }
    }

    pub fn units(&self) -> Vec<u16> {
        let mut v = Vec::with_capacity(self.len());
        self.push_to(&mut v);
        v
    }

    /// As a Rust string; halves of broken pairs become U+FFFD.
    pub fn to_rust(&self) -> String {
        match self.flat() {
            Flat::L(b) => b.iter().map(|c| *c as char).collect(),
            Flat::W(b) => String::from_utf16_lossy(b),
        }
    }

    pub fn eq_str(&self, s: &str) -> bool {
        match self.flat() {
            Flat::L(b) if s.is_ascii() => &**b == s.as_bytes(),
            _ => *self == JsStr::from(s),
        }
    }

    /// Where `what` begins at or after `from`.
    pub fn index_of(&self, what: &JsStr, from: usize) -> Option<usize> {
        let (n, m) = (self.len(), what.len());
        if from + m > n {
            return None;
        }
        if m == 0 {
            return Some(from);
        }
        match (self.flat(), what.flat()) {
            (Flat::L(h), Flat::L(w)) => find(&h[from..], w).map(|i| i + from),
            (Flat::W(h), Flat::W(w)) => find(&h[from..], w).map(|i| i + from),
            (Flat::W(h), Flat::L(w)) => {
                let w: Vec<u16> = w.iter().map(|c| *c as u16).collect();
                find(&h[from..], &w).map(|i| i + from)
            }
            (Flat::L(_), Flat::W(_)) => None,
        }
    }

    pub fn last_index_of(&self, what: &JsStr, from: usize) -> Option<usize> {
        let (n, m) = (self.len(), what.len());
        if m > n {
            return None;
        }
        let first = what.units();
        (0..=from.min(n - m))
            .rev()
            .find(|&i| (0..m).all(|j| self.at(i + j) == first[j]))
    }

    pub fn starts_with_at(&self, what: &JsStr, at: usize) -> bool {
        at + what.len() <= self.len() && (0..what.len()).all(|j| self.at(at + j) == what.at(j))
    }

    /// The array index this is the name of, if any ("0", "17", not "01").
    pub fn as_index(&self) -> Option<u32> {
        let n = self.len();
        if n == 0 || n > 10 {
            return None;
        }
        let Flat::L(b) = self.flat() else { return None };
        if !b[0].is_ascii_digit() || (b[0] == b'0' && n > 1) {
            return None;
        }
        let mut v: u64 = 0;
        for c in b.iter() {
            if !c.is_ascii_digit() {
                return None;
            }
            v = v * 10 + (c - b'0') as u64;
        }
        (v < u32::MAX as u64).then_some(v as u32)
    }

    fn content_hash(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut add = |c: u64| h = (h.rotate_left(5) ^ c).wrapping_mul(0x517c_c1b7_2722_0a95);
        match self.flat() {
            Flat::L(b) => b.iter().for_each(|c| add(*c as u64)),
            Flat::W(b) => b.iter().for_each(|c| add(*c as u64)),
        }
        h ^ (h >> 29)
    }

    /// Whether both are the same piece of memory.
    pub fn same(&self, o: &JsStr) -> bool {
        Rc::ptr_eq(&self.0, &o.0)
    }
}

fn find<T: Copy + PartialEq>(hay: &[T], what: &[T]) -> Option<usize> {
    let (first, rest) = (what[0], &what[1..]);
    let last = hay.len().checked_sub(what.len())?;
    let mut i = 0;
    while i <= last {
        i += hay[i..=last].iter().position(|c| *c == first)?;
        if hay[i + 1..].starts_with(rest) {
            return Some(i);
        }
        i += 1;
    }
    None
}

pub fn join_pair(a: u16, b: u16) -> u32 {
    0x10000 + (((a as u32) - 0xD800) << 10) + (b as u32 - 0xDC00)
}

pub fn push_code_point(v: &mut Vec<u16>, c: u32) {
    if c < 0x10000 {
        v.push(c as u16);
    } else {
        let c = c - 0x10000;
        v.push(0xD800 + (c >> 10) as u16);
        v.push(0xDC00 + (c & 0x3FF) as u16);
    }
}

impl From<&str> for JsStr {
    fn from(s: &str) -> JsStr {
        if s.is_ascii() {
            return Self::from_latin1(s.as_bytes().to_vec());
        }
        let u: Vec<u16> = s.encode_utf16().collect();
        Self::from_units(&u)
    }
}

impl From<String> for JsStr {
    fn from(s: String) -> JsStr {
        if s.is_ascii() {
            return Self::from_latin1(s.into_bytes());
        }
        Self::from(s.as_str())
    }
}

impl PartialEq for JsStr {
    fn eq(&self, o: &JsStr) -> bool {
        if self.same(o) {
            return true;
        }
        if self.0.len != o.0.len {
            return false;
        }
        let (a, b) = (self.0.atom.get(), o.0.atom.get());
        if a != NO_ATOM && b != NO_ATOM {
            return a == b;
        }
        match (self.flat(), o.flat()) {
            (Flat::L(a), Flat::L(b)) => a == b,
            (Flat::W(a), Flat::W(b)) => a == b,
            _ => false,
        }
    }
}
impl Eq for JsStr {}

impl PartialOrd for JsStr {
    fn partial_cmp(&self, o: &JsStr) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for JsStr {
    fn cmp(&self, o: &JsStr) -> Ordering {
        match (self.flat(), o.flat()) {
            (Flat::L(a), Flat::L(b)) => a.cmp(b),
            (Flat::W(a), Flat::W(b)) => a.cmp(b),
            (Flat::L(a), Flat::W(b)) => a.iter().map(|c| *c as u16).cmp(b.iter().copied()),
            (Flat::W(a), Flat::L(b)) => a.iter().copied().cmp(b.iter().map(|c| *c as u16)),
        }
    }
}
impl Hash for JsStr {
    fn hash<H: Hasher>(&self, h: &mut H) {
        h.write_u64(self.content_hash());
    }
}
impl fmt::Debug for JsStr {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:?}", self.to_rust())
    }
}
impl fmt::Display for JsStr {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.to_rust())
    }
}

/// A fast hash for small keys such as names and object numbers.
#[derive(Default, Clone, Copy)]
pub struct QuickHasher(u64);
impl Hasher for QuickHasher {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u64(*b as u64);
        }
    }
    fn write_u8(&mut self, i: u8) {
        self.write_u64(i as u64);
    }
    fn write_u32(&mut self, i: u32) {
        self.write_u64(i as u64);
    }
    fn write_usize(&mut self, i: usize) {
        self.write_u64(i as u64);
    }
    fn write_isize(&mut self, i: isize) {
        self.write_u64(i as u64);
    }
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}
pub type Quick = std::hash::BuildHasherDefault<QuickHasher>;
pub type QuickMap<K, V> = std::collections::HashMap<K, V, Quick>;
pub type QuickSet<K> = std::collections::HashSet<K, Quick>;

/// A name with a number of its own, so that names compare quickly.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct Atom(pub u32);

/// Every name in use.
#[derive(Clone)]
pub struct Atoms {
    list: Vec<JsStr>,
    table: Vec<u32>,
}

impl Default for Atoms {
    fn default() -> Self {
        Self::new()
    }
}

impl Atoms {
    pub fn new() -> Atoms {
        let mut a = Atoms {
            list: Vec::with_capacity(2048),
            table: vec![NO_ATOM; 4096],
        };
        for (i, s) in crate::names::NAMES.iter().enumerate() {
            let got = a.intern_str(s);
            debug_assert_eq!(got.0 as usize, i, "{s} is listed twice");
        }
        a
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn intern_str(&mut self, s: &str) -> Atom {
        self.intern(&JsStr::from(s))
    }

    pub fn intern(&mut self, s: &JsStr) -> Atom {
        let known = s.0.atom.get();
        if known != NO_ATOM {
            return Atom(known);
        }
        let mask = self.table.len() - 1;
        let mut i = s.content_hash() as usize & mask;
        loop {
            match self.table[i] {
                NO_ATOM => break,
                n if self.list[n as usize] == *s => {
                    s.0.atom.set(n);
                    return Atom(n);
                }
                _ => i = (i + 1) & mask,
            }
        }
        let n = self.list.len() as u32;
        s.0.atom.set(n);
        self.list.push(s.clone());
        self.table[i] = n;
        if self.list.len() * 2 > self.table.len() {
            self.grow();
        }
        Atom(n)
    }

    fn grow(&mut self) {
        let mask = self.table.len() * 2 - 1;
        self.table = vec![NO_ATOM; mask + 1];
        for (n, s) in self.list.iter().enumerate() {
            let mut i = s.content_hash() as usize & mask;
            while self.table[i] != NO_ATOM {
                i = (i + 1) & mask;
            }
            self.table[i] = n as u32;
        }
    }

    pub fn str(&self, a: Atom) -> &JsStr {
        &self.list[a.0 as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_joins_come_apart_without_recursion() {
        let mut s = JsStr::empty();
        for _ in 0..300_000 {
            s = JsStr::concat(&s, &JsStr::from("ab"));
        }
        let copy = s.clone();
        assert_eq!(copy.len(), 600_000);
        assert_eq!(copy.at(599_999), b'b' as u16);
        let mut t = JsStr::empty();
        for _ in 0..300_000 {
            t = JsStr::concat(&JsStr::from("é…"), &t);
        }
        drop(t);
    }

    #[test]
    fn names_are_shared() {
        let mut a = Atoms::new();
        let x = a.intern_str("somethingNew");
        let y = a.intern(&JsStr::concat(&"something".into(), &"New".into()));
        assert_eq!(x, y);
        assert_eq!(JsStr::from("12").as_index(), Some(12));
        assert_eq!(JsStr::from("012").as_index(), None);
        assert_eq!(JsStr::from("4294967295").as_index(), None);
    }
}
