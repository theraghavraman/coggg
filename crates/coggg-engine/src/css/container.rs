//! `@container`: rules that count by the size, or the custom properties, of
//! a box around the element instead of the window's.

use super::{split_top, values::parse_length, values::Length};

#[derive(Clone, Debug, PartialEq)]
pub struct ContainerRule {
    /// The condition as written, for the inspector.
    pub text: String,
    pub line: usize,
    pub name: Option<String>,
    pub test: Option<Test>,
    pub parent: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Width,
    Height,
    Inline,
    Block,
    Ratio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Than {
    Less,
    AtMost,
    Same,
    AtLeast,
    More,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Test {
    Not(Box<Test>),
    All(Vec<Test>),
    Any(Vec<Test>),
    /// The size against a length (or a ratio).
    Size(Side, Than, Length),
    /// `(width)`: it has one that isn't 0.
    Has(Side),
    Landscape(bool),
    /// `style(--name: value)`, or `style(--name)`.
    Style(String, Option<String>),
    /// Something CoGgg doesn't know, which is neither true nor false.
    Unknown,
}

/// The size of a container and what else a test may ask of it.
pub struct Asked<'a> {
    /// `None`: the container doesn't tell this size.
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub em: f32,
    pub rem: f32,
    pub property: &'a dyn Fn(&str) -> Option<String>,
}

impl Test {
    /// Whether it asks for a size: (inline, block).
    pub fn sizes(&self) -> (bool, bool) {
        match self {
            Test::Not(t) => t.sizes(),
            Test::All(l) | Test::Any(l) => l
                .iter()
                .map(Test::sizes)
                .fold((false, false), |a, b| (a.0 || b.0, a.1 || b.1)),
            Test::Size(s, ..) | Test::Has(s) => match s {
                Side::Width | Side::Inline => (true, false),
                Side::Height | Side::Block => (false, true),
                Side::Ratio => (true, true),
            },
            Test::Landscape(_) => (true, true),
            Test::Style(..) | Test::Unknown => (false, false),
        }
    }

