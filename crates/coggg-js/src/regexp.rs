//! Regular expressions: a parser, a compiler to small instructions and a
//! matcher that goes back over its choices with a list of its own instead of
//! recursion. The host is asked now and then whether to go on, so an
//! expression that would take forever can be stopped.

use crate::string::{Flat, JsStr, QuickMap};
use crate::unicode;
use std::rc::Rc;
use std::sync::OnceLock;

type Res<T> = Result<T, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Flags {
    pub indices: bool,
    pub global: bool,
    pub ignore_case: bool,
    pub multiline: bool,
    pub dot_all: bool,
    pub unicode: bool,
    pub sets: bool,
    pub sticky: bool,
}

impl Flags {
    pub fn parse(s: &JsStr) -> Res<Flags> {
        let mut f = Flags::default();
        for c in s.units() {
            let slot = match c as u8 {
                _ if c > 127 => return Err("Invalid flags".into()),
                b'd' => &mut f.indices,
                b'g' => &mut f.global,
                b'i' => &mut f.ignore_case,
                b'm' => &mut f.multiline,
                b's' => &mut f.dot_all,
                b'u' => &mut f.unicode,
                b'v' => &mut f.sets,
                b'y' => &mut f.sticky,
                _ => return Err("Invalid flags".into()),
            };
            if std::mem::replace(slot, true) {
                return Err("Invalid flags".into());
            }
        }
        if f.unicode && f.sets {
            return Err("Invalid flags".into());
        }
        Ok(f)
    }

    /// Characters are code points, not halves of pairs.
    pub fn full(&self) -> bool {
        self.unicode || self.sets
    }
}

// ---- sets of characters ----

#[derive(Debug, Clone, Default, PartialEq)]
struct Chars {
    /// In order, without overlaps.
    ranges: Vec<(u32, u32)>,
    /// With the `v` flag, a class may also contain strings.
    strings: Vec<Vec<u32>>,
}

const LAST: u32 = 0x10FFFF;

impl Chars {
    fn of(r: &[(u32, u32)]) -> Chars {
        Chars {
            ranges: r.to_vec(),
            strings: Vec::new(),
        }
    }
    fn add(&mut self, a: u32, b: u32) {
        self.ranges.push((a, b));
    }
    fn tidy(&mut self) {
        self.ranges.sort_unstable();
        let mut out: Vec<(u32, u32)> = Vec::with_capacity(self.ranges.len());
        for (a, b) in self.ranges.drain(..) {
            match out.last_mut() {
                Some(l) if l.1 as u64 + 1 >= a as u64 => l.1 = l.1.max(b),
                _ => out.push((a, b)),
            }
        }
        self.ranges = out;
        self.strings.sort();
        self.strings.dedup();
    }
    fn join(&mut self, o: &Chars) {
        self.ranges.extend(&o.ranges);
        self.strings.extend(o.strings.iter().cloned());
    }
    fn inverted(&self) -> Chars {
        let mut at = 0;
        let mut out = Vec::new();
        for (a, b) in &self.ranges {
            if *a > at {
                out.push((at, a - 1));
            }
            at = b + 1;
        }
        if at <= LAST {
            out.push((at, LAST));
        }
        Chars::of(&out)
    }
    fn both(&self, o: &Chars) -> Chars {
        let mut u = self.inverted();
        u.ranges.extend(o.inverted().ranges);
        u.tidy();
        let mut r = u.inverted();
        r.strings = self.strings.clone();
        r.strings.retain(|s| o.strings.contains(s));
        r
    }
    fn without(&self, o: &Chars) -> Chars {
        let mut r = self.both(&Chars::of(&o.inverted().ranges));
        r.strings = self.strings.clone();
        r.strings.retain(|s| !o.strings.contains(s));
        r
    }
    /// Add everything that is equal to a member without regard to case.
    fn close_case(&mut self, full: bool) {
        self.tidy();
        let mut more = Vec::new();
        for g in case_groups(full) {
            let has = |c: &&u32| unicode::within(&self.ranges, **c);
            if g.iter().any(|c| has(&c)) && !g.iter().all(|c| has(&c)) {
                more.extend(g.iter().map(|c| (*c, *c)));
            }
        }
        self.ranges.extend(more);
        self.tidy();
    }
}

fn digits() -> Chars {
    Chars::of(&[(48, 57)])
}
fn words() -> Chars {
    Chars::of(&[(48, 57), (65, 90), (95, 95), (97, 122)])
}
fn spaces() -> Chars {
    let mut c = Chars::of(&[
        (9, 13),
        (32, 32),
        (0xA0, 0xA0),
        (0x1680, 0x1680),
        (0x2000, 0x200A),
        (0x2028, 0x2029),
        (0x202F, 0x202F),
        (0x205F, 0x205F),
        (0x3000, 0x3000),
        (0xFEFF, 0xFEFF),
    ]);
    c.tidy();
    c
}

/// `Canonicalize` without the `u` flag: the upper case letter.
fn upper(c: u32) -> u32 {
    if c < 128 {
        return if (97..123).contains(&c) { c - 32 } else { c };
    }
    static T: OnceLock<QuickMap<u32, u32>> = OnceLock::new();
    let t = T.get_or_init(|| {
        let mut m = QuickMap::default();
        for u in (128..0x10000).filter_map(char::from_u32) {
            let mut it = u.to_uppercase();
            if let (Some(x), None) = (it.next(), it.next()) {
                let x = x as u32;
                if x != u as u32 && (128..0x10000).contains(&x) {
                    m.insert(u as u32, x);
                }
            }
        }
        m
    });
    t.get(&c).copied().unwrap_or(c)
}

fn canon(c: u32, full: bool) -> u32 {
    if full {
        unicode::fold(c)
    } else {
        upper(c)
    }
}

/// Characters that are equal without regard to case, group by group.
fn case_groups(full: bool) -> &'static [Vec<u32>] {
    static T: [OnceLock<Vec<Vec<u32>>>; 2] = [const { OnceLock::new() }; 2];
    T[full as usize].get_or_init(|| {
        let mut m: QuickMap<u32, Vec<u32>> = QuickMap::default();
        let mut put = |c: u32, to: u32| {
            m.entry(to).or_insert_with(|| vec![to]).push(c);
        };
        if full {
            unicode::folded().for_each(|(c, to)| put(c, to));
        } else {
            for c in 0..0x10000 {
                let to = upper(c);
                if to != c {
                    put(c, to);
                }
            }
        }
        let mut v: Vec<Vec<u32>> = m.into_values().collect();
        v.sort();
        v.iter_mut().for_each(|g| {
            g.sort_unstable();
            g.dedup();
        });
        v
    })
}

/// A set as the matcher uses it.
#[derive(Debug)]
struct Set {
    low: [u64; 4],
    ranges: Box<[(u32, u32)]>,
}

impl Set {
    fn new(c: &Chars) -> Set {
        let mut low = [0u64; 4];
        for (a, b) in &c.ranges {
            for x in *a..=(*b).min(255) {
                low[x as usize / 64] |= 1 << (x % 64);
            }
        }
        let high = c.ranges.iter().filter(|r| r.1 > 255).copied();
        Set {
            low,
            ranges: high.collect(),
        }
    }
    #[inline]
    fn has(&self, c: u32) -> bool {
        if c < 256 {
            return self.low[c as usize / 64] >> (c % 64) & 1 == 1;
        }
        unicode::within(&self.ranges, c)
    }
}

