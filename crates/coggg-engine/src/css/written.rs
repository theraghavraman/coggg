//! Declarations as scripts read and write them (`element.style`): the text
//! of an attribute or rule as a list of declarations, and values in the one
//! way every browser writes them (CSSOM).

use super::values::{parse_color, split_components, Color};
use super::{expand_shorthand, parse_declaration_block, Declaration};
use crate::style::visual::number;
use crate::style::{accepts, knows_property, longhands};
use std::cell::RefCell;
use std::collections::HashMap;

/// One declaration of a block. A shorthand stays one as long as nothing it
/// sets is set otherwise.
#[derive(Clone, Debug, PartialEq)]
struct One {
    name: String,
    value: String,
    important: bool,
}

/// A block of declarations.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    all: Vec<One>,
}

/// Blocks by their texts. Scripts read and write those of the same elements
/// again and again.
#[derive(Default)]
struct Lately {
    new: HashMap<String, Block>,
    old: HashMap<String, Block>,
    /// How long the texts in `new` are.
    size: usize,
}

/// How long the texts of [`Lately`] may be, twice.
const MOST_LATELY: usize = 256 * 1024;

thread_local! {
    static LATELY: RefCell<Lately> = RefCell::default();
}

impl Lately {
    fn find(&mut self, text: &str) -> Option<Block> {
        if let Some(b) = self.new.get(text) {
            return Some(b.clone());
        }
        let b = self.old.remove(text)?;
        self.keep(text, &b);
        Some(b)
    }

    fn keep(&mut self, text: &str, b: &Block) {
        if text.len() > MOST_LATELY / 16 {
            return;
        }
        self.size += text.len();
        if self.size > MOST_LATELY {
            self.old = std::mem::take(&mut self.new);
            self.size = text.len();
        }
        self.new.insert(text.to_string(), b.clone());
    }
}

fn plain(name: &str, value: &str) -> Declaration {
    Declaration {
        property: name.to_string(),
        value: value.to_string(),
        important: false,
        line: 0,
        shorthand: None,
    }
}

/// What a declaration sets, by itself or as a shorthand.
fn parts(o: &One) -> Vec<(String, String)> {
    if o.name.starts_with("--") {
        return vec![(o.name.clone(), o.value.clone())];
    }
    if o.value.to_ascii_lowercase().contains("var(") {
        // Unknown until it is used on an element.
        return match longhands(&o.name) {
            Some(l) => l.into_iter().map(|n| (n, String::new())).collect(),
            None => vec![(o.name.clone(), o.value.clone())],
        };
    }
    let list = expand_shorthand(plain(&o.name, &o.value));
    list.into_iter().map(|d| (d.property, d.value)).collect()
}

