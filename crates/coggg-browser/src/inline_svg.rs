//! Inline `<svg>` elements (2.1): each outermost `<svg>` in the page is
//! written out as a stand-alone SVG file and drawn by the same rasterizer
//! as SVG images, then handed to the engine as an already loaded image.
//!
//! What the page's CSS says about `color`, `fill` and `stroke` is carried
//! over, as are symbols and gradients defined in another `<svg>` of the
//! page (`<use href="#id">`, `url(#id)`). Scripts, event handlers, links to
//! other files, embedded pictures and HTML inside the drawing are left out.

use crate::images::{decode_svg, ImageLimits, SVG_DENSITY};
use coggg_engine::css::values::Color;
use coggg_engine::dom::{Document, NodeData, NodeId};
use coggg_engine::image::{ImageEntry, ImageSet, ImageStatus};
use coggg_engine::layout::view_box;
use coggg_engine::style::{Property, Size, Source, Styles, SvgPaint};
use coggg_engine::Rendering;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Most distinct drawings rasterized per page.
const MAX_DRAWINGS: usize = 400;
/// Most pixels all of a page's drawings may take.
const MAX_PIXELS: u64 = 16_000_000;
/// Longest markup accepted for one drawing.
const MAX_MARKUP: usize = 4 * 1024 * 1024;
/// Deepest nesting written out.
const MAX_NESTING: usize = 60;
/// Most definitions pulled in from elsewhere in the page.
const MAX_REFERENCES: usize = 64;
/// Longest side a drawing without a size of its own is rasterized at.
const UNSIZED: (f32, f32) = (128.0, 1024.0);

/// Of the page's CSS, what is written out as an attribute of the same name.
const DRAWN: &[Property] = &[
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
];

/// Left out of the written file.
const SKIPPED: &[&str] = &[
    "script",
    "foreignobject",
    "image",
    "iframe",
    "audio",
    "video",
    "animate",
    "animatemotion",
    "animatetransform",
    "set",
    "title",
    "desc",
    "metadata",
];

/// SVG names are case-sensitive, but the HTML parser lowercases them.
fn element_name(lower: &str) -> &str {
    match lower {
        "clippath" => "clipPath",
        "fegaussianblur" => "feGaussianBlur",
        "fecolormatrix" => "feColorMatrix",
        "fecomponenttransfer" => "feComponentTransfer",
        "fecomposite" => "feComposite",
        "feblend" => "feBlend",
        "fedropshadow" => "feDropShadow",
        "feflood" => "feFlood",
        "fefunca" => "feFuncA",
        "fefuncb" => "feFuncB",
        "fefuncg" => "feFuncG",
        "fefuncr" => "feFuncR",
        "femerge" => "feMerge",
        "femergenode" => "feMergeNode",
        "femorphology" => "feMorphology",
        "feoffset" => "feOffset",
        "lineargradient" => "linearGradient",
        "radialgradient" => "radialGradient",
        "textpath" => "textPath",
        other => other,
    }
}

fn attribute_name(lower: &str) -> &str {
    match lower {
        "viewbox" => "viewBox",
        "preserveaspectratio" => "preserveAspectRatio",
        "gradientunits" => "gradientUnits",
        "gradienttransform" => "gradientTransform",
        "spreadmethod" => "spreadMethod",
        "patternunits" => "patternUnits",
        "patterncontentunits" => "patternContentUnits",
        "patterntransform" => "patternTransform",
        "clippathunits" => "clipPathUnits",
        "maskunits" => "maskUnits",
        "maskcontentunits" => "maskContentUnits",
        "markerheight" => "markerHeight",
        "markerwidth" => "markerWidth",
        "markerunits" => "markerUnits",
        "refx" => "refX",
        "refy" => "refY",
        "pathlength" => "pathLength",
        "filterunits" => "filterUnits",
        "primitiveunits" => "primitiveUnits",
        "stddeviation" => "stdDeviation",
        "tablevalues" => "tableValues",
        other => other,
    }
}

