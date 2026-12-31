//! What happens to a box after it is laid out: `transform` and its kin,
//! `filter`, `clip-path`, blending. And the few properties about columns,
//! containers and animations that most elements never have, all kept as
//! text in [`super::ComputedStyle::drawn_text`] and read here once.

use super::{format_px, Property, Size};
use crate::css::math::Math;
use crate::css::values::{parse_color, parse_length, split_components, Color};

/// Properties that hardly any element sets. They cost nothing where they
/// aren't.
pub const RARE: &[Property] = &[
    Property::Transform,
    Property::Translate,
    Property::Rotate,
    Property::Scale,
    Property::TransformOrigin,
    Property::Perspective,
    Property::PerspectiveOrigin,
    Property::BackfaceVisibility,
    Property::TransformStyle,
    Property::Filter,
    Property::BackdropFilter,
    Property::ClipPath,
    Property::MixBlendMode,
    Property::Isolation,
    Property::WillChange,
    Property::ColumnCount,
    Property::ColumnWidth,
    Property::ColumnRuleWidth,
    Property::ColumnRuleStyle,
    Property::ColumnRuleColor,
    Property::ColumnFill,
    Property::ColumnSpan,
    Property::BreakBefore,
    Property::BreakAfter,
    Property::BreakInside,
    Property::ContainerType,
    Property::ContainerName,
    Property::TextAlignLast,
    Property::TextJustify,
    Property::TextWrapStyle,
    Property::TabSize,
    Property::LineBreak,
    Property::Hyphens,
    Property::HyphenateCharacter,
    Property::LineClamp,
    Property::WebkitBoxOrient,
    Property::ScrollBehavior,
    Property::ScrollMarginTop,
    Property::ScrollMarginRight,
    Property::ScrollMarginBottom,
    Property::ScrollMarginLeft,
    Property::ScrollPaddingTop,
    Property::ScrollPaddingRight,
    Property::ScrollPaddingBottom,
    Property::ScrollPaddingLeft,
    Property::Contain,
    Property::ContentVisibility,
    Property::ContainIntrinsicWidth,
    Property::ContainIntrinsicHeight,
    Property::AnimationName,
    Property::AnimationDuration,
    Property::AnimationDelay,
    Property::AnimationTimingFunction,
    Property::AnimationIterationCount,
    Property::AnimationDirection,
    Property::AnimationFillMode,
    Property::AnimationPlayState,
    Property::AnimationComposition,
    Property::TransitionProperty,
    Property::TransitionDuration,
    Property::TransitionDelay,
    Property::TransitionTimingFunction,
    Property::TransitionBehavior,
    Property::Appearance,
    Property::OutlineWidth,
    Property::OutlineStyle,
    Property::OutlineColor,
    Property::OutlineOffset,
    Property::Cursor,
    Property::TextDecorationStyle,
    Property::TextDecorationColor,
    Property::TextDecorationThickness,
    Property::TextUnderlinePosition,
    Property::TextUnderlineOffset,
];

/// The pointers a page may ask for with `cursor` (CSS UI 3), by the names
/// the window's own cursors have. Pictures of its own (`url()`) a page can't
/// show yet, so they aren't taken.
pub const CURSORS: &[&str] = &[
    "auto",
    "default",
    "none",
    "context-menu",
    "help",
    "pointer",
    "progress",
    "wait",
    "cell",
    "crosshair",
    "text",
    "vertical-text",
    "alias",
    "copy",
    "move",
    "no-drop",
    "not-allowed",
    "grab",
    "grabbing",
    "e-resize",
    "n-resize",
    "ne-resize",
    "nw-resize",
    "s-resize",
    "se-resize",
    "sw-resize",
    "w-resize",
    "ew-resize",
    "ns-resize",
    "nesw-resize",
    "nwse-resize",
    "col-resize",
    "row-resize",
    "all-scroll",
    "zoom-in",
    "zoom-out",
];

/// The pointer a box asks for: its place in [`CURSORS`], `None` for `auto`.
pub fn cursor_of(st: &super::ComputedStyle) -> Option<usize> {
    let t = st.drawn_text(Property::Cursor)?;
    CURSORS.iter().position(|c| *c == t).filter(|i| *i > 0)
}

pub fn is_rare(p: Property) -> bool {
    // They are the last in the list of all properties.
    p == Property::Transform || p >= Property::Translate
}

/// Lengths to pixels: of the element's font and the root's.
#[derive(Clone, Copy, Debug)]
pub struct Em {
    pub own: f32,
    pub root: f32,
}

// ---------------------------------------------------------------- matrices

/// A 4 × 4 matrix in the order CSS writes it (`matrix3d()`): column by
/// column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix(pub [f32; 16]);

impl Matrix {
    pub const ONE: Matrix = Matrix([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]);

    pub fn flat(a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) -> Matrix {
        let mut m = Matrix::ONE;
        (m.0[0], m.0[1], m.0[4], m.0[5]) = (a, b, c, d);
        (m.0[12], m.0[13]) = (e, f);
        m
    }

    pub fn shift(x: f32, y: f32, z: f32) -> Matrix {
        let mut m = Matrix::ONE;
        (m.0[12], m.0[13], m.0[14]) = (x, y, z);
        m
    }

    pub fn sized(x: f32, y: f32, z: f32) -> Matrix {
        let mut m = Matrix::ONE;
        (m.0[0], m.0[5], m.0[10]) = (x, y, z);
        m
    }

    /// Turned by `deg` around the axis.
    pub fn turned(axis: [f32; 3], deg: f32) -> Matrix {
        let len = axis.iter().map(|v| v * v).sum::<f32>().sqrt();
        if len == 0.0 {
            return Matrix::ONE;
        }
        let [x, y, z] = axis.map(|v| v / len);
        // Exact where people expect it.
        let (s, c) = match deg.rem_euclid(360.0) {
            0.0 => (0.0, 1.0),
            90.0 => (1.0, 0.0),
            180.0 => (0.0, -1.0),
            270.0 => (-1.0, 0.0),
            _ => {
                let r = f64::from(deg).to_radians();
                (r.sin() as f32, r.cos() as f32)
            }
        };
        let t = 1.0 - c;
        Matrix([
            t * x * x + c,
            t * x * y + s * z,
            t * x * z - s * y,
            0.0,
            t * x * y - s * z,
            t * y * y + c,
            t * y * z + s * x,
            0.0,
            t * x * z + s * y,
            t * y * z - s * x,
            t * z * z + c,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
        ])
    }

    pub fn seen_from(d: f32) -> Matrix {
        let mut m = Matrix::ONE;
        m.0[11] = -1.0 / d.max(1.0);
        m
    }

    /// First `o`, then this one.
    pub fn times(&self, o: &Matrix) -> Matrix {
        let (a, b) = (&self.0, &o.0);
        let mut out = [0.0; 16];
        for c in 0..4 {
            for r in 0..4 {
                out[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
            }
        }
        Matrix(out)
    }

    pub fn is_flat(&self) -> bool {
        let m = &self.0;
        [2, 3, 6, 7, 8, 9, 11, 14].iter().all(|i| m[*i] == 0.0) && m[10] == 1.0 && m[15] == 1.0
    }

    /// Where a point of the page goes.
    pub fn point(&self, x: f32, y: f32) -> (f32, f32) {
        let m = &self.0;
        let w = m[3] * x + m[7] * y + m[15];
        let w = if w.abs() < 1e-6 { 1e-6 } else { w };
        (
            (m[0] * x + m[4] * y + m[12]) / w,
            (m[1] * x + m[5] * y + m[13]) / w,
        )
    }

    /// The part that matters for the page, as a 3 × 3 matrix row by row, and
    /// its inverse. `None` for what is seen from the edge.
    pub fn back(&self) -> Option<[f32; 9]> {
        let m = &self.0;
        let [a, b, c, d, e, f, g, h, i] =
            [m[0], m[4], m[12], m[1], m[5], m[13], m[3], m[7], m[15]].map(f64::from);
        let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
        if det.abs() < 1e-9 || !det.is_finite() {
            return None;
        }
        let inv = [
            e * i - f * h,
            c * h - b * i,
            b * f - c * e,
            f * g - d * i,
            a * i - c * g,
            c * d - a * f,
            d * h - e * g,
            b * g - a * h,
            a * e - b * d,
        ];
        Some(inv.map(|v| (v / det) as f32))
    }

    /// Whether it does nothing but move the page's plane: then by how much.
    pub fn only_moves(&self) -> Option<(f32, f32)> {
        let m = &self.0;
        let one = m[0] == 1.0 && m[5] == 1.0 && m[15] == 1.0;
        let rest = [1, 3, 4, 7].iter().all(|i| m[*i] == 0.0);
        (one && rest).then_some((m[12], m[13]))
    }

    /// Whether the back of the box is seen.
    pub fn shows_back(&self) -> bool {
        let m = &self.0;
        // The z of the box's normal, once turned.
        m[0] * m[5] - m[4] * m[1] < 0.0
    }

    pub fn css(&self) -> String {
        let n = |v: f32| number(v);
        let m = &self.0;
        if self.is_flat() {
            let l = [m[0], m[1], m[4], m[5], m[12], m[13]].map(n);
            format!("matrix({})", l.join(", "))
        } else {
            format!("matrix3d({})", m.map(n).join(", "))
        }
    }
}

/// Apply the inverse from [`Matrix::back`] to a point.
pub fn back_at(inv: &[f32; 9], x: f32, y: f32) -> Option<(f32, f32)> {
    let w = inv[6] * x + inv[7] * y + inv[8];
    if w.abs() < 1e-9 {
        return None;
    }
    Some((
        (inv[0] * x + inv[1] * y + inv[2]) / w,
        (inv[3] * x + inv[4] * y + inv[5]) / w,
    ))
}

/// A number as CSS writes it: at most six places.
pub fn number(v: f32) -> String {
    let r = (f64::from(v) * 1e6).round() / 1e6;
    let r = if r == 0.0 { 0.0 } else { r };
    // As many digits as a float has.
    let short = format!("{v}");
    let long = format!("{r}");
    if short.len() < long.len() && !short.contains('e') && short.parse::<f32>() == Ok(v) {
        if v == 0.0 {
            "0".into()
        } else {
            short
        }
    } else {
        long
    }
}

pub fn size_css(s: &Size) -> String {
    match s {
        Size::Auto => "auto".into(),
        Size::Px(v) => format_px(*v),
        Size::Percent(p) => format!("{}%", number(*p)),
        Size::Calc(p, n) if *n < 0.0 => format!("calc({}% - {})", number(*p), format_px(-n)),
        Size::Calc(p, n) => format!("calc({}% + {})", number(*p), format_px(*n)),
        Size::Math(m) => m.to_string(),
        Size::Key(k) => k.css().into(),
        Size::FitIn(s) => format!("fit-content({})", size_css(s)),
    }
}

/// A length or percentage. A bare number other than 0 isn't one.
pub fn size(t: &str, em: Em) -> Option<Size> {
    let t = t.trim();
    if t.eq_ignore_ascii_case("auto") {
        return None;
    }
    let l = parse_length(t)?;
    let s = super::resolve_len(l, em.own, em.root);
    let ok = |v: f32| v.is_finite();
    match &s {
        Size::Px(v) | Size::Percent(v) => ok(*v),
        Size::Calc(a, b) => ok(*a) && ok(*b),
        Size::Math(_) => true,
        Size::Auto | Size::Key(_) | Size::FitIn(_) => false,
    }
    .then_some(s)
}

/// An angle in degrees. `calc()` has been worked out before.
pub fn angle(t: &str) -> Option<f32> {
    let t = t.trim();
    let t = calc_inside(t).unwrap_or(t);
    let units = [
        ("deg", 1.0),
        ("grad", 0.9),
        ("rad", 180.0 / std::f64::consts::PI),
        ("turn", 360.0),
    ];
    for (u, by) in units {
        if let Some(n) = t.strip_suffix(u) {
            // "grad" ends with "rad", too.
            if let Ok(v) = n.trim().parse::<f64>() {
                return Some((v * by) as f32).filter(|v| v.is_finite());
            }
        }
    }
    (t == "0").then_some(0.0)
}

fn calc_inside(t: &str) -> Option<&str> {
    let inner = t.strip_prefix("calc(")?.strip_suffix(')')?.trim();
    (!inner.contains([' ', '(', '*', '/'])).then_some(inner)
}

fn plain(t: &str) -> Option<f32> {
    let t = t.trim();
    let t = calc_inside(t).unwrap_or(t);
    let v: f32 = t.parse().ok()?;
    let odd = t.starts_with("inf") || t.starts_with("nan") || t.contains("inf");
    (v.is_finite() && !odd).then_some(v)
}

/// A number, or a percentage as a share of 1.
fn share(t: &str) -> Option<f32> {
    match t.trim().strip_suffix('%') {
        Some(p) => Some(plain(p)? / 100.0),
        None => plain(t),
    }
}

// --------------------------------------------------------------- transforms

#[derive(Clone, Debug, PartialEq)]
pub enum Move {
    Translate(Size, Size, f32),
    Scale(f32, f32, f32),
    Rotate([f32; 3], f32),
    Skew(f32, f32),
    Matrix(Matrix),
    /// `None` is `perspective(none)`.
    Perspective(Option<f32>),
}

const ZERO: Size = Size::Px(0.0);

/// `f(a, b) g(c)` as names and arguments.
pub fn functions(text: &str) -> Option<Vec<(String, String)>> {
    let mut out = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        let open = rest.find('(')?;
        let name = rest[..open].trim();
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return None;
        }
        let mut depth = 0;
        let close = rest.char_indices().find_map(|(i, c)| {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            (c == ')' && depth == 0).then_some(i)
        })?;
        out.push((
            name.to_ascii_lowercase(),
            rest[open + 1..close].trim().to_string(),
        ));
        rest = rest[close + 1..].trim_start();
    }
    Some(out)
}

