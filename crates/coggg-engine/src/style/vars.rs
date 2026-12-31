//! Values that are worked out per element before a declaration is parsed:
//! custom properties (`--x`) and `var()`, viewport units (`vw`, `vh`,
//! `vmin`, `vmax`) and the math functions `calc()`, `min()`, `max()` and
//! `clamp()`.
//!
//! These run on the declaration's text, so every property parser gets
//! them for free: `var(--gap)` becomes the custom property's value, `50vw`
//! becomes pixels, and `calc(2em + 4px)` becomes `36px`. A `calc()` that
//! mixes a percentage with lengths can't be finished before layout, so it
//! is left as `calc(P% + Npx)`, and `min()`, `max()` and `clamp()` with their
//! arguments worked out as far as possible. The length parser turns both into
//! a size that layout resolves against the containing block.

use crate::css::math::Math;
use std::collections::HashMap;
use std::sync::Arc;

/// Custom properties in effect on an element (inherited from its parent,
/// then its own declarations), values already substituted.
pub type CustomProps = Arc<Custom>;

/// Those of an element: its own, and on top of whose they are. Style sheets
/// of today set hundreds on the page and a few on each element, so a list of
/// all for each element would take most of the memory a page needs.
#[derive(Debug, Default)]
pub struct Custom {
    up: Option<CustomProps>,
    /// Without a value it isn't set, whatever is above.
    own: HashMap<String, Option<String>>,
    /// How many are above this one.
    depth: u8,
}

/// So many lists are looked through at most: then there is one with all.
const MOST_LISTS: u8 = 16;

impl Custom {
    fn on(up: &CustomProps) -> Custom {
        let empty = up.up.is_none() && up.own.is_empty();
        Custom {
            up: (!empty).then(|| up.clone()),
            own: HashMap::new(),
            depth: if empty { 0 } else { up.depth + 1 },
        }
    }

    pub fn get(&self, name: &str) -> Option<&String> {
        let mut at = self;
        loop {
            match (at.own.get(name), &at.up) {
                (Some(v), _) => return v.as_ref(),
                (None, Some(up)) => at = up,
                (None, None) => return None,
            }
        }
    }

    /// These with some more.
    pub fn with(self: &Arc<Self>, more: impl Iterator<Item = (String, String)>) -> CustomProps {
        let mut all = Custom::on(self);
        all.own.extend(more.map(|(k, v)| (k, Some(v))));
        all.done()
    }

    fn done(mut self) -> CustomProps {
        if self.depth >= MOST_LISTS {
            let all = self.all().into_iter();
            self.own = all
                .map(|(k, v)| (k.to_string(), Some(v.to_string())))
                .collect();
            (self.up, self.depth) = (None, 0);
        }
        Arc::new(self)
    }

    fn all(&self) -> HashMap<&str, &str> {
        let mut all = self.up.as_ref().map_or_else(HashMap::new, |u| u.all());
        for (k, v) in &self.own {
            match v {
                Some(v) => all.insert(k, v),
                None => all.remove(k.as_str()),
            };
        }
        all
    }
}

