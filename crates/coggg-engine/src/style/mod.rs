//! Stage 2: document tree → computed styles.
//!
//! For every element the cascade collects the matching declarations from the
//! user-agent sheet, the page's sheets and the `style` attribute, sorts them
//! by origin and importance, specificity and source order, and keeps the
//! first valid one per property. Properties without a winner inherit (when
//! they are inherited properties) or take their initial value.
//!
//! The result keeps *why* each value was chosen ([`Source`]) and the full
//! list of matched declarations, so the inspector can show the winner, the
//! declarations it beat, and where an inherited value came from.

use crate::css::math::Math;
use crate::css::selector::Specificity;
use crate::css::values::{parse_color, parse_length, split_components, Color, Length};
use crate::css::{parse_declaration_block, parse_stylesheet, Declaration, Origin, Stylesheet};
use crate::dom::{Document, NodeData, NodeId};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

pub mod counters;
pub mod effects;
pub mod hints;
mod motion;
pub(crate) mod quick;
pub(crate) mod reach;
pub mod vars;
pub mod visual;

pub const UA_STYLESHEET: &str = include_str!("ua.css");

macro_rules! properties {
    ($($variant:ident => $name:literal, inherited: $inh:literal, initial: $init:literal;)*) => {
        /// The CSS properties CoGgg supports.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Property { $($variant),* }

        impl Property {
            pub const ALL: &'static [Property] = &[$(Property::$variant),*];

            pub fn name(self) -> &'static str {
                match self { $(Property::$variant => $name),* }
            }

            pub fn from_name(name: &str) -> Option<Property> {
                match name { $($name => Some(Property::$variant),)* _ => None }
            }

            pub fn inherited(self) -> bool {
                match self { $(Property::$variant => $inh),* }
            }

            /// The initial value as CSS text.
            pub fn initial_text(self) -> &'static str {
                match self { $(Property::$variant => $init),* }
            }
        }
    };
}

properties! {
    Display => "display", inherited: false, initial: "inline";
    Color => "color", inherited: true, initial: "black";
    BackgroundColor => "background-color", inherited: false, initial: "transparent";
    FontSize => "font-size", inherited: true, initial: "16px";
    FontWeight => "font-weight", inherited: true, initial: "400";
    FontFamily => "font-family", inherited: true, initial: "sans-serif";
    LineHeight => "line-height", inherited: true, initial: "normal";
    TextAlign => "text-align", inherited: true, initial: "left";
    TextDecoration => "text-decoration-line", inherited: false, initial: "none";
    WhiteSpaceCollapse => "white-space-collapse", inherited: true, initial: "collapse";
    TextWrapMode => "text-wrap-mode", inherited: true, initial: "wrap";
    Direction => "direction", inherited: true, initial: "ltr";
    UnicodeBidi => "unicode-bidi", inherited: false, initial: "normal";
    WordBreak => "word-break", inherited: true, initial: "normal";
    OverflowWrap => "overflow-wrap", inherited: true, initial: "normal";
    ListStyleType => "list-style-type", inherited: true, initial: "disc";
    ListStylePosition => "list-style-position", inherited: true, initial: "outside";
    Width => "width", inherited: false, initial: "auto";
    MaxWidth => "max-width", inherited: false, initial: "none";
    Height => "height", inherited: false, initial: "auto";
    FlexDirection => "flex-direction", inherited: false, initial: "row";
    FlexGrow => "flex-grow", inherited: false, initial: "0";
    FlexBasis => "flex-basis", inherited: false, initial: "auto";
    RowGap => "row-gap", inherited: false, initial: "normal";
    ColumnGap => "column-gap", inherited: false, initial: "normal";
    Position => "position", inherited: false, initial: "static";
    Left => "left", inherited: false, initial: "auto";
    Top => "top", inherited: false, initial: "auto";
    MarginTop => "margin-top", inherited: false, initial: "0";
    MarginRight => "margin-right", inherited: false, initial: "0";
    MarginBottom => "margin-bottom", inherited: false, initial: "0";
    MarginLeft => "margin-left", inherited: false, initial: "0";
    PaddingTop => "padding-top", inherited: false, initial: "0";
    PaddingRight => "padding-right", inherited: false, initial: "0";
    PaddingBottom => "padding-bottom", inherited: false, initial: "0";
    PaddingLeft => "padding-left", inherited: false, initial: "0";
    BorderTopWidth => "border-top-width", inherited: false, initial: "medium";
    BorderRightWidth => "border-right-width", inherited: false, initial: "medium";
    BorderBottomWidth => "border-bottom-width", inherited: false, initial: "medium";
    BorderLeftWidth => "border-left-width", inherited: false, initial: "medium";
    BorderTopStyle => "border-top-style", inherited: false, initial: "none";
    BorderRightStyle => "border-right-style", inherited: false, initial: "none";
    BorderBottomStyle => "border-bottom-style", inherited: false, initial: "none";
    BorderLeftStyle => "border-left-style", inherited: false, initial: "none";
    BorderTopColor => "border-top-color", inherited: false, initial: "currentcolor";
    BorderRightColor => "border-right-color", inherited: false, initial: "currentcolor";
    BorderBottomColor => "border-bottom-color", inherited: false, initial: "currentcolor";
    BorderLeftColor => "border-left-color", inherited: false, initial: "currentcolor";
    FontStyle => "font-style", inherited: true, initial: "normal";
    BorderCollapse => "border-collapse", inherited: true, initial: "separate";
    BorderSpacing => "border-spacing", inherited: true, initial: "0px";
    CaptionSide => "caption-side", inherited: true, initial: "top";
    VerticalAlign => "vertical-align", inherited: false, initial: "baseline";
    TableLayout => "table-layout", inherited: false, initial: "auto";
    Right => "right", inherited: false, initial: "auto";
    Bottom => "bottom", inherited: false, initial: "auto";
    ZIndex => "z-index", inherited: false, initial: "auto";
    Float => "float", inherited: false, initial: "none";
    Clear => "clear", inherited: false, initial: "none";
    OverflowX => "overflow-x", inherited: false, initial: "visible";
    OverflowY => "overflow-y", inherited: false, initial: "visible";
    BorderTopLeftRadius => "border-top-left-radius", inherited: false, initial: "0";
    BorderTopRightRadius => "border-top-right-radius", inherited: false, initial: "0";
    BorderBottomRightRadius => "border-bottom-right-radius", inherited: false, initial: "0";
    BorderBottomLeftRadius => "border-bottom-left-radius", inherited: false, initial: "0";
    BackgroundImage => "background-image", inherited: false, initial: "none";
    BackgroundRepeat => "background-repeat", inherited: false, initial: "repeat";
    BackgroundPosition => "background-position", inherited: false, initial: "0% 0%";
    BackgroundSize => "background-size", inherited: false, initial: "auto";
    MaskImage => "mask-image", inherited: false, initial: "none";
    MaskRepeat => "mask-repeat", inherited: false, initial: "repeat";
    MaskPosition => "mask-position", inherited: false, initial: "0% 0%";
    MaskSize => "mask-size", inherited: false, initial: "auto";
    FlexShrink => "flex-shrink", inherited: false, initial: "1";
    FlexWrap => "flex-wrap", inherited: false, initial: "nowrap";
    JustifyContent => "justify-content", inherited: false, initial: "normal";
    AlignItems => "align-items", inherited: false, initial: "normal";
    AlignSelf => "align-self", inherited: false, initial: "auto";
    AlignContent => "align-content", inherited: false, initial: "normal";
    Order => "order", inherited: false, initial: "0";
    MinWidth => "min-width", inherited: false, initial: "auto";
    MinHeight => "min-height", inherited: false, initial: "auto";
    MaxHeight => "max-height", inherited: false, initial: "none";
    BoxSizing => "box-sizing", inherited: false, initial: "content-box";
    GridTemplateColumns => "grid-template-columns", inherited: false, initial: "none";
    GridTemplateRows => "grid-template-rows", inherited: false, initial: "none";
    GridTemplateAreas => "grid-template-areas", inherited: false, initial: "none";
    GridAutoColumns => "grid-auto-columns", inherited: false, initial: "auto";
    GridAutoRows => "grid-auto-rows", inherited: false, initial: "auto";
    GridAutoFlow => "grid-auto-flow", inherited: false, initial: "row";
    GridRowStart => "grid-row-start", inherited: false, initial: "auto";
    GridColumnStart => "grid-column-start", inherited: false, initial: "auto";
    GridRowEnd => "grid-row-end", inherited: false, initial: "auto";
    GridColumnEnd => "grid-column-end", inherited: false, initial: "auto";
    JustifyItems => "justify-items", inherited: false, initial: "normal";
    JustifySelf => "justify-self", inherited: false, initial: "auto";
    AspectRatio => "aspect-ratio", inherited: false, initial: "auto";
    ObjectFit => "object-fit", inherited: false, initial: "fill";
    ObjectPosition => "object-position", inherited: false, initial: "50% 50%";
    Transform => "transform", inherited: false, initial: "none";
    Fill => "fill", inherited: true, initial: "black";
    Stroke => "stroke", inherited: true, initial: "none";
    StrokeWidth => "stroke-width", inherited: true, initial: "1px";
    FillRule => "fill-rule", inherited: true, initial: "nonzero";
    ClipRule => "clip-rule", inherited: true, initial: "nonzero";
    StrokeLinecap => "stroke-linecap", inherited: true, initial: "butt";
    StrokeLinejoin => "stroke-linejoin", inherited: true, initial: "miter";
    StrokeMiterlimit => "stroke-miterlimit", inherited: true, initial: "4";
    StrokeDasharray => "stroke-dasharray", inherited: true, initial: "none";
    StrokeDashoffset => "stroke-dashoffset", inherited: true, initial: "0";
    FillOpacity => "fill-opacity", inherited: true, initial: "1";
    StrokeOpacity => "stroke-opacity", inherited: true, initial: "1";
    StopColor => "stop-color", inherited: false, initial: "black";
    StopOpacity => "stop-opacity", inherited: false, initial: "1";
    TextAnchor => "text-anchor", inherited: true, initial: "start";
    DominantBaseline => "dominant-baseline", inherited: true, initial: "auto";
    Content => "content", inherited: false, initial: "normal";
    BoxShadow => "box-shadow", inherited: false, initial: "none";
    Visibility => "visibility", inherited: true, initial: "visible";
    TextTransform => "text-transform", inherited: true, initial: "none";
    Opacity => "opacity", inherited: false, initial: "1";
    LetterSpacing => "letter-spacing", inherited: true, initial: "normal";
    WordSpacing => "word-spacing", inherited: true, initial: "normal";
    TextIndent => "text-indent", inherited: true, initial: "0";
    TextOverflow => "text-overflow", inherited: false, initial: "clip";
    PointerEvents => "pointer-events", inherited: true, initial: "auto";
    UserSelect => "user-select", inherited: true, initial: "auto";
    TextShadow => "text-shadow", inherited: true, initial: "none";
    Orphans => "orphans", inherited: true, initial: "2";
    Widows => "widows", inherited: true, initial: "2";
    Translate => "translate", inherited: false, initial: "none";
    Rotate => "rotate", inherited: false, initial: "none";
    Scale => "scale", inherited: false, initial: "none";
    TransformOrigin => "transform-origin", inherited: false, initial: "50% 50%";
    Perspective => "perspective", inherited: false, initial: "none";
    PerspectiveOrigin => "perspective-origin", inherited: false, initial: "50% 50%";
    BackfaceVisibility => "backface-visibility", inherited: false, initial: "visible";
    TransformStyle => "transform-style", inherited: false, initial: "flat";
    Filter => "filter", inherited: false, initial: "none";
    BackdropFilter => "backdrop-filter", inherited: false, initial: "none";
    ClipPath => "clip-path", inherited: false, initial: "none";
    MixBlendMode => "mix-blend-mode", inherited: false, initial: "normal";
    Isolation => "isolation", inherited: false, initial: "auto";
    WillChange => "will-change", inherited: false, initial: "auto";
    ColumnCount => "column-count", inherited: false, initial: "auto";
    ColumnWidth => "column-width", inherited: false, initial: "auto";
    ColumnRuleWidth => "column-rule-width", inherited: false, initial: "3px";
    ColumnRuleStyle => "column-rule-style", inherited: false, initial: "none";
    ColumnRuleColor => "column-rule-color", inherited: false, initial: "currentcolor";
    ColumnFill => "column-fill", inherited: false, initial: "balance";
    ColumnSpan => "column-span", inherited: false, initial: "none";
    BreakBefore => "break-before", inherited: false, initial: "auto";
    BreakAfter => "break-after", inherited: false, initial: "auto";
    BreakInside => "break-inside", inherited: false, initial: "auto";
    ContainerType => "container-type", inherited: false, initial: "normal";
    ContainerName => "container-name", inherited: false, initial: "none";
    TextAlignLast => "text-align-last", inherited: true, initial: "auto";
    TextJustify => "text-justify", inherited: true, initial: "auto";
    TextWrapStyle => "text-wrap-style", inherited: true, initial: "auto";
    TabSize => "tab-size", inherited: true, initial: "8";
    LineBreak => "line-break", inherited: true, initial: "auto";
    Hyphens => "hyphens", inherited: true, initial: "manual";
    HyphenateCharacter => "hyphenate-character", inherited: true, initial: "auto";
    Contain => "contain", inherited: false, initial: "none";
    ContentVisibility => "content-visibility", inherited: false, initial: "visible";
    ContainIntrinsicWidth => "contain-intrinsic-width", inherited: false, initial: "none";
    ContainIntrinsicHeight => "contain-intrinsic-height", inherited: false, initial: "none";
    ScrollBehavior => "scroll-behavior", inherited: false, initial: "auto";
    ScrollMarginTop => "scroll-margin-top", inherited: false, initial: "0px";
    ScrollMarginRight => "scroll-margin-right", inherited: false, initial: "0px";
    ScrollMarginBottom => "scroll-margin-bottom", inherited: false, initial: "0px";
    ScrollMarginLeft => "scroll-margin-left", inherited: false, initial: "0px";
    ScrollPaddingTop => "scroll-padding-top", inherited: false, initial: "auto";
    ScrollPaddingRight => "scroll-padding-right", inherited: false, initial: "auto";
    ScrollPaddingBottom => "scroll-padding-bottom", inherited: false, initial: "auto";
    ScrollPaddingLeft => "scroll-padding-left", inherited: false, initial: "auto";
    WebkitBoxOrient => "-webkit-box-orient", inherited: false, initial: "horizontal";
    LineClamp => "-webkit-line-clamp", inherited: false, initial: "none";
    AnimationName => "animation-name", inherited: false, initial: "none";
    AnimationDuration => "animation-duration", inherited: false, initial: "0s";
    AnimationDelay => "animation-delay", inherited: false, initial: "0s";
    AnimationTimingFunction => "animation-timing-function", inherited: false, initial: "ease";
    AnimationIterationCount => "animation-iteration-count", inherited: false, initial: "1";
    AnimationDirection => "animation-direction", inherited: false, initial: "normal";
    AnimationFillMode => "animation-fill-mode", inherited: false, initial: "none";
    AnimationPlayState => "animation-play-state", inherited: false, initial: "running";
    AnimationComposition => "animation-composition", inherited: false, initial: "replace";
    TransitionProperty => "transition-property", inherited: false, initial: "all";
    TransitionDuration => "transition-duration", inherited: false, initial: "0s";
    TransitionDelay => "transition-delay", inherited: false, initial: "0s";
    TransitionTimingFunction => "transition-timing-function", inherited: false, initial: "ease";
    TransitionBehavior => "transition-behavior", inherited: false, initial: "normal";
    Appearance => "appearance", inherited: false, initial: "none";
    OutlineWidth => "outline-width", inherited: false, initial: "3px";
    OutlineStyle => "outline-style", inherited: false, initial: "none";
    OutlineColor => "outline-color", inherited: false, initial: "currentcolor";
    OutlineOffset => "outline-offset", inherited: false, initial: "0px";
    Cursor => "cursor", inherited: true, initial: "auto";
    TextDecorationStyle => "text-decoration-style", inherited: false, initial: "solid";
    TextDecorationColor => "text-decoration-color", inherited: false, initial: "currentcolor";
    TextDecorationThickness => "text-decoration-thickness", inherited: false, initial: "auto";
    TextUnderlinePosition => "text-underline-position", inherited: true, initial: "auto";
    TextUnderlineOffset => "text-underline-offset", inherited: true, initial: "auto";
}

/// `text-transform`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextTransform {
    pub case: Case,
    /// `full-width`: letters as wide as Chinese ones.
    pub wide: bool,
    /// `full-size-kana`: small kana as large as the others.
    pub kana: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Case {
    #[default]
    None,
    Uppercase,
    Lowercase,
    Capitalize,
}

impl TextTransform {
    pub fn is_none(self) -> bool {
        self == TextTransform::default()
    }

    fn read(v: &str) -> Option<TextTransform> {
        let mut t = TextTransform::default();
        if v == "none" {
            return Some(t);
        }
        let words: Vec<&str> = v.split_ascii_whitespace().collect();
        for w in &words {
            let case = match *w {
                "uppercase" => Case::Uppercase,
                "lowercase" => Case::Lowercase,
                "capitalize" => Case::Capitalize,
                "full-width" if !t.wide => {
                    t.wide = true;
                    continue;
                }
                "full-size-kana" if !t.kana => {
                    t.kana = true;
                    continue;
                }
                _ => return None,
            };
            if t.case != Case::None {
                return None;
            }
            t.case = case;
        }
        (!words.is_empty()).then_some(t)
    }

    fn css(self) -> String {
        let mut out = Vec::new();
        match self.case {
            Case::None => {}
            Case::Uppercase => out.push("uppercase"),
            Case::Lowercase => out.push("lowercase"),
            Case::Capitalize => out.push("capitalize"),
        }
        if self.wide {
            out.push("full-width");
        }
        if self.kana {
            out.push("full-size-kana");
        }
        if out.is_empty() {
            return "none".into();
        }
        out.join(" ")
    }

    /// Apply to a run of text. `word_start`: whether the run starts a word
    /// (for `capitalize`).
    pub fn apply(self, text: &str, word_start: bool) -> String {
        let text = match self.case {
            Case::None => text.to_string(),
            Case::Uppercase => text.to_uppercase(),
            Case::Lowercase => text.to_lowercase(),
            Case::Capitalize => {
                let mut out = String::with_capacity(text.len());
                let mut start = word_start;
                for c in text.chars() {
                    if start && c.is_alphanumeric() {
                        // The letters that are two in one have a form of
                        // their own for this.
                        match c {
                            'Ǆ' | 'ǆ' | 'ǅ' => out.push('ǅ'),
                            'Ǉ' | 'ǉ' | 'ǈ' => out.push('ǈ'),
                            'Ǌ' | 'ǌ' | 'ǋ' => out.push('ǋ'),
                            'Ǳ' | 'ǳ' | 'ǲ' => out.push('ǲ'),
                            c => out.extend(c.to_uppercase()),
                        }
                        start = false;
                    } else {
                        // Also after a dash or an opening quote.
                        if c.is_whitespace() || matches!(c, '-' | '\u{2010}'..='\u{2015}' | '/') {
                            start = true;
                        }
                        out.push(c);
                    }
                }
                out
            }
        };
        if !self.wide && !self.kana {
            return text;
        }
        let one = |c: char| {
            let c = if self.kana { large_kana(c) } else { c };
            match c {
                '!'..='~' if self.wide => char::from_u32(c as u32 + 0xFEE0).unwrap_or(c),
                ' ' if self.wide => '\u{3000}',
                c => c,
            }
        };
        text.chars().map(one).collect()
    }
}

/// The full size of a small kana.
fn large_kana(c: char) -> char {
    const SMALL: &str =
        "ぁぃぅぇぉっゃゅょゎゕゖァィゥェォッャュョヮヵヶㇰㇱㇲㇳㇴㇵㇶㇷㇸㇹㇺㇻㇼㇽㇾㇿ";
    const LARGE: &str =
        "あいうえおつやゆよわかけアイウエオツヤユヨワカケクシストヌハヒフヘホムラリルレロ";
    let i = SMALL.chars().position(|s| s == c);
    i.and_then(|i| LARGE.chars().nth(i)).unwrap_or(c)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    Block,
    Inline,
    ListItem,
    /// A block-level flex container (single line, no wrapping).
    Flex,
    /// A table wrapper box (`table`; `inline-table` is laid out the same,
    /// as a block-level table).
    Table,
    /// `table-row-group`
    TableRowGroup,
    /// `table-header-group`: placed before the body rows.
    TableHeaderGroup,
    /// `table-footer-group`: placed after the body rows.
    TableFooterGroup,
    TableRow,
    TableCell,
    TableCaption,
    TableColumn,
    TableColumnGroup,
    /// `display: contents`: no box; the children take its place.
    Contents,
    /// A grid container (columns from `grid-template-columns`, items
    /// placed row by row).
    Grid,
    None,
}

impl Display {
    /// Table-internal display values (everything a table is made of
    /// except the table box itself).
    pub fn is_table_part(self) -> bool {
        matches!(
            self,
            Display::TableRowGroup
                | Display::TableHeaderGroup
                | Display::TableFooterGroup
                | Display::TableRow
                | Display::TableCell
                | Display::TableCaption
                | Display::TableColumn
                | Display::TableColumnGroup
        )
    }

    pub fn is_row_group(self) -> bool {
        matches!(
            self,
            Display::TableRowGroup | Display::TableHeaderGroup | Display::TableFooterGroup
        )
    }
}

/// `float`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Float {
    None,
    Left,
    Right,
}

/// `clear`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clear {
    None,
    Left,
    Right,
    Both,
}

/// `overflow-x` or `overflow-y`. Anything but `visible` clips the content to
/// the padding box and makes the box a block formatting context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overflow {
    Visible,
    Hidden,
    /// `clip`: clipped like `hidden`.
    Clip,
    /// `scroll` and `auto`: clipped, and the reader can scroll the content
    /// (CoGgg 2.0).
    Scroll,
}

/// `background-repeat`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BgRepeat {
    Repeat,
    RepeatX,
    RepeatY,
    NoRepeat,
}

/// `fill` and `stroke` of an inline drawing (2.1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SvgPaint {
    None,
    CurrentColor,
    Color(Color),
}

/// `object-fit`: how a picture fills a box of another shape (2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectFit {
    Fill,
    Contain,
    Cover,
    None,
    ScaleDown,
}

impl ObjectFit {
    pub fn css(self) -> &'static str {
        match self {
            ObjectFit::Fill => "fill",
            ObjectFit::Contain => "contain",
            ObjectFit::Cover => "cover",
            ObjectFit::None => "none",
            ObjectFit::ScaleDown => "scale-down",
        }
    }
}

/// `aspect-ratio`: width ÷ height. With `auto` an image keeps its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AspectRatio {
    pub ratio: f32,
    pub auto: bool,
}

impl AspectRatio {
    fn parse(v: &str) -> Option<AspectRatio> {
        let auto = v.split_whitespace().any(|t| t == "auto");
        let rest: Vec<&str> = v.split_whitespace().filter(|t| *t != "auto").collect();
        let rest = rest.join(" ");
        let (w, h) = match rest.split_once('/') {
            Some((w, h)) => (w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?),
            None => (rest.trim().parse::<f32>().ok()?, 1.0),
        };
        let ratio = w / h;
        (w > 0.0 && h > 0.0 && ratio.is_finite() && ratio > 0.0)
            .then_some(AspectRatio { ratio, auto })
    }

    pub fn css(self) -> String {
        let r = (self.ratio * 1000.0).round() / 1000.0;
        format!("{}{r}", if self.auto { "auto " } else { "" })
    }
}

/// The grid properties that are kept as written and read by grid layout,
/// which knows the container's size. Shared, since most elements have none.
#[derive(Clone, Debug, PartialEq)]
pub struct GridStyle {
    pub template_columns: String,
    pub template_rows: String,
    pub template_areas: String,
    pub auto_columns: String,
    pub auto_rows: String,
    /// `grid-auto-flow`: fill columns first, and go back to fill holes.
    pub flow_column: bool,
    pub dense: bool,
    /// Placement as an item: row start, column start, row end, column end.
    pub lines: [String; 4],
}

impl GridStyle {
    fn initial() -> std::sync::Arc<GridStyle> {
        static INITIAL: std::sync::OnceLock<std::sync::Arc<GridStyle>> = std::sync::OnceLock::new();
        INITIAL
            .get_or_init(|| {
                std::sync::Arc::new(GridStyle {
                    template_columns: "none".into(),
                    template_rows: "none".into(),
                    template_areas: "none".into(),
                    auto_columns: "auto".into(),
                    auto_rows: "auto".into(),
                    flow_column: false,
                    dense: false,
                    lines: std::array::from_fn(|_| "auto".into()),
                })
            })
            .clone()
    }
}

/// Which of [`GridStyle::lines`] a placement property sets.
fn grid_line_index(p: Property) -> usize {
    match p {
        Property::GridRowStart => 0,
        Property::GridColumnStart => 1,
        Property::GridRowEnd => 2,
        _ => 3,
    }
}

/// The address in the first `url(…)` of a value.
fn first_url(value: &str) -> Option<String> {
    let start = value.to_ascii_lowercase().find("url(")?;
    let rest = value[start + 4..].trim_start();
    let url = match rest.chars().next()? {
        // A quoted address may hold brackets.
        q @ ('"' | '\'') => rest[1..].split(q).next()?,
        _ => rest.split(')').next()?.trim(),
    };
    (!url.is_empty()).then(|| url.to_string())
}

/// `background-repeat` and `mask-repeat`.
fn parse_bg_repeat(v: &str) -> Option<BgRepeat> {
    Some(match v {
        "repeat" | "repeat repeat" | "space" | "round" => BgRepeat::Repeat,
        "repeat-x" | "repeat no-repeat" => BgRepeat::RepeatX,
        "repeat-y" | "no-repeat repeat" => BgRepeat::RepeatY,
        "no-repeat" | "no-repeat no-repeat" => BgRepeat::NoRepeat,
        _ => return None,
    })
}

/// `background-size` and `mask-size`.
fn parse_bg_size(v: &str, fs: f32, root: f32) -> Option<BgSize> {
    let one = |p: &str| -> Option<Option<Size>> {
        if p == "auto" {
            return Some(None);
        }
        parse_length(p).map(|l| Some(resolve_len(l, fs, root)))
    };
    Some(match v {
        "auto" | "auto auto" => BgSize::Auto,
        "cover" => BgSize::Cover,
        "contain" => BgSize::Contain,
        _ => match split_components(v).as_slice() {
            [w] => BgSize::Explicit(one(w)?, None),
            [w, h] => BgSize::Explicit(one(w)?, one(h)?),
            _ => return None,
        },
    })
}

/// One axis of `background-position`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BgPos {
    Px(f32),
    /// Percent: aligns that point of the image with that point of the box.
    Percent(f32),
}