// ---- parsing ----

#[derive(Debug, Clone)]
enum Node {
    Empty,
    /// A character; with the flag, already in its canonical case.
    Char(u32, bool),
    Set(Rc<Set>, Chars),
    Seq(Vec<Node>),
    Alt(Vec<Node>),
    Group(Box<Node>, usize),
    Repeat {
        node: Box<Node>,
        min: u32,
        max: u32,
        greedy: bool,
        /// Groups inside, which each round begins without.
        groups: (usize, usize),
    },
    BackRef(Vec<usize>, bool),
    Look {
        node: Box<Node>,
        negative: bool,
        behind: bool,
    },
    LineStart(bool),
    LineEnd(bool),
    /// `\b`, `\B`; the flag says letters without regard to case.
    Word {
        negative: bool,
        folded: bool,
    },
}

struct Parser<'a> {
    s: Vec<u32>,
    pos: usize,
    flags: Flags,
    icase: bool,
    multi: bool,
    dot_all: bool,
    groups: usize,
    /// How many groups the whole expression has, and whether any is named.
    total: usize,
    any_named: bool,
    names: &'a mut Vec<(JsStr, Vec<usize>)>,
    /// `\k<name>` seen before all names are known.
    refs: Vec<JsStr>,
}

fn bad<T>(m: &str) -> Res<T> {
    Err(m.to_string())
}

const NO_CHAR: u32 = u32::MAX;