impl Custom {
    /// Whether the two are made the same way: the same of their own on the
    /// same lists, all the way up. Then they are equal without putting
    /// together all that each has, which takes hundreds of names on pages
    /// that set many: an element and the same element styled again are
    /// made the same way, on lists that are new but alike.
    fn alike(&self, o: &Custom) -> bool {
        if std::ptr::eq(self, o) {
            return true;
        }
        if self.depth != o.depth || self.own != o.own {
            return false;
        }
        match (&self.up, &o.up) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a.alike(b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }
}

impl PartialEq for Custom {
    fn eq(&self, o: &Custom) -> bool {
        self.alike(o) || self.all() == o.all()
    }
}

/// Units that `parse_length` leaves to us.
fn other_units(value: &str) -> bool {
    ["lh", "ic", "cap", "rch", "rex", "q"].iter().any(|u| {
        value.match_indices(u).any(|(i, _)| {
            let b = value.as_bytes();
            let before = i.checked_sub(1).map(|i| b[i]);
            let after = b.get(i + u.len());
            before.is_some_and(|c| c.is_ascii_digit() || c == b'.')
                && !after.is_some_and(|c| c.is_ascii_alphanumeric())
        })
    })
}

/// Whether a value depends on the size of a container.
pub fn uses_containers(value: &str) -> bool {
    let b = value.as_bytes();
    b.windows(3).any(|w| {
        w[..2].eq_ignore_ascii_case(b"cq") && matches!(w[2] | 32, b'w' | b'i' | b'h' | b'b' | b'm')
    })
}

/// Whether there is a `var()` in a value.
pub fn has_var(value: &str) -> bool {
    value.as_bytes().windows(4).any(|w| w == b"var(")
}

/// Whether a value depends on the size of the window.
pub fn uses_viewport(value: &str) -> bool {
    let b = value.as_bytes();
    // vw, vh, vmin and vmax, also as svh, lvh and dvh.
    b.windows(2).enumerate().any(|(i, w)| {
        matches!(w, b"vw" | b"vh" | b"VW" | b"VH")
            || (matches!(w, b"vi" | b"vb") && i > 0 && {
                // Not in `visible`.
                let before = b[i - 1];
                let digit = before.is_ascii_digit() || matches!(before, b's' | b'l' | b'd' | b'.');
                digit && !b.get(i + 2).is_some_and(|c| c.is_ascii_alphanumeric())
            })
            || (matches!(w, b"vm") && matches!(b.get(i + 2), Some(b'i' | b'a')))
    })
}

/// Index of the `)` closing the `(` just before `start`.
fn closing(s: &str, start: usize) -> Option<usize> {
    let mut depth = 1;
    for (i, c) in s[start..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(start + i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Split at top-level commas.
fn split_args(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut last = 0;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&s[last..i]);
                last = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[last..]);
    out
}

/// Replace every `var(--name[, fallback])` in `value`. `None` when a
/// variable is missing and has no fallback (the declaration is then
/// "invalid at computed-value time").
pub fn substitute(value: &str, vars: &Custom) -> Option<String> {
    substitute_depth(value, vars, 0)
}

/// Longest value `var()` may lead to: variables made of variables can double
/// at each step.
const MAX_VALUE: usize = 200_000;

fn substitute_depth(value: &str, vars: &Custom, depth: usize) -> Option<String> {
    if depth > 16 {
        return None;
    }
    let lower = value.to_ascii_lowercase();
    let mut out = String::new();
    let mut at = 0;
    while let Some(pos) = lower[at..].find("var(").map(|p| at + p) {
        let inner_start = pos + 4;
        let end = closing(value, inner_start)?;
        let inner = &value[inner_start..end];
        let args = split_args(inner);
        let name = args[0].trim();
        out.push_str(&value[at..pos]);
        match vars.get(name) {
            Some(v) => out.push_str(&substitute_depth(v, vars, depth + 1)?),
            None if args.len() > 1 => {
                let fallback = inner[args[0].len() + 1..].trim();
                out.push_str(&substitute_depth(fallback, vars, depth + 1)?);
            }
            None => return None,
        }
        if out.len() > MAX_VALUE {
            return None;
        }
        at = end + 1;
    }
    out.push_str(&value[at..]);
    Some(out)
}

/// Names after `var(` in a value.
fn mentions(value: &str) -> Vec<&str> {
    let lower = value.to_ascii_lowercase();
    lower
        .match_indices("var(")
        .map(|(i, m)| {
            let rest = &value[i + m.len()..];
            rest[..rest.find([',', ')']).unwrap_or(rest.len())].trim()
        })
        .collect()
}

/// An element's custom properties: its parent's, and its own `declared`
/// ones, the one that wins last. They may use each other in any order;
/// those that go round in circles are not set.
pub fn resolve_custom(parent: &CustomProps, declared: &[(&str, &str)]) -> CustomProps {
    let mut map = Custom::on(parent);
    let mut waiting: HashMap<&str, &str> = HashMap::new();
    for (name, value) in declared {
        waiting.insert(name, value.trim());
    }
    waiting.retain(|name, value| {
        let word = |w: &str| value.eq_ignore_ascii_case(w);
        if word("inherit") || word("unset") {
            return false;
        }
        map.own.insert(name.to_string(), None);
        !word("initial")
    });
    // Chains are short; each round settles at least one link of each.
    for _ in 0..100 {
        let ready: Vec<&str> = waiting
            .iter()
            .filter(|(_, v)| !mentions(v).iter().any(|m| waiting.contains_key(m)))
            .map(|(n, _)| *n)
            .collect();
        if ready.is_empty() {
            break;
        }
        for name in ready {
            let value = waiting.remove(name).unwrap_or_default();
            if let Some(v) = substitute(value, &map) {
                map.own.insert(name.to_string(), Some(v));
            }
        }
    }
    map.done()
}

/// Lengths for the unit conversions: the font size `em` refers to, the
/// root font size, the viewport.
#[derive(Clone, Copy, Debug, Default)]
pub struct UnitCtx {
    pub em: f32,
    pub rem: f32,
    pub vw: f32,
    pub vh: f32,
    /// The nearest container, for `cqw` and `cqh`.
    pub cq: (f32, f32),
}

/// What a value in a math expression is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Is {
    Number,
    /// Pixels and a percentage.
    Length,
    /// Degrees.
    Angle,
    /// Seconds.
    Time,
}

#[derive(Clone, Debug, PartialEq)]
struct Val {
    pct: f64,
    v: f64,
    is: Is,
    /// A length that isn't known before layout, such as `min(600px, 50%)`.
    /// It stands in for the two numbers, which are 0 then.
    later: Option<Math>,
}

impl Val {
    fn of(v: f64, is: Is) -> Val {
        Val {
            pct: 0.0,
            v,
            is,
            later: None,
        }
    }

