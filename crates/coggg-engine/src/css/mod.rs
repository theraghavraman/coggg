//! CSS parsing: style sheets, rules, declarations and shorthand expansion.
//!
//! The parser is forgiving in the way CSS requires: an invalid selector
//! drops its rule, an unknown at-rule is skipped with its block, and a broken
//! declaration is skipped up to the next `;`. Each declaration remembers the
//! line it came from so the inspector can point at it.

pub mod color;
pub mod container;
pub mod math;
pub mod selector;
pub mod values;
pub mod written;

use selector::{parse_selector_list, Selector};

/// Where a style sheet came from, which decides its cascade origin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The browser's built-in default style sheet.
    UserAgent,
    /// A page style sheet: `<style>` or `<link rel=stylesheet>`.
    Author,
    /// A `style="..."` attribute.
    Inline,
    /// A presentational HTML attribute (`bgcolor`, `cellpadding`, …). Ranks
    /// below every author rule.
    Hint,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Declaration {
    /// Lower-case property name (a longhand after expansion).
    pub property: String,
    /// The value as written, trimmed, without `!important`.
    pub value: String,
    pub important: bool,
    /// 1-based line in the style sheet source.
    pub line: usize,
    /// Set when this longhand was produced from a shorthand, e.g. `margin`.
    pub shorthand: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
    pub line: usize,
    /// Innermost `@media` block containing the rule, as an index into
    /// [`Stylesheet::media`]. `None` means the rule always applies.
    pub media: Option<usize>,
    /// Cascade layer (`@layer`) the rule sits in, as an index into
    /// [`Stylesheet::layers`]. `None` means unlayered (2.0.1).
    pub layer: Option<usize>,
    /// Innermost `@container`, as an index into [`Stylesheet::containers`].
    pub container: Option<usize>,
    /// In `@starting-style`: only what a transition begins from.
    pub starting: bool,
}

/// A `@keyframes` rule: how far (0 to 1), and what is so there.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyframesRule {
    pub name: String,
    pub frames: Vec<(Vec<f64>, Vec<Declaration>)>,
}

/// An `@property` rule.
#[derive(Clone, Debug, PartialEq)]
pub struct PropertyRule {
    pub name: String,
    pub syntax: String,
    pub inherits: bool,
    pub initial: Option<String>,
}

/// One feature test inside a media query.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaFeature {
    /// `(min-width: Npx)` or `(width >= Npx)`: viewport width ≥ N.
    MinWidth(f32),
    /// `(max-width: Npx)` or `(width <= Npx)`: viewport width ≤ N.
    MaxWidth(f32),
    /// `(width > Npx)`: viewport width > N (2.0.1).
    WidthAbove(f32),
    /// `(width < Npx)`: viewport width < N (2.0.1).
    WidthBelow(f32),
    /// A feature that doesn't depend on the width, answered for CoGgg's
    /// window: light colour scheme, no reduced motion, a mouse that can
    /// hover (2.0.1).
    Fixed(bool),
}

impl MediaFeature {
    pub fn matches(self, viewport_width: f32) -> bool {
        match self {
            MediaFeature::MinWidth(n) => viewport_width >= n,
            MediaFeature::MaxWidth(n) => viewport_width <= n,
            MediaFeature::WidthAbove(n) => viewport_width > n,
            MediaFeature::WidthBelow(n) => viewport_width < n,
            MediaFeature::Fixed(b) => b,
        }
    }
}

/// One query of a comma-separated media query list.
#[derive(Clone, Debug, PartialEq)]
pub enum MediaQuery {
    /// Media type (`screen`/`all` match, `print` and the rest don't) and
    /// width features, all of which must match.
    Supported {
        /// 0: any medium (`all`), 1: `screen`, 2: `print`, 3: one CoGgg
        /// never is (`speech`, `tv` …).
        kind: u8,
        features: Vec<MediaFeature>,
    },
    /// `not` followed by a supported query: matches when it doesn't.
    Not(Box<MediaQuery>),
    /// Anything outside the supported grammar (`orientation`,
    /// `resolution`, `height`, unknown units, ...). It never matches.
    Unsupported(String),
}

thread_local! {
    static PRINTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static BACKGROUNDS: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// Whether styles are worked out for paper now (3.8): `@media print`
/// matches and `@media screen` doesn't.
pub fn printing() -> bool {
    PRINTING.with(|p| p.get())
}

/// Work out styles for paper while `f` runs.
pub fn for_paper<R>(f: impl FnOnce() -> R) -> R {
    print_while(true, f)
}

/// Like [`for_paper`]; without `backgrounds` nothing paints the colours and
/// pictures of backgrounds, which saves ink, as other browsers do.
pub fn print_while<R>(backgrounds: bool, f: impl FnOnce() -> R) -> R {
    let was = PRINTING.with(|p| p.replace(true));
    let had = BACKGROUNDS.with(|b| b.replace(backgrounds));
    let r = f();
    PRINTING.with(|p| p.set(was));
    BACKGROUNDS.with(|b| b.set(had));
    r
}

/// Whether backgrounds are left out: printing, and not asked for.
pub fn plain_paper() -> bool {
    printing() && !BACKGROUNDS.with(|b| b.get())
}

impl MediaQuery {
    pub fn matches(&self, viewport_width: f32) -> bool {
        match self {
            MediaQuery::Supported { kind, features } => {
                let on = match kind {
                    0 => true,
                    1 => !printing(),
                    2 => printing(),
                    _ => false,
                };
                on && features.iter().all(|f| f.matches(viewport_width))
            }
            MediaQuery::Not(q) => !q.matches(viewport_width),
            MediaQuery::Unsupported(_) => false,
        }
    }
}

/// An `@media` block.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaRule {
    /// Normalised condition text, e.g. `(min-width: 720px)`.
    pub text: String,
    /// Line of the `@media` keyword.
    pub line: usize,
    pub queries: Vec<MediaQuery>,
    /// Enclosing `@media` block for nested blocks.
    pub parent: Option<usize>,
}

impl MediaRule {
    /// True when any query in the list matches (ignores parents).
    pub fn matches_self(&self, viewport_width: f32) -> bool {
        self.queries.iter().any(|q| q.matches(viewport_width))
    }

