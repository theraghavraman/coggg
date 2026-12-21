//! CSS value parsing: colors and lengths.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const BLACK: Color = Color::rgb(0, 0, 0);
    pub const WHITE: Color = Color::rgb(255, 255, 255);
    pub const TRANSPARENT: Color = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };

    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color { r, g, b, a: 255 }
    }

    pub fn is_transparent(&self) -> bool {
        self.a == 0
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.a == 255 {
            write!(f, "rgb({}, {}, {})", self.r, self.g, self.b)
        } else if self.a == 0 {
            write!(f, "transparent")
        } else {
            write!(
                f,
                "rgba({}, {}, {}, {:.2})",
                self.r,
                self.g,
                self.b,
                self.a as f32 / 255.0
            )
        }
    }
}

const NAMED: &[(&str, (u8, u8, u8))] = &[
    ("black", (0, 0, 0)),
    ("silver", (192, 192, 192)),
    ("gray", (128, 128, 128)),
    ("grey", (128, 128, 128)),
    ("white", (255, 255, 255)),
    ("maroon", (128, 0, 0)),
    ("red", (255, 0, 0)),
    ("purple", (128, 0, 128)),
    ("fuchsia", (255, 0, 255)),
    ("magenta", (255, 0, 255)),
    ("green", (0, 128, 0)),
    ("lime", (0, 255, 0)),
    ("olive", (128, 128, 0)),
    ("yellow", (255, 255, 0)),
    ("navy", (0, 0, 128)),
    ("blue", (0, 0, 255)),
    ("teal", (0, 128, 128)),
    ("aqua", (0, 255, 255)),
    ("cyan", (0, 255, 255)),
    ("orange", (255, 165, 0)),
    ("aliceblue", (240, 248, 255)),
    ("beige", (245, 245, 220)),
    ("brown", (165, 42, 42)),
    ("coral", (255, 127, 80)),
    ("crimson", (220, 20, 60)),
    ("darkblue", (0, 0, 139)),
    ("darkgray", (169, 169, 169)),
    ("darkgrey", (169, 169, 169)),
    ("darkgreen", (0, 100, 0)),
    ("darkred", (139, 0, 0)),
    ("darkorange", (255, 140, 0)),
    ("darkslategray", (47, 79, 79)),
    ("dimgray", (105, 105, 105)),
    ("dodgerblue", (30, 144, 255)),
    ("firebrick", (178, 34, 34)),
    ("forestgreen", (34, 139, 34)),
    ("gainsboro", (220, 220, 220)),
    ("gold", (255, 215, 0)),
    ("goldenrod", (218, 165, 32)),
    ("honeydew", (240, 255, 240)),
    ("hotpink", (255, 105, 180)),
    ("indigo", (75, 0, 130)),
    ("ivory", (255, 255, 240)),
    ("khaki", (240, 230, 140)),
    ("lavender", (230, 230, 250)),
    ("lightblue", (173, 216, 230)),
    ("lightcoral", (240, 128, 128)),
    ("lightcyan", (224, 255, 255)),
    ("lightgray", (211, 211, 211)),
    ("lightgrey", (211, 211, 211)),
    ("lightgreen", (144, 238, 144)),
    ("lightpink", (255, 182, 193)),
    ("lightyellow", (255, 255, 224)),
    ("linen", (250, 240, 230)),
    ("mintcream", (245, 255, 250)),
    ("mistyrose", (255, 228, 225)),
    ("navajowhite", (255, 222, 173)),
    ("oldlace", (253, 245, 230)),
    ("orangered", (255, 69, 0)),
    ("orchid", (218, 112, 214)),
    ("palegreen", (152, 251, 152)),
    ("papayawhip", (255, 239, 213)),
    ("peachpuff", (255, 218, 185)),
    ("pink", (255, 192, 203)),
    ("plum", (221, 160, 221)),
    ("powderblue", (176, 224, 230)),
    ("rebeccapurple", (102, 51, 153)),
    ("royalblue", (65, 105, 225)),
    ("salmon", (250, 128, 114)),
    ("seagreen", (46, 139, 87)),
    ("seashell", (255, 245, 238)),
    ("sienna", (160, 82, 45)),
    ("skyblue", (135, 206, 235)),
    ("slateblue", (106, 90, 205)),
    ("slategray", (112, 128, 144)),
    ("snow", (255, 250, 250)),
    ("steelblue", (70, 130, 180)),
    ("tan", (210, 180, 140)),
    ("thistle", (216, 191, 216)),
    ("tomato", (255, 99, 71)),
    ("turquoise", (64, 224, 208)),
    ("violet", (238, 130, 238)),
    ("wheat", (245, 222, 179)),
    ("whitesmoke", (245, 245, 245)),
    ("yellowgreen", (154, 205, 50)),
];