impl Parser<'_> {
    fn full(&self) -> bool {
        self.flags.full()
    }
    fn at(&self, ahead: usize) -> u32 {
        self.s.get(self.pos + ahead).copied().unwrap_or(NO_CHAR)
    }
    fn is(&self, c: char) -> bool {
        self.at(0) == c as u32
    }
    fn eat(&mut self, s: &str) -> bool {
        let n = s.chars().count();
        if s.chars().enumerate().all(|(i, c)| self.at(i) == c as u32) {
            self.pos += n;
            return true;
        }
        false
    }

    /// Count the groups before reading the expression.
    fn survey(&mut self) {
        let (mut i, mut in_class) = (0, false);
        while i < self.s.len() {
            match char::from_u32(self.s[i]).unwrap_or(' ') {
                '\\' => i += 1,
                '[' => in_class = true,
                ']' => in_class = false,
                '(' if !in_class => {
                    let g = |k: usize| self.s.get(i + k).copied().unwrap_or(0);
                    let named = g(1) == 63 && g(2) == 60 && g(3) != 61 && g(3) != 33;
                    if g(1) != 63 || named {
                        self.total += 1;
                    }
                    self.any_named |= named;
                }
                _ => {}
            }
            i += 1;
        }
    }

    /// Returns the names used in it.
    fn alternatives(&mut self) -> Res<(Node, Vec<JsStr>)> {
        if crate::stack::low() {
            return bad("Regular expression too large");
        }
        let mut all = Vec::new();
        let mut names: Vec<JsStr> = Vec::new();
        loop {
            let (n, own) = self.sequence()?;
            all.push(n);
            for x in own {
                if !names.contains(&x) {
                    names.push(x);
                }
            }
            if !self.eat("|") {
                break;
            }
        }
        let n = if all.len() == 1 {
            all.pop().unwrap_or(Node::Empty)
        } else {
            Node::Alt(all)
        };
        Ok((n, names))
    }

    fn sequence(&mut self) -> Res<(Node, Vec<JsStr>)> {
        let mut out = Vec::new();
        let mut names: Vec<JsStr> = Vec::new();
        while self.pos < self.s.len() && !self.is('|') && !self.is(')') {
            let before = self.groups;
            let (node, repeats, own) = self.term()?;
            for x in own {
                if names.contains(&x) {
                    return bad("Duplicate capture group name");
                }
                names.push(x);
            }
            out.push(self.quantified(node, repeats, before)?);
        }
        let n = match out.len() {
            0 => Node::Empty,
            1 => out.pop().unwrap_or(Node::Empty),
            _ => Node::Seq(out),
        };
        Ok((n, names))
    }

    fn quantified(&mut self, node: Node, repeats: bool, before: usize) -> Res<Node> {
        let (min, max) = match char::from_u32(self.at(0)) {
            Some('*') => (0, u32::MAX),
            Some('+') => (1, u32::MAX),
            Some('?') => (0, 1),
            Some('{') => match self.braces()? {
                Some(r) => r,
                None if self.full() => return bad("Incomplete quantifier"),
                None => return Ok(node),
            },
            _ => return Ok(node),
        };
        if !self.is('{') {
            self.pos += 1;
        } else {
            while !self.eat("}") {
                self.pos += 1;
            }
        }
        if !repeats {
            return bad("Nothing to repeat");
        }
        let greedy = !self.eat("?");
        if min > max {
            return bad("numbers out of order in {} quantifier");
        }
        Ok(Node::Repeat {
            node: Box::new(node),
            min,
            max,
            greedy,
            groups: (before + 1, self.groups + 1),
        })
    }

    /// The numbers of `{2,5}`, without going past it.
    fn braces(&mut self) -> Res<Option<(u32, u32)>> {
        let mut i = self.pos + 1;
        let number = |i: &mut usize| {
            let from = *i;
            let mut v = 0u64;
            while let Some(d) = self.s.get(*i).filter(|c| (48..58).contains(*c)) {
                v = (v * 10 + (d - 48) as u64).min(u32::MAX as u64);
                *i += 1;
            }
            (*i > from).then_some(v as u32)
        };
        let Some(min) = number(&mut i) else {
            return Ok(None);
        };
        let mut max = min;
        if self.s.get(i) == Some(&(',' as u32)) {
            i += 1;
            max = number(&mut i).unwrap_or(u32::MAX);
        }
        Ok((self.s.get(i) == Some(&('}' as u32))).then_some((min, max)))
    }

    /// One thing, whether it may be repeated, and the names in it.
    fn term(&mut self) -> Res<(Node, bool, Vec<JsStr>)> {
        let c = self.at(0);
        self.pos += 1;
        let plain = |n: Node| Ok((n, true, Vec::new()));
        match char::from_u32(c).unwrap_or(' ') {
            '^' => Ok((Node::LineStart(self.multi), false, Vec::new())),
            '$' => Ok((Node::LineEnd(self.multi), false, Vec::new())),
            '(' => self.group(),
            '.' => {
                let mut c = Chars::default();
                if !self.dot_all {
                    c = Chars::of(&[(10, 10), (13, 13), (0x2028, 0x2029)]);
                }
                plain(self.set(c.inverted()))
            }
            '[' => {
                let n = self.class()?;
                plain(n)
            }
            '\\' => {
                let at_edge = self.full() && matches!(self.at(0), 65 | 90 | 122);
                let n = self.escape()?;
                let repeats = !matches!(n, Node::Word { .. }) && !at_edge;
                Ok((n, repeats, Vec::new()))
            }
            '*' | '+' | '?' => bad("Nothing to repeat"),
            '{' if self.full() => bad("Nothing to repeat"),
            '{' => {
                self.pos -= 1;
                let is_quantifier = self.braces()?.is_some();
                self.pos += 1;
                if is_quantifier {
                    return bad("Nothing to repeat");
                }
                plain(self.char(c))
            }
            '}' | ']' if self.full() => bad("Lone quantifier brackets"),
            _ => plain(self.char(c)),
        }
    }

    fn char(&self, c: u32) -> Node {
        if self.icase {
            Node::Char(canon(c, self.full()), true)
        } else {
            Node::Char(c, false)
        }
    }

    /// Characters as a node; with strings, longer ones first.
    fn set(&self, mut c: Chars) -> Node {
        c.tidy();
        let strings = std::mem::take(&mut c.strings);
        if self.icase {
            c.close_case(self.full());
        }
        let set = Node::Set(Rc::new(Set::new(&c)), c.clone());
        if strings.is_empty() {
            return set;
        }
        let mut strings = strings;
        strings.sort_by_key(|s| std::cmp::Reverse(s.len()));
        let mut all: Vec<Node> = Vec::new();
        let mut placed = false;
        for s in strings {
            if s.is_empty() && !placed {
                all.push(set.clone());
                placed = true;
            }
            all.push(Node::Seq(s.iter().map(|c| self.char(*c)).collect()));
        }
        if !placed {
            all.push(set);
        }
        Node::Alt(all)
    }

    fn group(&mut self) -> Res<(Node, bool, Vec<JsStr>)> {
        let close = |p: &mut Self| {
            if p.eat(")") {
                Ok(())
            } else {
                bad("Unterminated group")
            }
        };
        if !self.eat("?") {
            self.groups += 1;
            let i = self.groups;
            let (n, names) = self.alternatives()?;
            close(self)?;
            return Ok((Node::Group(Box::new(n), i), true, names));
        }
        for (mark, negative, behind) in [
            ("<=", false, true),
            ("<!", true, true),
            ("=", false, false),
            ("!", true, false),
        ] {
            if self.eat(mark) {
                let (n, names) = self.alternatives()?;
                close(self)?;
                let node = Node::Look {
                    node: Box::new(n),
                    negative,
                    behind,
                };
                return Ok((node, !behind && !self.full(), names));
            }
        }
        if self.eat("<") {
            let name = self.group_name()?;
            self.groups += 1;
            let i = self.groups;
            match self.names.iter_mut().find(|n| n.0 == name) {
                Some(n) => n.1.push(i),
                None => self.names.push((name.clone(), vec![i])),
            }
            let (n, mut names) = self.alternatives()?;
            close(self)?;
            if names.contains(&name) {
                return bad("Duplicate capture group name");
            }
            names.push(name);
            return Ok((Node::Group(Box::new(n), i), true, names));
        }
        // `(?i-s:…)`
        let old = (self.icase, self.multi, self.dot_all);
        let mut seen = Vec::new();
        let mut on = true;
        while !self.eat(":") {
            let c = char::from_u32(self.at(0)).unwrap_or(' ');
            if c == '-' && on {
                on = false;
                self.pos += 1;
                if self.is(':') && seen.is_empty() {
                    return bad("Invalid group");
                }
                continue;
            }
            if seen.contains(&c) {
                return bad("Repeated regular expression flag");
            }
            match c {
                'i' => self.icase = on,
                'm' => self.multi = on,
                's' => self.dot_all = on,
                _ => return bad("Invalid group"),
            }
            seen.push(c);
            self.pos += 1;
        }
        let (n, names) = self.alternatives()?;
        close(self)?;
        (self.icase, self.multi, self.dot_all) = old;
        Ok((n, true, names))
    }

    fn group_name(&mut self) -> Res<JsStr> {
        let mut v: Vec<u16> = Vec::new();
        loop {
            let mut c = self.at(0);
            self.pos += 1;
            if c == '>' as u32 {
                break;
            }
            if c == '\\' as u32 {
                if !self.eat("u") {
                    return bad("Invalid Unicode escape");
                }
                c = match self.unicode_escape(true) {
                    Some(c) => c,
                    None => return bad("Invalid Unicode escape"),
                };
            } else if (0xD800..0xDC00).contains(&c) && (0xDC00..0xE000).contains(&self.at(0)) {
                c = crate::string::join_pair(c as u16, self.at(0) as u16);
                self.pos += 1;
            }
            let ok = if v.is_empty() {
                crate::lexer::id_start(c)
            } else {
                crate::lexer::id_part(c)
            };
            if c == NO_CHAR || !ok {
                return bad("Invalid capture group name");
            }
            crate::string::push_code_point(&mut v, c);
        }
        if v.is_empty() {
            return bad("Invalid capture group name");
        }
        Ok(JsStr::from_units(&v))
    }

    fn hex(&mut self, n: usize) -> Option<u32> {
        let mut v = 0;
        for i in 0..n {
            v = v * 16 + char::from_u32(self.at(i))?.to_digit(16)?;
        }
        self.pos += n;
        Some(v)
    }

    /// After `\u`. `full`: `{…}` and pairs count as one.
    fn unicode_escape(&mut self, full: bool) -> Option<u32> {
        if full && self.is('{') {
            let from = self.pos;
            self.pos += 1;
            let mut v = 0u32;
            let mut any = false;
            while !self.is('}') {
                let d = char::from_u32(self.at(0)).and_then(|c| c.to_digit(16));
                match d {
                    Some(d) if v * 16 + d <= LAST => v = v * 16 + d,
                    _ => {
                        self.pos = from;
                        return None;
                    }
                }
                any = true;
                self.pos += 1;
            }
            self.pos += 1;
            return any.then_some(v);
        }
        let a = self.hex(4)?;
        if full && (0xD800..0xDC00).contains(&a) && self.at(0) == 92 && self.at(1) == 117 {
            let at = self.pos;
            self.pos += 2;
            match self.hex(4) {
                Some(b) if (0xDC00..0xE000).contains(&b) => {
                    return Some(crate::string::join_pair(a as u16, b as u16))
                }
                _ => self.pos = at,
            }
        }
        Some(a)
    }

    /// `\d`, `\p{…}` and the like, after the backslash.
    fn class_escape(&mut self) -> Res<Option<Chars>> {
        let c = char::from_u32(self.at(0)).unwrap_or(' ');
        let mut set = match c {
            'd' | 'D' => digits(),
            's' | 'S' => spaces(),
            'w' | 'W' => {
                let mut w = words();
                if self.icase && self.full() {
                    w.close_case(true);
                }
                w
            }
            'p' | 'P' if self.full() => {
                self.pos += 1;
                if !self.eat("{") {
                    return bad("Invalid property name");
                }
                let mut name = String::new();
                while !self.eat("}") {
                    let Some(ch) = char::from_u32(self.at(0)) else {
                        return bad("Invalid property name");
                    };
                    name.push(ch);
                    self.pos += 1;
                }
                if let Some(r) = unicode::property(&name) {
                    let mut set = Chars::of(r);
                    if c == 'P' {
                        if self.flags.sets && self.icase {
                            set.close_case(true);
                        }
                        set = set.inverted();
                    }
                    return Ok(Some(set));
                }
                if let (true, 'p', Some(s)) = (self.flags.sets, c, unicode::string_property(&name))
                {
                    let mut set = Chars::default();
                    for x in s {
                        match x {
                            [one] => set.add(*one, *one),
                            _ => set.strings.push(x.to_vec()),
                        }
                    }
                    set.tidy();
                    return Ok(Some(set));
                }
                return bad("Invalid property name");
            }
            _ => return Ok(None),
        };
        self.pos += 1;
        if c.is_ascii_uppercase() {
            set = set.inverted();
        }
        Ok(Some(set))
    }

    /// An escape that is one character, in or outside a class.
    fn char_escape(&mut self, in_class: bool) -> Res<u32> {
        let full = self.full();
        let c = self.at(0);
        if c == NO_CHAR {
            return bad("\\ at end of pattern");
        }
        self.pos += 1;
        let ch = char::from_u32(c).unwrap_or(' ');
        Ok(match ch {
            't' => 9,
            'n' => 10,
            'v' => 11,
            'f' => 12,
            'r' => 13,
            'b' if in_class => 8,
            'c' => {
                let l = self.at(0);
                let letter = char::from_u32(l).is_some_and(|c| c.is_ascii_alphabetic());
                let also = in_class && !full && (l == 95 || (48..58).contains(&l));
                if letter || also {
                    self.pos += 1;
                    return Ok(l % 32);
                }
                if full {
                    return bad("Invalid unicode escape");
                }
                self.pos -= 1;
                92
            }
            '0' if !(48..58).contains(&self.at(0)) => 0,
            '0'..='7' if !full => {
                let mut v = c - 48;
                for _ in 0..2 {
                    let d = self.at(0).wrapping_sub(48);
                    if d < 8 && v * 8 + d < 256 {
                        v = v * 8 + d;
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                v
            }
            '0'..='9' if full => return bad("Invalid decimal escape"),
            'x' => match self.hex(2) {
                Some(v) => v,
                None if full => return bad("Invalid escape"),
                None => c,
            },
            'u' => match self.unicode_escape(full) {
                Some(v) => v,
                None if full => return bad("Invalid Unicode escape"),
                None => c,
            },
            '-' if in_class && full => c,
            _ if full => {
                if "^$\\.*+?()[]{}|/".contains(ch) {
                    c
                } else {
                    return bad("Invalid escape");
                }
            }
            'k' if self.any_named => return bad("Invalid named reference"),
            _ => c,
        })
    }

    fn escape(&mut self) -> Res<Node> {
        let c = char::from_u32(self.at(0)).unwrap_or(' ');
        if let 'b' | 'B' = c {
            self.pos += 1;
            return Ok(Node::Word {
                negative: c == 'B',
                folded: self.icase && self.full(),
            });
        }
        if self.full() && matches!(c, 'A' | 'z' | 'Z') {
            self.pos += 1;
            return Ok(match c {
                'A' => Node::LineStart(false),
                'z' => Node::LineEnd(false),
                _ => {
                    // The end, or the line end right before it.
                    let ch = |c| Node::Char(c, false);
                    let ends = Chars::of(&[(10, 10), (13, 13), (0x2028, 0x2029)]);
                    let ends = Node::Set(Rc::new(Set::new(&ends)), ends);
                    let one = Node::Alt(vec![Node::Seq(vec![ch(13), ch(10)]), ends, Node::Empty]);
                    Node::Look {
                        node: Box::new(Node::Seq(vec![one, Node::LineEnd(false)])),
                        negative: false,
                        behind: false,
                    }
                }
            });
        }
        if let Some(s) = self.class_escape()? {
            return Ok(self.set(s));
        }
        if c.is_ascii_digit() && c != '0' {
            let from = self.pos;
            let mut v = 0usize;
            while (48..58).contains(&self.at(0)) {
                v = (v * 10 + (self.at(0) - 48) as usize).min(1 << 30);
                self.pos += 1;
            }
            if v <= self.total {
                return Ok(Node::BackRef(vec![v], self.icase));
            }
            if self.full() {
                return bad("Invalid escape");
            }
            self.pos = from;
            if c >= '8' {
                self.pos += 1;
                return Ok(self.char(c as u32));
            }
        }
        if c == 'k' && (self.full() || self.any_named) {
            self.pos += 1;
            if !self.eat("<") {
                return bad("Invalid named reference");
            }
            let name = self.group_name()?;
            self.refs.push(name);
            // The groups are filled in once all are known.
            return Ok(Node::BackRef(
                vec![usize::MAX - self.refs.len()],
                self.icase,
            ));
        }
        let c = self.char_escape(false)?;
        Ok(self.char(c))
    }

    fn class(&mut self) -> Res<Node> {
        let negative = self.eat("^");
        let mut set = if self.flags.sets {
            self.set_contents()?
        } else {
            self.old_class()?
        };
        set.tidy();
        if negative {
            if !set.strings.is_empty() {
                return bad("Negated character class may contain strings");
            }
            if self.icase {
                set.close_case(self.full());
            }
            return Ok(Node::Set(
                Rc::new(Set::new(&set.inverted())),
                set.inverted(),
            ));
        }
        Ok(self.set(set))
    }

    fn old_class(&mut self) -> Res<Chars> {
        let mut out = Chars::default();
        loop {
            if self.pos >= self.s.len() {
                return bad("Unterminated character class");
            }
            if self.eat("]") {
                return Ok(out);
            }
            let a = self.class_atom()?;
            if self.is('-') && self.at(1) != ']' as u32 && self.at(1) != NO_CHAR {
                self.pos += 1;
                let b = self.class_atom()?;
                match (a, b) {
                    (Ok(a), Ok(b)) => {
                        if a > b {
                            return bad("Range out of order in character class");
                        }
                        out.add(a, b);
                    }
                    (a, b) => {
                        if self.full() {
                            return bad("Invalid character class");
                        }
                        out.add(45, 45);
                        for x in [a, b] {
                            match x {
                                Ok(c) => out.add(c, c),
                                Err(s) => out.join(&s),
                            }
                        }
                    }
                }
                continue;
            }
            match a {
                Ok(c) => out.add(c, c),
                Err(s) => out.join(&s),
            }
        }
    }

    fn class_atom(&mut self) -> Res<Result<u32, Chars>> {
        if self.eat("\\") {
            if let Some(s) = self.class_escape()? {
                return Ok(Err(s));
            }
            return Ok(Ok(self.char_escape(true)?));
        }
        let c = self.at(0);
        if c == NO_CHAR {
            return bad("Unterminated character class");
        }
        self.pos += 1;
        Ok(Ok(c))
    }

    // Classes with the `v` flag.

    fn set_contents(&mut self) -> Res<Chars> {
        if crate::stack::low() {
            return bad("Regular expression too large");
        }
        let mut out = Chars::default();
        let mut first = true;
        let mut op = ' ';
        loop {
            if self.eat("]") {
                out.tidy();
                return Ok(out);
            }
            if self.pos >= self.s.len() {
                return bad("Unterminated character class");
            }
            if !first {
                let next = if self.eat("&&") {
                    '&'
                } else if self.eat("--") {
                    '-'
                } else {
                    'u'
                };
                if op != ' ' && op != next {
                    return bad("Invalid set operation in character class");
                }
                if next == '&' && self.is('&') {
                    return bad("Invalid character in character class");
                }
                op = next;
            }
            let mut item = match self.set_operand()? {
                Err(s) => s,
                Ok(a) => {
                    let mut s = Chars::of(&[(a, a)]);
                    if self.is('-') && self.at(1) != '-' as u32 {
                        if op != 'u' && !first {
                            return bad("Invalid set operation in character class");
                        }
                        self.pos += 1;
                        let Ok(b) = self.set_operand()? else {
                            return bad("Invalid character class");
                        };
                        if a > b {
                            return bad("Range out of order in character class");
                        }
                        s = Chars::of(&[(a, b)]);
                        op = 'u';
                    }
                    s
                }
            };
            item.tidy();
            if self.icase {
                let strings = std::mem::take(&mut item.strings);
                item.close_case(true);
                let folded = strings.iter();
                item.strings = folded
                    .map(|s| s.iter().map(|c| unicode::fold(*c)).collect())
                    .collect();
                item.tidy();
            }
            match op {
                '&' => out = out.both(&item),
                '-' => out = out.without(&item),
                _ => {
                    out.join(&item);
                    out.tidy();
                }
            }
            first = false;
        }
    }

    fn set_operand(&mut self) -> Res<Result<u32, Chars>> {
        if self.eat("[") {
            let negative = self.eat("^");
            let s = self.set_contents()?;
            if negative {
                if !s.strings.is_empty() {
                    return bad("Negated character class may contain strings");
                }
                return Ok(Err(s.inverted()));
            }
            return Ok(Err(s));
        }
        if self.eat("\\q{") {
            let mut out = Chars::default();
            let mut word = Vec::new();
            loop {
                let end = self.eat("}");
                if end || self.eat("|") {
                    match word.as_slice() {
                        [one] => out.add(*one, *one),
                        _ => out.strings.push(word.clone()),
                    }
                    word.clear();
                    if end {
                        out.tidy();
                        return Ok(Err(out));
                    }
                    continue;
                }
                word.push(self.set_char()?);
            }
        }
        if self.is('\\') {
            self.pos += 1;
            if let Some(s) = self.class_escape()? {
                return Ok(Err(s));
            }
            self.pos -= 1;
        }
        Ok(Ok(self.set_char()?))
    }

    fn set_char(&mut self) -> Res<u32> {
        if self.eat("\\") {
            let c = char::from_u32(self.at(0)).unwrap_or(' ');
            if "&-!#%,:;<=>@`~".contains(c) {
                self.pos += 1;
                return Ok(c as u32);
            }
            return self.char_escape(true);
        }
        let c = self.at(0);
        let ch = char::from_u32(c).unwrap_or(' ');
        if c == NO_CHAR {
            return bad("Unterminated character class");
        }
        if "()[]{}/-|".contains(ch) {
            return bad("Invalid character in character class");
        }
        if c == self.at(1) && "&!#$%*+,.:;<=>?@^`~".contains(ch) {
            return bad("Invalid set operation in character class");
        }
        self.pos += 1;
        Ok(c)
    }
}

// ---- compiling ----

#[derive(Debug, Clone)]
enum One {
    Char(u32),
    /// Compare without regard to case.
    Folded(u32),
    Set(Rc<Set>),
}

#[derive(Debug, Clone)]
enum Op {
    /// One character; the flag says to go backward.
    One(One, bool),
    /// As many of one kind of character as there are.
    Run {
        one: One,
        min: u32,
        max: u32,
        greedy: bool,
        back: bool,
    },
    Save(usize),
    /// Forget the groups from the first up to the second.
    Clear(usize, usize),
    /// Try the first place, later perhaps the second.
    Split(usize, usize),
    Jump(usize),
    SetReg(usize),
    /// The head of a counted loop: register, least, most, greedy, way out.
    Loop(usize, u32, u32, bool, usize),
    /// Its end: register, least, head.
    Again(usize, u32, usize),
    BackRef(Vec<usize>, bool, bool),
    /// What is ahead or behind; the body follows, then `LookEnd`.
    Look {
        negative: bool,
        end: usize,
    },
    LookEnd,
    LineStart(bool),
    LineEnd(bool),
    Word(bool, bool),
    Match,
}

/// A regular expression ready to use.
#[derive(Debug)]
pub struct Program {
    ops: Vec<Op>,
    pub flags: Flags,
    pub groups: usize,
    pub names: Vec<(JsStr, Vec<usize>)>,
    regs: usize,
    /// What a match can begin with, if that says anything.
    first: Option<Set>,
    /// It can only match at the start.
    anchored: bool,
}

struct Compiler {
    ops: Vec<Op>,
    regs: usize,
}

impl Compiler {
    fn node(&mut self, n: &Node, back: bool) {
        match n {
            Node::Empty => {}
            Node::Char(..) | Node::Set(..) => {
                let one = single(n).expect("one character");
                self.ops.push(Op::One(one, back));
            }
            Node::Seq(all) => {
                if back {
                    all.iter().rev().for_each(|n| self.node(n, back));
                } else {
                    all.iter().for_each(|n| self.node(n, back));
                }
            }
            Node::Alt(all) => {
                let mut ends = Vec::new();
                for (i, n) in all.iter().enumerate() {
                    if i + 1 == all.len() {
                        self.node(n, back);
                        break;
                    }
                    let split = self.ops.len();
                    self.ops.push(Op::Match);
                    self.node(n, back);
                    ends.push(self.ops.len());
                    self.ops.push(Op::Match);
                    self.ops[split] = Op::Split(split + 1, self.ops.len());
                }
                let end = self.ops.len();
                ends.into_iter().for_each(|e| self.ops[e] = Op::Jump(end));
            }
            Node::Group(n, i) => {
                self.ops.push(Op::Save(i * 2 + back as usize));
                self.node(n, back);
                self.ops.push(Op::Save(i * 2 + !back as usize));
            }
            Node::Repeat {
                node,
                min,
                max,
                greedy,
                groups,
            } => {
                let (min, max, greedy) = (*min, *max, *greedy);
                if max == 0 {
                    return;
                }
                if let Some(one) = single(node) {
                    self.ops.push(Op::Run {
                        one,
                        min,
                        max,
                        greedy,
                        back,
                    });
                    return;
                }
                let r = self.regs;
                self.regs += 2;
                self.ops.push(Op::SetReg(r));
                let head = self.ops.len();
                self.ops.push(Op::Match);
                if groups.0 < groups.1 {
                    self.ops.push(Op::Clear(groups.0, groups.1));
                }
                self.node(node, back);
                self.ops.push(Op::Again(r, min, head));
                self.ops[head] = Op::Loop(r, min, max, greedy, self.ops.len());
            }
            Node::BackRef(g, i) => self.ops.push(Op::BackRef(g.clone(), *i, back)),
            Node::Look {
                node,
                negative,
                behind,
            } => {
                let at = self.ops.len();
                self.ops.push(Op::Match);
                self.node(node, *behind);
                self.ops.push(Op::LookEnd);
                let (negative, end) = (*negative, self.ops.len());
                self.ops[at] = Op::Look { negative, end };
            }
            Node::LineStart(m) => self.ops.push(Op::LineStart(*m)),
            Node::LineEnd(m) => self.ops.push(Op::LineEnd(*m)),
            Node::Word { negative, folded } => self.ops.push(Op::Word(*negative, *folded)),
        }
    }
}

fn single(n: &Node) -> Option<One> {
    match n {
        Node::Char(c, false) => Some(One::Char(*c)),
        Node::Char(c, true) => Some(One::Folded(*c)),
        Node::Set(s, _) => Some(One::Set(s.clone())),
        _ => None,
    }
}

/// Characters a match can begin with; `None` if it might be empty or that
/// is hard to say. The flag says whether `n` can match nothing.
fn beginnings(n: &Node, full: bool, out: &mut Chars) -> Option<bool> {
    match n {
        Node::Char(c, folded) => {
            let mut s = Chars::of(&[(*c, *c)]);
            if *folded {
                s.close_case(full);
            }
            out.join(&s);
            Some(false)
        }
        Node::Set(_, c) => {
            out.join(c);
            Some(false)
        }
        Node::Seq(all) => {
            for n in all {
                if !beginnings(n, full, out)? {
                    return Some(false);
                }
            }
            Some(true)
        }
        Node::Alt(all) => {
            let mut empty = false;
            for n in all {
                empty |= beginnings(n, full, out)?;
            }
            Some(empty)
        }
        Node::Group(n, _) => beginnings(n, full, out),
        Node::Repeat { node, min, .. } => Some(beginnings(node, full, out)? || *min == 0),
        Node::Look { .. } | Node::Word { .. } | Node::LineStart(_) => Some(true),
        Node::Empty | Node::LineEnd(_) | Node::BackRef(..) => None,
    }
}

fn starts_anchored(n: &Node) -> bool {
    match n {
        Node::LineStart(false) => true,
        Node::Seq(all) => all.first().is_some_and(starts_anchored),
        Node::Alt(all) => all.iter().all(starts_anchored),
        Node::Group(n, _) => starts_anchored(n),
        _ => false,
    }
}

fn fill_refs(n: &mut Node, refs: &[Vec<usize>]) {
    match n {
        Node::BackRef(g, _) => {
            if let Some(i) = g.first().filter(|i| **i > usize::MAX / 2) {
                *g = refs[usize::MAX - i - 1].clone();
            }
        }
        Node::Seq(all) | Node::Alt(all) => all.iter_mut().for_each(|n| fill_refs(n, refs)),
        Node::Group(n, _) => fill_refs(n, refs),
        Node::Repeat { node, .. } | Node::Look { node, .. } => fill_refs(node, refs),
        _ => {}
    }
}

fn parse(body: &JsStr, flags: Flags, names: &mut Vec<(JsStr, Vec<usize>)>) -> Res<(Node, usize)> {
    let units = body.units();
    let s = if flags.full() {
        let mut v = Vec::with_capacity(units.len());
        let mut i = 0;
        while i < units.len() {
            let (c, n) = body.code_point_at(i);
            v.push(c);
            i += n;
        }
        v
    } else {
        units.iter().map(|c| *c as u32).collect()
    };
    let mut p = Parser {
        s,
        pos: 0,
        flags,
        icase: flags.ignore_case,
        multi: flags.multiline,
        dot_all: flags.dot_all,
        groups: 0,
        total: 0,
        any_named: false,
        names,
        refs: Vec::new(),
    };
    p.survey();
    let (mut n, _) = p.alternatives()?;
    if p.pos < p.s.len() {
        return bad("Unmatched ')'");
    }
    if p.groups > 30_000 {
        return bad("Too many captures");
    }
    let mut refs = Vec::new();
    for r in &p.refs {
        match p.names.iter().find(|n| n.0 == *r) {
            Some(n) => refs.push(n.1.clone()),
            None => return bad("Invalid named capture referenced"),
        }
    }
    if !refs.is_empty() {
        fill_refs(&mut n, &refs);
    }
    Ok((n, p.groups))
}

/// Whether the expression is a valid one.
pub fn check(body: &JsStr, flags: &JsStr) -> Res<()> {
    let f = Flags::parse(flags)?;
    parse(body, f, &mut Vec::new()).map(|_| ())
}

pub fn compile(body: &JsStr, flags: &JsStr) -> Res<Program> {
    let flags = Flags::parse(flags)?;
    let mut names = Vec::new();
    let (node, groups) = parse(body, flags, &mut names)?;
    let mut c = Compiler {
        ops: Vec::new(),
        regs: 0,
    };
    c.node(&node, false);
    c.ops.push(Op::Match);
    let mut chars = Chars::default();
    let first = match beginnings(&node, flags.full(), &mut chars) {
        Some(false) => {
            chars.tidy();
            // Half of a pair can begin a longer character.
            if flags.full() && chars.ranges.iter().any(|r| r.1 > 0xFFFF) {
                chars.add(0xD800, 0xDFFF);
                chars.tidy();
            }
            Some(Set::new(&chars))
        }
        _ => None,
    };
    Ok(Program {
        ops: c.ops,
        flags,
        groups: groups + 1,
        names,
        regs: c.regs,
        first,
        anchored: starts_anchored(&node),
    })
}

// ---- matching ----

trait Text {
    fn len(&self) -> usize;
    fn at(&self, i: usize) -> u32;
}
impl Text for &[u8] {
    fn len(&self) -> usize {
        (**self).len()
    }
    #[inline(always)]
    fn at(&self, i: usize) -> u32 {
        self[i] as u32
    }
}
impl Text for &[u16] {
    fn len(&self) -> usize {
        (**self).len()
    }
    #[inline(always)]
    fn at(&self, i: usize) -> u32 {
        self[i] as u32
    }
}

/// A choice to come back to, or a value to put back on the way there.
enum Back {
    Go(usize, usize),
    Slot(usize, usize),
    Reg(usize, usize),
    /// A run may give characters back, down to a place: then go on at `pc`.
    Shrink {
        pc: usize,
        pos: usize,
        least: usize,
    },
    /// A lazy run may take one more.
    Grow {
        pc: usize,
        pos: usize,
        left: u32,
    },
}

const NONE: usize = usize::MAX;
/// Most choices to remember at a time.
const MAX_BACK: usize = 20_000_000;

/// The search was stopped, by the host or because it needs too much memory.
#[derive(Debug, PartialEq)]
pub struct Stopped;

/// Where each group begins and ends, the whole match first.
pub type Captures = Vec<Option<(usize, usize)>>;

struct Matcher<'a, T: Text> {
    p: &'a Program,
    text: T,
    full: bool,
    slots: Vec<usize>,
    regs: Vec<usize>,
    back: Vec<Back>,
    steps: u32,
    go_on: &'a mut dyn FnMut() -> bool,
}