    /// True when the list contains only unsupported queries.
    pub fn is_unsupported(&self) -> bool {
        !self.queries.is_empty()
            && self
                .queries
                .iter()
                .all(|q| matches!(q, MediaQuery::Unsupported(_)))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stylesheet {
    pub origin: Origin,
    /// The `<link>` or `<style>` element it comes from, if known.
    pub owner: Option<crate::dom::NodeId>,
    /// Human-readable source, e.g. `style.css` or `<style> #1`.
    pub label: String,
    /// Full URL of an external sheet, if any.
    pub url: Option<String>,
    /// Rules in source order, including those inside `@media` blocks.
    pub rules: std::sync::Arc<Vec<Rule>>,
    /// The element's `media` attribute, and the entry of `media` it became.
    pub media_attr: Option<(String, usize)>,
    /// `@media` blocks in source order; rules point into this list.
    pub media: Vec<MediaRule>,
    /// `@font-face` rules.
    pub font_faces: Vec<FontFaceRule>,
    /// `@import` rules, to be fetched.
    pub imports: Vec<Import>,
    /// The sheets they brought in, which come before this one's own rules.
    pub imported: Vec<Stylesheet>,
    /// `@container` blocks in source order; rules point into this list.
    pub containers: Vec<container::ContainerRule>,
    pub keyframes: Vec<KeyframesRule>,
    pub properties: Vec<PropertyRule>,
    /// What `@page` rules say of every sheet of paper (3.8): `size` and
    /// margins. Rules for first, left or right sheets are left out.
    pub page: Vec<Declaration>,
    /// The shadow root it belongs to: its rules are for that tree only.
    pub scope: Option<crate::dom::NodeId>,
    /// How many shadow trees that tree is in, filled in by the cascade.
    pub depth: u32,
    /// Cascade layer names (`@layer`) in the order this sheet first
    /// mentions them; nested layers are joined with dots (`base.reset`).
    pub layers: Vec<String>,
    /// Document-wide rank of each entry of [`Stylesheet::layers`] (later
    /// layers rank higher). Filled in by the cascade; empty until then.
    pub layer_ranks: Vec<u32>,
}

/// An `@font-face` rule (2.3).
#[derive(Clone, Debug, PartialEq)]
pub struct FontFaceRule {
    /// In lower case.
    pub family: String,
    /// Addresses of files in a format CoGgg reads, best first.
    pub sources: Vec<String>,
    /// Lightest and heaviest weight the file is for.
    pub weight: (f32, f32),
    pub italic: bool,
    /// The characters it is for; empty means all.
    pub ranges: Vec<(u32, u32)>,
}

/// An `@import` rule (2.3).
#[derive(Clone, Debug, PartialEq)]
pub struct Import {
    pub url: String,
    pub media: String,
    /// `layer(name)`, or an empty name for a plain `layer`.
    pub layer: Option<String>,
}

/// The text of `url(…)` or of a string.
fn css_address(t: &str) -> Option<String> {
    let t = t.trim();
    let inner = match t.get(..4) {
        Some(p) if p.eq_ignore_ascii_case("url(") => t[4..].strip_suffix(')')?.trim(),
        _ if t.starts_with(['"', '\'']) => t,
        _ => return None,
    };
    let inner = inner.trim_matches(['"', '\'']);
    (!inner.trim().is_empty()).then(|| inner.trim().replace('\\', ""))
}

/// Split at `sep` (or at white space, for a space), but not inside quotes
/// and parentheses.
fn split_outside(s: &str, sep: char) -> Vec<String> {
    let (mut out, mut cur, mut place) = (Vec::new(), String::new(), Nest::default());
    for c in s.chars() {
        let plain = place.plain(c);
        if plain && (c == sep || (sep == ' ' && c.is_whitespace())) {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
            // `url(a.woff2)format("woff2")` needs no space.
            if sep == ' ' && c == ')' && place.is_out() {
                out.push(std::mem::take(&mut cur));
            }
        }
    }
    out.push(cur);
    out.retain(|p| !p.trim().is_empty());
    out
}

/// `"x.css" layer(base) supports(display: grid) screen and (…)`.
fn parse_import(text: &str) -> Option<Import> {
    let mut parts = split_outside(text, ' ').into_iter().peekable();
    let url = css_address(&parts.next()?)?;
    let mut layer = None;
    if let Some(p) = parts.peek() {
        let l = p.to_ascii_lowercase();
        if l == "layer" || l.starts_with("layer(") {
            layer = Some(p.get(6..).unwrap_or("").trim_end_matches(')').trim().into());
            parts.next();
        }
    }
    if let Some(p) = parts.peek() {
        let condition = match p.get(..9) {
            Some(s) if s.eq_ignore_ascii_case("supports(") => Some(p[8..].to_string()),
            _ => None,
        };
        if let Some(c) = condition {
            if supports_condition(&c) != Some(true) {
                return None;
            }
            parts.next();
        }
    }
    let media = parts.collect::<Vec<_>>().join(" ");
    Some(Import { url, media, layer })
}

fn parse_font_face(declarations: &[Declaration]) -> Option<FontFaceRule> {
    let find = |name: &str| {
        let d = declarations.iter().rev().find(|d| d.property == name)?;
        Some(d.value.trim())
    };
    let family = find("font-family")?.trim_matches(['"', '\'']);
    let family = family.replace('\\', "");
    let mut sources = Vec::new();
    // An older rule for Internet Explorer can come before the real one.
    for d in declarations.iter().filter(|d| d.property == "src") {
        let mut found = Vec::new();
        for s in split_outside(&d.value, ',') {
            let parts = split_outside(&s, ' ');
            let Some(url) = parts.first().and_then(|p| css_address(p)) else {
                continue;
            };
            let hint = parts[1..].concat().to_ascii_lowercase();
            let path = url
                .split(['?', '#'])
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            let readable = if hint.contains("embedded-opentype") {
                false
            } else if hint.contains("format(") {
                ["woff", "truetype", "opentype"]
                    .iter()
                    .any(|f| hint.contains(f))
            } else {
                !path.ends_with(".eot") && !path.ends_with(".svg")
            };
            if readable {
                found.push(url);
            }
        }
        if !found.is_empty() {
            sources = found;
        }
    }
    if family.is_empty() || sources.is_empty() {
        return None;
    }
    let weights: Vec<f32> = find("font-weight")
        .unwrap_or("400")
        .split_whitespace()
        .filter_map(|w| match w.to_ascii_lowercase().as_str() {
            "normal" => Some(400.0),
            "bold" => Some(700.0),
            "auto" => None,
            n => n.parse().ok(),
        })
        .collect();
    let weight = match weights[..] {
        [a, b, ..] => (a.min(b), a.max(b)),
        [a] => (a, a),
        [] => (1.0, 1000.0),
    };
    let ranges = find("unicode-range")
        .unwrap_or("")
        .split(',')
        .filter_map(|r| {
            let r = r.trim();
            let r = r.strip_prefix("U+").or_else(|| r.strip_prefix("u+"))?;
            let hex = |s: &str| u32::from_str_radix(s, 16).ok();
            match r.split_once('-') {
                Some((a, b)) => Some((hex(a)?, hex(b)?)),
                // `4??` is 400 to 4FF.
                None => Some((hex(&r.replace('?', "0"))?, hex(&r.replace('?', "F"))?)),
            }
        })
        .collect();
    let style = find("font-style").unwrap_or("").to_ascii_lowercase();
    Some(FontFaceRule {
        family: family.to_lowercase(),
        sources,
        weight,
        italic: style.starts_with("italic") || style.starts_with("oblique"),
        ranges,
    })
}

impl Stylesheet {
    /// This sheet with the ones it imports, in cascade order. Imports of a
    /// sheet that doesn't apply at `width` are left out.
    pub fn with_imports(&self, width: Option<f32>) -> Vec<&Stylesheet> {
        let off = match (width, &self.media_attr) {
            (Some(w), Some((_, at))) => !self.media[*at].matches_self(w),
            _ => false,
        };
        let mut out = Vec::new();
        if !off {
            for s in &self.imported {
                out.extend(s.with_imports(width));
            }
        }
        out.push(self);
        out
    }

    /// Add the sheet an `@import` rule brought in.
    pub fn add_import(&mut self, import: &Import, mut sheet: Stylesheet) {
        sheet.restrict_to_media(&import.media);
        if let Some(name) = &import.layer {
            sheet.put_in_layer(name);
        }
        self.imported.push(sheet);
    }

    /// Put every rule in the layer `name`, and its own layers inside it.
    fn put_in_layer(&mut self, name: &str) {
        let name = if name.is_empty() {
            // One of its own.
            format!(" anonymous {}", self.url.as_deref().unwrap_or(&self.label))
        } else {
            name.to_string()
        };
        for l in &mut self.layers {
            *l = format!("{name}.{l}");
        }
        self.layers.insert(0, name.clone());
        for r in std::sync::Arc::make_mut(&mut self.rules) {
            r.layer = Some(r.layer.map_or(0, |l| l + 1));
        }
        for s in &mut self.imported {
            s.put_in_layer(&name);
        }
    }

    /// Whether a rule's media condition (including enclosing blocks)
    /// matches the viewport width.
    pub fn media_matches(&self, media: Option<usize>, viewport_width: f32) -> bool {
        let mut cur = media;
        while let Some(i) = cur {
            let m = &self.media[i];
            if !m.matches_self(viewport_width) {
                return false;
            }
            cur = m.parent;
        }
        true
    }

    /// The full condition for a rule, outermost first, e.g.
    /// `screen and (min-width: 720px)`.
    pub fn media_text(&self, media: Option<usize>) -> Option<String> {
        let mut parts = Vec::new();
        let mut cur = media;
        while let Some(i) = cur {
            parts.push(self.media[i].text.clone());
            cur = self.media[i].parent;
        }
        if parts.is_empty() {
            return None;
        }
        parts.reverse();
        Some(parts.join(" and "))
    }

    /// True when the rule sits in an `@media` block (or nested blocks) that
    /// can never match because its queries use unsupported syntax.
    pub fn media_unsupported(&self, media: Option<usize>) -> bool {
        let mut cur = media;
        while let Some(i) = cur {
            if self.media[i].is_unsupported() {
                return true;
            }
            cur = self.media[i].parent;
        }
        false
    }

    /// Line of the innermost `@media` keyword for a rule.
    pub fn media_line(&self, media: Option<usize>) -> Option<usize> {
        media.map(|i| self.media[i].line)
    }
}

/// Parse the prelude of `@media` (the text between `@media` and `{`).
pub fn parse_media_query_list(prelude: &str) -> Vec<MediaQuery> {
    let text = prelude.trim().to_ascii_lowercase();
    if text.is_empty() {
        return vec![MediaQuery::Supported {
            kind: 0,
            features: Vec::new(),
        }];
    }
    text.split(',')
        .map(|q| parse_media_query(q.trim()))
        .collect()
}

fn parse_media_query(q: &str) -> MediaQuery {
    let unsupported = || MediaQuery::Unsupported(q.to_string());
    if q.is_empty() {
        return unsupported();
    }
    // Tokenise into words and parenthesised groups.
    let mut tokens: Vec<String> = Vec::new();
    let mut chars = q.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '(' {
            let mut group = String::new();
            let mut depth = 0;
            for c in chars.by_ref() {
                group.push(c);
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if depth != 0 {
                return unsupported();
            }
            tokens.push(group);
        } else {
            let mut word = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() || c == '(' {
                    break;
                }
                word.push(c);
                chars.next();
            }
            tokens.push(word);
        }
    }
    let mut i = 0;
    let mut kind = 0;
    if tokens.first().map(String::as_str) == Some("only") {
        i += 1;
    }
    match tokens.get(i).map(String::as_str) {
        Some("not") if i == 0 => {
            let rest = q["not".len()..].trim();
            return match parse_media_query(rest) {
                inner @ MediaQuery::Supported { .. } => MediaQuery::Not(Box::new(inner)),
                _ => unsupported(),
            };
        }
        Some("not") => return unsupported(),
        Some(t) if !t.starts_with('(') => {
            kind = match t {
                "all" => 0,
                "screen" => 1,
                "print" => 2,
                "speech" | "tty" | "tv" | "projection" | "handheld" | "braille" | "embossed"
                | "aural" => 3,
                _ => return unsupported(),
            };
            i += 1;
            if i < tokens.len() {
                if tokens[i] != "and" {
                    return unsupported();
                }
                i += 1;
                if i >= tokens.len() {
                    return unsupported();
                }
            }
        }
        _ => {}
    }
    let mut features = Vec::new();
    while i < tokens.len() {
        let Some(f) = parse_media_feature(&tokens[i]) else {
            return unsupported();
        };
        features.extend(f);
        i += 1;
        if i < tokens.len() {
            if tokens[i] != "and" || i + 1 >= tokens.len() {
                return unsupported();
            }
            i += 1;
        }
    }
    MediaQuery::Supported { kind, features }
}

fn parse_media_feature(group: &str) -> Option<Vec<MediaFeature>> {
    let inner = group.strip_prefix('(')?.strip_suffix(')')?.trim();
    if inner.contains(['<', '>', '=']) {
        return parse_media_range(inner);
    }
    let Some((name, value)) = inner.split_once(':') else {
        // Boolean form, such as `(hover)` or `(color)`.
        return fixed_media_feature(inner, None).map(|b| vec![MediaFeature::Fixed(b)]);
    };
    let (name, value) = (name.trim(), value.trim());
    match name {
        "min-width" => Some(vec![MediaFeature::MinWidth(media_length(value)?)]),
        "max-width" => Some(vec![MediaFeature::MaxWidth(media_length(value)?)]),
        "width" => {
            let n = media_length(value)?;
            Some(vec![MediaFeature::MinWidth(n), MediaFeature::MaxWidth(n)])
        }
        _ => fixed_media_feature(name, Some(value)).map(|b| vec![MediaFeature::Fixed(b)]),
    }
}

/// A length in a media query, in CSS px. `em` and `rem` are relative to
/// the initial font size (16px), as the media queries spec says.
fn media_length(value: &str) -> Option<f32> {
    let v = value.trim();
    let n: f32 = if v == "0" {
        0.0
    } else if let Some(n) = v.strip_suffix("px") {
        n.trim().parse().ok()?
    } else {
        let n = v.strip_suffix("rem").or_else(|| v.strip_suffix("em"))?;
        n.trim().parse::<f32>().ok()? * 16.0
    };
    n.is_finite().then_some(n)
}

/// Range syntax (Media Queries 4): `width >= 600px`, `width < 40em`,
/// `400px <= width <= 700px`. Only `width` is supported.
fn parse_media_range(inner: &str) -> Option<Vec<MediaFeature>> {
    let mut operands = vec![String::new()];
    let mut ops: Vec<String> = Vec::new();
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, '<' | '>' | '=') {
            let mut op = c.to_string();
            if c != '=' && chars.peek() == Some(&'=') {
                chars.next();
                op.push('=');
            }
            ops.push(op);
            operands.push(String::new());
        } else {
            operands.last_mut()?.push(c);
        }
    }
    let operands: Vec<&str> = operands.iter().map(|s| s.trim()).collect();
    // `width OP n`, with the operator as seen from `width`.
    let feature = |op: &str, n: f32| -> Option<Vec<MediaFeature>> {
        Some(match op {
            ">=" => vec![MediaFeature::MinWidth(n)],
            "<=" => vec![MediaFeature::MaxWidth(n)],
            ">" => vec![MediaFeature::WidthAbove(n)],
            "<" => vec![MediaFeature::WidthBelow(n)],
            "=" => vec![MediaFeature::MinWidth(n), MediaFeature::MaxWidth(n)],
            _ => return None,
        })
    };
    let flip = |op: &str| -> String {
        match op {
            ">=" => "<=",
            "<=" => ">=",
            ">" => "<",
            "<" => ">",
            o => o,
        }
        .to_string()
    };
    match (operands.as_slice(), ops.as_slice()) {
        ([name, value], [op]) if *name == "width" => feature(op, media_length(value)?),
        ([value, name], [op]) if *name == "width" => feature(&flip(op), media_length(value)?),
        ([low, name, high], [op1, op2]) if *name == "width" => {
            let same_way = (op1.starts_with('<') && op2.starts_with('<'))
                || (op1.starts_with('>') && op2.starts_with('>'));
            if !same_way {
                return None;
            }
            let mut out = feature(&flip(op1), media_length(low)?)?;
            out.extend(feature(op2, media_length(high)?)?);
            Some(out)
        }
        _ => None,
    }
}