    fn percent(pct: f64) -> Val {
        Val {
            pct,
            ..Val::of(0.0, Is::Length)
        }
    }

    /// A length, for a function that layout works out.
    fn math(self) -> Option<Math> {
        let line = || Math::Line(self.pct as f32, self.v as f32);
        (self.is == Is::Length).then(|| self.later.clone().unwrap_or_else(line))
    }

    fn times(self, k: f64) -> Val {
        Val {
            pct: if self.pct == 0.0 { 0.0 } else { self.pct * k },
            v: self.v * k,
            is: self.is,
            later: self.later.map(|m| m.times(k as f32)),
        }
    }

    fn plus(self, r: Val) -> Option<Val> {
        if self.is != r.is {
            return None;
        }
        if self.later.is_some() || r.later.is_some() {
            return Some(self.math()?.plus(r.math()?).into());
        }
        Some(Val {
            pct: self.pct + r.pct,
            v: self.v + r.v,
            ..self
        })
    }
}

impl From<Math> for Val {
    fn from(m: Math) -> Val {
        match m {
            Math::Line(p, n) => Val {
                pct: p.into(),
                ..Val::of(n.into(), Is::Length)
            },
            m => Val {
                later: Some(m),
                ..Val::of(0.0, Is::Length)
            },
        }
    }
}

fn parse_term(t: &str, u: &UnitCtx) -> Option<Val> {
    let t = t.trim();
    if t.is_empty() {
        return None;
    }
    use std::f64::consts::{E, PI};
    let (sign, word) = match t.strip_prefix('-') {
        Some(w) => (-1.0, w),
        None => (1.0, t),
    };
    let named = match word.to_ascii_lowercase().as_str() {
        "pi" => Some(PI),
        "e" => Some(E),
        "infinity" => Some(f64::INFINITY),
        "nan" => Some(f64::NAN),
        _ => None,
    };
    if let Some(v) = named {
        return Some(Val::of(sign * v, Is::Number));
    }
    let split = t
        .find(|c: char| {
            !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e' || c == 'E')
        })
        .unwrap_or(t.len());
    // `e` only belongs to the number when digits follow (1e3), not in `em`.
    let split = if split > 0 && t[..split].ends_with(['e', 'E']) {
        split - 1
    } else {
        split
    };
    let (num, unit) = t.split_at(split);
    let n: f64 = num.parse().ok()?;
    let unit = unit.to_ascii_lowercase();
    let of = |v: f32| f64::from(v);
    let px = |v: f64| Some(Val::of(v, Is::Length));
    let deg = |v: f64| Some(Val::of(v, Is::Angle));
    let cq = (of(u.cq.0), of(u.cq.1));
    match unit.as_str() {
        "" => Some(Val::of(n, Is::Number)),
        "%" => Some(Val::percent(n)),
        "px" => px(n),
        "em" => px(n * of(u.em)),
        "rem" => px(n * of(u.rem)),
        "ex" | "ch" | "cap" | "rex" | "rch" => px(n * of(u.em) * 0.5),
        "ic" => px(n * of(u.em)),
        "lh" => px(n * of(u.em) * 1.2),
        "rlh" => px(n * of(u.rem) * 1.2),
        "vw" | "vi" | "svw" | "lvw" | "dvw" | "svi" | "lvi" | "dvi" => px(n * of(u.vw) / 100.0),
        "vh" | "vb" | "svh" | "lvh" | "dvh" | "svb" | "lvb" | "dvb" => px(n * of(u.vh) / 100.0),
        "cqw" | "cqi" => px(n * cq.0 / 100.0),
        "cqh" | "cqb" => px(n * cq.1 / 100.0),
        "cqmin" => px(n * cq.0.min(cq.1) / 100.0),
        "cqmax" => px(n * cq.0.max(cq.1) / 100.0),
        "vmin" | "svmin" | "lvmin" | "dvmin" => px(n * of(u.vw.min(u.vh)) / 100.0),
        "vmax" | "svmax" | "lvmax" | "dvmax" => px(n * of(u.vw.max(u.vh)) / 100.0),
        "pt" => px(n * 96.0 / 72.0),
        "pc" => px(n * 16.0),
        "in" => px(n * 96.0),
        "cm" => px(n * 96.0 / 2.54),
        "mm" => px(n * 96.0 / 25.4),
        "q" => px(n * 96.0 / 101.6),
        "deg" => deg(n),
        "grad" => deg(n * 0.9),
        "rad" => deg(n.to_degrees()),
        "turn" => deg(n * 360.0),
        "s" => Some(Val::of(n, Is::Time)),
        "ms" => Some(Val::of(n / 1000.0, Is::Time)),
        _ => None,
    }
}

/// Evaluate a math expression: `+ - * /`, parentheses and nested
/// functions.
fn eval(expr: &str, u: &UnitCtx) -> Option<Val> {
    let tokens = tokenize(expr)?;
    let mut p = 0;
    let v = eval_sum(&tokens, &mut p, u)?;
    (p == tokens.len()).then_some(v)
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Term(String),
    Op(char),
    Open,
    Close,
    /// A nested function (`min(...)`, `var` already gone), with its text.
    Func(String),
}

fn tokenize(s: &str) -> Option<Vec<Tok>> {
    let mut out = Vec::new();
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (bi, c) = chars[i];
        match c {
            c if c.is_whitespace() => i += 1,
            '(' => {
                out.push(Tok::Open);
                i += 1;
            }
            ')' => {
                out.push(Tok::Close);
                i += 1;
            }
            '*' | '/' => {
                out.push(Tok::Op(c));
                i += 1;
            }
            '+' | '-'
                if !matches!(out.last(), None | Some(Tok::Op(_)) | Some(Tok::Open))
                    && chars.get(i + 1).is_some_and(|(_, n)| n.is_whitespace()) =>
            {
                out.push(Tok::Op(c));
                i += 1;
            }
            _ => {
                // A term or function name runs to whitespace, an operator or
                // a bracket.
                let start = bi;
                let mut j = i;
                while j < chars.len() {
                    let ch = chars[j].1;
                    if ch.is_whitespace() || ch == ')' || ch == '*' || ch == '/' {
                        break;
                    }
                    if ch == '(' {
                        break;
                    }
                    j += 1;
                }
                let end = chars.get(j).map_or(s.len(), |x| x.0);
                let word = &s[start..end];
                if chars.get(j).is_some_and(|x| x.1 == '(') && !word.is_empty() {
                    let close = closing(s, end + 1)?;
                    out.push(Tok::Func(s[start..=close].to_string()));
                    i = chars.iter().position(|x| x.0 == close).unwrap() + 1;
                } else {
                    out.push(Tok::Term(word.to_string()));
                    i = j;
                }
            }
        }
    }
    Some(out)
}