/// Whether a value ends where its text does. With a `;` in it, what follows
/// would be another declaration once the text is read again, and `!` begins
/// what a script says apart from the value.
fn is_one_value(value: &str) -> bool {
    let mut open: Vec<u8> = Vec::new();
    let b = value.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let close = open.last().copied();
        match b[i] {
            b'\\' => i += 1,
            q if matches!(close, Some(b'"' | b'\'')) => {
                if close == Some(q) {
                    open.pop();
                } else if q == b'\n' {
                    return false;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => match value[i + 2..].find("*/") {
                Some(n) => i += n + 3,
                None => return true,
            },
            q @ (b'"' | b'\'') => open.push(q),
            b'(' => open.push(b')'),
            b'[' => open.push(b']'),
            b'{' => open.push(b'}'),
            c @ (b')' | b']' | b'}') => {
                if open.pop() != Some(c) {
                    return false;
                }
            }
            b';' | b'!' if open.is_empty() => return false,
            _ => {}
        }
        i += 1;
    }
    true
}

/// Names that are written another way in the block.
fn proper(name: &str) -> String {
    if name.starts_with("--") {
        return name.to_string();
    }
    let lower = name.to_ascii_lowercase();
    match longhands(&lower) {
        // `-webkit-transform` is `transform`; `margin-inline-start` stays.
        Some(l) if l.len() == 1 && lower.starts_with("-webkit-") => l[0].clone(),
        _ => lower,
    }
}

impl Block {
    pub fn parse(text: &str) -> Block {
        LATELY.with(|l| {
            let mut l = l.borrow_mut();
            if let Some(b) = l.find(text) {
                return b;
            }
            let b = Block::read(text);
            l.keep(text, &b);
            b
        })
    }

    /// The text of declarations with a property set in them; `None` if that
    /// changes nothing.
    pub fn with(text: &str, name: &str, value: &str, important: bool) -> Option<String> {
        let mut b = Block::parse(text);
        if !b.set(name, value, important) {
            return None;
        }
        let (text, whole) = b.write();
        // Whoever moves something asks for this text again in a moment. It
        // is read as this block, if what was set is something that is kept.
        let name = proper(name);
        let one = b.all.iter().find(|o| o.name == name);
        if whole
            && one.is_none_or(|o| match knows_property(&o.name) {
                true => accepts(&o.name, &o.value),
                // Comments are left out where a text is read.
                false => !o.value.contains("/*"),
            })
        {
            LATELY.with(|l| l.borrow_mut().keep(&text, &b));
        }
        Some(text)
    }

    fn read(text: &str) -> Block {
        let mut b = Block::default();
        // Whole declarations, before shorthands are taken apart.
        for (name, value, important) in raw(text) {
            let known = name.starts_with("--") || knows_property(&name);
            if known && !name.starts_with("--") && !accepts(&name, &value) {
                continue;
            }
            b.put(&name, &value, important);
        }
        b
    }

    fn put(&mut self, name: &str, value: &str, important: bool) {
        let name = proper(name);
        let new = One {
            value: canonical(&name, value),
            name,
            important,
        };
        let sets: Vec<String> = parts(&new).into_iter().map(|p| p.0).collect();
        // The same again keeps its place, if nothing after it matters.
        if let Some(o) = self.all.iter_mut().find(|o| o.name == new.name) {
            *o = new;
            let name = o.name.clone();
            let mut after = false;
            self.all.retain(|x| {
                let me = x.name == name;
                let covered = after && parts(x).iter().all(|p| sets.contains(&p.0));
                after |= me;
                me || !covered
            });
            return;
        }
        self.clear(&sets);
        self.all.push(new);
    }

    /// Take these longhands out, and shorthands apart that set others too.
    fn clear(&mut self, names: &[String]) {
        let mut out = Vec::with_capacity(self.all.len());
        for o in self.all.drain(..) {
            let own = parts(&o);
            if !own.iter().any(|p| names.contains(&p.0)) {
                out.push(o);
                continue;
            }
            for (n, v) in own.into_iter().filter(|p| !names.contains(&p.0)) {
                if !v.is_empty() {
                    out.push(One {
                        value: canonical(&n, &v),
                        name: n,
                        important: o.important,
                    });
                }
            }
        }
        self.all = out;
    }

    /// Set a property; an empty value takes it out. Returns whether
    /// anything has changed.
    pub fn set(&mut self, name: &str, value: &str, important: bool) -> bool {
        let before = self.clone();
        let value = value.trim();
        if value.is_empty() {
            self.remove(name);
        } else if is_one_value(value) {
            self.put(name, value, important);
        }
        *self != before
    }

    pub fn remove(&mut self, name: &str) {
        let name = proper(name);
        self.all.retain(|o| o.name != name);
        let own = longhands(&name).unwrap_or(vec![name]);
        self.clear(&own);
    }

    /// The value of a longhand, and whether it is important.
    fn longhand(&self, name: &str) -> Option<(String, bool)> {
        self.all.iter().rev().find_map(|o| {
            if o.name == name {
                return Some((o.value.clone(), o.important));
            }
            // Only shorthands are worth taking apart.
            longhands(&o.name).filter(|l| l.iter().any(|n| n == name))?;
            let v = parts(o).into_iter().find(|p| p.0 == name)?;
            Some((canonical(name, &v.1), o.important))
        })
    }

    pub fn get(&self, name: &str) -> String {
        let name = proper(name);
        if let Some(o) = self.all.iter().find(|o| o.name == name) {
            return o.value.clone();
        }
        let Some(own) = longhands(&name) else {
            return self.longhand(&name).map_or(String::new(), |v| v.0);
        };
        let Some(all) = own
            .iter()
            .map(|n| self.longhand(n))
            .collect::<Option<Vec<_>>>()
        else {
            return String::new();
        };
        if all.iter().any(|v| v.1 != all[0].1 || v.0.is_empty()) {
            return String::new();
        }
        let values: Vec<String> = all.into_iter().map(|v| v.0).collect();
        together(&name, &values).unwrap_or_default()
    }

    pub fn important(&self, name: &str) -> bool {
        let name = proper(name);
        let own = longhands(&name).unwrap_or(vec![name]);
        own.iter().all(|n| self.longhand(n).is_some_and(|v| v.1))
    }

    /// The longhands it sets, in order.
    pub fn names(&self) -> Vec<String> {
        self.all.iter().flat_map(parts).map(|p| p.0).collect()
    }

    pub fn text(&self) -> String {
        self.write().0
    }

    /// The text, and whether each declaration is in it as it is here.
    fn write(&self) -> (String, bool) {
        let mut out: Vec<String> = Vec::new();
        let mut done: Vec<&str> = Vec::new();
        for o in &self.all {
            if done.contains(&o.name.as_str()) {
                continue;
            }
            let bang = if o.important { " !important" } else { "" };
            // Four sides that are all there become one again.
            let sides = SIDED.iter().find(|(_, l)| l.contains(&o.name.as_str()));
            if let Some((short, l)) = sides {
                let all = l.iter().map(|n| self.all.iter().find(|x| x.name == *n));
                if let Some(all) = all.collect::<Option<Vec<_>>>() {
                    let same = all.iter().all(|x| x.important == o.important);
                    let values: Vec<String> = all.iter().map(|x| x.value.clone()).collect();
                    if let Some(v) = together(short, &values).filter(|_| same) {
                        out.push(format!("{short}: {v}{bang};"));
                        done.extend(l);
                        continue;
                    }
                }
            }
            out.push(format!("{}: {}{bang};", o.name, o.value));
        }
        (out.join(" "), done.is_empty())
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }
}

const SIDED: [(&str, [&str; 4]); 7] = [
    (
        "margin",
        ["margin-top", "margin-right", "margin-bottom", "margin-left"],
    ),
    (
        "padding",
        [
            "padding-top",
            "padding-right",
            "padding-bottom",
            "padding-left",
        ],
    ),
    ("inset", ["top", "right", "bottom", "left"]),
    (
        "border-radius",
        [
            "border-top-left-radius",
            "border-top-right-radius",
            "border-bottom-right-radius",
            "border-bottom-left-radius",
        ],
    ),
    (
        "border-width",
        [
            "border-top-width",
            "border-right-width",
            "border-bottom-width",
            "border-left-width",
        ],
    ),
    (
        "border-style",
        [
            "border-top-style",
            "border-right-style",
            "border-bottom-style",
            "border-left-style",
        ],
    ),
    (
        "border-color",
        [
            "border-top-color",
            "border-right-color",
            "border-bottom-color",
            "border-left-color",
        ],
    ),
];

/// The value of a shorthand made of those of its longhands.
/// A shorthand as one value, from the values of its longhands in order.
pub fn shorthand_text(name: &str, v: &[String]) -> Option<String> {
    together(name, v)
}

fn together(name: &str, v: &[String]) -> Option<String> {
    let wide = |t: &str| {
        matches!(
            t,
            "inherit" | "initial" | "unset" | "revert" | "revert-layer"
        )
    };
    if v.iter().any(|x| wide(x)) {
        return v.iter().all(|x| *x == v[0]).then(|| v[0].clone());
    }
    let four = |v: &[String]| {
        let n = if v[3] != v[1] {
            4
        } else if v[2] != v[0] {
            3
        } else if v[1] != v[0] {
            2
        } else {
            1
        };
        v[..n].join(" ")
    };
    let without = |v: &[String], usual: &[&str]| {
        let l: Vec<&str> = v
            .iter()
            .zip(usual)
            .filter(|(v, u)| v != u)
            .map(|(v, _)| v.as_str())
            .collect();
        if l.is_empty() {
            usual[usual.len() - 1].to_string()
        } else {
            l.join(" ")
        }
    };
    Some(match (name, v.len()) {
        ("border-radius", 4) => {
            // Each may have a second radius.
            let split: Vec<Vec<&str>> = v.iter().map(|x| x.split(' ').collect()).collect();
            let of = |i: usize| -> Vec<String> {
                let at =
                    |s: &Vec<&str>| s.get(i).or(s.first()).copied().unwrap_or("0px").to_string();
                split.iter().map(at).collect()
            };
            let (a, b) = (four(&of(0)), four(&of(1)));
            if a == b {
                a
            } else {
                format!("{a} / {b}")
            }
        }
        (_, 4) if SIDED.iter().any(|s| s.0 == name) => four(v),
        (
            "gap"
            | "overflow"
            | "contain-intrinsic-size"
            | "place-content"
            | "place-items"
            | "place-self"
            | "margin-inline"
            | "margin-block"
            | "padding-inline"
            | "padding-block"
            | "inset-inline"
            | "inset-block",
            2,
        ) => {
            if v[0] == v[1] {
                v[0].clone()
            } else {
                v.join(" ")
            }
        }
        ("flex", 3) => match (v[0].as_str(), v[1].as_str(), v[2].as_str()) {
            ("0", "0", "auto") => "none".into(),
            _ => v.join(" "),
        },
        ("flex-flow", 2) => without(v, &["row", "nowrap"]).replace("nowrap", {
            if v[0] == "row" {
                "row"
            } else {
                "nowrap"
            }
        }),
        (
            "border-top" | "border-right" | "border-bottom" | "border-left" | "column-rule"
            | "outline",
            3,
        ) => without(v, &["medium", "none", "currentcolor"]).replace("currentcolor", "medium"),
        ("border", 12) => {
            let side = &v[..3];
            if !v.chunks(3).all(|c| c == side) {
                return None;
            }
            without(side, &["medium", "none", "currentcolor"]).replace("currentcolor", "medium")
        }
        ("columns", 2) => without(v, &["auto", "auto"]),
        ("text-decoration", 4) => {
            let kept: Vec<&str> = v
                .iter()
                .zip(["none", "solid", "currentcolor", "auto"])
                .filter(|(x, usual)| x.as_str() != *usual)
                .map(|(x, _)| x.as_str())
                .collect();
            if kept.is_empty() {
                "none".into()
            } else {
                kept.join(" ")
            }
        }
        ("grid-row" | "grid-column", 2) => {
            if v[0] == v[1] || v[1] == "auto" {
                v[0].clone()
            } else {
                v.join(" / ")
            }
        }
        ("grid-area", 4) => {
            let mut l = v.to_vec();
            while l.len() > 1 && l.last().is_some_and(|x| x == "auto") {
                l.pop();
            }
            l.join(" / ")
        }
        ("white-space", 2) => match (v[0].as_str(), v[1].as_str()) {
            ("collapse", "wrap") => "normal".into(),
            ("collapse", "nowrap") => "nowrap".into(),
            ("preserve", "nowrap") => "pre".into(),
            ("preserve", "wrap") => "pre-wrap".into(),
            ("preserve-breaks", "wrap") => "pre-line".into(),
            (a, "wrap") => a.into(),
            (a, b) => format!("{a} {b}"),
        },
        ("text-wrap", 2) => match (v[0].as_str(), v[1].as_str()) {
            (a, "auto") => a.into(),
            ("wrap", b) => b.into(),
            (a, b) => format!("{a} {b}"),
        },
        ("container", 2) => {
            if v[1] == "normal" {
                v[0].clone()
            } else {
                v.join(" / ")
            }
        }
        _ => return None,
    })
}

fn raw(text: &str) -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    // Comments and brackets are the parser's business: it is asked for each
    // piece, and only told not to take shorthands apart.
    for piece in pieces(&super::strip_comments(text)) {
        let Some((name, value)) = piece.split_once(':') else {
            continue;
        };
        let name = name.trim();
        let name = if name.starts_with("--") {
            name.to_string()
        } else {
            name.to_ascii_lowercase()
        };
        if name.is_empty() || name.contains(char::is_whitespace) {
            continue;
        }
        let mut value = value.trim().to_string();
        let mut important = false;
        if let Some(bang) = value.rfind('!') {
            if value[bang + 1..].trim().eq_ignore_ascii_case("important") {
                important = true;
                value = value[..bang].trim().to_string();
            }
        }
        if value.is_empty() || parse_declaration_block(&piece, 1).is_empty() {
            continue;
        }
        out.push((name, value, important));
    }
    out
}