/// Media features that don't depend on the viewport width, answered for
/// CoGgg's desktop window: a light colour scheme, no reduced motion or
/// contrast preference, a mouse that can hover, a colour screen. `None`
/// for anything else, which keeps the query unsupported.
fn fixed_media_feature(name: &str, value: Option<&str>) -> Option<bool> {
    Some(match (name, value) {
        ("prefers-color-scheme", Some("light")) => true,
        ("prefers-color-scheme", Some("dark")) => false,
        (
            "prefers-reduced-motion" | "prefers-reduced-transparency" | "prefers-reduced-data",
            Some(v),
        ) => match v {
            "no-preference" => true,
            "reduce" => false,
            _ => return None,
        },
        (
            "prefers-reduced-motion"
            | "prefers-reduced-transparency"
            | "prefers-reduced-data"
            | "prefers-contrast"
            | "forced-colors"
            | "inverted-colors"
            | "monochrome"
            | "grid",
            None,
        ) => false,
        ("prefers-contrast", Some(v)) => match v {
            "no-preference" => true,
            "more" | "less" | "custom" => false,
            _ => return None,
        },
        ("forced-colors" | "inverted-colors", Some(v)) => match v {
            "none" => true,
            "active" | "inverted" => false,
            _ => return None,
        },
        ("hover" | "any-hover", Some(v)) => match v {
            "hover" => true,
            "none" => false,
            _ => return None,
        },
        ("pointer" | "any-pointer", Some(v)) => match v {
            "fine" => true,
            "coarse" | "none" => false,
            _ => return None,
        },
        ("hover" | "any-hover" | "pointer" | "any-pointer" | "color", None) => true,
        ("display-mode", Some(v)) => v == "browser",
        // Eight bits a color component, no gray-only screen, no palette.
        (
            "color" | "min-color" | "max-color" | "monochrome" | "min-monochrome"
            | "max-monochrome" | "color-index" | "min-color-index" | "max-color-index",
            Some(v),
        ) => {
            let n: i64 = v.trim().parse().ok().filter(|n| *n >= 0)?;
            let has = if name.ends_with("-color") || name == "color" {
                8
            } else {
                0
            };
            match name.split_once('-').map(|(p, _)| p) {
                Some("min") => has >= n,
                Some("max") => has <= n,
                _ => has == n,
            }
        }
        // One dot of a picture to a CSS pixel.
        ("-webkit-min-device-pixel-ratio" | "min-resolution", Some(v)) => dots(v)? <= 1.0,
        ("-webkit-max-device-pixel-ratio" | "max-resolution", Some(v)) => dots(v)? >= 1.0,
        ("-webkit-device-pixel-ratio" | "resolution", Some(v)) => dots(v)? == 1.0,
        _ => return None,
    })
}

/// A resolution in dots per CSS pixel: `2dppx`, `1.5x`, `192dpi`, or the plain
/// number of `-webkit-device-pixel-ratio`.
fn dots(value: &str) -> Option<f32> {
    let part = |unit: &str, per: f32| {
        let n = value.strip_suffix(unit)?.trim().parse::<f32>().ok()?;
        Some(n / per)
    };
    part("dppx", 1.0)
        .or_else(|| part("dpi", 96.0))
        .or_else(|| part("dpcm", 96.0 / 2.54))
        .or_else(|| part("x", 1.0))
        .or_else(|| part("", 1.0))
        .filter(|n| n.is_finite())
}

/// Record a layer named `name` inside `parent` (if any) and return its
/// index in [`Stylesheet::layers`].
fn declare_layer(sheet: &mut Stylesheet, parent: Option<usize>, name: &str) -> usize {
    let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let full = match parent {
        Some(p) => format!("{}.{name}", sheet.layers[p]),
        None => name,
    };
    // `@layer a.b` also declares `a`, before `a.b`.
    if let Some((outer, _)) = full.rsplit_once('.') {
        if !outer.contains(' ') && !sheet.layers.iter().any(|l| l == outer) {
            sheet.layers.push(outer.to_string());
        }
    }
    match sheet.layers.iter().position(|l| *l == full) {
        Some(i) => i,
        None => {
            sheet.layers.push(full);
            sheet.layers.len() - 1
        }
    }
}

/// Evaluate an `@supports` condition (2.0.1): `(property: value)`,
/// `selector(...)`, `not`, `and`, `or` and parentheses. A declaration is
/// supported when CoGgg knows the property and, for `display`, the
/// value. `None` when the condition can't be read.
pub fn supports_condition(condition: &str) -> Option<bool> {
    // Split into parenthesised groups, `selector(...)` and words.
    let mut tokens: Vec<String> = Vec::new();
    let chars: Vec<char> = condition.trim().chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let mut tok = String::new();
        while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '(' {
            tok.push(chars[i]);
            i += 1;
        }
        if i < chars.len() && chars[i] == '(' {
            let mut depth = 0;
            while i < chars.len() {
                let c = chars[i];
                tok.push(c);
                i += 1;
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if depth != 0 {
                return None;
            }
        }
        tokens.push(tok);
    }
    let lower = |t: &str| t.to_ascii_lowercase();
    if tokens.is_empty() {
        return None;
    }
    if lower(&tokens[0]) == "not" {
        if tokens.len() != 2 {
            return None;
        }
        return supports_in_parens(&tokens[1]).map(|b| !b);
    }
    let first = supports_in_parens(&tokens[0])?;
    if tokens.len() == 1 {
        return Some(first);
    }
    // All joiners must be the same word (no mixing without parentheses).
    let joiner = lower(&tokens[1]);
    if joiner != "and" && joiner != "or" {
        return None;
    }
    let mut result = first;
    let mut k = 1;
    while k < tokens.len() {
        if lower(&tokens[k]) != joiner || k + 1 >= tokens.len() {
            return None;
        }
        let v = supports_in_parens(&tokens[k + 1])?;
        result = if joiner == "and" {
            result && v
        } else {
            result || v
        };
        k += 2;
    }
    Some(result)
}

fn supports_in_parens(tok: &str) -> Option<bool> {
    if tok.len() > "selector()".len() && tok[..9].eq_ignore_ascii_case("selector(") {
        let sel = tok["selector(".len()..].strip_suffix(')')?;
        return Some(parse_selector_list(sel).is_some());
    }
    let inner = tok.strip_prefix('(')?.strip_suffix(')')?.trim();
    if inner.starts_with('(') || inner.to_ascii_lowercase().starts_with("not ") {
        return supports_condition(inner);
    }
    let Some((prop, value)) = inner.split_once(':') else {
        // `(a) and (b)` written as one group, or something unknown.
        return supports_condition(inner).or(Some(false));
    };
    let prop = prop.trim().to_ascii_lowercase();
    let raw = value.trim();
    let value = raw.to_ascii_lowercase();
    if value.is_empty() {
        return Some(false);
    }
    if prop.starts_with("--") {
        return Some(true);
    }
    let known = crate::style::Property::from_name(&prop).is_some()
        || expand_shorthand(Declaration {
            property: prop.clone(),
            value: "initial".into(),
            important: false,
            line: 0,
            shorthand: None,
        })
        .iter()
        .any(|d| d.property != prop);
    if !known {
        return Some(false);
    }
    if prop == "display" {
        return Some(matches!(
            value.as_str(),
            "block"
                | "inline"
                | "inline-block"
                | "list-item"
                | "none"
                | "flex"
                | "inline-flex"
                | "-webkit-box"
                | "-webkit-inline-box"
                | "grid"
                | "inline-grid"
                | "flow-root"
                | "table"
                | "inline-table"
                | "table-row"
                | "table-cell"
                | "contents"
        ));
    }
    // Only a value that CoGgg understands for the property (CSS
    // Conditional 3, 2.1: "supports the property and value").
    Some(crate::style::accepts(&prop, raw))
}

/// Restrict every rule of `sheet` to a media query list, as the `media`
/// attribute of `<link>` and `<style>` does (2.0.1).
impl Stylesheet {
    /// The `media` attribute became something else (or went away).
    pub fn change_media(&mut self, condition: Option<&str>) {
        let new = condition.map(str::trim).filter(|c| !c.is_empty());
        if self.media_attr.as_ref().map(|(m, _)| m.as_str()) == new {
            return;
        }
        match self.media_attr.take() {
            Some((_, at)) => {
                let text = new.unwrap_or("all");
                self.media[at].text = text.to_string();
                self.media[at].queries = parse_media_query_list(text);
                self.media_attr = new.map(|n| (n.to_string(), at));
                if new.is_none() {
                    // Still there, as a condition that always holds.
                    self.media_attr = Some(("all".into(), at));
                }
            }
            None => self.restrict_to_media(new.unwrap_or("all")),
        }
    }

    pub fn restrict_to_media(&mut self, condition: &str) {
        let condition = condition.trim();
        if condition.is_empty() || condition.eq_ignore_ascii_case("all") {
            return;
        }
        let text = condition.split_whitespace().collect::<Vec<_>>().join(" ");
        let outer = self.media.len();
        self.media_attr = Some((condition.to_string(), outer));
        self.media.push(MediaRule {
            text,
            line: 1,
            queries: parse_media_query_list(condition),
            parent: None,
        });
        for (i, m) in self.media.iter_mut().enumerate() {
            if i != outer && m.parent.is_none() {
                m.parent = Some(outer);
            }
        }
        for r in std::sync::Arc::make_mut(&mut self.rules) {
            if r.media.is_none() {
                r.media = Some(outer);
            }
        }
    }
}