fn valid_name(n: &str) -> bool {
    n.starts_with(|c: char| c.is_ascii_alphabetic())
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Text or an attribute value, escaped for XML; characters XML 1.0 forbids
/// are dropped.
fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || matches!(c as u32, 0xFFFE | 0xFFFF) => {}
            c => out.push(c),
        }
    }
}

fn css_color(c: Color) -> String {
    if c.a == 255 {
        format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
    } else {
        format!("rgba({},{},{},{:.3})", c.r, c.g, c.b, c.a as f32 / 255.0)
    }
}

fn paint_text(p: SvgPaint) -> String {
    match p {
        SvgPaint::None => "none".into(),
        SvgPaint::CurrentColor => "currentColor".into(),
        SvgPaint::Color(c) => css_color(c),
    }
}

/// The size to rasterize at, in CSS pixels: the CSS or attribute size when
/// it is a fixed one, else what the layout has made of it, and before there
/// is one, the view box within reason.
fn raster_size(
    doc: &Document,
    styles: &Styles,
    node: NodeId,
    laid: Option<&(f32, f32)>,
) -> (f32, f32) {
    let vb = view_box(doc.element(node));
    let st = styles.get(node);
    let px = |s: Option<&Size>| match s {
        Some(Size::Px(v)) if *v > 0.0 => Some(*v),
        _ => None,
    };
    let (w, h) = (px(st.map(|s| &s.width)), px(st.map(|s| &s.height)));
    match (w, h, vb) {
        _ if laid.is_some() => *laid.unwrap_or(&(300.0, 150.0)),
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some((vw, vh))) => (w, w * vh / vw),
        (None, Some(h), Some((vw, vh))) => (h * vw / vh, h),
        (Some(w), None, None) => (w, 150.0),
        (None, Some(h), None) => (300.0, h),
        (None, None, None) => (300.0, 150.0),
        (None, None, Some((vw, vh))) => {
            let long = vw.max(vh);
            let k = long.clamp(UNSIZED.0, UNSIZED.1) / long;
            (vw * k, vh * k)
        }
    }
}

/// Width times height from which on a drawing is a large one.
const LARGE: f32 = 256.0 * 256.0;

/// How many pixels to draw for each CSS pixel. A large drawing costs much,
/// and may change with each frame: it gets as many as the window shows, if
/// nothing makes it larger. `ratio` is the window's.
fn density(doc: &Document, styles: &Styles, node: NodeId, size: (f32, f32), ratio: f32) -> u32 {
    let moves = |n: NodeId| {
        let v = styles.get(n).and_then(|s| s.visual.as_ref());
        v.is_some_and(|v| v.moves())
    };
    let mut at = Some(node);
    while let Some(n) = at.filter(|n| !moves(*n)) {
        at = doc.flat_parent(n);
    }
    let small = size.0 * size.1 < LARGE;
    let most = ImageLimits::default();
    let (w, h) = (size.0.ceil() * 2.0, size.1.ceil() * 2.0);
    let fits = w.max(h) <= most.max_dimension as f32 && w * h <= most.max_pixels as f32;
    if fits && (small || ratio > 1.0 || at.is_some()) {
        SVG_DENSITY
    } else {
        1
    }
}

struct Writer<'a> {
    doc: &'a Document,
    styles: &'a Styles,
    out: String,
    /// Ids written so far, and ids something referred to.
    written: HashSet<String>,
    wanted: Vec<String>,
    /// The size of the drawing in its own units.
    room: (f32, f32),
    /// The shapes of the letters of each text.
    letters: HashMap<NodeId, String>,
}

