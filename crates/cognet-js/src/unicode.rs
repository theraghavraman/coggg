//! Properties of characters, case folding and normalisation. The tables are
//! in `unicode.bin`, made by `tools/unicode`.

use crate::string::QuickMap;
use std::sync::OnceLock;

type Ranges = Vec<(u32, u32)>;

struct Tables {
    /// The names of each property and its characters.
    props: Vec<(Vec<String>, Ranges)>,
    strings: Vec<(String, Vec<Vec<u32>>)>,
    fold: QuickMap<u32, u32>,
    ccc: QuickMap<u32, u8>,
    canon: QuickMap<u32, Vec<u32>>,
    compat: QuickMap<u32, Vec<u32>>,
    comp: QuickMap<(u32, u32), u32>,
    id_start: usize,
    id_continue: usize,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn var(&mut self) -> u32 {
        let (mut v, mut shift) = (0, 0);
        loop {
            let b = self.byte();
            v |= ((b & 127) as u32) << shift;
            if b < 128 {
                return v;
            }
            shift += 7;
        }
    }
    fn byte(&mut self) -> u8 {
        let b = self.0[0];
        self.0 = &self.0[1..];
        b
    }
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        a
    }
    fn text(&mut self) -> &'a str {
        let n = self.var() as usize;
        std::str::from_utf8(self.take(n)).unwrap_or("")
    }
    fn more(&self) -> bool {
        !self.0.is_empty()
    }
    fn lists(&mut self) -> QuickMap<u32, Vec<u32>> {
        let (mut m, mut c) = (QuickMap::default(), 0);
        while self.more() {
            c += self.var();
            let n = self.var();
            m.insert(c, (0..n).map(|_| self.var()).collect());
        }
        m
    }
}

fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        let mut all = Reader(include_bytes!("unicode.bin"));
        let mut section = || {
            let n = all.take(4);
            let n = u32::from_le_bytes([n[0], n[1], n[2], n[3]]);
            Reader(all.take(n as usize))
        };
        let mut r = section();
        let mut props = Vec::new();
        while r.more() {
            let names = r.text().split(',').map(str::to_string).collect();
            let mut at = 0;
            let ranges = (0..r.var())
                .map(|_| {
                    let a = at + r.var();
                    let b = a + r.var();
                    at = b + 1;
                    (a, b)
                })
                .collect();
            props.push((names, ranges));
        }
        let mut r = section();
        let mut strings = Vec::new();
        while r.more() {
            let mut parts = r.text().split('\0');
            let name = parts.next().unwrap_or("").to_string();
            let all = parts.map(|s| s.chars().map(|c| c as u32).collect());
            strings.push((name, all.collect()));
        }
        let mut r = section();
        let (mut fold, mut c) = (QuickMap::default(), 0);
        while r.more() {
            c += r.var();
            fold.insert(c, c - r.var());
        }
        let mut r = section();
        let (mut ccc, mut c) = (QuickMap::default(), 0);
        while r.more() {
            c += r.var();
            ccc.insert(c, r.byte());
        }
        let canon = section().lists();
        let compat = section().lists();
        let mut r = section();
        let mut comp = QuickMap::default();
        while r.more() {
            let pair = (r.var(), r.var());
            comp.insert(pair, r.var());
        }
        let find = |name: &str| {
            let has = |p: &(Vec<String>, Ranges)| p.0.iter().any(|n| n == name);
            props.iter().position(has).unwrap_or(0)
        };
        let (id_start, id_continue) = (find("ID_Start"), find("ID_Continue"));
        Tables {
            props,
            strings,
            fold,
            ccc,
            canon,
            compat,
            comp,
            id_start,
            id_continue,
        }
    })
}

pub fn within(r: &[(u32, u32)], c: u32) -> bool {
    r.binary_search_by(|(a, b)| {
        if c < *a {
            std::cmp::Ordering::Greater
        } else if c > *b {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Equal
        }
    })
    .is_ok()
}

pub fn is_id_start(c: u32) -> bool {
    let t = tables();
    within(&t.props[t.id_start].1, c)
}

pub fn is_id_continue(c: u32) -> bool {
    let t = tables();
    within(&t.props[t.id_continue].1, c)
}

/// The characters with the property written in `\p{…}`.
pub fn property(name: &str) -> Option<&'static [(u32, u32)]> {
    let t = tables();
    let p = t.props.iter().find(|p| p.0.iter().any(|n| n == name));
    p.map(|p| p.1.as_slice())
}