/// Follows the quotes, brackets and escapes of a text, letter by letter.
#[derive(Default)]
pub struct Nest {
    depth: i32,
    quote: Option<char>,
    escaped: bool,
}

impl Nest {
    /// Go on by a letter. Whether it is one that stands outside of all, and
    /// means itself.
    pub fn plain(&mut self, c: char) -> bool {
        if std::mem::take(&mut self.escaped) {
            return false;
        }
        if c == '\\' {
            self.escaped = true;
            return false;
        }
        if let Some(q) = self.quote {
            // A string ends with its line at the latest.
            if c == q || c == '\n' {
                self.quote = None;
            }
            return false;
        }
        match c {
            '"' | '\'' => self.quote = Some(c),
            '(' | '[' => self.depth += 1,
            ')' | ']' => self.depth = (self.depth - 1).max(0),
            _ => return self.depth == 0,
        }
        false
    }

    /// Whether all that was opened is closed.
    pub fn is_out(&self) -> bool {
        self.depth == 0 && self.quote.is_none()
    }
}

/// Replace comments with spaces, keeping newlines so line numbers survive.
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string: Option<char> = None;
    while let Some(c) = chars.next() {
        if let Some(q) = in_string {
            out.push(c);
            if c == '\\' {
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            } else if c == q || c == '\n' {
                in_string = None;
            }
            continue;
        }
        if c == '"' || c == '\'' {
            in_string = Some(c);
            out.push(c);
        } else if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            out.push_str("  ");
            let mut prev = ' ';
            for c in chars.by_ref() {
                out.push(if c == '\n' { '\n' } else { ' ' });
                if prev == '*' && c == '/' {
                    break;
                }
                prev = c;
            }
        } else {
            out.push(c);
            if c == '\\' {
                out.extend(chars.next());
            }
        }
    }
    out
}

struct Cursor<'a> {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    _src: &'a str,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }
    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        if c == '\n' {
            self.line += 1;
        }
        Some(c)
    }
    fn skip_ws(&mut self) {
        while self.peek().is_some_and(|c| c.is_whitespace()) {
            self.bump();
        }
    }
    /// Read until one of `stops` at nesting depth 0 (outside strings and
    /// brackets). The stop char is not consumed.
    fn read_until(&mut self, stops: &[char]) -> String {
        let mut out = String::new();
        let mut place = Nest::default();
        while let Some(c) = self.peek() {
            if place.plain(c) && stops.contains(&c) {
                break;
            }
            out.push(c);
            self.bump();
        }
        out
    }
    /// Consume a `{ ... }` block (cursor on `{`) and return its inside.
    fn read_block(&mut self) -> (String, usize) {
        let start_line = self.line;
        self.bump(); // '{'
        let mut out = String::new();
        let mut depth = 1;
        let mut quote: Option<char> = None;
        while let Some(c) = self.bump() {
            if c == '\\' {
                out.push(c);
                out.extend(self.bump());
                continue;
            }
            if let Some(q) = quote {
                out.push(c);
                if c == q || c == '\n' {
                    quote = None;
                }
                continue;
            }
            match c {
                '"' | '\'' => quote = Some(c),
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            out.push(c);
        }
        (out, start_line)
    }
}

/// Deepest nesting of brackets in one selector, value or condition. Real
/// style sheets stay below ten; a hostile one could otherwise overflow the
/// stack of the recursive parsers.
pub const MAX_NESTING: usize = 48;

