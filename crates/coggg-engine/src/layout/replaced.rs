//! Sizing of replaced elements (`<img>`).
//!
//! Inputs, in priority order: a width imposed by a flex container, the CSS
//! `width`/`height` properties, the HTML `width`/`height` attributes
//! (presentational hints, so any CSS value beats them), the image's
//! intrinsic size and aspect ratio, and finally `max-width`. When only one
//! dimension is given, the other follows the intrinsic aspect ratio. Every
//! decision is written down in [`ImageLayoutInfo::steps`] for the inspector.

use super::Ctx;
use crate::dom::NodeId;
use crate::image::{ImageStatus, RgbaImage};
use crate::style::{fmt_size, format_px as px, Property, Size, Source};
use std::sync::Arc;

/// `viewBox="x y w h"` of an `<svg>`: its width and height.
pub fn view_box(el: Option<&crate::dom::ElementData>) -> Option<(f32, f32)> {
    let v = el?.attr("viewbox")?;
    let n = v.split([' ', ',', '\t', '\n']).filter(|s| !s.is_empty());
    let n: Vec<f32> = n.map(|s| s.parse().ok()).collect::<Option<_>>()?;
    match n[..] {
        [_, _, w, h] if w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite() => Some((w, h)),
        _ => None,
    }
}

/// What layout decided for one `<img>`, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageLayoutInfo {
    pub node: NodeId,
    /// `src` as written, and the resolved URL.
    pub src: String,
    pub url: Option<String>,
    /// Load status in words, e.g. `loaded PNG, 64×64 px, 1.2 KB`.
    pub status: String,
    pub loaded: bool,
    /// Why the image is not shown, when it is not.
    pub failure: Option<String>,
    /// Intrinsic size in image pixels, when decoded.
    pub intrinsic: Option<(u32, u32)>,
    pub attr_width: Option<String>,
    pub attr_height: Option<String>,
    /// Content-box size used for layout and painting (CSS px).
    pub width: f32,
    pub height: f32,
    pub width_source: String,
    pub height_source: String,
    pub steps: Vec<String>,
    /// Alt text drawn in the fallback box, when the image is not shown.
    pub fallback_text: Option<String>,
    /// Decoded pixels for painting.
    pub pixels: Option<Arc<RgbaImage>>,
    /// An `<iframe>`: a page of its own is shown there.
    pub frame: bool,
    /// A film or sound: its captions and controls are drawn over it.
    pub controls: bool,
    /// For a form control: what to draw in it.
    pub control: Option<Box<super::ControlPaint>>,
}

/// Elements in whose place something else is shown.
pub fn is_replaced(tag: &str) -> bool {
    matches!(tag, "img" | "svg" | "canvas" | "iframe" | "video" | "audio")
}

/// Parse an HTML dimension attribute (`120`, `120px`, `50%`).
pub fn parse_dimension_attr(value: &str) -> Option<Size> {
    let s = value.trim();
    let end = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(s.len());
    let n: f32 = s[..end].parse().ok()?;
    if !n.is_finite() || n < 0.0 {
        return None;
    }
    let rest = s[end..].trim();
    if rest.starts_with('%') {
        Some(Size::Percent(n))
    } else {
        Some(Size::Px(n))
    }
}

fn describe_size(s: &Size) -> String {
    fmt_size(s, "auto")
}

fn kb(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{:.1} KB", bytes as f32 / 1024.0)
    }
}

/// The size of a `<canvas>` in its own pixels.
pub fn canvas_size(doc: &crate::dom::Document, node: NodeId) -> (u32, u32) {
    let side = |name: &str, usual: u32| {
        let v = doc.element(node).and_then(|e| e.attr(name));
        let v = v.map(|v| v.trim().trim_start_matches('+'));
        let digits = v.map(|v| v.split(|c: char| !c.is_ascii_digit()).next().unwrap_or(""));
        digits.and_then(|d| d.parse().ok()).unwrap_or(usual)
    };
    (side("width", 300), side("height", 150))
}

/// A canvas, a frame or a film: always there, whatever it shows.
type Shown = (
    String,
    bool,
    Option<String>,
    Option<(u32, u32)>,
    Option<Arc<RgbaImage>>,
);

