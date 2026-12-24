//! Lengths that need layout: what `calc()`, `min()`, `max()` and `clamp()`
//! come to when percentages are in them.
//!
//! `calc(100% - 40px)` is a straight line, a percentage plus pixels. Which
//! argument of `min(600px, 100% - 40px)` is the smallest depends on what the
//! percentage is of, so the function itself is kept until layout knows.

use std::fmt;

/// A length that depends on another one, `whole`: what its percentages are
/// of. `whole` is never negative.
#[derive(Clone, Debug, PartialEq)]
pub enum Math {
    /// `P% + Npx`.
    Line(f32, f32),
    Min(Vec<Math>),
    Max(Vec<Math>),
    /// `clamp(least, value, most)`: `least` wins over `most`.
    Clamp(Box<[Math; 3]>),
    /// Two or more, at most one of them a line (the last one).
    Sum(Vec<Math>),
    /// A number times one of the functions.
    Times(f32, Box<Math>),
}

impl Math {
    pub fn px(v: f32) -> Math {
        Math::Line(0.0, v)
    }

    pub fn resolve(&self, whole: f32) -> f32 {
        let each = |v: &[Math], from: f32, pick: fn(f32, f32) -> f32| {
            v.iter().map(|m| m.resolve(whole)).fold(from, pick)
        };
        match self {
            Math::Line(p, n) => whole * p / 100.0 + n,
            Math::Min(v) => each(v, f32::INFINITY, f32::min),
            Math::Max(v) => each(v, f32::NEG_INFINITY, f32::max),
            Math::Clamp(c) => {
                let [least, value, most] = c.as_ref();
                let v = value.resolve(whole).min(most.resolve(whole));
                v.max(least.resolve(whole))
            }
            Math::Sum(v) => each(v, 0.0, |a, b| a + b),
            Math::Times(k, m) => k * m.resolve(whole),
        }
    }

    /// `min()`, `max()` or `clamp()` of `args`, worked out now if the answer
    /// is the same for every `whole`. `None` for a wrong number of arguments.
    pub fn function(name: &str, mut args: Vec<Math>) -> Option<Math> {
        if args.is_empty() || (name == "clamp" && args.len() != 3) {
            return None;
        }
        let all = |f: fn(f32, f32) -> bool| {
            args.iter()
                .all(|a| matches!(a, Math::Line(p, n) if f(*p, *n)))
        };
        let (fixed, percentages) = (all(|p, _| p == 0.0), all(|_, n| n == 0.0));
        if args.len() == 1 {
            return args.pop();
        }
        let m = match name {
            "min" => Math::Min(args),
            "max" => Math::Max(args),
            _ => Math::Clamp(Box::new(args.try_into().ok()?)),
        };
        Some(if fixed {
            Math::px(m.resolve(0.0))
        } else if percentages {
            Math::Line(m.resolve(100.0), 0.0)
        } else {
            m
        })
    }

    pub fn plus(self, other: Math) -> Math {
        let terms = |m| match m {
            Math::Sum(v) => v,
            m => vec![m],
        };
        let mut sum = terms(self);
        let (mut pct, mut px) = match sum.last() {
            Some(Math::Line(p, n)) => (*p, *n),
            _ => (0.0, 0.0),
        };
        if matches!(sum.last(), Some(Math::Line(..))) {
            sum.pop();
        }
        for m in terms(other) {
            match m {
                Math::Line(p, n) => (pct, px) = (pct + p, px + n),
                m => sum.push(m),
            }
        }
        if sum.is_empty() || (pct, px) != (0.0, 0.0) {
            sum.push(Math::Line(pct, px));
        }
        match sum.len() {
            1 => sum.remove(0),
            _ => Math::Sum(sum),
        }
    }

    pub fn times(self, k: f32) -> Math {
        match self {
            Math::Line(p, n) => Math::Line(p * k, n * k),
            Math::Sum(v) => Math::Sum(v.into_iter().map(|m| m.times(k)).collect()),
            Math::Times(j, m) if j * k == 1.0 => *m,
            Math::Times(j, m) => Math::Times(j * k, m),
            m if k == 1.0 => m,
            m => Math::Times(k, Box::new(m)),
        }
    }

    /// The value as CSS, as it reads between the brackets of a function.
    fn inner(&self) -> String {
        let mut out = String::new();
        let mut add = |k: f32, what: &str| {
            let sign = match (out.is_empty(), k < 0.0) {
                (true, true) => "-",
                (true, false) => "",
                (false, true) => " - ",
                (false, false) => " + ",
            };
            out += &format!("{sign}{}{what}", number(k.abs()));
        };
        let list = |v: &[Math]| v.iter().map(Math::inner).collect::<Vec<_>>().join(", ");
        match self {
            Math::Line(p, n) => {
                if *p != 0.0 {
                    add(*p, "%");
                }
                if *n != 0.0 || *p == 0.0 {
                    add(*n, "px");
                }
            }
            Math::Min(v) => out = format!("min({})", list(v)),
            Math::Max(v) => out = format!("max({})", list(v)),
            Math::Clamp(c) => out = format!("clamp({})", list(c.as_ref())),
            Math::Times(k, m) => add(*k, &format!(" * {}", m.inner())),
            Math::Sum(v) => {
                let mut terms: Vec<String> = v.iter().map(Math::inner).collect();
                // `100% - 2 * max(…)` rather than `-2 * max(…) + 100%`.
                if terms[0].starts_with('-') && matches!(v.last(), Some(Math::Line(..))) {
                    terms.rotate_right(1);
                }
                for t in terms {
                    out += &match t.strip_prefix("-1 * ").or(t.strip_prefix('-')) {
                        _ if out.is_empty() => t,
                        Some(rest) => format!(" - {rest}"),
                        None => format!(" + {t}"),
                    };
                }
            }
        }
        out
    }
}