impl<T: Text> Matcher<'_, T> {
    /// The character after (or before) `pos`, and the place beyond it.
    #[inline(always)]
    fn read(&self, pos: usize, back: bool) -> Option<(u32, usize)> {
        if back {
            if pos == 0 {
                return None;
            }
            let c = self.text.at(pos - 1);
            if self.full && (0xDC00..0xE000).contains(&c) && pos > 1 {
                let h = self.text.at(pos - 2);
                if (0xD800..0xDC00).contains(&h) {
                    return Some((crate::string::join_pair(h as u16, c as u16), pos - 2));
                }
            }
            return Some((c, pos - 1));
        }
        if pos >= self.text.len() {
            return None;
        }
        let c = self.text.at(pos);
        if self.full && (0xD800..0xDC00).contains(&c) && pos + 1 < self.text.len() {
            let l = self.text.at(pos + 1);
            if (0xDC00..0xE000).contains(&l) {
                return Some((crate::string::join_pair(c as u16, l as u16), pos + 2));
            }
        }
        Some((c, pos + 1))
    }

    #[inline(always)]
    fn fits(&self, one: &One, c: u32) -> bool {
        match one {
            One::Char(x) => *x == c,
            One::Folded(x) => *x == c || *x == canon(c, self.full),
            One::Set(s) => s.has(c),
        }
    }

    fn is_word(&self, pos: usize, folded: bool) -> bool {
        // `pos` is of the character itself.
        let c = self.text.at(pos);
        match c {
            0..=127 => (c as u8).is_ascii_alphanumeric() || c == 95,
            0x17F | 0x212A => folded,
            _ => false,
        }
    }

    fn put(&mut self, slot: usize, v: usize) {
        let old = std::mem::replace(&mut self.slots[slot], v);
        if old != v {
            self.back.push(Back::Slot(slot, old));
        }
    }

    fn put_reg(&mut self, r: usize, v: usize) {
        let old = std::mem::replace(&mut self.regs[r], v);
        self.back.push(Back::Reg(r, old));
    }

    /// Undo everything since `base`.
    fn rewind(&mut self, base: usize) {
        while self.back.len() > base {
            match self.back.pop() {
                Some(Back::Slot(s, v)) => self.slots[s] = v,
                Some(Back::Reg(r, v)) => self.regs[r] = v,
                _ => {}
            }
        }
    }

    /// Match from an instruction on; the place where it ended.
    fn run(&mut self, start: usize, from: usize) -> Result<Option<usize>, Stopped> {
        let base = self.back.len();
        let (mut pc, mut pos) = (start, from);
        let p = self.p;
        loop {
            self.steps += 1;
            if self.steps & 0x3FFF == 0 && (!(self.go_on)() || self.back.len() > MAX_BACK) {
                return Err(Stopped);
            }
            let ok = match &p.ops[pc] {
                Op::One(one, back) => match self.read(pos, *back) {
                    Some((c, next)) if self.fits(one, c) => {
                        pos = next;
                        pc += 1;
                        true
                    }
                    _ => false,
                },
                Op::Run {
                    one,
                    min,
                    max,
                    greedy,
                    back,
                } => {
                    let mut n = 0;
                    let mut least = pos;
                    let goal = if *greedy { *max } else { *min };
                    while n < goal {
                        match self.read(pos, *back) {
                            Some((c, next)) if self.fits(one, c) => pos = next,
                            _ => break,
                        }
                        n += 1;
                        if n == *min {
                            least = pos;
                        }
                    }
                    self.steps = self.steps.wrapping_add(n >> 6);
                    if n < *min {
                        false
                    } else {
                        if *greedy && pos != least {
                            self.back.push(Back::Shrink { pc, pos, least });
                        } else if !*greedy && max > min {
                            let left = max - min;
                            self.back.push(Back::Grow { pc, pos, left });
                        }
                        pc += 1;
                        true
                    }
                }
                Op::Save(s) => {
                    self.put(*s, pos);
                    pc += 1;
                    true
                }
                Op::Clear(a, b) => {
                    for s in a * 2..b * 2 {
                        self.put(s, NONE);
                    }
                    pc += 1;
                    true
                }
                Op::Split(a, b) => {
                    self.back.push(Back::Go(*b, pos));
                    pc = *a;
                    true
                }
                Op::Jump(t) => {
                    pc = *t;
                    true
                }
                Op::SetReg(r) => {
                    self.put_reg(*r, 0);
                    pc += 1;
                    true
                }
                Op::Loop(r, min, max, greedy, out) => {
                    let n = self.regs[*r];
                    if n < *min as usize {
                        self.put_reg(r + 1, pos);
                        pc += 1;
                    } else if n >= *max as usize {
                        pc = *out;
                    } else if *greedy {
                        self.back.push(Back::Go(*out, pos));
                        self.put_reg(r + 1, pos);
                        pc += 1;
                    } else {
                        // Later: one more round, by way of the head with a
                        // mark that this has been decided.
                        self.back.push(Back::Go(pc | MORE, pos));
                        pc = *out;
                    }
                    true
                }
                Op::Again(r, min, head) => {
                    let n = self.regs[*r];
                    if pos == self.regs[r + 1] && n >= *min as usize {
                        false
                    } else {
                        self.put_reg(*r, n + 1);
                        pc = *head;
                        true
                    }
                }
                Op::BackRef(groups, folded, back) => {
                    let set = groups
                        .iter()
                        .find(|g| self.slots[**g * 2] != NONE && self.slots[**g * 2 + 1] != NONE);
                    match set {
                        None => {
                            pc += 1;
                            true
                        }
                        Some(g) => {
                            let (a, b) = (self.slots[g * 2], self.slots[g * 2 + 1]);
                            match self.same(a, b, pos, *folded, *back) {
                                Some(next) => {
                                    pos = next;
                                    pc += 1;
                                    true
                                }
                                None => false,
                            }
                        }
                    }
                }
                Op::Look { negative, end } => {
                    let mark = self.back.len();
                    let found = self.run(pc + 1, pos)?.is_some();
                    if *negative {
                        self.rewind(mark);
                    } else if found {
                        // Its choices are settled; what it changed can still
                        // be undone.
                        let mut keep = mark;
                        for i in mark..self.back.len() {
                            if matches!(self.back[i], Back::Slot(..) | Back::Reg(..)) {
                                self.back.swap(i, keep);
                                keep += 1;
                            }
                        }
                        self.back.truncate(keep);
                    }
                    pc = *end;
                    found != *negative
                }
                Op::LineStart(multi) => {
                    pc += 1;
                    pos == 0 || (*multi && is_line_end(self.text.at(pos - 1)))
                }
                Op::LineEnd(multi) => {
                    pc += 1;
                    pos == self.text.len() || (*multi && is_line_end(self.text.at(pos)))
                }
                Op::Word(negative, folded) => {
                    pc += 1;
                    let a = pos > 0 && self.is_word(pos - 1, *folded);
                    let b = pos < self.text.len() && self.is_word(pos, *folded);
                    (a != b) != *negative
                }
                Op::Match | Op::LookEnd => return Ok(Some(pos)),
            };
            if ok {
                continue;
            }
            // Go back to the last choice.
            loop {
                if self.back.len() == base {
                    return Ok(None);
                }
                match self.back.pop() {
                    None => return Ok(None),
                    Some(Back::Slot(s, v)) => self.slots[s] = v,
                    Some(Back::Reg(r, v)) => self.regs[r] = v,
                    Some(Back::Go(to, at)) => {
                        pos = at;
                        pc = to & !MORE;
                        if to & MORE != 0 {
                            if let Op::Loop(r, ..) = &p.ops[pc] {
                                self.put_reg(r + 1, pos);
                            }
                            pc += 1;
                        }
                        break;
                    }
                    Some(Back::Shrink {
                        pc: at,
                        pos: end,
                        least,
                    }) => {
                        let Op::Run { back, .. } = &p.ops[at] else {
                            unreachable!()
                        };
                        let to = match self.read(end, !back) {
                            Some((_, to)) => to,
                            None => least,
                        };
                        // Never step over the place it must keep.
                        let past = if *back { to > least } else { to < least };
                        pos = if past { least } else { to };
                        if pos != least {
                            self.back.push(Back::Shrink { pc: at, pos, least });
                        }
                        pc = at + 1;
                        break;
                    }
                    Some(Back::Grow {
                        pc: at,
                        pos: end,
                        left,
                    }) => {
                        let Op::Run { one, back, .. } = &p.ops[at] else {
                            unreachable!()
                        };
                        match self.read(end, *back) {
                            Some((c, next)) if self.fits(one, c) => {
                                pos = next;
                                if left > 1 {
                                    let left = left - 1;
                                    self.back.push(Back::Grow { pc: at, pos, left });
                                }
                                pc = at + 1;
                                break;
                            }
                            _ => {}
                        }
                    }
                }
                self.steps = self.steps.wrapping_add(1);
            }
        }
    }

    /// Whether the text from `a` to `b` is also at `pos`.
    fn same(&self, a: usize, b: usize, pos: usize, folded: bool, back: bool) -> Option<usize> {
        let n = b - a;
        let start = if back { pos.checked_sub(n)? } else { pos };
        if start + n > self.text.len() {
            return None;
        }
        if !folded {
            let eq = (0..n).all(|i| self.text.at(a + i) == self.text.at(start + i));
            return eq.then_some(if back { start } else { start + n });
        }
        let (mut i, mut j) = (a, start);
        while i < b {
            let (x, i2) = self.read(i, false)?;
            let (y, j2) = self.read(j, false)?;
            if canon(x, self.full) != canon(y, self.full) {
                return None;
            }
            (i, j) = (i2, j2);
        }
        Some(if back { start } else { j })
    }

    fn search(&mut self, from: usize) -> Result<Option<Captures>, Stopped> {
        let mut at = from;
        let pair = |t: &T, at: usize| {
            at > 0
                && at < t.len()
                && (0xDC00..0xE000).contains(&t.at(at))
                && (0xD800..0xDC00).contains(&t.at(at - 1))
        };
        if self.full && pair(&self.text, at) {
            // Never in the middle of a character.
            at -= 1;
        }
        loop {
            if at > self.text.len() {
                return Ok(None);
            }
            if let (Some(first), false) = (&self.p.first, self.p.flags.sticky) {
                let mut skipped = 0;
                while at < self.text.len() && !first.has(self.text.at(at)) {
                    at += 1;
                    if self.full && pair(&self.text, at) {
                        at += 1;
                    }
                    skipped += 1;
                }
                self.steps = self.steps.wrapping_add(skipped >> 6);
                if at >= self.text.len() {
                    return Ok(None);
                }
            }
            self.slots.fill(NONE);
            self.back.clear();
            if let Some(end) = self.run(0, at)? {
                self.slots[0] = at;
                self.slots[1] = end;
                let pairs = self.slots.chunks(2);
                let all = pairs.map(|p| (p[0] != NONE && p[1] != NONE).then_some((p[0], p[1])));
                return Ok(Some(all.collect()));
            }
            if self.p.flags.sticky || (self.p.anchored && !self.p.flags.multiline) {
                return Ok(None);
            }
            at = match self.read(at, false) {
                Some((_, next)) => next,
                None => return Ok(None),
            };
        }
    }
}