impl Writer<'_> {
    fn want(&mut self, id: &str) {
        let id = id.trim().trim_matches(['"', '\'']);
        if !id.is_empty() && !self.wanted.iter().any(|w| w == id) {
            self.wanted.push(id.to_string());
        }
    }

    /// Note every `url(#id)` in an attribute value.
    fn note_urls(&mut self, value: &str) {
        for part in value.split("url(").skip(1) {
            let target = part.split(')').next().unwrap_or("").trim();
            if let Some(id) = target.trim_matches(['"', '\'']).strip_prefix('#') {
                self.want(id);
            }
        }
    }

    fn element(&mut self, node: NodeId, root_size: Option<(f32, f32)>, depth: usize) {
        let Some(el) = self.doc.element(node) else {
            return;
        };
        let tag = el.tag.as_str();
        if depth > MAX_NESTING
            || self.out.len() > MAX_MARKUP
            || SKIPPED.contains(&tag)
            || !valid_name(tag)
        {
            return;
        }
        let ns = self.styles.node(node);
        // `display: none` on a shape hides it; definitions are never drawn
        // where they stand, and the root's own display is layout's business.
        if root_size.is_none()
            && ns.is_some_and(|n| {
                n.computed.display == coggg_engine::style::Display::None
                    && matches!(n.source(Property::Display), Source::Declared(_))
            })
            && !matches!(tag, "style" | "defs" | "symbol")
        {
            return;
        }
        let written = matches!(tag, "text" | "tspan" | "textpath");
        if tag == "text" {
            self.letters = crate::svg_text::shapes(self.doc, self.styles, node);
        }
        let name = if written { "g" } else { element_name(tag) };
        self.out.push('<');
        self.out.push_str(name);
        // What the page's CSS sets beats the presentation attributes.
        let mut over: Vec<(&str, String)> = Vec::new();
        if let Some(n) = ns {
            let declared = |p| matches!(n.source(p), Source::Declared(_));
            let c = &n.computed;
            // Animated values are nobody's declaration.
            let moving = n.base.as_deref();
            let animated = |p: Property| {
                moving.is_some_and(|b| {
                    let text = |c| coggg_engine::style::computed_text(p, c);
                    text(b) != text(c)
                })
            };
            let declared = |p: Property| declared(p) || animated(p);
            for prop in DRAWN {
                if declared(*prop) {
                    let v = c.drawn_text(*prop).unwrap_or(prop.initial_text());
                    over.push((prop.name(), v.to_string()));
                }
            }
            if let Some(v) = c
                .visual
                .as_ref()
                .filter(|v| root_size.is_none() && v.moves())
            {
                // Counted from the corner of the drawing, not of the shape.
                let (w, h) = self.room;
                let mut v = (**v).clone();
                if !declared(Property::TransformOrigin) {
                    v.origin = Some((Size::Px(0.0), Size::Px(0.0), 0.0));
                }
                let m = v.matrix(w, h).pressed().0;
                let l = [m[0], m[1], m[4], m[5], m[12], m[13]].map(|v| v.to_string());
                over.push(("transform", format!("matrix({})", l.join(" "))));
            } else if root_size.is_none() && declared(Property::Transform) {
                over.push(("transform", String::new()));
            }
            if root_size.is_none() && declared(Property::Opacity) {
                over.push(("opacity", c.opacity.to_string()));
            }
            if declared(Property::Visibility) {
                let v = if c.invisible { "hidden" } else { "visible" };
                over.push(("visibility", v.into()));
            }
            // Sizes are properties of these shapes, too.
            if root_size.is_none() && matches!(tag, "rect" | "image" | "foreignobject") {
                for (name, prop, size) in [
                    ("width", Property::Width, &c.width),
                    ("height", Property::Height, &c.height),
                ] {
                    match size {
                        Size::Px(v) if declared(prop) => over.push((name, v.to_string())),
                        Size::Percent(v) if declared(prop) => over.push((name, format!("{v}%"))),
                        _ => {}
                    }
                }
            }
            if declared(Property::FontSize) {
                over.push(("font-size", c.font_size.to_string()));
            }
            if declared(Property::FontWeight) {
                over.push(("font-weight", c.font_weight.to_string()));
            }
            for (attr, prop, value) in [
                ("fill", Property::Fill, paint_text(c.fill)),
                ("stroke", Property::Stroke, paint_text(c.stroke)),
                (
                    "stroke-width",
                    Property::StrokeWidth,
                    c.stroke_width.to_string(),
                ),
            ] {
                let inherited = root_size.is_some()
                    && el.attr(attr).is_none()
                    && matches!(n.source(prop), Source::Inherited { .. });
                if declared(prop) || inherited {
                    over.push((attr, value));
                }
            }
            if root_size.is_some() || declared(Property::Color) {
                over.push(("color", css_color(c.color)));
            }
        }
        if let Some((w, h)) = root_size {
            self.out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
            over.push(("width", format!("{w}")));
            over.push(("height", format!("{h}")));
        }
        let mut seen: HashSet<&str> = HashSet::new();
        for (raw, value) in &el.attrs {
            // `xlink:href` is written as plain `href`.
            let key = raw.strip_prefix("xlink:").unwrap_or(raw);
            if !valid_name(key)
                || key.starts_with("on")
                || key == "xmlns"
                // Never part of the picture; without them, equal icons
                // share one drawing.
                || key.starts_with("data-")
                || key.starts_with("aria-")
                || (key == "id" && root_size.is_some())
                || over.iter().any(|(n, _)| *n == key)
                || !seen.insert(key)
            {
                continue;
            }
            if written && matches!(key, "x" | "y" | "dx" | "dy" | "rotate" | "textlength") {
                continue;
            }
            if key == "href" {
                // Only references inside the page.
                let Some((page, id)) = value.trim().split_once('#') else {
                    continue;
                };
                if !page.is_empty() && page != self.doc.address {
                    continue;
                }
                self.want(id);
                self.attribute("href", &format!("#{id}"));
                continue;
            } else if key == "style" {
                let kept: Vec<&str> = value
                    .split(';')
                    .filter(|d| {
                        let p = d.split(':').next().unwrap_or("").trim();
                        !d.contains("var(") && !over.iter().any(|(n, _)| p.eq_ignore_ascii_case(n))
                    })
                    .collect();
                let kept = kept.join(";");
                self.note_urls(&kept);
                self.attribute("style", &kept);
                continue;
            } else {
                self.note_urls(value);
            }
            if key == "id" {
                self.written.insert(value.clone());
            }
            self.attribute(attribute_name(key), value);
        }
        for (n, v) in &over {
            self.attribute(n, v);
        }
        self.out.push('>');
        for &c in &self.doc.node(node).children {
            match &self.doc.node(c).data {
                NodeData::Text(_) if written => {
                    if let Some(d) = self.letters.remove(&c) {
                        self.out.push_str("<path d=\"");
                        self.out.push_str(&d);
                        self.out.push_str("\"/>");
                    }
                }
                NodeData::Text(t) => escape(t, &mut self.out),
                NodeData::Element(_) => self.element(c, None, depth + 1),
                _ => {}
            }
        }
        self.out.push_str("</");
        self.out.push_str(name);
        self.out.push('>');
    }

    fn attribute(&mut self, name: &str, value: &str) {
        self.out.push(' ');
        self.out.push_str(name);
        self.out.push_str("=\"");
        escape(value, &mut self.out);
        self.out.push('"');
    }
}