/// Whether `s` nests brackets deeper than [`MAX_NESTING`].
pub fn nested_too_deeply(s: &str) -> bool {
    let mut depth = 0usize;
    for b in s.bytes() {
        match b {
            b'(' | b'[' => {
                depth += 1;
                if depth > MAX_NESTING {
                    return true;
                }
            }
            b')' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    false
}

/// Parse a style sheet.
impl Stylesheet {
    /// Whether any rule has something to do with transitions.
    pub fn moves(&self) -> bool {
        let rules = self.rules.iter().flat_map(|r| &r.declarations);
        rules
            .into_iter()
            .any(|d| d.property.starts_with("transition"))
    }

    pub fn empty(origin: Origin) -> Stylesheet {
        Stylesheet {
            owner: None,
            media_attr: None,
            font_faces: Vec::new(),
            imports: Vec::new(),
            imported: Vec::new(),
            origin,
            label: String::new(),
            url: None,
            rules: Default::default(),
            media: Vec::new(),
            containers: Vec::new(),
            keyframes: Vec::new(),
            properties: Vec::new(),
            page: Vec::new(),
            scope: None,
            depth: 0,
            layers: Vec::new(),
            layer_ranks: Vec::new(),
        }
    }
}

pub fn parse_stylesheet(text: &str, origin: Origin, label: &str, url: Option<&str>) -> Stylesheet {
    let mut sheet = Stylesheet {
        label: label.to_string(),
        url: url.map(str::to_string),
        ..Stylesheet::empty(origin)
    };
    parse_rules(text, 1, &Within::default(), &mut sheet, 0);
    sheet
}

/// What is around a rule.
#[derive(Clone, Default)]
struct Within {
    media: Option<usize>,
    layer: Option<usize>,
    container: Option<usize>,
    starting: bool,
    /// The selector of the rule it is nested in.
    parent: Option<std::rc::Rc<str>>,
}

/// `@keyframes` without its name: `from { … } 50%, 60% { … }`.
fn parse_keyframes(name: &str, block: &str, line: usize) -> Option<KeyframesRule> {
    let name = name.trim();
    let bare = name.trim_matches(['"', '\'']);
    if bare.is_empty() || (bare == name && name.eq_ignore_ascii_case("none")) {
        return None;
    }
    let clean = strip_comments(block);
    let mut cur = Cursor {
        chars: clean.chars().collect(),
        pos: 0,
        line,
        _src: block,
    };
    let mut frames = Vec::new();
    loop {
        cur.skip_ws();
        if cur.peek().is_none() {
            break;
        }
        let at = cur.read_until(&['{']);
        if cur.peek() != Some('{') {
            break;
        }
        let (body, line) = cur.read_block();
        let offsets: Option<Vec<f64>> = at
            .split(',')
            .map(|o| match o.trim().to_ascii_lowercase().as_str() {
                "from" => Some(0.0),
                "to" => Some(1.0),
                o => {
                    let p: f64 = o.strip_suffix('%')?.trim().parse().ok()?;
                    (0.0..=100.0).contains(&p).then_some(p / 100.0)
                }
            })
            .collect();
        if let Some(offsets) = offsets {
            let mut d = parse_declaration_block(&body, line);
            // `!important` has no place here, nor have animations.
            d.retain(|d| {
                !d.important
                    && (!d.property.starts_with("animation-")
                        || d.property == "animation-timing-function"
                        || d.property == "animation-composition")
            });
            frames.push((offsets, d));
        }
    }
    Some(KeyframesRule {
        name: bare.to_string(),
        frames,
    })
}

fn parse_property_rule(name: &str, d: &[Declaration]) -> Option<PropertyRule> {
    let get = |n: &str| {
        let v = d.iter().rev().find(|d| d.property == n)?;
        Some(v.value.trim().to_string())
    };
    let syntax = get("syntax")?.trim_matches(['"', '\'']).trim().to_string();
    let inherits = match get("inherits")?.to_ascii_lowercase().as_str() {
        "true" => true,
        "false" => false,
        _ => return None,
    };
    let initial = get("initial-value");
    if !name.starts_with("--") || (initial.is_none() && syntax != "*") {
        return None;
    }
    Some(PropertyRule {
        name: name.to_string(),
        syntax,
        inherits,
        initial,
    })
}

/// The block of a style rule: its own declarations, and what is nested in
/// it with where each begins.
fn split_nested(block: &str, first_line: usize) -> Option<(String, Vec<(String, usize)>)> {
    if !block.contains('{') {
        return None;
    }
    let clean = strip_comments(block);
    let mut cur = Cursor {
        chars: clean.chars().collect(),
        pos: 0,
        line: first_line,
        _src: block,
    };
    let (mut own, mut nested) = (String::new(), Vec::new());
    loop {
        while cur.peek().is_some_and(char::is_whitespace) {
            let c = cur.bump();
            own.extend(c.filter(|c| *c == '\n'));
        }
        if cur.peek().is_none() {
            break;
        }
        let line = cur.line;
        let start = cur.read_until(&[';', '{']);
        let is_custom = start.trim_start().starts_with("--") && start.contains(':');
        match cur.peek() {
            Some('{') if is_custom => {
                own.push_str(&start);
                own.push_str(&cur.read_until(&[';']));
                own.push(';');
                cur.bump();
            }
            Some('{') => {
                let (body, _) = cur.read_block();
                // Lines are counted on in the declarations.
                own.extend(body.chars().chain(start.chars()).filter(|c| *c == '\n'));
                nested.push((format!("{}{{{body}}}", start.trim_start()), line));
            }
            _ => {
                own.push_str(&start);
                own.push(';');
                cur.bump();
            }
        }
    }
    Some((own, nested))
}

/// A nested rule's selector on its own: `&` stands for the rule around it,
/// and where there is none it comes first.
fn unnest(prelude: &str, parent: &str) -> String {
    let around = if parent.contains(',') || parent.contains(' ') {
        format!(":is({parent})")
    } else {
        parent.to_string()
    };
    let one = |s: &str| {
        let s = s.trim();
        let mut out = String::new();
        let mut found = false;
        let mut nest = Nest::default();
        let mut inside = 0;
        for c in s.chars() {
            let plain = nest.plain(c);
            inside += (c == '[') as i32 - (c == ']') as i32;
            if c == '&' && (plain || inside == 0) {
                // `div&`: a type comes first in a compound selector.
                out.push_str(&around);
                found = true;
            } else {
                out.push(c);
            }
        }
        if found && !s.starts_with(['>', '+', '~']) {
            out
        } else {
            format!("{around} {out}")
        }
    };
    split_top(prelude, ',')
        .iter()
        .map(|s| one(s))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Split at `sep` outside brackets and quotes.
pub fn split_top(s: &str, sep: char) -> Vec<String> {
    split_outside(s, sep)
}

/// Parse a list of rules (a whole sheet or the body of an `@media`
/// block) into `sheet`, in source order. `first_line` is the line `text`
/// starts on; `media` is the enclosing `@media` block and `layer` the
/// enclosing `@layer`.
fn parse_rules(
    text: &str,
    first_line: usize,
    within: &Within,
    sheet: &mut Stylesheet,
    depth: usize,
) {
    let (media, layer) = (within.media, within.layer);
    let clean = strip_comments(text);
    let mut cur = Cursor {
        chars: clean.chars().collect(),
        pos: 0,
        line: first_line,
        _src: text,
    };
    loop {
        cur.skip_ws();
        let Some(c) = cur.peek() else { break };
        if c == '}' || c == ';' {
            cur.bump();
            continue;
        }
        if c == '<' {
            // Legacy HTML comment markers around style content.
            let rest: String = cur.chars[cur.pos..].iter().take(4).collect();
            if rest == "<!--" {
                for _ in 0..4 {
                    cur.bump();
                }
                continue;
            }
        }
        if c == '-' {
            let rest: String = cur.chars[cur.pos..].iter().take(3).collect();
            if rest == "-->" {
                for _ in 0..3 {
                    cur.bump();
                }
                continue;
            }
        }
        if c == '@' {
            let at_line = cur.line;
            let prelude = cur.read_until(&[';', '{']);
            match cur.peek() {
                Some('{') => {
                    let (block, block_line) = cur.read_block();
                    let name_end = prelude
                        .find(|c: char| c.is_whitespace() || c == '(')
                        .unwrap_or(prelude.len());
                    let name = prelude[1..name_end].to_ascii_lowercase();
                    // @media, @supports and @layer are supported (nested up
                    // to a sane depth), and @font-face; other at-rules
                    // (@keyframes, @container, ...) are skipped with their
                    // block.
                    let condition = prelude[name_end..].trim();
                    if nested_too_deeply(condition) {
                        continue;
                    }
                    // In a style rule, declarations may stand in it, too.
                    let own = |b: String| match &within.parent {
                        Some(_) => match split_nested(&b, block_line) {
                            Some((d, nested)) => {
                                let mut t = format!("&{{{d}}}");
                                nested.iter().for_each(|n| t.push_str(&n.0));
                                t
                            }
                            None => format!("&{{{b}}}"),
                        },
                        None => b,
                    };
                    if matches!(
                        name.as_str(),
                        "keyframes" | "-webkit-keyframes" | "-moz-keyframes"
                    ) {
                        // One with a prefix is for when there is no other.
                        let k = parse_keyframes(condition, &block, block_line);
                        let plain = name == "keyframes";
                        sheet.keyframes.extend(k.filter(|k| {
                            plain || !sheet.keyframes.iter().any(|o| o.name == k.name)
                        }));
                    } else if name == "property" {
                        let d = parse_declaration_block(&block, block_line);
                        sheet.properties.extend(parse_property_rule(condition, &d));
                    } else if name == "container" && depth < 8 {
                        let (named, test) = container::parse(condition);
                        sheet.containers.push(container::ContainerRule {
                            text: condition.split_whitespace().collect::<Vec<_>>().join(" "),
                            line: at_line,
                            name: named,
                            test,
                            parent: within.container,
                        });
                        let inner = Within {
                            container: Some(sheet.containers.len() - 1),
                            ..within.clone()
                        };
                        parse_rules(&own(block), block_line, &inner, sheet, depth + 1);
                    } else if name == "starting-style" && depth < 8 {
                        let inner = Within {
                            starting: true,
                            ..within.clone()
                        };
                        parse_rules(&own(block), block_line, &inner, sheet, depth + 1);
                    } else if name == "page" && condition.trim().is_empty() {
                        sheet
                            .page
                            .extend(parse_declaration_block(&block, block_line));
                    } else if name == "font-face" {
                        let d = parse_declaration_block(&block, block_line);
                        sheet.font_faces.extend(parse_font_face(&d));
                    } else if name == "media" && depth < 8 {
                        let text = condition.split_whitespace().collect::<Vec<_>>().join(" ");
                        sheet.media.push(MediaRule {
                            text: if text.is_empty() { "all".into() } else { text },
                            line: at_line,
                            queries: parse_media_query_list(condition),
                            parent: media,
                        });
                        let inner = Within {
                            media: Some(sheet.media.len() - 1),
                            ..within.clone()
                        };
                        parse_rules(&own(block), block_line, &inner, sheet, depth + 1);
                    } else if name == "supports" && depth < 8 {
                        // The answer doesn't depend on the viewport, so the
                        // block is kept or dropped here (2.0.1).
                        if supports_condition(condition) == Some(true) {
                            parse_rules(&own(block), block_line, within, sheet, depth + 1);
                        }
                    } else if name == "layer" && depth < 8 {
                        // `@layer name { ... }`; an unnamed block gets a name
                        // of its own that nothing else can add to (2.0.1).
                        let its = if condition.is_empty() {
                            format!(" anonymous {}", sheet.layers.len())
                        } else {
                            condition.to_string()
                        };
                        let inner = Within {
                            layer: Some(declare_layer(sheet, layer, &its)),
                            ..within.clone()
                        };
                        parse_rules(&own(block), block_line, &inner, sheet, depth + 1);
                    }
                }
                Some(';') => {
                    // `@layer a, b;` fixes the order of layers before their
                    // rules appear (2.0.1). Other statements are ignored.
                    let name_end = prelude
                        .find(|c: char| c.is_whitespace() || c == '(')
                        .unwrap_or(prelude.len());
                    let name = &prelude[1..name_end];
                    if name.eq_ignore_ascii_case("import") && depth == 0 && sheet.rules.is_empty() {
                        sheet.imports.extend(parse_import(&prelude[name_end..]));
                    }
                    if name.eq_ignore_ascii_case("layer") {
                        for n in prelude[name_end..].split(',') {
                            let n = n.trim();
                            if !n.is_empty() {
                                declare_layer(sheet, layer, n);
                            }
                        }
                    }
                    cur.bump();
                }
                _ => {}
            }
            continue;
        }
        let rule_line = cur.line;
        let prelude = cur.read_until(&['{']);
        if cur.peek() != Some('{') {
            break; // EOF in prelude: dropped.
        }
        let (block, block_line) = cur.read_block();
        let prelude: std::rc::Rc<str> = match &within.parent {
            Some(p) => unnest(&prelude, p).into(),
            // On its own `&` is the whole document.
            None if prelude.contains('&') => unnest(&prelude, ":root").into(),
            None => prelude.trim().into(),
        };
        if let Some(selectors) = parse_selector_list(&prelude) {
            let split = split_nested(&block, block_line);
            let own = split.as_ref().map_or(&block, |s| &s.0);
            let declarations = parse_declaration_block(own, block_line);
            if !declarations.is_empty() || split.is_none() {
                std::sync::Arc::make_mut(&mut sheet.rules).push(Rule {
                    selectors,
                    declarations,
                    line: rule_line,
                    media,
                    layer,
                    container: within.container,
                    starting: within.starting,
                });
            }
            let inner = Within {
                parent: Some(prelude),
                ..within.clone()
            };
            for (text, line) in split.into_iter().flat_map(|s| s.1) {
                if depth < 12 && !nested_too_deeply(&text) {
                    parse_rules(&text, line, &inner, sheet, depth + 1);
                }
            }
        }
    }
}

/// Parse the inside of a declaration block (also used for `style=""`).
/// `first_line` is the line the block's text starts on.
pub fn parse_declaration_block(block: &str, first_line: usize) -> Vec<Declaration> {
    let clean = strip_comments(block);
    let mut cur = Cursor {
        chars: clean.chars().collect(),
        pos: 0,
        line: first_line,
        _src: block,
    };
    let mut out = Vec::new();
    loop {
        cur.skip_ws();
        if cur.peek().is_none() {
            break;
        }
        let line = cur.line;
        let raw = cur.read_until(&[';']);
        cur.bump();
        if nested_too_deeply(&raw) {
            continue;
        }
        let Some((name, value)) = raw.split_once(':') else {
            continue;
        };
        // Custom property names (`--x`) are case-sensitive.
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
            let tail = value[bang + 1..].trim().to_ascii_lowercase();
            if tail == "important" {
                important = true;
                value = value[..bang].trim().to_string();
            }
        }
        if value.is_empty() && !name.starts_with("--") {
            continue;
        }
        let decl = Declaration {
            property: name,
            value,
            important,
            line,
            shorthand: None,
        };
        // A custom property, or a value using var(), is kept whole: it is
        // substituted (and a shorthand expanded) per element in the cascade.
        if decl.property.starts_with("--") || decl.value.to_ascii_lowercase().contains("var(") {
            out.push(decl);
            continue;
        }
        out.extend(expand_shorthand(decl));
    }
    out
}

fn longhand(d: &Declaration, prop: &str, value: &str) -> Declaration {
    Declaration {
        property: prop.to_string(),
        value: value.to_string(),
        important: d.important,
        line: d.line,
        shorthand: Some(d.property.clone()),
    }
}

/// The name of a flow-relative property (`margin-inline-start`) for text
/// written from left to right and top to bottom, the only way CoGgg writes.
fn physical_name(p: &str) -> Option<String> {
    let sizes = [("inline-size", "width"), ("block-size", "height")];
    for (logical, physical) in sizes {
        if let Some(pre) = p.strip_suffix(logical) {
            if matches!(pre, "" | "min-" | "max-" | "contain-intrinsic-") {
                return Some(format!("{pre}{physical}"));
            }
        }
    }
    let corners = [
        ("border-start-start-radius", "border-top-left-radius"),
        ("border-start-end-radius", "border-top-right-radius"),
        ("border-end-end-radius", "border-bottom-right-radius"),
        ("border-end-start-radius", "border-bottom-left-radius"),
    ];
    if let Some((_, c)) = corners.iter().find(|(l, _)| *l == p) {
        return Some(c.to_string());
    }
    let sides = [
        ("inline-start", "left"),
        ("inline-end", "right"),
        ("block-start", "top"),
        ("block-end", "bottom"),
    ];
    for (logical, side) in sides {
        let Some((pre, post)) = p.split_once(logical) else {
            continue;
        };
        return match (pre, post) {
            ("inset-", "") => Some(side.to_string()),
            ("margin-" | "padding-" | "border-" | "scroll-margin-" | "scroll-padding-", "") => {
                Some(format!("{pre}{side}"))
            }
            ("border-", "-width" | "-style" | "-color") => Some(format!("{pre}{side}{post}")),
            _ => None,
        };
    }
    None
}

/// The shorthands of animations, transitions, columns and containers.
fn expand_moving(d: &Declaration) -> Vec<Declaration> {
    let names: &[(&str, &str)] = match d.property.as_str() {
        "animation" => &[
            ("animation-name", "none"),
            ("animation-duration", "0s"),
            ("animation-timing-function", "ease"),
            ("animation-delay", "0s"),
            ("animation-iteration-count", "1"),
            ("animation-direction", "normal"),
            ("animation-fill-mode", "none"),
            ("animation-play-state", "running"),
        ],
        "transition" => &[
            ("transition-property", "all"),
            ("transition-duration", "0s"),
            ("transition-timing-function", "ease"),
            ("transition-delay", "0s"),
            ("transition-behavior", "normal"),
        ],
        "columns" => &[("column-width", "auto"), ("column-count", "auto")],
        "column-rule" => &[
            ("column-rule-width", "medium"),
            ("column-rule-style", "none"),
            ("column-rule-color", "currentcolor"),
        ],
        "outline" => &[
            ("outline-width", "medium"),
            ("outline-style", "none"),
            ("outline-color", "currentcolor"),
        ],
        "contain-intrinsic-size" => &[
            ("contain-intrinsic-width", "none"),
            ("contain-intrinsic-height", "none"),
        ],
        _ => &[("container-name", "none"), ("container-type", "normal")],
    };
    let lower = d.value.trim().to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "inherit" | "initial" | "unset" | "revert" | "revert-layer"
    ) {
        return names
            .iter()
            .map(|(n, _)| longhand(d, n, &d.value))
            .collect();
    }
    let bad = || vec![d.clone()];
    if d.property == "contain-intrinsic-size" {
        // One size for both, or two; each can have `auto` before it.
        let words: Vec<&str> = d.value.split_whitespace().collect();
        let mut sizes: Vec<String> = Vec::new();
        let mut auto = false;
        for w in &words {
            if w.eq_ignore_ascii_case("auto") && !auto {
                auto = true;
            } else {
                sizes.push(if auto {
                    format!("auto {w}")
                } else {
                    w.to_string()
                });
                auto = false;
            }
        }
        if auto || sizes.is_empty() || sizes.len() > 2 {
            return bad();
        }
        let (a, b) = (&sizes[0], sizes.last().unwrap());
        return vec![
            longhand(d, "contain-intrinsic-width", a),
            longhand(d, "contain-intrinsic-height", b),
        ];
    }
    if d.property == "container" {
        let (name, kind) = d.value.split_once('/').unwrap_or((&d.value, "normal"));
        return vec![
            longhand(d, "container-name", name.trim()),
            longhand(d, "container-type", kind.trim()),
        ];
    }
    let moving = matches!(d.property.as_str(), "animation" | "transition");
    let entries = if moving {
        split_top(&d.value, ',')
    } else {
        vec![d.value.clone()]
    };
    let several = entries.len() > 1;
    let mut lists: Vec<Vec<String>> = vec![Vec::new(); names.len()];
    for e in &entries {
        let mut set: Vec<Option<String>> = vec![None; names.len()];
        for w in values::split_components(e) {
            let l = w.to_ascii_lowercase();
            let time = l
                .strip_suffix('s')
                .is_some_and(|n| n.trim_end_matches('m').parse::<f64>().is_ok())
                || (l.starts_with("calc(") && l.contains('s'));
            let easing = crate::animate::Easing::parse(&l).is_some();
            let free = |set: &[Option<String>], i: usize| set[i].is_none();
            let slot = match d.property.as_str() {
                "animation" | "transition" if time => {
                    let (dur, delay) = (1, 3);
                    if free(&set, dur) {
                        dur
                    } else if free(&set, delay) {
                        delay
                    } else {
                        return bad();
                    }
                }
                "animation" | "transition" if easing && free(&set, 2) => 2,
                "animation" => match l.as_str() {
                    "infinite" if free(&set, 4) => 4,
                    n if n.parse::<f64>().is_ok() && free(&set, 4) => 4,
                    "normal" | "reverse" | "alternate" | "alternate-reverse" if free(&set, 5) => 5,
                    "none" | "forwards" | "backwards" | "both" if free(&set, 6) => 6,
                    "running" | "paused" if free(&set, 7) => 7,
                    _ if free(&set, 0) => 0,
                    _ => return bad(),
                },
                "transition" => match l.as_str() {
                    "normal" | "allow-discrete" if free(&set, 4) => 4,
                    "none" if several => return bad(),
                    _ if free(&set, 0) => 0,
                    _ => return bad(),
                },
                "columns" => match l.as_str() {
                    "auto" => match (free(&set, 0), free(&set, 1)) {
                        (true, _) if set[1].is_some() => 0,
                        (_, true) => 1,
                        _ => return bad(),
                    },
                    n if n.parse::<u32>().is_ok() && free(&set, 1) => 1,
                    _ if free(&set, 0) => 0,
                    _ => return bad(),
                },
                _ => {
                    let style = is_border_style(&l) || d.property == "outline" && l == "auto";
                    if style && free(&set, 1) {
                        1
                    } else if (values::parse_length(&l).is_some()
                        || matches!(l.as_str(), "thin" | "medium" | "thick"))
                        && free(&set, 0)
                    {
                        0
                    } else if free(&set, 2) {
                        2
                    } else {
                        return bad();
                    }
                }
            };
            set[slot] = Some(w);
        }
        if set.iter().all(Option::is_none) {
            return bad();
        }
        for ((l, v), (_, usual)) in lists.iter_mut().zip(set).zip(names) {
            l.push(v.unwrap_or_else(|| usual.to_string()));
        }
    }
    // One that isn't valid spoils all of them.
    let all: Vec<Declaration> = names
        .iter()
        .zip(&lists)
        .map(|((n, _), l)| longhand(d, n, &l.join(", ")))
        .collect();
    let good = |l: &Declaration| crate::style::accepts_plain(&l.property, &l.value);
    if all.iter().all(good) {
        all
    } else {
        bad()
    }
}

/// Expand `margin`, `padding`, `border*` and `background` into longhands.
/// Values that cannot be split are passed through unchanged and will be
/// rejected (and reported as invalid) by the cascade.
pub fn expand_shorthand(mut d: Declaration) -> Vec<Declaration> {
    // Older sites still write masks with the prefix only.
    if d.property.starts_with("-webkit-") {
        let plain = &d.property["-webkit-".len()..];
        const OLD: [&str; 15] = [
            "user-select",
            "mask",
            "transform",
            "animation",
            "transition",
            "filter",
            "backdrop-filter",
            "clip-path",
            "column",
            "perspective",
            "backface-visibility",
            "flex",
            "box-sizing",
            "box-shadow",
            "appearance",
        ];
        if OLD.iter().any(|p| plain.starts_with(p)) {
            d.property = plain.to_string();
        }
    }
    if matches!(
        d.property.as_str(),
        "animation"
            | "transition"
            | "columns"
            | "column-rule"
            | "outline"
            | "container"
            | "contain-intrinsic-size"
    ) {
        return expand_moving(&d);
    }
    match d.property.as_str() {
        "page-break-before" | "page-break-after" | "page-break-inside" => {
            let v = if d.value.eq_ignore_ascii_case("always") {
                "page".into()
            } else {
                d.value.clone()
            };
            let name = d.property["page-".len()..].to_string();
            return vec![longhand(&d, &name, &v)];
        }
        "white-space" => {
            let (mut spaces, mut wraps) = (None, None);
            for w in d.value.split_whitespace() {
                let w = w.to_ascii_lowercase();
                let (s, m) = match w.as_str() {
                    "inherit" | "initial" | "unset" | "revert" | "revert-layer" => {
                        (Some(w.clone()), Some(w.clone()))
                    }
                    "normal" => (Some("collapse".into()), Some("wrap".into())),
                    "pre" => (Some("preserve".into()), Some("nowrap".into())),
                    "pre-wrap" => (Some("preserve".into()), Some("wrap".into())),
                    "pre-line" => (Some("preserve-breaks".into()), Some("wrap".into())),
                    "wrap" | "nowrap" => (None, Some(w.clone())),
                    "collapse" | "preserve" | "preserve-breaks" | "preserve-spaces"
                    | "break-spaces" => (Some(w.clone()), None),
                    _ => return vec![d],
                };
                if s.is_some() && spaces.is_some() || m.is_some() && wraps.is_some() {
                    return vec![d];
                }
                (spaces, wraps) = (spaces.or(s), wraps.or(m));
            }
            if spaces.is_none() && wraps.is_none() {
                return vec![d];
            }
            return vec![
                longhand(
                    &d,
                    "white-space-collapse",
                    spaces.as_deref().unwrap_or("collapse"),
                ),
                longhand(&d, "text-wrap-mode", wraps.as_deref().unwrap_or("wrap")),
            ];
        }
        "text-wrap" => {
            let (mut mode, mut style) = (None, None);
            for w in d.value.split_whitespace() {
                let w = w.to_ascii_lowercase();
                let slot = match w.as_str() {
                    "inherit" | "initial" | "unset" | "revert" | "revert-layer" => {
                        style = Some(w.clone());
                        &mut mode
                    }
                    "wrap" | "nowrap" => &mut mode,
                    "auto" | "balance" | "stable" | "pretty" => &mut style,
                    _ => return vec![d],
                };
                if slot.replace(w).is_some() {
                    return vec![d];
                }
            }
            if mode.is_none() && style.is_none() {
                return vec![d];
            }
            return vec![
                longhand(&d, "text-wrap-mode", mode.as_deref().unwrap_or("wrap")),
                longhand(&d, "text-wrap-style", style.as_deref().unwrap_or("auto")),
            ];
        }
        "word-wrap" => return vec![longhand(&d, "overflow-wrap", &d.value)],
        "all" => {
            let v = d.value.trim().to_ascii_lowercase();
            if !matches!(
                v.as_str(),
                "initial" | "inherit" | "unset" | "revert" | "revert-layer"
            ) {
                return vec![d];
            }
            let every = crate::style::Property::ALL.iter().map(|p| p.name());
            return every.map(|n| longhand(&d, n, &v)).collect();
        }
        _ => {}
    }
    if let Some(name) = physical_name(&d.property) {
        let one = longhand(&d, &name, &d.value);
        // `border-inline-start` is itself a shorthand.
        let written = d.property.clone();
        return expand_shorthand(Declaration {
            shorthand: None,
            ..one
        })
        .into_iter()
        .map(|l| Declaration {
            shorthand: Some(written.clone()),
            ..l
        })
        .collect();
    }
    let sides = ["top", "right", "bottom", "left"];
    let parts = values::split_components(&d.value);
    let four = |parts: &[String]| -> Option<[String; 4]> {
        match parts.len() {
            1 => Some([0, 0, 0, 0].map(|i| parts[i].clone())),
            2 => Some([0, 1, 0, 1].map(|i| parts[i].clone())),
            3 => Some([0, 1, 2, 1].map(|i| parts[i].clone())),
            4 => Some([0, 1, 2, 3].map(|i| parts[i].clone())),
            _ => None,
        }
    };
    let keyword = matches!(
        d.value.to_ascii_lowercase().as_str(),
        "inherit" | "initial" | "unset"
    );
    match d.property.as_str() {
        "text-decoration" => {
            let names = [
                "text-decoration-line",
                "text-decoration-style",
                "text-decoration-color",
                "text-decoration-thickness",
            ];
            if keyword {
                return names.iter().map(|n| longhand(&d, n, &d.value)).collect();
            }
            let mut lines: Vec<String> = Vec::new();
            let mut set: [Option<String>; 3] = [None, None, None];
            for p in &parts {
                let l = p.to_ascii_lowercase();
                let slot = match l.as_str() {
                    "underline" | "overline" | "line-through" | "none" if !lines.contains(&l) => {
                        lines.push(l);
                        continue;
                    }
                    "solid" | "double" | "dotted" | "dashed" | "wavy" => 0,
                    "auto" | "from-font" => 2,
                    _ if values::parse_length(&l).is_some() || l.ends_with('%') => 2,
                    _ => 1,
                };
                if set[slot].is_some() {
                    return vec![d];
                }
                set[slot] = Some(p.clone());
            }
            if lines.len() > 1 && lines.iter().any(|l| l == "none") {
                return vec![d];
            }
            let line = if lines.is_empty() {
                "none".to_string()
            } else {
                lines.join(" ")
            };
            let [style, color, thick] = set;
            let all = [
                longhand(&d, names[0], &line),
                longhand(&d, names[1], style.as_deref().unwrap_or("solid")),
                longhand(&d, names[2], color.as_deref().unwrap_or("currentcolor")),
                longhand(&d, names[3], thick.as_deref().unwrap_or("auto")),
            ];
            let good = |l: &Declaration| crate::style::accepts_plain(&l.property, &l.value);
            if all.iter().all(good) {
                all.to_vec()
            } else {
                vec![d]
            }
        }
        "inset" => {
            let vals = if keyword {
                Some([0; 4].map(|_| d.value.clone()))
            } else {
                four(&parts)
            };
            match vals {
                Some(v) => sides
                    .iter()
                    .zip(v.iter())
                    .map(|(s, v)| longhand(&d, s, v))
                    .collect(),
                None => vec![d],
            }
        }
        "inset-inline"
        | "inset-block"
        | "margin-inline"
        | "margin-block"
        | "padding-inline"
        | "padding-block"
        | "scroll-margin-inline"
        | "scroll-margin-block"
        | "scroll-padding-inline"
        | "scroll-padding-block" => {
            let (first, second) = match &parts[..] {
                _ if keyword => (&d.value, &d.value),
                [one] => (one, one),
                [a, b] => (a, b),
                _ => return vec![d],
            };
            let (what, axis) = d.property.rsplit_once('-').unwrap_or_default();
            let (a, b) = if axis == "inline" {
                ("left", "right")
            } else {
                ("top", "bottom")
            };
            let name = |s: &str| match what {
                "inset" => s.to_string(),
                _ => format!("{what}-{s}"),
            };
            vec![
                longhand(&d, &name(a), first),
                longhand(&d, &name(b), second),
            ]
        }
        "border-inline" | "border-block" => {
            let ends = if d.property == "border-inline" {
                ["border-left", "border-right"]
            } else {
                ["border-top", "border-bottom"]
            };
            ends.iter()
                .flat_map(|e| {
                    expand_shorthand(Declaration {
                        property: e.to_string(),
                        shorthand: None,
                        ..d.clone()
                    })
                })
                .map(|l| Declaration {
                    shorthand: Some(d.property.clone()),
                    ..l
                })
                .collect()
        }
        "margin" | "padding" | "scroll-margin" | "scroll-padding" => {
            let vals = if keyword {
                Some([0; 4].map(|_| d.value.clone()))
            } else {
                four(&parts)
            };
            match vals {
                Some(v) => sides
                    .iter()
                    .zip(v.iter())
                    .map(|(s, v)| longhand(&d, &format!("{}-{s}", d.property), v))
                    .collect(),
                None => vec![d],
            }
        }
        "border-width" | "border-style" | "border-color" => {
            let kind = d.property.trim_start_matches("border-").to_string();
            let vals = if keyword {
                Some([0; 4].map(|_| d.value.clone()))
            } else {
                four(&parts)
            };
            match vals {
                Some(v) => sides
                    .iter()
                    .zip(v.iter())
                    .map(|(s, v)| longhand(&d, &format!("border-{s}-{kind}"), v))
                    .collect(),
                None => vec![d],
            }
        }
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let targets: Vec<&str> = if d.property == "border" {
                sides.to_vec()
            } else {
                vec![d.property.trim_start_matches("border-")]
            };
            let (mut width, mut style, mut color) = (
                "medium".to_string(),
                "none".to_string(),
                "currentcolor".to_string(),
            );
            if keyword {
                width = d.value.clone();
                style = d.value.clone();
                color = d.value.clone();
            } else {
                for p in &parts {
                    let lp = p.to_ascii_lowercase();
                    if is_border_style(&lp) {
                        style = lp;
                    } else if values::parse_length(&lp).is_some()
                        || matches!(lp.as_str(), "thin" | "medium" | "thick")
                    {
                        width = lp;
                    } else {
                        color = p.clone();
                    }
                }
            }
            let mut out = Vec::new();
            for s in targets {
                out.push(longhand(&d, &format!("border-{s}-width"), &width));
                out.push(longhand(&d, &format!("border-{s}-style"), &style));
                out.push(longhand(&d, &format!("border-{s}-color"), &color));
            }
            out
        }
        "background" | "mask" => {
            // Color, the first layer's url() image or gradient, repeat,
            // position and size. Further layers are ignored. A mask has
            // the same parts, without a colour.
            let mask = d.property == "mask";
            let named = |mut list: Vec<Declaration>| {
                if mask {
                    list.retain(|d| d.property != "background-color");
                    for d in &mut list {
                        d.property = d.property.replacen("background", "mask", 1);
                    }
                }
                list
            };
            if keyword {
                return named(
                    [
                        "background-color",
                        "background-image",
                        "background-repeat",
                        "background-position",
                        "background-size",
                    ]
                    .iter()
                    .map(|p| longhand(&d, p, &d.value))
                    .collect(),
                );
            }
            // Only the last layer carries a colour; take the first layer's
            // image.
            let layer_list = crate::style::effects::split_commas(&d.value);
            let layers: Vec<&str> = layer_list.iter().map(String::as_str).collect();
            let last: Vec<String> = values::split_components(layers.last().copied().unwrap_or(""));
            let color = last.iter().rev().find(|p| values::is_color(p)).cloned();
            let first = values::split_components(layers.first().copied().unwrap_or(""));
            let mut image = "none".to_string();
            let mut repeat = "repeat".to_string();
            let mut pos: Vec<String> = Vec::new();
            let mut size: Vec<String> = Vec::new();
            let mut after_slash = false;
            for p in &first {
                let lp = p.to_ascii_lowercase();
                if lp.starts_with("url(") || lp.contains("gradient(") {
                    image = p.clone();
                } else if matches!(
                    lp.as_str(),
                    "repeat" | "repeat-x" | "repeat-y" | "no-repeat" | "space" | "round"
                ) {
                    repeat = lp;
                } else if lp == "/" {
                    after_slash = true;
                } else if let Some((a, b)) = lp.split_once('/') {
                    if !a.is_empty() {
                        pos.push(a.to_string());
                    }
                    if !b.is_empty() {
                        size.push(b.to_string());
                    }
                    after_slash = true;
                } else if matches!(lp.as_str(), "left" | "right" | "top" | "bottom" | "center")
                    || values::parse_length(&lp).is_some()
                {
                    if after_slash {
                        size.push(lp);
                    } else {
                        pos.push(lp);
                    }
                } else if after_slash && matches!(lp.as_str(), "cover" | "contain" | "auto") {
                    size.push(lp);
                }
            }
            let mut out = vec![
                longhand(
                    &d,
                    "background-color",
                    color.as_deref().unwrap_or("transparent"),
                ),
                longhand(&d, "background-image", &image),
                longhand(&d, "background-repeat", &repeat),
                longhand(
                    &d,
                    "background-position",
                    &if pos.is_empty() {
                        "0% 0%".to_string()
                    } else {
                        pos.join(" ")
                    },
                ),
            ];
            out.push(longhand(
                &d,
                "background-size",
                &if size.is_empty() {
                    "auto".to_string()
                } else {
                    size.join(" ")
                },
            ));
            named(out)
        }
        "border-radius" => {
            let before_slash = d.value.split('/').next().unwrap_or("").to_string();
            let parts = values::split_components(&before_slash);
            let vals = if keyword {
                Some([0; 4].map(|_| d.value.clone()))
            } else {
                four(&parts)
            };
            match vals {
                Some(v) => [
                    "border-top-left-radius",
                    "border-top-right-radius",
                    "border-bottom-right-radius",
                    "border-bottom-left-radius",
                ]
                .iter()
                .zip(v.iter())
                .map(|(p, v)| longhand(&d, p, v))
                .collect(),
                None => vec![d],
            }
        }
        "overflow" => {
            let (x, y) = match parts.len() {
                _ if keyword => (d.value.clone(), d.value.clone()),
                1 => (parts[0].clone(), parts[0].clone()),
                2 => (parts[0].clone(), parts[1].clone()),
                _ => return vec![d],
            };
            vec![
                longhand(&d, "overflow-x", &x),
                longhand(&d, "overflow-y", &y),
            ]
        }
        "list-style" => {
            let found = if keyword {
                Some(d.value.clone())
            } else {
                parts
                    .iter()
                    .map(|p| p.to_ascii_lowercase())
                    .find(|p| crate::style::ListStyle::read(p).is_some())
            };
            let inside = parts.iter().any(|p| p.eq_ignore_ascii_case("inside"));
            vec![
                longhand(&d, "list-style-type", found.as_deref().unwrap_or("disc")),
                longhand(
                    &d,
                    "list-style-position",
                    match (keyword, inside) {
                        (true, _) => &d.value,
                        (_, true) => "inside",
                        _ => "outside",
                    },
                ),
            ]
        }
        "font" => expand_font(&d, keyword).unwrap_or_else(|| vec![d]),
        "gap" | "grid-gap" => {
            let (row, col) = match parts.len() {
                _ if keyword => (d.value.clone(), d.value.clone()),
                1 => (parts[0].clone(), parts[0].clone()),
                2 => (parts[0].clone(), parts[1].clone()),
                _ => return vec![d],
            };
            vec![
                longhand(&d, "row-gap", &row),
                longhand(&d, "column-gap", &col),
            ]
        }
        "flex" => {
            // flex: none | auto | initial | <grow> [<shrink>] [<basis>]
            let lower: Vec<String> = parts.iter().map(|p| p.to_ascii_lowercase()).collect();
            let num = |t: &str| t.parse::<f32>().is_ok();
            let (grow, shrink, basis) = if keyword {
                (d.value.clone(), d.value.clone(), d.value.clone())
            } else {
                match lower
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .as_slice()
                {
                    ["none"] => ("0".into(), "0".into(), "auto".into()),
                    ["auto"] => ("1".into(), "1".into(), "auto".into()),
                    ["initial"] => ("0".into(), "1".into(), "auto".into()),
                    [g] if num(g) => (g.to_string(), "1".into(), "0%".into()),
                    [b] => ("1".into(), "1".into(), b.to_string()),
                    [g, s] if num(g) && num(s) => (g.to_string(), s.to_string(), "0%".into()),
                    [g, b] if num(g) => (g.to_string(), "1".into(), b.to_string()),
                    [b, g] if num(g) => (g.to_string(), "1".into(), b.to_string()),
                    [g, s, b] if num(g) && num(s) => (g.to_string(), s.to_string(), b.to_string()),
                    [b, g, s] if num(g) && num(s) => (g.to_string(), s.to_string(), b.to_string()),
                    _ => return vec![d],
                }
            };
            vec![
                longhand(&d, "flex-grow", &grow),
                longhand(&d, "flex-shrink", &shrink),
                longhand(&d, "flex-basis", &basis),
            ]
        }
        "flex-flow" => {
            if keyword {
                return vec![
                    longhand(&d, "flex-direction", &d.value),
                    longhand(&d, "flex-wrap", &d.value),
                ];
            }
            let mut dir = "row".to_string();
            let mut wrap = "nowrap".to_string();
            for p in &parts {
                let l = p.to_ascii_lowercase();
                match l.as_str() {
                    "row" | "row-reverse" | "column" | "column-reverse" => dir = l,
                    "nowrap" | "wrap" | "wrap-reverse" => wrap = l,
                    _ => return vec![d],
                }
            }
            vec![
                longhand(&d, "flex-direction", &dir),
                longhand(&d, "flex-wrap", &wrap),
            ]
        }
        "place-content" | "place-items" | "place-self" => {
            let (first, second) = match parts.len() {
                _ if keyword => (d.value.clone(), d.value.clone()),
                1 => (parts[0].clone(), parts[0].clone()),
                2 => (parts[0].clone(), parts[1].clone()),
                _ => return vec![d],
            };
            let name = match d.property.as_str() {
                "place-content" => "align-content",
                "place-items" => "align-items",
                _ => "align-self",
            };
            let other = match name {
                "align-content" => "justify-content",
                "align-items" => "justify-items",
                _ => "justify-self",
            };
            vec![longhand(&d, name, &first), longhand(&d, other, &second)]
        }
        "grid-row" | "grid-column" | "grid-area" => {
            let given = split_slash(&d.value);
            if given.is_empty() || given.len() > if d.property == "grid-area" { 4 } else { 2 } {
                return vec![d];
            }
            // A side left out repeats a name (`grid-area: main`), and is
            // `auto` otherwise.
            let side = |i: usize, from: usize| -> String {
                if keyword {
                    return d.value.clone();
                }
                if let Some(v) = given.get(i) {
                    return v.clone();
                }
                let v = given
                    .get(from)
                    .or(given.first())
                    .cloned()
                    .unwrap_or_default();
                let named = !v.is_empty()
                    && !v.contains(char::is_whitespace)
                    && !v.eq_ignore_ascii_case("auto")
                    && !v.eq_ignore_ascii_case("span")
                    && v.parse::<f32>().is_err();
                if named {
                    v
                } else {
                    "auto".into()
                }
            };
            match d.property.as_str() {
                "grid-row" => vec![
                    longhand(&d, "grid-row-start", &side(0, 0)),
                    longhand(&d, "grid-row-end", &side(1, 0)),
                ],
                "grid-column" => vec![
                    longhand(&d, "grid-column-start", &side(0, 0)),
                    longhand(&d, "grid-column-end", &side(1, 0)),
                ],
                _ => vec![
                    longhand(&d, "grid-row-start", &side(0, 0)),
                    longhand(&d, "grid-column-start", &side(1, 0)),
                    longhand(&d, "grid-row-end", &side(2, 0)),
                    longhand(&d, "grid-column-end", &side(3, 1)),
                ],
            }
        }
        "grid-template" | "grid" => match expand_grid(&d, keyword) {
            Some(v) => v,
            None => vec![d],
        },
        _ => vec![d],
    }
}