    /// `None`: it can't be said.
    pub fn holds(&self, of: &Asked) -> Option<bool> {
        let side = |s: Side| match s {
            Side::Width | Side::Inline => of.width,
            Side::Height | Side::Block => of.height,
            Side::Ratio => Some(of.width? / of.height.filter(|h| *h > 0.0)?),
        };
        match self {
            Test::Not(t) => t.holds(of).map(|v| !v),
            Test::All(l) => {
                let v: Vec<_> = l.iter().map(|t| t.holds(of)).collect();
                if v.contains(&Some(false)) {
                    Some(false)
                } else if v.contains(&None) {
                    None
                } else {
                    Some(true)
                }
            }
            Test::Any(l) => {
                let v: Vec<_> = l.iter().map(|t| t.holds(of)).collect();
                if v.contains(&Some(true)) {
                    Some(true)
                } else if v.contains(&None) {
                    None
                } else {
                    Some(false)
                }
            }
            Test::Size(s, than, len) => {
                let v = side(*s)?;
                let to = match len {
                    Length::Px(p) => *p,
                    Length::Em(e) => e * of.em,
                    Length::Rem(e) => e * of.rem,
                    Length::Percent(_) => return None,
                    Length::Calc(p, n) if *p == 0.0 => *n,
                    Length::Calc(..) | Length::Math(_) => return None,
                };
                Some(match than {
                    Than::Less => v < to,
                    Than::AtMost => v <= to,
                    Than::Same => (v - to).abs() < 0.001,
                    Than::AtLeast => v >= to,
                    Than::More => v > to,
                })
            }
            Test::Has(s) => Some(side(*s)? > 0.0),
            Test::Landscape(l) => Some((of.width? > of.height?) == *l),
            Test::Style(name, value) => {
                let have = (of.property)(name);
                Some(match value {
                    None => have.is_some_and(|v| !v.trim().is_empty()),
                    Some(w) => have.is_some_and(|v| same_text(&v, w)),
                })
            }
            Test::Unknown => None,
        }
    }
}

fn same_text(a: &str, b: &str) -> bool {
    a.split_whitespace().eq(b.split_whitespace())
}

/// `name (width > 400px) and …`: the name, if there is one, and the test.
pub fn parse(prelude: &str) -> (Option<String>, Option<Test>) {
    let t = prelude.trim();
    let end = t
        .find(|c: char| c.is_whitespace() || c == '(')
        .unwrap_or(t.len());
    let first = &t[..end];
    let named = !first.is_empty()
        && !matches!(first.to_ascii_lowercase().as_str(), "not" | "and" | "or")
        && !t[end..].starts_with('(');
    let (name, rest) = if named {
        (Some(first.to_string()), t[end..].trim())
    } else {
        (None, t)
    };
    let test = (!rest.is_empty()).then(|| condition(rest, false).unwrap_or(Test::Unknown));
    (name, test)
}

/// Words and bracketed groups, `style(…)` counting as one.
fn parts(t: &str) -> Vec<String> {
    split_top(t, ' ')
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn condition(t: &str, style: bool) -> Option<Test> {
    let t = t.trim();
    // A bracket right after a word belongs to it only in `style(`.
    let mut p: Vec<String> = Vec::new();
    for w in parts(t) {
        let lower = w.to_ascii_lowercase();
        let glued = ["not", "and", "or"]
            .iter()
            .find(|k| lower.starts_with(&format!("{k}(")));
        match glued {
            Some(k) => {
                p.push(k.to_string());
                p.push(w[k.len()..].to_string());
            }
            None => p.push(w),
        }
    }
    let is = |w: &str, k: &str| w.eq_ignore_ascii_case(k);
    if p.first().is_some_and(|w| is(w, "not")) {
        return (p.len() == 2).then(|| group(&p[1], style).map(|t| Test::Not(Box::new(t))))?;
    }
    if p.len() == 1 {
        return group(&p[0], style);
    }
    let word = p.get(1)?.to_ascii_lowercase();
    if p.len().is_multiple_of(2) || !matches!(word.as_str(), "and" | "or") {
        // `(400px < width < 600px)` without its brackets.
        return if style { feature(t, style) } else { None };
    }
    if !p.iter().skip(1).step_by(2).all(|w| is(w, &word)) {
        return None;
    }
    let all: Vec<Test> = p
        .iter()
        .step_by(2)
        .map(|g| group(g, style))
        .collect::<Option<_>>()?;
    Some(if word == "and" {
        Test::All(all)
    } else {
        Test::Any(all)
    })
}

fn group(g: &str, style: bool) -> Option<Test> {
    let g = g.trim();
    if let Some(open) = g.find('(').filter(|i| *i > 0) {
        let inner = g[open + 1..].strip_suffix(')')?;
        return Some(if g[..open].eq_ignore_ascii_case("style") {
            condition(inner, true)
                .or_else(|| feature(inner, true))
                .unwrap_or(Test::Unknown)
        } else {
            Test::Unknown
        });
    }
    let Some(inner) = g.strip_prefix('(').and_then(|t| t.strip_suffix(')')) else {
        return style.then(|| feature(g, true)).flatten();
    };
    let inner = inner.trim();
    let more = inner.starts_with('(')
        || inner.to_ascii_lowercase().starts_with("not")
        || inner.to_ascii_lowercase().starts_with("style(");
    if more {
        if let Some(t) = condition(inner, style) {
            return Some(t);
        }
    }
    Some(feature(inner, style).unwrap_or(Test::Unknown))
}

fn side(t: &str) -> Option<Side> {
    Some(match t {
        "width" => Side::Width,
        "height" => Side::Height,
        "inline-size" => Side::Inline,
        "block-size" => Side::Block,
        "aspect-ratio" => Side::Ratio,
        _ => return None,
    })
}

fn amount(s: Side, t: &str) -> Option<Length> {
    let t = t.trim();
    if s == Side::Ratio {
        let (a, b) = t.split_once('/').unwrap_or((t, "1"));
        let (a, b): (f32, f32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
        return Some(Length::Px(a / b));
    }
    let t = crate::style::vars::resolve_units(
        t,
        &crate::style::vars::UnitCtx {
            em: 16.0,
            rem: 16.0,
            vw: crate::style::DEFAULT_VIEWPORT_WIDTH,
            vh: crate::style::DEFAULT_VIEWPORT_HEIGHT,
            ..Default::default()
        },
    );
    parse_length(&t)
}

fn feature(t: &str, style: bool) -> Option<Test> {
    let t = t.trim();
    if style {
        let (name, value) = match t.split_once(':') {
            Some((n, v)) => (n.trim(), Some(v.trim().to_string())),
            None => (t, None),
        };
        if name.starts_with("--") && !name.contains(char::is_whitespace) {
            return Some(Test::Style(name.to_string(), value));
        }
        return None;
    }
    let t = t.to_ascii_lowercase();
    if let Some((name, value)) = t.split_once(':') {
        let (name, value) = (name.trim(), value.trim());
        if name == "orientation" {
            return match value {
                "landscape" => Some(Test::Landscape(true)),
                "portrait" => Some(Test::Landscape(false)),
                _ => None,
            };
        }
        let (name, than) = match (name.strip_prefix("min-"), name.strip_prefix("max-")) {
            (Some(n), _) => (n, Than::AtLeast),
            (_, Some(n)) => (n, Than::AtMost),
            _ => (name, Than::Same),
        };
        let s = side(name)?;
        return Some(Test::Size(s, than, amount(s, value)?));
    }
    if let Some(s) = side(&t) {
        return Some(Test::Has(s));
    }
    // `a < b <= c`
    let mut ops = Vec::new();
    let mut words = vec![String::new()];
    let mut c = t.chars().peekable();
    while let Some(ch) = c.next() {
        if matches!(ch, '<' | '>' | '=') {
            let eq = ch != '=' && c.next_if_eq(&'=').is_some();
            ops.push(match (ch, eq) {
                ('<', false) => Than::Less,
                ('<', true) => Than::AtMost,
                ('>', false) => Than::More,
                ('>', true) => Than::AtLeast,
                _ => Than::Same,
            });
            words.push(String::new());
        } else {
            words.last_mut()?.push(ch);
        }
    }
    let turned = |t: Than| match t {
        Than::Less => Than::More,
        Than::AtMost => Than::AtLeast,
        Than::Same => Than::Same,
        Than::AtLeast => Than::AtMost,
        Than::More => Than::Less,
    };
    let w: Vec<&str> = words.iter().map(|w| w.trim()).collect();
    match (&w[..], &ops[..]) {
        ([a, b], [op]) => match (side(a), side(b)) {
            (Some(s), None) => Some(Test::Size(s, *op, amount(s, b)?)),
            (None, Some(s)) => Some(Test::Size(s, turned(*op), amount(s, a)?)),
            _ => None,
        },
        ([a, m, b], [p, q]) => {
            let s = side(m)?;
            Some(Test::All(vec![
                Test::Size(s, turned(*p), amount(s, a)?),
                Test::Size(s, *q, amount(s, b)?),
            ]))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditions() {
        let holds = |t: &str, w: f32, h: Option<f32>| {
            let (_, test) = parse(t);
            test.unwrap().holds(&Asked {
                width: Some(w),
                height: h,
                em: 10.0,
                rem: 16.0,
                property: &|n| (n == "--theme").then(|| " dark ".to_string()),
            })
        };
        for (t, want) in [
            ("(min-width: 400px)", Some(true)),
            ("(width > 40em)", Some(true)),
            ("(width >= 50em) and (height < 300px)", None),
            ("(width < 300px) and (height < 300px)", Some(false)),
            ("not (width < 300px)", Some(true)),
            ("(300px < width <= 500px)", Some(true)),
            ("(width < 300px) or (width > 400px)", Some(true)),
            ("(foo: bar)", None),
            ("style(--theme: dark)", Some(true)),
            ("style(--theme: light)", Some(false)),
            ("style(--other)", Some(false)),
            ("(width) and style(--theme)", Some(true)),
        ] {
            assert_eq!(holds(t, 500.0, None), want, "{t}");
        }
        assert_eq!(
            holds("(orientation: landscape)", 5.0, Some(2.0)),
            Some(true)
        );
        assert_eq!(holds("(aspect-ratio > 2/1)", 5.0, Some(2.0)), Some(true));
        let (name, t) = parse("card (width > 1px)");
        assert_eq!((name.as_deref(), t.is_some()), (Some("card"), true));
        assert_eq!(parse("not (width > 1px)").0, None);
        assert_eq!(parse("card").1, None);
    }
}