/// Split at commas outside brackets.
pub fn commas(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut from) = (0, 0);
    for (i, c) in text.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                out.push(text[from..i].trim());
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(text[from..].trim());
    out
}

pub fn parse_transform(text: &str, em: Em) -> Option<Vec<Move>> {
    if text.trim() == "none" {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for (name, args) in functions(text)? {
        let a = commas(&args);
        let n = a.len();
        let len = |i: usize| match size(a.get(i)?, em)? {
            Size::Px(v) => Some(v),
            _ => None,
        };
        let one = match (name.as_str(), n) {
            ("translate", 1) => Move::Translate(size(a[0], em)?, ZERO, 0.0),
            ("translate", 2) => Move::Translate(size(a[0], em)?, size(a[1], em)?, 0.0),
            ("translate3d", 3) => Move::Translate(size(a[0], em)?, size(a[1], em)?, len(2)?),
            ("translatex", 1) => Move::Translate(size(a[0], em)?, ZERO, 0.0),
            ("translatey", 1) => Move::Translate(ZERO, size(a[0], em)?, 0.0),
            ("translatez", 1) => Move::Translate(ZERO, ZERO, len(0)?),
            ("scale", 1) => {
                let s = share(a[0])?;
                Move::Scale(s, s, 1.0)
            }
            ("scale", 2) => Move::Scale(share(a[0])?, share(a[1])?, 1.0),
            ("scale3d", 3) => Move::Scale(share(a[0])?, share(a[1])?, share(a[2])?),
            ("scalex", 1) => Move::Scale(share(a[0])?, 1.0, 1.0),
            ("scaley", 1) => Move::Scale(1.0, share(a[0])?, 1.0),
            ("scalez", 1) => Move::Scale(1.0, 1.0, share(a[0])?),
            ("rotate" | "rotatez", 1) => Move::Rotate([0.0, 0.0, 1.0], angle(a[0])?),
            ("rotatex", 1) => Move::Rotate([1.0, 0.0, 0.0], angle(a[0])?),
            ("rotatey", 1) => Move::Rotate([0.0, 1.0, 0.0], angle(a[0])?),
            ("rotate3d", 4) => {
                Move::Rotate([plain(a[0])?, plain(a[1])?, plain(a[2])?], angle(a[3])?)
            }
            ("skew", 1) | ("skewx", 1) => Move::Skew(angle(a[0])?, 0.0),
            ("skew", 2) => Move::Skew(angle(a[0])?, angle(a[1])?),
            ("skewy", 1) => Move::Skew(0.0, angle(a[0])?),
            ("matrix", 6) => {
                let v: Vec<f32> = a.iter().map(|t| plain(t)).collect::<Option<_>>()?;
                Move::Matrix(Matrix::flat(v[0], v[1], v[2], v[3], v[4], v[5]))
            }
            ("matrix3d", 16) => {
                let v: Vec<f32> = a.iter().map(|t| plain(t)).collect::<Option<_>>()?;
                Move::Matrix(Matrix(v.try_into().ok()?))
            }
            ("perspective", 1) if a[0] == "none" => Move::Perspective(None),
            ("perspective", 1) => Move::Perspective(Some(len(0).filter(|v| *v >= 0.0)?)),
            _ => return None,
        };
        out.push(one);
    }
    (!out.is_empty()).then_some(out)
}

impl Move {
    /// For a box of this size.
    pub fn matrix(&self, w: f32, h: f32) -> Matrix {
        match *self {
            Move::Translate(ref x, ref y, z) => {
                Matrix::shift(x.resolve(w).unwrap_or(0.0), y.resolve(h).unwrap_or(0.0), z)
            }
            Move::Scale(x, y, z) => Matrix::sized(x, y, z),
            Move::Rotate(axis, a) => Matrix::turned(axis, a),
            Move::Skew(x, y) => {
                let t = |a: f32| f64::from(a).to_radians().tan() as f32;
                Matrix::flat(1.0, t(y), t(x), 1.0, 0.0, 0.0)
            }
            Move::Matrix(m) => m,
            Move::Perspective(d) => d.map_or(Matrix::ONE, Matrix::seen_from),
        }
    }

    pub fn css(&self) -> String {
        let deg = |a: f32| format!("{}deg", number(a));
        match *self {
            Move::Translate(ref x, ref y, z) if z != 0.0 => {
                let l = [size_css(x), size_css(y), format_px(z)];
                format!("translate3d({})", l.join(", "))
            }
            Move::Translate(ref x, ref y, _) => {
                format!("translate({}, {})", size_css(x), size_css(y))
            }
            Move::Scale(x, y, z) if z != 1.0 => {
                format!("scale3d({}, {}, {})", number(x), number(y), number(z))
            }
            Move::Scale(x, y, _) => format!("scale({}, {})", number(x), number(y)),
            Move::Rotate([0.0, 0.0, 1.0], a) => format!("rotate({})", deg(a)),
            Move::Rotate([x, y, z], a) => format!(
                "rotate3d({}, {}, {}, {})",
                number(x),
                number(y),
                number(z),
                deg(a)
            ),
            Move::Skew(x, y) => format!("skew({}, {})", deg(x), deg(y)),
            Move::Matrix(m) => m.css(),
            Move::Perspective(None) => "perspective(none)".into(),
            Move::Perspective(Some(d)) => format!("perspective({})", format_px(d)),
        }
    }
}

// ------------------------------------------------------------------ filters

#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    Blur(f32),
    Brightness(f32),
    Contrast(f32),
    Grayscale(f32),
    HueRotate(f32),
    Invert(f32),
    Opacity(f32),
    Saturate(f32),
    Sepia(f32),
    DropShadow {
        dx: f32,
        dy: f32,
        blur: f32,
        color: Color,
    },
    /// One that a drawing defines, as it was written. CoGgg passes over it.
    Url(std::sync::Arc<str>),
}

pub fn parse_filter(text: &str, em: Em) -> Option<Vec<Filter>> {
    if text.trim() == "none" {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for (name, arg) in functions(text)? {
        if name == "url" {
            let inner = arg.trim_matches(['"', '\'']);
            out.push(Filter::Url(inner.into()));
            continue;
        }
        let amount = |most: f32| match arg.as_str() {
            "" => Some(1.0),
            a => share(a).filter(|v| *v >= 0.0).map(|v| v.min(most)),
        };
        let px = |t: &str| match size(t, em)? {
            Size::Px(v) => Some(v),
            _ => None,
        };
        const ANY: f32 = f32::MAX;
        out.push(match name.as_str() {
            "blur" if arg.is_empty() => Filter::Blur(0.0),
            "blur" => Filter::Blur(px(&arg).filter(|v| *v >= 0.0)?),
            "brightness" => Filter::Brightness(amount(ANY)?),
            "contrast" => Filter::Contrast(amount(ANY)?),
            "grayscale" => Filter::Grayscale(amount(1.0)?),
            "hue-rotate" if arg.is_empty() => Filter::HueRotate(0.0),
            "hue-rotate" => Filter::HueRotate(angle(&arg)?),
            "invert" => Filter::Invert(amount(1.0)?),
            "opacity" => Filter::Opacity(amount(1.0)?),
            "saturate" => Filter::Saturate(amount(ANY)?),
            "sepia" => Filter::Sepia(amount(1.0)?),
            "drop-shadow" => {
                let parts = split_components(&arg);
                let mut lens = Vec::new();
                let mut color = None;
                for p in &parts {
                    match px(p) {
                        Some(v) => lens.push(v),
                        None if color.is_none() => color = Some(parse_color(p)?),
                        None => return None,
                    }
                }
                let (dx, dy, blur) = match lens[..] {
                    [x, y] => (x, y, 0.0),
                    [x, y, b] if b >= 0.0 => (x, y, b),
                    _ => return None,
                };
                Filter::DropShadow {
                    dx,
                    dy,
                    blur,
                    color: color.unwrap_or(Color::BLACK),
                }
            }
            _ => return None,
        });
    }
    Some(out)
}

fn color_css(c: Color) -> String {
    if c.a == 255 {
        format!("rgb({}, {}, {})", c.r, c.g, c.b)
    } else {
        let a = f32::from(c.a) / 255.0;
        let two = (a * 100.0).round() / 100.0;
        let a = if (two * 255.0).round() as u8 == c.a {
            two
        } else {
            (a * 1000.0).round() / 1000.0
        };
        format!("rgba({}, {}, {}, {})", c.r, c.g, c.b, number(a))
    }
}

impl Filter {
    pub fn css(&self) -> String {
        match *self {
            Filter::Url(ref u) => format!("url(\"{u}\")"),
            Filter::Blur(v) => format!("blur({})", format_px(v)),
            Filter::Brightness(v) => format!("brightness({})", number(v)),
            Filter::Contrast(v) => format!("contrast({})", number(v)),
            Filter::Grayscale(v) => format!("grayscale({})", number(v)),
            Filter::HueRotate(v) => format!("hue-rotate({}deg)", number(v)),
            Filter::Invert(v) => format!("invert({})", number(v)),
            Filter::Opacity(v) => format!("opacity({})", number(v)),
            Filter::Saturate(v) => format!("saturate({})", number(v)),
            Filter::Sepia(v) => format!("sepia({})", number(v)),
            Filter::DropShadow {
                dx,
                dy,
                blur,
                color,
            } => format!(
                "drop-shadow({} {} {} {})",
                color_css(color),
                format_px(dx),
                format_px(dy),
                format_px(blur)
            ),
        }
    }

    /// How far it reaches over the edge of what it is used on.
    pub fn reach(&self) -> f32 {
        match *self {
            Filter::Blur(v) => v * 3.0,
            Filter::DropShadow { dx, dy, blur, .. } => dx.abs().max(dy.abs()) + blur * 1.5,
            _ => 0.0,
        }
    }
}

// --------------------------------------------------------------- clip shapes

/// A piece of an outline, in the page's coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    To(f32, f32),
    Line(f32, f32),
    Curve([f32; 6]),
    Close,
}