/// Split at semicolons that aren't in brackets or strings.
fn pieces(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let (mut depth, mut quote, mut skip) = (0i32, None, false);
    for c in text.chars() {
        if skip {
            skip = false;
        } else if c == '\\' {
            skip = true;
        } else if let Some(q) = quote {
            if c == q || c == '\n' {
                quote = None;
            }
        } else {
            match c {
                '"' | '\'' => quote = Some(c),
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                ';' if depth <= 0 => {
                    out.push(String::new());
                    continue;
                }
                _ => {}
            }
        }
        if let Some(l) = out.last_mut() {
            l.push(c);
        }
    }
    out
}

// ------------------------------------------------------------------- values

/// Properties whose words are names that pages make up.
fn keeps_case(name: &str) -> bool {
    matches!(
        name,
        "animation-name"
            | "animation"
            | "transition-property"
            | "transition"
            | "container-name"
            | "container"
            | "font-family"
            | "font"
            | "will-change"
            | "counter-reset"
            | "counter-increment"
            | "counter-set"
            | "list-style-type"
            | "list-style"
            | "view-transition-name"
            | "anchor-name"
            | "position-anchor"
            | "content"
            | "quotes"
            | "page"
            | "src"
    ) || name.starts_with("grid")
}

/// Properties in which a bare 0 is a number, not a length.
fn takes_numbers(name: &str) -> bool {
    matches!(
        name,
        "opacity"
            | "z-index"
            | "order"
            | "flex"
            | "flex-grow"
            | "flex-shrink"
            | "line-height"
            | "font-weight"
            | "font"
            | "orphans"
            | "widows"
            | "scale"
            | "rotate"
            | "animation"
            | "animation-iteration-count"
            | "animation-timing-function"
            | "transition"
            | "transition-timing-function"
            | "column-count"
            | "columns"
            | "tab-size"
            | "aspect-ratio"
            | "zoom"
            | "content"
            | "counter-reset"
            | "counter-increment"
            | "counter-set"
            | "font-size-adjust"
            | "font-variation-settings"
            | "font-feature-settings"
            | "initial-letter"
            | "math-depth"
            | "shape-image-threshold"
            | "fill-opacity"
            | "stroke-opacity"
            | "stop-opacity"
            | "flood-opacity"
            | "stroke-miterlimit"
            | "stroke-width"
            | "stroke-dasharray"
            | "stroke-dashoffset"
            | "baseline-shift"
            | "mask-border"
            | "border-image"
            | "border-image-slice"
            | "border-image-width"
            | "border-image-outset"
            | "line-clamp"
            | "-webkit-line-clamp"
            | "grid-row"
            | "grid-column"
            | "grid-area"
            | "color"
    ) || name.starts_with("grid-row-")
        || name.starts_with("grid-column-")
}

