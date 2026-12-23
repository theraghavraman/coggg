//! Collects what the engine needs of the Unicode Character Database into one
//! compact file. Properties come from the lists test262 publishes (generated
//! from the database), decompositions and case folding from two crates that
//! carry the database's tables.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use unicode_normalization::char::{
    canonical_combining_class, compose, decompose_canonical, decompose_compatible,
};

fn var(out: &mut Vec<u8>, mut v: u32) {
    while v >= 128 {
        out.push(v as u8 | 128);
        v >>= 7;
    }
    out.push(v as u8);
}

fn hex_after<'a>(s: &'a str, key: &str) -> &'a str {
    let i = s.find(key).unwrap() + key.len();
    &s[i..]
}

fn numbers(s: &str) -> Vec<u32> {
    s.split("0x").skip(1).map(|p| u32::from_str_radix(&p[..6], 16).unwrap()).collect()
}

fn text(s: &str) -> String {
    let mut out = Vec::new();
    let mut c = s.chars().peekable();
    while let Some(x) = c.next() {
        if x != '\\' {
            out.push(x as u32);
            continue;
        }
        let kind = c.next().unwrap();
        let mut h = String::new();
        if c.peek() == Some(&'{') {
            c.next();
            while let Some(d) = c.next() {
                if d == '}' {
                    break;
                }
                h.push(d);
            }
        } else {
            for _ in 0..if kind == 'x' { 2 } else { 4 } {
                h.push(c.next().unwrap());
            }
        }
        out.push(u32::from_str_radix(&h, 16).unwrap());
    }
    out.into_iter().map(|c| char::from_u32(c).unwrap()).collect()
}