/// An outline, and whether parts inside parts are holes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
    pub segs: Vec<Seg>,
    pub holes: bool,
}

impl Outline {
    pub fn shift(&mut self, dx: f32, dy: f32) {
        for s in &mut self.segs {
            match s {
                Seg::To(x, y) | Seg::Line(x, y) => {
                    *x += dx;
                    *y += dy;
                }
                Seg::Curve(p) => {
                    for (i, v) in p.iter_mut().enumerate() {
                        *v += if i % 2 == 0 { dx } else { dy };
                    }
                }
                Seg::Close => {}
            }
        }
    }

    pub fn scale(&mut self, k: f32) {
        for s in &mut self.segs {
            match s {
                Seg::To(x, y) | Seg::Line(x, y) => {
                    *x *= k;
                    *y *= k;
                }
                Seg::Curve(p) => p.iter_mut().for_each(|v| *v *= k),
                Seg::Close => {}
            }
        }
    }

    pub fn bounds(&self) -> crate::layout::Rect {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        let mut add = |x: f32, y: f32| {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        };
        for s in &self.segs {
            match s {
                Seg::To(x, y) | Seg::Line(x, y) => add(*x, *y),
                Seg::Curve(p) => p.as_chunks::<2>().0.iter().for_each(|p| add(p[0], p[1])),
                Seg::Close => {}
            }
        }
        if x0 > x1 {
            return crate::layout::Rect::new(0.0, 0.0, 0.0, 0.0);
        }
        crate::layout::Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    /// Its corners, curves as short lines: one list for each part.
    pub fn flat(&self) -> Vec<Vec<(f32, f32)>> {
        let mut all: Vec<Vec<(f32, f32)>> = Vec::new();
        for s in &self.segs {
            match s {
                Seg::To(x, y) => all.push(vec![(*x, *y)]),
                Seg::Line(x, y) => {
                    if let Some(l) = all.last_mut() {
                        l.push((*x, *y));
                    }
                }
                Seg::Curve([a, b, c, d, x, y]) => {
                    let Some(l) = all.last_mut() else { continue };
                    let Some(&(px, py)) = l.last() else { continue };
                    const STEPS: usize = 16;
                    for i in 1..=STEPS {
                        let t = i as f32 / STEPS as f32;
                        let u = 1.0 - t;
                        let at = |p: f32, q: f32, r: f32, s: f32| {
                            u * u * u * p
                                + 3.0 * u * u * t * q
                                + 3.0 * u * t * t * r
                                + t * t * t * s
                        };
                        l.push((at(px, *a, *c, *x), at(py, *b, *d, *y)));
                    }
                }
                Seg::Close => {
                    if let Some(p) = all.last().and_then(|l| l.first()).copied() {
                        all.push(vec![p]);
                    }
                }
            }
        }
        all.retain(|l| l.len() > 2);
        all
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        let mut winds = 0;
        for l in self.flat() {
            for i in 0..l.len() {
                let (a, b) = (l[i], l[(i + 1) % l.len()]);
                if (a.1 <= y) != (b.1 <= y) {
                    let at = a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0);
                    if at > x {
                        winds += if b.1 > a.1 { 1 } else { -1 };
                    }
                }
            }
        }
        if self.holes {
            winds % 2 != 0
        } else {
            winds != 0
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reach {
    Closest,
    Farthest,
    Len(Size),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Inset([Size; 4], [Size; 4]),
    Circle(Reach, (Size, Size)),
    Ellipse(Reach, Reach, (Size, Size)),
    Polygon(bool, Vec<(Size, Size)>),
    Path(bool, String),
    /// Only a box: `clip-path: padding-box`.
    Whole,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum RefBox {
    #[default]
    Border,
    Padding,
    Content,
    Margin,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClipPath {
    pub shape: Shape,
    pub of: RefBox,
}

const HALF: Size = Size::Percent(50.0);

/// `100% - s`.
fn less_than_whole(s: &Size) -> Size {
    Size::from_math(Math::Line(100.0, 0.0).plus(s.to_math().times(-1.0)))
}

/// `center`, `10px 20%`, `right 10px bottom 5px` …
pub fn parse_position(text: &str, em: Em) -> Option<(Size, Size)> {
    let words = split_components(text);
    let side = |w: &str| match w {
        "left" => Some((0, 0.0)),
        "right" => Some((0, 100.0)),
        "top" => Some((1, 0.0)),
        "bottom" => Some((1, 100.0)),
        "center" => Some((2, 50.0)),
        _ => None,
    };
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let from_end = |s: Size| match s {
        Size::Px(v) => Size::Calc(100.0, -v),
        Size::Percent(p) => Size::Percent(100.0 - p),
        Size::Calc(p, v) => Size::Calc(100.0 - p, -v),
        Size::Math(_) => less_than_whole(&s),
        Size::Auto | Size::Key(_) | Size::FitIn(_) => Size::Auto,
    };
    match words[..] {
        [a] => match side(a) {
            Some((1, v)) => Some((HALF, Size::Percent(v))),
            Some((_, v)) => Some((Size::Percent(v), HALF)),
            None => Some((size(a, em)?, HALF)),
        },
        [a, b] => match (side(a), side(b)) {
            (Some((1, y)), Some((0 | 2, x))) | (Some((2, y)), Some((0, x))) => {
                Some((Size::Percent(x), Size::Percent(y)))
            }
            (Some((0 | 2, x)), Some((1 | 2, y))) => Some((Size::Percent(x), Size::Percent(y))),
            (Some((0 | 2, x)), None) => Some((Size::Percent(x), size(b, em)?)),
            (None, Some((1 | 2, y))) => Some((size(a, em)?, Size::Percent(y))),
            (None, None) => Some((size(a, em)?, size(b, em)?)),
            _ => None,
        },
        [a, b, c, d] => {
            let one = |s: &str, v: &str| {
                let (axis, end) = side(s).filter(|s| s.0 < 2)?;
                let v = size(v, em)?;
                Some((axis, if end > 0.0 { from_end(v) } else { v }))
            };
            match (one(a, b)?, one(c, d)?) {
                ((0, x), (1, y)) | ((1, y), (0, x)) => Some((x, y)),
                _ => None,
            }
        }
        _ => None,
    }
}

fn radii(text: &str, em: Em) -> Option<[Size; 4]> {
    let first = text.split('/').next()?;
    let l: Vec<Size> = split_components(first)
        .iter()
        .map(|t| size(t, em))
        .collect::<Option<_>>()?;
    four(&l)
}

fn four<T: Clone>(l: &[T]) -> Option<[T; 4]> {
    let which = match l.len() {
        1 => [0; 4],
        2 => [0, 1, 0, 1],
        3 => [0, 1, 2, 1],
        4 => [0, 1, 2, 3],
        _ => return None,
    };
    Some(which.map(|i| l[i].clone()))
}

pub fn parse_clip_path(text: &str, em: Em) -> Option<ClipPath> {
    let text = text.trim();
    let mut of = None;
    let mut shape = None;
    for part in split_components(text) {
        let b = match part.as_str() {
            "border-box" | "stroke-box" | "view-box" => Some(RefBox::Border),
            "padding-box" => Some(RefBox::Padding),
            "content-box" | "fill-box" => Some(RefBox::Content),
            "margin-box" => Some(RefBox::Margin),
            _ => None,
        };
        if let Some(b) = b {
            if of.replace(b).is_some() {
                return None;
            }
            continue;
        }
        if shape.is_some() {
            return None;
        }
        let (name, args) = functions(&part)?.pop()?;
        let (before, at) = match args.rsplit_once("at ") {
            Some((b, p)) if b.is_empty() || b.ends_with(' ') => (b.trim(), Some(p)),
            _ => (args.as_str(), None),
        };
        let place = || match at {
            Some(p) => parse_position(p, em),
            None => Some((HALF, HALF)),
        };
        let reach = |t: &str| {
            Some(match t {
                "closest-side" => Reach::Closest,
                "farthest-side" => Reach::Farthest,
                t => Reach::Len(
                    size(t, em)
                        .filter(|s| !matches!(s, Size::Px(v) | Size::Percent(v) if *v < 0.0))?,
                ),
            })
        };
        let rule = |args: &str| -> (bool, String) {
            match args.split_once(',') {
                Some((r, rest)) if r.trim() == "evenodd" => (true, rest.trim().into()),
                Some((r, rest)) if r.trim() == "nonzero" => (false, rest.trim().into()),
                _ => (false, args.into()),
            }
        };
        shape = Some(match name.as_str() {
            "inset" => {
                let (sides, round) = match args.split_once("round ") {
                    Some((a, r)) => (a, radii(r, em)?),
                    None => (args.as_str(), [ZERO; 4]),
                };
                let l: Vec<Size> = split_components(sides)
                    .iter()
                    .map(|t| size(t, em))
                    .collect::<Option<_>>()?;
                Shape::Inset(four(&l)?, round)
            }
            "xywh" | "rect" => {
                let (nums, round) = match args.split_once("round ") {
                    Some((a, r)) => (a, radii(r, em)?),
                    None => (args.as_str(), [ZERO; 4]),
                };
                let words = split_components(nums);
                let [a, b, c, d] = &words[..] else {
                    return None;
                };
                let full = |s: Size| match s {
                    Size::Px(v) => Size::Calc(100.0, -v),
                    Size::Percent(p) => Size::Percent(100.0 - p),
                    Size::Calc(p, v) => Size::Calc(100.0 - p, -v),
                    Size::Math(_) => less_than_whole(&s),
                    Size::Auto | Size::Key(_) | Size::FitIn(_) => ZERO,
                };
                let sum = |a: &Size, b: &Size| match a.to_math().plus(b.to_math()) {
                    Math::Line(p, v) => Size::Calc(p, v),
                    m => Size::from_math(m),
                };
                let sides = if name == "rect" {
                    let or = |t: &str, end: bool| match t {
                        "auto" => Some(ZERO),
                        t => size(t, em).map(|s| if end { full(s) } else { s }),
                    };
                    [or(a, false)?, or(b, true)?, or(c, true)?, or(d, false)?]
                } else {
                    let (x, y) = (size(a, em)?, size(b, em)?);
                    let (w, h) = (size(c, em)?, size(d, em)?);
                    [y.clone(), full(sum(&x, &w)), full(sum(&y, &h)), x]
                };
                Shape::Inset(sides, round)
            }
            "circle" => {
                let r = if before.is_empty() {
                    Reach::Closest
                } else {
                    reach(before)?
                };
                Shape::Circle(r, place()?)
            }
            "ellipse" => {
                let words = split_components(before);
                let (a, b) = match &words[..] {
                    [] => (Reach::Closest, Reach::Closest),
                    [a, b] => (reach(a)?, reach(b)?),
                    _ => return None,
                };
                Shape::Ellipse(a, b, place()?)
            }
            "polygon" => {
                let (holes, rest) = rule(&args);
                let points = commas(&rest)
                    .into_iter()
                    .map(|p| match &split_components(p)[..] {
                        [x, y] => Some((size(x, em)?, size(y, em)?)),
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>()?;
                Shape::Polygon(holes, points)
            }
            "path" => {
                let (holes, rest) = rule(&args);
                let d = rest.trim_matches(['"', '\'']).to_string();
                parse_path(&d)?;
                Shape::Path(holes, d)
            }
            _ => return None,
        });
    }
    if shape.is_none() && of.is_none() {
        return None;
    }
    Some(ClipPath {
        shape: shape.unwrap_or(Shape::Whole),
        of: of.unwrap_or_default(),
    })
}

impl ClipPath {
    pub fn css(&self) -> String {
        let at = |p: &(Size, Size)| format!("at {} {}", size_css(&p.0), size_css(&p.1));
        let reach = |r: &Reach| match r {
            Reach::Closest => "closest-side".to_string(),
            Reach::Farthest => "farthest-side".into(),
            Reach::Len(s) => size_css(s),
        };
        let shortest = |l: &[Size; 4]| {
            let n = if l[1] != l[3] {
                4
            } else if l[0] != l[2] {
                3
            } else if l[0] != l[1] {
                2
            } else {
                1
            };
            l[..n].iter().map(size_css).collect::<Vec<_>>().join(" ")
        };
        let shape = match &self.shape {
            Shape::Inset(s, r) if *r == [ZERO; 4] => format!("inset({})", shortest(s)),
            Shape::Inset(s, r) => format!("inset({} round {})", shortest(s), shortest(r)),
            Shape::Circle(Reach::Closest, p) => format!("circle({})", at(p)),
            Shape::Circle(r, p) => format!("circle({} {})", reach(r), at(p)),
            Shape::Ellipse(Reach::Closest, Reach::Closest, p) => format!("ellipse({})", at(p)),
            Shape::Ellipse(a, b, p) => format!("ellipse({} {} {})", reach(a), reach(b), at(p)),
            Shape::Polygon(holes, l) => {
                let l: Vec<String> = l
                    .iter()
                    .map(|(x, y)| format!("{} {}", size_css(x), size_css(y)))
                    .collect();
                let rule = if *holes { "evenodd, " } else { "" };
                format!("polygon({rule}{})", l.join(", "))
            }
            Shape::Path(true, d) => format!("path(evenodd, \"{d}\")"),
            Shape::Path(false, d) => format!("path(\"{d}\")"),
            Shape::Whole => String::new(),
        };
        let of = match self.of {
            RefBox::Border if self.shape != Shape::Whole => "",
            RefBox::Border => "border-box",
            RefBox::Padding => "padding-box",
            RefBox::Content => "content-box",
            RefBox::Margin => "margin-box",
        };
        format!("{shape} {of}").trim().to_string()
    }

    /// The outline for a reference box at (`x`, `y`) of `w` × `h`.
    pub fn outline(&self, x: f32, y: f32, w: f32, h: f32) -> Outline {
        self.outline_round(x, y, w, h, [0.0; 4])
    }

    /// The outline for a reference box whose corners are rounded by `radii`
    /// (top left first), as the box's own `border-radius` rounds them: a
    /// shape box alone keeps the box's corners (CSS Shapes 1, 4.2).
    pub fn outline_round(&self, x: f32, y: f32, w: f32, h: f32, radii: [f32; 4]) -> Outline {
        let of = |s: &Size, all: f32| s.resolve(all).unwrap_or(0.0);
        let mut segs = Vec::new();
        let mut holes = false;
        match &self.shape {
            Shape::Whole => rounded(&mut segs, (x, y, w, h), radii.map(|r| r.max(0.0))),
            Shape::Inset(s, r) => {
                let (t, b) = (of(&s[0], h), of(&s[2], h));
                let (rt, l) = (of(&s[1], w), of(&s[3], w));
                let (nw, nh) = ((w - l - rt).max(0.0), (h - t - b).max(0.0));
                rounded(
                    &mut segs,
                    (x + l, y + t, nw, nh),
                    r.each_ref().map(|r| of(r, w).max(0.0)),
                );
            }
            Shape::Circle(r, p) => {
                let (cx, cy) = (of(&p.0, w), of(&p.1, h));
                let sides = [cx.abs(), (w - cx).abs(), cy.abs(), (h - cy).abs()];
                let r = match r {
                    Reach::Closest => sides.into_iter().fold(f32::MAX, f32::min),
                    Reach::Farthest => sides.into_iter().fold(0.0, f32::max),
                    Reach::Len(s) => of(s, (w * w + h * h).sqrt() / std::f32::consts::SQRT_2),
                };
                oval(&mut segs, x + cx, y + cy, r, r);
            }
            Shape::Ellipse(a, b, p) => {
                let (cx, cy) = (of(&p.0, w), of(&p.1, h));
                let one = |r: &Reach, c: f32, all: f32| match r {
                    Reach::Closest => c.abs().min((all - c).abs()),
                    Reach::Farthest => c.abs().max((all - c).abs()),
                    Reach::Len(s) => of(s, all),
                };
                oval(&mut segs, x + cx, y + cy, one(a, cx, w), one(b, cy, h));
            }
            Shape::Polygon(even, l) => {
                holes = *even;
                for (i, p) in l.iter().enumerate() {
                    let (px, py) = (x + of(&p.0, w), y + of(&p.1, h));
                    segs.push(if i == 0 {
                        Seg::To(px, py)
                    } else {
                        Seg::Line(px, py)
                    });
                }
                segs.push(Seg::Close);
            }
            Shape::Path(even, d) => {
                holes = *even;
                segs = parse_path(d).unwrap_or_default();
                for s in &mut segs {
                    match s {
                        Seg::To(a, b) | Seg::Line(a, b) => (*a, *b) = (*a + x, *b + y),
                        Seg::Curve(c) => {
                            for i in 0..3 {
                                c[2 * i] += x;
                                c[2 * i + 1] += y;
                            }
                        }
                        Seg::Close => {}
                    }
                }
            }
        }
        Outline { segs, holes }
    }
}

const ROUND: f32 = 0.552_284_8;

fn oval(out: &mut Vec<Seg>, cx: f32, cy: f32, rx: f32, ry: f32) {
    let (kx, ky) = (rx * ROUND, ry * ROUND);
    out.push(Seg::To(cx + rx, cy));
    out.push(Seg::Curve([
        cx + rx,
        cy + ky,
        cx + kx,
        cy + ry,
        cx,
        cy + ry,
    ]));
    out.push(Seg::Curve([
        cx - kx,
        cy + ry,
        cx - rx,
        cy + ky,
        cx - rx,
        cy,
    ]));
    out.push(Seg::Curve([
        cx - rx,
        cy - ky,
        cx - kx,
        cy - ry,
        cx,
        cy - ry,
    ]));
    out.push(Seg::Curve([
        cx + kx,
        cy - ry,
        cx + rx,
        cy - ky,
        cx + rx,
        cy,
    ]));
    out.push(Seg::Close);
}

fn rounded(out: &mut Vec<Seg>, (x, y, w, h): (f32, f32, f32, f32), r: [f32; 4]) {
    // Corners that don't fit get smaller together.
    let fit = |sum: f32, side: f32| if sum > side { side / sum } else { 1.0 };
    let f = fit(r[0] + r[1], w)
        .min(fit(r[2] + r[3], w))
        .min(fit(r[1] + r[2], h))
        .min(fit(r[3] + r[0], h));
    let [tl, tr, br, bl] = r.map(|v| v * f);
    let k = 1.0 - ROUND;
    out.push(Seg::To(x + tl, y));
    out.push(Seg::Line(x + w - tr, y));
    let mut corner = |c: [f32; 6], r: f32| {
        if r > 0.0 {
            out.push(Seg::Curve(c));
        }
    };
    let (rt, bt) = (x + w, y + h);
    corner([rt - tr * k, y, rt, y + tr * k, rt, y + tr], tr);
    let mut out2 = vec![Seg::Line(rt, bt - br)];
    if br > 0.0 {
        out2.push(Seg::Curve([rt, bt - br * k, rt - br * k, bt, rt - br, bt]));
    }
    out2.push(Seg::Line(x + bl, bt));
    if bl > 0.0 {
        out2.push(Seg::Curve([x + bl * k, bt, x, bt - bl * k, x, bt - bl]));
    }
    out2.push(Seg::Line(x, y + tl));
    if tl > 0.0 {
        out2.push(Seg::Curve([x, y + tl * k, x + tl * k, y, x + tl, y]));
    }
    out2.push(Seg::Close);
    out.extend(out2);
}

/// The `d` of an SVG path.
pub fn parse_path(d: &str) -> Option<Vec<Seg>> {
    let b = d.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    let skip = |i: &mut usize| {
        while *i < b.len() && (b[*i].is_ascii_whitespace() || b[*i] == b',') {
            *i += 1;
        }
    };
    let number = |i: &mut usize| -> Option<f32> {
        skip(i);
        let from = *i;
        if *i < b.len() && matches!(b[*i], b'+' | b'-') {
            *i += 1;
        }
        let (mut dot, mut any) = (false, false);
        while *i < b.len() {
            match b[*i] {
                b'0'..=b'9' => any = true,
                b'.' if !dot => dot = true,
                b'e' | b'E' if any => {
                    let mut j = *i + 1;
                    if j < b.len() && matches!(b[j], b'+' | b'-') {
                        j += 1;
                    }
                    if j < b.len() && b[j].is_ascii_digit() {
                        while j < b.len() && b[j].is_ascii_digit() {
                            j += 1;
                        }
                        *i = j;
                    }
                    break;
                }
                _ => break,
            }
            *i += 1;
        }
        d.get(from..*i)?.parse::<f32>().ok().filter(|_| any)
    };
    let flag = |i: &mut usize| -> Option<bool> {
        skip(i);
        let v = b.get(*i)?;
        *i += 1;
        match v {
            b'0' => Some(false),
            b'1' => Some(true),
            _ => None,
        }
    };
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let (mut sx, mut sy) = (0.0, 0.0);
    // The control point that `S` and `T` go on from.
    let mut last: Option<(u8, f32, f32)> = None;
    let mut cmd = 0u8;
    loop {
        skip(&mut i);
        let Some(&c) = b.get(i) else { break };
        if c.is_ascii_alphabetic() {
            cmd = c;
            i += 1;
        } else if cmd == 0 || cmd.eq_ignore_ascii_case(&b'z') {
            return None;
        }
        if out.is_empty() && !cmd.eq_ignore_ascii_case(&b'm') {
            return None;
        }
        let rel = cmd.is_ascii_lowercase();
        let (ox, oy) = if rel { (x, y) } else { (0.0, 0.0) };
        let mut kept = None;
        match cmd.to_ascii_uppercase() {
            b'M' => {
                (x, y) = (ox + number(&mut i)?, oy + number(&mut i)?);
                (sx, sy) = (x, y);
                out.push(Seg::To(x, y));
                // More pairs are lines.
                cmd = if rel { b'l' } else { b'L' };
            }
            b'L' => {
                (x, y) = (ox + number(&mut i)?, oy + number(&mut i)?);
                out.push(Seg::Line(x, y));
            }
            b'H' => {
                x = ox + number(&mut i)?;
                out.push(Seg::Line(x, y));
            }
            b'V' => {
                y = oy + number(&mut i)?;
                out.push(Seg::Line(x, y));
            }
            k @ (b'C' | b'S') => {
                let (x1, y1) = if k == b'C' {
                    (ox + number(&mut i)?, oy + number(&mut i)?)
                } else {
                    match last {
                        Some((b'C', a, b)) => (2.0 * x - a, 2.0 * y - b),
                        _ => (x, y),
                    }
                };
                let (x2, y2) = (ox + number(&mut i)?, oy + number(&mut i)?);
                (x, y) = (ox + number(&mut i)?, oy + number(&mut i)?);
                out.push(Seg::Curve([x1, y1, x2, y2, x, y]));
                kept = Some((b'C', x2, y2));
            }
            k @ (b'Q' | b'T') => {
                let (qx, qy) = if k == b'Q' {
                    (ox + number(&mut i)?, oy + number(&mut i)?)
                } else {
                    match last {
                        Some((b'Q', a, b)) => (2.0 * x - a, 2.0 * y - b),
                        _ => (x, y),
                    }
                };
                let (px, py) = (x, y);
                (x, y) = (ox + number(&mut i)?, oy + number(&mut i)?);
                let near = |p: f32, q: f32| p + (q - p) * 2.0 / 3.0;
                out.push(Seg::Curve([
                    near(px, qx),
                    near(py, qy),
                    near(x, qx),
                    near(y, qy),
                    x,
                    y,
                ]));
                kept = Some((b'Q', qx, qy));
            }
            b'A' => {
                let (rx, ry) = (number(&mut i)?.abs(), number(&mut i)?.abs());
                let turn = number(&mut i)?;
                let (large, sweep) = (flag(&mut i)?, flag(&mut i)?);
                let to = (ox + number(&mut i)?, oy + number(&mut i)?);
                arc(&mut out, (x, y), to, (rx, ry), turn, large, sweep);
                (x, y) = to;
            }
            b'Z' => {
                out.push(Seg::Close);
                (x, y) = (sx, sy);
            }
            _ => return None,
        }
        last = kept;
        if out.len() > 100_000 {
            return None;
        }
    }
    Some(out)
}

/// An elliptical arc as curves (SVG 2, B.2.4).
fn arc(
    out: &mut Vec<Seg>,
    from: (f32, f32),
    to: (f32, f32),
    (rx, ry): (f32, f32),
    turn: f32,
    large: bool,
    sweep: bool,
) {
    if rx == 0.0 || ry == 0.0 || from == to {
        out.push(Seg::Line(to.0, to.1));
        return;
    }
    let (s, c) = f64::from(turn).to_radians().sin_cos();
    let (x1, y1) = (f64::from(from.0), f64::from(from.1));
    let (x2, y2) = (f64::from(to.0), f64::from(to.1));
    let (dx, dy) = ((x1 - x2) / 2.0, (y1 - y2) / 2.0);
    let (px, py) = (c * dx + s * dy, -s * dx + c * dy);
    let (mut rx, mut ry) = (f64::from(rx), f64::from(ry));
    let over = (px / rx).powi(2) + (py / ry).powi(2);
    if over > 1.0 {
        rx *= over.sqrt();
        ry *= over.sqrt();
    }
    let num = (rx * ry).powi(2) - (rx * py).powi(2) - (ry * px).powi(2);
    let den = (rx * py).powi(2) + (ry * px).powi(2);
    let k = (num.max(0.0) / den).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let (cx, cy) = (k * rx * py / ry, -k * ry * px / rx);
    let (mx, my) = (
        c * cx - s * cy + (x1 + x2) / 2.0,
        s * cx + c * cy + (y1 + y2) / 2.0,
    );
    let a1 = ((py - cy) / ry).atan2((px - cx) / rx);
    let a2 = ((-py - cy) / ry).atan2((-px - cx) / rx);
    let mut d = a2 - a1;
    let full = std::f64::consts::TAU;
    if sweep && d < 0.0 {
        d += full;
    } else if !sweep && d > 0.0 {
        d -= full;
    }
    let n = (d.abs() / (full / 4.0)).ceil().max(1.0);
    let step = d / n;
    let h = 4.0 / 3.0 * (step / 4.0).tan();
    let at = |x: f64, y: f64| {
        (
            (c * rx * x - s * ry * y + mx) as f32,
            (s * rx * x + c * ry * y + my) as f32,
        )
    };
    for i in 0..n as usize {
        let a = a1 + step * i as f64;
        let b = a + step;
        let (sa, ca) = a.sin_cos();
        let (sb, cb) = b.sin_cos();
        let p1 = at(ca - h * sa, sa + h * ca);
        let p2 = at(cb + h * sb, sb - h * cb);
        let p = at(cb, sb);
        out.push(Seg::Curve([p1.0, p1.1, p2.0, p2.1, p.0, p.1]));
    }
}

// ------------------------------------------------------------- all together

/// How a box is mixed with what is behind it.
pub const BLENDS: &[&str] = &[
    "normal",
    "multiply",
    "screen",
    "overlay",
    "darken",
    "lighten",
    "color-dodge",
    "color-burn",
    "hard-light",
    "soft-light",
    "difference",
    "exclusion",
    "hue",
    "saturation",
    "color",
    "luminosity",
    "plus-lighter",
];

/// Everything an element has of this, ready to use.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Visual {
    pub transform: Vec<Move>,
    /// `translate`, `rotate` and `scale`, in this order, before `transform`.
    pub before: Vec<Move>,
    pub origin: Option<(Size, Size, f32)>,
    /// For what is in it.
    pub perspective: Option<f32>,
    pub perspective_origin: Option<(Size, Size)>,
    pub hides_back: bool,
    /// `appearance` other than `none`.
    pub native: bool,
    /// `transform-style: preserve-3d`, where it can be.
    pub deep: bool,
    pub filter: Vec<Filter>,
    pub backdrop: Vec<Filter>,
    pub clip: Option<ClipPath>,
    /// Index into [`BLENDS`].
    pub blend: u8,
    pub isolated: bool,
    /// `will-change` names something that makes a layer or a containing
    /// block.
    pub will_move: bool,
    pub will_layer: bool,
    pub columns: Option<Columns>,
    pub spans_columns: bool,
    /// `break-before`, `break-after` and `break-inside`, for columns and
    /// paper.
    pub breaks: Breaks,
    pub container: Option<Container>,
    pub contained: Contained,
    pub text: TextWays,
    /// `line-clamp`: how many lines of it show.
    pub clamp: Option<usize>,
    /// `content-visibility: hidden`: nothing in it is laid out or shown.
    pub skips: bool,
    /// `outline`, if it shows.
    pub outline: Option<Ring>,
}

/// An outline: a line around the border box that takes no room (CSS UI 3).
#[derive(Clone, Debug, PartialEq)]
pub struct Ring {
    pub width: f32,
    pub style: super::BorderStyle,
    /// `outline-style: auto`: the browser's own focus ring.
    pub auto: bool,
    /// `None` is the text's colour.
    pub color: Option<Color>,
    /// How far out from the border box; less than 0 is inside it.
    pub offset: f32,
}

/// How text is broken into lines and set on them, where a page says more
/// than most do (CSS Text 3 and 4).
#[derive(Clone, Debug, PartialEq)]
pub struct TextWays {
    /// `text-align-last`; `None` is `auto`.
    pub last: Option<super::TextAlign>,
    pub justify: Justify,
    /// `text-wrap-style: balance`: lines of about the same length.
    pub balance: bool,
    pub tab: Tab,
    pub breaks: LineBreak,
    /// `hyphens: none`: a soft hyphen is no place to end a line.
    pub no_hyphens: bool,
    /// What shows at the end of a line that ends at one.
    pub hyphen: Option<String>,
}

impl TextWays {
    pub const USUAL: TextWays = TextWays {
        last: None,
        justify: Justify::Words,
        balance: false,
        tab: Tab::Spaces(8.0),
        breaks: LineBreak::Auto,
        no_hyphens: false,
        hyphen: None,
    };
}

impl Default for TextWays {
    fn default() -> TextWays {
        TextWays::USUAL
    }
}

/// `text-justify`
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Justify {
    Words,
    /// Between all letters.
    Letters,
    None,
}

/// `tab-size`
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tab {
    Spaces(f32),
    Px(f32),
}

/// `line-break`: how strict the rules of Chinese and Japanese are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineBreak {
    Auto,
    Loose,
    Normal,
    Strict,
    Anywhere,
}

/// What a box keeps to itself (CSS Containment 2, CSS Sizing 4).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Contained {
    /// Its content has no say in its width, and in its height.
    pub width: bool,
    pub height: bool,
    pub layout: bool,
    pub paint: bool,
    /// Nor do margins and floats get out of it.
    pub flow: bool,
    /// The content's size to go by instead, if not nothing.
    pub own: (Option<f32>, Option<f32>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Breaks {
    pub before: bool,
    pub after: bool,
    pub avoid_inside: bool,
    pub avoid_before: bool,
    pub avoid_after: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Columns {
    pub count: Option<u32>,
    pub width: Option<f32>,
    pub rule_width: f32,
    pub rule_style: super::BorderStyle,
    /// `None` is the text's colour.
    pub rule_color: Option<Color>,
    /// `column-fill: auto`.
    pub in_order: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Container {
    pub inline: bool,
    pub block: bool,
    pub names: Vec<String>,
}

impl Visual {
    pub fn read(text: &dyn Fn(Property) -> Option<String>, em: Em) -> Option<Visual> {
        use Property as P;
        let mut v = Visual::default();
        let get = |p: P| text(p);
        if let Some(t) = get(P::Transform) {
            v.transform = parse_transform(&t, em).unwrap_or_default();
        }
        for (p, name) in [
            (P::Translate, "translate"),
            (P::Rotate, "rotate"),
            (P::Scale, "scale"),
        ] {
            if let Some(t) = get(p) {
                v.before.extend(single_move(name, &t, em));
            }
        }
        if let Some(t) = get(P::TransformOrigin) {
            v.origin = origin(&t, em);
        }
        if let Some(t) = get(P::Perspective) {
            v.perspective = match size(&t, em) {
                Some(Size::Px(d)) => Some(d),
                _ => None,
            };
        }
        if let Some(t) = get(P::PerspectiveOrigin) {
            v.perspective_origin = parse_position(&t, em);
        }
        v.native = get(P::Appearance).is_some_and(|t| t != "none");
        v.hides_back = get(P::BackfaceVisibility).as_deref() == Some("hidden");
        if let Some(t) = get(P::Filter) {
            v.filter = parse_filter(&t, em).unwrap_or_default();
        }
        if let Some(t) = get(P::BackdropFilter) {
            v.backdrop = parse_filter(&t, em).unwrap_or_default();
        }
        if let Some(t) = get(P::ClipPath) {
            v.clip = parse_clip_path(&t, em);
        }
        if let Some(t) = get(P::MixBlendMode) {
            v.blend = BLENDS.iter().position(|b| *b == t).unwrap_or(0) as u8;
        }
        v.isolated = get(P::Isolation).as_deref() == Some("isolate");
        v.deep = get(P::TransformStyle).as_deref() == Some("preserve-3d")
            && !v.isolated
            && v.filter.is_empty()
            && v.backdrop.is_empty()
            && v.clip.is_none()
            && v.blend == 0;
        if let Some(t) = get(P::WillChange) {
            for w in t.split(',').map(str::trim) {
                let moves = matches!(
                    w,
                    "transform" | "translate" | "rotate" | "scale" | "perspective" | "filter"
                );
                v.will_move |= moves;
                v.will_layer |= moves
                    || matches!(
                        w,
                        "opacity" | "clip-path" | "mix-blend-mode" | "backdrop-filter" | "z-index"
                    );
            }
        }
        let count = get(P::ColumnCount).and_then(|t| t.parse().ok());
        let width = get(P::ColumnWidth).and_then(|t| match size(&t, em) {
            Some(Size::Px(w)) => Some(w),
            _ => None,
        });
        if count.is_some() || width.is_some() {
            let style = get(P::ColumnRuleStyle);
            v.columns = Some(Columns {
                count,
                width,
                rule_width: get(P::ColumnRuleWidth)
                    .and_then(|t| match size(&t, em) {
                        Some(Size::Px(w)) => Some(w),
                        _ => None,
                    })
                    .unwrap_or(3.0),
                rule_style: style
                    .and_then(|s| super::border_style(&s))
                    .unwrap_or(super::BorderStyle::None),
                rule_color: get(P::ColumnRuleColor).and_then(|t| parse_color(&t)),
                in_order: get(P::ColumnFill).as_deref() == Some("auto"),
            });
        }
        v.spans_columns = get(P::ColumnSpan).as_deref() == Some("all");
        let forced = |t: &str| {
            matches!(
                t,
                "always" | "all" | "page" | "column" | "left" | "right" | "recto" | "verso"
            )
        };
        for (p, inside) in [(P::BreakBefore, 0), (P::BreakAfter, 1), (P::BreakInside, 2)] {
            let Some(t) = get(p) else { continue };
            let avoid = t.starts_with("avoid");
            match inside {
                0 => (v.breaks.before, v.breaks.avoid_before) = (forced(&t), avoid),
                1 => (v.breaks.after, v.breaks.avoid_after) = (forced(&t), avoid),
                _ => v.breaks.avoid_inside = avoid,
            }
        }
        let kind = get(P::ContainerType);
        let names = get(P::ContainerName).filter(|n| n != "none");
        if kind.is_some() || names.is_some() {
            let kind = kind.unwrap_or_default();
            let has = |w: &str| kind.split_ascii_whitespace().any(|k| k == w);
            v.container = Some(Container {
                inline: has("size") || has("inline-size"),
                block: has("size"),
                names: names
                    .unwrap_or_default()
                    .split_ascii_whitespace()
                    .map(str::to_string)
                    .collect(),
            });
        }
        v.clamp = get(P::LineClamp).and_then(|n| n.parse().ok());
        let t = &mut v.text;
        t.last = get(P::TextAlignLast).and_then(|w| match w.as_str() {
            "start" => Some(super::TextAlign::Start),
            "end" => Some(super::TextAlign::End),
            "left" => Some(super::TextAlign::Left),
            "right" => Some(super::TextAlign::Right),
            "center" => Some(super::TextAlign::Center),
            "justify" => Some(super::TextAlign::Justify),
            _ => None,
        });
        t.justify = match get(P::TextJustify).as_deref() {
            Some("none") => Justify::None,
            Some("inter-character" | "distribute") => Justify::Letters,
            _ => Justify::Words,
        };
        t.balance = get(P::TextWrapStyle).as_deref() == Some("balance");
        if let Some(w) = get(P::TabSize) {
            t.tab = match (w.parse().ok(), size(&w, em)) {
                (Some(n), _) => Tab::Spaces(n),
                (_, Some(Size::Px(w))) => Tab::Px(w),
                _ => t.tab,
            };
        }
        t.breaks = match get(P::LineBreak).as_deref() {
            Some("loose") => LineBreak::Loose,
            Some("normal") => LineBreak::Normal,
            Some("strict") => LineBreak::Strict,
            Some("anywhere") => LineBreak::Anywhere,
            _ => LineBreak::Auto,
        };
        t.no_hyphens = get(P::Hyphens).as_deref() == Some("none");
        t.hyphen = get(P::HyphenateCharacter)
            .filter(|h| h != "auto")
            .map(|h| h.trim_matches('"').to_string());
        let contain = get(P::Contain).unwrap_or_default();
        let has = |w: &str| contain.split_ascii_whitespace().any(|k| k == w);
        let shown = get(P::ContentVisibility).unwrap_or_default();
        let (strict, content) = (has("strict"), has("content") || !shown.is_empty());
        v.skips = shown == "hidden";
        let c = &mut v.contained;
        c.height = strict || has("size") || v.skips;
        c.width = c.height || has("inline-size");
        c.layout = strict || content || has("layout");
        c.paint = strict || content || has("paint");
        if let Some(k) = &v.container {
            c.width |= k.inline;
            c.height |= k.block;
        }
        c.flow = c.layout || c.paint || v.container.as_ref().is_some_and(|k| k.inline);
        let own = |p: P| {
            let t = get(p)?;
            match size(t.strip_prefix("auto ").unwrap_or(&t), em) {
                Some(Size::Px(w)) => Some(w),
                _ => None,
            }
        };
        c.own = (
            own(P::ContainIntrinsicWidth),
            own(P::ContainIntrinsicHeight),
        );
        if let Some(t) = get(P::OutlineStyle) {
            let px = |p: P, usual: f32| match get(p).map(|t| size(&t, em)) {
                Some(Some(Size::Px(w))) => w,
                _ => usual,
            };
            let (style, auto) = match t.as_str() {
                "auto" => (super::BorderStyle::Solid, true),
                t => (
                    super::border_style(t).unwrap_or(super::BorderStyle::None),
                    false,
                ),
            };
            let width = px(P::OutlineWidth, 3.0);
            if style.is_visible() && width > 0.0 {
                v.outline = Some(Ring {
                    width,
                    style,
                    auto,
                    color: get(P::OutlineColor).and_then(|t| parse_color(&t)),
                    offset: px(P::OutlineOffset, 0.0),
                });
            }
        }
        (v != Visual::default()).then_some(v)
    }

    pub fn moves(&self) -> bool {
        !self.transform.is_empty() || !self.before.is_empty()
    }

    /// Boxes that are taken out of the flow in it are placed against it,
    /// also those fixed to the window.
    pub fn holds_fixed(&self) -> bool {
        self.moves()
            || self.perspective.is_some()
            || !self.filter.is_empty()
            || !self.backdrop.is_empty()
            || self.contained.layout
            || self.contained.paint
            || self.will_move
            || self.deep
    }

    /// It is painted as one thing, with all that is in it.
    pub fn is_layer(&self) -> bool {
        self.holds_fixed()
            || self.clip.is_some()
            || self.blend != 0
            || self.isolated
            || self.will_layer
    }

    /// What becomes of a box of this size, with its top left corner at 0.
    pub fn matrix(&self, w: f32, h: f32) -> Matrix {
        let (ox, oy, oz) = self.origin.clone().unwrap_or((HALF, HALF, 0.0));
        let (ox, oy) = (ox.resolve(w).unwrap_or(0.0), oy.resolve(h).unwrap_or(0.0));
        let mut m = Matrix::shift(ox, oy, oz);
        for t in self.before.iter().chain(&self.transform) {
            m = m.times(&t.matrix(w, h));
        }
        m.times(&Matrix::shift(-ox, -oy, -oz))
    }

    /// The same without its origin, as scripts read it.
    pub fn plain_matrix(&self, w: f32, h: f32) -> Matrix {
        self.transform
            .iter()
            .fold(Matrix::ONE, |m, t| m.times(&t.matrix(w, h)))
    }
}

fn origin(t: &str, em: Em) -> Option<(Size, Size, f32)> {
    let words = split_components(t);
    if words.len() == 3 {
        let z = match size(&words[2], em)? {
            Size::Px(v) => v,
            _ => return None,
        };
        let (x, y) = parse_position(&words[..2].join(" "), em)?;
        return Some((x, y, z));
    }
    if words.len() > 2 {
        return None;
    }
    let (x, y) = parse_position(t, em)?;
    Some((x, y, 0.0))
}

/// The value of `translate`, `rotate` or `scale` as one step.
pub fn single_move(name: &str, t: &str, em: Em) -> Option<Move> {
    let w = split_components(t);
    let w: Vec<&str> = w.iter().map(String::as_str).collect();
    match (name, &w[..]) {
        (_, ["none"]) => None,
        ("translate", [x]) => Some(Move::Translate(size(x, em)?, ZERO, 0.0)),
        ("translate", [x, y]) => Some(Move::Translate(size(x, em)?, size(y, em)?, 0.0)),
        ("translate", [x, y, z]) => match size(z, em)? {
            Size::Px(z) => Some(Move::Translate(size(x, em)?, size(y, em)?, z)),
            _ => None,
        },
        ("scale", [s]) => {
            let s = share(s)?;
            Some(Move::Scale(s, s, 1.0))
        }
        ("scale", [x, y]) => Some(Move::Scale(share(x)?, share(y)?, 1.0)),
        ("scale", [x, y, z]) => Some(Move::Scale(share(x)?, share(y)?, share(z)?)),
        ("rotate", [a]) => Some(Move::Rotate([0.0, 0.0, 1.0], angle(a)?)),
        ("rotate", [axis, a] | [a, axis]) if matches!(*axis, "x" | "y" | "z") => {
            let axis = match *axis {
                "x" => [1.0, 0.0, 0.0],
                "y" => [0.0, 1.0, 0.0],
                _ => [0.0, 0.0, 1.0],
            };
            Some(Move::Rotate(axis, angle(a)?))
        }
        ("rotate", [a, b, c, d]) => {
            let (v, x, y, z) = match angle(a) {
                Some(v) if !a.parse::<f32>().is_ok() => (v, *b, *c, *d),
                _ => (angle(d)?, *a, *b, *c),
            };
            Some(Move::Rotate([plain(x)?, plain(y)?, plain(z)?], v))
        }
        _ => None,
    }
}

/// How a box that asks for text decoration lines draws them. Vertical text
/// isn't laid out, so `left` and `right` underlines are where they would be
/// in horizontal text: where `auto` puts them.
pub fn decoration_looks(
    d: &mut super::TextDecoration,
    text: &dyn Fn(Property) -> Option<String>,
    em: Em,
    color: Color,
) {
    use super::LineStyle;
    use Property as P;
    d.style = match text(P::TextDecorationStyle).as_deref() {
        Some("double") => LineStyle::Double,
        Some("dotted") => LineStyle::Dotted,
        Some("dashed") => LineStyle::Dashed,
        Some("wavy") => LineStyle::Wavy,
        _ => LineStyle::Solid,
    };
    d.color = Some(
        text(P::TextDecorationColor)
            .and_then(|t| parse_color(&t))
            .unwrap_or(color),
    );
    let px = |p: P| {
        let t = text(p)?;
        let v = match size(&t, em)? {
            Size::Px(v) => v,
            Size::Percent(v) => v / 100.0 * em.own,
            _ => return None,
        };
        Some((v * 64.0).round() as i32)
    };
    d.thickness = px(P::TextDecorationThickness);
    d.offset = px(P::TextUnderlineOffset);
    d.under = text(P::TextUnderlinePosition).is_some_and(|t| t.starts_with("under"));
}

fn words_of(t: &str, known: &[&str]) -> Option<String> {
    known.contains(&t).then(|| t.to_string())
}

fn list(t: &str, one: impl Fn(&str) -> Option<String>) -> Option<String> {
    let l: Vec<String> = commas(t).into_iter().map(one).collect::<Option<_>>()?;
    Some(l.join(", "))
}

/// An identifier a page may choose. `raw` has its capitals.
fn is_name(t: &str) -> bool {
    let mut c = t.chars();
    let first = c.next().unwrap_or('0');
    let ok = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '\\') || !c.is_ascii();
    !t.is_empty()
        && ok(first)
        && !first.is_ascii_digit()
        && !(first == '-' && t[1..].starts_with(|c: char| c.is_ascii_digit()))
        && t.chars().all(ok)
        && !matches!(
            t.to_ascii_lowercase().as_str(),
            "inherit" | "initial" | "unset" | "revert" | "revert-layer" | "default"
        )
}

/// A time in seconds.
pub fn time(t: &str) -> Option<f64> {
    let t = calc_inside(t.trim()).unwrap_or(t.trim());
    if let Some(n) = t.strip_suffix("ms") {
        return n.trim().parse::<f64>().ok().map(|v| v / 1000.0);
    }
    t.strip_suffix('s')?
        .trim()
        .parse()
        .ok()
        .filter(|v: &f64| v.is_finite())
}

fn time_css(t: &str) -> Option<String> {
    Some(format!("{}s", number(time(t)? as f32)))
}

/// Check a value and write it the way scripts read it back. `v` is in small
/// letters, `raw` as the page has it. `None` if it isn't valid.
pub fn canonical(p: Property, v: &str, raw: &str, em: Em) -> Option<String> {
    use Property as P;
    let px = |t: &str| match size(t, em)? {
        Size::Px(v) => Some(v),
        _ => None,
    };
    let not_negative = |v: &f32| *v >= 0.0;
    match p {
        P::Transform => {
            let l = parse_transform(v, em)?;
            Some(if l.is_empty() {
                "none".into()
            } else {
                l.iter().map(Move::css).collect::<Vec<_>>().join(" ")
            })
        }
        P::Translate => {
            if v == "none" {
                return Some(v.into());
            }
            match single_move("translate", v, em)? {
                Move::Translate(x, y, z) if z != 0.0 => Some(format!(
                    "{} {} {}",
                    size_css(&x),
                    size_css(&y),
                    format_px(z)
                )),
                Move::Translate(x, y, _) if y == ZERO => Some(size_css(&x)),
                Move::Translate(x, y, _) => Some(format!("{} {}", size_css(&x), size_css(&y))),
                _ => None,
            }
        }
        P::Scale => {
            if v == "none" {
                return Some(v.into());
            }
            match single_move("scale", v, em)? {
                Move::Scale(x, y, z) if z != 1.0 => {
                    Some(format!("{} {} {}", number(x), number(y), number(z)))
                }
                Move::Scale(x, y, _) if x == y => Some(number(x)),
                Move::Scale(x, y, _) => Some(format!("{} {}", number(x), number(y))),
                _ => None,
            }
        }
        P::Rotate => {
            if v == "none" {
                return Some(v.into());
            }
            match single_move("rotate", v, em)? {
                Move::Rotate(axis, a) => {
                    let a = format!("{}deg", number(a));
                    Some(match axis {
                        [0.0, 0.0, z] if z > 0.0 => a,
                        [x, 0.0, 0.0] if x > 0.0 => format!("x {a}"),
                        [0.0, y, 0.0] if y > 0.0 => format!("y {a}"),
                        [x, y, z] => format!("{} {} {} {a}", number(x), number(y), number(z)),
                    })
                }
                _ => None,
            }
        }
        P::TransformOrigin => {
            let (x, y, z) = origin(v, em)?;
            let two = format!("{} {}", size_css(&x), size_css(&y));
            Some(if z == 0.0 {
                two
            } else {
                format!("{two} {}", format_px(z))
            })
        }
        P::PerspectiveOrigin => {
            let (x, y) = parse_position(v, em)?;
            Some(format!("{} {}", size_css(&x), size_css(&y)))
        }
        P::Perspective => match v {
            "none" => Some(v.into()),
            _ => px(v).filter(not_negative).map(format_px),
        },
        P::BackfaceVisibility => words_of(v, &["visible", "hidden"]),
        P::TransformStyle => words_of(v, &["flat", "preserve-3d"]),
        P::Filter | P::BackdropFilter => {
            if v == "none" {
                return Some(v.into());
            }
            // Colours may be in capitals, addresses must stay as they are.
            let fs = functions(raw)?;
            let mut out = Vec::new();
            for (name, args) in fs {
                if name == "url" {
                    out.push(format!("url({args})"));
                    continue;
                }
                let one = parse_filter(&format!("{name}({})", args.to_ascii_lowercase()), em)?;
                out.extend(one.iter().map(Filter::css));
            }
            Some(out.join(" "))
        }
        P::ClipPath => {
            if v == "none" {
                return Some(v.into());
            }
            if v.starts_with("url(") && v.ends_with(')') {
                return Some(raw.trim().into());
            }
            // Only a path's letters mean something.
            let t = if v.starts_with("path(") { raw } else { v };
            Some(parse_clip_path(t, em)?.css())
        }
        P::MixBlendMode => words_of(v, BLENDS),
        P::Isolation => words_of(v, &["auto", "isolate"]),
        P::Appearance => words_of(
            v,
            &[
                "none",
                "auto",
                "base-select",
                "searchfield",
                "textarea",
                "checkbox",
                "radio",
                "menulist",
                "listbox",
                "meter",
                "progress-bar",
                "button",
                "textfield",
                "menulist-button",
            ],
        ),
        P::WillChange => {
            if v == "auto" {
                return Some(v.into());
            }
            list(v, |w| {
                (is_name(w) && w != "auto" && w != "none" && w != "all").then(|| w.into())
            })
        }
        P::ColumnCount => match v {
            "auto" => Some(v.into()),
            _ => v
                .parse::<u32>()
                .ok()
                .filter(|n| *n > 0)
                .map(|n| n.to_string()),
        },
        P::ColumnWidth => match v {
            "auto" => Some(v.into()),
            _ => px(v).filter(not_negative).map(format_px),
        },
        P::ColumnRuleWidth => match v {
            "thin" => Some("1px".into()),
            "medium" => Some("3px".into()),
            "thick" => Some("5px".into()),
            _ => px(v).filter(not_negative).map(format_px),
        },
        P::ColumnRuleStyle => super::border_style(v).map(|_| v.into()),
        P::ColumnRuleColor if v == "currentcolor" => Some(v.into()),
        P::ColumnRuleColor => parse_color(v).map(color_css),
        P::ColumnFill => words_of(v, &["balance", "auto", "balance-all"]),
        P::OutlineWidth => match v {
            "thin" => Some("1px".into()),
            "medium" => Some("3px".into()),
            "thick" => Some("5px".into()),
            _ => px(v).filter(not_negative).map(format_px),
        },
        P::OutlineStyle if v == "auto" => Some(v.into()),
        P::OutlineStyle => super::border_style(v)
            .filter(|s| *s != super::BorderStyle::Hidden)
            .map(|_| v.into()),
        P::OutlineColor if v == "currentcolor" => Some(v.into()),
        P::OutlineColor => parse_color(v).map(color_css),
        P::OutlineOffset => px(v).map(format_px),
        P::Cursor => words_of(v, CURSORS),
        P::TextDecorationStyle => words_of(v, &["solid", "double", "dotted", "dashed", "wavy"]),
        P::TextDecorationColor if v == "currentcolor" => Some(v.into()),
        P::TextDecorationColor => parse_color(v).map(color_css),
        P::TextDecorationThickness | P::TextUnderlineOffset => {
            let thick = p == P::TextDecorationThickness;
            if v == "auto" || thick && v == "from-font" {
                return Some(v.into());
            }
            match size(v, em)? {
                Size::Px(x) if !thick || x >= 0.0 => Some(format_px(x)),
                Size::Percent(x) if !thick || x >= 0.0 => Some(format!("{x}%")),
                _ => None,
            }
        }
        P::TextUnderlinePosition => {
            let w: Vec<&str> = v.split_whitespace().collect();
            let side = |t: &str| matches!(t, "left" | "right");
            match w.as_slice() {
                [one] if matches!(*one, "auto" | "from-font" | "under" | "left" | "right") => {
                    Some(one.to_string())
                }
                ["under", s] | [s, "under"] if side(s) => Some(format!("under {s}")),
                _ => None,
            }
        }
        P::ColumnSpan => words_of(v, &["none", "all"]),
        P::BreakBefore | P::BreakAfter => words_of(
            v,
            &[
                "auto",
                "avoid",
                "always",
                "all",
                "avoid-page",
                "page",
                "left",
                "right",
                "recto",
                "verso",
                "avoid-column",
                "column",
                "avoid-region",
                "region",
            ],
        ),
        P::BreakInside => words_of(
            v,
            &[
                "auto",
                "avoid",
                "avoid-page",
                "avoid-column",
                "avoid-region",
            ],
        ),
        P::ContainerType => match v {
            "normal" | "size" | "inline-size" | "scroll-state" => Some(v.into()),
            "size scroll-state" | "scroll-state size" => Some("size scroll-state".into()),
            "inline-size scroll-state" | "scroll-state inline-size" => {
                Some("inline-size scroll-state".into())
            }
            _ => None,
        },
        P::TextAlignLast => words_of(
            v,
            &[
                "auto",
                "start",
                "end",
                "left",
                "right",
                "center",
                "justify",
                "match-parent",
            ],
        ),
        P::TextJustify => match v {
            "distribute" => Some("inter-character".into()),
            _ => words_of(v, &["auto", "none", "inter-word", "inter-character"]),
        },
        P::TextWrapStyle => words_of(v, &["auto", "balance", "stable", "pretty"]),
        P::ScrollBehavior => words_of(v, &["auto", "smooth"]),
        P::ScrollMarginTop | P::ScrollMarginRight | P::ScrollMarginBottom | P::ScrollMarginLeft => {
            px(v).map(format_px)
        }
        P::ScrollPaddingTop
        | P::ScrollPaddingRight
        | P::ScrollPaddingBottom
        | P::ScrollPaddingLeft => match v.strip_suffix('%').map(str::parse::<f32>) {
            _ if v == "auto" => Some(v.into()),
            Some(Ok(p)) => (p >= 0.0).then(|| v.to_string()),
            _ => px(v).filter(not_negative).map(format_px),
        },
        P::WebkitBoxOrient => match v {
            "horizontal" | "inline-axis" => Some("horizontal".into()),
            "vertical" | "block-axis" => Some("vertical".into()),
            _ => None,
        },
        P::LineClamp => match v {
            "none" => Some(v.into()),
            _ => v
                .parse::<u32>()
                .ok()
                .filter(|n| *n > 0)
                .map(|n| n.to_string()),
        },
        P::TabSize => match v.parse::<f32>() {
            Ok(n) => (n >= 0.0).then(|| n.to_string()),
            _ => px(v).filter(not_negative).map(format_px),
        },
        P::LineBreak => words_of(v, &["auto", "loose", "normal", "strict", "anywhere"]),
        P::Hyphens => words_of(v, &["none", "manual", "auto"]),
        P::HyphenateCharacter => match v {
            "auto" => Some(v.into()),
            _ => {
                let quoted =
                    raw.len() > 1 && raw.starts_with(['"', '\'']) && raw.ends_with(&raw[..1]);
                quoted.then(|| format!("\"{}\"", &raw[1..raw.len() - 1]))
            }
        },
        P::ContentVisibility => words_of(v, &["visible", "auto", "hidden"]),
        P::ContainIntrinsicWidth | P::ContainIntrinsicHeight => {
            let one = |t: &str| match t {
                "none" => Some("none".to_string()),
                _ => px(t).filter(not_negative).map(format_px),
            };
            match v.strip_prefix("auto ") {
                Some(t) => one(t.trim()).map(|t| format!("auto {t}")),
                None => one(v),
            }
        }
        P::Contain => {
            if matches!(v, "none" | "strict" | "content") {
                return Some(v.into());
            }
            let words: Vec<&str> = v.split_ascii_whitespace().collect();
            const ORDER: [&str; 5] = ["size", "inline-size", "layout", "style", "paint"];
            let known = words.iter().all(|w| ORDER.contains(w));
            let both = words.contains(&"size") && words.contains(&"inline-size");
            let mut once = words.clone();
            once.sort_unstable();
            once.dedup();
            if words.is_empty() || !known || both || once.len() != words.len() {
                return None;
            }
            let has: Vec<&str> = ORDER.into_iter().filter(|w| words.contains(w)).collect();
            Some(match has[..] {
                ["size", "layout", "style", "paint"] => "strict".into(),
                ["layout", "style", "paint"] => "content".into(),
                _ => has.join(" "),
            })
        }
        P::ContainerName => {
            if v == "none" {
                return Some(v.into());
            }
            let l = split_components(raw);
            let ok = |n: &String| {
                is_name(n)
                    && !matches!(
                        n.to_ascii_lowercase().as_str(),
                        "none" | "and" | "or" | "not" | "normal" | "auto"
                    )
            };
            (!l.is_empty() && l.iter().all(ok)).then(|| l.join(" "))
        }
        P::AnimationName => list(raw, |n| {
            let bare = n.trim_matches(['"', '\'']);
            if n != bare {
                return (!bare.is_empty()).then(|| {
                    if is_name(bare) && !bare.eq_ignore_ascii_case("none") {
                        bare.to_string()
                    } else {
                        format!("\"{bare}\"")
                    }
                });
            }
            if n.eq_ignore_ascii_case("none") {
                return Some("none".into());
            }
            is_name(n).then(|| n.into())
        }),
        P::AnimationDuration => list(v, |t| match t {
            "auto" => Some("auto".into()),
            _ => time_css(t).filter(|t| !t.starts_with('-')),
        }),
        P::TransitionDuration => list(v, |t| time_css(t).filter(|t| !t.starts_with('-'))),
        P::AnimationDelay | P::TransitionDelay => list(v, time_css),
        P::AnimationTimingFunction | P::TransitionTimingFunction => {
            list(v, |t| Some(crate::animate::Easing::parse(t)?.css()))
        }
        P::AnimationIterationCount => list(v, |t| match t {
            "infinite" => Some(t.into()),
            _ => plain(t).filter(not_negative).map(number),
        }),
        P::AnimationDirection => list(v, |t| {
            words_of(t, &["normal", "reverse", "alternate", "alternate-reverse"])
        }),
        P::AnimationFillMode => list(v, |t| {
            words_of(t, &["none", "forwards", "backwards", "both"])
        }),
        P::AnimationPlayState => list(v, |t| words_of(t, &["running", "paused"])),
        P::AnimationComposition => list(v, |t| words_of(t, &["replace", "add", "accumulate"])),
        P::TransitionProperty => {
            if v == "none" {
                return Some(v.into());
            }
            list(raw, |n| {
                let small = n.to_ascii_lowercase();
                (is_name(n) && small != "none").then(|| {
                    if n.starts_with("--") {
                        n.into()
                    } else {
                        small
                    }
                })
            })
        }
        P::TransitionBehavior => list(v, |t| words_of(t, &["normal", "allow-discrete"])),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EM: Em = Em {
        own: 10.0,
        root: 16.0,
    };

    fn css(p: Property, v: &str) -> String {
        canonical(p, &v.to_ascii_lowercase(), v, EM).unwrap_or("!".into())
    }

    #[test]
    fn values_are_read_and_written() {
        use Property::*;
        for (p, v, want) in [
            (
                Transform,
                "rotate(0.25turn) scale(2)",
                "rotate(90deg) scale(2, 2)",
            ),
            (
                Transform,
                "translateX(2em) skewY(1rad)",
                "translate(20px, 0px) skew(0deg, 57.29578deg)",
            ),
            (Transform, "translate(1px,2px,3px)", "!"),
            (Transform, "rotate(4)", "!"),
            (Rotate, "x 45deg", "x 45deg"),
            (Rotate, "1 2 3 1turn", "1 2 3 360deg"),
            (Scale, "50%", "0.5"),
            (TransformOrigin, "right 10px", "100% 10px"),
            (TransformOrigin, "top", "50% 0%"),
            (
                Filter,
                "blur(1em) drop-shadow(2px 2px red)",
                "blur(10px) drop-shadow(rgb(255, 0, 0) 2px 2px 0px)",
            ),
            (Filter, "blur(-1px)", "!"),
            (Filter, "grayscale(150%)", "grayscale(1)"),
            (
                ClipPath,
                "polygon(0 0, 100% 0, 50% 100%)",
                "polygon(0px 0px, 100% 0px, 50% 100%)",
            ),
            (
                ClipPath,
                "inset(10px 20px round 5px)",
                "inset(10px 20px round 5px)",
            ),
            (
                ClipPath,
                "circle(40% at left 10px top 5px)",
                "circle(40% at 10px 5px)",
            ),
            (
                ClipPath,
                "path('M0 0L10 0L10 10Z')",
                "path(\"M0 0L10 0L10 10Z\")",
            ),
            (ClipPath, "circle(-1px)", "!"),
            (
                AnimationName,
                "Foo, \"bar baz\", none",
                "Foo, \"bar baz\", none",
            ),
            (AnimationDuration, "200ms, 1s", "0.2s, 1s"),
            (AnimationDuration, "-1s", "!"),
            (ContainerName, "card Side", "card Side"),
            (ColumnCount, "0", "!"),
        ] {
            assert_eq!(css(p, v), want, "{v}");
        }
    }

    #[test]
    fn matrices() {
        let t = parse_transform("translate(10px, 0) rotate(90deg)", EM).unwrap();
        let v = Visual {
            transform: t,
            origin: Some((ZERO, ZERO, 0.0)),
            ..Visual::default()
        };
        let m = v.matrix(100.0, 50.0);
        assert_eq!(m.point(5.0, 0.0), (10.0, 5.0));
        let back = m.back().unwrap();
        let (x, y) = back_at(&back, 10.0, 5.0).unwrap();
        assert!((x - 5.0).abs() < 1e-4 && y.abs() < 1e-4);
        assert_eq!(m.css(), "matrix(0, 1, -1, 0, 10, 0)");
        assert_eq!(Matrix::shift(3.0, 4.0, 0.0).only_moves(), Some((3.0, 4.0)));
        assert!(Matrix::turned([0.0, 1.0, 0.0], 180.0).shows_back());
        assert!(Matrix::sized(0.0, 1.0, 1.0).back().is_none());
        let p = Matrix::seen_from(100.0).times(&Matrix::shift(0.0, 0.0, 50.0));
        assert_eq!(p.point(10.0, 0.0), (20.0, 0.0));
    }

    #[test]
    fn outlines() {
        let c = parse_clip_path("inset(10px)", EM).unwrap();
        let o = c.outline(100.0, 100.0, 50.0, 50.0);
        assert_eq!(o.segs[0], Seg::To(110.0, 110.0));
        assert!(o.segs.contains(&Seg::Line(140.0, 140.0)));
        let a = parse_path("M0,0a10 10 0 0 1 10-10h5.5.5z").unwrap();
        assert_eq!(a.last(), Some(&Seg::Close));
        assert!(
            matches!(a[1], Seg::Curve(c) if (c[4] - 10.0).abs() < 1e-3 && (c[5] + 10.0).abs() < 1e-3)
        );
        assert_eq!(a[3], Seg::Line(16.0, -10.0));
        assert!(parse_path("L0 0").is_none());
    }
}