/// Functions whose bare 0 is a length, whatever the property.
fn length_function(name: &str) -> bool {
    matches!(
        name,
        "translate"
            | "translatex"
            | "translatey"
            | "translatez"
            | "translate3d"
            | "perspective"
            | "inset"
            | "circle"
            | "ellipse"
            | "polygon"
            | "blur"
            | "drop-shadow"
            | "minmax"
            | "fit-content"
            | "xywh"
            | "rect"
    )
}

fn number_function(name: &str) -> bool {
    name.starts_with("scale")
        || name.starts_with("matrix")
        || name.starts_with("rotate")
        || matches!(
            name,
            "rgb"
                | "rgba"
                | "hsl"
                | "hsla"
                | "hwb"
                | "lab"
                | "lch"
                | "oklab"
                | "oklch"
                | "color"
                | "color-mix"
                | "brightness"
                | "contrast"
                | "grayscale"
                | "invert"
                | "opacity"
                | "saturate"
                | "sepia"
                | "cubic-bezier"
                | "steps"
                | "linear"
                | "calc"
                | "min"
                | "max"
                | "clamp"
                | "path"
                | "hue-rotate"
                | "skew"
                | "skewx"
                | "skewy"
                | "repeat"
                | "counter"
                | "counters"
                | "sign"
                | "abs"
                | "round"
                | "mod"
                | "rem"
                | "pow"
                | "sqrt"
                | "hypot"
                | "log"
                | "exp"
                | "sin"
                | "cos"
                | "tan"
                | "asin"
                | "acos"
                | "atan"
                | "atan2"
                | "progress"
        )
}