/// The value as CSS, which [`super::values::parse_length`] reads back.
impl fmt::Display for Math {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let text = self.inner();
        match self {
            Math::Line(p, n) if *p != 0.0 && *n != 0.0 => write!(f, "calc({text})"),
            Math::Sum(_) | Math::Times(..) => write!(f, "calc({text})"),
            _ => f.write_str(&text),
        }
    }
}

/// A number with at most four decimals.
pub fn number(v: f32) -> String {
    let r = (v * 10000.0).round() / 10000.0;
    if r.fract() == 0.0 {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::values::{parse_length, Length};

    fn math(css: &str) -> Math {
        match parse_length(css) {
            Some(Length::Math(m)) => (*m).clone(),
            other => panic!("{css} is {other:?}"),
        }
    }

    #[test]
    fn functions_wait_for_what_their_percentages_are_of() {
        for (css, at_1000, at_200) in [
            ("min(600px, 100% - 40px)", 600.0, 160.0),
            ("min(600px,100% - 40px)", 600.0, 160.0),
            ("min(600px, calc(100% - 40px))", 600.0, 160.0),
            ("min(600px, 50%)", 500.0, 100.0),
            ("max(300px, 50%, 10% + 20px)", 500.0, 300.0),
            ("clamp(200px, 50% - 10px, 400px)", 400.0, 200.0),
            // The least wins when the two ends cross.
            ("clamp(300px, 50%, 100px)", 300.0, 300.0),
            (
                "max(100px, min(700px, 100% - 2 * clamp(20px, 5%, 60px)))",
                700.0,
                160.0,
            ),
            ("calc(min(600px, 100%) - 40px)", 560.0, 160.0),
            ("calc(100% - max(20px, 5%))", 950.0, 180.0),
            ("calc((min(600px, 100%) + 10%) / 2)", 350.0, 110.0),
            ("calc(-2 * min(10px, 5%))", -20.0, -20.0),
        ] {
            let m = math(css);
            assert_eq!(m.resolve(1000.0), at_1000, "{css} of 1000px");
            assert_eq!(m.resolve(200.0), at_200, "{css} of 200px");
            // What it is written as means the same.
            assert_eq!(math(&m.to_string()), m, "{css} as {m}");
        }
    }

    #[test]
    fn what_does_not_need_layout_is_worked_out() {
        for (css, length) in [
            ("min(10px, 20px)", Length::Px(10.0)),
            ("max(10%, 20%)", Length::Percent(20.0)),
            ("clamp(10%, 5%, 20%)", Length::Percent(10.0)),
            ("min(100% - 40px)", Length::Calc(100.0, -40.0)),
            ("calc(100% - 100% + 3px)", Length::Px(3.0)),
        ] {
            assert_eq!(parse_length(css), Some(length), "{css}");
        }
        for wrong in [
            "min()",
            "min(10px 5%)",
            "min(10px, 5%",
            "clamp(10px, 5%)",
            "min(10px, 5)",
            "min(10px, 5% -2px)",
            "calc(5% * 2px)",
            // The size of `em` is not known here.
            "min(2em, 5%)",
            "minmax(10px, 5%)",
        ] {
            assert_eq!(parse_length(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn written_as_css() {
        for (css, text) in [
            ("min(600px,100% - 40px)", "min(600px, 100% - 40px)"),
            ("min(600px, calc(100% / 3))", "min(600px, 33.3333%)"),
            (
                "calc(100% - 40px - max(20px, 5%))",
                "calc(100% - 40px - max(20px, 5%))",
            ),
            (
                "calc(min(9px, 5%) - 2 * max(20px, 5%))",
                "calc(min(9px, 5%) - 2 * max(20px, 5%))",
            ),
            (
                "min(9px, 100% - 2 * clamp(20px, 5%, 60px))",
                "min(9px, 100% - 2 * clamp(20px, 5%, 60px))",
            ),
            ("calc(-1 * min(9px, 5%))", "calc(-1 * min(9px, 5%))"),
        ] {
            assert_eq!(math(css).to_string(), text);
        }
        assert_eq!(Math::Line(50.0, -10.0).to_string(), "calc(50% - 10px)");
        assert_eq!(Math::Line(0.0, 0.0).to_string(), "0px");
    }
}
