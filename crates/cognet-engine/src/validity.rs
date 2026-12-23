//! Whether a form field's value is one its attributes allow ("constraint
//! validation" in the HTML standard), for submitting, for scripts and for
//! selectors like `:invalid`.

use crate::dom::{Document, NodeId};
use crate::forms::{self, ControlType};
use cognet_js::{regexp, string::JsStr};

/// What is wrong with a value; nothing when all are `false`. `tooLong`,
/// `tooShort` and `badInput` only concern what a person types, which Cognet
/// limits while typing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Validity {
    pub value_missing: bool,
    pub type_mismatch: bool,
    pub pattern_mismatch: bool,
    pub range_underflow: bool,
    pub range_overflow: bool,
    pub step_mismatch: bool,
    /// The page's script says so (`setCustomValidity`).
    pub custom: bool,
}

impl Validity {
    pub fn ok(&self) -> bool {
        *self == Validity::default()
    }
}

/// Whether the field takes part at all: not a plain button, hidden,
/// disabled or read-only.
pub fn applies(doc: &Document, node: NodeId) -> bool {
    use ControlType::*;
    match forms::control_type(doc, node) {
        None | Some(Hidden | Button | Reset) => return false,
        Some(Text | Password | TextArea) if forms::is_readonly(doc, node) => return false,
        _ => {}
    }
    let mut cur = doc.parent_element(node);
    while let Some(p) = cur {
        if doc.tag(p) == Some("datalist") {
            return false;
        }
        cur = doc.parent_element(p);
    }
    !forms::is_disabled(doc, node)
}

/// The `type` of a text field with values of a kind of their own.
fn kind(doc: &Document, node: NodeId) -> String {
    let el = doc.element(node).filter(|e| e.tag == "input");
    let kind = el.and_then(|e| e.attr("type")).unwrap_or("");
    kind.trim().to_ascii_lowercase()
}

pub fn check(doc: &Document, node: NodeId) -> Validity {
    let mut v = Validity {
        custom: doc.custom_errors.contains_key(&node),
        ..Default::default()
    };
    if !applies(doc, node) {
        return v;
    }
    let (Some(control), Some(el)) = (forms::control_type(doc, node), doc.element(node)) else {
        return v;
    };
    let value = forms::value(doc, node);
    let required = el.attr("required").is_some();
    v.value_missing = match control {
        ControlType::Checkbox => required && !forms::is_checked(doc, node),
        ControlType::Radio => {
            let group = forms::radio_group(doc, node);
            let asks = |&r: &NodeId| doc.element(r).is_some_and(|e| e.attr("required").is_some());
            (required || group.iter().any(asks))
                && !forms::is_checked(doc, node)
                && !group.iter().any(|&r| forms::is_checked(doc, r))
        }
        ControlType::Text
        | ControlType::Password
        | ControlType::TextArea
        | ControlType::Select
        | ControlType::File => required && value.is_empty(),
        _ => false,
    };
    if value.is_empty()
        || !matches!(
            control,
            ControlType::Text | ControlType::Password | ControlType::Range
        )
    {
        return v;
    }
    let kind = kind(doc, node);
    match kind.as_str() {
        "email" => {
            v.type_mismatch = if el.attr("multiple").is_some() {
                !value.split(',').all(|a| is_email(a.trim()))
            } else {
                !is_email(value.trim())
            }
        }
        "url" => v.type_mismatch = !is_address(value.trim()),
        _ => {}
    }
    if let Some(p) = el.attr("pattern") {
        let has_one = matches!(
            kind.as_str(),
            "" | "text" | "search" | "url" | "tel" | "email" | "password"
        );
        v.pattern_mismatch = has_one && !fits(p, &value);
    }
    if let Some(n) = number(&kind, &value) {
        let limit = |name: &str| el.attr(name).and_then(|a| number(&kind, a));
        let range = kind == "range";
        let min = limit("min").or(range.then_some(0.0));
        let max = limit("max").or(range.then_some(100.0));
        v.range_underflow = min.is_some_and(|m| n < m);
        v.range_overflow = max.is_some_and(|m| n > m);
        let from = step_base(doc, node);
        if let (false, Some(step), Some(from)) = (range, step(&kind, el.attr("step")), from) {
            let rest = ((n - from) / step).abs().fract();
            v.step_mismatch = rest.min(1.0 - rest) > 1e-7;
        }
    }
    v
}