fn color_text(c: Color) -> String {
    crate::animate::color_css(c)
}

const MATH: [&str; 6] = ["calc", "min", "max", "clamp", "-webkit-calc", "round"];

/// A value as browsers write it back.
pub fn canonical(name: &str, value: &str) -> String {
    let value = value.trim();
    if name.starts_with("--") || value.to_ascii_lowercase().contains("var(") {
        return value.to_string();
    }
    let lower = value.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "inherit" | "initial" | "unset" | "revert" | "revert-layer" | "none" | "auto" | "normal"
    ) {
        return lower;
    }
    // The commonest of all: a length.
    let context = Context {
        numbers: takes_numbers(name),
        case: keeps_case(name),
    };
    let text = rewrite(value, &context);
    match name {
        "box-shadow" | "text-shadow" => shadows(&text),
        "filter" | "backdrop-filter" => text,
        _ => text,
    }
}

/// Colours come first in shadows.
fn shadows(text: &str) -> String {
    let one = |t: &str| {
        let l = split_components(t);
        let is_len = |w: &str| {
            w.starts_with(|c: char| c.is_ascii_digit() || ".+-".contains(c))
                || w.starts_with("calc(")
        };
        let color = l.iter().filter(|w| !is_len(w) && *w != "inset");
        let lens = l.iter().filter(|w| is_len(w));
        let inset = l.iter().filter(|w| *w == "inset");
        let all: Vec<&str> = color.chain(lens).chain(inset).map(String::as_str).collect();
        all.join(" ")
    };
    crate::style::visual::commas(text)
        .into_iter()
        .map(one)
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Clone, Copy)]
struct Context {
    numbers: bool,
    case: bool,
}

