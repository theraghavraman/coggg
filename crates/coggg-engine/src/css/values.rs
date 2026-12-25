//! CSS value parsing: colors and lengths.

use super::math::Math;
use std::fmt;
use std::sync::Arc;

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
    ("antiquewhite", (250, 235, 215)),
    ("aquamarine", (127, 255, 212)),
    ("azure", (240, 255, 255)),
    ("bisque", (255, 228, 196)),
    ("blanchedalmond", (255, 235, 205)),
    ("blueviolet", (138, 43, 226)),
    ("burlywood", (222, 184, 135)),
    ("cadetblue", (95, 158, 160)),
    ("chartreuse", (127, 255, 0)),
    ("chocolate", (210, 105, 30)),
    ("cornflowerblue", (100, 149, 237)),
    ("cornsilk", (255, 248, 220)),
    ("darkcyan", (0, 139, 139)),
    ("darkgoldenrod", (184, 134, 11)),
    ("darkkhaki", (189, 183, 107)),
    ("darkmagenta", (139, 0, 139)),
    ("darkolivegreen", (85, 107, 47)),
    ("darkorchid", (153, 50, 204)),
    ("darksalmon", (233, 150, 122)),
    ("darkseagreen", (143, 188, 143)),
    ("darkslateblue", (72, 61, 139)),
    ("darkslategrey", (47, 79, 79)),
    ("darkturquoise", (0, 206, 209)),
    ("darkviolet", (148, 0, 211)),
    ("deeppink", (255, 20, 147)),
    ("deepskyblue", (0, 191, 255)),
    ("dimgrey", (105, 105, 105)),
    ("floralwhite", (255, 250, 240)),
    ("ghostwhite", (248, 248, 255)),
    ("greenyellow", (173, 255, 47)),
    ("indianred", (205, 92, 92)),
    ("lavenderblush", (255, 240, 245)),
    ("lawngreen", (124, 252, 0)),
    ("lemonchiffon", (255, 250, 205)),
    ("lightgoldenrodyellow", (250, 250, 210)),
    ("lightsalmon", (255, 160, 122)),
    ("lightseagreen", (32, 178, 170)),
    ("lightskyblue", (135, 206, 250)),
    ("lightslategray", (119, 136, 153)),
    ("lightslategrey", (119, 136, 153)),
    ("lightsteelblue", (176, 196, 222)),
    ("limegreen", (50, 205, 50)),
    ("mediumaquamarine", (102, 205, 170)),
    ("mediumblue", (0, 0, 205)),
    ("mediumorchid", (186, 85, 211)),
    ("mediumpurple", (147, 112, 219)),
    ("mediumseagreen", (60, 179, 113)),
    ("mediumslateblue", (123, 104, 238)),
    ("mediumspringgreen", (0, 250, 154)),
    ("mediumturquoise", (72, 209, 204)),
    ("mediumvioletred", (199, 21, 133)),
    ("midnightblue", (25, 25, 112)),
    ("moccasin", (255, 228, 181)),
    ("olivedrab", (107, 142, 35)),
    ("palegoldenrod", (238, 232, 170)),
    ("paleturquoise", (175, 238, 238)),
    ("palevioletred", (219, 112, 147)),
    ("peru", (205, 133, 63)),
    ("rosybrown", (188, 143, 143)),
    ("saddlebrown", (139, 69, 19)),
    ("sandybrown", (244, 164, 96)),
    ("slategrey", (112, 128, 144)),
    ("springgreen", (0, 255, 127)),
];

/// Parse a color (see [`super::color`]). `currentcolor` is handled by the
/// caller.
pub fn parse_color(input: &str) -> Option<Color> {
    super::color::parse(input)
}

/// Whether this is a colour, `currentcolor` included (alone or inside
/// `color-mix()`).
pub fn is_color(input: &str) -> bool {
    parse_color(&input.to_ascii_lowercase().replace("currentcolor", "black")).is_some()
}

pub(super) fn named_color(s: &str) -> Option<Color> {
    NAMED
        .iter()
        .find(|(n, _)| *n == s)
        .map(|(_, (r, g, b))| Color::rgb(*r, *g, *b))
}

/// A specified length, before resolution against a font size or a
/// containing block.
#[derive(Clone, Debug, PartialEq)]
pub enum Length {
    Px(f32),
    Em(f32),
    Rem(f32),
    Percent(f32),
    /// `calc(P% + Npx)`: a percentage of the containing block plus pixels.
    Calc(f32, f32),
    /// `min()`, `max()` or `clamp()` with a percentage in it.
    Math(Arc<Math>),
}

impl From<Math> for Length {
    fn from(m: Math) -> Length {
        match m {
            Math::Line(0.0, n) => Length::Px(n),
            Math::Line(p, 0.0) => Length::Percent(p),
            Math::Line(p, n) => Length::Calc(p, n),
            m => Length::Math(Arc::new(m)),
        }
    }
}

/// Parse a length. Unitless numbers other than zero are rejected, as in CSS.
pub fn parse_length(input: &str) -> Option<Length> {
    let s = input.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    // What style::vars leaves of a function that needs layout. A percentage
    // plus pixels stays both, even if one of them is 0.
    if let Some(inner) = s.strip_prefix("calc(").and_then(|r| r.strip_suffix("px)")) {
        let line = match (inner.split_once("% + "), inner.split_once("% - ")) {
            (Some((p, n)), _) => p.parse().ok().zip(n.parse().ok()),
            (_, Some((p, n))) => p.parse().ok().zip(n.parse::<f32>().ok().map(|n| -n)),
            _ => None,
        };
        if let Some((p, n)) = line {
            return Some(Length::Calc(p, n));
        }
    }
    if s.ends_with(')') {
        return crate::style::vars::parse_math(&s).map(Length::from);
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