fn shows_itself(ctx: &Ctx, node: NodeId) -> Option<Shown> {
    let live = ctx.doc.canvases.get(&node);
    let pixels = live.map(|l| Arc::new(l.image()));
    match ctx.doc.tag(node) {
        Some("canvas") => {
            let size = canvas_size(ctx.doc, node);
            let status = match live {
                Some(_) => format!("drawn on by a script, {}×{} px", size.0, size.1),
                None => format!("nothing drawn yet, {}×{} px", size.0, size.1),
            };
            Some((status, true, None, Some(size), pixels))
        }
        Some("iframe") => Some(("shows a page of its own".into(), true, None, None, None)),
        Some("audio") => Some(("the controls of a sound".into(), true, None, None, None)),
        Some("video") => {
            let film = ctx.doc.films.get(&node);
            let size = film.and_then(|f| f.size);
            // The poster is there until the film begins.
            if film.is_none_or(|f| !f.begun) {
                if let Some(ImageStatus::Loaded(img)) = ctx.images.get(node).map(|e| &e.status) {
                    let size = size.unwrap_or(img.css_size());
                    let status = format!("shows its poster, {}×{} px", size.0, size.1);
                    return Some((status, true, None, Some(size), Some(img.clone())));
                }
            }
            let status = match size {
                Some((w, h)) => format!("a film, {w}×{h} px"),
                None => "a film that isn't loaded".to_string(),
            };
            let screen = film.map(|f| Arc::new(f.screen.image()));
            Some((status, true, None, size, screen))
        }
        _ => None,
    }
}