/// Write the `<svg>` element `node` as a stand-alone file of `size`.
fn markup(doc: &Document, styles: &Styles, node: NodeId, size: (f32, f32)) -> Option<String> {
    let room = view_box(doc.element(node)).unwrap_or(size);
    let mut w = Writer {
        doc,
        styles,
        room,
        out: String::new(),
        written: HashSet::new(),
        wanted: Vec::new(),
        letters: HashMap::new(),
    };
    w.element(node, Some(size), 0);
    // Definitions from other drawings in the page, and what they refer to.
    let end = "</svg>";
    if !w.out.ends_with(end) {
        return None;
    }
    w.out.truncate(w.out.len() - end.len());
    let mut i = 0;
    while i < w.wanted.len() && i < MAX_REFERENCES {
        let id = w.wanted[i].clone();
        i += 1;
        if w.written.contains(&id) {
            continue;
        }
        if let Some(n) = doc.get_element_by_id(&id) {
            // Never the drawing itself or something around it.
            if !doc.contains(n, node) {
                w.out.push_str("<defs>");
                w.element(n, None, 1);
                w.out.push_str("</defs>");
            }
        }
    }
    w.out.push_str(end);
    (w.out.len() <= MAX_MARKUP).then_some(w.out)
}

/// A drawing that is a file of its own, with its text as shapes. `None` when
/// it can't be read this way.
pub(crate) fn with_letters(text: &str, size: (f32, f32)) -> Option<String> {
    let doc = coggg_engine::html::xml::parse(text).ok()?.doc;
    let sheets = doc.find_all("style").into_iter().map(|n| {
        let css = doc.text_content(n);
        coggg_engine::css::parse_stylesheet(&css, coggg_engine::css::Origin::Author, "svg", None)
    });
    let sheets = sheets.collect();
    let s = coggg_engine::StyledDocument::new(doc, sheets);
    let root = s.doc.find_first("svg")?;
    // What was written stands, whatever this makes of it.
    let out = markup(&s.doc, &s.styles, root, size)?;
    out.contains("<path").then_some(out)
}