fn rewrite(value: &str, cx: &Context) -> String {
    let chars: Vec<char> = value.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    // A space is written only between two things, not beside brackets.
    let mut gap = false;
    let put = |out: &mut String, gap: &mut bool, t: &str| {
        if *gap && !out.is_empty() && !out.ends_with(['(', '[', ' ']) {
            out.push(' ');
        }
        *gap = false;
        out.push_str(t);
    };
    while i < chars.len() {
        let c = chars[i];
        match c {
            c if c.is_whitespace() => {
                gap = true;
                i += 1;
            }
            '"' | '\'' => {
                let mut t = String::new();
                i += 1;
                while i < chars.len() && chars[i] != c {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        t.push('\\');
                        i += 1;
                    } else if chars[i] == '"' {
                        t.push('\\');
                    }
                    t.push(chars[i]);
                    i += 1;
                }
                i += 1;
                put(&mut out, &mut gap, &format!("\"{t}\""));
            }
            ',' => {
                gap = false;
                out.push_str(", ");
                i += 1;
            }
            '/' => {
                gap = true;
                put(&mut out, &mut gap, "/");
                gap = true;
                i += 1;
            }
            ')' | ']' => {
                gap = false;
                out.push(c);
                i += 1;
                gap = gap || i < chars.len() && !matches!(chars[i], ',' | ')' | ']');
            }
            '[' => {
                put(&mut out, &mut gap, "[");
                i += 1;
            }
            '#' => {
                let from = i;
                i += 1;
                while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '-') {
                    i += 1;
                }
                let t: String = chars[from..i].iter().collect();
                let shown = parse_color(&t).map_or(t, color_text);
                put(&mut out, &mut gap, &shown);
            }
            _ if c.is_ascii_digit()
                || c == '.'
                || (matches!(c, '+' | '-')
                    && chars
                        .get(i + 1)
                        .is_some_and(|n| n.is_ascii_digit() || *n == '.')) =>
            {
                let from = i;
                i += 1;
                let mut e = false;
                while i < chars.len() {
                    let n = chars[i];
                    let exp = !e
                        && matches!(n, 'e' | 'E')
                        && chars.get(i + 1).is_some_and(|d| {
                            d.is_ascii_digit()
                                || (matches!(d, '+' | '-')
                                    && chars.get(i + 2).is_some_and(|d| d.is_ascii_digit()))
                        });
                    if n.is_ascii_digit() || n == '.' {
                        i += 1;
                    } else if exp {
                        e = true;
                        i += 2;
                    } else {
                        break;
                    }
                }
                let num: String = chars[from..i].iter().collect();
                let from = i;
                while i < chars.len() && (chars[i].is_ascii_alphabetic() || chars[i] == '%') {
                    i += 1;
                }
                let unit: String = chars[from..i].iter().collect();
                let unit = unit.to_ascii_lowercase();
                let v = num.parse::<f32>().unwrap_or(0.0);
                let mut t = number(v);
                if unit == "q" {
                    t.push('Q');
                } else {
                    t.push_str(&unit);
                }
                if unit.is_empty() && v == 0.0 && !cx.numbers {
                    t = "0px".into();
                }
                put(&mut out, &mut gap, &t);
            }
            _ => {
                let from = i;
                while i < chars.len() {
                    let n = chars[i];
                    if n == '\\' {
                        i += 2;
                        continue;
                    }
                    if n.is_whitespace()
                        || matches!(n, ',' | '/' | '(' | ')' | '[' | ']' | '"' | '\'')
                    {
                        break;
                    }
                    i += 1;
                }
                let i2 = i.min(chars.len());
                let word: String = chars[from..i2].iter().collect();
                i = i2;
                let lower = word.to_ascii_lowercase();
                if chars.get(i) == Some(&'(') {
                    let Some(end) = close(&chars, i) else {
                        put(&mut out, &mut gap, &word);
                        out.push('(');
                        i += 1;
                        continue;
                    };
                    let inner: String = chars[i + 1..end].iter().collect();
                    i = end + 1;
                    let t = function(&lower, &word, &inner, cx);
                    put(&mut out, &mut gap, &t);
                    gap = i < chars.len() && !matches!(chars[i], ',' | ')' | ']');
                } else {
                    if from == i {
                        // Something odd: as it is.
                        i += 1;
                        put(&mut out, &mut gap, &chars[from].to_string());
                        continue;
                    }
                    let shown = if cx.case && !known_word(&lower) {
                        word
                    } else {
                        lower
                    };
                    put(&mut out, &mut gap, &shown);
                }
            }
        }
    }
    out.trim().to_string()
}