fn hex_digit(c: u8) -> Option<u8> {
    (c as char).to_digit(16).map(|d| d as u8)
}

/// Parse a color. `currentcolor` is handled by the caller.
pub fn parse_color(input: &str) -> Option<Color> {
    let s = input.trim().to_ascii_lowercase();
    if s == "transparent" {
        return Some(Color::TRANSPARENT);
    }
    if let Some(hex) = s.strip_prefix('#') {
        let b = hex.as_bytes();
        let d: Option<Vec<u8>> = b.iter().map(|&c| hex_digit(c)).collect();
        let d = d?;
        return match d.len() {
            3 => Some(Color::rgb(d[0] * 17, d[1] * 17, d[2] * 17)),
            4 => Some(Color {
                r: d[0] * 17,
                g: d[1] * 17,
                b: d[2] * 17,
                a: d[3] * 17,
            }),
            6 => Some(Color::rgb(
                d[0] * 16 + d[1],
                d[2] * 16 + d[3],
                d[4] * 16 + d[5],
            )),
            8 => Some(Color {
                r: d[0] * 16 + d[1],
                g: d[2] * 16 + d[3],
                b: d[4] * 16 + d[5],
                a: d[6] * 16 + d[7],
            }),
            _ => None,
        };
    }
    if let Some(args) = s
        .strip_prefix("rgba(")
        .or_else(|| s.strip_prefix("rgb("))
        .and_then(|r| r.strip_suffix(')'))
    {
        let parts: Vec<&str> = args
            .split([',', '/', ' '])
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect();
        if parts.len() != 3 && parts.len() != 4 {
            return None;
        }
        let channel = |p: &str| -> Option<u8> {
            if let Some(pct) = p.strip_suffix('%') {
                let v: f32 = pct.parse().ok()?;
                Some((v.clamp(0.0, 100.0) * 2.55).round() as u8)
            } else {
                let v: f32 = p.parse().ok()?;
                Some(v.clamp(0.0, 255.0).round() as u8)
            }
        };
        let r = channel(parts[0])?;
        let g = channel(parts[1])?;
        let b = channel(parts[2])?;
        let a = if parts.len() == 4 {
            let p = parts[3];
            let v: f32 = if let Some(pct) = p.strip_suffix('%') {
                pct.parse::<f32>().ok()? / 100.0
            } else {
                p.parse().ok()?
            };
            (v.clamp(0.0, 1.0) * 255.0).round() as u8
        } else {
            255
        };
        return Some(Color { r, g, b, a });
    }
    NAMED
        .iter()
        .find(|(n, _)| *n == s)
        .map(|(_, (r, g, b))| Color::rgb(*r, *g, *b))
}

/// A specified length, before resolution against a font size or a
/// containing block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    Px(f32),
    Em(f32),
    Rem(f32),
    Percent(f32),
    /// `calc(P% + Npx)`: a percentage of the containing block plus pixels.
    Calc(f32, f32),
}

/// Parse a length. Unitless numbers other than zero are rejected, as in CSS.
pub fn parse_length(input: &str) -> Option<Length> {
    let s = input.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    // The form style::vars leaves for a calc() it can't finish.
    if let Some(inner) = s.strip_prefix("calc(").and_then(|r| r.strip_suffix("px)")) {
        let (p, n) = inner.split_once("% + ")?;
        return Some(Length::Calc(p.trim().parse().ok()?, n.trim().parse().ok()?));
    }
    let split = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+'))
        .unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let n: f32 = num.parse().ok()?;
    if !n.is_finite() {
        return None;
    }
    match unit {
        "" if n == 0.0 => Some(Length::Px(0.0)),
        "px" => Some(Length::Px(n)),
        "em" => Some(Length::Em(n)),
        "rem" => Some(Length::Rem(n)),
        "%" => Some(Length::Percent(n)),
        "pt" => Some(Length::Px(n * 96.0 / 72.0)),
        "pc" => Some(Length::Px(n * 16.0)),
        "in" => Some(Length::Px(n * 96.0)),
        "cm" => Some(Length::Px(n * 96.0 / 2.54)),
        "mm" => Some(Length::Px(n * 96.0 / 25.4)),
        "ex" | "ch" => Some(Length::Em(n * 0.5)),
        _ => None,
    }
}

/// Split a value into whitespace-separated components, keeping
/// parenthesised groups like `rgb(1, 2, 3)` together.
pub fn split_components(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    for c in value.chars() {
        match c {
            '(' => {
                depth += 1;
                cur.push(c);
            }
            ')' => {
                depth -= 1;
                cur.push(c);
            }
            c if c.is_whitespace() && depth <= 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}