/// Split at the slashes outside brackets and quotes.
fn split_slash(v: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut place = Nest::default();
    for c in v.chars() {
        if place.plain(c) && c == '/' {
            out.push(String::new());
            continue;
        }
        out.last_mut().expect("never empty").push(c);
    }
    let out: Vec<String> = out.iter().map(|s| s.trim().to_string()).collect();
    if out.iter().any(String::is_empty) {
        return Vec::new();
    }
    out
}

/// `grid-template` and `grid`: `none`, `rows / columns`, rows of area
/// names with optional sizes, and (for `grid`) `auto-flow` on either side.
fn expand_grid(d: &Declaration, keyword: bool) -> Option<Vec<Declaration>> {
    let mut rows = "none".to_string();
    let mut columns = "none".to_string();
    let mut areas = "none".to_string();
    let mut flow = "row".to_string();
    let (mut auto_rows, mut auto_columns) = ("auto".to_string(), "auto".to_string());
    if keyword {
        for v in [
            &mut rows,
            &mut columns,
            &mut areas,
            &mut flow,
            &mut auto_rows,
            &mut auto_columns,
        ] {
            v.clone_from(&d.value);
        }
    } else if !d.value.trim().eq_ignore_ascii_case("none") {
        let sides = split_slash(&d.value);
        if sides.is_empty() || sides.len() > 2 {
            return None;
        }
        let first = &sides[0];
        // `auto-flow [dense] <size>?`
        let auto_side = |s: &str| -> Option<(bool, String)> {
            let words: Vec<&str> = s.split_whitespace().collect();
            words
                .iter()
                .any(|w| w.eq_ignore_ascii_case("auto-flow"))
                .then(|| {
                    let dense = words.iter().any(|w| w.eq_ignore_ascii_case("dense"));
                    let rest: Vec<&str> = words
                        .into_iter()
                        .filter(|w| {
                            !w.eq_ignore_ascii_case("auto-flow") && !w.eq_ignore_ascii_case("dense")
                        })
                        .collect();
                    let size = rest.join(" ");
                    (dense, if size.is_empty() { "auto".into() } else { size })
                })
        };
        let dense_word = |dense: bool| if dense { " dense" } else { "" };
        if first.contains(['"', '\'']) {
            let (r, a) = area_rows(first)?;
            rows = r;
            areas = a;
            if let Some(c) = sides.get(1) {
                columns.clone_from(c);
            }
        } else {
            let second = sides.get(1)?;
            match (d.property == "grid", auto_side(first), auto_side(second)) {
                (true, Some((dense, size)), None) => {
                    flow = format!("row{}", dense_word(dense));
                    auto_rows = size;
                    columns.clone_from(second);
                }
                (true, None, Some((dense, size))) => {
                    flow = format!("column{}", dense_word(dense));
                    auto_columns = size;
                    rows.clone_from(first);
                }
                (_, None, None) => {
                    rows.clone_from(first);
                    columns.clone_from(second);
                }
                _ => return None,
            }
        }
    }
    let mut out = vec![
        longhand(d, "grid-template-rows", &rows),
        longhand(d, "grid-template-columns", &columns),
        longhand(d, "grid-template-areas", &areas),
    ];
    if d.property == "grid" {
        out.push(longhand(d, "grid-auto-flow", &flow));
        out.push(longhand(d, "grid-auto-rows", &auto_rows));
        out.push(longhand(d, "grid-auto-columns", &auto_columns));
    }
    Some(out)
}