/// The strings with the property written in `\p{…}` (only with the `v` flag).
pub fn string_property(name: &str) -> Option<Vec<&'static [u32]>> {
    let t = tables();
    if name == "RGI_Emoji" {
        let all = t.strings.iter().flat_map(|s| s.1.iter().map(Vec::as_slice));
        return Some(all.collect());
    }
    let s = t.strings.iter().find(|s| s.0 == name)?;
    Some(s.1.iter().map(Vec::as_slice).collect())
}

/// One character for all that differ only in case (simple case folding).
pub fn fold(c: u32) -> u32 {
    if c < 128 {
        return if (97..123).contains(&c) { c - 32 } else { c };
    }
    tables().fold.get(&c).copied().unwrap_or(c)
}

/// Every pair of characters that are equal without regard to case.
pub fn folded() -> impl Iterator<Item = (u32, u32)> {
    tables().fold.iter().map(|(a, b)| (*a, *b))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Form {
    Nfc,
    Nfd,
    Nfkc,
    Nfkd,
}

pub fn normalize(s: &[u16], form: Form) -> Vec<u16> {
    let t = tables();
    let class = |c: u32| t.ccc.get(&c).copied().unwrap_or(0);
    let compat = matches!(form, Form::Nfkc | Form::Nfkd);
    let mut out: Vec<u32> = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let mut c = s[i] as u32;
        i += 1;
        if (0xD800..0xDC00).contains(&c) && i < s.len() && (0xDC00..0xE000).contains(&s[i]) {
            c = crate::string::join_pair(c as u16, s[i]);
            i += 1;
        }
        if (0xAC00..0xD7A4).contains(&c) {
            let k = c - 0xAC00;
            out.push(0x1100 + k / 588);
            out.push(0x1161 + k % 588 / 28);
            if k % 28 > 0 {
                out.push(0x11A7 + k % 28);
            }
            continue;
        }
        let d = if compat { t.compat.get(&c) } else { None };
        match d.or_else(|| t.canon.get(&c)) {
            Some(d) => out.extend(d),
            None => out.push(c),
        }
    }
    // Marks in the order of their classes.
    let mut a = 0;
    while a < out.len() {
        if class(out[a]) == 0 {
            a += 1;
            continue;
        }
        let mut b = a;
        while b < out.len() && class(out[b]) != 0 {
            b += 1;
        }
        out[a..b].sort_by_key(|c| class(*c));
        a = b;
    }
    if matches!(form, Form::Nfc | Form::Nfkc) {
        let mut done: Vec<u32> = Vec::with_capacity(out.len());
        let mut base: Option<usize> = None;
        let mut last = 0u8;
        for c in out {
            let k = class(c);
            if let Some(b) = base {
                let next_to = b + 1 == done.len();
                if next_to || (last != 0 && last < k) {
                    if let Some(x) = join(t, done[b], c, next_to) {
                        done[b] = x;
                        continue;
                    }
                }
            }
            if k == 0 {
                base = Some(done.len());
            }
            last = k;
            done.push(c);
        }
        out = done;
    }
    let mut v = Vec::with_capacity(out.len());
    out.into_iter()
        .for_each(|c| crate::string::push_code_point(&mut v, c));
    v
}

fn join(t: &Tables, a: u32, b: u32, next_to: bool) -> Option<u32> {
    if next_to && (0x1100..0x1113).contains(&a) && (0x1161..0x1176).contains(&b) {
        return Some(0xAC00 + ((a - 0x1100) * 21 + b - 0x1161) * 28);
    }
    let lv = (0xAC00..0xD7A4).contains(&a) && (a - 0xAC00).is_multiple_of(28);
    if next_to && lv && (0x11A8..0x11C3).contains(&b) {
        return Some(a + b - 0x11A7);
    }
    t.comp.get(&(a, b)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn properties_folding_and_normal_forms() {
        assert!(is_id_start('é' as u32) && !is_id_start('1' as u32));
        assert!(within(property("Script=Greek").unwrap(), 'λ' as u32));
        assert_eq!(fold('ſ' as u32), 'S' as u32);
        assert_eq!(fold('К' as u32), fold('к' as u32));
        let u = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        assert_eq!(normalize(&u("e\u{301}"), Form::Nfc), u("é"));
        assert_eq!(
            normalize(&u("ﬁ각"), Form::Nfkd),
            u("fi\u{1100}\u{1161}\u{11A8}")
        );
        assert_eq!(
            normalize(&u("\u{1100}\u{1161}\u{11A8}"), Form::Nfc),
            u("각")
        );
        assert_eq!(string_property("RGI_Emoji").unwrap().len() > 3000, true);
    }
}