/// Words that mean something among made-up names.
fn known_word(w: &str) -> bool {
    matches!(
        w,
        "none"
            | "auto"
            | "span"
            | "all"
            | "normal"
            | "infinite"
            | "ease"
            | "linear"
            | "ease-in"
            | "ease-out"
            | "ease-in-out"
            | "step-start"
            | "step-end"
            | "forwards"
            | "backwards"
            | "both"
            | "paused"
            | "running"
            | "reverse"
            | "alternate"
            | "alternate-reverse"
            | "min-content"
            | "max-content"
            | "fit-content"
            | "auto-fill"
            | "auto-fit"
            | "subgrid"
            | "dense"
            | "row"
            | "column"
            | "disc"
            | "circle"
            | "square"
            | "decimal"
            | "inside"
            | "outside"
            | "bold"
            | "italic"
            | "bolder"
            | "lighter"
            | "oblique"
            | "small-caps"
            | "serif"
            | "sans-serif"
            | "monospace"
            | "cursive"
            | "fantasy"
            | "system-ui"
            | "open-quote"
            | "close-quote"
            | "no-open-quote"
            | "no-close-quote"
            | "size"
            | "inline-size"
            | "allow-discrete"
    )
}

fn close(chars: &[char], open: usize) -> Option<usize> {
    let mut depth = 0;
    let mut quote = None;
    let mut i = open;
    while i < chars.len() {
        let c = chars[i];
        match quote {
            _ if c == '\\' => i += 1,
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None => match c {
                '"' | '\'' => quote = Some(c),
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            },
        }
        i += 1;
    }
    None
}

fn function(lower: &str, word: &str, inner: &str, cx: &Context) -> String {
    if lower == "url" || lower == "src" {
        let t = inner.trim();
        let t = t
            .strip_prefix(['"', '\''])
            .and_then(|t| t.strip_suffix(['"', '\'']))
            .unwrap_or(t);
        return format!("{lower}(\"{}\")", t.replace('"', "\\\""));
    }
    if matches!(lower, "rgb" | "rgba" | "hsl" | "hsla" | "hwb") {
        let whole = format!("{lower}({inner})");
        let simple = !inner.to_ascii_lowercase().contains("from ") && !inner.contains("none");
        if let Some(c) = parse_color(&whole).filter(|_| simple) {
            return color_text(c);
        }
    }
    if MATH.contains(&lower) {
        return math(lower, inner, cx);
    }
    let own = Context {
        numbers: number_function(lower) || (cx.numbers && !length_function(lower)),
        ..*cx
    };
    let named = if cx.case { word } else { lower };
    // The names functions are known by.
    let named = match lower {
        "translatex" => "translateX",
        "translatey" => "translateY",
        "translatez" => "translateZ",
        "scalex" => "scaleX",
        "scaley" => "scaleY",
        "scalez" => "scaleZ",
        "rotatex" => "rotateX",
        "rotatey" => "rotateY",
        "rotatez" => "rotateZ",
        "skewx" => "skewX",
        "skewy" => "skewY",
        _ if number_function(lower) || length_function(lower) || lower.ends_with("-gradient") => {
            lower
        }
        _ => named,
    };
    let mut inner = rewrite(inner, &own);
    if lower == "drop-shadow" {
        inner = shadows(&inner);
    }
    format!("{named}({inner})")
}