fn eval_sum(t: &[Tok], p: &mut usize, u: &UnitCtx) -> Option<Val> {
    let mut acc = eval_product(t, p, u)?;
    while let Some(Tok::Op(op @ ('+' | '-'))) = t.get(*p) {
        let op = *op;
        *p += 1;
        let r = eval_product(t, p, u)?;
        acc = acc.plus(if op == '+' { r } else { r.times(-1.0) })?;
    }
    Some(acc)
}

fn eval_product(t: &[Tok], p: &mut usize, u: &UnitCtx) -> Option<Val> {
    let mut acc = eval_atom(t, p, u)?;
    while let Some(Tok::Op(op @ ('*' | '/'))) = t.get(*p) {
        let op = *op;
        *p += 1;
        let r = eval_atom(t, p, u)?;
        acc = match (op, acc.is, r.is) {
            ('*', Is::Number, _) => r.times(acc.v),
            ('*', _, Is::Number) => acc.times(r.v),
            ('/', _, Is::Number) => acc.times(1.0 / r.v),
            _ if acc.later.is_some() || r.later.is_some() => return None,
            // How many times one goes into the other.
            ('/', a, b) if a == b && acc.pct == 0.0 && r.pct == 0.0 => {
                Val::of(acc.v / r.v, Is::Number)
            }
            ('/', a, b) if a == b && acc.v == 0.0 && r.v == 0.0 => {
                Val::of(acc.pct / r.pct, Is::Number)
            }
            _ => return None,
        };
    }
    Some(acc)
}

fn eval_atom(t: &[Tok], p: &mut usize, u: &UnitCtx) -> Option<Val> {
    match t.get(*p)? {
        Tok::Open => {
            *p += 1;
            let v = eval_sum(t, p, u)?;
            if t.get(*p) != Some(&Tok::Close) {
                return None;
            }
            *p += 1;
            Some(v)
        }
        Tok::Term(s) => {
            *p += 1;
            parse_term(s, u)
        }
        Tok::Func(f) => {
            *p += 1;
            eval_func(f, u)
        }
        _ => None,
    }
}

/// The names of all functions that work something out.
const MATH: &[&str] = &[
    "calc",
    "-webkit-calc",
    "min",
    "max",
    "clamp",
    "sign",
    "abs",
    "round",
    "mod",
    "rem",
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "atan2",
    "pow",
    "sqrt",
    "hypot",
    "log",
    "exp",
    "progress",
];