/// Marks a loop's head as "one more round" in the list of choices.
const MORE: usize = 1 << 40;

fn is_line_end(c: u32) -> bool {
    crate::lexer::is_line_end(c)
}

impl Program {
    /// Find a match at or after `from` (only there with the `y` flag).
    /// `go_on` is asked now and then.
    pub fn exec(
        &self,
        text: &JsStr,
        from: usize,
        go_on: &mut dyn FnMut() -> bool,
    ) -> Result<Option<Captures>, Stopped> {
        fn go<T: Text>(
            p: &Program,
            text: T,
            from: usize,
            go_on: &mut dyn FnMut() -> bool,
        ) -> Result<Option<Captures>, Stopped> {
            let mut m = Matcher {
                p,
                text,
                full: p.flags.full(),
                slots: vec![NONE; p.groups * 2],
                regs: vec![0; p.regs],
                back: Vec::new(),
                steps: 0,
                go_on,
            };
            m.search(from)
        }
        match text.flat() {
            Flat::L(b) => go(self, &**b, from, go_on),
            Flat::W(b) => go(self, &**b, from, go_on),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(re: &str, flags: &str, s: &str) -> Option<Vec<Option<String>>> {
        let p = compile(&re.into(), &flags.into()).unwrap();
        let t = JsStr::from(s);
        let c = p.exec(&t, 0, &mut || true).unwrap()?;
        let text = |r: (usize, usize)| t.slice(r.0, r.1).to_rust();
        Some(c.into_iter().map(|r| r.map(text)).collect())
    }

    fn first(re: &str, flags: &str, s: &str) -> Option<String> {
        find(re, flags, s).and_then(|v| v[0].clone())
    }

    #[test]
    fn everyday_expressions() {
        assert_eq!(first(r"\d+(?=px)", "", "a 12em 34px"), Some("34".into()));
        assert_eq!(
            first(r"(?<=\$)\d+(\.\d*)?", "", "cost $10.50"),
            Some("10.50".into())
        );
        assert_eq!(first(r"(a+)+b", "", "aaaab"), Some("aaaab".into()));
        assert_eq!(first(r"[^>]*?>", "", "div a=1>x>"), Some("div a=1>".into()));
        assert_eq!(first(r"^b", "m", "a\nb"), Some("b".into()));
        assert_eq!(first("straße", "i", "STRAßE"), Some("STRAßE".into()));
        assert_eq!(
            first(r"(?:ab|a)(?:c|bcd)(d*)", "", "abcd"),
            Some("abcd".into())
        );
        assert_eq!(first(r"\p{Lu}+", "u", "abcDÉF"), Some("DÉF".into()));
        assert_eq!(first(r"^.$", "u", "😀"), Some("😀".into()));
        assert_eq!(first(r"^.$", "", "😀"), None);
        assert_eq!(first(r"[\p{L}--[a-z]]", "v", "aB"), Some("B".into()));
        assert_eq!(first(r"^\p{RGI_Emoji}$", "v", "👨‍👩‍👧"), Some("👨‍👩‍👧".into()));
        let v = find(r"(z)((a+)?(b+)?(c))*", "", "zaacbbbcac").unwrap();
        let v: Vec<_> = v.iter().map(|x| x.as_deref()).collect();
        assert_eq!(
            v,
            [
                Some("zaacbbbcac"),
                Some("z"),
                Some("ac"),
                Some("a"),
                None,
                Some("c")
            ]
        );
        let v = find(r"(?<y>\d{4})-(?<m>\d\d)", "", "on 2026-12").unwrap();
        assert_eq!(v[2].as_deref(), Some("12"));
        assert_eq!(first(r"(?:a*)*", "", "b"), Some("".into()));
        assert_eq!(
            first(r"(\w+) \1", "i", "say Hey hey"),
            Some("Hey hey".into())
        );
        assert_eq!(first(r"(?<=(\d+)(\d+))$", "", "1053"), Some("".into()));
        assert_eq!(
            find(r"(?<=(\d+)(\d+))$", "", "1053").unwrap()[1].as_deref(),
            Some("1")
        );
        assert_eq!(first(r"x{2,3}?y", "", "xxxy"), Some("xxxy".into()));
        assert_eq!(first(r"(?i:a)b", "", "Ab AB"), Some("Ab".into()));
    }

    #[test]
    fn wrong_ones_are_refused() {
        for (r, f) in [
            ("(", ""),
            ("a**", ""),
            ("[b-a]", ""),
            (r"\u{110000}", "u"),
            ("a", "gg"),
            (r"(?<a>.)(?<a>.)", ""),
            (r"\k<x>", "u"),
            ("{1}", ""),
            (r"\p{Foo}", "u"),
            ("}", "u"),
        ] {
            assert!(check(&r.into(), &f.into()).is_err(), "{r}");
        }
        for r in [
            r"\c",
            "]",
            "{",
            "a{1",
            r"\8",
            "(?=a)*",
            r"[\d-x]",
            r"(?<a>.)|(?<a>.)",
        ] {
            assert!(check(&r.into(), &"".into()).is_ok(), "{r}");
        }
    }

    #[test]
    fn endless_ones_can_be_stopped() {
        let p = compile(&"(a*)*b".into(), &"".into()).unwrap();
        let mut asked = 0;
        let r = p.exec(&"a".repeat(40).into(), 0, &mut || {
            asked += 1;
            asked < 10
        });
        assert_eq!(r, Err(Stopped));
    }
}