/// Sums of things of the same kind are worked out; percentages come first.
fn math(name: &str, inner: &str, cx: &Context) -> String {
    let name = if name == "-webkit-calc" { "calc" } else { name };
    let own = Context {
        numbers: true,
        ..*cx
    };
    if let Some(v) = crate::style::vars::absolute(&format!("{name}({inner})")) {
        return match v.strip_prefix("calc(") {
            Some(_) => v,
            None => format!("calc({v})"),
        };
    }
    format!("{name}({})", rewrite(inner, &own))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_written_one_way() {
        for (name, from, to) in [
            ("width", "0", "0px"),
            ("width", ".5EM", "0.5em"),
            ("color", "#F00", "rgb(255, 0, 0)"),
            ("color", "Red", "red"),
            ("color", "RGBA(1,2,3,.5)", "rgba(1, 2, 3, 0.5)"),
            ("opacity", "0", "0"),
            (
                "transform",
                "translateX(0) scale(0)rotate(1turn)",
                "translateX(0px) scale(0) rotate(1turn)",
            ),
            ("filter", "blur(0)", "blur(0px)"),
            (
                "filter",
                "drop-shadow(1px 2px red)",
                "drop-shadow(red 1px 2px)",
            ),
            ("background-image", "url(a.png)", "url(\"a.png\")"),
            ("width", "calc(1px + 2px)", "calc(3px)"),
            ("width", "calc(1em + 2px)", "calc(1em + 2px)"),
            ("animation-name", "Foo", "Foo"),
            ("font-family", "'A b', Serif", "\"A b\", serif"),
            (
                "box-shadow",
                "1px 2px 3px blue inset",
                "blue 1px 2px 3px inset",
            ),
            ("grid-template-columns", "[ a ] 1FR", "[a] 1fr"),
        ] {
            assert_eq!(canonical(name, from), to, "{name}: {from}");
        }
    }

    #[test]
    fn blocks() {
        let mut b = Block::parse("margin: 1px 2px; COLOR : red ; bogus: 1");
        assert_eq!(b.get("margin-left"), "2px");
        assert_eq!(b.get("margin"), "1px 2px");
        assert!(b.set("margin-left", "3px", false));
        assert_eq!(b.get("margin"), "1px 2px 1px 3px");
        assert_eq!(b.text(), "margin: 1px 2px 1px 3px; color: red; bogus: 1;");
        assert!(!b.set("margin-left", "3px", false));
        b.remove("margin");
        assert_eq!(b.text(), "color: red; bogus: 1;");
        b.set("transition", "color 1s ease-in, width 2s", false);
        assert_eq!(b.get("transition-duration"), "1s, 2s");
        b.set("border", "1px solid red", true);
        assert_eq!(b.get("border-left-color"), "red");
        assert!(b.important("border"));
        b.set("background", "url(data:image/png;base64,AA==)", false);
        assert!(b.get("background-image").contains("base64"));
    }

    #[test]
    fn a_block_that_is_remembered_is_what_its_text_says() {
        let mut text = String::from("color: red; margin: 1px 2px;");
        for (name, value) in [
            ("transform", "translate(1px,2px)rotateZ(3deg)"),
            ("opacity", ".5"),
            ("margin-left", "3px"),
            ("bogus", "4"),
            ("background", "url(a.png) red"),
            ("background-color", "hsla(120,100%,20%,.4)"),
            ("display", "wrong"),
            ("transform", "none"),
            ("-webkit-transform", "scale(2)"),
            ("border", "1px solid"),
            ("border-top-width", "var(--x)"),
            ("opacity", ""),
            ("--a", "b;c"),
            ("--a", "3px !important"),
            ("--a", "url(x;y) '!' {;} \\; /* ; */"),
            ("--b", "}"),
            ("background", "red; color: blue"),
        ] {
            text = Block::with(&text, name, value, false).unwrap_or(text);
            assert_eq!(Block::parse(&text), Block::read(&text), "{text}");
        }
        assert!(text.contains("transform: scale(2);"), "{text}");
        assert!(
            text.contains("--a: url") && !text.contains("blue"),
            "{text}"
        );
    }
}