/// Rasterize every outermost inline `<svg>` of the page into `set`.
/// Drawings already in `old` (same markup and size) are reused.
///
/// Sizes that only the layout knows come from the set before, too: see
/// [`fit_inline_svgs`].
pub(crate) fn add_inline_svgs(
    doc: &Document,
    styles: &Styles,
    ratio: f32,
    old: &ImageSet,
    set: &mut ImageSet,
) {
    let limits = ImageLimits::default();
    let mut pixels = 0u64;
    for node in doc.find_shown("svg") {
        // An <svg> inside another is part of the outer drawing.
        let mut up = doc.parent(node);
        let nested = loop {
            match up {
                Some(p) if doc.tag(p) == Some("svg") => break true,
                Some(p) => up = doc.parent(p),
                None => break false,
            }
        };
        if nested {
            continue;
        }
        let laid = old.laid.get(&node);
        if let Some(l) = laid {
            set.laid.insert(node, *l);
        }
        let size = raster_size(doc, styles, node, laid);
        let status = match markup(doc, styles, node, size) {
            None => ImageStatus::Failed("the drawing is too large".into()),
            Some(text) => {
                let density = density(doc, styles, node, size, ratio);
                let mut h = DefaultHasher::new();
                (&text, density).hash(&mut h);
                let key = h.finish();
                let known = set
                    .drawings
                    .get(&key)
                    .or_else(|| old.drawings.get(&key))
                    .cloned();
                let fresh = !set.drawings.contains_key(&key);
                let status = known.unwrap_or_else(|| {
                    if set.drawings.len() >= MAX_DRAWINGS || pixels >= MAX_PIXELS {
                        return ImageStatus::Failed(
                            "the page's budget for inline drawings is used up".into(),
                        );
                    }
                    let drawn = crate::crash::guard("drawing an inline SVG", None, || {
                        decode_svg(text.as_bytes(), &limits, density)
                    });
                    match drawn {
                        Ok(Ok(img)) => ImageStatus::Loaded(Arc::new(img)),
                        Ok(Err(why)) => ImageStatus::Failed(why),
                        Err(c) => ImageStatus::Failed(format!(
                            "CoGgg hit a bug drawing this SVG ({})",
                            c.detail
                        )),
                    }
                });
                if fresh {
                    if let ImageStatus::Loaded(img) = &status {
                        pixels += img.width as u64 * img.height as u64;
                    }
                    set.drawings.insert(key, status.clone());
                }
                status
            }
        };
        set.insert(
            node,
            ImageEntry {
                src: "inline <svg>".into(),
                url: None,
                status,
            },
        );
    }
}