/// Size the image `node`. `cb_width` is the containing block's width (None
/// while measuring max-content, when percentages count as auto).
/// `forced_width` is a width imposed by a flex container.
pub(crate) fn size_image(
    ctx: &Ctx,
    node: NodeId,
    cb_width: Option<f32>,
    forced_width: Option<f32>,
) -> ImageLayoutInfo {
    let st = ctx.style(node);
    let sz = st.sizes(cb_width.unwrap_or(0.0));
    let el = ctx.doc.element(node);
    let attr = |n: &str| el.and_then(|e| e.attr(n)).map(str::to_string);
    // An inline <svg>: its width and height attributes already count as
    // CSS, and nothing is shown in its place when it can't be drawn.
    let svg = ctx.doc.tag(node) == Some("svg");
    let canvas = ctx.doc.tag(node) == Some("canvas");
    let frame = ctx.doc.tag(node) == Some("iframe");
    let sound = ctx.doc.tag(node) == Some("audio");
    let film = sound || ctx.doc.tag(node) == Some("video");
    let src = if svg {
        "inline <svg>".to_string()
    } else if canvas {
        "<canvas>".to_string()
    } else {
        attr("src").unwrap_or_default()
    };
    let alt = if svg || canvas || frame || film {
        Some(String::new())
    } else {
        attr("alt")
    };
    // A canvas's attributes say how many pixels it has, not how large it is.
    let sized = !svg && !canvas && !sound;
    let attr_width = attr("width").filter(|_| sized);
    let attr_height = attr("height").filter(|_| sized);
    let entry = ctx.images.get(node);
    // An author `width: auto` or `height: auto` still beats the attribute,
    // as in browsers, so "declared" matters, not just the value.
    let declared = |p: Property| {
        ctx.styles
            .node(node)
            .map(|n| matches!(n.source(p), Source::Declared(_)))
            .unwrap_or(false)
    };
    let css_w = declared(Property::Width);
    let css_h = declared(Property::Height);

    let own = shows_itself(ctx, node);
    let (status, loaded, failure, mut intrinsic, pixels) = match entry.map(|e| &e.status) {
        _ if own.is_some() => own.unwrap_or_default(),
        Some(ImageStatus::Loaded(img)) => (
            format!(
                "loaded {}, {}×{} px, {}{}{}",
                img.format.name(),
                img.css_size().0,
                img.css_size().1,
                kb(img.encoded_bytes),
                if img.has_alpha {
                    ", has transparency"
                } else {
                    ""
                },
                if img.is_animated() {
                    format!(", animated ({} frames)", img.frames.len())
                } else {
                    String::new()
                }
            ),
            true,
            None,
            Some(ctx.images.natural_size(node, img)),
            Some(img.clone()),
        ),
        Some(ImageStatus::Pending) => (
            "loading".to_string(),
            false,
            Some("still loading".to_string()),
            None,
            None,
        ),
        Some(ImageStatus::Failed(why)) => (
            format!("failed: {why}"),
            false,
            Some(why.clone()),
            None,
            None,
        ),
        None => (
            "not loaded (no image data was given to the engine)".to_string(),
            false,
            Some("not loaded".to_string()),
            None,
            None,
        ),
    };

    let c = st.contained();
    if c.width && c.height {
        let own = |v: Option<f32>| v.unwrap_or(0.0).round() as u32;
        intrinsic = Some((own(c.own.0), own(c.own.1)));
    }

    let mut steps = Vec::new();
    let attr_w = attr_width.as_deref().and_then(parse_dimension_attr);
    let attr_h = attr_height.as_deref().and_then(parse_dimension_attr);
    if attr_width.is_some() && attr_w.is_none() {
        steps.push(format!(
            "width=\"{}\" is not a valid dimension and is ignored",
            attr_width.as_deref().unwrap_or("")
        ));
    }
    if attr_height.is_some() && attr_h.is_none() {
        steps.push(format!(
            "height=\"{}\" is not a valid dimension and is ignored",
            attr_height.as_deref().unwrap_or("")
        ));
    }

    // Width input.
    let resolve_pct = |p: f32, what: &str| -> (Option<f32>, String) {
        match cb_width {
            Some(cb) => (
                Some(p / 100.0 * cb),
                format!("{what} {p}% of the containing block's {}", px(cb)),
            ),
            None => (
                None,
                format!("{what} {p}% counts as auto while measuring content size"),
            ),
        }
    };
    let (mut w, mut w_src): (Option<f32>, String) = if let Some(f) = forced_width {
        (Some(f), format!("set by the flex container ({})", px(f)))
    } else {
        match &sz.width {
            Size::Px(v) => (Some(*v), format!("CSS width ({})", px(*v))),
            Size::Percent(p) => resolve_pct(*p, "CSS width"),
            Size::Calc(..) | Size::Math(_) => {
                let css = describe_size(&sz.width);
                match cb_width {
                    Some(cb) => (
                        sz.width.resolve_size(cb),
                        format!("CSS width {css} of {}", px(cb)),
                    ),
                    None => (
                        None,
                        format!("{css} counts as auto while measuring content size"),
                    ),
                }
            }
            Size::Key(_) | Size::FitIn(_) => (None, String::new()),
            Size::Auto if css_w => (None, String::new()),
            Size::Auto => match attr_w {
                Some(Size::Px(v)) => (Some(v), format!("HTML width attribute ({})", px(v))),
                Some(Size::Percent(p)) => resolve_pct(p, "HTML width attribute"),
                _ => (None, String::new()),
            },
        }
    };
    if forced_width.is_some() && attr_w.is_some() {
        steps.push("The flex container's width overrides the HTML width attribute".into());
    } else if css_w && attr_w.is_some() {
        steps.push(format!(
            "The CSS width ({}) overrides the HTML width attribute",
            if sz.width == Size::Auto {
                "auto".to_string()
            } else {
                describe_size(&sz.width)
            }
        ));
    }

    // Height input. Percentage heights need a containing block whose height
    // doesn't depend on its content; otherwise they count as auto.
    let (h_given, h_src_given): (Option<f32>, String) = match &sz.height {
        Size::Px(v) => (Some(*v), format!("CSS height ({})", px(*v))),
        s if ctx.known_height(s).is_some() => (
            ctx.known_height(s),
            format!("CSS height ({})", describe_size(s)),
        ),
        Size::Percent(_) | Size::Calc(..) | Size::Math(_) => {
            let p = describe_size(&sz.height);
            steps.push(format!(
                "CSS height {p} is ignored: the containing block's height is auto"
            ));
            match attr_h {
                Some(Size::Px(v)) => (Some(v), format!("HTML height attribute ({})", px(v))),
                _ => (None, String::new()),
            }
        }
        Size::Key(_) | Size::FitIn(_) => (None, String::new()),
        Size::Auto if css_h => (None, String::new()),
        Size::Auto => match attr_h {
            Some(Size::Px(v)) => (Some(v), format!("HTML height attribute ({})", px(v))),
            _ => (None, String::new()),
        },
    };
    if css_h && attr_h.is_some() {
        steps.push(format!(
            "The CSS height ({}) overrides the HTML height attribute",
            if sz.height == Size::Auto {
                "auto".to_string()
            } else {
                describe_size(&sz.height)
            }
        ));
    }

    // Aspect ratio: intrinsic, or from both attributes while not loaded.
    // That of a drawing is the one of its view box. (Its pixels follow from
    // the layout, not the other way round.)
    let view = if svg { view_box(el) } else { None };
    let intrinsic = intrinsic.filter(|_| !svg);
    let ratio: Option<(f32, String)> = match intrinsic {
        _ if svg => view.map(|(w, h)| (w / h, format!("the view box's aspect ratio {w}:{h}"))),
        Some((iw, ih)) if ih > 0 && iw > 0 => Some((
            iw as f32 / ih as f32,
            format!("intrinsic aspect ratio {iw}:{ih}"),
        )),
        _ => match (attr_w, attr_h) {
            _ if frame => None,
            (Some(Size::Px(aw)), Some(Size::Px(ah))) if ah > 0.0 && aw > 0.0 => Some((
                aw / ah,
                format!(
                    "aspect ratio from the width and height attributes ({}:{})",
                    aw, ah
                ),
            )),
            _ => None,
        },
    };

    // `aspect-ratio` replaces the image's own ratio, except in its `auto`
    // form, where it only stands in until the image is known.
    let ratio = match st.aspect_ratio {
        Some(r) if !r.auto || ratio.is_none() => {
            Some((r.ratio, format!("aspect-ratio ({})", r.css())))
        }
        _ => ratio,
    };
    // A drawing with a view box but no size fills the space there is.
    if view.is_some() && w.is_none() && h_given.is_none() {
        w = Some(cb_width.unwrap_or(300.0));
        w_src = "auto: a drawing without a size fills the space available".into();
    }

    let mut h = h_given;
    let mut h_src = h_src_given.clone();
    // Whether the width is set, rather than following from the image.
    let w_given = w.is_some();
    let what = match ctx.doc.tag(node) {
        Some("svg") => "drawings",
        Some("video") => "films",
        Some("audio") => "sounds",
        _ => "frames",
    };
    let (usual_w, usual_h) = match sound {
        true => crate::film::SOUND_SIZE,
        false => (300.0, 150.0),
    };
    if (frame || svg || film) && w.is_none() && ratio.is_none() {
        w = Some(usual_w);
        w_src = format!("auto: {what} are {} wide", px(usual_w));
    }
    if (frame || svg || film) && h.is_none() && ratio.is_none() {
        h = Some(usual_h);
        h_src = format!("auto: {what} are {} tall", px(usual_h));
    }
    match (w, h, &ratio) {
        (Some(_), Some(_), _) => {
            if let (Some((r, _)), Some(wv), Some(hv)) = (&ratio, w, h) {
                if intrinsic.is_some() && (wv / hv - r).abs() > 0.02 {
                    steps.push("Both dimensions are set, so the image is scaled to them without keeping its aspect ratio".into());
                }
            }
        }
        (Some(wv), None, Some((r, why))) => {
            h = Some(wv / r);
            h_src = format!("auto: width {} ÷ {why}", px(wv));
        }
        (None, Some(hv), Some((r, why))) => {
            w = Some(hv * r);
            w_src = format!("auto: height {} × {why}", px(hv));
        }
        (None, None, _) => {
            if let Some((iw, ih)) = intrinsic {
                w = Some(iw as f32);
                h = Some(ih as f32);
                w_src = format!("intrinsic width ({iw}px)");
                h_src = format!("intrinsic height ({ih}px)");
            }
        }
        _ => {}
    }

    // max-width clamps the width; an auto height follows the ratio.
    if let (Some(wv), Some(mx)) = (
        w,
        sz.max_width.resolve_size(cb_width.unwrap_or(f32::INFINITY)),
    ) {
        if mx.is_finite() && wv > mx {
            let why = match sz.max_width {
                Size::Percent(p) => format!("max-width {p}% ({})", px(mx)),
                _ => format!("max-width ({})", px(mx)),
            };
            steps.push(format!(
                "{why} clamps the width from {} to {}",
                px(wv),
                px(mx)
            ));
            w = Some(mx);
            w_src = format!("{why}, clamped from {}", px(wv));
            if h_given.is_none() {
                if let Some((r, why_r)) = &ratio {
                    h = Some(mx / r);
                    h_src = format!("auto: clamped width {} ÷ {why_r}", px(mx));
                }
            } else {
                steps.push(
                    "The height is fixed, so clamping the width changes the aspect ratio".into(),
                );
            }
        }
    }

    // max-height, then min-width and min-height; a side that is auto follows
    // the ratio, within its own limits.
    let around = cb_width.unwrap_or(f32::INFINITY);
    let finite = |s: &Size| s.resolve_size(around).filter(|v| v.is_finite());
    let (min_w, max_w) = (finite(&sz.min_width), finite(&sz.max_width));
    let (min_h, max_h) = (
        ctx.known_height(&sz.min_height),
        ctx.known_height(&sz.max_height),
    );
    if let (Some(wv), Some(hv)) = (w, h) {
        let (mut nw, mut nh) = (wv, hv);
        let r = ratio.as_ref().map(|r| r.0);
        let free_w = !w_given;
        if let Some(m) = max_h.filter(|m| nh > *m) {
            nh = m;
            if let (Some(r), true) = (r, free_w) {
                nw = m * r;
            }
        }
        if let Some(m) = min_w.filter(|m| nw < *m) {
            nw = m;
            if let (Some(r), true) = (r, h_given.is_none()) {
                nh = max_h.map_or(m / r, |x| x.min(m / r));
            }
        }
        if let Some(m) = min_h.filter(|m| nh < *m) {
            nh = m;
            if let (Some(r), true) = (r, free_w) {
                nw = max_w.map_or(m * r, |x| x.min(m * r));
            }
        }
        if (nw, nh) != (wv, hv) {
            let why = "within min-width, min-height and max-height";
            steps.push(format!(
                "{} × {} becomes {} × {} to stay {why}",
                px(wv),
                px(hv),
                px(nw),
                px(nh)
            ));
            if nw != wv {
                w_src = format!("{why}, from {}", px(wv));
            }
            if nh != hv {
                h_src = format!("{why}, from {}", px(hv));
            }
            (w, h) = (Some(nw), Some(nh));
        }
    }

    // Fallback when the image is not shown.
    let mut fallback_text = None;
    if !loaded {
        let text = match alt.as_deref() {
            Some(a) => a.trim().to_string(),
            None => "image".to_string(),
        };
        if alt.as_deref().map(str::trim) == Some("") {
            steps.push(
                "alt=\"\" marks the image as decorative, so nothing is shown in its place".into(),
            );
        } else {
            fallback_text = Some(text.clone());
        }
        let font = ctx.font(node);
        let tw = if text.is_empty() || fallback_text.is_none() {
            0.0
        } else {
            ctx.measurer.width(&text, &font) + 8.0
        };
        let th = if fallback_text.is_none() {
            0.0
        } else {
            st.line_height_px().max(font.size) + 4.0
        };
        match (w, h) {
            (Some(_), Some(_)) => {
                steps.push("The image is not shown, so its reserved box shows the alt text".into())
            }
            (Some(_), None) => {
                h = Some(th);
                h_src = "fallback: one line of alt text (no aspect ratio is known)".into();
            }
            (None, Some(_)) => {
                w = Some(tw);
                w_src = "fallback: the width of the alt text (no aspect ratio is known)".into();
            }
            (None, None) => {
                w = Some(tw);
                h = Some(th);
                w_src = "fallback: the width of the alt text".into();
                h_src = "fallback: one line of alt text".into();
            }
        }
    }

    let width = w.unwrap_or(0.0).max(0.0);
    let height = h.unwrap_or(0.0).max(0.0);
    ImageLayoutInfo {
        node,
        src,
        url: entry.and_then(|e| e.url.clone()),
        status,
        loaded,
        failure,
        intrinsic,
        attr_width,
        attr_height,
        width,
        height,
        width_source: w_src,
        height_source: h_src,
        steps,
        fallback_text,
        pixels,
        frame,
        controls: film,
        control: None,
    }
}