/// `[name]? "a b" 40px [name]? "c d" …` → (row sizes, area strings).
fn area_rows(v: &str) -> Option<(String, String)> {
    let (mut rows, mut areas) = (Vec::<String>::new(), Vec::<String>::new());
    let mut size_due = false;
    let mut rest = v.trim();
    while let Some(c) = rest.chars().next() {
        let end = match c {
            '"' | '\'' => rest[1..].find(c)? + 2,
            '[' => rest.find(']')? + 1,
            _ => {
                let mut depth = 0i32;
                rest.char_indices()
                    .find(|&(_, c)| {
                        match c {
                            '(' => depth += 1,
                            ')' => depth -= 1,
                            _ => {}
                        }
                        depth == 0 && (c.is_whitespace() || matches!(c, '"' | '\'' | '['))
                    })
                    .map_or(rest.len(), |(i, _)| i)
            }
        };
        let token = &rest[..end];
        match c {
            '"' | '\'' => {
                if size_due {
                    rows.push("auto".into());
                }
                areas.push(token.to_string());
                size_due = true;
            }
            '[' => {
                if size_due {
                    rows.push("auto".into());
                    size_due = false;
                }
                rows.push(token.to_string());
            }
            _ => {
                if !size_due {
                    return None;
                }
                rows.push(token.to_string());
                size_due = false;
            }
        }
        rest = rest[end..].trim_start();
    }
    if size_due {
        rows.push("auto".into());
    }
    (!areas.is_empty()).then(|| (rows.join(" "), areas.join(" ")))
}