fn main() {
    let root = std::env::args().nth(1).expect("the path of test262");
    let dir = format!("{root}/test/built-ins/RegExp/property-escapes/generated");
    let mut sections: Vec<Vec<u8>> = Vec::new();

    // Properties of characters.
    let mut props = Vec::new();
    let mut files: Vec<_> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    for f in files.iter().filter(|f| f.extension().is_some()) {
        let s = fs::read_to_string(f).unwrap();
        let names: BTreeSet<&str> = s
            .split("\\p{")
            .skip(1)
            .map(|p| &p[..p.find('}').unwrap()])
            .collect();
        let body = hex_after(&s, "const matchSymbols = buildString({");
        let body = &body[..body.find("});").unwrap()];
        let (lone, ranges) = body.split_once("ranges:").unwrap();
        let mut r: Vec<(u32, u32)> = numbers(lone).into_iter().map(|c| (c, c)).collect();
        r.extend(numbers(ranges).chunks(2).map(|c| (c[0], c[1])));
        r.sort();
        let names: Vec<&str> = names.into_iter().collect();
        let names = names.join(",");
        var(&mut props, names.len() as u32);
        props.extend(names.as_bytes());
        // Neighbouring ranges become one.
        let mut joined: Vec<(u32, u32)> = Vec::new();
        for (a, b) in r {
            match joined.last_mut() {
                Some(l) if l.1 + 1 >= a => l.1 = l.1.max(b),
                _ => joined.push((a, b)),
            }
        }
        var(&mut props, joined.len() as u32);
        let mut at = 0;
        for (a, b) in joined {
            var(&mut props, a - at);
            var(&mut props, b - a);
            at = b + 1;
        }
    }
    sections.push(props);

    // Properties of strings.
    let mut strings = Vec::new();
    for name in [
        "Basic_Emoji",
        "Emoji_Keycap_Sequence",
        "RGI_Emoji_Modifier_Sequence",
        "RGI_Emoji_Flag_Sequence",
        "RGI_Emoji_Tag_Sequence",
        "RGI_Emoji_ZWJ_Sequence",
    ] {
        let s = fs::read_to_string(format!("{dir}/strings/{name}.js")).unwrap();
        let body = hex_after(&s, "matchStrings: [");
        let body = &body[..body.find(']').unwrap()];
        let all: Vec<String> = body.split('"').skip(1).step_by(2).map(text).collect();
        let t = format!("{name}\0{}", all.join("\0"));
        var(&mut strings, t.len() as u32);
        strings.extend(t.as_bytes());
    }
    sections.push(strings);

    // Case folding: each character and the smallest it is equal to.
    let mut orbit: BTreeMap<u32, u32> = BTreeMap::new();
    let same = |c: char| -> BTreeSet<u32> {
        let mut u = regex_syntax::hir::ClassUnicode::new([
            regex_syntax::hir::ClassUnicodeRange::new(c, c),
        ]);
        u.try_case_fold_simple().unwrap();
        let mut all: BTreeSet<u32> =
            u.iter().flat_map(|r| r.start() as u32..=r.end() as u32).collect();
        if all.len() == 1 && c as u32 > 0xA7C0 {
            // Pairs newer than that crate's tables.
            for m in [c.to_lowercase().collect::<Vec<_>>(), c.to_uppercase().collect()] {
                if m.len() == 1 {
                    all.insert(m[0] as u32);
                }
            }
        }
        all
    };
    for c in (0..=0x10FFFF).filter_map(char::from_u32) {
        let first = *same(c).iter().next().unwrap();
        if first != c as u32 {
            orbit.insert(c as u32, first);
        }
    }
    let mut fold = Vec::new();
    let mut at = 0;
    for (c, to) in &orbit {
        var(&mut fold, c - at);
        var(&mut fold, c - to);
        at = *c;
    }
    sections.push(fold);

    // Normalisation.
    let (mut ccc, mut canon, mut compat, mut comp) = (vec![], vec![], vec![], vec![]);
    let (mut a1, mut a2, mut a3) = (0, 0, 0);
    for c in (0..=0x10FFFF).filter_map(char::from_u32) {
        let u = c as u32;
        if (0xAC00..0xD7A4).contains(&u) {
            continue; // Hangul follows a formula.
        }
        let k = canonical_combining_class(c);
        if k > 0 {
            var(&mut ccc, u - a1);
            ccc.push(k);
            a1 = u;
        }
        let mut d = Vec::new();
        decompose_canonical(c, |x| d.push(x as u32));
        let mut e = Vec::new();
        decompose_compatible(c, |x| e.push(x as u32));
        if d != [u] {
            var(&mut canon, u - a2);
            var(&mut canon, d.len() as u32);
            d.iter().for_each(|x| var(&mut canon, *x));
            a2 = u;
        }
        if e != d {
            var(&mut compat, u - a3);
            var(&mut compat, e.len() as u32);
            e.iter().for_each(|x| var(&mut compat, *x));
            a3 = u;
        }
    }
    // Every pair that joins into one character.
    let mut seen = BTreeSet::new();
    for c in (0..=0x10FFFF).filter_map(char::from_u32) {
        if (0xAC00..0xD7A4).contains(&(c as u32)) {
            continue;
        }
        let mut d = Vec::new();
        decompose_canonical(c, |x| d.push(x));
        if d.len() < 2 {
            continue;
        }
        let last = d[d.len() - 1];
        let head = d[1..d.len() - 1].iter().try_fold(d[0], |a, b| compose(a, *b));
        if let Some(h) = head {
            if let Some(x) = compose(h, last) {
                seen.insert((h as u32, last as u32, x as u32));
            }
        }
    }
    for (a, b, x) in seen {
        var(&mut comp, a);
        var(&mut comp, b);
        var(&mut comp, x);
    }
    sections.extend([ccc, canon, compat, comp]);

    let mut out = Vec::new();
    for s in &sections {
        out.extend((s.len() as u32).to_le_bytes());
        out.extend(s);
    }
    eprintln!("{:?}", sections.iter().map(Vec::len).collect::<Vec<_>>());
    fs::write("../../src/unicode.bin", out).unwrap();
}