/// `background-size`
#[derive(Clone, Debug, PartialEq)]
pub enum BgSize {
    Auto,
    Cover,
    Contain,
    /// Width and height; `None` is auto.
    Explicit(Option<Size>, Option<Size>),
}

/// A `background-image: url(...)`: the URL as written and the address of
/// the style sheet it came from (relative URLs resolve against the sheet;
/// `None` means the page itself).
#[derive(Clone, Debug, PartialEq)]
pub struct BgImage {
    pub url: String,
    pub base: Option<String>,
}

/// `font-style`. Italic and oblique text both use the family's italic face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontStyle {
    Normal,
    Italic,
    Oblique,
}

/// `vertical-align`. Table cells know the first four; the others act as
/// `baseline` there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VerticalAlign {
    Baseline,
    Top,
    Middle,
    Bottom,
    Sub,
    Super,
    TextTop,
    TextBottom,
    /// Raised by this many pixels.
    Raise(f32),
    /// Raised by this part of the line height (1 is 100%).
    RaisePart(f32),
}

/// `position`. CoGgg lays every element out in normal flow; the value is
/// used only to recognise visually hidden elements (see
/// [`ComputedStyle::visually_hidden`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    Static,
    Relative,
    Absolute,
    Fixed,
    Sticky,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlexDirection {
    Row,
    Column,
    RowReverse,
    ColumnReverse,
}

impl ComputedStyle {
    /// Both axes in one: the box scrolls, hides or clips on at least one.
    pub fn overflow(&self) -> Overflow {
        let set = self.own_overflow();
        if set == Overflow::Visible && self.contained().paint {
            return Overflow::Clip;
        }
        set
    }

    /// What `contain`, `content-visibility` and `container-type` keep from
    /// getting out of the box.
    pub fn contained(&self) -> visual::Contained {
        self.visual
            .as_ref()
            .map_or(Default::default(), |v| v.contained)
    }

    /// The rarer properties of text.
    pub fn text(&self) -> &visual::TextWays {
        static USUAL: visual::TextWays = visual::TextWays::USUAL;
        self.visual.as_ref().map_or(&USUAL, |v| &v.text)
    }

    fn own_overflow(&self) -> Overflow {
        let either = |o| self.overflow_x == o || self.overflow_y == o;
        [Overflow::Scroll, Overflow::Hidden, Overflow::Clip]
            .into_iter()
            .find(|o| either(*o))
            .unwrap_or(Overflow::Visible)
    }
}

impl FlexDirection {
    /// True for `row` and `row-reverse` (the main axis is horizontal).
    pub fn is_row(self) -> bool {
        matches!(self, FlexDirection::Row | FlexDirection::RowReverse)
    }
    pub fn is_reverse(self) -> bool {
        matches!(
            self,
            FlexDirection::RowReverse | FlexDirection::ColumnReverse
        )
    }
    pub fn css(self) -> &'static str {
        match self {
            FlexDirection::Row => "row",
            FlexDirection::Column => "column",
            FlexDirection::RowReverse => "row-reverse",
            FlexDirection::ColumnReverse => "column-reverse",
        }
    }
}

/// `flex-wrap`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlexWrap {
    NoWrap,
    Wrap,
    WrapReverse,
}

/// `justify-content` (main axis) and `align-content` (cross axis, lines).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentAlign {
    Normal,
    Start,
    End,
    FlexStart,
    FlexEnd,
    Left,
    Right,
    Center,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
    Stretch,
    /// Of one box alone, these are its start and its end.
    Baseline,
    LastBaseline,
}

/// `align-items` and `align-self`, `justify-items` and `justify-self`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemAlign {
    Normal,
    Stretch,
    Start,
    End,
    FlexStart,
    FlexEnd,
    SelfStart,
    SelfEnd,
    Left,
    Right,
    Center,
    Baseline,
    LastBaseline,
}

impl ContentAlign {
    pub fn css(self) -> &'static str {
        match self {
            ContentAlign::Normal => "normal",
            ContentAlign::Start => "start",
            ContentAlign::End => "end",
            ContentAlign::FlexStart => "flex-start",
            ContentAlign::FlexEnd => "flex-end",
            ContentAlign::Left => "left",
            ContentAlign::Right => "right",
            ContentAlign::Center => "center",
            ContentAlign::SpaceBetween => "space-between",
            ContentAlign::SpaceAround => "space-around",
            ContentAlign::SpaceEvenly => "space-evenly",
            ContentAlign::Stretch => "stretch",
            ContentAlign::Baseline => "baseline",
            ContentAlign::LastBaseline => "last baseline",
        }
    }

    fn read(v: &str) -> Option<ContentAlign> {
        Some(match v {
            "normal" => ContentAlign::Normal,
            "start" => ContentAlign::Start,
            "end" => ContentAlign::End,
            "flex-start" => ContentAlign::FlexStart,
            "flex-end" => ContentAlign::FlexEnd,
            "left" => ContentAlign::Left,
            "right" => ContentAlign::Right,
            "center" => ContentAlign::Center,
            "space-between" => ContentAlign::SpaceBetween,
            "space-around" => ContentAlign::SpaceAround,
            "space-evenly" => ContentAlign::SpaceEvenly,
            "stretch" => ContentAlign::Stretch,
            "baseline" | "first baseline" => ContentAlign::Baseline,
            "last baseline" => ContentAlign::LastBaseline,
            _ => return None,
        })
    }
}

impl ItemAlign {
    pub fn css(self) -> &'static str {
        match self {
            ItemAlign::Normal => "normal",
            ItemAlign::Stretch => "stretch",
            ItemAlign::Start => "start",
            ItemAlign::End => "end",
            ItemAlign::FlexStart => "flex-start",
            ItemAlign::FlexEnd => "flex-end",
            ItemAlign::SelfStart => "self-start",
            ItemAlign::SelfEnd => "self-end",
            ItemAlign::Left => "left",
            ItemAlign::Right => "right",
            ItemAlign::Center => "center",
            ItemAlign::Baseline => "baseline",
            ItemAlign::LastBaseline => "last baseline",
        }
    }

    fn read(v: &str) -> Option<ItemAlign> {
        Some(match v {
            "normal" => ItemAlign::Normal,
            "stretch" => ItemAlign::Stretch,
            "start" => ItemAlign::Start,
            "end" => ItemAlign::End,
            "flex-start" => ItemAlign::FlexStart,
            "flex-end" => ItemAlign::FlexEnd,
            "self-start" => ItemAlign::SelfStart,
            "self-end" => ItemAlign::SelfEnd,
            "left" => ItemAlign::Left,
            "right" => ItemAlign::Right,
            "center" => ItemAlign::Center,
            "baseline" | "first baseline" => ItemAlign::Baseline,
            "last baseline" => ItemAlign::LastBaseline,
            _ => return None,
        })
    }
}

/// Whether an alignment says `safe` or `unsafe`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Safety {
    #[default]
    None,
    /// What is too large begins at the start, so that all of it can be
    /// reached.
    Safe,
    Unsafe,
}

impl Safety {
    fn word(self) -> &'static str {
        match self {
            Safety::None => "",
            Safety::Safe => "safe ",
            Safety::Unsafe => "unsafe ",
        }
    }

    /// Takes the word off, where one of `for_these` follows it.
    fn split(v: &str) -> Option<(Safety, &str)> {
        let (safety, rest) = match v.split_once(' ') {
            Some(("safe", r)) => (Safety::Safe, r),
            Some(("unsafe", r)) => (Safety::Unsafe, r),
            _ => return Some((Safety::None, v)),
        };
        const FITS: [&str; 9] = [
            "center",
            "start",
            "end",
            "flex-start",
            "flex-end",
            "left",
            "right",
            "self-start",
            "self-end",
        ];
        FITS.contains(&rest).then_some((safety, rest))
    }
}

/// The [`Safety`] of the six alignment properties.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Safeties([Safety; 6]);

impl Safeties {
    fn place(p: Property) -> usize {
        match p {
            Property::AlignContent => 0,
            Property::JustifyContent => 1,
            Property::AlignItems => 2,
            Property::JustifyItems => 3,
            Property::AlignSelf => 4,
            _ => 5,
        }
    }

    pub fn of(&self, p: Property) -> Safety {
        self.0[Safeties::place(p)]
    }

    fn set(&mut self, p: Property, s: Safety) {
        self.0[Safeties::place(p)] = s;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontFamily {
    SansSerif,
    Serif,
    Monospace,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineHeight {
    Normal,
    Number(f32),
    Px(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    /// Where lines begin: on the left, but for text from right to left.
    Start,
    End,
    Left,
    Center,
    Right,
    Justify,
    /// The last line, too.
    JustifyAll,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextDecoration {
    pub underline: bool,
    pub line_through: bool,
    pub overline: bool,
    /// How the box that asks for the lines draws them: its
    /// `text-decoration-style`, `-color` (its own color where that is
    /// `currentcolor`) and `-thickness`, and where it puts an underline.
    pub style: LineStyle,
    pub color: Option<crate::css::values::Color>,
    /// In 64ths of a pixel; `None` is the font's own.
    pub thickness: Option<i32>,
    /// `text-underline-position: under`: below the letters' descenders.
    pub under: bool,
    /// `text-underline-offset`, in 64ths of a pixel from the baseline.
    pub offset: Option<i32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineStyle {
    #[default]
    Solid,
    Double,
    Dotted,
    Dashed,
    Wavy,
}

impl TextDecoration {
    pub fn any(&self) -> bool {
        self.underline || self.line_through || self.overline
    }
    /// The lines of a box and those of a box around it. The lines are drawn
    /// as the innermost box that asks for any says.
    pub fn union(self, o: TextDecoration) -> TextDecoration {
        let looks = if self.any() { self } else { o };
        TextDecoration {
            underline: self.underline || o.underline,
            line_through: self.line_through || o.line_through,
            overline: self.overline || o.overline,
            ..looks
        }
    }
}

/// What becomes of the spaces and line breaks in the source
/// (`white-space-collapse`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spaces {
    Collapse,
    Preserve,
    PreserveBreaks,
    PreserveSpaces,
    /// Like `Preserve`, but spaces at the end of a line take room.
    BreakSpaces,
}

/// `white-space`: two properties in one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WhiteSpace {
    pub spaces: Spaces,
    /// `text-wrap-mode`
    pub wraps: bool,
}

impl WhiteSpace {
    pub const NORMAL: WhiteSpace = WhiteSpace {
        spaces: Spaces::Collapse,
        wraps: true,
    };

    pub fn collapses_spaces(self) -> bool {
        matches!(self.spaces, Spaces::Collapse | Spaces::PreserveBreaks)
    }
    pub fn preserves_newlines(self) -> bool {
        !matches!(self.spaces, Spaces::Collapse | Spaces::PreserveSpaces)
    }
    pub fn wraps(self) -> bool {
        self.wraps
    }
}

/// `unicode-bidi`: how text in an element is set in the text around it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bidi {
    #[default]
    Normal,
    Embed,
    Isolate,
    Override,
    IsolateOverride,
    Plaintext,
}

/// Where words may be cut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cutting {
    #[default]
    Normal,
    /// `break-all`: anywhere, as in Chinese.
    All,
    /// `keep-all`: not in Chinese either.
    Keep,
}

/// `overflow-wrap`: whether a word that is too long for a line is cut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cuts {
    #[default]
    No,
    /// `break-word`
    Words,
    /// `anywhere`: that counts for how narrow the text can be, too.
    Anywhere,
}

/// A size that a word stands for (4.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeKey {
    Min,
    Max,
    Fit,
    /// `stretch`: as much as the containing block has room for.
    Stretch,
    /// `flex-basis: content`
    Content,
}

