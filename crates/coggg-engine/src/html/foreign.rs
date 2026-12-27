//! What is special about drawings (SVG) and formulas (MathML) in a page.
//!
//! The tree has all names in small letters. Those that are written with
//! capitals are put right here when they are shown to somebody.

use super::names::Tag;
use crate::dom::Ns;

/// The name of an element as it is written.
pub fn element_name(ns: Ns, small: &str) -> &str {
    match ns {
        Ns::Svg => written(ELEMENTS, small),
        _ => small,
    }
}

/// The name of an attribute as it is written on an element of `ns`.
pub fn attribute_name(ns: Ns, small: &str) -> &str {
    match ns {
        Ns::Svg => written(ATTRIBUTES, small),
        Ns::MathMl if small == "definitionurl" => "definitionURL",
        _ => small,
    }
}

fn written<'a>(list: &[&'static str], small: &'a str) -> &'a str {
    let same = |n: &&&str| n.eq_ignore_ascii_case(small);
    list.iter().find(same).copied().unwrap_or(small)
}

const ELEMENTS: &[&str] = &[
    "altGlyph",
    "altGlyphDef",
    "altGlyphItem",
    "animateColor",
    "animateMotion",
    "animateTransform",
    "clipPath",
    "feBlend",
    "feColorMatrix",
    "feComponentTransfer",
    "feComposite",
    "feConvolveMatrix",
    "feDiffuseLighting",
    "feDisplacementMap",
    "feDistantLight",
    "feDropShadow",
    "feFlood",
    "feFuncA",
    "feFuncB",
    "feFuncG",
    "feFuncR",
    "feGaussianBlur",
    "feImage",
    "feMerge",
    "feMergeNode",
    "feMorphology",
    "feOffset",
    "fePointLight",
    "feSpecularLighting",
    "feSpotLight",
    "feTile",
    "feTurbulence",
    "foreignObject",
    "glyphRef",
    "linearGradient",
    "radialGradient",
    "textPath",
];

const ATTRIBUTES: &[&str] = &[
    "attributeName",
    "attributeType",
    "baseFrequency",
    "baseProfile",
    "calcMode",
    "clipPathUnits",
    "diffuseConstant",
    "edgeMode",
    "filterUnits",
    "glyphRef",
    "gradientTransform",
    "gradientUnits",
    "kernelMatrix",
    "kernelUnitLength",
    "keyPoints",
    "keySplines",
    "keyTimes",
    "lengthAdjust",
    "limitingConeAngle",
    "markerHeight",
    "markerUnits",
    "markerWidth",
    "maskContentUnits",
    "maskUnits",
    "numOctaves",
    "pathLength",
    "patternContentUnits",
    "patternTransform",
    "patternUnits",
    "pointsAtX",
    "pointsAtY",
    "pointsAtZ",
    "preserveAlpha",
    "preserveAspectRatio",
    "primitiveUnits",
    "refX",
    "refY",
    "repeatCount",
    "repeatDur",
    "requiredExtensions",
    "requiredFeatures",
    "specularConstant",
    "specularExponent",
    "spreadMethod",
    "startOffset",
    "stdDeviation",
    "stitchTiles",
    "surfaceScale",
    "systemLanguage",
    "tableValues",
    "targetX",
    "targetY",
    "textLength",
    "viewBox",
    "viewTarget",
    "xChannelSelector",
    "yChannelSelector",
    "zoomAndPan",
];

/// Start tags that can't be part of a drawing or a formula: it ends before
/// them.
pub fn breaks_out(tag: Tag, attrs: &[(String, String)]) -> bool {
    use Tag::*;
    let looks = |(n, _): &(String, String)| matches!(n.as_str(), "color" | "face" | "size");
    match tag {
        Font => attrs.iter().any(looks),
        B | Big | Blockquote | Body | Br | Center | Code | Dd | Div | Dl | Dt | Em | Embed
        | Head | Hr | I | Img | Li | Listing | Menu | Meta | Nobr | Ol | P | Pre | Ruby | S
        | Small | Span | Strong | Strike | Sub | Sup | Table | Tt | U | Ul | Var => true,
        _ => tag.is_heading(),
    }
}

/// Formula elements whose text is ordinary text of the page.
pub fn math_text(tag: Tag) -> bool {
    use Tag::*;
    matches!(tag, Mi | Mn | Mo | Ms | Mtext)
}

/// Elements with ordinary HTML inside.
pub fn holds_html(ns: Ns, tag: Tag, encoding: Option<&str>) -> bool {
    let html = |e: &str| {
        e.eq_ignore_ascii_case("text/html") || e.eq_ignore_ascii_case("application/xhtml+xml")
    };
    match ns {
        Ns::Svg => matches!(tag, Tag::Foreignobject | Tag::Desc | Tag::Title),
        Ns::MathMl => tag == Tag::AnnotationXml && encoding.is_some_and(html),
        Ns::Html => false,
    }
}
