//! Values that are worked out per element before a declaration is parsed:
//! custom properties (`--x`) and `var()`, viewport units (`vw`, `vh`,
//! `vmin`, `vmax`) and the math functions `calc()`, `min()`, `max()` and
//! `clamp()`.
//!
//! These run on the declaration's text, so every property parser gets
//! them for free: `var(--gap)` becomes the custom property's value, `50vw`
//! becomes pixels, and `calc(2em + 4px)` becomes `36px`. A `calc()` that
//! mixes a percentage with lengths can't be finished before layout, so it
//! is left as `calc(P% + Npx)`, which the length parser turns into a size
//! that layout resolves against the containing block.

use std::collections::HashMap;
use std::sync::Arc;

/// Custom properties in effect on an element (inherited from its parent,
/// then its own declarations), values already substituted.
pub type CustomProps = Arc<HashMap<String, String>>;

/// Whether a value depends on the size of the window.
pub fn uses_viewport(value: &str) -> bool {
    let b = value.as_bytes();
    // vw, vh, vmin and vmax, also as svh, lvh and dvh.
    b.windows(2).enumerate().any(|(i, w)| {
        matches!(w, b"vw" | b"vh" | b"VW" | b"VH")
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
pub fn substitute(value: &str, vars: &HashMap<String, String>) -> Option<String> {
    substitute_depth(value, vars, 0)
}

/// Longest value `var()` may lead to: variables made of variables can double
/// at each step.
const MAX_VALUE: usize = 200_000;

fn substitute_depth(value: &str, vars: &HashMap<String, String>, depth: usize) -> Option<String> {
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
    let mut map = (**parent).clone();
    let mut waiting: HashMap<&str, &str> = HashMap::new();
    for (name, value) in declared {
        waiting.insert(name, value.trim());
    }
    waiting.retain(|name, value| {
        let word = |w: &str| value.eq_ignore_ascii_case(w);
        if word("inherit") || word("unset") {
            return false;
        }
        map.remove(*name);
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
                map.insert(name.to_string(), v);
            }
        }
    }
    std::sync::Arc::new(map)
}

/// Lengths for the unit conversions: the font size `em` refers to, the
/// root font size, the viewport.
#[derive(Clone, Copy, Debug)]
pub struct UnitCtx {
    pub em: f32,
    pub rem: f32,
    pub vw: f32,
    pub vh: f32,
}

/// A length while evaluating math: percent part and pixel part.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Val {
    pct: f32,
    px: f32,
    /// A plain number (for `*` and `/`).
    number: bool,
}

impl Val {
    fn px(v: f32) -> Val {
        Val {
            pct: 0.0,
            px: v,
            number: false,
        }
    }
}

fn parse_term(t: &str, u: &UnitCtx) -> Option<Val> {
    let t = t.trim();
    if t.is_empty() {
        return None;
    }
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e'))
        .unwrap_or(t.len());
    // `e` only belongs to the number when digits follow (1e3), not in `em`.
    let split = if split > 0 && t[..split].ends_with('e') {
        split - 1
    } else {
        split
    };
    let (num, unit) = t.split_at(split);
    let n: f32 = num.parse().ok()?;
    let unit = unit.to_ascii_lowercase();
    let px = |v: f32| Some(Val::px(v));
    match unit.as_str() {
        "" => Some(Val {
            pct: 0.0,
            px: n,
            number: true,
        }),
        "%" => Some(Val {
            pct: n,
            px: 0.0,
            number: false,
        }),
        "px" => px(n),
        "em" => px(n * u.em),
        "rem" => px(n * u.rem),
        "ex" | "ch" => px(n * u.em * 0.5),
        "vw" => px(n * u.vw / 100.0),
        "vh" | "svh" | "lvh" | "dvh" => px(n * u.vh / 100.0),
        "vmin" => px(n * u.vw.min(u.vh) / 100.0),
        "vmax" => px(n * u.vw.max(u.vh) / 100.0),
        "pt" => px(n * 96.0 / 72.0),
        "pc" => px(n * 16.0),
        "in" => px(n * 96.0),
        "cm" => px(n * 96.0 / 2.54),
        "mm" => px(n * 96.0 / 25.4),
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
        if acc.number != r.number {
            return None;
        }
        let s = if op == '+' { 1.0 } else { -1.0 };
        acc = Val {
            pct: acc.pct + s * r.pct,
            px: acc.px + s * r.px,
            number: acc.number,
        };
    }
    Some(acc)
}

fn eval_product(t: &[Tok], p: &mut usize, u: &UnitCtx) -> Option<Val> {
    let mut acc = eval_atom(t, p, u)?;
    while let Some(Tok::Op(op @ ('*' | '/'))) = t.get(*p) {
        let op = *op;
        *p += 1;
        let r = eval_atom(t, p, u)?;
        acc = match (op, acc.number, r.number) {
            ('*', true, _) => Val {
                pct: r.pct * acc.px,
                px: r.px * acc.px,
                number: r.number,
            },
            ('*', false, true) => Val {
                pct: acc.pct * r.px,
                px: acc.px * r.px,
                number: false,
            },
            ('/', _, true) if r.px != 0.0 => Val {
                pct: acc.pct / r.px,
                px: acc.px / r.px,
                number: acc.number,
            },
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

/// `calc(...)`, `min(...)`, `max(...)`, `clamp(a, b, c)`.
fn eval_func(f: &str, u: &UnitCtx) -> Option<Val> {
    let open = f.find('(')?;
    let name = f[..open].trim().to_ascii_lowercase();
    let inner = &f[open + 1..f.len() - 1];
    match name.as_str() {
        "calc" | "-webkit-calc" => eval(inner, u),
        "min" | "max" | "clamp" => {
            let vals: Vec<Val> = split_args(inner)
                .into_iter()
                .map(|a| eval(a, u))
                .collect::<Option<_>>()?;
            if vals.is_empty() || (name == "clamp" && vals.len() != 3) {
                return None;
            }
            // Comparing a percentage with a length needs the containing
            // block, which isn't known yet.
            if vals.iter().any(|v| v.pct != 0.0) {
                if vals.iter().all(|v| v.px == 0.0 && !v.number) {
                    let pick = |a: f32, b: f32| if name == "min" { a.min(b) } else { a.max(b) };
                    if name == "clamp" {
                        let x = vals[1].pct.clamp(vals[0].pct, vals[2].pct.max(vals[0].pct));
                        return Some(Val {
                            pct: x,
                            px: 0.0,
                            number: false,
                        });
                    }
                    let x = vals.iter().map(|v| v.pct).reduce(pick)?;
                    return Some(Val {
                        pct: x,
                        px: 0.0,
                        number: false,
                    });
                }
                return None;
            }
            let number = vals[0].number;
            let xs: Vec<f32> = vals.iter().map(|v| v.px).collect();
            let x = match name.as_str() {
                "min" => xs.iter().cloned().fold(f32::INFINITY, f32::min),
                "max" => xs.iter().cloned().fold(f32::NEG_INFINITY, f32::max),
                _ => xs[1].clamp(xs[0], xs[2].max(xs[0])),
            };
            Some(Val {
                pct: 0.0,
                px: x,
                number,
            })
        }
        _ => None,
    }
}

fn fmt_num(v: f32) -> String {
    let r = (v * 10000.0).round() / 10000.0;
    if r.fract() == 0.0 {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

fn render(v: Val) -> String {
    if v.number {
        fmt_num(v.px)
    } else if v.pct == 0.0 {
        format!("{}px", fmt_num(v.px))
    } else if v.px == 0.0 {
        format!("{}%", fmt_num(v.pct))
    } else {
        format!("calc({}% + {}px)", fmt_num(v.pct), fmt_num(v.px))
    }
}

/// `light-dark(a, b)` is `a`: Cognet shows pages in their light colours.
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

/// Replace math functions and viewport units in `value` with plain
/// lengths. Leaves the value alone when there's nothing to do (the common
/// case), and leaves a function it can't evaluate as written.
pub fn resolve_units(value: &str, u: &UnitCtx) -> String {
    let light = light_of(value);
    let value = light.as_deref().unwrap_or(value);
    let lower = value.to_ascii_lowercase();
    let has_fn = ["calc(", "min(", "max(", "clamp("]
        .iter()
        .any(|f| lower.contains(f));
    let has_vp = lower.contains("vw")
        || lower.contains("vh")
        || lower.contains("vmin")
        || lower.contains("vmax");
    if (!has_fn && !has_vp) || crate::css::nested_too_deeply(value) {
        return value.to_string();
    }
    let mut out = String::new();
    let mut i = 0;
    let bytes = value.as_bytes();
    while i < value.len() {
        let rest = &lower[i..];
        let func = ["calc(", "-webkit-calc(", "min(", "max(", "clamp("]
            .iter()
            .find(|f| rest.starts_with(**f))
            .filter(|_| {
                i == 0 || !(bytes[i - 1] as char).is_ascii_alphanumeric() && bytes[i - 1] != b'-'
            });
        if let Some(f) = func {
            let open = i + f.len();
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
            if ["vw", "vh", "vmin", "vmax", "svh", "lvh", "dvh"]
                .iter()
                .any(|s| wl.ends_with(s))
            {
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
        }
    }

    #[test]
    fn vars() {
        let mut m = HashMap::new();
        m.insert("--a".to_string(), "4px".to_string());
        m.insert("--b".to_string(), "var(--a) 8px".to_string());
        assert_eq!(substitute("var(--b)", &m).unwrap(), "4px 8px");
        assert_eq!(
            substitute("1px solid var(--c, red)", &m).unwrap(),
            "1px solid red"
        );
        assert_eq!(substitute("var(--c, var(--a))", &m).unwrap(), "4px");
        assert!(substitute("var(--missing)", &m).is_none());
    }

    #[test]
    fn math() {
        assert_eq!(resolve_units("calc(2em + 4px)", &u()), "36px");
        assert_eq!(
            resolve_units("calc(100% - 40px)", &u()),
            "calc(100% + -40px)"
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
            "calc(50% + -10px)"
        );
        assert_eq!(resolve_units("red", &u()), "red");
        assert_eq!(resolve_units("calc(3 * 1.5)", &u()), "4.5");
    }
}