/// `font: [style] [variant] [weight] size[/line-height] family`
fn expand_font(d: &Declaration, keyword: bool) -> Option<Vec<Declaration>> {
    if keyword {
        return Some(
            [
                "font-style",
                "font-weight",
                "font-size",
                "line-height",
                "font-family",
            ]
            .iter()
            .map(|p| longhand(d, p, &d.value))
            .collect(),
        );
    }
    let parts = values::split_components(&d.value);
    let mut weight = "normal".to_string();
    let mut style = "normal".to_string();
    let mut idx = 0;
    while idx < parts.len() {
        let p = parts[idx].to_ascii_lowercase();
        match p.as_str() {
            "italic" | "oblique" => style = p.clone(),
            "normal" | "small-caps" => {}
            "bold" | "bolder" | "lighter" => weight = p.clone(),
            _ if p.parse::<u32>().is_ok() => weight = p.clone(),
            _ => break,
        }
        idx += 1;
    }
    let size_part = parts.get(idx)?;
    let (size, line_height) = match size_part.split_once('/') {
        Some((s, lh)) => (s.to_string(), lh.to_string()),
        None => (size_part.clone(), "normal".to_string()),
    };
    let family = parts[idx + 1..].join(" ");
    if family.is_empty() {
        return None;
    }
    Some(vec![
        longhand(d, "font-style", &style),
        longhand(d, "font-weight", &weight),
        longhand(d, "font-size", &size),
        longhand(d, "line-height", &line_height),
        longhand(d, "font-family", &family),
    ])
}

pub fn is_border_style(s: &str) -> bool {
    matches!(
        s,
        "none"
            | "hidden"
            | "solid"
            | "dashed"
            | "dotted"
            | "double"
            | "groove"
            | "ridge"
            | "inset"
            | "outset"
    )
}