impl SizeKey {
    pub fn css(self) -> &'static str {
        match self {
            SizeKey::Min => "min-content",
            SizeKey::Max => "max-content",
            SizeKey::Fit => "fit-content",
            SizeKey::Stretch => "stretch",
            SizeKey::Content => "content",
        }
    }

    fn read(v: &str) -> Option<SizeKey> {
        Some(match v {
            "min-content" | "-webkit-min-content" => SizeKey::Min,
            "max-content" | "-webkit-max-content" => SizeKey::Max,
            "fit-content" | "-webkit-fit-content" | "-moz-fit-content" => SizeKey::Fit,
            "stretch" | "-webkit-fill-available" | "-moz-available" => SizeKey::Stretch,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListStyle {
    Disc,
    Circle,
    Square,
    Decimal,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
    /// The triangle of a `<summary>`.
    DisclosureOpen,
    DisclosureClosed,
    /// One of the other ready-made counter styles, by its place in `counters`.
    Counter(u8),
    None,
}

impl ListStyle {
    pub fn read(v: &str) -> Option<ListStyle> {
        Some(match v {
            "disclosure-open" => ListStyle::DisclosureOpen,
            "disclosure-closed" => ListStyle::DisclosureClosed,
            "disc" => ListStyle::Disc,
            "circle" => ListStyle::Circle,
            "square" => ListStyle::Square,
            "decimal" | "decimal-leading-zero" => ListStyle::Decimal,
            "lower-alpha" | "lower-latin" => ListStyle::LowerAlpha,
            "upper-alpha" | "upper-latin" => ListStyle::UpperAlpha,
            "lower-roman" => ListStyle::LowerRoman,
            "upper-roman" => ListStyle::UpperRoman,
            "none" => ListStyle::None,
            _ => ListStyle::Counter(counters::find(v)?),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            ListStyle::Disc => "disc",
            ListStyle::Circle => "circle",
            ListStyle::Square => "square",
            ListStyle::Decimal => "decimal",
            ListStyle::LowerAlpha => "lower-alpha",
            ListStyle::UpperAlpha => "upper-alpha",
            ListStyle::LowerRoman => "lower-roman",
            ListStyle::UpperRoman => "upper-roman",
            ListStyle::DisclosureOpen => "disclosure-open",
            ListStyle::DisclosureClosed => "disclosure-closed",
            ListStyle::Counter(i) => counters::name(i),
            ListStyle::None => "none",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorderStyle {
    None,
    Hidden,
    Solid,
    Dashed,
    Dotted,
    Double,
    Groove,
    Ridge,
    Inset,
    Outset,
}

impl BorderStyle {
    pub fn is_visible(self) -> bool {
        !matches!(self, BorderStyle::None | BorderStyle::Hidden)
    }
}

pub(crate) fn border_style(v: &str) -> Option<BorderStyle> {
    Some(match v {
        "none" => BorderStyle::None,
        "hidden" => BorderStyle::Hidden,
        "solid" => BorderStyle::Solid,
        "dashed" => BorderStyle::Dashed,
        "dotted" => BorderStyle::Dotted,
        "double" => BorderStyle::Double,
        "groove" => BorderStyle::Groove,
        "ridge" => BorderStyle::Ridge,
        "inset" => BorderStyle::Inset,
        "outset" => BorderStyle::Outset,
        _ => return None,
    })
}

/// A size that may depend on the containing block.
#[derive(Clone, Debug, PartialEq)]
pub enum Size {
    Auto,
    Px(f32),
    Percent(f32),
    /// `calc(P% + Npx)`.
    Calc(f32, f32),
    /// `min()`, `max()` or `clamp()` with a percentage in it.
    Math(Arc<Math>),
    /// `min-content` and the like, for widths and heights (4.2).
    Key(SizeKey),
    /// `fit-content(…)`: like the content, but no more than this.
    FitIn(Arc<Size>),
}

impl Size {
    pub fn resolve(&self, containing: f32) -> Option<f32> {
        match self {
            Size::Auto | Size::Key(_) | Size::FitIn(_) => None,
            Size::Px(v) => Some(*v),
            Size::Percent(p) => Some(containing * p / 100.0),
            Size::Calc(p, n) => Some(containing * p / 100.0 + n),
            // Of a size that isn't known: no limit, as a percentage alone.
            Size::Math(_) if containing.is_infinite() => Some(containing),
            Size::Math(m) => Some(m.resolve(containing)),
        }
    }

    /// `resolve` for what can't be less than nothing (widths, padding,
    /// gaps): there, `calc(50% - 600px)` is at least 0.
    pub fn resolve_size(&self, containing: f32) -> Option<f32> {
        self.resolve(containing).map(|v| v.max(0.0))
    }

    /// Depends on the containing block's size.
    pub fn is_relative(&self) -> bool {
        matches!(self, Size::Percent(_) | Size::Calc(..) | Size::Math(_))
    }

    /// It is worked out from the content, or from the room there is.
    pub fn is_key(&self) -> bool {
        matches!(self, Size::Key(_) | Size::FitIn(_))
    }

    /// The same for the content box, where this includes `by` pixels of
    /// padding and border.
    pub(crate) fn within(&self, by: f32) -> Size {
        let less = |v: f32| (v - by).max(0.0);
        match self {
            _ if by == 0.0 => self.clone(),
            Size::Auto | Size::Key(_) => self.clone(),
            Size::Px(v) => Size::Px(less(*v)),
            Size::Percent(p) => Size::Calc(*p, -by),
            Size::Calc(p, n) => Size::Calc(*p, n - by),
            Size::Math(m) => Size::from_math((**m).clone().plus(Math::px(-by))),
            Size::FitIn(s) => Size::FitIn(Arc::new(s.within(by))),
        }
    }

    pub fn from_math(m: Math) -> Size {
        match m {
            Math::Line(0.0, n) => Size::Px(n),
            Math::Line(p, 0.0) => Size::Percent(p),
            Math::Line(p, n) => Size::Calc(p, n),
            m => Size::Math(Arc::new(m)),
        }
    }

    /// For arithmetic; `auto` counts as nothing.
    pub fn to_math(&self) -> Math {
        match self {
            Size::Auto | Size::Key(_) | Size::FitIn(_) => Math::px(0.0),
            Size::Px(v) => Math::px(*v),
            Size::Percent(p) => Math::Line(*p, 0.0),
            Size::Calc(p, n) => Math::Line(*p, *n),
            Size::Math(m) => (**m).clone(),
        }
    }
}

/// The sizes set for a box, all for its content box.
#[derive(Clone, Debug, PartialEq)]
pub struct Sizes {
    pub width: Size,
    pub min_width: Size,
    /// `Size::Auto` means `none`.
    pub max_width: Size,
    pub height: Size,
    pub min_height: Size,
    /// `Size::Auto` means `none`.
    pub max_height: Size,
}

/// Computed values for one element.
#[derive(Clone, Debug, PartialEq)]
pub struct ComputedStyle {
    pub display: Display,
    pub color: Color,
    pub background_color: Color,
    pub font_size: f32,
    pub font_weight: u16,
    pub font_family: FontFamily,
    /// The families named before (and with) the one `font_family` stands
    /// for, in lower case: a font of the page may have one of these names.
    pub font_names: std::sync::Arc<[String]>,
    /// The page's font it is set in (see [`crate::webfont`]), or 0, and what
    /// `line-height: normal` is in it.
    pub web_font: u32,
    pub normal_line: f32,
    pub line_height: LineHeight,
    pub text_align: TextAlign,
    pub text_decoration: TextDecoration,
    pub white_space: WhiteSpace,
    /// `direction: rtl`.
    pub rtl: bool,
    pub bidi: Bidi,
    pub cutting: Cutting,
    /// `overflow-wrap: break-word` or `anywhere`: a word that is too long
    /// for a line is cut.
    pub cuts_long: Cuts,
    pub list_style_type: ListStyle,
    /// `list-style-position: inside`: the marker is part of the first line.
    pub list_style_inside: bool,
    pub width: Size,
    /// `Size::Auto` means `none`.
    pub max_width: Size,
    pub height: Size,
    /// top, right, bottom, left
    pub margin: [Size; 4],
    pub padding: [Size; 4],
    pub border_width: [f32; 4],
    pub border_style: [BorderStyle; 4],
    pub border_color: [Color; 4],
    pub flex_direction: FlexDirection,
    pub flex_grow: f32,
    /// `Size::Auto` means `auto`.
    pub flex_basis: Size,
    /// Fixed gaps in px (`normal` computes to 0 in flex containers).
    /// Percentages are of the container's content box.
    pub row_gap: Size,
    pub column_gap: Size,
    /// `column-gap: normal`, which is a line's height between columns and
    /// nothing elsewhere.
    pub normal_gap: bool,
    pub normal_row_gap: bool,
    /// How many lines of a paragraph stay together at the end and at the
    /// beginning of a column.
    pub orphans: u8,
    pub widows: u8,
    pub flex_shrink: f32,
    pub flex_wrap: FlexWrap,
    pub justify_content: ContentAlign,
    pub align_items: ItemAlign,
    /// `None` is `auto` (use the container's `align-items`).
    pub align_self: Option<ItemAlign>,
    pub align_content: ContentAlign,
    /// `safe` and `unsafe` with these, `justify-items` and `justify-self`.
    pub safeties: Safeties,
    pub order: i32,
    /// `box-sizing: border-box`: width and height include padding and
    /// border. Layout goes by [`ComputedStyle::sizes`].
    pub border_box: bool,
    /// An atomic inline box: `inline-block`, `inline-flex`, `inline-table`
    /// (`display` then says how its inside is laid out).
    pub inline_level: bool,
    /// `display: flow-root`: a block that keeps its floats and margins in.
    pub flow_root: bool,
    /// `display: -webkit-box`, the flex container before there were any.
    pub old_flex: bool,
    pub grid: std::sync::Arc<GridStyle>,
    /// `justify-items` and `justify-self` (grid only).
    pub justify_items: ItemAlign,
    pub justify_self: Option<ItemAlign>,
    pub aspect_ratio: Option<self::AspectRatio>,
    pub object_fit: self::ObjectFit,
    pub object_position: (BgPos, BgPos),
    /// What `transform`, `filter`, `columns` and the like say, if any of
    /// them says something (see [`visual`]).
    pub visual: Option<Arc<visual::Visual>>,
    pub fill: SvgPaint,
    pub stroke: SvgPaint,
    /// `stroke-width`, in the drawing's own units.
    pub stroke_width: f32,
    /// More that only drawings know, as CSS text (3.3).
    pub drawn: Option<Arc<Vec<(Property, String)>>>,
    /// `Size::Auto` is `auto`: 0 for blocks, the content's minimum for
    /// flex items.
    pub min_width: Size,
    pub min_height: Size,
    /// `Size::Auto` means `none`.
    pub max_height: Size,
    pub position: Position,
    pub left: Size,
    pub top: Size,
    pub font_style: FontStyle,
    /// `border-collapse: collapse`
    pub border_collapse: bool,
    /// `border-spacing`: horizontal, vertical (px).
    pub border_spacing: (f32, f32),
    /// `caption-side: bottom`
    pub caption_bottom: bool,
    pub vertical_align: VerticalAlign,
    /// `table-layout: fixed`
    pub table_layout_fixed: bool,
    pub right: Size,
    pub bottom: Size,
    /// `None` is `auto`.
    pub z_index: Option<i32>,
    /// `z-index` counts though it isn't positioned: it is a flex or grid
    /// item.
    pub stacks: bool,
    /// The place among open dialogs and popovers, from 1; 0 for others.
    pub top_layer: u16,
    /// The level of the outermost `position: fixed` box it is in, or is.
    /// Open dialogs and popovers are over everything else.
    pub fixed_level: Option<i32>,
    pub float: Float,
    pub clear: Clear,
    /// `overflow-x` and `overflow-y` (3.9).
    pub overflow_x: Overflow,
    pub overflow_y: Overflow,
    /// top-left, top-right, bottom-right, bottom-left (px or %).
    pub border_radius: [Size; 4],
    pub background_image: Option<BgImage>,
    /// `mask-image: url(…)`: the background colour shows through this
    /// picture (how many sites draw their icons).
    pub mask_image: Option<BgImage>,
    pub mask_repeat: BgRepeat,
    pub mask_position: (BgPos, BgPos),
    pub mask_size: BgSize,
    pub background_repeat: BgRepeat,
    pub background_position: (BgPos, BgPos),
    pub background_size: BgSize,
    /// Set by CoGgg (not a CSS property) when the element is visually
    /// hidden; layout then treats it like `display: none`.
    pub hidden: bool,
    /// `content` (2.0): `None` is `none`/`normal`.
    pub content: Option<Vec<effects::ContentPart>>,
    /// The text of a generated `::before`/`::after` element, with `attr()`
    /// and quotes resolved.
    pub generated_text: String,
    pub box_shadow: Vec<effects::Shadow>,
    pub text_shadow: Option<Arc<Vec<effects::Shadow>>>,
    /// `visibility: hidden` (or `collapse`): laid out but not painted.
    pub invisible: bool,
    pub text_transform: TextTransform,
    /// `letter-spacing` and `word-spacing` in px.
    pub letter_spacing: f32,
    pub word_spacing: f32,
    pub text_indent: Size,
    /// `text-indent: hanging` and `each-line`.
    pub indents: (bool, bool),
    /// `text-overflow: ellipsis`.
    pub ellipsis: bool,
    /// `pointer-events: none`.
    pub untouchable: bool,
    /// `user-select: none`: the mouse doesn't mark its text (4.1).
    pub unmarkable: bool,
    pub opacity: f32,
    /// A `background-image` gradient (2.0), painted under any url() image.
    pub background_gradient: Option<effects::Gradient>,
}

impl ComputedStyle {
    /// Padding and border: across, and down. `cb_w` is the containing
    /// block's width, which percentages are of.
    pub fn inner_edges(&self, cb_w: f32) -> (f32, f32) {
        let pad = |i: usize| self.padding[i].resolve_size(cb_w).unwrap_or(0.0);
        let b = self.used_border();
        (pad(1) + pad(3) + b[1] + b[3], pad(0) + pad(2) + b[0] + b[2])
    }

    /// What the content box is to be, going by `box-sizing`.
    pub fn sizes(&self, cb_w: f32) -> Sizes {
        let table = self.display == Display::Table;
        let (across, down) = match self.border_box && !table {
            true => self.inner_edges(cb_w),
            false => (0.0, 0.0),
        };
        Sizes {
            width: self.width.within(across),
            min_width: self.min_width.within(across),
            max_width: self.max_width.within(across),
            height: self.height.within(down),
            min_height: self.min_height.within(down),
            max_height: self.max_height.within(down),
        }
    }

    /// One of the properties in `drawn`, if it isn't the initial value.
    pub fn drawn_text(&self, prop: Property) -> Option<&str> {
        let all = self.drawn.as_ref()?;
        all.iter().find(|d| d.0 == prop).map(|d| d.1.as_str())
    }

    fn set_drawn(&mut self, prop: Property, v: Option<String>) {
        if self.drawn_text(prop) == v.as_deref() {
            return;
        }
        let mut all = self.drawn.as_deref().cloned().unwrap_or_default();
        all.retain(|d| d.0 != prop);
        all.extend(v.map(|v| (prop, v)));
        self.drawn = (!all.is_empty()).then(|| Arc::new(all));
    }

    /// The `z-index` it is painted by. What is fixed to the window comes
    /// with the fixed box it is in.
    pub fn level(&self) -> i32 {
        let fixed = self.position == Position::Fixed;
        let around = self.fixed_level.filter(|_| fixed);
        around.or(self.z_index).unwrap_or(0)
    }

    pub fn initial() -> ComputedStyle {
        ComputedStyle {
            display: Display::Inline,
            color: Color::BLACK,
            background_color: Color::TRANSPARENT,
            font_size: 16.0,
            font_weight: 400,
            font_family: FontFamily::SansSerif,
            font_names: std::sync::Arc::new([]),
            web_font: 0,
            normal_line: 1.2,
            line_height: LineHeight::Normal,
            text_align: TextAlign::Start,
            text_decoration: TextDecoration::default(),
            white_space: WhiteSpace::NORMAL,
            rtl: false,
            bidi: Bidi::Normal,
            cutting: Cutting::Normal,
            cuts_long: Cuts::No,
            list_style_type: ListStyle::Disc,
            list_style_inside: false,
            width: Size::Auto,
            max_width: Size::Auto,
            height: Size::Auto,
            margin: [const { Size::Px(0.0) }; 4],
            padding: [const { Size::Px(0.0) }; 4],
            border_width: [3.0; 4],
            border_style: [BorderStyle::None; 4],
            border_color: [Color::BLACK; 4],
            flex_direction: FlexDirection::Row,
            flex_grow: 0.0,
            flex_basis: Size::Auto,
            row_gap: Size::Px(0.0),
            column_gap: Size::Px(0.0),
            normal_gap: true,
            normal_row_gap: true,
            orphans: 2,
            widows: 2,
            flex_shrink: 1.0,
            flex_wrap: FlexWrap::NoWrap,
            justify_content: ContentAlign::Normal,
            align_items: ItemAlign::Normal,
            align_self: None,
            align_content: ContentAlign::Normal,
            safeties: Safeties::default(),
            order: 0,
            border_box: false,
            inline_level: false,
            flow_root: false,
            old_flex: false,
            grid: GridStyle::initial(),
            justify_items: ItemAlign::Normal,
            justify_self: None,
            aspect_ratio: None,
            object_fit: self::ObjectFit::Fill,
            object_position: (BgPos::Percent(50.0), BgPos::Percent(50.0)),
            visual: None,
            fill: SvgPaint::Color(Color::BLACK),
            stroke: SvgPaint::None,
            stroke_width: 1.0,
            drawn: None,
            min_width: Size::Auto,
            min_height: Size::Auto,
            max_height: Size::Auto,
            position: Position::Static,
            left: Size::Auto,
            top: Size::Auto,
            font_style: FontStyle::Normal,
            border_collapse: false,
            border_spacing: (0.0, 0.0),
            caption_bottom: false,
            vertical_align: VerticalAlign::Baseline,
            table_layout_fixed: false,
            right: Size::Auto,
            bottom: Size::Auto,
            stacks: false,
            z_index: None,
            top_layer: 0,
            fixed_level: None,
            float: Float::None,
            clear: Clear::None,
            overflow_x: Overflow::Visible,
            overflow_y: Overflow::Visible,
            border_radius: [const { Size::Px(0.0) }; 4],
            background_image: None,
            mask_image: None,
            mask_repeat: BgRepeat::Repeat,
            mask_position: (BgPos::Percent(0.0), BgPos::Percent(0.0)),
            mask_size: BgSize::Auto,
            background_repeat: BgRepeat::Repeat,
            background_position: (BgPos::Percent(0.0), BgPos::Percent(0.0)),
            background_size: BgSize::Auto,
            hidden: false,
            content: None,
            generated_text: String::new(),
            box_shadow: Vec::new(),
            text_shadow: None,
            invisible: false,
            text_transform: Default::default(),
            letter_spacing: 0.0,
            word_spacing: 0.0,
            text_indent: Size::Px(0.0),
            indents: (false, false),
            ellipsis: false,
            untouchable: false,
            unmarkable: false,
            opacity: 1.0,
            background_gradient: None,
        }
    }

    /// The picture the background colour is seen through, if any. A box
    /// that also has a background picture of its own is painted unmasked.
    pub fn background_mask(&self) -> Option<&BgImage> {
        self.mask_image
            .as_ref()
            .filter(|_| self.background_image.is_none())
    }

    /// The "visually hidden" pattern sites use for screen-reader text and
    /// skip links: taken out of flow (`position: absolute` or `fixed`) and
    /// either shrunk to a 1px box or moved far off-screen. CoGgg has no
    /// out-of-flow positioning, so it doesn't render these; otherwise their
    /// text would appear in the middle of the page.
    pub fn visually_hidden(&self) -> Option<String> {
        if !matches!(self.position, Position::Absolute | Position::Fixed) {
            return None;
        }
        let tiny = |s: &Size| matches!(s, Size::Px(v) if *v <= 1.0);
        if tiny(&self.width) && tiny(&self.height) {
            return Some(format!(
                "position: {} with a {}×{} box",
                if self.position == Position::Fixed {
                    "fixed"
                } else {
                    "absolute"
                },
                fmt_size(&self.width, "auto"),
                fmt_size(&self.height, "auto")
            ));
        }
        for (name, v) in [("left", &self.left), ("top", &self.top)] {
            if let Size::Px(px) = v {
                if *px <= -999.0 {
                    return Some(format!(
                        "position: absolute with {name}: {}",
                        format_px(*px)
                    ));
                }
            }
        }
        None
    }

    /// A form field is drawn the usual way: with `appearance: none`, a tick
    /// box is a plain box and a drop-down has no arrow.
    pub fn looks_native(&self) -> bool {
        self.visual.as_ref().is_some_and(|v| v.native)
    }

    /// It is painted as one thing with all that is in it.
    pub fn makes_layer(&self) -> bool {
        self.opacity < 1.0 || self.visual.as_ref().is_some_and(|v| v.is_layer())
    }

    /// Even boxes that are fixed to the window are placed against it.
    pub fn holds_fixed(&self) -> bool {
        self.visual.as_ref().is_some_and(|v| v.holds_fixed())
    }

    /// `row-gap` and `column-gap` in a content box this large. Percentages
    /// of a height that isn't known come to nothing.
    pub fn gaps(&self, width: f32, height: Option<f32>) -> (f32, f32) {
        let gap = |s: &Size, of: f32| s.resolve_size(of).unwrap_or(0.0);
        (
            gap(&self.row_gap, height.unwrap_or(0.0)),
            gap(&self.column_gap, width),
        )
    }

    /// Taken out of normal flow: `position: absolute` or `fixed`.
    pub fn is_out_of_flow(&self) -> bool {
        matches!(self.position, Position::Absolute | Position::Fixed)
    }

    /// Positioned: anything but `static` (sticky is laid out as relative
    /// without offsets).
    pub fn is_positioned(&self) -> bool {
        self.position != Position::Static
    }

    pub fn is_floated(&self) -> bool {
        self.float != Float::None && !self.is_out_of_flow()
    }

    /// The font its text is set in.
    pub fn font(&self) -> crate::text::FontSpec {
        crate::text::FontSpec {
            size: self.font_size,
            bold: self.is_bold(),
            mono: self.font_family == FontFamily::Monospace,
            serif: self.font_family == FontFamily::Serif,
            italic: self.is_italic(),
            tab: 0.0,
            web: self.web_font,
            letter: self.letter_spacing,
            word: self.word_spacing,
            rtl: false,
        }
    }

    pub fn is_italic(&self) -> bool {
        self.font_style != FontStyle::Normal
    }

    pub fn is_bold(&self) -> bool {
        self.font_weight >= 600
    }

    /// Used line height in px.
    pub fn line_height_px(&self) -> f32 {
        match self.line_height {
            LineHeight::Normal => self.font_size * self.normal_line,
            LineHeight::Number(n) => self.font_size * n,
            LineHeight::Px(px) => px,
        }
    }

    /// Border widths actually used for layout and painting (0 when the
    /// border style is `none` or `hidden`).
    pub fn used_border(&self) -> [f32; 4] {
        let mut out = [0.0; 4];
        for (i, o) in out.iter_mut().enumerate() {
            if self.border_style[i].is_visible() {
                *o = self.border_width[i];
            }
        }
        out
    }
}

/// Why a property has its computed value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Won the cascade; index into [`NodeStyle::matched`].
    Declared(usize),
    /// Inherited from an ancestor. `from` is the nearest ancestor where the
    /// value was actually declared.
    Inherited { from: NodeId },
    /// No declaration anywhere up the chain: the initial value.
    Initial,
}

/// The [`Source`] of each property. Nearly all have their initial value, so
/// only the others are noted, in a few bytes each: there is one of these for
/// every element of a page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sources(Box<[(Property, u32)]>);

/// Set on the number of an ancestor, not on that of a declaration.
const FROM_ANCESTOR: u32 = 1 << 31;

impl Sources {
    fn new(all: &[(Property, Source)]) -> Sources {
        let short = |(p, s): &(Property, Source)| {
            let n = match s {
                Source::Declared(i) => *i as u32,
                Source::Inherited { from } => from.0 as u32 | FROM_ANCESTOR,
                Source::Initial => return None,
            };
            Some((*p, n))
        };
        let mut few: Vec<(Property, u32)> = Vec::with_capacity(all.len());
        few.extend(all.iter().filter_map(short));
        few.sort_unstable_by_key(|f| f.0);
        Sources(few.into())
    }

    pub fn of(&self, p: Property) -> Source {
        let found = self.0.iter().find(|f| f.0 == p);
        found.map_or(Source::Initial, |f| Self::long(f.1))
    }

    fn long(n: u32) -> Source {
        let i = (n & !FROM_ANCESTOR) as usize;
        match n & FROM_ANCESTOR {
            0 => Source::Declared(i),
            _ => Source::Inherited { from: NodeId(i) },
        }
    }

    /// Those that don't have their initial value, in [`Property::ALL`] order.
    pub fn iter(&self) -> impl Iterator<Item = (Property, Source)> + '_ {
        self.0.iter().map(|f| (f.0, Self::long(f.1)))
    }
}

/// One matched declaration: which sheet, rule and declaration, with the
/// specificity of the selector that matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Matched {
    pub sheet: usize,
    pub rule: usize,
    pub decl: usize,
    /// Index of the matching selector in the rule (`usize::MAX` for a
    /// `style` attribute).
    pub selector: usize,
    pub specificity: Specificity,
}

/// Cascade result for one element.
#[derive(Clone, Debug)]
pub struct NodeStyle {
    /// Elements that look the same have the very same.
    pub computed: Arc<ComputedStyle>,
    /// Every declaration that applied to this element, in source order.
    /// Elements with the same have the very same list.
    pub matched: Arc<[Matched]>,
    pub sources: Sources,
    /// Engine notes about fallbacks (e.g. unsupported `display` values).
    pub notes: Vec<String>,
    /// Declarations whose selector matched but whose `@media` condition
    /// did not match the viewport, so they took no part in the cascade.
    pub inactive: Arc<[Matched]>,
    /// Custom properties (`--x`) in effect, inherited and declared.
    pub custom: vars::CustomProps,
    /// What the rules alone make of it, while animations change that.
    pub base: Option<Arc<ComputedStyle>>,
    /// Its `style` attribute and the HTML attributes that work like CSS, as
    /// style sheets: `matched` counts them on from those of the page.
    pub own: OwnSheets,
}

pub type OwnSheets = Arc<Vec<Stylesheet>>;

impl NodeStyle {
    pub fn source(&self, p: Property) -> Source {
        self.sources.of(p)
    }
}

/// All computed styles of a document.
#[derive(Clone, Debug, Default)]
pub struct Styles {
    /// Sheets in cascade order: user-agent, page sheets. What elements bring
    /// themselves is in [`NodeStyle::own`].
    pub sheets: Arc<Vec<Stylesheet>>,
    /// The same, made ready for matching.
    ready: Option<Arc<Ready>>,
    /// Viewport width (CSS px) the media queries were evaluated against.
    pub viewport_width: f32,
    /// The size viewport units were worked out with.
    viewport: (f32, f32),
    /// One for each node, also for the many that scripts make and that are
    /// nowhere on the page, so without a style they take little room.
    nodes: Vec<Option<Arc<NodeStyle>>>,
    /// The insides of `container-type` boxes that `@container` was asked
    /// about.
    pub(crate) boxes: Boxes,
    /// Whether any rule asks about containers.
    pub(crate) asks_boxes: bool,
    /// Whether any `style` attribute goes by the window's size.
    pub(crate) asks_view: bool,
    /// The elements that something animates.
    moving: std::collections::HashSet<NodeId>,
    /// The page is shown: animations go on.
    pub(crate) live: bool,
}

/// The width and height of the content of boxes, as of the last layout.
pub type Boxes = Arc<std::collections::HashMap<NodeId, (f32, f32)>>;

impl Styles {
    /// Complete every element's style. What several share stays shared.
    pub(crate) fn complete(&mut self, f: impl Fn(&mut Arc<ComputedStyle>)) {
        let mut done: HashMap<*const ComputedStyle, [Arc<ComputedStyle>; 2]> = HashMap::new();
        for n in self.nodes.iter_mut().flatten() {
            let n = Arc::make_mut(n);
            for s in std::iter::once(&mut n.computed).chain(n.base.as_mut()) {
                // With the old one, so that its address stays its own.
                let [_, new] = done.entry(Arc::as_ptr(s)).or_insert_with(|| {
                    let mut new = s.clone();
                    f(&mut new);
                    [s.clone(), new]
                });
                *s = new.clone();
            }
        }
    }

    pub(crate) fn ready(&self) -> Option<&Arc<Ready>> {
        self.ready.as_ref()
    }

    pub(crate) fn viewport(&self) -> (f32, f32) {
        self.viewport
    }

    /// Whether an element's rules give it what is around it for a property.
    fn asks_around(&self, id: NodeId, p: Property) -> bool {
        self.node(id).is_some_and(|s| match s.source(p) {
            Source::Declared(i) => {
                let value = &self.declaration(s, &s.matched[i]).value;
                value.eq_ignore_ascii_case("inherit") || vars::has_var(value)
            }
            _ => false,
        })
    }

    /// The elements that something animates.
    pub(crate) fn moving(&self) -> &std::collections::HashSet<NodeId> {
        &self.moving
    }

    /// The elements whose style isn't the very same as in `old`: now, and
    /// then.
    pub(crate) fn others<'a>(
        &'a self,
        old: &'a Styles,
    ) -> impl Iterator<Item = (NodeId, Option<&'a NodeStyle>, Option<&'a NodeStyle>)> {
        let n = self.nodes.len().max(old.nodes.len());
        let of = |s: &'a Styles, i: usize| s.nodes.get(i).and_then(Option::as_ref);
        (0..n).filter_map(move |i| {
            let (a, b) = (of(self, i), of(old, i));
            let same = match (a, b) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (a, b) => a.is_none() && b.is_none(),
            };
            (!same).then(|| (NodeId(i), a.map(|s| &**s), b.map(|s| &**s)))
        })
    }

    /// The first difference between these styles and `o`, for checking.
    pub fn differs(&self, o: &Styles, doc: &Document) -> Option<String> {
        for i in 0..self.nodes.len().max(o.nodes.len()) {
            let id = NodeId(i);
            let what = match (self.node(id), o.node(id)) {
                (None, None) => continue,
                (Some(_), None) => "has a style, but isn't shown".to_string(),
                (None, Some(_)) => "has no style".to_string(),
                (Some(a), Some(b)) => {
                    let list = |s: &Styles, n: &NodeStyle| -> Vec<String> {
                        let all = n.matched.iter();
                        all.map(|m| {
                            let d = s.declaration(n, m);
                            format!(
                                "{} {{ {}: {} }}",
                                s.selector_text(n, m),
                                d.property,
                                d.value
                            )
                        })
                        .collect()
                    };
                    if a.computed != b.computed {
                        let of = |s: &NodeStyle, p: &Property| computed_text(*p, &s.computed);
                        let p = Property::ALL.iter().find(|p| of(a, p) != of(b, p));
                        match p {
                            Some(p) => {
                                format!("{}: {} instead of {}", p.name(), of(a, p), of(b, p))
                            }
                            None => format!("{:?} instead of {:?}", a.computed, b.computed),
                        }
                    } else if list(self, a) != list(o, b) {
                        format!("matches {:?} instead of {:?}", list(self, a), list(o, b))
                    } else if a.custom != b.custom {
                        "has other custom properties".to_string()
                    } else if a.sources != b.sources {
                        let mut all = a.sources.iter().zip(b.sources.iter());
                        let d = all.find(|(a, b)| a != b);
                        format!("has a value from elsewhere: {d:?}")
                    } else {
                        continue;
                    }
                }
            };
            return Some(format!("{} ({i}) {what}", doc.label(id)));
        }
        None
    }

    /// The same styles for a window of another width.
    pub(crate) fn set_width(&mut self, width: f32) {
        self.viewport_width = width;
        self.viewport.0 = width;
    }

    pub fn node(&self, id: NodeId) -> Option<&NodeStyle> {
        self.nodes.get(id.0)?.as_deref()
    }

    pub fn get(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.node(id).map(|n| &*n.computed)
    }

    /// The style sheet of a declaration that matched `node`.
    pub fn sheet<'a>(&'a self, node: &'a NodeStyle, m: &Matched) -> &'a Stylesheet {
        let page = self.sheets.len();
        match m.sheet.checked_sub(page) {
            None => &self.sheets[m.sheet],
            Some(i) => &node.own[i],
        }
    }

    pub fn declaration<'a>(&'a self, node: &'a NodeStyle, m: &Matched) -> &'a Declaration {
        &self.sheet(node, m).rules[m.rule].declarations[m.decl]
    }

    pub fn selector_text(&self, node: &NodeStyle, m: &Matched) -> String {
        if m.selector == usize::MAX {
            "style attribute".into()
        } else if m.selector == HINT_SELECTOR {
            "HTML attribute".into()
        } else {
            self.sheet(node, m).rules[m.rule].selectors[m.selector]
                .text
                .clone()
        }
    }

    /// Cascade sort key: higher wins.
    pub fn cascade_key(&self, node: &NodeStyle, m: &Matched) -> CascadeKey {
        cascade_key(self.sheet(node, m), m)
    }

    /// Matched declarations for `prop`, highest priority first.
    pub fn candidates(&self, node: &NodeStyle, prop: Property) -> Vec<usize> {
        let mut idx: Vec<usize> = (0..node.matched.len())
            .filter(|&i| {
                let d = self.declaration(node, &node.matched[i]);
                d.property == prop.name()
                    || (d.value.contains("var(") && shorthand_covers(&d.property, prop.name()))
            })
            .collect();
        idx.sort_by(|&a, &b| {
            self.cascade_key(node, &node.matched[b])
                .cmp(&self.cascade_key(node, &node.matched[a]))
        });
        idx
    }

    /// The `@media` condition of the rule a declaration came from.
    pub fn media_text(&self, node: &NodeStyle, m: &Matched) -> Option<String> {
        let sheet = self.sheet(node, m);
        sheet.media_text(sheet.rules.get(m.rule)?.media)
    }

    /// Whether the declaration's `@media` block uses unsupported syntax.
    pub fn media_unsupported(&self, node: &NodeStyle, m: &Matched) -> bool {
        let sheet = self.sheet(node, m);
        sheet
            .rules
            .get(m.rule)
            .is_some_and(|r| sheet.media_unsupported(r.media))
    }

    /// Line of the innermost `@media` keyword around a declaration.
    pub fn media_line(&self, node: &NodeStyle, m: &Matched) -> Option<usize> {
        let sheet = self.sheet(node, m);
        sheet.media_line(sheet.rules.get(m.rule)?.media)
    }

    /// Matched declarations for `prop` whose `@media` condition is false.
    pub fn inactive_candidates(&self, node: &NodeStyle, prop: Property) -> Vec<Matched> {
        node.inactive
            .iter()
            .copied()
            .filter(|m| self.declaration(node, m).property == prop.name())
            .collect()
    }

    /// Human-readable location of a declaration, e.g.
    /// `style.css, line 12` or `user-agent stylesheet, line 20`.
    pub fn location(&self, node: &NodeStyle, m: &Matched) -> String {
        let sheet = self.sheet(node, m);
        let d = self.declaration(node, m);
        let layer = sheet
            .rules
            .get(m.rule)
            .and_then(|r| r.layer)
            .and_then(|l| sheet.layers.get(l))
            .filter(|n| !n.contains(" anonymous "));
        match (sheet.origin, layer) {
            (Origin::Inline | Origin::Hint, _) => sheet.label.clone(),
            (_, Some(name)) => format!("{}, line {}, @layer {name}", sheet.label, d.line),
            (_, None) => format!("{}, line {}", sheet.label, d.line),
        }
    }
}

/// Cascade level of a declaration: user-agent normal, attribute hints,
/// author normal, author `!important`, user-agent `!important`.
fn cascade_level(important: bool, origin: Origin) -> u8 {
    match (important, origin) {
        (false, Origin::UserAgent) => 0,
        (_, Origin::Hint) => 1,
        (false, _) => 2,
        (true, Origin::UserAgent) => 4,
        (true, _) => 3,
    }
}

/// Cascade sort key: origin and importance, shadow tree, cascade layer,
/// specificity, then source order. Higher wins.
pub type CascadeKey = (u8, u32, u32, Specificity, (usize, usize, usize));

fn cascade_key(sheet: &Stylesheet, m: &Matched) -> CascadeKey {
    let d = &sheet.rules[m.rule].declarations[m.decl];
    let level = cascade_level(d.important, sheet.origin);
    // The page has a say about a component before the component's own rules
    // for its host and slots; with `!important` it is the other way round.
    let tree = if d.important {
        sheet.depth
    } else {
        u32::MAX - sheet.depth
    };
    (
        level,
        tree,
        layer_key(sheet, m.rule, d.important),
        m.specificity,
        (m.sheet, m.rule, m.decl),
    )
}

/// Where a rule's `@layer` puts it within its origin (CSS Cascade 5): for
/// normal declarations unlayered rules beat every layer and later layers
/// beat earlier ones; `!important` reverses that.
fn layer_key(sheet: &Stylesheet, rule: usize, important: bool) -> u32 {
    if sheet.origin == Origin::Inline {
        return u32::MAX;
    }
    let rank = sheet
        .rules
        .get(rule)
        .and_then(|r| r.layer)
        .map(|l| sheet.layer_ranks.get(l).copied().unwrap_or(0));
    match (rank, important) {
        (None, false) => u32::MAX,
        (Some(r), false) => r,
        (None, true) => 0,
        (Some(r), true) => u32::MAX - 1 - r,
    }
}

/// Give every `@layer` of the page one document-wide order. Layers are
/// ordered by where the sheets, read in cascade order, first name them; a
/// nested layer (`a.b`) sits inside its parent, whose own rules beat those
/// of its sublayers (CSS Cascade 5, "Layer Ordering").
fn rank_layers(sheets: &mut [Stylesheet]) {
    // Full names in order of first appearance; an unnamed layer is unique
    // to its sheet.
    let key_of = |si: usize, name: &str| {
        // Each shadow tree has layers of its own.
        let tree = match sheets[si].scope {
            Some(r) => format!(" tree {}.", r.0),
            None => String::new(),
        };
        if name.contains(" anonymous ") {
            tree + &name.replace(" anonymous ", &format!(" anonymous {si}:"))
        } else {
            tree + name
        }
    };
    let mut names: Vec<String> = Vec::new();
    for (si, sheet) in sheets.iter().enumerate() {
        for name in &sheet.layers {
            let k = key_of(si, name);
            if !names.contains(&k) {
                names.push(k);
            }
        }
    }
    if names.is_empty() {
        return;
    }
    // Children of each layer (by full name; "" is the top), in order.
    let parent_of = |n: &str| {
        n.rsplit_once('.')
            .map_or(String::new(), |(p, _)| p.to_string())
    };
    let mut children: std::collections::HashMap<String, Vec<String>> = Default::default();
    for n in &names {
        children.entry(parent_of(n)).or_default().push(n.clone());
    }
    // Post-order: a layer's sublayers rank below the layer itself.
    let mut rank: std::collections::HashMap<String, u32> = Default::default();
    fn visit(
        n: &str,
        children: &std::collections::HashMap<String, Vec<String>>,
        rank: &mut std::collections::HashMap<String, u32>,
    ) {
        if let Some(kids) = children.get(n) {
            for k in kids {
                visit(k, children, rank);
            }
        }
        if !n.is_empty() {
            let r = rank.len() as u32;
            rank.insert(n.to_string(), r);
        }
    }
    visit("", &children, &mut rank);
    let ranks: Vec<Vec<u32>> = sheets
        .iter()
        .enumerate()
        .map(|(si, sheet)| {
            let of = |n: &String| rank.get(&key_of(si, n)).copied().unwrap_or(0);
            sheet.layers.iter().map(of).collect()
        })
        .collect();
    for (sheet, r) in sheets.iter_mut().zip(ranks) {
        sheet.layer_ranks = r;
    }
}

/// Selector index used for attribute hints in [`Matched::selector`].
pub const HINT_SELECTOR: usize = usize::MAX - 1;

/// Where a page style sheet comes from, in document order.
#[derive(Clone, Debug, PartialEq)]
pub enum SheetSource {
    /// Contents of the n-th `<style>` element (1-based), and its `media`
    /// attribute if any.
    StyleElement {
        node: NodeId,
        index: usize,
        text: String,
        media: Option<String>,
        scope: Option<NodeId>,
    },
    /// `href` of a `<link rel="stylesheet">`, unresolved, and its `media`
    /// attribute if any.
    Link {
        node: NodeId,
        href: String,
        media: Option<String>,
        scope: Option<NodeId>,
    },
    /// A style sheet a script made and gave to the page or a shadow tree.
    /// No element is its own: `node` is a number beyond them.
    Adopted {
        node: NodeId,
        text: Arc<str>,
        scope: Option<NodeId>,
    },
}

/// Where the numbers of adopted style sheets begin.
const ADOPTED: usize = usize::MAX / 4;
/// The most of them that a tree can have.
const MOST_ADOPTED: usize = 4096;

impl SheetSource {
    /// The element the sheet comes from.
    pub fn node(&self) -> NodeId {
        match self {
            SheetSource::StyleElement { node, .. }
            | SheetSource::Link { node, .. }
            | SheetSource::Adopted { node, .. } => *node,
        }
    }

    /// The shadow tree the sheet is for; `None` for the page's own.
    pub fn scope(&self) -> Option<NodeId> {
        match self {
            SheetSource::StyleElement { scope, .. }
            | SheetSource::Link { scope, .. }
            | SheetSource::Adopted { scope, .. } => *scope,
        }
    }

    /// The `media` attribute (2.0.1): the sheet applies only where it
    /// matches, so a `media="print"` sheet never changes the screen.
    pub fn media(&self) -> Option<&str> {
        match self {
            SheetSource::StyleElement { media, .. } | SheetSource::Link { media, .. } => {
                media.as_deref()
            }
            SheetSource::Adopted { .. } => None,
        }
    }
}

/// `text` with its `em` and `rem` lengths in px, but for what is inside
/// `[line names]`.
fn in_px(text: &str, em: f32, rem: f32) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let (mut i, mut names) = (0, 0);
    while i < b.len() {
        let c = b[i];
        let starts =
            c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit));
        let inside = i > 0 && (b[i - 1].is_ascii_alphanumeric() || matches!(b[i - 1], b'-' | b'_'));
        // A sign belongs to the number, not to a name.
        let inside =
            inside && !(i > 0 && b[i - 1] == b'-' && !(i > 1 && b[i - 2].is_ascii_alphanumeric()));
        if names > 0 || !starts || inside {
            names += (c == b'[') as usize;
            names -= (c == b']' && names > 0) as usize;
            let ch = text[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        let digits = b[i..]
            .iter()
            .take_while(|c| c.is_ascii_digit() || **c == b'.')
            .count();
        let unit_at = i + digits;
        let letters = b[unit_at..]
            .iter()
            .take_while(|c| c.is_ascii_alphabetic())
            .count();
        let (number, unit) = (&text[i..unit_at], &text[unit_at..unit_at + letters]);
        let of = if unit.eq_ignore_ascii_case("em") {
            Some(em)
        } else if unit.eq_ignore_ascii_case("rem") {
            Some(rem)
        } else {
            None
        };
        match (of, number.parse::<f32>()) {
            (Some(of), Ok(n)) => out.push_str(&format!("{}px", n * of)),
            _ => out.push_str(&text[i..unit_at + letters]),
        }
        i = unit_at + letters;
    }
    out
}

/// List the page's style sheets in document order. Alternate style sheets
/// (`rel="alternate stylesheet"`), which a page offers but doesn't apply,
/// and disabled ones are left out.
pub fn sheet_sources(doc: &Document) -> Vec<SheetSource> {
    let mut out = Vec::new();
    let mut style_index = 0;
    for &n in &doc.index().sheets {
        let Some(el) = doc.element(n).filter(|_| !doc.sheets_off.contains(&n)) else {
            continue;
        };
        let media = el
            .attr("media")
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_string);
        match el.tag.as_str() {
            "style" => {
                let text = doc.text_content(n);
                if !doc.may_use(crate::dom::Inline::Style, n, &text) {
                    continue;
                }
                style_index += 1;
                out.push(SheetSource::StyleElement {
                    node: n,
                    index: style_index,
                    text,
                    media,
                    scope: doc.scope_of(n),
                });
            }
            "link" => {
                let rel = el.attr("rel").unwrap_or("").to_ascii_lowercase();
                let mut rels = rel.split_ascii_whitespace();
                let is_sheet = rels.clone().any(|r| r == "stylesheet");
                let alternate = rels.any(|r| r == "alternate");
                if is_sheet && !alternate && el.attr("disabled").is_none() {
                    if let Some(href) = el.attr("href") {
                        if !href.trim().is_empty() {
                            out.push(SheetSource::Link {
                                node: n,
                                href: href.trim().to_string(),
                                media,
                                scope: doc.scope_of(n),
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    // After those in the same tree.
    let mut trees: Vec<NodeId> = doc.shadows.adopted.keys().copied().collect();
    trees.sort_unstable();
    for tree in trees {
        let scope = Some(tree).filter(|t| *t != doc.root());
        if !scope.is_none_or(|r| doc.is_attached(r)) {
            continue;
        }
        let all = doc.shadows.adopted[&tree].iter().take(MOST_ADOPTED);
        out.extend(all.enumerate().map(|(i, text)| SheetSource::Adopted {
            node: NodeId(ADOPTED + tree.0 * MOST_ADOPTED + i),
            text: text.clone(),
            scope,
        }));
    }
    out
}

/// Parse `<style>` contents into a sheet labelled for the inspector.
pub fn style_element_sheet(index: usize, text: &str) -> Stylesheet {
    parse_stylesheet(
        text,
        Origin::Author,
        &format!("<style> block #{index}"),
        None,
    )
}

/// One that a script made.
pub fn adopted_sheet(text: &str) -> Stylesheet {
    parse_stylesheet(text, Origin::Author, "a script's style sheet", None)
}

pub fn ua_sheet() -> Stylesheet {
    parse_stylesheet(
        UA_STYLESHEET,
        Origin::UserAgent,
        "user-agent stylesheet",
        None,
    )
}

/// Extra user-agent rules for quirks-mode documents (HTML standard,
/// rendering section 15.3.8): tables don't inherit fonts, white-space or
/// text-align from outside, which old table layouts depend on.
pub const QUIRKS_STYLESHEET: &str = "table { font-weight: initial; font-style: initial; font-size: initial; line-height: initial; white-space: initial; text-align: initial; }\n";

pub fn quirks_sheet() -> Stylesheet {
    parse_stylesheet(
        QUIRKS_STYLESHEET,
        Origin::UserAgent,
        "user-agent stylesheet (quirks mode: the page has no standards doctype)",
        None,
    )
}

/// Width used for media queries when no viewport is known yet.
pub const DEFAULT_VIEWPORT_WIDTH: f32 = 1024.0;
/// Height `vh` is measured against when no viewport is known yet.
pub const DEFAULT_VIEWPORT_HEIGHT: f32 = 800.0;

/// For each `@media` block of each sheet, whether it matches at
/// `viewport_width`. Two widths with the same signature produce identical
/// styles, so callers can reuse a cascade result across resizes.
pub fn media_signature(sheets: &[Stylesheet], viewport_width: f32) -> Vec<bool> {
    sheets
        .iter()
        .flat_map(|s| s.with_imports(None))
        .flat_map(|s| s.media.iter().map(move |m| m.matches_self(viewport_width)))
        .collect()
}

/// Run the cascade over the whole document. `viewport_width` is the width
/// media queries are evaluated against (the width layout will use).
pub fn compute_styles(
    doc: &Document,
    author_sheets: Vec<Stylesheet>,
    viewport_width: f32,
    viewport_height: f32,
) -> Styles {
    let viewport = (viewport_width, viewport_height);
    cascade(doc, &author_sheets, viewport, Boxes::default(), None, None)
}

/// The style sheets of a page as matching needs them. Kept until they change.
#[derive(Debug)]
pub(crate) struct Ready {
    pub sheets: Arc<Vec<Stylesheet>>,
    index: RuleIndex,
    keyframes: Keyframes,
    pub reach: reach::Reach,
    pub pseudos: Arc<Pseudos>,
}

type Keyframes = std::collections::HashMap<String, Arc<Vec<crate::animate::Keyframe>>>;

impl Ready {
    /// What is known already is used again if it is of the same sheets.
    pub fn new(
        doc: &Document,
        author_sheets: &[Stylesheet],
        viewport_width: f32,
        known: Option<&Arc<Ready>>,
    ) -> Arc<Ready> {
        let mut list: Vec<(&Stylesheet, Option<NodeId>, u32)> = Vec::new();
        for s in author_sheets {
            let depth = doc.scope_depth(s.scope);
            let all = s.with_imports(Some(viewport_width)).into_iter();
            list.extend(all.map(|i| (i, s.scope, depth)));
        }
        let browser = browser_sheets(doc.quirks_mode(), doc.scripting);
        let pseudos = Pseudos::new(author_sheets, known.map(|k| &k.pseudos));
        if let Some(k) = known {
            let (a, b) = k.sheets.split_at(browser.len().min(k.sheets.len()));
            let same = |a: &Stylesheet, b: &Stylesheet| {
                Arc::ptr_eq(&a.rules, &b.rules)
                    && a.media_attr == b.media_attr
                    && a.media.len() == b.media.len()
                    && a.layers.len() == b.layers.len()
                    && a.keyframes.len() == b.keyframes.len()
                    && a.label == b.label
                    && a.url == b.url
            };
            if Arc::ptr_eq(&k.pseudos, &pseudos)
                && a.len() == browser.len()
                && b.len() == list.len()
                && a.iter().zip(&browser).all(|(a, b)| same(a, b))
                && (b.iter().zip(&list)).all(|(a, (b, scope, depth))| {
                    (a.scope, a.depth) == (*scope, *depth) && same(a, b)
                })
            {
                return k.clone();
            }
        }
        let mut sheets = browser;
        sheets.extend(list.into_iter().map(|(i, scope, depth)| {
            let mut i = i.clone();
            i.imported.clear();
            i.scope = scope;
            i.depth = depth;
            i
        }));
        rank_layers(&mut sheets);
        Arc::new(Ready {
            index: RuleIndex::build(&sheets),
            keyframes: keyframes_of(&sheets),
            reach: reach::Reach::of(&sheets),
            sheets: Arc::new(sheets),
            pseudos,
        })
    }
}

fn keyframes_of(sheets: &[Stylesheet]) -> Keyframes {
    let all = sheets.iter().flat_map(|s| &s.keyframes);
    all.map(|k| (k.name.clone(), Arc::new(motion::keyframes(k))))
        .collect()
}

/// The browser's own style sheets, read once.
fn browser_sheets(quirks: bool, scripting: bool) -> Vec<Stylesheet> {
    static SHEETS: std::sync::OnceLock<[Stylesheet; 3]> = std::sync::OnceLock::new();
    let [plain, odd, no_script] = SHEETS.get_or_init(|| {
        let no_script = parse_stylesheet(
            "noscript { display: none !important; }",
            Origin::UserAgent,
            "user-agent stylesheet (scripts are on)",
            None,
        );
        [ua_sheet(), quirks_sheet(), no_script]
    });
    let mut out = vec![plain.clone()];
    if quirks {
        out.push(odd.clone());
    }
    if scripting {
        out.push(no_script.clone());
    }
    out
}

/// The cascade, told how large containers are and what there was before:
/// then animations and transitions begin and end by it.
pub(crate) fn cascade(
    doc: &Document,
    author_sheets: &[Stylesheet],
    (viewport_width, viewport_height): (f32, f32),
    boxes: Boxes,
    before: Option<&Styles>,
    known: Option<&Arc<Ready>>,
) -> Styles {
    let ready = Ready::new(doc, author_sheets, viewport_width, known);
    let mut cascade = Cascade::new(ready.clone(), (viewport_width, viewport_height));
    cascade.boxes = boxes.clone();
    cascade.live = before.is_some();
    let mut nodes: Vec<Option<Arc<NodeStyle>>> = vec![None; doc.nodes.len()];
    let looked = std::mem::take(&mut doc.motion.lock().looked);
    for id in doc.flat_descendants(doc.root()) {
        let up = |n: NodeId| nodes.get(n.0).and_then(|s| s.as_deref());
        let old = looked.get(&id).map(|o| &*o.1);
        let old = old.or_else(|| before.and_then(|b| b.node(id)));
        let made = cascade.style(doc, id, &up, old);
        nodes[id.0] = made.map(Arc::new);
    }
    if cascade.live {
        leave_gone(doc, &nodes);
    }
    let moves =
        |n: &(usize, &Option<Arc<NodeStyle>>)| n.1.as_ref().is_some_and(|n| n.base.is_some());
    let moving = nodes.iter().enumerate().filter(moves);
    Styles {
        moving: moving.map(|n| NodeId(n.0)).collect(),
        sheets: ready.sheets.clone(),
        ready: Some(ready),
        viewport: (viewport_width, viewport_height),
        viewport_width,
        nodes,
        boxes,
        asks_boxes: cascade.asks_boxes,
        asks_view: cascade.asks_view,
        live: cascade.live,
    }
}

/// The initial values, for a node that has a box but no style of its own:
/// it is laid out and painted with these rather than ending the page.
pub fn unstyled() -> &'static ComputedStyle {
    static INITIAL: std::sync::LazyLock<ComputedStyle> =
        std::sync::LazyLock::new(ComputedStyle::initial);
    &INITIAL
}

/// Elements that went away took their animations along.
fn leave_gone(doc: &Document, nodes: &[Option<Arc<NodeStyle>>]) {
    let mut moving = doc.motion.lock();
    let mut gone: Vec<NodeId> = moving.anims.values().filter_map(|a| a.node).collect();
    let style = |n: NodeId| nodes.get(n.0).and_then(|s| s.as_deref());
    gone.retain(|n| {
        style(*n).is_none_or(|s| s.computed.display == Display::None)
            || motion::in_nothing(doc, *n, &style)
    });
    for n in gone {
        moving.leave(n);
    }
}

/// How much of a page an animation's step has changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Moved {
    #[default]
    Nothing,
    /// Only how things are painted, not where they are.
    Paint,
    Layout,
}

/// Properties that change nothing about the layout.
fn only_paints(p: Property) -> bool {
    use Property::*;
    matches!(
        p,
        Transform
            | Translate
            | Rotate
            | Scale
            | TransformOrigin
            | Perspective
            | PerspectiveOrigin
            | Filter
            | BackdropFilter
            | ClipPath
            | Opacity
            | BackgroundColor
            | BackgroundPosition
            | BackgroundSize
            | BoxShadow
            | BorderTopColor
            | BorderRightColor
            | BorderBottomColor
            | BorderLeftColor
            | BorderTopLeftRadius
            | BorderTopRightRadius
            | BorderBottomRightRadius
            | BorderBottomLeftRadius
            | ColumnRuleColor
            | ObjectPosition
    )
}

/// Whether two layouts gave containers the same sizes.
pub(crate) fn same_boxes(
    a: &std::collections::HashMap<NodeId, (f32, f32)>,
    b: &std::collections::HashMap<NodeId, (f32, f32)>,
) -> bool {
    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
    a.len() == b.len()
        && a.iter()
            .all(|(n, s)| b.get(n).is_some_and(|o| near(o.0, s.0) && near(o.1, s.1)))
}

impl Styles {
    /// The sizes that containers have in a layout.
    pub(crate) fn containers(
        &self,
        layout: &crate::layout::LayoutTree,
    ) -> std::collections::HashMap<NodeId, (f32, f32)> {
        let mut out = std::collections::HashMap::new();
        if let Some(root) = &layout.root {
            root.walk(&mut |b| {
                let Some(n) = b.node else { return };
                let v = self.get(n).and_then(|s| s.visual.as_ref());
                let c = v.and_then(|v| v.container.as_ref());
                if c.is_some_and(|c| c.inline || c.block) {
                    out.insert(n, (b.dims.content.width, b.dims.content.height));
                }
            });
        }
        out
    }

    /// Bring what is animated up to the time the page's clock has. Nothing
    /// else has changed, so rules needn't be looked for again.
    pub(crate) fn animate(
        &mut self,
        doc: &Document,
        font: &dyn Fn(&mut Arc<ComputedStyle>),
    ) -> Moved {
        let mut nodes: Vec<NodeId> = {
            let motion = doc.motion.lock();
            motion.anims.values().filter_map(|a| a.node).collect()
        };
        // Those that were animated a moment ago, too.
        nodes.extend(self.moving.iter());
        nodes.sort_unstable();
        nodes.dedup();
        nodes.retain(|n| self.node(*n).is_some());
        if nodes.is_empty() {
            return Moved::Nothing;
        }
        // Parents before what is in them.
        nodes.sort_by_cached_key(|n| {
            let mut depth = 0;
            let mut at = *n;
            while let Some(p) = doc.flat_parent(at) {
                depth += 1;
                at = p;
            }
            depth
        });
        let Some(ready) = self.ready.clone() else {
            return Moved::Nothing;
        };
        let mut cascade = Cascade::new(ready, self.viewport);
        cascade.boxes = self.boxes.clone();
        let root = doc.document_element().and_then(|r| self.get(r));
        cascade.root_font_size = root.map_or(16.0, |r| r.font_size);
        let mut moved = Moved::Nothing;
        let mut done = std::collections::HashSet::new();
        let mut at = 0;
        while at < nodes.len() {
            let id = nodes[at];
            at += 1;
            if !done.insert(id) {
                continue;
            }
            let Some(old) = self.nodes[id.0].clone() else {
                continue;
            };
            let up = |n: NodeId| self.nodes.get(n.0).and_then(|s| s.as_deref());
            let mut new = cascade.work_out(
                doc,
                id,
                (old.matched.to_vec(), old.inactive.to_vec(), old.own.clone()),
                &up,
                Some(&old),
            );
            font(&mut new.computed);
            match new.base.is_some() {
                true => self.moving.insert(id),
                false => self.moving.remove(&id),
            };
            let (a, b) = (&old.computed, &new.computed);
            if a == b && Arc::ptr_eq(&old.custom, &new.custom) {
                self.nodes[id.0] = Some(Arc::new(new));
                continue;
            }
            let mut inherited = old.custom != new.custom;
            let mut asked: Vec<NodeId> = Vec::new();
            for p in Property::ALL {
                if a == b {
                    break;
                }
                if computed_text(*p, a) != computed_text(*p, b) {
                    moved = moved.max(if only_paints(*p) {
                        Moved::Paint
                    } else {
                        Moved::Layout
                    });
                    inherited |= p.inherited();
                    // What isn't handed down may be asked for: `inherit`.
                    if !p.inherited() {
                        let children = doc.flat_children(id);
                        asked.extend(children.iter().filter(|c| self.asks_around(**c, *p)));
                    }
                }
            }
            if a.makes_layer() != b.makes_layer() || a.holds_fixed() != b.holds_fixed() {
                moved = Moved::Layout;
            }
            self.nodes[id.0] = Some(Arc::new(new));
            if inherited {
                // All that is in it, right after it.
                let below: Vec<NodeId> = doc
                    .flat_descendants(id)
                    .into_iter()
                    .filter(|n| *n != id && self.node(*n).is_some())
                    .collect();
                for n in &below {
                    done.remove(n);
                }
                nodes.splice(at..at, below);
            } else {
                for n in &asked {
                    done.remove(n);
                }
                nodes.splice(at..at, asked);
            }
        }
        moved
    }
}

/// The styles of single elements as the document is now, for scripts that
/// ask before the page is laid out again.
pub struct Probe {
    cascade: Cascade,
    /// The styles before.
    before: Arc<Styles>,
}

impl Probe {
    /// With the style sheets that `styles` were made from.
    pub fn new(styles: &Arc<Styles>) -> Probe {
        let ready = styles.ready.clone().unwrap_or_else(|| {
            let doc = Document::new();
            Ready::new(&doc, &[], styles.viewport_width, None)
        });
        let mut cascade = Cascade::new(ready, styles.viewport);
        cascade.boxes = styles.boxes.clone();
        Probe {
            cascade,
            before: styles.clone(),
        }
    }

    /// `version` tells one state of the document from another: what was
    /// worked out for the same one is still right.
    pub fn node(&mut self, doc: &Document, id: NodeId, version: u64) -> Option<Arc<NodeStyle>> {
        let mut path = vec![id];
        while let Some(p) = doc.flat_parent(path[path.len() - 1]) {
            path.push(p);
        }
        if path.iter().any(|n| doc.is_left_out(*n)) {
            return None;
        }
        let mut made: Vec<(NodeId, Arc<NodeStyle>)> = Vec::new();
        for id in path.into_iter().rev() {
            let looked = doc.motion.lock().looked.get(&id).cloned();
            if let Some((_, s)) = looked.as_ref().filter(|l| l.0 == version) {
                made.push((id, s.clone()));
                continue;
            }
            let up = |n: NodeId| made.iter().find(|m| m.0 == n).map(|m| &*m.1);
            let old = looked
                .map(|l| l.1)
                .or_else(|| self.before.nodes.get(id.0).cloned().flatten());
            // Only what is in the page is animated.
            self.cascade.live = self.before.live && doc.is_attached(id);
            let old = old.as_deref().filter(|_| self.cascade.live);
            let style = self.cascade.style(doc, id, &up, old);
            let Some(s) = style.map(Arc::new) else { break };
            let mut motion = doc.motion.lock();
            motion.looked.insert(id, (version, s.clone()));
            made.push((id, s));
        }
        made.pop().filter(|m| m.0 == id).map(|m| m.1)
    }
}

/// What applies to an element, what would with another window, and the
/// sheets it brings itself.
type Found = (Vec<Matched>, Vec<Matched>, OwnSheets);

/// Most elements bring none.
fn no_sheets(own: Vec<Stylesheet>) -> OwnSheets {
    static NONE: std::sync::OnceLock<OwnSheets> = std::sync::OnceLock::new();
    match own.is_empty() {
        true => NONE.get_or_init(OwnSheets::default).clone(),
        false => Arc::new(own),
    }
}

/// What the cascade needs besides the document.
struct Cascade {
    ready: Arc<Ready>,
    initial: ComputedStyle,
    root_font_size: f32,
    viewport: (f32, f32),
    boxes: Boxes,
    asks_boxes: bool,
    asks_view: bool,
    /// The page itself is styled, so animations begin and end by it.
    live: bool,
    /// Custom properties worked out before: by those of the parent, which are
    /// held here, and the declarations.
    custom: std::collections::HashMap<Declared, (vars::CustomProps, vars::CustomProps)>,
    /// By parent, the elements in it that others may be just like.
    alike: std::collections::HashMap<NodeId, Vec<NodeId>>,
    shelf: Shelf,
}

/// The styles made so far, by the rules that made them and what was around:
/// the cells of a table and the links of a text all look the same.
#[derive(Default)]
struct Shelf {
    styles: HashMap<u64, Vec<Arc<ComputedStyle>>, Quick>,
    lists: std::collections::HashSet<Arc<[Matched]>, Quick>,
}

/// A hash of small numbers, quicker than the standard one: the lists of
/// matched declarations it is for run to hundreds of numbers an element,
/// and a page's style sheets only choose which indexes go in them.
#[derive(Default, Clone, Copy)]
struct QuickHash(u64);

impl QuickHash {
    fn add(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

impl Hasher for QuickHash {
    fn write(&mut self, bytes: &[u8]) {
        for c in bytes.chunks(8) {
            let mut v = [0u8; 8];
            v[..c.len()].copy_from_slice(c);
            self.add(u64::from_le_bytes(v));
        }
    }
    fn write_u8(&mut self, n: u8) {
        self.add(n.into());
    }
    fn write_u16(&mut self, n: u16) {
        self.add(n.into());
    }
    fn write_u32(&mut self, n: u32) {
        self.add(n.into());
    }
    fn write_u64(&mut self, n: u64) {
        self.add(n);
    }
    fn write_usize(&mut self, n: usize) {
        self.add(n as u64);
    }
    fn finish(&self) -> u64 {
        // Mixed once more, so that the low bits the table looks at depend on
        // all of it.
        let x = self.0 ^ (self.0 >> 29);
        x.wrapping_mul(0xbf58_476d_1ce4_e5b9) ^ (x >> 32)
    }
}

type Quick = std::hash::BuildHasherDefault<QuickHash>;

impl Shelf {
    /// The declarations that count for an element, held once.
    fn list(&mut self, all: Vec<Matched>) -> Arc<[Matched]> {
        if let Some(l) = self.lists.get(&all[..]) {
            return l.clone();
        }
        let l: Arc<[Matched]> = all.into();
        self.lists.insert(l.clone());
        l
    }

    fn share(
        &mut self,
        made: ComputedStyle,
        around: *const ComputedStyle,
        matched: &[Matched],
    ) -> Arc<ComputedStyle> {
        let mut h = QuickHash::default();
        around.hash(&mut h);
        for m in matched {
            (m.sheet, m.rule, m.decl).hash(&mut h);
        }
        let like = self.styles.entry(h.finish()).or_default();
        if let Some(s) = like.iter().find(|s| ***s == made) {
            return s.clone();
        }
        let made = Arc::new(made);
        // Styles that take the text or the size of each element along are
        // all different.
        if like.len() < 8 {
            like.push(made.clone());
        }
        made
    }
}

/// So many kinds of elements in one are told apart.
const MOST_KINDS: usize = 8;

/// Where the parent's custom properties are, and an element's declarations of
/// some: by style sheet, rule and place.
type Declared = (usize, Vec<(usize, usize, usize)>);

/// The styles of the elements around the one that is worked out.
type Up<'a> = dyn Fn(NodeId) -> Option<&'a NodeStyle> + 'a;

/// An animated value goes before all rules but important ones; one of a
/// transition before those, too.
type Overlay = std::collections::HashMap<String, (String, bool)>;

impl Cascade {
    fn new(ready: Arc<Ready>, viewport: (f32, f32)) -> Cascade {
        Cascade {
            ready,
            initial: ComputedStyle::initial(),
            root_font_size: 16.0,
            viewport,
            boxes: Default::default(),
            asks_boxes: false,
            asks_view: false,
            live: false,
            custom: Default::default(),
            alike: Default::default(),
            shelf: Default::default(),
        }
    }

    /// One element's style, given its parent's. Its `style` attribute and
    /// the HTML attributes that work like CSS become sheets of its own.
    fn style(
        &mut self,
        doc: &Document,
        id: NodeId,
        up: &Up,
        old: Option<&NodeStyle>,
    ) -> Option<NodeStyle> {
        let found = self.find(doc, id, up)?;
        Some(self.work_out(doc, id, found, up, old))
    }

    /// The declarations that are for the element.
    fn find(&mut self, doc: &Document, id: NodeId, up: &Up) -> Option<Found> {
        let NodeData::Element(el) = &doc.node(id).data else {
            return None;
        };

        // Inline style attribute becomes its own sheet.
        let mut inline_sheet = None;
        if let Some(style) = el.attr("style") {
            self.asks_view |= vars::uses_viewport(style);
            let decls = parse_declaration_block(style, 1);
            if !decls.is_empty() {
                inline_sheet = Some(Stylesheet {
                    label: format!("style attribute on <{}>", doc.label(id)),
                    rules: Arc::new(vec![crate::css::Rule {
                        selectors: Vec::new(),
                        declarations: decls,
                        line: 1,
                        media: None,
                        layer: None,
                        container: None,
                        starting: false,
                    }]),
                    depth: doc.scope_depth(doc.scope_of(id)),
                    ..Stylesheet::empty(Origin::Inline)
                });
            }
        }

        // Matching. Rules whose @media condition is false are matched too,
        // but recorded separately so the inspector can explain them.
        let mut matched = Vec::new();
        let mut inactive = Vec::new();
        // A generated ::before/::after element is matched through its host.
        let host = match doc.is_generated(id) {
            true => doc.parent_element(id).unwrap_or(id),
            false => id,
        };
        let ready = self.ready.clone();
        let page = ready.sheets.len();
        let mut own: Vec<Stylesheet> = Vec::new();
        for (si, ri) in ready
            .index
            .candidates(doc, host, doc.element(host).unwrap_or(el))
        {
            let sheet = &ready.sheets[si];
            {
                let rule = &sheet.rules[ri];
                if rule.starting {
                    continue;
                }
                let mut active = sheet.media_matches(rule.media, self.viewport.0);
                let best = rule
                    .selectors
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.matches_in(doc, id, sheet.scope))
                    .max_by_key(|(_, s)| s.specificity());
                if let Some((sel_i, sel)) = best {
                    if let Some(c) = rule.container {
                        self.asks_boxes = true;
                        active = active && self.in_container(doc, id, sheet, c, up);
                    }
                    let target = if active { &mut matched } else { &mut inactive };
                    for di in 0..rule.declarations.len() {
                        target.push(Matched {
                            sheet: si,
                            rule: ri,
                            decl: di,
                            selector: sel_i,
                            specificity: sel.specificity(),
                        });
                    }
                }
            }
        }
        for hint in hints::hints_for(doc, id) {
            let si = page + own.len();
            let decls: Vec<Declaration> = hint
                .declarations
                .iter()
                .map(|(p, v)| Declaration {
                    property: p.to_string(),
                    value: v.clone(),
                    important: false,
                    line: 1,
                    shorthand: None,
                })
                .collect();
            for di in 0..decls.len() {
                matched.push(Matched {
                    sheet: si,
                    rule: 0,
                    decl: di,
                    selector: HINT_SELECTOR,
                    specificity: Specificity::default(),
                });
            }
            own.push(Stylesheet {
                label: format!("HTML attribute {}", hint.label),
                rules: Arc::new(vec![crate::css::Rule {
                    selectors: Vec::new(),
                    declarations: decls,
                    line: 1,
                    media: None,
                    layer: None,
                    container: None,
                    starting: false,
                }]),
                ..Stylesheet::empty(Origin::Hint)
            });
        }
        if let Some(sheet) = inline_sheet.take() {
            let si = page + own.len();
            for di in 0..sheet.rules[0].declarations.len() {
                matched.push(Matched {
                    sheet: si,
                    rule: 0,
                    decl: di,
                    selector: usize::MAX,
                    specificity: Specificity::INLINE,
                });
            }
            own.push(sheet);
        }
        Some((matched, inactive, no_sheets(own)))
    }

    /// The element's `direction`, which says what `inline-start` means.
    fn is_rtl(
        &self,
        matched: &[Matched],
        view: &StylesView,
        custom: &vars::CustomProps,
        parent: &ComputedStyle,
    ) -> bool {
        let own = matched
            .iter()
            .filter(|m| view.decl(m).property == "direction");
        let Some(m) = own.max_by_key(|m| view.key(m)) else {
            return parent.rtl;
        };
        let value = &view.decl(m).value;
        let value = vars::substitute(value, custom).unwrap_or_default();
        match value.trim().to_ascii_lowercase().as_str() {
            "rtl" => true,
            "ltr" | "initial" => false,
            _ => parent.rtl,
        }
    }

    /// The nearest box around the element that a `@container` rule can be
    /// asked of, and whether the rule holds.
    fn in_container(
        &self,
        doc: &Document,
        id: NodeId,
        sheet: &Stylesheet,
        rule: usize,
        up: &Up,
    ) -> bool {
        let mut next = Some(rule);
        while let Some(i) = next {
            let r = &sheet.containers[i];
            next = r.parent;
            let (wide, high) = r.test.as_ref().map_or((false, false), |t| t.sizes());
            let mut at = doc.flat_parent(id);
            let found = loop {
                let Some(n) = at else { break None };
                at = doc.flat_parent(n);
                let Some(style) = up(n) else { continue };
                let c = style
                    .computed
                    .visual
                    .as_ref()
                    .and_then(|v| v.container.as_ref());
                let named = match (&r.name, c) {
                    (None, _) => true,
                    (Some(n), Some(c)) => c.names.contains(n),
                    _ => false,
                };
                let sized =
                    (!wide || c.is_some_and(|c| c.inline)) && (!high || c.is_some_and(|c| c.block));
                if named && sized {
                    break Some((n, style, c));
                }
            };
            let Some((n, style, c)) = found else {
                return false;
            };
            let Some(test) = &r.test else { continue };
            let inside = self.boxes.get(&n);
            let holds = test.holds(&crate::css::container::Asked {
                width: inside.filter(|_| c.is_some_and(|c| c.inline)).map(|b| b.0),
                height: inside.filter(|_| c.is_some_and(|c| c.block)).map(|b| b.1),
                em: style.computed.font_size,
                rem: self.root_font_size,
                property: &|name| style.custom.get(name).cloned(),
            });
            if holds != Some(true) {
                return false;
            }
        }
        true
    }

    /// The size that `cqw` and `cqh` are shares of.
    fn unit_box(&self, doc: &Document, id: NodeId, up: &Up) -> (f32, f32) {
        let (mut w, mut h) = (None, None);
        let mut at = doc.flat_parent(id);
        while let Some(n) = at.filter(|_| w.is_none() || h.is_none()) {
            at = doc.flat_parent(n);
            let style = up(n).and_then(|s| s.computed.visual.as_ref());
            let Some(c) = style.and_then(|v| v.container.as_ref()) else {
                continue;
            };
            let inside = self.boxes.get(&n);
            if c.inline {
                w = w.or(inside.map(|b| b.0));
            }
            if c.block {
                h = h.or(inside.map(|b| b.1));
            }
        }
        (w.unwrap_or(self.viewport.0), h.unwrap_or(self.viewport.1))
    }

    /// The element's style from the declarations that count for it, with
    /// its animations.
    fn work_out(
        &mut self,
        doc: &Document,
        id: NodeId,
        (matched, inactive, own): Found,
        up: &Up,
        old: Option<&NodeStyle>,
    ) -> NodeStyle {
        let none = Overlay::default();
        let base = match self.like_another(doc, id, (&matched, &own), up) {
            Some(s) => {
                if crate::checks_quick() {
                    let whole = self.compute(doc, id, (&matched, &own), up, &none);
                    let mut one = (s.computed.clone(), s.sources.clone(), &s.custom);
                    let like = Arc::make_mut(&mut one.0);
                    (like.web_font, like.normal_line) =
                        (whole.computed.web_font, whole.computed.normal_line);
                    assert_eq!(one, (whole.computed, whole.sources, &whole.custom));
                }
                s
            }
            None => self.compute(doc, id, (&matched, &own), up, &none),
        };
        let cs = &base.computed;
        if self.live {
            motion::follow(self, doc, id, cs, old, up);
        }
        let over = motion::overlay(doc, id, &base, self.root_font_size, up);
        let mut made = base;
        if !over.is_empty() {
            let base = made.computed;
            made = self.compute(doc, id, (&matched, &own), up, &over);
            made.base = Some(base);
        }
        made.matched = self.shelf.list(matched);
        made.inactive = self.shelf.list(inactive);
        made.own = own;
        made
    }

    /// Elements beside each other that the same declarations are for have the
    /// same style, but for what each brings along itself.
    fn like_another(
        &mut self,
        doc: &Document,
        id: NodeId,
        (matched, own): (&[Matched], &[Stylesheet]),
        up: &Up,
    ) -> Option<NodeStyle> {
        let parent = doc.flat_parent(id)?;
        if !own.is_empty()
            || doc.is_generated(id)
            || doc.top_place(id).is_some()
            || matches!(doc.tag(id), Some("html" | "body"))
            || doc.document_element() == Some(id)
        {
            return None;
        }
        let others = self.alike.entry(parent).or_default();
        let same = |s: &&NodeStyle| s.base.is_none() && *s.matched == *matched;
        let Some(s) = others.iter().filter_map(|n| up(*n)).find(same) else {
            if others.len() < MOST_KINDS {
                others.push(id);
            }
            return None;
        };
        Some(NodeStyle {
            custom: s.custom.clone(),
            computed: s.computed.clone(),
            matched: Arc::default(),
            sources: s.sources.clone(),
            notes: s.notes.clone(),
            inactive: Arc::default(),
            base: None,
            own: OwnSheets::default(),
        })
    }

    /// The values that `matched` declarations and `over` make together.
    /// `matched` and `inactive` of the result are empty.
    fn compute(
        &mut self,
        doc: &Document,
        id: NodeId,
        (matched, own_sheets): (&[Matched], &[Stylesheet]),
        up: &Up,
        over: &Overlay,
    ) -> NodeStyle {
        let parent = doc.flat_parent(id);
        let parent_style = parent.and_then(up);
        let parent_computed = parent_style.map_or(&self.initial, |p| &*p.computed);
        let ready = self.ready.clone();
        let styles_view = StylesView {
            page: &ready.sheets,
            own: own_sheets,
        };
        let mut cq = None;
        // Custom properties: the parent's, then this element's own in
        // cascade order (later wins). Shared with the parent when the
        // element declares none.
        let parent_custom: vars::CustomProps =
            parent_style.map(|p| p.custom.clone()).unwrap_or_default();
        let mut own: Vec<usize> = (0..matched.len())
            .filter(|&i| styles_view.decl(&matched[i]).property.starts_with("--"))
            .collect();
        let custom: vars::CustomProps = if own.is_empty() {
            parent_custom
        } else {
            own.sort_by(|&a, &b| {
                styles_view
                    .key(&matched[a])
                    .cmp(&styles_view.key(&matched[b]))
            });
            // Elements of one kind beside each other have the same.
            let page = ready.sheets.len();
            let kind = own.iter().map(|&i| &matched[i]);
            let kind: Vec<_> = kind.map(|m| (m.sheet, m.rule, m.decl)).collect();
            let shared = kind.iter().all(|k| k.0 < page);
            let kind = (Arc::as_ptr(&parent_custom) as usize, kind);
            match self.custom.get(&kind) {
                Some((_, made)) if shared => made.clone(),
                _ => {
                    let declared: Vec<(&str, &str)> = (own.iter())
                        .map(|&i| styles_view.decl(&matched[i]))
                        .map(|d| (d.property.as_str(), d.value.as_str()))
                        .collect();
                    let made = vars::resolve_custom(&parent_custom, &declared);
                    if shared {
                        self.custom.insert(kind, (parent_custom, made.clone()));
                    }
                    made
                }
            }
        };
        let custom = if over.keys().any(|k| k.starts_with("--")) {
            let moved = over.iter().filter(|(k, _)| k.starts_with("--"));
            custom.with(moved.map(|(k, (v, _))| (k.clone(), v.clone())))
        } else {
            custom
        };
        let mut cs = self.initial.clone();
        let mut sources: Vec<(Property, Source)> = Vec::with_capacity(Property::ALL.len());
        let mut notes = Vec::new();

        // Declarations by the property they set (a shorthand using var()
        // counts for each of its longhands), for each the one first that
        // wins.
        let mut by_prop: Vec<(Property, usize)> = Vec::with_capacity(matched.len());
        let rtl = self.is_rtl(matched, &styles_view, &custom, parent_computed);
        for (i, m) in matched.iter().enumerate() {
            let d = styles_view.decl(m);
            if d.property.starts_with("--") {
                continue;
            }
            // `margin-inline-start` was read as the left one.
            if rtl {
                if let Some(p) = other_side(d) {
                    by_prop.push((p, i));
                    continue;
                }
            }
            if vars::has_var(&d.value) {
                if let Some(longs) = shorthand_longhands(&d.property) {
                    let longs = longs.iter().filter_map(|l| Property::from_name(l));
                    by_prop.extend(longs.map(|p| (p, i)));
                    continue;
                }
            }
            if let Some(p) = Property::from_name(&d.property) {
                by_prop.push((p, i));
            }
        }
        by_prop.sort_by(|(p, a), (q, b)| {
            let key = |i: usize| styles_view.key(&matched[i]);
            (*p as usize)
                .cmp(&(*q as usize))
                .then_with(|| key(*b).cmp(&key(*a)))
        });
        let set = |p: Property| {
            let from = by_prop.partition_point(|x| (x.0 as usize) < p as usize);
            let own = by_prop[from..].iter();
            own.take_while(move |x| x.0 == p).map(|x| x.1)
        };
        // Those hardly anybody sets only where somebody does.
        let rare = visual::RARE
            .iter()
            .filter(|p| set(**p).next().is_some() || over.contains_key(p.name()));
        let rare: Vec<Property> = rare.copied().collect();
        for prop in COMPUTE_ORDER.iter().copied().chain(rare) {
            let mut source = None;
            let mut cands: Vec<usize> = set(prop).collect();
            let animated = over.get(prop.name()).filter(|(_, first)| {
                let top = cands.first().map(|c| styles_view.decl(&matched[*c]));
                *first || !top.is_some_and(|d| d.important)
            });
            if let Some((v, _)) = animated {
                let mut scratch = cs.clone();
                let ctx = Ctx {
                    parent: parent_computed,
                    root_font_size: self.root_font_size,
                };
                if apply_value(prop, v, &mut scratch, &ctx, &mut notes) {
                    cs = scratch;
                    let by = cands
                        .first()
                        .map_or(Source::Initial, |c| Source::Declared(*c));
                    source = Some(by);
                    cands.clear();
                }
            }
            for ci in cands {
                let d = styles_view.decl(&matched[ci]);
                // var(): substitute, then take this property's part of a
                // shorthand. A missing variable makes the declaration
                // invalid at computed-value time: the property is unset.
                let value: std::borrow::Cow<str> = if vars::has_var(&d.value) {
                    let sub = vars::substitute(&d.value, &custom);
                    let part = sub.and_then(|v| {
                        if d.property == prop.name() || (rtl && other_side(d) == Some(prop)) {
                            Some(v)
                        } else {
                            crate::css::expand_shorthand(Declaration {
                                property: d.property.clone(),
                                value: v,
                                important: d.important,
                                line: d.line,
                                shorthand: None,
                            })
                            .into_iter()
                            .find(|l| l.property == prop.name())
                            .map(|l| l.value)
                        }
                    });
                    match part {
                        Some(v) => v.into(),
                        None => {
                            notes.push(format!(
                                "{}: {} uses a custom property that isn't set, so {} is unset",
                                d.property,
                                d.value,
                                prop.name()
                            ));
                            break;
                        }
                    }
                } else {
                    d.value.as_str().into()
                };
                // Viewport units and math functions become lengths.
                let em = if prop == Property::FontSize {
                    parent_computed.font_size
                } else {
                    cs.font_size
                };
                let value = vars::resolve_units(
                    &value,
                    &vars::UnitCtx {
                        em,
                        rem: self.root_font_size,
                        vw: self.viewport.0,
                        vh: self.viewport.1,
                        cq: if vars::uses_containers(&value) {
                            self.asks_boxes = true;
                            *cq.get_or_insert_with(|| self.unit_box(doc, id, up))
                        } else {
                            self.viewport
                        },
                    },
                );
                let mut scratch = cs.clone();
                let ctx = Ctx {
                    parent: parent_computed,
                    root_font_size: self.root_font_size,
                };
                if apply_value(prop, &value, &mut scratch, &ctx, &mut notes) {
                    cs = scratch;
                    source = Some(Source::Declared(ci));
                    break;
                }
            }
            let source = match source {
                Some(s) => s,
                None if prop.inherited() && parent_style.is_some() => {
                    let p = parent_style.unwrap();
                    copy_property(prop, &mut cs, &p.computed);
                    match p.source(prop) {
                        Source::Declared(_) => Source::Inherited {
                            from: parent.unwrap(),
                        },
                        Source::Inherited { from } => Source::Inherited { from },
                        Source::Initial => Source::Initial,
                    }
                }
                None => {
                    set_initial_from(prop, &mut cs, &self.initial);
                    Source::Initial
                }
            };
            sources.push((prop, source));
        }
        // Those about text come from around it where nobody says otherwise.
        if parent_computed.drawn.is_some() {
            for prop in visual::RARE.iter().filter(|p| p.inherited()) {
                if parent_computed.drawn_text(*prop).is_some()
                    && !sources.iter().any(|(p, _)| p == prop)
                {
                    copy_property(*prop, &mut cs, parent_computed);
                }
            }
        }
        // A box that scrolls or hides on one axis can't let its content out
        // on the other. What the page itself says is for the window.
        if !matches!(doc.tag(id), Some("html" | "body")) {
            let held = |o| matches!(o, Overflow::Hidden | Overflow::Scroll);
            let beside = |o| match o {
                Overflow::Visible => Overflow::Scroll,
                Overflow::Clip => Overflow::Hidden,
                o => o,
            };
            if held(cs.overflow_x) {
                cs.overflow_y = beside(cs.overflow_y);
            } else if held(cs.overflow_y) {
                cs.overflow_x = beside(cs.overflow_x);
            }
        }
        // A picture's URL resolves against the sheet it came from.
        for (prop, image) in [
            (Property::BackgroundImage, &mut cs.background_image),
            (Property::MaskImage, &mut cs.mask_image),
        ] {
            let Some(bg) = image.as_mut() else { continue };
            let src = sources.iter().find(|(p, _)| *p == prop).map(|(_, s)| *s);
            if let Some(Source::Declared(ci)) = src {
                bg.base = styles_view.sheet(&matched[ci]).url.clone();
            }
        }
        if cs.drawn.is_some() {
            let em = visual::Em {
                own: cs.font_size,
                root: self.root_font_size,
            };
            let text = |p| cs.drawn_text(p).map(str::to_string);
            cs.visual = visual::Visual::read(&text, em).map(Arc::new);
        }
        if cs.text_decoration.any() {
            let em = visual::Em {
                own: cs.font_size,
                root: self.root_font_size,
            };
            let mut d = cs.text_decoration;
            let text = |p| cs.drawn_text(p).map(str::to_string);
            visual::decoration_looks(&mut d, &text, em, cs.color);
            cs.text_decoration = d;
        }
        if cs.old_flex && cs.display == Display::Flex {
            let down = cs.drawn_text(Property::WebkitBoxOrient) == Some("vertical");
            if down && cs.visual.as_ref().is_some_and(|v| v.clamp.is_some()) {
                // So many lines of it show (CSS Overflow 4, 5.4).
                cs.display = Display::Block;
                cs.flow_root = true;
            } else if down {
                cs.flex_direction = FlexDirection::Column;
            } else {
                cs.flex_direction = FlexDirection::Row;
            }
        }
        // Border widths with no visible style compute to 0.
        for (i, side) in ["top", "right", "bottom", "left"].iter().enumerate() {
            // Carved and raised borders are grey unless they say otherwise.
            use BorderStyle::{Groove, Inset, Outset, Ridge};
            if matches!(cs.border_style[i], Groove | Inset | Outset | Ridge) {
                let color = [
                    Property::BorderTopColor,
                    Property::BorderRightColor,
                    Property::BorderBottomColor,
                    Property::BorderLeftColor,
                ][i];
                let source = sources.iter().find(|(p, _)| *p == color);
                if matches!(source, None | Some((_, Source::Initial))) {
                    cs.border_color[i] = Color::rgb(0xee, 0xee, 0xee);
                }
            }
            if !cs.border_style[i].is_visible() {
                let wprop = [
                    Property::BorderTopWidth,
                    Property::BorderRightWidth,
                    Property::BorderBottomWidth,
                    Property::BorderLeftWidth,
                ][i];
                let declared = sources
                    .iter()
                    .any(|(p, s)| *p == wprop && matches!(s, Source::Declared(_)));
                if declared && cs.border_width[i] > 0.0 {
                    notes.push(format!(
                        "border-{side}-width is used as 0px because border-{side}-style is none"
                    ));
                }
                cs.border_width[i] = 0.0;
            }
        }
        if cs.border_box && cs.width != Size::Auto && cs.display != Display::Table {
            let inner = cs.sizes(0.0).width;
            if inner != cs.sizes(100.0).width {
                // How much depends on how wide the containing block is.
                notes.push(format!(
                    "box-sizing: border-box: width {} includes padding and border",
                    fmt_size(&cs.width, "auto")
                ));
            } else if inner != cs.width {
                notes.push(format!(
                    "box-sizing: border-box: width {} includes padding and border, so the content box is {}",
                    fmt_size(&cs.width, "auto"),
                    fmt_size(&inner, "auto")
                ));
            }
        }
        let boxed = parent_style.map(|p| p.computed.display);
        cs.stacks = cs.z_index.is_some()
            && !cs.is_positioned()
            && matches!(boxed, Some(self::Display::Flex | self::Display::Grid));
        let at = doc.top_place(id);
        cs.top_layer = at.map_or(0, |i| (i + 1).min(usize::from(u16::MAX)) as u16);
        cs.fixed_level = if cs.top_layer > 0 {
            Some(i32::MAX - i32::from(u16::MAX) + i32::from(cs.top_layer))
        } else {
            let own = (cs.position == self::Position::Fixed).then(|| cs.z_index.unwrap_or(0));
            parent_computed.fixed_level.or(own)
        };
        // ::before / ::after: no box without content; otherwise its text.
        if doc.is_generated(id) && doc.generated_pseudo(id) != Some("backdrop") {
            match &cs.content {
                None => cs.display = Display::None,
                Some(parts) => {
                    let host = doc.parent_element(id).and_then(|h| doc.element(h));
                    let mut text = String::new();
                    for part in parts {
                        match part {
                            effects::ContentPart::Text(t) => text.push_str(t),
                            effects::ContentPart::Attr(a) => {
                                text.push_str(host.and_then(|h| h.attr(a)).unwrap_or(""))
                            }
                            effects::ContentPart::OpenQuote => text.push('\u{201C}'),
                            effects::ContentPart::CloseQuote => text.push('\u{201D}'),
                            effects::ContentPart::Unsupported(f) => {
                                notes.push(format!("content: {f} is not generated by CoGgg yet"))
                            }
                        }
                    }
                    cs.generated_text = text;
                }
            }
        }
        if cs.display != Display::None {
            if let Some(why) = cs.visually_hidden() {
                notes.push(format!(
                    "Not rendered: visually hidden ({why}), the pattern for screen-reader-only text. CoGgg has no out-of-flow positioning, so it leaves this element out rather than showing it inside the page"
                ));
                cs.hidden = true;
            }
        }
        if doc.document_element() == Some(id) {
            self.root_font_size = cs.font_size;
        }
        NodeStyle {
            custom,
            computed: self.shelf.share(cs, parent_computed, matched),
            matched: Arc::default(),
            sources: Sources::new(&sources),
            notes,
            inactive: Arc::default(),
            base: None,
            own: OwnSheets::default(),
        }
    }
}

/// The rules that make elements for `::before` and `::after` (CoGgg 2.0).
///
/// An element gets a generated child when a rule that targets its
/// `::before`/`::after` declares `content` (other than `none`/`normal`).
/// Interaction state is ignored here (a `:hover::after` box exists all the
/// time and has no content until hovered), so nodes never need removing;
/// one whose content computes to `none` is not rendered. Rules without
/// `content` (like `*::before { box-sizing: border-box }`) create nothing,
/// which keeps the document small.
#[derive(Debug, Default)]
pub(crate) struct Pseudos {
    /// The rules these were made from.
    of: Vec<(Option<NodeId>, Arc<Vec<crate::css::Rule>>)>,
    trees: std::collections::HashMap<Option<NodeId>, Vec<Made>>,
    /// What is about hosts, slots and parts can be for any element.
    outward: Vec<(Option<NodeId>, Made)>,
}

/// The rules of one text that make elements.
type Made = Arc<Vec<(crate::css::selector::Selector, &'static str)>>;

impl Pseudos {
    pub fn new(author_sheets: &[Stylesheet], known: Option<&Arc<Pseudos>>) -> Arc<Pseudos> {
        let all = || {
            let sheets = author_sheets.iter();
            sheets.flat_map(|s| s.with_imports(None).into_iter().map(|i| (s.scope, i)))
        };
        if let Some(k) = known {
            let mut old = k.of.iter();
            let same = all().all(|(scope, s)| {
                old.next()
                    .is_some_and(|(o, r)| *o == scope && Arc::ptr_eq(r, &s.rules))
            });
            if same && old.next().is_none() {
                return k.clone();
            }
        }
        let mut out = Pseudos::default();
        let mut known: HashMap<*const Vec<crate::css::Rule>, Made> = Default::default();
        for (scope, sheet) in all() {
            out.of.push((scope, sheet.rules.clone()));
            // Many copies of a component have the same rules.
            let key = Arc::as_ptr(&sheet.rules);
            let made = known.entry(key).or_insert_with(|| made_by(sheet)).clone();
            if made.is_empty() {
                continue;
            }
            if made.iter().any(|(s, _)| s.reaches_out()) {
                out.outward.push((scope, made.clone()));
            }
            out.trees.entry(scope).or_default().push(made);
        }
        Arc::new(out)
    }

    /// Make what is missing for these elements.
    pub fn generate(&self, doc: &mut Document, elements: Vec<NodeId>) {
        const SKIP: &[&str] = &[
            "img", "textarea", "select", "option", "optgroup", "br", "iframe", "video", "audio",
            "canvas", "svg", "object", "embed", "head", "title", "style", "script", "meta", "link",
            "base", "template", "noscript", "html",
        ];
        if self.trees.is_empty() {
            return;
        }
        let mut todo: Vec<(NodeId, &'static str)> = Vec::new();
        for n in elements {
            // Boxes to tick can be drawn by the page.
            let field = || {
                let kind = crate::forms::control_type(doc, n);
                !matches!(
                    kind,
                    Some(crate::forms::ControlType::Checkbox | crate::forms::ControlType::Radio)
                )
            };
            let fits = doc.element(n).is_some_and(|e| {
                !SKIP.contains(&e.tag.as_str())
                    && !e.tag.starts_with("::")
                    && !(e.tag == "input" && field())
            });
            if !fits {
                continue;
            }
            let opens = doc.top_place(n).is_some();
            let own = doc.scope_of(n);
            for which in ["before", "after", "backdrop"] {
                if which == "backdrop" && !opens || doc.pseudo(n, which).is_some() {
                    continue;
                }
                let own_rules = self.trees.get(&own).into_iter().flatten();
                let made = own_rules
                    .flat_map(|m| m.iter())
                    .any(|(sel, w)| *w == which && sel.matches_in(doc, n, own))
                    || self.outward.iter().any(|(scope, m)| {
                        m.iter().any(|(sel, w)| {
                            *w == which && sel.reaches_out() && sel.matches_in(doc, n, *scope)
                        })
                    });
                if made {
                    todo.push((n, which));
                }
            }
        }
        for (n, which) in todo {
            doc.ensure_pseudo(n, which);
        }
    }
}

fn made_by(sheet: &Stylesheet) -> Made {
    use crate::css::selector::{PseudoClass, Selector};
    fn relax(sel: &Selector) -> Selector {
        let mut s = sel.clone();
        for c in &mut s.compounds {
            c.pseudos.retain(|p| {
                !matches!(
                    p,
                    PseudoClass::Hover
                        | PseudoClass::Active
                        | PseudoClass::Focus
                        | PseudoClass::FocusVisible
                        | PseudoClass::FocusWithin
                        | PseudoClass::Target
                )
            });
        }
        s
    }
    let mut made = Vec::new();
    for rule in sheet.rules.iter() {
        let has_content = rule.declarations.iter().any(|d| {
            d.property == "content" && {
                let v = d.value.trim().to_ascii_lowercase();
                v != "none" && v != "normal"
            }
        });
        for sel in &rule.selectors {
            let which = match sel.pseudo_element() {
                Some("before") if has_content => "before",
                Some("after") if has_content => "after",
                Some("backdrop") => "backdrop",
                _ => continue,
            };
            let mut sel = relax(sel);
            if let Some(last) = sel.compounds.last_mut() {
                last.pseudo_element = None;
            }
            made.push((sel, which));
        }
    }
    Arc::new(made)
}

/// Create the elements for `::before` and `::after`, all of them.
pub fn generate_pseudo_elements(doc: &mut Document, author_sheets: &[Stylesheet]) {
    let all = doc.flat_descendants(doc.root());
    Pseudos::new(author_sheets, None).generate(doc, all);
}

/// A rule by its style sheet's place among those of its tree.
type Place = (usize, usize);

/// Rules bucketed by the rightmost compound of each of their selectors (its
/// ID, else a class, else its tag), so an element is only tested against
/// rules that could match it.
#[derive(Debug, Default)]
struct Buckets {
    by_id: std::collections::HashMap<String, Vec<Place>>,
    by_class: std::collections::HashMap<String, Vec<Place>>,
    by_tag: std::collections::HashMap<String, Vec<Place>>,
    universal: Vec<Place>,
    /// Those about hosts, what is in slots and parts of components, which
    /// are in other trees.
    outward: Vec<Place>,
}

/// The rules of one tree: the page's own, or a shadow tree's.
#[derive(Clone, Debug, Default)]
struct Tree {
    buckets: Arc<Buckets>,
    /// The place of each of its style sheets among all.
    sheets: Vec<usize>,
}

#[derive(Debug)]
struct RuleIndex {
    /// The browser's own rules, for all trees.
    everywhere: Tree,
    trees: std::collections::HashMap<Option<NodeId>, Tree>,
}

impl Buckets {
    fn build(sheets: &[&Stylesheet]) -> Buckets {
        let mut ix = Buckets::default();
        for (si, sheet) in sheets.iter().enumerate() {
            for (ri, rule) in sheet.rules.iter().enumerate() {
                for sel in &rule.selectors {
                    let Some(last) = sel.compounds.last() else {
                        continue;
                    };
                    let list = if sel.reaches_out() {
                        &mut ix.outward
                    } else if let Some(id) = &last.id {
                        ix.by_id.entry(id.clone()).or_default()
                    } else if let Some(c) = last.classes.first() {
                        ix.by_class.entry(c.clone()).or_default()
                    } else if let Some(t) = &last.tag {
                        ix.by_tag.entry(t.clone()).or_default()
                    } else {
                        &mut ix.universal
                    };
                    if list.last() != Some(&(si, ri)) {
                        list.push((si, ri));
                    }
                }
            }
        }
        ix
    }
}

impl Tree {
    fn candidates(&self, el: &crate::dom::ElementData, out: &mut Vec<Place>) {
        let b = &*self.buckets;
        let mut add = |v: &Vec<Place>| {
            out.extend(v.iter().map(|(s, r)| (self.sheets[*s], *r)));
        };
        add(&b.universal);
        b.by_tag.get(&el.tag).into_iter().for_each(&mut add);
        let id = el.id().and_then(|id| b.by_id.get(id));
        id.into_iter().for_each(&mut add);
        for c in el.classes() {
            b.by_class.get(c).into_iter().for_each(&mut add);
        }
    }

    fn outward(&self, out: &mut Vec<Place>) {
        let all = self.buckets.outward.iter();
        out.extend(all.map(|(s, r)| (self.sheets[*s], *r)));
    }
}

impl RuleIndex {
    fn build(sheets: &[Stylesheet]) -> RuleIndex {
        let mut of: std::collections::HashMap<Option<NodeId>, Vec<usize>> = Default::default();
        let mut ua = Vec::new();
        for (i, s) in sheets.iter().enumerate() {
            match s.origin {
                Origin::UserAgent => ua.push(i),
                _ => of.entry(s.scope).or_default().push(i),
            }
        }
        // Copies of a component have the same rules, looked through once.
        let mut known: std::collections::HashMap<Vec<usize>, Arc<Buckets>> = Default::default();
        let mut tree = |list: Vec<usize>| {
            let key = list.iter().map(|i| Arc::as_ptr(&sheets[*i].rules) as usize);
            let buckets = known.entry(key.collect()).or_insert_with(|| {
                let all: Vec<&Stylesheet> = list.iter().map(|i| &sheets[*i]).collect();
                Arc::new(Buckets::build(&all))
            });
            Tree {
                buckets: buckets.clone(),
                sheets: list,
            }
        };
        RuleIndex {
            everywhere: tree(ua),
            trees: of.into_iter().map(|(k, l)| (k, tree(l))).collect(),
        }
    }

    /// Rules that may match `el`, each once, in cascade source order.
    fn candidates(&self, doc: &Document, node: NodeId, el: &crate::dom::ElementData) -> Vec<Place> {
        let mut out = Vec::new();
        self.everywhere.candidates(el, &mut out);
        let own = doc.scope_of(node);
        if let Some(t) = self.trees.get(&own) {
            t.candidates(el, &mut out);
            t.outward(&mut out);
        }
        if doc.has_shadows() {
            // As the host of a tree, in the slots of others, and as a part.
            let inside = doc.shadow_root(node).map(Some);
            let mut slots = Vec::new();
            let mut slot = doc.slot_of(node);
            while let Some(s) = slot {
                slots.push(doc.scope_of(s));
                slot = doc.slot_of(s);
            }
            let mut around = Vec::new();
            if el.attr("part").is_some() {
                let mut at = own;
                while let Some(r) = at {
                    at = doc.host_of(r).and_then(|h| doc.scope_of(h));
                    around.push(at);
                }
            }
            for scope in inside.into_iter().chain(slots).chain(around) {
                if let Some(t) = self.trees.get(&scope) {
                    t.outward(&mut out);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// A length, percentage or word for a width or height, but `auto`.
fn read_size(v: &str, fs: f32, root: f32) -> Option<Size> {
    if let Some(k) = SizeKey::read(v) {
        return Some(Size::Key(k));
    }
    let inner = v.strip_prefix("fit-content(");
    let part = inner.and_then(|i| i.strip_suffix(')'));
    let s = resolve_len(parse_length(part.unwrap_or(v).trim())?, fs, root);
    if matches!(s, Size::Px(p) | Size::Percent(p) if p < 0.0) {
        return None;
    }
    Some(match part {
        Some(_) => Size::FitIn(Arc::new(s)),
        None => s,
    })
}

/// The longhands a shorthand sets (`margin` → `margin-top`, …), or `None`
/// when `name` is not a shorthand.
/// The longhands that a shorthand sets; `None` for what isn't one.
pub fn longhands(name: &str) -> Option<Vec<String>> {
    shorthand_longhands(name)
}

fn shorthand_longhands(name: &str) -> Option<Vec<String>> {
    use std::cell::RefCell;
    use std::collections::HashMap;
    thread_local! {
        static LONGS: RefCell<HashMap<String, Vec<String>>> = RefCell::new(HashMap::new());
    }
    if name.starts_with("--") {
        return None;
    }
    let list = LONGS.with(|c| {
        let mut c = c.borrow_mut();
        // Pages can ask about any number of names.
        if c.len() > 2000 {
            c.clear();
        }
        c.entry(name.to_string())
            .or_insert_with(|| {
                crate::css::expand_shorthand(Declaration {
                    property: name.to_string(),
                    value: "initial".into(),
                    important: false,
                    line: 0,
                    shorthand: None,
                })
                .into_iter()
                .map(|d| d.property)
                .filter(|p| p != name)
                .collect()
            })
            .clone()
    });
    (!list.is_empty()).then_some(list)
}

/// Whether `shorthand` sets `longhand` (`margin` sets `margin-top`).
fn shorthand_covers(shorthand: &str, longhand: &str) -> bool {
    shorthand != longhand
        && shorthand_longhands(shorthand).is_some_and(|l| l.iter().any(|p| p == longhand))
}

/// The property that a flow-relative one is in text from right to left; it
/// was read as if from left to right.
fn other_side(d: &Declaration) -> Option<Property> {
    let written = d.shorthand.as_deref()?;
    let flows = written.contains("inline")
        || written.starts_with("border-start")
        || written.starts_with("border-end");
    if !flows {
        return None;
    }
    let p = &d.property;
    let other = if p.contains("left") {
        p.replace("left", "right")
    } else if p.contains("right") {
        p.replace("right", "left")
    } else {
        return None;
    };
    Property::from_name(&other)
}

#[derive(Clone, Copy)]
struct StylesView<'a> {
    page: &'a [Stylesheet],
    own: &'a [Stylesheet],
}

impl<'a> StylesView<'a> {
    fn sheet(&self, m: &Matched) -> &'a Stylesheet {
        match m.sheet.checked_sub(self.page.len()) {
            None => &self.page[m.sheet],
            Some(i) => &self.own[i],
        }
    }
    fn decl(&self, m: &Matched) -> &'a Declaration {
        &self.sheet(m).rules[m.rule].declarations[m.decl]
    }
    fn key(&self, m: &Matched) -> CascadeKey {
        cascade_key(self.sheet(m), m)
    }
}

/// font-size first (other lengths depend on it), then color (currentcolor
/// depends on it), then everything else.
const COMPUTE_ORDER: &[Property] = &[
    Property::FontSize,
    Property::Color,
    Property::Display,
    Property::BackgroundColor,
    Property::FontWeight,
    Property::FontFamily,
    Property::LineHeight,
    Property::TextAlign,
    Property::TextDecoration,
    Property::WhiteSpaceCollapse,
    Property::TextWrapMode,
    Property::Direction,
    Property::UnicodeBidi,
    Property::WordBreak,
    Property::OverflowWrap,
    Property::ListStyleType,
    Property::ListStylePosition,
    Property::Width,
    Property::MaxWidth,
    Property::Height,
    Property::MarginTop,
    Property::MarginRight,
    Property::MarginBottom,
    Property::MarginLeft,
    Property::PaddingTop,
    Property::PaddingRight,
    Property::PaddingBottom,
    Property::PaddingLeft,
    Property::BorderTopStyle,
    Property::BorderRightStyle,
    Property::BorderBottomStyle,
    Property::BorderLeftStyle,
    Property::BorderTopWidth,
    Property::BorderRightWidth,
    Property::BorderBottomWidth,
    Property::BorderLeftWidth,
    Property::BorderTopColor,
    Property::BorderRightColor,
    Property::BorderBottomColor,
    Property::BorderLeftColor,
    Property::FlexDirection,
    Property::FlexGrow,
    Property::FlexBasis,
    Property::FlexShrink,
    Property::FlexWrap,
    Property::JustifyContent,
    Property::AlignItems,
    Property::AlignSelf,
    Property::AlignContent,
    Property::Order,
    Property::BoxSizing,
    Property::GridTemplateColumns,
    Property::GridTemplateRows,
    Property::GridTemplateAreas,
    Property::GridAutoColumns,
    Property::GridAutoRows,
    Property::GridAutoFlow,
    Property::GridRowStart,
    Property::GridColumnStart,
    Property::GridRowEnd,
    Property::GridColumnEnd,
    Property::JustifyItems,
    Property::JustifySelf,
    Property::AspectRatio,
    Property::ObjectFit,
    Property::ObjectPosition,
    Property::Fill,
    Property::Stroke,
    Property::StrokeWidth,
    Property::FillRule,
    Property::ClipRule,
    Property::StrokeLinecap,
    Property::StrokeLinejoin,
    Property::StrokeMiterlimit,
    Property::StrokeDasharray,
    Property::StrokeDashoffset,
    Property::FillOpacity,
    Property::StrokeOpacity,
    Property::StopColor,
    Property::StopOpacity,
    Property::TextAnchor,
    Property::DominantBaseline,
    Property::MinWidth,
    Property::MinHeight,
    Property::MaxHeight,
    Property::RowGap,
    Property::ColumnGap,
    Property::Position,
    Property::Left,
    Property::Top,
    Property::FontStyle,
    Property::BorderCollapse,
    Property::BorderSpacing,
    Property::CaptionSide,
    Property::VerticalAlign,
    Property::TableLayout,
    Property::Right,
    Property::Bottom,
    Property::ZIndex,
    Property::Float,
    Property::Clear,
    Property::OverflowX,
    Property::OverflowY,
    Property::BorderTopLeftRadius,
    Property::BorderTopRightRadius,
    Property::BorderBottomRightRadius,
    Property::BorderBottomLeftRadius,
    Property::BackgroundImage,
    Property::BackgroundRepeat,
    Property::BackgroundPosition,
    Property::BackgroundSize,
    Property::MaskImage,
    Property::MaskRepeat,
    Property::MaskPosition,
    Property::MaskSize,
    Property::Content,
    Property::TextShadow,
    Property::Orphans,
    Property::Widows,
    Property::BoxShadow,
    Property::Visibility,
    Property::TextTransform,
    Property::LetterSpacing,
    Property::WordSpacing,
    Property::TextIndent,
    Property::TextOverflow,
    Property::PointerEvents,
    Property::UserSelect,
    Property::Opacity,
];

struct Ctx<'a> {
    parent: &'a ComputedStyle,
    root_font_size: f32,
}

fn side_index(p: Property) -> usize {
    use Property::*;
    match p {
        MarginTop | PaddingTop | BorderTopWidth | BorderTopStyle | BorderTopColor => 0,
        MarginRight | PaddingRight | BorderRightWidth | BorderRightStyle | BorderRightColor => 1,
        MarginBottom | PaddingBottom | BorderBottomWidth | BorderBottomStyle
        | BorderBottomColor => 2,
        _ => 3,
    }
}

fn copy_property(p: Property, cs: &mut ComputedStyle, from: &ComputedStyle) {
    use Property::*;
    let i = side_index(p);
    match p {
        Display => {
            cs.display = from.display;
            cs.inline_level = from.inline_level;
            cs.flow_root = from.flow_root;
            cs.old_flex = from.old_flex;
        }
        Color => cs.color = from.color,
        BackgroundColor => cs.background_color = from.background_color,
        FontSize => cs.font_size = from.font_size,
        FontWeight => cs.font_weight = from.font_weight,
        FontFamily => {
            cs.font_family = from.font_family;
            cs.font_names = from.font_names.clone();
        }
        LineHeight => cs.line_height = from.line_height,
        TextAlign => cs.text_align = from.text_align,
        TextDecoration => cs.text_decoration = from.text_decoration,
        WhiteSpaceCollapse => cs.white_space.spaces = from.white_space.spaces,
        TextWrapMode => cs.white_space.wraps = from.white_space.wraps,
        Direction => cs.rtl = from.rtl,
        UnicodeBidi => cs.bidi = from.bidi,
        WordBreak => cs.cutting = from.cutting,
        OverflowWrap => cs.cuts_long = from.cuts_long,
        ListStyleType => cs.list_style_type = from.list_style_type,
        ListStylePosition => cs.list_style_inside = from.list_style_inside,
        Width => cs.width.clone_from(&from.width),
        MaxWidth => cs.max_width.clone_from(&from.max_width),
        Height => cs.height.clone_from(&from.height),
        MarginTop | MarginRight | MarginBottom | MarginLeft => {
            cs.margin[i].clone_from(&from.margin[i])
        }
        PaddingTop | PaddingRight | PaddingBottom | PaddingLeft => {
            cs.padding[i].clone_from(&from.padding[i])
        }
        BorderTopWidth | BorderRightWidth | BorderBottomWidth | BorderLeftWidth => {
            cs.border_width[i] = from.border_width[i]
        }
        BorderTopStyle | BorderRightStyle | BorderBottomStyle | BorderLeftStyle => {
            cs.border_style[i] = from.border_style[i]
        }
        BorderTopColor | BorderRightColor | BorderBottomColor | BorderLeftColor => {
            cs.border_color[i] = from.border_color[i]
        }
        FlexDirection => cs.flex_direction = from.flex_direction,
        FlexGrow => cs.flex_grow = from.flex_grow,
        FlexBasis => cs.flex_basis.clone_from(&from.flex_basis),
        FlexShrink => cs.flex_shrink = from.flex_shrink,
        FlexWrap => cs.flex_wrap = from.flex_wrap,
        JustifyContent | AlignContent | AlignItems | AlignSelf | JustifyItems | JustifySelf => {
            cs.safeties.set(p, from.safeties.of(p));
            match p {
                JustifyContent => cs.justify_content = from.justify_content,
                AlignContent => cs.align_content = from.align_content,
                AlignItems => cs.align_items = from.align_items,
                AlignSelf => cs.align_self = from.align_self,
                JustifyItems => cs.justify_items = from.justify_items,
                _ => cs.justify_self = from.justify_self,
            }
        }
        Order => cs.order = from.order,
        BoxSizing => cs.border_box = from.border_box,
        GridTemplateColumns | GridTemplateRows | GridTemplateAreas | GridAutoColumns
        | GridAutoRows | GridAutoFlow | GridRowStart | GridColumnStart | GridRowEnd
        | GridColumnEnd => {
            if std::sync::Arc::ptr_eq(&cs.grid, &from.grid) {
                return;
            }
            let g = std::sync::Arc::make_mut(&mut cs.grid);
            match p {
                GridTemplateColumns => g.template_columns.clone_from(&from.grid.template_columns),
                GridTemplateRows => g.template_rows.clone_from(&from.grid.template_rows),
                GridTemplateAreas => g.template_areas.clone_from(&from.grid.template_areas),
                GridAutoColumns => g.auto_columns.clone_from(&from.grid.auto_columns),
                GridAutoRows => g.auto_rows.clone_from(&from.grid.auto_rows),
                GridAutoFlow => {
                    g.flow_column = from.grid.flow_column;
                    g.dense = from.grid.dense;
                }
                _ => {
                    let i = grid_line_index(p);
                    g.lines[i].clone_from(&from.grid.lines[i]);
                }
            }
        }
        AspectRatio => cs.aspect_ratio = from.aspect_ratio,
        ObjectFit => cs.object_fit = from.object_fit,
        ObjectPosition => cs.object_position = from.object_position,
        Fill => cs.fill = from.fill,
        Stroke => cs.stroke = from.stroke,
        StrokeWidth => cs.stroke_width = from.stroke_width,
        FillRule
        | ClipRule
        | StrokeLinecap
        | StrokeLinejoin
        | StrokeMiterlimit
        | StrokeDasharray
        | StrokeDashoffset
        | FillOpacity
        | StrokeOpacity
        | StopColor
        | StopOpacity
        | TextAnchor
        | DominantBaseline
        | Transform
        | Translate
        | Rotate
        | Scale
        | TransformOrigin
        | Perspective
        | PerspectiveOrigin
        | BackfaceVisibility
        | TransformStyle
        | Appearance
        | Filter
        | BackdropFilter
        | ClipPath
        | MixBlendMode
        | Isolation
        | WillChange
        | ColumnCount
        | ColumnWidth
        | ColumnRuleWidth
        | ColumnRuleStyle
        | ColumnRuleColor
        | ColumnFill
        | ColumnSpan
        | BreakBefore
        | BreakAfter
        | BreakInside
        | ContainerType
        | ContainerName
        | TextAlignLast
        | TextJustify
        | TextWrapStyle
        | TabSize
        | LineBreak
        | Hyphens
        | HyphenateCharacter
        | LineClamp
        | WebkitBoxOrient
        | ScrollBehavior
        | ScrollMarginTop
        | ScrollMarginRight
        | ScrollMarginBottom
        | ScrollMarginLeft
        | ScrollPaddingTop
        | ScrollPaddingRight
        | ScrollPaddingBottom
        | ScrollPaddingLeft
        | self::Property::Contain
        | ContentVisibility
        | ContainIntrinsicWidth
        | ContainIntrinsicHeight
        | AnimationName
        | AnimationDuration
        | AnimationDelay
        | AnimationTimingFunction
        | AnimationIterationCount
        | AnimationDirection
        | AnimationFillMode
        | AnimationPlayState
        | AnimationComposition
        | TransitionProperty
        | TransitionDuration
        | TransitionDelay
        | TransitionTimingFunction
        | TransitionBehavior
        | OutlineWidth
        | OutlineStyle
        | OutlineColor
        | OutlineOffset
        | Cursor
        | TextDecorationStyle
        | TextDecorationColor
        | TextDecorationThickness
        | TextUnderlinePosition
        | TextUnderlineOffset => {
            let v = from.drawn_text(p).map(str::to_string);
            cs.set_drawn(p, v);
        }
        MinWidth => cs.min_width.clone_from(&from.min_width),
        MinHeight => cs.min_height.clone_from(&from.min_height),
        MaxHeight => cs.max_height.clone_from(&from.max_height),
        RowGap => {
            cs.row_gap.clone_from(&from.row_gap);
            cs.normal_row_gap = from.normal_row_gap;
        }
        ColumnGap => {
            cs.column_gap.clone_from(&from.column_gap);
            cs.normal_gap = from.normal_gap;
        }
        Orphans => cs.orphans = from.orphans,
        Widows => cs.widows = from.widows,
        Position => cs.position = from.position,
        Left => cs.left.clone_from(&from.left),
        Top => cs.top.clone_from(&from.top),
        FontStyle => cs.font_style = from.font_style,
        BorderCollapse => cs.border_collapse = from.border_collapse,
        BorderSpacing => cs.border_spacing = from.border_spacing,
        CaptionSide => cs.caption_bottom = from.caption_bottom,
        VerticalAlign => cs.vertical_align = from.vertical_align,
        TableLayout => cs.table_layout_fixed = from.table_layout_fixed,
        Right => cs.right.clone_from(&from.right),
        Bottom => cs.bottom.clone_from(&from.bottom),
        ZIndex => cs.z_index = from.z_index,
        Float => cs.float = from.float,
        Clear => cs.clear = from.clear,
        OverflowX => cs.overflow_x = from.overflow_x,
        OverflowY => cs.overflow_y = from.overflow_y,
        BorderTopLeftRadius => cs.border_radius[0].clone_from(&from.border_radius[0]),
        BorderTopRightRadius => cs.border_radius[1].clone_from(&from.border_radius[1]),
        BorderBottomRightRadius => cs.border_radius[2].clone_from(&from.border_radius[2]),
        BorderBottomLeftRadius => cs.border_radius[3].clone_from(&from.border_radius[3]),
        BackgroundImage => {
            cs.background_image = from.background_image.clone();
            cs.background_gradient = from.background_gradient.clone();
        }
        Content => cs.content = from.content.clone(),
        BoxShadow => cs.box_shadow = from.box_shadow.clone(),
        TextShadow => cs.text_shadow = from.text_shadow.clone(),
        Visibility => cs.invisible = from.invisible,
        TextTransform => cs.text_transform = from.text_transform,
        LetterSpacing => cs.letter_spacing = from.letter_spacing,
        WordSpacing => cs.word_spacing = from.word_spacing,
        TextIndent => {
            cs.text_indent.clone_from(&from.text_indent);
            cs.indents = from.indents;
        }
        TextOverflow => cs.ellipsis = from.ellipsis,
        PointerEvents => cs.untouchable = from.untouchable,
        UserSelect => cs.unmarkable = from.unmarkable,
        Opacity => cs.opacity = from.opacity,
        BackgroundRepeat => cs.background_repeat = from.background_repeat,
        BackgroundPosition => cs.background_position = from.background_position,
        BackgroundSize => cs.background_size.clone_from(&from.background_size),
        MaskImage => cs.mask_image = from.mask_image.clone(),
        MaskRepeat => cs.mask_repeat = from.mask_repeat,
        MaskPosition => cs.mask_position = from.mask_position,
        MaskSize => cs.mask_size.clone_from(&from.mask_size),
    }
}

fn set_initial(p: Property, cs: &mut ComputedStyle) {
    set_initial_from(p, cs, &ComputedStyle::initial());
}

fn set_initial_from(p: Property, cs: &mut ComputedStyle, initial: &ComputedStyle) {
    copy_property(p, cs, initial);
    // currentcolor
    if matches!(
        p,
        Property::BorderTopColor
            | Property::BorderRightColor
            | Property::BorderBottomColor
            | Property::BorderLeftColor
    ) {
        cs.border_color[side_index(p)] = cs.color;
    }
}

fn resolve_len(l: Length, font_size: f32, root: f32) -> Size {
    match l {
        Length::Px(v) => Size::Px(v),
        Length::Em(v) => Size::Px(v * font_size),
        Length::Rem(v) => Size::Px(v * root),
        Length::Percent(p) => Size::Percent(p),
        Length::Calc(p, n) => Size::Calc(p, n),
        Length::Math(m) => Size::Math(m),
    }
}

/// Parse `value` for `prop` and store the computed result in `cs`.
/// Returns false when the value is invalid for the property.
fn apply_value(
    prop: Property,
    value: &str,
    cs: &mut ComputedStyle,
    ctx: &Ctx,
    notes: &mut Vec<String>,
) -> bool {
    use Property::*;
    let mut v = value.trim().to_ascii_lowercase();
    // `currentcolor` inside something larger, such as a gradient's stop or
    // `color-mix()`.
    let filled;
    let mut value = value;
    if prop != Content && v != "currentcolor" && v.contains("currentcolor") {
        let c = if prop == Color {
            ctx.parent.color
        } else {
            cs.color
        };
        filled = v.replace(
            "currentcolor",
            &format!("#{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a),
        );
        v.clone_from(&filled);
        value = &filled;
    }
    match v.as_str() {
        "inherit" => {
            copy_property(prop, cs, ctx.parent);
            return true;
        }
        "initial" => {
            set_initial(prop, cs);
            return true;
        }
        "unset" => {
            if prop.inherited() {
                copy_property(prop, cs, ctx.parent);
            } else {
                set_initial(prop, cs);
            }
            return true;
        }
        _ => {}
    }
    let i = side_index(prop);
    let fs = cs.font_size;
    if visual::is_rare(prop) {
        let em = visual::Em {
            own: cs.font_size,
            root: ctx.root_font_size,
        };
        let Some(t) = visual::canonical(prop, &v, value.trim(), em) else {
            return false;
        };
        let usual = t == prop.initial_text();
        cs.set_drawn(prop, (!usual).then_some(t));
        return true;
    }
    match prop {
        Display => {
            cs.flow_root = v.trim().eq_ignore_ascii_case("flow-root");
            cs.old_flex = matches!(v.as_str(), "-webkit-box" | "-webkit-inline-box");
            cs.inline_level = matches!(
                v.as_str(),
                "-webkit-inline-box"
                    | "inline-block"
                    | "inline-flex"
                    | "inline-table"
                    | "inline-grid"
            );
            cs.display = match v.as_str() {
                "block" => self::Display::Block,
                "inline" => self::Display::Inline,
                "list-item" => self::Display::ListItem,
                "none" => self::Display::None,
                "flex" => self::Display::Flex,
                "inline-flex" | "-webkit-box" | "-webkit-inline-box" => self::Display::Flex,
                "table" => self::Display::Table,
                "inline-table" => self::Display::Table,
                "table-row-group" => self::Display::TableRowGroup,
                "table-header-group" => self::Display::TableHeaderGroup,
                "table-footer-group" => self::Display::TableFooterGroup,
                "table-row" => self::Display::TableRow,
                "table-cell" => self::Display::TableCell,
                "table-caption" => self::Display::TableCaption,
                "table-column" => self::Display::TableColumn,
                "table-column-group" => self::Display::TableColumnGroup,
                "inline-block" => self::Display::Block,
                "inline-grid" | "grid" => self::Display::Grid,
                "flow-root" => self::Display::Block,
                "contents" => self::Display::Contents,
                "run-in" => {
                    notes.push(format!("display: {v} is not supported; laid out as block"));
                    self::Display::Block
                }
                _ => return false,
            };
        }
        Color => {
            if v == "currentcolor" {
                cs.color = ctx.parent.color;
            } else {
                match parse_color(&v) {
                    Some(c) => cs.color = c,
                    None => return false,
                }
            }
        }
        BackgroundColor => {
            if v == "currentcolor" {
                cs.background_color = cs.color;
            } else {
                match parse_color(&v) {
                    Some(c) => cs.background_color = c,
                    None => return false,
                }
            }
        }
        FontSize => {
            let pfs = ctx.parent.font_size;
            let px = match v.as_str() {
                "xx-small" => 9.0,
                "x-small" => 10.0,
                "small" => 13.0,
                "medium" => 16.0,
                "large" => 18.0,
                "x-large" => 24.0,
                "xx-large" => 32.0,
                "xxx-large" => 48.0,
                "smaller" => pfs / 1.2,
                "larger" => pfs * 1.2,
                _ => match parse_length(&v) {
                    Some(Length::Px(p)) => p,
                    Some(Length::Em(e)) => e * pfs,
                    Some(Length::Rem(r)) => r * ctx.root_font_size,
                    Some(Length::Percent(p)) => p / 100.0 * pfs,
                    Some(l) => {
                        let size = resolve_len(l, pfs, ctx.root_font_size).resolve_size(pfs);
                        size.unwrap_or(pfs)
                    }
                    None => return false,
                },
            };
            if px < 0.0 {
                return false;
            }
            cs.font_size = px;
        }
        FontWeight => {
            cs.font_weight = match v.as_str() {
                "normal" => 400,
                "bold" => 700,
                "bolder" => {
                    if ctx.parent.font_weight >= 600 {
                        900
                    } else {
                        700
                    }
                }
                "lighter" => {
                    if ctx.parent.font_weight >= 600 {
                        400
                    } else {
                        100
                    }
                }
                _ => match v.parse::<f32>() {
                    Ok(n) if (1.0..=1000.0).contains(&n) => n as u16,
                    _ => return false,
                },
            };
        }
        FontFamily => {
            let mut fam = None;
            let mut names = Vec::new();
            // The first family CoGgg can classify wins. A named font it
            // doesn't know ("Source Sans 3", "Helvetica") is skipped, so a
            // list like `"Source Code Pro", monospace` still ends up mono.
            for f in v.split(',') {
                let f = f
                    .trim()
                    .trim_matches(|c| c == '"' || c == '\'')
                    .replace('\\', "")
                    .to_ascii_lowercase();
                names.push(f.clone());
                let f = f.as_str();
                let guess = match f {
                    "monospace" => Some(self::FontFamily::Monospace),
                    "serif" => Some(self::FontFamily::Serif),
                    "sans-serif" | "system-ui" | "ui-sans-serif" | "-apple-system" => {
                        Some(self::FontFamily::SansSerif)
                    }
                    _ if f.contains("mono")
                        || f.contains("courier")
                        || f.contains("consol")
                        || f.contains("menlo") =>
                    {
                        Some(self::FontFamily::Monospace)
                    }
                    _ if f.contains("times")
                        || f.contains("georgia")
                        || f.contains("cambria")
                        || f.contains("garamond")
                        || f.contains("palatino")
                        || f.contains("baskerville")
                        || f.contains("serif") && !f.contains("sans") =>
                    {
                        Some(self::FontFamily::Serif)
                    }
                    _ if f.contains(" code") || f.starts_with("code ") => {
                        Some(self::FontFamily::Monospace)
                    }
                    _ if f.contains("helvetica")
                        || f.contains("arial")
                        || f.contains("verdana")
                        || f.contains("segoe")
                        || f.contains("roboto")
                        || f.contains("sans") =>
                    {
                        Some(self::FontFamily::SansSerif)
                    }
                    _ => None,
                };
                if guess.is_some() {
                    fam = guess;
                    break;
                }
            }
            if !v.trim().is_empty() {
                cs.font_names = names.into();
            }
            match fam {
                Some(f) => cs.font_family = f,
                // Only fonts CoGgg doesn't know: render them in its sans face.
                None if !v.trim().is_empty() => cs.font_family = self::FontFamily::SansSerif,
                None => return false,
            }
        }
        LineHeight => {
            cs.line_height = if v == "normal" {
                self::LineHeight::Normal
            } else if let Ok(n) = v.parse::<f32>() {
                if n < 0.0 {
                    return false;
                }
                self::LineHeight::Number(n)
            } else {
                match parse_length(&v) {
                    Some(Length::Px(p)) if p >= 0.0 => self::LineHeight::Px(p),
                    Some(Length::Em(e)) if e >= 0.0 => self::LineHeight::Px(e * fs),
                    Some(Length::Rem(r)) if r >= 0.0 => {
                        self::LineHeight::Px(r * ctx.root_font_size)
                    }
                    Some(Length::Percent(p)) if p >= 0.0 => self::LineHeight::Px(p / 100.0 * fs),
                    Some(l @ (Length::Calc(..) | Length::Math(_))) => {
                        let size = resolve_len(l, fs, ctx.root_font_size).resolve_size(fs);
                        self::LineHeight::Px(size.unwrap_or(fs))
                    }
                    _ => return false,
                }
            };
        }
        TextAlign => {
            cs.text_align = match v.as_str() {
                "start" => self::TextAlign::Start,
                "end" => self::TextAlign::End,
                "left" | "-webkit-left" => self::TextAlign::Left,
                "right" | "-webkit-right" => self::TextAlign::Right,
                "match-parent" => match (ctx.parent.text_align, ctx.parent.rtl) {
                    (self::TextAlign::Start, false) | (self::TextAlign::End, true) => {
                        self::TextAlign::Left
                    }
                    (self::TextAlign::Start | self::TextAlign::End, _) => self::TextAlign::Right,
                    (a, _) => a,
                },
                "center" | "-webkit-center" => self::TextAlign::Center,
                "justify" => self::TextAlign::Justify,
                "justify-all" => self::TextAlign::JustifyAll,
                _ => return false,
            };
        }
        TextDecoration => {
            let mut d = self::TextDecoration::default();
            let mut any_line = false;
            for part in split_components(&v) {
                match part.as_str() {
                    "none" => any_line = true,
                    "underline" => {
                        d.underline = true;
                        any_line = true;
                    }
                    "line-through" => {
                        d.line_through = true;
                        any_line = true;
                    }
                    "overline" => {
                        d.overline = true;
                        any_line = true;
                    }
                    _ => return false,
                }
            }
            if !any_line {
                return false;
            }
            cs.text_decoration = d;
        }
        Direction => {
            cs.rtl = match v.as_str() {
                "ltr" => false,
                "rtl" => true,
                _ => return false,
            };
        }
        UnicodeBidi => {
            cs.bidi = match v.as_str() {
                "normal" => Bidi::Normal,
                "embed" => Bidi::Embed,
                "isolate" | "-webkit-isolate" => Bidi::Isolate,
                "bidi-override" => Bidi::Override,
                "isolate-override" => Bidi::IsolateOverride,
                "plaintext" => Bidi::Plaintext,
                _ => return false,
            };
        }
        WordBreak => {
            cs.cutting = match v.as_str() {
                // What `break-word` means there is `overflow-wrap: anywhere`.
                "normal" | "break-word" | "auto-phrase" => Cutting::Normal,
                "break-all" => Cutting::All,
                "keep-all" => Cutting::Keep,
                _ => return false,
            };
            if v == "break-word" {
                cs.cuts_long = Cuts::Anywhere;
            }
        }
        OverflowWrap => {
            cs.cuts_long = match v.as_str() {
                "normal" => Cuts::No,
                "break-word" => Cuts::Words,
                "anywhere" => Cuts::Anywhere,
                _ => return false,
            };
        }
        WhiteSpaceCollapse => {
            cs.white_space.spaces = match v.as_str() {
                "collapse" => Spaces::Collapse,
                "preserve" => Spaces::Preserve,
                "preserve-breaks" => Spaces::PreserveBreaks,
                "preserve-spaces" => Spaces::PreserveSpaces,
                "break-spaces" => Spaces::BreakSpaces,
                _ => return false,
            };
        }
        TextWrapMode => {
            cs.white_space.wraps = match v.as_str() {
                "wrap" => true,
                "nowrap" => false,
                _ => return false,
            };
        }
        ListStylePosition => match v.as_str() {
            "inside" => cs.list_style_inside = true,
            "outside" => cs.list_style_inside = false,
            _ => return false,
        },
        ListStyleType => match ListStyle::read(v.as_str()) {
            Some(t) => cs.list_style_type = t,
            None => return false,
        },
        Width | Height | MinWidth | MinHeight | MaxWidth | MaxHeight | FlexBasis => {
            let none = matches!(prop, MaxWidth | MaxHeight);
            let s = match v.as_str() {
                "auto" if !none => Size::Auto,
                "none" if none => Size::Auto,
                "content" if prop == FlexBasis => Size::Key(SizeKey::Content),
                _ => match read_size(&v, fs, ctx.root_font_size) {
                    Some(s) => s,
                    None => return false,
                },
            };
            let slot = match prop {
                Width => &mut cs.width,
                Height => &mut cs.height,
                MinWidth => &mut cs.min_width,
                MinHeight => &mut cs.min_height,
                MaxWidth => &mut cs.max_width,
                MaxHeight => &mut cs.max_height,
                _ => &mut cs.flex_basis,
            };
            *slot = s;
        }
        Position => {
            cs.position = match v.as_str() {
                "static" => self::Position::Static,
                "relative" => self::Position::Relative,
                "absolute" => self::Position::Absolute,
                "fixed" => self::Position::Fixed,
                "sticky" | "-webkit-sticky" => self::Position::Sticky,
                _ => return false,
            };
        }
        Left | Top | Right | Bottom => {
            let s = if v == "auto" {
                Size::Auto
            } else {
                match parse_length(&v) {
                    Some(l) => resolve_len(l, fs, ctx.root_font_size),
                    None => return false,
                }
            };
            match prop {
                Left => cs.left = s,
                Top => cs.top = s,
                Right => cs.right = s,
                _ => cs.bottom = s,
            }
        }
        ZIndex => {
            cs.z_index = if v == "auto" {
                None
            } else {
                match v.parse::<i32>() {
                    Ok(z) => Some(z),
                    Err(_) => return false,
                }
            };
        }
        Float => {
            cs.float = match (v.as_str(), ctx.parent.rtl) {
                ("none", _) => self::Float::None,
                ("left", _) | ("inline-start", false) | ("inline-end", true) => self::Float::Left,
                ("right", _) | ("inline-end", false) | ("inline-start", true) => self::Float::Right,
                _ => return false,
            };
        }
        Clear => {
            cs.clear = match (v.as_str(), ctx.parent.rtl) {
                ("none", _) => self::Clear::None,
                ("both", _) => self::Clear::Both,
                ("left", _) | ("inline-start", false) | ("inline-end", true) => self::Clear::Left,
                ("right", _) | ("inline-end", false) | ("inline-start", true) => self::Clear::Right,
                _ => return false,
            };
        }
        OverflowX | OverflowY => {
            let o = match v.as_str() {
                "visible" => self::Overflow::Visible,
                "hidden" => self::Overflow::Hidden,
                "scroll" | "auto" | "overlay" => self::Overflow::Scroll,
                "clip" => self::Overflow::Clip,
                _ => return false,
            };
            if prop == OverflowX {
                cs.overflow_x = o;
            } else {
                cs.overflow_y = o;
            }
        }
        BorderTopLeftRadius
        | BorderTopRightRadius
        | BorderBottomRightRadius
        | BorderBottomLeftRadius => {
            // Elliptical radii ("10px 20px") use the first value.
            let first = split_components(&v).into_iter().next().unwrap_or_default();
            let s = match parse_length(&first) {
                Some(l) => resolve_len(l, fs, ctx.root_font_size),
                None if first == "0" => Size::Px(0.0),
                None => return false,
            };
            if matches!(s, Size::Px(p) | Size::Percent(p) if p < 0.0) {
                return false;
            }
            let i = match prop {
                BorderTopLeftRadius => 0,
                BorderTopRightRadius => 1,
                BorderBottomRightRadius => 2,
                _ => 3,
            };
            cs.border_radius[i] = s;
        }
        BackgroundImage => {
            if v == "none" {
                cs.background_image = None;
                cs.background_gradient = None;
            } else if v.contains("gradient(") {
                // A gradient (the first layer that is one).
                let layer = effects::split_commas(value.trim())
                    .into_iter()
                    .find(|l| l.to_ascii_lowercase().contains("gradient("));
                match layer.and_then(|l| effects::parse_gradient(&l, fs, ctx.root_font_size)) {
                    Some(g) => {
                        cs.background_gradient = Some(g);
                        cs.background_image = None;
                    }
                    None => return false,
                }
            } else {
                cs.background_gradient = None;
                // The first url() layer; other images are not supported.
                let Some(url) = first_url(value) else {
                    return false;
                };
                cs.background_image = Some(BgImage { url, base: None });
            }
        }
        BackgroundRepeat => {
            cs.background_repeat = match parse_bg_repeat(&v) {
                Some(r) => r,
                None => return false,
            };
        }
        MaskImage => {
            cs.mask_image = if v == "none" {
                None
            } else {
                // Gradient masks (fading edges) are not applied.
                match first_url(value) {
                    Some(url) if !v.contains("gradient(") => Some(BgImage { url, base: None }),
                    _ => return false,
                }
            };
        }
        MaskRepeat => match parse_bg_repeat(&v) {
            Some(r) => cs.mask_repeat = r,
            None => return false,
        },
        MaskPosition => match parse_bg_position(&v, fs, ctx.root_font_size) {
            Some(p) => cs.mask_position = p,
            None => return false,
        },
        MaskSize => match parse_bg_size(&v, fs, ctx.root_font_size) {
            Some(s) => cs.mask_size = s,
            None => return false,
        },
        BackgroundPosition => match parse_bg_position(&v, fs, ctx.root_font_size) {
            Some(p) => cs.background_position = p,
            None => return false,
        },
        BackgroundSize => match parse_bg_size(&v, fs, ctx.root_font_size) {
            Some(s) => cs.background_size = s,
            None => return false,
        },
        MarginTop | MarginRight | MarginBottom | MarginLeft => {
            cs.margin[i] = if v == "auto" {
                Size::Auto
            } else {
                match parse_length(&v) {
                    Some(l) => resolve_len(l, fs, ctx.root_font_size),
                    None => return false,
                }
            };
        }
        PaddingTop | PaddingRight | PaddingBottom | PaddingLeft => {
            let s = match parse_length(&v) {
                Some(l) => resolve_len(l, fs, ctx.root_font_size),
                None => return false,
            };
            if matches!(s, Size::Px(p) | Size::Percent(p) if p < 0.0) {
                return false;
            }
            cs.padding[i] = s;
        }
        BorderTopWidth | BorderRightWidth | BorderBottomWidth | BorderLeftWidth => {
            let px = match v.as_str() {
                "thin" => 1.0,
                "medium" => 3.0,
                "thick" => 5.0,
                _ => match parse_length(&v) {
                    Some(Length::Px(p)) => p,
                    Some(Length::Em(e)) => e * fs,
                    Some(Length::Rem(r)) => r * ctx.root_font_size,
                    _ => return false,
                },
            };
            if px < 0.0 {
                return false;
            }
            cs.border_width[i] = px;
        }
        BorderTopStyle | BorderRightStyle | BorderBottomStyle | BorderLeftStyle => {
            match border_style(&v) {
                Some(b) => cs.border_style[i] = b,
                None => return false,
            }
        }
        BorderTopColor | BorderRightColor | BorderBottomColor | BorderLeftColor => {
            if v == "currentcolor" {
                cs.border_color[i] = cs.color;
            } else {
                match parse_color(&v) {
                    Some(c) => cs.border_color[i] = c,
                    None => return false,
                }
            }
        }
        FlexDirection => {
            cs.flex_direction = match v.as_str() {
                "row" => self::FlexDirection::Row,
                "column" => self::FlexDirection::Column,
                "row-reverse" => self::FlexDirection::RowReverse,
                "column-reverse" => self::FlexDirection::ColumnReverse,
                _ => return false,
            };
        }
        FlexGrow => match v.parse::<f32>() {
            Ok(n) if n >= 0.0 && n.is_finite() => cs.flex_grow = n,
            _ => return false,
        },
        FlexShrink => match v.parse::<f32>() {
            Ok(n) if n >= 0.0 && n.is_finite() => cs.flex_shrink = n,
            _ => return false,
        },
        FlexWrap => {
            cs.flex_wrap = match v.as_str() {
                "nowrap" => self::FlexWrap::NoWrap,
                "wrap" => self::FlexWrap::Wrap,
                "wrap-reverse" => self::FlexWrap::WrapReverse,
                _ => return false,
            };
        }
        JustifyContent | AlignContent => {
            let Some((safety, word)) = Safety::split(&v) else {
                return false;
            };
            use ContentAlign as A;
            let a = match A::read(word) {
                Some(A::Baseline | A::LastBaseline) if prop == JustifyContent => return false,
                Some(A::Left | A::Right) if prop == AlignContent => return false,
                Some(a) => a,
                None => return false,
            };
            cs.safeties.set(prop, safety);
            match prop {
                JustifyContent => cs.justify_content = a,
                _ => cs.align_content = a,
            }
        }
        AlignItems | AlignSelf | JustifyItems | JustifySelf => {
            let own = matches!(prop, AlignSelf | JustifySelf);
            let Some((safety, word)) = Safety::split(&v) else {
                return false;
            };
            use ItemAlign as A;
            let a = match A::read(word) {
                None if own && word == "auto" => None,
                // What it is for descendants, `<center>` and the like say
                // in another way.
                None if prop == JustifyItems && word.contains("legacy") => Some(A::Normal),
                None => return false,
                Some(A::Left | A::Right) if matches!(prop, AlignItems | AlignSelf) => return false,
                a => a,
            };
            cs.safeties.set(prop, safety);
            match prop {
                AlignItems => cs.align_items = a.unwrap_or(A::Normal),
                AlignSelf => cs.align_self = a,
                JustifyItems => cs.justify_items = a.unwrap_or(A::Normal),
                _ => cs.justify_self = a,
            }
        }
        GridTemplateColumns | GridTemplateRows | GridTemplateAreas | GridAutoColumns
        | GridAutoRows | GridAutoFlow | GridRowStart | GridColumnStart | GridRowEnd
        | GridColumnEnd => {
            if prop == GridTemplateAreas
                && v != "none"
                && crate::layout::grid_template_areas(&v).is_none()
            {
                return false;
            }
            if prop == GridAutoFlow
                && !v
                    .split_whitespace()
                    .all(|t| matches!(t, "row" | "column" | "dense"))
            {
                return false;
            }
            let g = std::sync::Arc::make_mut(&mut cs.grid);
            match prop {
                GridTemplateColumns => g.template_columns = in_px(&v, fs, ctx.root_font_size),
                GridTemplateRows => g.template_rows = in_px(&v, fs, ctx.root_font_size),
                GridTemplateAreas => g.template_areas = v.clone(),
                GridAutoColumns => g.auto_columns = in_px(&v, fs, ctx.root_font_size),
                GridAutoRows => g.auto_rows = in_px(&v, fs, ctx.root_font_size),
                GridAutoFlow => {
                    g.flow_column = v.split_whitespace().any(|t| t == "column");
                    g.dense = v.split_whitespace().any(|t| t == "dense");
                }
                _ => g.lines[grid_line_index(prop)] = v.clone(),
            }
        }
        AspectRatio => {
            cs.aspect_ratio = if v == "auto" {
                None
            } else {
                match self::AspectRatio::parse(&v) {
                    Some(r) => Some(r),
                    None => return false,
                }
            }
        }
        ObjectFit => {
            cs.object_fit = match v.as_str() {
                "fill" => self::ObjectFit::Fill,
                "contain" => self::ObjectFit::Contain,
                "cover" => self::ObjectFit::Cover,
                "none" => self::ObjectFit::None,
                "scale-down" => self::ObjectFit::ScaleDown,
                _ => return false,
            }
        }
        ObjectPosition => match parse_bg_position(&v, fs, ctx.root_font_size) {
            Some(p) => cs.object_position = p,
            None => return false,
        },
        StrokeWidth => {
            // A plain number counts in the drawing's units, like px.
            let w = v.parse().ok().or_else(|| {
                match resolve_len(parse_length(&v)?, fs, ctx.root_font_size) {
                    Size::Px(p) => Some(p),
                    _ => None,
                }
            });
            match w.filter(|w: &f32| w.is_finite() && *w >= 0.0) {
                Some(w) => cs.stroke_width = w,
                None => return false,
            }
        }
        Fill | Stroke => {
            let p = match v.as_str() {
                "none" | "transparent" => SvgPaint::None,
                "currentcolor" => SvgPaint::CurrentColor,
                _ => match parse_color(&v) {
                    Some(c) => SvgPaint::Color(c),
                    None => return false,
                },
            };
            if prop == Fill {
                cs.fill = p;
            } else {
                cs.stroke = p;
            }
        }
        FillRule | ClipRule | StrokeLinecap | StrokeLinejoin | StrokeMiterlimit
        | StrokeDasharray | StrokeDashoffset | FillOpacity | StrokeOpacity | StopColor
        | StopOpacity | TextAnchor | DominantBaseline => {
            let words: &[&str] = match prop {
                FillRule | ClipRule => &["nonzero", "evenodd"],
                StrokeLinecap => &["butt", "round", "square"],
                StrokeLinejoin => &["miter", "round", "bevel", "arcs", "miter-clip"],
                TextAnchor => &["start", "middle", "end"],
                DominantBaseline => &[
                    "auto",
                    "middle",
                    "central",
                    "hanging",
                    "alphabetic",
                    "ideographic",
                    "mathematical",
                    "text-top",
                    "text-bottom",
                    "text-before-edge",
                    "text-after-edge",
                ],
                _ => &[],
            };
            let number = |t: &str| {
                let n = t.trim_end_matches("px").trim_end_matches('%');
                n.parse::<f32>().is_ok_and(f32::is_finite)
            };
            let text = match prop {
                _ if !words.is_empty() => words.contains(&v.as_str()).then(|| v.clone()),
                StopColor if v == "currentcolor" => Some(v.clone()),
                StopColor => parse_color(&v).map(fmt_color),
                StrokeDasharray if v == "none" => Some(v.clone()),
                StrokeDasharray => {
                    let all: Vec<&str> = v.split([',', ' ']).filter(|t| !t.is_empty()).collect();
                    let fits = !all.is_empty() && all.iter().all(|t| number(t));
                    fits.then(|| all.join(", "))
                }
                _ => number(&v).then(|| v.trim_end_matches("px").to_string()),
            };
            match text {
                Some(t) => cs.set_drawn(prop, Some(t)),
                None => return false,
            }
        }
        BoxSizing => match v.as_str() {
            "border-box" => cs.border_box = true,
            "content-box" => cs.border_box = false,
            _ => return false,
        },
        Order => match v.parse::<i32>() {
            Ok(n) => cs.order = n,
            Err(_) => return false,
        },
        Orphans | Widows => match v.parse::<u32>() {
            Ok(n) if n > 0 => {
                let n = n.min(200) as u8;
                if prop == Orphans {
                    cs.orphans = n;
                } else {
                    cs.widows = n;
                }
            }
            _ => return false,
        },
        RowGap | ColumnGap => {
            if prop == ColumnGap {
                cs.normal_gap = v == "normal";
            } else {
                cs.normal_row_gap = v == "normal";
            }
            let s = match v.as_str() {
                "normal" => Size::Px(0.0),
                _ => match parse_length(&v) {
                    Some(l) => resolve_len(l, fs, ctx.root_font_size),
                    None => return false,
                },
            };
            if matches!(s, Size::Px(p) | Size::Percent(p) if p < 0.0) {
                return false;
            }
            if prop == RowGap {
                cs.row_gap = s;
            } else {
                cs.column_gap = s;
            }
        }
        FontStyle => {
            cs.font_style = match v.as_str() {
                "normal" => self::FontStyle::Normal,
                "italic" => self::FontStyle::Italic,
                _ if v == "oblique" || v.starts_with("oblique ") => self::FontStyle::Oblique,
                _ => return false,
            };
        }
        BorderCollapse => {
            cs.border_collapse = match v.as_str() {
                "collapse" => true,
                "separate" => false,
                _ => return false,
            };
        }
        BorderSpacing => {
            let mut vals = Vec::new();
            for part in split_components(&v) {
                let px = match parse_length(&part) {
                    Some(Length::Px(p)) => p,
                    Some(Length::Em(e)) => e * fs,
                    Some(Length::Rem(r)) => r * ctx.root_font_size,
                    _ => return false,
                };
                if px < 0.0 {
                    return false;
                }
                vals.push(px);
            }
            cs.border_spacing = match vals.as_slice() {
                [a] => (*a, *a),
                [h, v] => (*h, *v),
                _ => return false,
            };
        }
        CaptionSide => {
            cs.caption_bottom = match v.as_str() {
                "top" | "block-start" => false,
                "bottom" | "block-end" => true,
                _ => return false,
            };
        }
        VerticalAlign => {
            cs.vertical_align = match v.as_str() {
                "baseline" => self::VerticalAlign::Baseline,
                "top" => self::VerticalAlign::Top,
                "middle" => self::VerticalAlign::Middle,
                "bottom" => self::VerticalAlign::Bottom,
                "sub" => self::VerticalAlign::Sub,
                "super" => self::VerticalAlign::Super,
                "text-top" => self::VerticalAlign::TextTop,
                "text-bottom" => self::VerticalAlign::TextBottom,
                _ => match parse_length(&v) {
                    Some(Length::Percent(p)) => self::VerticalAlign::RaisePart(p / 100.0),
                    Some(l) => match resolve_len(l, fs, ctx.root_font_size) {
                        Size::Px(px) => self::VerticalAlign::Raise(px),
                        _ => return false,
                    },
                    None => return false,
                },
            };
        }
        TableLayout => {
            cs.table_layout_fixed = match v.as_str() {
                "fixed" => true,
                "auto" => false,
                _ => return false,
            };
        }
        Content => match effects::parse_content(value) {
            Some(c) => cs.content = c,
            None => return false,
        },
        TextShadow => match effects::parse_shadows(&v, cs.color, fs, ctx.root_font_size) {
            Some(sh) if sh.iter().any(|s| s.inset || s.spread != 0.0) => return false,
            Some(sh) => cs.text_shadow = (!sh.is_empty()).then(|| Arc::new(sh)),
            None => return false,
        },
        BoxShadow => match effects::parse_shadows(value, cs.color, fs, ctx.root_font_size) {
            Some(sh) => cs.box_shadow = sh,
            None => return false,
        },
        Visibility => {
            cs.invisible = match v.as_str() {
                "visible" => false,
                "hidden" | "collapse" => true,
                _ => return false,
            };
        }
        LetterSpacing | WordSpacing => {
            let px = match v.as_str() {
                "normal" => 0.0,
                _ => match parse_length(&v).map(|l| resolve_len(l, fs, ctx.root_font_size)) {
                    Some(Size::Px(p)) => p,
                    // A percentage of the width of a space, which is about a
                    // quarter of the font's size.
                    Some(Size::Percent(p)) => p / 100.0 * fs * 0.25,
                    _ => return false,
                },
            };
            if prop == LetterSpacing {
                cs.letter_spacing = px;
            } else {
                cs.word_spacing = px;
            }
        }
        TextIndent => {
            let (mut hanging, mut each) = (false, false);
            let mut len = None;
            for t in split_components(&v) {
                match t.as_str() {
                    "hanging" if !hanging => hanging = true,
                    "each-line" if !each => each = true,
                    t if len.is_none() => match parse_length(t) {
                        Some(l) => len = Some(resolve_len(l, fs, ctx.root_font_size)),
                        None => return false,
                    },
                    _ => return false,
                }
            }
            let Some(len) = len else { return false };
            cs.text_indent = len;
            cs.indents = (hanging, each);
        }
        PointerEvents => cs.untouchable = v == "none",
        UserSelect => cs.unmarkable = v == "none",
        TextOverflow => {
            // One value for each end of the line, or one for the end.
            cs.ellipsis = match v.split_whitespace().next_back() {
                Some("clip") => false,
                Some("ellipsis") => true,
                Some(s) if s.starts_with(['"', '\'']) => true,
                _ => return false,
            };
        }
        TextTransform => {
            let Some(t) = self::TextTransform::read(&v) else {
                return false;
            };
            cs.text_transform = t;
        }
        Opacity => {
            let n = match v.strip_suffix('%') {
                Some(p) => p.trim().parse::<f32>().ok().map(|x| x / 100.0),
                None => v.parse::<f32>().ok(),
            };
            match n {
                Some(x) if x.is_finite() => cs.opacity = x.clamp(0.0, 1.0),
                _ => return false,
            }
        }
        // The rare ones, which were dealt with above.
        _ => return false,
    }
    true
}

/// `background-position`: keywords, lengths and percentages for x then y
/// (one value centres the other axis).
fn parse_bg_position(v: &str, fs: f32, root: f32) -> Option<(BgPos, BgPos)> {
    let parts = split_components(v);
    let one = |p: &str| -> Option<(BgPos, Option<bool>)> {
        // Some(true): a horizontal keyword, Some(false): vertical.
        match p {
            "left" => Some((BgPos::Percent(0.0), Some(true))),
            "right" => Some((BgPos::Percent(100.0), Some(true))),
            "top" => Some((BgPos::Percent(0.0), Some(false))),
            "bottom" => Some((BgPos::Percent(100.0), Some(false))),
            "center" => Some((BgPos::Percent(50.0), None)),
            _ => match parse_length(p)? {
                Length::Percent(q) => Some((BgPos::Percent(q), None)),
                l => match resolve_len(l, fs, root) {
                    Size::Px(x) => Some((BgPos::Px(x), None)),
                    _ => None,
                },
            },
        }
    };
    match parts.as_slice() {
        [a] => {
            let (pa, ka) = one(a)?;
            Some(if ka == Some(false) {
                (BgPos::Percent(50.0), pa)
            } else {
                (pa, BgPos::Percent(50.0))
            })
        }
        [a, b] => {
            let (pa, ka) = one(a)?;
            let (pb, kb) = one(b)?;
            Some(if ka == Some(false) || kb == Some(true) {
                (pb, pa)
            } else {
                (pa, pb)
            })
        }
        _ => None,
    }
}

/// Format a px value with at most two decimals, e.g. `12.5px`.
pub fn format_px(v: f32) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r.fract() == 0.0 {
        format!("{}px", r as i64)
    } else {
        format!("{r}px")
    }
}

pub(crate) fn fmt_size(s: &Size, auto: &str) -> String {
    match s {
        Size::Auto => auto.to_string(),
        Size::Px(v) => format_px(*v),
        Size::Percent(p) => format!("{p}%"),
        Size::Calc(p, n) => Math::Line(*p, *n).to_string(),
        Size::Math(m) => m.to_string(),
        Size::Key(k) => k.css().to_string(),
        Size::FitIn(s) => format!("fit-content({})", fmt_size(s, "0px")),
    }
}

fn fmt_color(c: Color) -> String {
    if c.a == 255 {
        format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
    } else {
        c.to_string()
    }
}

/// Whether CoGgg knows a property, shorthands included.
pub fn knows_property(name: &str) -> bool {
    Property::from_name(name).is_some() || shorthand_longhands(name).is_some()
}

/// `#rrggbb` as `rgb(r, g, b)`, which is how scripts expect colours.
fn rgb_colors(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find('#') {
        let hex = rest.get(i + 1..i + 7).and_then(|h| {
            let n = u32::from_str_radix(h, 16).ok()?;
            let more = rest[i + 7..].starts_with(|c: char| c.is_ascii_alphanumeric());
            (!more).then_some(n)
        });
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        match hex {
            Some(n) => {
                let part = |s: u32| n >> s & 255;
                out += &format!("rgb({}, {}, {})", part(16), part(8), part(0));
                rest = &rest[6..];
            }
            None => out.push('#'),
        }
    }
    out + rest
}

/// Whether `value` is one for the longhand `name`.
pub(crate) fn accepts_plain(name: &str, value: &str) -> bool {
    let initial = ComputedStyle::initial();
    let ctx = Ctx {
        parent: &initial,
        root_font_size: 16.0,
    };
    let units = vars::UnitCtx {
        em: 16.0,
        rem: 16.0,
        vw: DEFAULT_VIEWPORT_WIDTH,
        vh: DEFAULT_VIEWPORT_HEIGHT,
        cq: (DEFAULT_VIEWPORT_WIDTH, DEFAULT_VIEWPORT_HEIGHT),
    };
    Property::from_name(name).is_some_and(|p| {
        let value = vars::resolve_units(value, &units);
        apply_value(p, &value, &mut initial.clone(), &ctx, &mut Vec::new())
    })
}

/// Whether `value` is one CoGgg understands for a property it knows.
pub fn accepts(name: &str, value: &str) -> bool {
    if value.trim().is_empty() || vars::has_var(value) {
        return knows_property(name);
    }
    let parts = crate::css::expand_shorthand(Declaration {
        property: name.to_string(),
        value: value.to_string(),
        important: false,
        line: 0,
        shorthand: None,
    });
    static INITIAL: std::sync::OnceLock<ComputedStyle> = std::sync::OnceLock::new();
    let initial = INITIAL.get_or_init(ComputedStyle::initial);
    let ctx = Ctx {
        parent: initial,
        root_font_size: 16.0,
    };
    let units = vars::UnitCtx {
        em: 16.0,
        rem: 16.0,
        vw: DEFAULT_VIEWPORT_WIDTH,
        vh: DEFAULT_VIEWPORT_HEIGHT,
        cq: (DEFAULT_VIEWPORT_WIDTH, DEFAULT_VIEWPORT_HEIGHT),
    };
    !parts.is_empty()
        && parts.iter().all(|d| {
            Property::from_name(&d.property).is_some_and(|p| {
                let value = vars::resolve_units(&d.value, &units);
                apply_value(p, &value, &mut initial.clone(), &ctx, &mut Vec::new())
            })
        })
}

/// What a script means by a `font` for a canvas: the style of text set in
/// it, whose sizes in `em` count from `parent`, and the text as it reads it
/// back. `None` for what isn't a font.
pub fn canvas_font(text: &str, parent: &ComputedStyle) -> Option<(ComputedStyle, String)> {
    let parts = crate::css::expand_shorthand(Declaration {
        property: "font".into(),
        value: text.to_string(),
        important: false,
        line: 0,
        shorthand: None,
    });
    if parts.len() < 2 {
        return None;
    }
    let ctx = Ctx {
        parent,
        root_font_size: 16.0,
    };
    let units = vars::UnitCtx {
        em: parent.font_size,
        rem: 16.0,
        vw: DEFAULT_VIEWPORT_WIDTH,
        vh: DEFAULT_VIEWPORT_HEIGHT,
        cq: (DEFAULT_VIEWPORT_WIDTH, DEFAULT_VIEWPORT_HEIGHT),
    };
    let mut cs = ComputedStyle::initial();
    let mut family = String::new();
    for d in &parts {
        let p = Property::from_name(&d.property)?;
        let value = vars::resolve_units(&d.value, &units);
        if !apply_value(p, &value, &mut cs, &ctx, &mut Vec::new()) {
            return None;
        }
        if p == Property::FontFamily {
            family = d.value.trim().replace('\'', "\"");
        }
    }
    let mut read = String::new();
    if cs.is_italic() {
        read += "italic ";
    }
    match cs.font_weight {
        400 => {}
        700 => read += "bold ",
        w => read += &format!("{w} "),
    }
    let size = (cs.font_size as f64 * 1e4).round() / 1e4;
    read += &format!("{size}px {family}");
    Some((cs, read))
}

/// The computed value of a property by name, as scripts read it. Shorthands
/// are put together from their parts; `None` for what CoGgg doesn't know.
pub fn computed_by_name(name: &str, cs: &ComputedStyle) -> Option<String> {
    let text = |p| rgb_colors(&computed_text(p, cs));
    if let Some(p) = Property::from_name(name) {
        return Some(text(p));
    }
    let parts: Vec<String> = shorthand_longhands(name)?
        .iter()
        .filter_map(|l| Property::from_name(l))
        .map(text)
        .collect();
    // `white-space` reads back as one of its old keywords where one says it
    // (`pre`, not `preserve nowrap`), as it does when written.
    if name == "white-space" || name == "text-decoration" {
        if let Some(t) = crate::css::written::shorthand_text(name, &parts) {
            return Some(t);
        }
    }
    let same = |a: usize, b: usize| parts[a] == parts[b];
    let shown = match parts.len() {
        4 if same(1, 3) && same(0, 2) && same(0, 1) => 1,
        4 if same(1, 3) && same(0, 2) => 2,
        4 if same(1, 3) => 3,
        n => n,
    };
    Some(parts[..shown].join(" "))
}

/// `transform`, `transform-origin` or `perspective-origin` as scripts read
/// it: in pixels, for a border box of this size.
pub fn used_transform(name: &str, cs: &ComputedStyle, size: Option<(f32, f32)>) -> String {
    let v = cs.visual.clone().unwrap_or_default();
    if name == "transform" {
        if v.transform.is_empty() {
            return "none".into();
        }
        let Some((w, h)) = size else {
            return computed_text(Property::Transform, cs);
        };
        return v.plain_matrix(w, h).css();
    }
    let half = Size::Percent(50.0);
    let (x, y, z) = match name {
        "transform-origin" => v.origin.clone().unwrap_or((half.clone(), half, 0.0)),
        _ => {
            let around = v.perspective_origin.clone();
            let (x, y) = around.unwrap_or((half.clone(), half));
            (x, y, 0.0)
        }
    };
    let Some((w, h)) = size else {
        let p = if name == "transform-origin" {
            Property::TransformOrigin
        } else {
            Property::PerspectiveOrigin
        };
        return computed_text(p, cs);
    };
    let (x, y) = (x.resolve(w).unwrap_or(0.0), y.resolve(h).unwrap_or(0.0));
    let mut out = format!("{} {}", format_px(x), format_px(y));
    if z != 0.0 {
        out += &format!(" {}", format_px(z));
    }
    out
}

/// The computed value of `prop` as CSS-like text, for the inspector.
pub fn computed_text(prop: Property, cs: &ComputedStyle) -> String {
    use Property::*;
    let i = side_index(prop);
    if visual::is_rare(prop) {
        let own = cs.drawn_text(prop);
        return own.unwrap_or(prop.initial_text()).to_string();
    }
    match prop {
        Display if cs.old_flex && cs.display == self::Display::Flex => match cs.inline_level {
            true => "-webkit-inline-box",
            false => "-webkit-box",
        }
        .into(),
        Display if cs.inline_level => match cs.display {
            self::Display::Flex => "inline-flex",
            self::Display::Grid => "inline-grid",
            self::Display::Table => "inline-table",
            _ => "inline-block",
        }
        .into(),
        Display => match cs.display {
            self::Display::Block if cs.flow_root => "flow-root",
            self::Display::Block => "block",
            self::Display::Inline => "inline",
            self::Display::ListItem => "list-item",
            self::Display::Flex => "flex",
            self::Display::Grid => "grid",
            self::Display::Contents => "contents",
            self::Display::Table => "table",
            self::Display::TableRowGroup => "table-row-group",
            self::Display::TableHeaderGroup => "table-header-group",
            self::Display::TableFooterGroup => "table-footer-group",
            self::Display::TableRow => "table-row",
            self::Display::TableCell => "table-cell",
            self::Display::TableCaption => "table-caption",
            self::Display::TableColumn => "table-column",
            self::Display::TableColumnGroup => "table-column-group",
            self::Display::None => "none",
        }
        .into(),
        Color => fmt_color(cs.color),
        BackgroundColor => fmt_color(cs.background_color),
        FontSize => format_px(cs.font_size),
        FontWeight => cs.font_weight.to_string(),
        FontFamily => match cs.font_family {
            self::FontFamily::SansSerif => "sans-serif",
            self::FontFamily::Serif => "serif",
            self::FontFamily::Monospace => "monospace",
        }
        .into(),
        LineHeight => match cs.line_height {
            self::LineHeight::Normal => "normal".into(),
            self::LineHeight::Number(n) => format!("{n}"),
            self::LineHeight::Px(p) => format_px(p),
        },
        TextAlign => match cs.text_align {
            self::TextAlign::Start => "start",
            self::TextAlign::End => "end",
            self::TextAlign::Left => "left",
            self::TextAlign::Center => "center",
            self::TextAlign::Right => "right",
            self::TextAlign::Justify => "justify",
            self::TextAlign::JustifyAll => "justify-all",
        }
        .into(),
        TextDecoration => {
            let d = cs.text_decoration;
            let mut parts = Vec::new();
            if d.underline {
                parts.push("underline");
            }
            if d.overline {
                parts.push("overline");
            }
            if d.line_through {
                parts.push("line-through");
            }
            if parts.is_empty() {
                "none".into()
            } else {
                parts.join(" ")
            }
        }
        LetterSpacing | WordSpacing => match if prop == LetterSpacing {
            cs.letter_spacing
        } else {
            cs.word_spacing
        } {
            0.0 => "normal".to_string(),
            v => format!("{v}px"),
        },
        TextIndent => {
            let mut t = fmt_size(&cs.text_indent, "0");
            for (on, name) in [(cs.indents.0, " hanging"), (cs.indents.1, " each-line")] {
                if on {
                    t.push_str(name);
                }
            }
            t
        }
        PointerEvents => if cs.untouchable { "none" } else { "auto" }.to_string(),
        UserSelect => if cs.unmarkable { "none" } else { "auto" }.to_string(),
        TextOverflow => if cs.ellipsis { "ellipsis" } else { "clip" }.to_string(),
        WhiteSpaceCollapse => match cs.white_space.spaces {
            Spaces::Collapse => "collapse",
            Spaces::Preserve => "preserve",
            Spaces::PreserveBreaks => "preserve-breaks",
            Spaces::PreserveSpaces => "preserve-spaces",
            Spaces::BreakSpaces => "break-spaces",
        }
        .to_string(),
        TextWrapMode => if cs.white_space.wraps {
            "wrap"
        } else {
            "nowrap"
        }
        .to_string(),
        Direction => if cs.rtl { "rtl" } else { "ltr" }.to_string(),
        UnicodeBidi => match cs.bidi {
            Bidi::Normal => "normal",
            Bidi::Embed => "embed",
            Bidi::Isolate => "isolate",
            Bidi::Override => "bidi-override",
            Bidi::IsolateOverride => "isolate-override",
            Bidi::Plaintext => "plaintext",
        }
        .into(),
        WordBreak => match cs.cutting {
            Cutting::Normal => "normal",
            Cutting::All => "break-all",
            Cutting::Keep => "keep-all",
        }
        .into(),
        OverflowWrap => match cs.cuts_long {
            Cuts::No => "normal",
            Cuts::Words => "break-word",
            Cuts::Anywhere => "anywhere",
        }
        .to_string(),
        ListStyleType => cs.list_style_type.name().to_string(),
        ListStylePosition => if cs.list_style_inside {
            "inside"
        } else {
            "outside"
        }
        .into(),
        Width | Height => fmt_size(if prop == Width { &cs.width } else { &cs.height }, "auto"),
        MaxWidth => fmt_size(&cs.max_width, "none"),
        MarginTop | MarginRight | MarginBottom | MarginLeft => fmt_size(&cs.margin[i], "auto"),
        PaddingTop | PaddingRight | PaddingBottom | PaddingLeft => fmt_size(&cs.padding[i], "0px"),
        BorderTopWidth | BorderRightWidth | BorderBottomWidth | BorderLeftWidth => {
            format_px(cs.border_width[i])
        }
        BorderTopStyle | BorderRightStyle | BorderBottomStyle | BorderLeftStyle => {
            format!("{:?}", cs.border_style[i]).to_ascii_lowercase()
        }
        BorderTopColor | BorderRightColor | BorderBottomColor | BorderLeftColor => {
            fmt_color(cs.border_color[i])
        }
        FlexDirection => cs.flex_direction.css().into(),
        FlexShrink => format!("{}", cs.flex_shrink),
        FlexWrap => match cs.flex_wrap {
            self::FlexWrap::NoWrap => "nowrap",
            self::FlexWrap::Wrap => "wrap",
            self::FlexWrap::WrapReverse => "wrap-reverse",
        }
        .into(),
        JustifyContent | AlignContent | AlignItems | AlignSelf | JustifyItems | JustifySelf => {
            let own = |a: Option<ItemAlign>| a.map_or("auto", ItemAlign::css);
            let word = match prop {
                JustifyContent => cs.justify_content.css(),
                AlignContent => cs.align_content.css(),
                AlignItems => cs.align_items.css(),
                JustifyItems => cs.justify_items.css(),
                AlignSelf => own(cs.align_self),
                _ => own(cs.justify_self),
            };
            format!("{}{word}", cs.safeties.of(prop).word())
        }
        Order => cs.order.to_string(),
        BoxSizing => if cs.border_box {
            "border-box"
        } else {
            "content-box"
        }
        .into(),
        GridTemplateColumns => cs.grid.template_columns.clone(),
        GridTemplateRows => cs.grid.template_rows.clone(),
        GridTemplateAreas => cs.grid.template_areas.clone(),
        GridAutoColumns => cs.grid.auto_columns.clone(),
        GridAutoRows => cs.grid.auto_rows.clone(),
        GridAutoFlow => format!(
            "{}{}",
            if cs.grid.flow_column { "column" } else { "row" },
            if cs.grid.dense { " dense" } else { "" }
        ),
        GridRowStart | GridColumnStart | GridRowEnd | GridColumnEnd => {
            cs.grid.lines[grid_line_index(prop)].clone()
        }
        AspectRatio => cs.aspect_ratio.map_or("auto".into(), |r| r.css()),
        ObjectFit => cs.object_fit.css().into(),
        StrokeWidth => format_px(cs.stroke_width),
        FillRule | ClipRule | StrokeLinecap | StrokeLinejoin | StrokeMiterlimit
        | StrokeDasharray | StrokeDashoffset | FillOpacity | StrokeOpacity | StopColor
        | StopOpacity | TextAnchor | DominantBaseline => cs
            .drawn_text(prop)
            .unwrap_or(prop.initial_text())
            .to_string(),
        Fill | Stroke => match if prop == Fill { cs.fill } else { cs.stroke } {
            SvgPaint::None => "none".into(),
            SvgPaint::CurrentColor => "currentcolor".into(),
            SvgPaint::Color(c) => fmt_color(c),
        },
        MinWidth => fmt_size(&cs.min_width, "auto"),
        MinHeight => fmt_size(&cs.min_height, "auto"),
        MaxHeight => fmt_size(&cs.max_height, "none"),
        FlexGrow => format!("{}", cs.flex_grow),
        FlexBasis => fmt_size(&cs.flex_basis, "auto"),
        RowGap if cs.normal_row_gap => "normal".into(),
        RowGap => fmt_size(&cs.row_gap, "normal"),
        ColumnGap if cs.normal_gap => "normal".into(),
        ColumnGap => fmt_size(&cs.column_gap, "normal"),
        Orphans => cs.orphans.to_string(),
        Widows => cs.widows.to_string(),
        Position => match cs.position {
            self::Position::Static => "static",
            self::Position::Relative => "relative",
            self::Position::Absolute => "absolute",
            self::Position::Fixed => "fixed",
            self::Position::Sticky => "sticky",
        }
        .into(),
        Left => fmt_size(&cs.left, "auto"),
        Top => fmt_size(&cs.top, "auto"),
        FontStyle => match cs.font_style {
            self::FontStyle::Normal => "normal",
            self::FontStyle::Italic => "italic",
            self::FontStyle::Oblique => "oblique",
        }
        .into(),
        BorderCollapse => if cs.border_collapse {
            "collapse"
        } else {
            "separate"
        }
        .into(),
        BorderSpacing => {
            let (h, v) = cs.border_spacing;
            if h == v {
                format_px(h)
            } else {
                format!("{} {}", format_px(h), format_px(v))
            }
        }
        CaptionSide => if cs.caption_bottom { "bottom" } else { "top" }.into(),
        VerticalAlign => match cs.vertical_align {
            self::VerticalAlign::Baseline => "baseline".into(),
            self::VerticalAlign::Top => "top".into(),
            self::VerticalAlign::Middle => "middle".into(),
            self::VerticalAlign::Bottom => "bottom".into(),
            self::VerticalAlign::Sub => "sub".into(),
            self::VerticalAlign::Super => "super".into(),
            self::VerticalAlign::TextTop => "text-top".into(),
            self::VerticalAlign::TextBottom => "text-bottom".into(),
            self::VerticalAlign::Raise(px) => format_px(px),
            self::VerticalAlign::RaisePart(p) => format!("{}%", p * 100.0),
        },
        TableLayout => if cs.table_layout_fixed {
            "fixed"
        } else {
            "auto"
        }
        .into(),
        Right => fmt_size(&cs.right, "auto"),
        Bottom => fmt_size(&cs.bottom, "auto"),
        ZIndex => cs.z_index.map_or("auto".into(), |z| z.to_string()),
        Float => format!("{:?}", cs.float).to_ascii_lowercase(),
        Clear => format!("{:?}", cs.clear).to_ascii_lowercase(),
        OverflowX | OverflowY => match if prop == OverflowX {
            cs.overflow_x
        } else {
            cs.overflow_y
        } {
            self::Overflow::Visible => "visible",
            self::Overflow::Hidden => "hidden",
            self::Overflow::Clip => "clip",
            self::Overflow::Scroll => "auto",
        }
        .into(),
        BorderTopLeftRadius => fmt_size(&cs.border_radius[0], "0px"),
        BorderTopRightRadius => fmt_size(&cs.border_radius[1], "0px"),
        BorderBottomRightRadius => fmt_size(&cs.border_radius[2], "0px"),
        BorderBottomLeftRadius => fmt_size(&cs.border_radius[3], "0px"),
        BackgroundImage => match (&cs.background_image, &cs.background_gradient) {
            (Some(b), _) => format!("url(\"{}\")", b.url),
            (None, Some(g)) => g.css(),
            (None, None) => "none".into(),
        },
        Content => match &cs.content {
            None => "normal".into(),
            Some(_) if !cs.generated_text.is_empty() => {
                format!("\"{}\"", cs.generated_text.replace('"', "\\\""))
            }
            Some(parts) => format!("{parts:?}"),
        },
        TextShadow => match &cs.text_shadow {
            None => "none".into(),
            Some(l) => {
                let one = |s: &effects::Shadow| {
                    let (x, y, r) = (format_px(s.dx), format_px(s.dy), format_px(s.blur));
                    format!("{} {x} {y} {r}", fmt_color(s.color))
                };
                l.iter().map(one).collect::<Vec<_>>().join(", ")
            }
        },
        BoxShadow => {
            if cs.box_shadow.is_empty() {
                "none".into()
            } else {
                cs.box_shadow
                    .iter()
                    .map(|s| {
                        format!(
                            "{} {} {} {} {}{}",
                            fmt_color(s.color),
                            format_px(s.dx),
                            format_px(s.dy),
                            format_px(s.blur),
                            format_px(s.spread),
                            if s.inset { " inset" } else { "" }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        }
        Visibility => if cs.invisible { "hidden" } else { "visible" }.into(),
        TextTransform => cs.text_transform.css(),
        Opacity => format!("{}", cs.opacity),
        MaskImage => match &cs.mask_image {
            Some(b) => format!("url(\"{}\")", b.url),
            None => "none".into(),
        },
        BackgroundRepeat => fmt_bg_repeat(cs.background_repeat),
        MaskRepeat => fmt_bg_repeat(cs.mask_repeat),
        BackgroundPosition => fmt_bg_position(cs.background_position),
        MaskPosition => fmt_bg_position(cs.mask_position),
        ObjectPosition => fmt_bg_position(cs.object_position),
        BackgroundSize => fmt_bg_size(&cs.background_size),
        MaskSize => fmt_bg_size(&cs.mask_size),
        // The rare ones, which were dealt with above.
        _ => String::new(),
    }
}

fn fmt_bg_repeat(r: BgRepeat) -> String {
    match r {
        BgRepeat::Repeat => "repeat",
        BgRepeat::RepeatX => "repeat-x",
        BgRepeat::RepeatY => "repeat-y",
        BgRepeat::NoRepeat => "no-repeat",
    }
    .into()
}

fn fmt_bg_position(p: (BgPos, BgPos)) -> String {
    let one = |p: BgPos| match p {
        BgPos::Px(v) => format_px(v),
        BgPos::Percent(q) => format!("{q}%"),
    };
    format!("{} {}", one(p.0), one(p.1))
}

fn fmt_bg_size(s: &BgSize) -> String {
    match s {
        BgSize::Auto => "auto".into(),
        BgSize::Cover => "cover".into(),
        BgSize::Contain => "contain".into(),
        BgSize::Explicit(w, h) => format!(
            "{} {}",
            fmt_size(w.as_ref().unwrap_or(&Size::Auto), "auto"),
            fmt_size(h.as_ref().unwrap_or(&Size::Auto), "auto")
        ),
    }
}