/// Remember the values of number fields from node `from` on, as the page
/// has them before anyone types.
pub fn note_first_values(doc: &mut Document, from: usize) {
    for n in (from..doc.nodes.len()).map(NodeId) {
        if step_unit(&kind(doc, n)).is_some() {
            let value = doc.element(n).and_then(|e| e.attr("value"));
            let value = value.map(str::to_string);
            doc.first_values.insert(n, value);
        }
    }
}

/// Where steps are counted from: `min`, or the value the field came with.
/// `None` when a script made the field, so that isn't known.
pub fn step_base(doc: &Document, node: NodeId) -> Option<f64> {
    let kind = kind(doc, node);
    let min = doc.element(node)?.attr("min");
    if let Some(min) = min.and_then(|m| number(&kind, m)) {
        return Some(min);
    }
    let first = doc.first_values.get(&node)?.as_deref();
    let first = first.and_then(|v| number(&kind, v));
    // Weeks begin on a Monday, and 1970 didn't.
    let zero = if kind == "week" { -259_200_000.0 } else { 0.0 };
    Some(first.unwrap_or(zero))
}

/// What to tell the person, in the words other browsers use too.
pub fn message(doc: &Document, node: NodeId, v: Validity) -> String {
    let limit = |name: &str| {
        let el = doc.element(node);
        el.and_then(|e| e.attr(name)).unwrap_or("").to_string()
    };
    if v.custom {
        doc.custom_errors.get(&node).cloned().unwrap_or_default()
    } else if v.value_missing {
        match forms::control_type(doc, node) {
            Some(ControlType::Checkbox) => "Please check this box if you want to proceed.",
            Some(ControlType::Radio) => "Please select one of these options.",
            Some(ControlType::Select) => "Please select an item in the list.",
            Some(ControlType::File) => "Please select a file.",
            _ => "Please fill out this field.",
        }
        .to_string()
    } else if v.type_mismatch {
        if kind(doc, node) == "url" {
            "Please enter a URL.".to_string()
        } else {
            "Please enter an email address.".to_string()
        }
    } else if v.pattern_mismatch {
        "Please match the requested format.".to_string()
    } else if v.range_underflow {
        format!("Value must be greater than or equal to {}.", limit("min"))
    } else if v.range_overflow {
        format!("Value must be less than or equal to {}.", limit("max"))
    } else if v.step_mismatch {
        "Please enter a valid value.".to_string()
    } else {
        String::new()
    }
}

/// The regular expression in the HTML standard, by hand.
fn is_email(a: &str) -> bool {
    let Some((name, host)) = a.split_once('@') else {
        return false;
    };
    let in_name = |c: char| c.is_ascii_alphanumeric() || ".!#$%&'*+/=?^_`{|}~-".contains(c);
    let label = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    !name.is_empty() && name.chars().all(in_name) && host.split('.').all(label)
}

/// An absolute address: a scheme and something after it.
fn is_address(a: &str) -> bool {
    let Some((scheme, rest)) = a.split_once(':') else {
        return false;
    };
    let named = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    let with_host = ["http", "https", "ws", "wss", "ftp"]
        .iter()
        .any(|s| scheme.eq_ignore_ascii_case(s));
    let host = rest.trim_start_matches(['/', '\\']);
    let host = host.split(['/', '\\', '?', '#']).next().unwrap_or("");
    named && (!with_host || (!host.is_empty() && !host.contains([' ', '<', '>', '^', '|'])))
}

/// Whether the whole value matches the `pattern`. One that isn't a regular
/// expression asks for nothing, nor does one that takes too long.
fn fits(pattern: &str, value: &str) -> bool {
    let whole: JsStr = format!("^(?:{pattern})$").as_str().into();
    if regexp::check(&pattern.into(), &"v".into()).is_err() {
        return true;
    }
    let Ok(program) = regexp::compile(&whole, &"v".into()) else {
        return true;
    };
    let begun = std::time::Instant::now();
    let mut go_on = || begun.elapsed().as_millis() < 50;
    !matches!(program.exec(&value.into(), 0, &mut go_on), Ok(None))
}