fn eval_func(f: &str, u: &UnitCtx) -> Option<Val> {
    let open = f.find('(')?;
    let name = f[..open].trim().to_ascii_lowercase();
    let inner = &f[open + 1..f.len() - 1];
    if name == "calc" || name == "-webkit-calc" {
        return eval(inner, u);
    }
    if !MATH.contains(&name.as_str()) {
        return None;
    }
    let mut args = split_args(inner);
    let mut way = "nearest".to_string();
    if name == "round" {
        let first = args.first()?.trim().to_ascii_lowercase();
        if ["nearest", "up", "down", "to-zero"].contains(&first.as_str()) {
            way = first;
            args.remove(0);
        }
    }
    let open_end = |a: &str| name == "clamp" && a.trim().eq_ignore_ascii_case("none");
    let vals: Vec<Option<Val>> = args
        .iter()
        .map(|a| match open_end(a) {
            true => Some(None),
            false => eval(a, u).map(Some),
        })
        .collect::<Option<_>>()?;
    let known: Vec<&Val> = vals.iter().flatten().collect();
    let is = known.first()?.is;
    let same = known.iter().all(|v| v.is == is);
    // Comparing a percentage with a length needs the containing block,
    // which isn't known yet; percentages alone can be compared.
    let later = known.iter().any(|v| v.later.is_some());
    let all_pct = !later && known.iter().all(|v| v.v == 0.0) && known.iter().any(|v| v.pct != 0.0);
    if later || (!all_pct && known.iter().any(|v| v.pct != 0.0)) {
        return same.then(|| wait(&name, vals))?;
    }
    let x: Vec<f64> = known
        .iter()
        .map(|v| if all_pct { v.pct } else { v.v })
        .collect();
    let like = |v: f64| {
        Some(match all_pct {
            true => Val::percent(v),
            false => Val::of(v, is),
        })
    };
    let number = |v: f64| Some(Val::of(v, Is::Number));
    let angle = |v: f64| Some(Val::of(v.to_degrees(), Is::Angle));
    // What sine and the like take: an angle, or a number of radians.
    let turn = match is {
        Is::Angle => x[0].to_radians(),
        _ => x[0],
    };
    let plain = is == Is::Number;
    let either = plain || is == Is::Angle;
    match (name.as_str(), vals.len()) {
        ("min", _) if same => like(x.iter().copied().fold(f64::INFINITY, f64::min)),
        ("max", _) if same => like(x.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
        ("clamp", 3) if same => {
            let end = |i: usize, none: f64| match &vals[i] {
                Some(v) if all_pct => v.pct,
                Some(v) => v.v,
                None => none,
            };
            let mid = end(1, 0.0);
            vals[1].as_ref()?;
            like(
                mid.min(end(2, f64::INFINITY))
                    .max(end(0, f64::NEG_INFINITY)),
            )
        }
        ("sign", 1) => number(if x[0] > 0.0 {
            1.0
        } else if x[0] < 0.0 {
            -1.0
        } else {
            x[0]
        }),
        ("abs", 1) => like(x[0].abs()),
        ("round", n @ (1 | 2)) if same && (n == 2 || plain) => {
            let step = x.get(1).copied().unwrap_or(1.0).abs();
            let q = x[0] / step;
            like(match way.as_str() {
                "up" => q.ceil() * step,
                "down" => q.floor() * step,
                "to-zero" => q.trunc() * step,
                _ => (q + 0.5).floor() * step,
            })
        }
        ("mod", 2) if same => like(x[0] - (x[0] / x[1]).floor() * x[1]),
        ("rem", 2) if same => like(x[0] % x[1]),
        ("sin", 1) if either => number(exact(turn.sin())),
        ("cos", 1) if either => number(exact(turn.cos())),
        ("tan", 1) if either => number(exact(turn.tan())),
        ("asin", 1) if plain => angle(x[0].asin()),
        ("acos", 1) if plain => angle(x[0].acos()),
        ("atan", 1) if plain => angle(x[0].atan()),
        ("atan2", 2) if same => angle(x[0].atan2(x[1])),
        ("pow", 2) if plain && same => number(x[0].powf(x[1])),
        ("sqrt", 1) if plain => number(x[0].sqrt()),
        ("hypot", _) if same => like(x.iter().map(|v| v * v).sum::<f64>().sqrt()),
        ("log", 1) if plain => number(x[0].ln()),
        ("log", 2) if plain && same => number(x[0].ln() / x[1].ln()),
        ("exp", 1) if plain => number(x[0].exp()),
        ("progress", 3) if same => {
            let whole = x[2] - x[1];
            number(if whole == 0.0 {
                0.0
            } else {
                ((x[0] - x[1]) / whole).clamp(0.0, 1.0)
            })
        }
        _ => None,
    }
}

/// `min()`, `max()` or `clamp()` of lengths that only layout can compare.
/// `None` in `args` is an end of `clamp()` that is open.
fn wait(name: &str, args: Vec<Option<Val>>) -> Option<Val> {
    let mut m: Vec<Option<Math>> = Vec::new();
    for a in args {
        m.push(match a {
            Some(v) => Some(v.math()?),
            None => None,
        });
    }
    let (name, m) = match (name, m.as_slice()) {
        ("clamp", [None, Some(_), None]) => ("min", m),
        ("clamp", [None, Some(_), Some(_)]) => ("min", m),
        ("clamp", [Some(_), Some(_), None]) => ("max", m),
        ("clamp", [_, None, _]) => return None,
        ("min" | "max" | "clamp", _) => (name, m),
        _ => return None,
    };
    Math::function(name, m.into_iter().flatten().collect()).map(Val::from)
}

/// Read back what [`resolve_units`] left of a math function: one with
/// nothing but pixels and percentages in it.
pub fn parse_math(f: &str) -> Option<Math> {
    let open = f.find('(')?;
    let known = |w: &str| ["calc", "-webkit-calc", "min", "max", "clamp"].contains(&w);
    if !known(&f[..open])
        || crate::css::nested_too_deeply(f)
        || closing(f, open + 1)? != f.len() - 1
    {
        return None;
    }
    // Other units need more than is known here.
    let words = f.split(|c: char| !(c.is_ascii_alphabetic() || c == '-'));
    let mut words = words
        .map(|w| w.trim_start_matches('-'))
        .filter(|w| !w.is_empty());
    if !words.all(|w| w == "px" || w == "webkit-calc" || known(w)) {
        return None;
    }
    eval_func(f, &UnitCtx::default())?.math()
}

/// `sin(180deg)` is 0, not nearly 0.
fn exact(v: f64) -> f64 {
    let r = (v * 1e12).round() / 1e12;
    if (r * 2.0).fract() == 0.0 {
        r
    } else {
        v
    }
}

fn fmt_num(v: f64) -> String {
    // What is too much for anything is cut off, and nonsense is nothing.
    let v = if v.is_nan() {
        0.0
    } else {
        v.clamp(-33_554_428.0, 33_554_428.0)
    };
    let r = (v * 1e6).round() / 1e6;
    if r.fract() == 0.0 {
        format!("{}", r as i64)
    } else {
        format!("{}", r as f32)
    }
}

fn render(v: Val) -> String {
    if let Some(m) = v.later {
        return m.to_string();
    }
    match v.is {
        Is::Number => fmt_num(v.v),
        Is::Angle => format!("{}deg", fmt_num(v.v)),
        Is::Time => format!("{}s", fmt_num(v.v)),
        Is::Length if v.pct == 0.0 => format!("{}px", fmt_num(v.v)),
        Is::Length if v.v == 0.0 => format!("{}%", fmt_num(v.pct)),
        Is::Length => {
            let sign = if v.v < 0.0 { '-' } else { '+' };
            format!("calc({}% {sign} {}px)", fmt_num(v.pct), fmt_num(v.v.abs()))
        }
    }
}

/// `light-dark(a, b)` is `a`: CoGgg shows pages in their light colours.
fn light_of(value: &str) -> Option<String> {
    const NAME: &str = "light-dark(";
    let mut out: Option<String> = None;
    // Each round takes one away.
    for _ in 0..100 {
        let text = out.as_deref().unwrap_or(value);
        let Some(at) = text.to_ascii_lowercase().find(NAME) else {
            break;
        };
        let open = at + NAME.len();
        let close = closing(text, open)?;
        let mut depth = 0;
        let comma = text[open..close].char_indices().find(|(_, c)| {
            depth += (*c == '(') as i32 - (*c == ')') as i32;
            depth == 0 && *c == ','
        });
        let first = text[open..open + comma?.0].trim();
        out = Some([&text[..at], first, &text[close + 1..]].concat());
    }
    out
}

/// A math function in which everything is known without an element, worked
/// out. Lengths that depend on fonts or the window aren't.
pub fn absolute(value: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    let mut unit = String::new();
    let relative = |u: &str| {
        !matches!(
            u,
            "" | "px"
                | "pt"
                | "pc"
                | "in"
                | "cm"
                | "mm"
                | "q"
                | "deg"
                | "grad"
                | "rad"
                | "turn"
                | "s"
                | "ms"
                | "e"
        )
    };
    let mut after_digit = false;
    for c in lower.chars().chain([' ']) {
        if c.is_ascii_digit() || c == '.' {
            after_digit = true;
            unit.clear();
        } else if after_digit && c.is_ascii_alphabetic() {
            unit.push(c);
        } else {
            if after_digit && relative(&unit) {
                return None;
            }
            after_digit = false;
            unit.clear();
        }
    }
    let nothing = UnitCtx::default();
    let v = eval_func(value, &nothing)?;
    // What waits for layout stays as it was written.
    v.later.is_none().then(|| render(v))
}

/// Whether there is nothing to work out in a value: only the commonest units
/// and no function that calculates.
fn is_plain(value: &str) -> bool {
    const USUAL: [&str; 6] = ["px", "em", "rem", "deg", "s", "ms"];
    let b = value.as_bytes();
    let one_of =
        |list: &[&str], w: &[u8]| list.iter().any(|x| w.eq_ignore_ascii_case(x.as_bytes()));
    (0..b.len()).all(|i| {
        if b[i] == b'(' {
            let word = |c: &u8| c.is_ascii_alphanumeric() || *c == b'-';
            let from = b[..i].iter().rposition(|c| !word(c)).map_or(0, |p| p + 1);
            return !one_of(MATH, &b[from..i]) && !one_of(&["light-dark"], &b[from..i]);
        }
        let unit =
            b[i].is_ascii_alphabetic() && i > 0 && (b[i - 1].is_ascii_digit() || b[i - 1] == b'.');
        let end = |i: usize| {
            b[i..]
                .iter()
                .take_while(|c| c.is_ascii_alphanumeric())
                .count()
        };
        !unit || one_of(&USUAL, &b[i..i + end(i)])
    })
}

/// Replace math functions and viewport units in `value` with plain
/// lengths. Leaves the value alone when there's nothing to do (the common
/// case), and leaves a function it can't evaluate as written.
pub fn resolve_units(value: &str, u: &UnitCtx) -> String {
    if is_plain(value) {
        return value.to_string();
    }
    let light = light_of(value);
    let value = light.as_deref().unwrap_or(value);
    let lower = value.to_ascii_lowercase();
    let has_fn = lower.match_indices('(').any(|(i, _)| {
        let b = lower.as_bytes();
        let word = |c: &u8| c.is_ascii_alphanumeric() || *c == b'-';
        let from = b[..i].iter().rposition(|c| !word(c)).map_or(0, |p| p + 1);
        MATH.contains(&&lower[from..i])
    });
    let has_vp = uses_viewport(&lower) || uses_containers(&lower) || other_units(&lower);
    if (!has_fn && !has_vp) || crate::css::nested_too_deeply(value) {
        return value.to_string();
    }
    let mut out = String::new();
    let mut i = 0;
    let bytes = value.as_bytes();
    while i < value.len() {
        let rest = &lower[i..];
        let func = MATH
            .iter()
            .find(|f| rest.starts_with(**f) && rest.as_bytes().get(f.len()) == Some(&b'('))
            .filter(|_| {
                i == 0 || !(bytes[i - 1] as char).is_ascii_alphanumeric() && bytes[i - 1] != b'-'
            });
        if let Some(f) = func {
            let open = i + f.len() + 1;
            if let Some(close) = closing(value, open) {
                let whole = &value[i..=close];
                match eval_func(whole, u) {
                    Some(v) => out.push_str(&render(v)),
                    None => out.push_str(whole),
                }
                i = close + 1;
                continue;
            }
        }
        // A viewport-unit term outside any function.
        let at_word_start = i == 0 || matches!(bytes[i - 1], b' ' | b',' | b'(' | b'/');
        if at_word_start && (bytes[i].is_ascii_digit() || bytes[i] == b'.' || bytes[i] == b'-') {
            let end = value[i..]
                .find(|c: char| c.is_whitespace() || c == ',' || c == ')' || c == '/')
                .map_or(value.len(), |e| i + e);
            let word = &value[i..end];
            let wl = word.to_ascii_lowercase();
            let unit = wl.trim_start_matches(|c: char| c.is_ascii_digit() || ".+-".contains(c));
            let known = unit.starts_with("cq")
                || other_units(&wl)
                || (unit.len() > 1
                    && matches!(
                        unit.trim_start_matches(['s', 'l', 'd']),
                        "vw" | "vh" | "vmin" | "vmax" | "vi" | "vb"
                    ));
            if known {
                if let Some(v) = parse_term(word, u) {
                    out.push_str(&render(v));
                    i = end;
                    continue;
                }
            }
            out.push_str(word);
            i = end;
            continue;
        }
        let ch = value[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u() -> UnitCtx {
        UnitCtx {
            em: 16.0,
            rem: 10.0,
            vw: 1000.0,
            vh: 800.0,
            cq: (500.0, 400.0),
        }
    }

    #[test]
    fn vars() {
        let set = [("--a", "4px"), ("--b", "var(--a) 8px")];
        let set = set.map(|(k, v)| (k.to_string(), v.to_string()));
        let m = CustomProps::default().with(set.into_iter());
        assert_eq!(substitute("var(--b)", &m).unwrap(), "4px 8px");
        assert_eq!(
            substitute("1px solid var(--c, red)", &m).unwrap(),
            "1px solid red"
        );
        assert_eq!(substitute("var(--c, var(--a))", &m).unwrap(), "4px");
        assert!(substitute("var(--missing)", &m).is_none());
    }

    #[test]
    fn lists_made_alike_are_equal_and_others_not() {
        let root = CustomProps::default();
        let make = |v: &str| {
            let a = resolve_custom(&root, &[("--a", "1"), ("--b", v)]);
            resolve_custom(&a, &[("--c", "3")])
        };
        let (x, y, z) = (make("2"), make("2"), make("9"));
        assert!(!Arc::ptr_eq(&x, &y));
        assert!(x.alike(&y));
        assert_eq!(x, y);
        assert!(!x.alike(&z));
        assert_ne!(x, z);
        // Made another way, with the same in effect: still equal.
        let w = resolve_custom(&root, &[("--a", "1"), ("--b", "2"), ("--c", "3")]);
        assert!(!x.alike(&w));
        assert_eq!(x, w);
    }

    #[test]
    fn many_lists() {
        // Each element sets one of its own, changes one and takes one away.
        let mut at = CustomProps::default();
        let mut want: HashMap<String, String> = HashMap::new();
        for i in 0..60 {
            let (name, gone) = (format!("--p{i}"), format!("--p{}", i / 2));
            let value = format!("{i}px var(--turn)");
            let list = [
                ("--turn", "7"),
                (name.as_str(), value.as_str()),
                (gone.as_str(), "initial"),
                ("--turn", value.split(' ').next().unwrap()),
                ("--none", "inherit"),
            ];
            let list = &list[..if i % 2 == 0 { 2 } else { 5 }];
            let next = resolve_custom(&at, list);
            let turn = if i % 2 == 0 {
                "7".into()
            } else {
                format!("{i}px")
            };
            want.insert(name, format!("{i}px {turn}"));
            want.insert("--turn".into(), turn);
            if i % 2 == 1 {
                want.remove(&gone);
            }
            assert!(next.depth < MOST_LISTS);
            let all = next.all().into_iter();
            let all: HashMap<_, _> = all.map(|(k, v)| (k.to_string(), v.to_string())).collect();
            assert_eq!(all, want, "{i}");
            for (k, v) in &want {
                assert_eq!(next.get(k), Some(v));
            }
            assert_ne!(at, next);
            assert_eq!(next, next.with(std::iter::empty()));
            at = next;
        }
    }

    #[test]
    fn math() {
        assert_eq!(resolve_units("calc(2em + 4px)", &u()), "36px");
        assert_eq!(
            resolve_units("calc(100% - 40px)", &u()),
            "calc(100% - 40px)"
        );
        assert_eq!(resolve_units("50vw", &u()), "500px");
        assert_eq!(resolve_units("0 10vh", &u()), "0 80px");
        assert_eq!(resolve_units("min(100px, 2rem)", &u()), "20px");
        assert_eq!(resolve_units("clamp(1rem, 2.5vw, 40px)", &u()), "25px");
        assert_eq!(
            resolve_units("calc(var-free * 2)", &u()),
            "calc(var-free * 2)"
        );
        assert_eq!(
            resolve_units("calc((100% - 20px) / 2)", &u()),
            "calc(50% - 10px)"
        );
        assert_eq!(resolve_units("red", &u()), "red");
        assert_eq!(resolve_units("calc(3 * 1.5)", &u()), "4.5");
        for (from, to) in [
            ("calc(sign(20rem - 20px) * 180deg)", "180deg"),
            ("round(up, 101px, 10px)", "110px"),
            ("mod(-18px, 5px)", "2px"),
            ("rem(-18px, 5px)", "-3px"),
            ("sin(30deg)", "0.5"),
            ("cos(pi)", "-1"),
            ("atan2(1, 1)", "45deg"),
            ("calc(pow(2, 3) * 1px)", "8px"),
            ("hypot(3em, 4em)", "80px"),
            ("progress(30px, 20px, 40px)", "0.5"),
            ("clamp(none, 5px, 3px)", "3px"),
            // What only layout can compare stays, with its ends that are open
            // left out and all other functions worked out.
            ("clamp(none, 50%, 3em)", "min(50%, 48px)"),
            ("clamp(10px, 50%, none)", "max(10px, 50%)"),
            ("min(abs(-20px), 50% - 1rem)", "min(20px, 50% - 10px)"),
            ("abs(min(20px, 50%))", "abs(min(20px, 50%))"),
            ("calc(1s + 500ms)", "1.5s"),
            ("max(10%, 20%)", "20%"),
            ("grayscale(calc(10% * 2))", "grayscale(20%)"),
            ("calc(10px / 2px)", "5"),
            ("translate(10cqw, 1in)", "translate(50px, 1in)"),
            ("calc(1px + 1deg)", "calc(1px + 1deg)"),
        ] {
            assert_eq!(resolve_units(from, &u()), to, "{from}");
        }
    }
}