/// Draw those inline drawings again in which something is animated.
/// Returns whether there are any.
pub(crate) fn move_inline_svgs(
    doc: &Document,
    styles: &Styles,
    ratio: f32,
    set: &mut ImageSet,
) -> bool {
    let mut roots: Vec<NodeId> = Vec::new();
    {
        let motion = doc.motion.lock();
        for n in motion.anims.values().filter_map(|a| a.node) {
            let mut root = None;
            let mut up = doc.parent(n);
            while let Some(p) = up {
                if doc.tag(p) == Some("svg") {
                    root = Some(p);
                }
                up = doc.parent(p);
            }
            if let Some(r) = root.filter(|r| !roots.contains(r)) {
                roots.push(r);
            }
        }
    }
    let limits = ImageLimits::default();
    let mut any = false;
    for node in roots {
        let size = raster_size(doc, styles, node, set.laid.get(&node));
        let Some(text) = markup(doc, styles, node, size) else {
            continue;
        };
        let density = density(doc, styles, node, size, ratio);
        let drawn = crate::crash::guard("drawing an inline SVG", None, || {
            decode_svg(text.as_bytes(), &limits, density)
        });
        if let Ok(Ok(img)) = drawn {
            let entry = ImageEntry {
                src: "inline <svg>".into(),
                url: None,
                status: ImageStatus::Loaded(Arc::new(img)),
            };
            set.insert(node, entry);
            any = true;
        }
    }
    any
}

/// After a layout: drawings whose size was only a guess, and a wrong one,
/// are to be drawn again, and those with too few pixels for the window.
/// Returns whether there are any.
pub(crate) fn fit_inline_svgs(
    doc: &Document,
    styles: &Styles,
    ratio: f32,
    r: &Rendering,
    set: &mut ImageSet,
) -> bool {
    if set.drawings.is_empty() {
        return false;
    }
    let mut again = false;
    let mut all: Vec<(NodeId, (f32, f32))> = Vec::new();
    let mut note = |b: &coggg_engine::layout::LayoutBox| {
        if let Some(n) = b.node.filter(|n| doc.tag(*n) == Some("svg")) {
            all.push((n, (b.dims.content.width, b.dims.content.height)));
        }
        for f in b.lines.iter().flat_map(|l| &l.fragments) {
            let svg = doc.tag(f.source) == Some("svg");
            if let Some(r) = f.image_content.filter(|_| svg) {
                all.push((f.source, (r.width, r.height)));
            }
        }
    };
    if let Some(root) = &r.layout.root {
        root.walk(&mut note);
    }
    for (n, (w, h)) in all {
        let was = raster_size(doc, styles, n, set.laid.get(&n));
        if let Some(ImageStatus::Loaded(img)) = set.get(n).map(|e| &e.status) {
            again |= img.density < density(doc, styles, n, was, ratio);
        }
        let off = |a: f32, b: f32| (a - b).abs() > 0.5;
        if w < 1.0 || h < 1.0 || !off(was.0, w) && !off(was.1, h) {
            continue;
        }
        // A picture of the right shape that is large enough will do.
        let shape = (was.0 / was.1) / (w / h);
        let known = view_box(doc.element(n)).is_some() && (0.99..1.01).contains(&shape);
        if known && was.0 >= w && was.0 <= 4.0 * w.max(32.0) {
            continue;
        }
        set.laid.insert(n, (w, h));
        again = true;
    }
    again
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_file_with_text() {
        let t = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"96\" height=\"20\"><title>b: p</title><g fill=\"#fff\" text-anchor=\"middle\" font-size=\"110\"><text x=\"195\" y=\"150\" fill=\"#010101\" transform=\"scale(.1)\">hi</text></g></svg>";
        let out = super::with_letters(t, (96.0, 20.0)).expect("it can be read");
        assert!(out.contains("<g") && out.contains("<path d=\"M"), "{out}");
        assert!(
            resvg::usvg::Tree::from_str(&out, &Default::default()).is_ok(),
            "{out}"
        );
    }
}