/// The value as a number, for kinds that have an order: numbers as they
/// are, times in milliseconds, months as such.
pub fn number(kind: &str, value: &str) -> Option<f64> {
    let digits = |s: &str, n: usize| {
        (s.len() >= n && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse::<i64>().ok())
            .flatten()
    };
    let month = |s: &str| {
        let (y, m) = s.split_once('-')?;
        let (y, m) = (digits(y, 4)?, digits(m, 2)?);
        (y > 0 && (1..=12).contains(&m)).then_some((y, m))
    };
    let date = |s: &str| {
        let (ym, d) = s.rsplit_once('-')?;
        let (y, m) = month(ym)?;
        let d = digits(d, 2)?;
        (d >= 1 && d <= days_in(y, m)).then(|| days(y, m, d) as f64 * 86_400_000.0)
    };
    let time = |s: &str| {
        let mut parts = s.split(':');
        let (h, m) = (digits(parts.next()?, 2)?, digits(parts.next()?, 2)?);
        let s = match parts.next() {
            Some(s) if s.starts_with(|c: char| c.is_ascii_digit()) => s.parse::<f64>().ok()?,
            Some(_) => return None,
            None => 0.0,
        };
        (h < 24 && m < 60 && s < 60.0 && parts.next().is_none())
            .then(|| ((h * 60 + m) * 60_000) as f64 + s * 1000.0)
    };
    match kind {
        "number" | "range" => {
            let v = value.trim();
            let plain = |c: char| c.is_ascii_digit() || "+-.eE".contains(c);
            (!v.starts_with('+') && v.chars().all(plain))
                .then(|| v.parse::<f64>().ok())
                .flatten()
                .filter(|n| n.is_finite())
        }
        "date" => date(value),
        "month" => month(value).map(|(y, m)| ((y - 1970) * 12 + m - 1) as f64),
        "week" => {
            let (y, w) = value.split_once("-W")?;
            let (y, w) = (digits(y, 4)?, digits(w, 2)?);
            // Week 1 has the year's first Thursday.
            let fourth = days(y, 1, 4);
            let monday = fourth - (fourth + 3).rem_euclid(7);
            ((1..=53).contains(&w)).then(|| (monday + (w - 1) * 7) as f64 * 86_400_000.0)
        }
        "time" => time(value),
        "datetime-local" => {
            let (d, t) = value.split_once(['T', ' '])?;
            Some(date(d)? + time(t)?)
        }
        _ => None,
    }
}

/// What one `step` is of, and the usual step, for kinds that have steps.
fn step_unit(kind: &str) -> Option<(f64, f64)> {
    Some(match kind {
        "date" => (86_400_000.0, 1.0),
        "week" => (604_800_000.0, 1.0),
        "time" | "datetime-local" => (1000.0, 60.0),
        "number" | "range" | "month" => (1.0, 1.0),
        _ => return None,
    })
}

/// How far apart allowed values are; `None` for `step=any`.
pub fn step(kind: &str, step: Option<&str>) -> Option<f64> {
    let (unit, usual) = step_unit(kind)?;
    let step = step.map(str::trim);
    if step.is_some_and(|s| s.eq_ignore_ascii_case("any")) {
        return None;
    }
    let asked = step.and_then(|s| s.parse::<f64>().ok());
    Some(asked.filter(|s| *s > 0.0 && s.is_finite()).unwrap_or(usual) * unit)
}

/// Days since the first of January 1970.
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let of_era = y.rem_euclid(400);
    let of_year = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

fn days_in(y: i64, m: i64) -> i64 {
    match m {
        4 | 6 | 9 | 11 => 30,
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values() {
        assert!(is_email("a.b+c@example.co.uk") && is_email("a@b"));
        assert!(!is_email("a@") && !is_email("a b@c.d") && !is_email("a@-b.c"));
        assert!(is_address("https://x.y/z") && is_address("mailto:a"));
        assert!(!is_address("x.y") && !is_address("http://"));
        assert_eq!(number("date", "1970-01-02"), Some(86_400_000.0));
        assert_eq!(number("date", "2023-02-29"), None);
        assert_eq!(number("month", "1971-02"), Some(13.0));
        assert_eq!(number("time", "01:02:03.5"), Some(3_723_500.0));
        assert_eq!(number("week", "2026-W01"), number("date", "2025-12-29"));
        assert_eq!(number("number", "1e2"), Some(100.0));
        assert_eq!(number("number", "0x1"), None);
        assert!(fits("[a-z]{2}", "ab") && !fits("[a-z]{2}", "abc") && fits("(", "x"));
    }
}
