//! Cognet 2.0 visual effects: gradients (`linear-gradient()`,
//! `radial-gradient()` and their `repeating-` forms), `box-shadow`, and the
//! `content` property of `::before` and `::after`.

use crate::css::values::{parse_color, parse_length, split_components, Color, Length};

/// Where a colour stop sits on the gradient line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StopPos {
    /// Fraction of the gradient line (0 to 1).
    Fraction(f32),
    /// Pixels from the start of the gradient line.
    Px(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientKind {
    /// Angle in degrees, CSS convention: 0deg points up, 90deg right,
    /// 180deg (the default) down.
    Linear { angle: f32 },
    /// An ellipse (or circle) centred at a fraction of the box.
    Radial { circle: bool, cx: f32, cy: f32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    pub kind: GradientKind,
    pub stops: Vec<(Option<StopPos>, Color)>,
    pub repeating: bool,
}

/// One `box-shadow` layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub dx: f32,
    pub dy: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
    pub inset: bool,
}

/// Split at top-level commas.
pub fn split_commas(v: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for c in v.chars() {
        match (quote, c) {
            (Some(q), _) if c == q => {
                quote = None;
                cur.push(c);
            }
            (Some(_), _) => cur.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                cur.push(c);
            }
            (None, '(') => {
                depth += 1;
                cur.push(c);
            }
            (None, ')') => {
                depth -= 1;
                cur.push(c);
            }
            (None, ',') if depth == 0 => {
                out.push(cur.trim().to_string());
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

fn px(l: Length, fs: f32, root: f32) -> Option<f32> {
    match l {
        Length::Px(v) => Some(v),
        Length::Em(v) => Some(v * fs),
        Length::Rem(v) => Some(v * root),
        _ => None,
    }
}

fn parse_angle(s: &str) -> Option<f32> {
    let s = s.trim().to_ascii_lowercase();
    let num = |suffix: &str| s.strip_suffix(suffix)?.trim().parse::<f32>().ok();
    if let Some(v) = num("deg") {
        return Some(v);
    }
    if let Some(v) = num("grad") {
        return Some(v * 0.9);
    }
    if let Some(v) = num("rad") {
        return Some(v.to_degrees());
    }
    if let Some(v) = num("turn") {
        return Some(v * 360.0);
    }
    if s == "0" {
        return Some(0.0);
    }
    None
}

fn parse_side(s: &str) -> Option<f32> {
    let words: Vec<&str> = s.split_whitespace().collect();
    if words.first() != Some(&"to") {
        return None;
    }
    let (mut x, mut y) = (0i32, 0i32);
    for w in &words[1..] {
        match *w {
            "left" => x = -1,
            "right" => x = 1,
            "top" => y = -1,
            "bottom" => y = 1,
            _ => return None,
        }
    }
    Some(match (x, y) {
        (0, -1) => 0.0,
        (1, 0) => 90.0,
        (0, 1) => 180.0,
        (-1, 0) => 270.0,
        // Corners: approximated as 45° diagonals (exact for squares).
        (1, -1) => 45.0,
        (1, 1) => 135.0,
        (-1, 1) => 225.0,
        (-1, -1) => 315.0,
        _ => return None,
    })
}

fn parse_stop(s: &str, fs: f32, root: f32) -> Option<Vec<(Option<StopPos>, Color)>> {
    let parts = split_components(s);
    let color_idx = parts.iter().position(|p| parse_color(p).is_some())?;
    let color = parse_color(&parts[color_idx])?;
    let mut positions = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        if i == color_idx {
            continue;
        }
        let pos = match parse_length(p)? {
            Length::Percent(v) => StopPos::Fraction(v / 100.0),
            l => StopPos::Px(px(l, fs, root)?),
        };
        positions.push(pos);
    }
    Some(match positions.len() {
        0 => vec![(None, color)],
        1 => vec![(Some(positions[0]), color)],
        _ => vec![(Some(positions[0]), color), (Some(positions[1]), color)],
    })
}

/// Parse the first gradient in a `background-image` value.
pub fn parse_gradient(value: &str, fs: f32, root: f32) -> Option<Gradient> {
    let lower = value.trim().to_ascii_lowercase();
    let (repeating, rest) = match lower.strip_prefix("repeating-") {
        Some(r) => (true, r),
        None => (false, lower.as_str()),
    };
    let (radial, args) = if let Some(a) = rest.strip_prefix("linear-gradient(") {
        (false, a)
    } else if let Some(a) = rest.strip_prefix("-webkit-linear-gradient(") {
        (false, a)
    } else {
        (true, rest.strip_prefix("radial-gradient(")?)
    };
    // The gradient's own closing parenthesis.
    let mut depth = 1;
    let mut end = None;
    for (i, c) in args.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let args = &args[..end?];
    let mut parts = split_commas(args);
    if parts.is_empty() {
        return None;
    }
    // `to right in oklab`: colours are mixed in sRGB whatever is asked.
    if parts[0].starts_with("in ") {
        parts.remove(0);
    } else if let Some((shape, _)) = parts[0].split_once(" in ") {
        parts[0] = shape.trim().to_string();
    }
    if parts.is_empty() {
        return None;
    }
    let kind = if radial {
        let first = parts[0].clone();
        if parse_stop(&first, fs, root).is_none() {
            parts.remove(0);
            let circle = first.contains("circle");
            let (mut cx, mut cy) = (0.5, 0.5);
            if let Some((_, at)) = first.split_once("at ") {
                let mut w: Vec<&str> = at.split_whitespace().collect();
                // `at top left` means x = left, y = top.
                if w.len() == 2
                    && matches!(w[0], "top" | "bottom")
                    && matches!(w[1], "left" | "right" | "center")
                {
                    w.swap(0, 1);
                }
                if w.len() == 1 && matches!(w[0], "top" | "bottom") {
                    w.insert(0, "center");
                }
                let f = |s: &str, horizontal: bool| -> Option<f32> {
                    match s {
                        "left" if horizontal => Some(0.0),
                        "right" if horizontal => Some(1.0),
                        "top" if !horizontal => Some(0.0),
                        "bottom" if !horizontal => Some(1.0),
                        "center" => Some(0.5),
                        _ => match parse_length(s)? {
                            Length::Percent(p) => Some(p / 100.0),
                            _ => None,
                        },
                    }
                };
                if let Some(x) = w.first().and_then(|s| f(s, true)) {
                    cx = x;
                }
                if let Some(y) = w.get(1).and_then(|s| f(s, false)) {
                    cy = y;
                }
            }
            GradientKind::Radial { circle, cx, cy }
        } else {
            GradientKind::Radial {
                circle: false,
                cx: 0.5,
                cy: 0.5,
            }
        }
    } else {
        let first = parts[0].clone();
        let angle = parse_angle(&first).or_else(|| parse_side(&first));
        match angle {
            Some(a) => {
                parts.remove(0);
                GradientKind::Linear { angle: a }
            }
            None => GradientKind::Linear { angle: 180.0 },
        }
    };
    let mut stops = Vec::new();
    for p in &parts {
        // A bare position is a colour hint; Cognet places stops evenly
        // around it instead of easing.
        if parse_color(p).is_none() && split_components(p).len() == 1 && parse_length(p).is_some() {
            continue;
        }
        stops.extend(parse_stop(p, fs, root)?);
    }
    if stops.len() < 2 {
        if stops.len() == 1 {
            let only = stops[0];
            stops.push(only);
        } else {
            return None;
        }
    }
    Some(Gradient {
        kind,
        stops,
        repeating,
    })
}

impl Gradient {
    /// Stops resolved to fractions of a gradient line `len` px long, in
    /// increasing order, as CSS Images 3 describes (missing positions are
    /// spread evenly between their neighbours).
    pub fn resolved_stops(&self, len: f32) -> Vec<(f32, Color)> {
        let n = self.stops.len();
        let mut pos: Vec<Option<f32>> = self
            .stops
            .iter()
            .map(|(p, _)| {
                p.map(|p| match p {
                    StopPos::Fraction(f) => f,
                    StopPos::Px(v) => {
                        if len > 0.0 {
                            v / len
                        } else {
                            0.0
                        }
                    }
                })
            })
            .collect();
        if pos[0].is_none() {
            pos[0] = Some(0.0);
        }
        if pos[n - 1].is_none() {
            pos[n - 1] = Some(1.0);
        }
        // Never go backwards.
        let mut max = f32::MIN;
        for p in pos.iter_mut().flatten() {
            if *p < max {
                *p = max;
            }
            max = *p;
        }
        let mut i = 0;
        while i < n {
            if pos[i].is_none() {
                let start = i - 1;
                let mut end = i;
                while pos[end].is_none() {
                    end += 1;
                }
                let (a, b) = (pos[start].unwrap(), pos[end].unwrap());
                let steps = (end - start) as f32;
                for (k, p) in pos.iter_mut().enumerate().take(end).skip(start + 1) {
                    *p = Some(a + (b - a) * (k - start) as f32 / steps);
                }
                i = end;
            }
            i += 1;
        }
        pos.into_iter()
            .zip(self.stops.iter().map(|(_, c)| *c))
            .map(|(p, c)| (p.unwrap_or(0.0), c))
            .collect()
    }

    pub fn css(&self) -> String {
        let stops: Vec<String> = self
            .stops
            .iter()
            .map(|(p, c)| {
                let col = format!("rgba({}, {}, {}, {:.2})", c.r, c.g, c.b, c.a as f32 / 255.0);
                match p {
                    Some(StopPos::Fraction(f)) => format!("{col} {}%", f * 100.0),
                    Some(StopPos::Px(v)) => format!("{col} {v}px"),
                    None => col,
                }
            })
            .collect();
        let pre = if self.repeating { "repeating-" } else { "" };
        match self.kind {
            GradientKind::Linear { angle } => {
                format!("{pre}linear-gradient({angle}deg, {})", stops.join(", "))
            }
            GradientKind::Radial { circle, cx, cy } => format!(
                "{pre}radial-gradient({} at {}% {}%, {})",
                if circle { "circle" } else { "ellipse" },
                cx * 100.0,
                cy * 100.0,
                stops.join(", ")
            ),
        }
    }
}

/// Parse `box-shadow`. `currentcolor` (the default) is `color`.
pub fn parse_shadows(value: &str, color: Color, fs: f32, root: f32) -> Option<Vec<Shadow>> {
    let v = value.trim().to_ascii_lowercase();
    if v == "none" {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for layer in split_commas(&v) {
        let mut inset = false;
        let mut lens = Vec::new();
        let mut col = None;
        for part in split_components(&layer) {
            if part == "inset" {
                inset = true;
            } else if let Some(l) = parse_length(&part) {
                lens.push(px(l, fs, root)?);
            } else if part == "currentcolor" {
                col = Some(color);
            } else {
                col = Some(parse_color(&part)?);
            }
        }
        if lens.len() < 2 || lens.len() > 4 {
            return None;
        }
        out.push(Shadow {
            dx: lens[0],
            dy: lens[1],
            blur: lens.get(2).copied().unwrap_or(0.0).max(0.0),
            spread: lens.get(3).copied().unwrap_or(0.0),
            color: col.unwrap_or(color),
            inset,
        });
    }
    Some(out)
}

/// One piece of a `content` value.
#[derive(Clone, Debug, PartialEq)]
pub enum ContentPart {
    Text(String),
    Attr(String),
    OpenQuote,
    CloseQuote,
    /// `counter()`, `url()` and others Cognet doesn't generate.
    Unsupported(String),
}

/// Parse `content`: `None` for `none`/`normal` (no box is generated).
pub fn parse_content(value: &str) -> Option<Option<Vec<ContentPart>>> {
    let t = value.trim();
    let lower = t.to_ascii_lowercase();
    if lower == "none" || lower == "normal" {
        return Some(None);
    }
    let mut parts = Vec::new();
    let mut chars = t.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        if c == '"' || c == '\'' {
            chars.next();
            let mut s = String::new();
            while let Some(ch) = chars.next() {
                if ch == c {
                    break;
                }
                if ch == '\\' {
                    // CSS escapes: \\XXXX (hex) or an escaped character.
                    let mut hex = String::new();
                    while let Some(&h) = chars.peek() {
                        if h.is_ascii_hexdigit() && hex.len() < 6 {
                            hex.push(h);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    if hex.is_empty() {
                        if let Some(e) = chars.next() {
                            if e != '\n' {
                                s.push(e);
                            }
                        }
                    } else {
                        if chars.peek() == Some(&' ') {
                            chars.next();
                        }
                        if let Some(ch) =
                            u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)
                        {
                            s.push(ch);
                        }
                    }
                    continue;
                }
                s.push(ch);
            }
            parts.push(ContentPart::Text(s));
            continue;
        }
        // An identifier or function.
        let mut word = String::new();
        let mut depth = 0;
        while let Some(&ch) = chars.peek() {
            if depth == 0 && ch.is_whitespace() {
                break;
            }
            if ch == '(' {
                depth += 1;
            }
            if ch == ')' {
                depth -= 1;
            }
            word.push(ch);
            chars.next();
            if depth == 0 && ch == ')' {
                break;
            }
        }
        let lw = word.to_ascii_lowercase();
        if let Some(inner) = lw.strip_prefix("attr(").and_then(|r| r.strip_suffix(')')) {
            parts.push(ContentPart::Attr(inner.trim().to_string()));
        } else if lw == "open-quote" {
            parts.push(ContentPart::OpenQuote);
        } else if lw == "close-quote" {
            parts.push(ContentPart::CloseQuote);
        } else if lw == "no-open-quote" || lw == "no-close-quote" {
        } else if lw.contains('(') || lw.starts_with('/') {
            // `counter(x)`, `url(…)`, alt text after `/`.
            if lw.starts_with('/') {
                break;
            }
            parts.push(ContentPart::Unsupported(word));
        } else {
            return None;
        }
    }
    Some(Some(parts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_gradients() {
        let g = parse_gradient("linear-gradient(to right, red, #00f 80%)", 16.0, 16.0).unwrap();
        assert_eq!(g.kind, GradientKind::Linear { angle: 90.0 });
        let s = g.resolved_stops(100.0);
        assert_eq!(s[0].0, 0.0);
        assert!((s[1].0 - 0.8).abs() < 1e-6);
        let g = parse_gradient("linear-gradient(45deg, red 0 50%, blue 50%)", 16.0, 16.0).unwrap();
        assert_eq!(g.stops.len(), 3, "a two-position stop is two stops");
        let g = parse_gradient("linear-gradient(red, yellow, green)", 16.0, 16.0).unwrap();
        let s = g.resolved_stops(200.0);
        assert!(
            (s[1].0 - 0.5).abs() < 1e-6,
            "missing positions spread evenly"
        );
        assert!(parse_gradient("url(a.png)", 16.0, 16.0).is_none());
    }

    #[test]
    fn radial_gradients() {
        let g = parse_gradient(
            "radial-gradient(circle at top left, #fff, rgba(0,0,0,0))",
            16.0,
            16.0,
        )
        .unwrap();
        assert_eq!(
            g.kind,
            GradientKind::Radial {
                circle: true,
                cx: 0.0,
                cy: 0.0
            }
        );
    }

    #[test]
    fn shadows() {
        let s = parse_shadows(
            "0 1px 3px rgba(0,0,0,.2), inset 0 0 0 1px red",
            Color::BLACK,
            16.0,
            16.0,
        )
        .unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].dy, s[0].blur), (1.0, 3.0));
        assert!(s[1].inset);
        assert_eq!(s[1].spread, 1.0);
        assert!(parse_shadows("none", Color::BLACK, 16.0, 16.0)
            .unwrap()
            .is_empty());
        assert!(parse_shadows("bogus", Color::BLACK, 16.0, 16.0).is_none());
    }

    #[test]
    fn content_values() {
        assert_eq!(parse_content("none"), Some(None));
        assert_eq!(
            parse_content(r#""→ " attr(href) "\201C""#),
            Some(Some(vec![
                ContentPart::Text("→ ".into()),
                ContentPart::Attr("href".into()),
                ContentPart::Text("\u{201C}".into()),
            ]))
        );
        assert_eq!(
            parse_content("\"\""),
            Some(Some(vec![ContentPart::Text("".into())]))
        );
        assert!(parse_content("bogus").is_none());
    }
}
