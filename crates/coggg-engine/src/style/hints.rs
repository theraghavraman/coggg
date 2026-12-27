//! Presentational hints: HTML attributes that browsers turn into CSS
//! (`bgcolor`, `cellpadding`, `<font color>`, `align`, …), following the
//! HTML standard's rendering section. Each hint becomes a declaration in its
//! own "attribute" sheet that ranks below every author rule, so any CSS on
//! the page overrides it, and the inspector can name the attribute that a
//! value came from.

use crate::css::values::parse_color;
use crate::dom::{Document, NodeId};
use crate::layout::parse_dimension_attr;
use crate::style::Size;

/// One attribute's hints: a label for the inspector (`cellpadding="4" on
/// <table>`) and the declarations it produces.
pub struct Hint {
    pub label: String,
    pub declarations: Vec<(&'static str, String)>,
}

fn dim(v: &str, ignore_zero: bool) -> Option<String> {
    match parse_dimension_attr(v)? {
        Size::Px(p) if ignore_zero && p == 0.0 => None,
        Size::Px(p) => Some(format!("{p}px")),
        Size::Percent(p) if ignore_zero && p == 0.0 => None,
        Size::Percent(p) => Some(format!("{p}%")),
        _ => None,
    }
}

/// A non-negative integer attribute (`border`, `cellpadding`, …), parsed the
/// way HTML's "rules for parsing non-negative integers" do: leading digits
/// count, the rest is ignored.
fn non_negative(v: &str) -> Option<u32> {
    let digits: String = v
        .trim()
        .trim_start_matches('+')
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

/// Legacy colour attribute value (`#ff6600`, `ff6600`, `red`).
fn legacy_color(v: &str) -> Option<String> {
    let t = v.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("transparent") {
        return None;
    }
    if parse_color(&t.to_ascii_lowercase()).is_some() {
        return Some(t.to_string());
    }
    let hex = t.trim_start_matches('#');
    if matches!(hex.len(), 3 | 6) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(format!("#{hex}"));
    }
    None
}

/// Whether the first letter of an element that has a direction is written
/// from right to left (`dir="auto"`).
fn reads_rtl(doc: &Document, id: NodeId) -> bool {
    let first = |t: &str| {
        let strong = t.chars().find(|c| c.is_alphabetic());
        strong.map(crate::shape::is_rtl)
    };
    if let Some(e) = doc.element(id).filter(|e| e.tag == "input") {
        return first(e.attr("value").unwrap_or("")).unwrap_or(false);
    }
    let mut todo = vec![id];
    while let Some(n) = todo.pop() {
        match &doc.node(n).data {
            crate::dom::NodeData::Text(t) => {
                if let Some(r) = first(t) {
                    return r;
                }
            }
            crate::dom::NodeData::Element(e)
                if n != id
                    && (matches!(e.tag.as_str(), "bdi" | "script" | "style" | "textarea")
                        || e.attr("dir").is_some()) => {}
            _ => todo.extend(doc.flat_children(n).iter().rev()),
        }
    }
    false
}

/// The nearest ancestor `<table>` of a table part, stopping at another
/// table's cell boundary is not needed: the nearest one is the owner.
fn owning_table(doc: &Document, id: NodeId) -> Option<NodeId> {
    let mut cur = doc.parent_element(id);
    while let Some(p) = cur {
        if doc.tag(p) == Some("table") {
            return Some(p);
        }
        cur = doc.parent_element(p);
    }
    None
}

/// `<font size>`: 1–7, or relative to 3 with a sign.
fn font_size_keyword(v: &str) -> Option<&'static str> {
    let t = v.trim();
    let (sign, rest) = match t.chars().next()? {
        '+' => (1, &t[1..]),
        '-' => (-1, &t[1..]),
        _ => (0, t),
    };
    let n: i32 = rest
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .ok()?;
    let size = match sign {
        1 => 3 + n,
        -1 => 3 - n,
        _ => n,
    }
    .clamp(1, 7);
    Some(match size {
        1 => "x-small",
        2 => "small",
        3 => "medium",
        4 => "large",
        5 => "x-large",
        6 => "xx-large",
        _ => "xxx-large",
    })
}

/// All hints that apply to element `id`, including those that come from its
/// table (`cellpadding` and `border` on `<table>` style the cells).
pub fn hints_for(doc: &Document, id: NodeId) -> Vec<Hint> {
    let Some(el) = doc.element(id) else {
        return Vec::new();
    };
    let tag = el.tag.as_str();
    let mut out = Vec::new();
    let mut push = |attr: &str, owner: &str, decls: Vec<(&'static str, String)>| {
        if decls.is_empty() {
            return;
        }
        out.push(Hint {
            label: format!("{attr} on <{owner}>"),
            declarations: decls,
        });
    };
    if let Some(c) = el.attr("clear").filter(|_| tag == "br") {
        let side = match c.trim().to_ascii_lowercase().as_str() {
            "left" => "left",
            "right" => "right",
            "all" | "both" => "both",
            _ => "",
        };
        if !side.is_empty() {
            push("clear", "br", vec![("clear", side.into())]);
        }
    }
    let attr = |name: &str| el.attr(name);
    let shown = |name: &str, v: &str| format!("{name}=\"{v}\"");

    // Which way the text goes.
    let way = attr("dir").map(|d| d.trim().to_ascii_lowercase());
    let known = way
        .as_deref()
        .filter(|d| matches!(*d, "ltr" | "rtl" | "auto"));
    let known = known.or((tag == "bdi").then_some("auto"));
    if let Some(d) = known {
        let set = if d == "auto" {
            match reads_rtl(doc, id) {
                true => "rtl",
                false => "ltr",
            }
        } else {
            d
        };
        let how = match (tag, d) {
            ("bdo", _) => "isolate-override",
            (_, "auto") if matches!(tag, "pre" | "textarea") => "plaintext",
            _ => "isolate",
        };
        let decls = vec![("direction", set.to_string()), ("unicode-bidi", how.into())];
        push(&shown("dir", d), tag, decls);
    }

    // `fill="var(--ink)"` on a drawing: only the cascade knows the value.
    // Plain values stay with the drawing.
    for name in ["fill", "stroke"] {
        if let Some(v) = attr(name).filter(|v| v.contains("var(")) {
            push(&shown(name, v), tag, vec![(name, v.to_string())]);
        }
    }

    // What letters in a drawing look like.
    if matches!(tag, "svg" | "g" | "text" | "tspan" | "symbol" | "textpath") {
        for name in [
            "font-size",
            "font-family",
            "font-weight",
            "font-style",
            "text-anchor",
            "dominant-baseline",
            "letter-spacing",
            "word-spacing",
        ] {
            let Some(v) = attr(name) else { continue };
            // Numbers are in the drawing's units.
            let plain = name != "font-weight" && v.trim().parse::<f32>().is_ok();
            let value = format!("{}{}", v.trim(), if plain { "px" } else { "" });
            push(&shown(name, v), tag, vec![(name, value)]);
        }
    }

    // bgcolor on body and table elements.
    if matches!(
        tag,
        "body" | "table" | "thead" | "tbody" | "tfoot" | "tr" | "td" | "th"
    ) {
        if let Some(v) = attr("bgcolor") {
            if let Some(c) = legacy_color(v) {
                push(&shown("bgcolor", v), tag, vec![("background-color", c)]);
            }
        }
    }
    match tag {
        "body" => {
            if let Some(v) = attr("text") {
                if let Some(c) = legacy_color(v) {
                    push(&shown("text", v), tag, vec![("color", c)]);
                }
            }
        }
        "font" => {
            if let Some(v) = attr("color") {
                if let Some(c) = legacy_color(v) {
                    push(&shown("color", v), tag, vec![("color", c)]);
                }
            }
            if let Some(v) = attr("size") {
                if let Some(k) = font_size_keyword(v) {
                    push(&shown("size", v), tag, vec![("font-size", k.to_string())]);
                }
            }
            if let Some(v) = attr("face") {
                if !v.trim().is_empty() {
                    push(&shown("face", v), tag, vec![("font-family", v.to_string())]);
                }
            }
        }
        "div" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            if let Some(v) = attr("align") {
                let ta = match v.trim().to_ascii_lowercase().as_str() {
                    "left" => Some("left"),
                    "right" => Some("right"),
                    "center" | "middle" => Some("center"),
                    "justify" => Some("justify"),
                    _ => None,
                };
                if let Some(ta) = ta {
                    push(&shown("align", v), tag, vec![("text-align", ta.into())]);
                }
            }
        }
        "table" => {
            if let Some(v) = attr("width") {
                if let Some(d) = dim(v, true) {
                    push(&shown("width", v), tag, vec![("width", d)]);
                }
            }
            if let Some(v) = attr("height") {
                if let Some(d) = dim(v, false) {
                    push(&shown("height", v), tag, vec![("height", d)]);
                }
            }
            if let Some(v) = attr("cellspacing") {
                if let Some(n) = non_negative(v) {
                    push(
                        &shown("cellspacing", v),
                        tag,
                        vec![("border-spacing", format!("{n}px"))],
                    );
                }
            }
            if let Some(v) = attr("border") {
                let n = non_negative(v).unwrap_or(1);
                let mut decls: Vec<(&'static str, String)> = [
                    "border-top-width",
                    "border-right-width",
                    "border-bottom-width",
                    "border-left-width",
                ]
                .into_iter()
                .map(|p| (p, format!("{n}px")))
                .collect();
                if n > 0 {
                    for p in [
                        "border-top-style",
                        "border-right-style",
                        "border-bottom-style",
                        "border-left-style",
                    ] {
                        decls.push((p, "outset".into()));
                    }
                    if attr("bordercolor").is_none() {
                        for p in [
                            "border-top-color",
                            "border-right-color",
                            "border-bottom-color",
                            "border-left-color",
                        ] {
                            decls.push((p, "gray".into()));
                        }
                    }
                }
                push(&shown("border", v), tag, decls);
            }
            if let Some(v) = attr("bordercolor") {
                if let Some(c) = legacy_color(v) {
                    push(
                        &shown("bordercolor", v),
                        tag,
                        [
                            "border-top-color",
                            "border-right-color",
                            "border-bottom-color",
                            "border-left-color",
                        ]
                        .into_iter()
                        .map(|p| (p, c.clone()))
                        .collect(),
                    );
                }
            }
            if let Some(v) = attr("align") {
                match v.trim().to_ascii_lowercase().as_str() {
                    "center" => push(
                        &shown("align", v),
                        tag,
                        vec![
                            ("margin-left", "auto".into()),
                            ("margin-right", "auto".into()),
                        ],
                    ),
                    "left" => push(&shown("align", v), tag, vec![("float", "left".into())]),
                    "right" => push(&shown("align", v), tag, vec![("float", "right".into())]),
                    _ => {}
                }
            }
        }
        // An <svg>'s width and height are presentation attributes: CSS
        // lengths, with a plain number in px (2.1).
        "svg" => {
            for name in ["width", "height"] {
                if let Some(v) = attr(name) {
                    let t = v.trim();
                    let css = match t.parse::<f32>() {
                        Ok(n) if n.is_finite() && n >= 0.0 => format!("{n}px"),
                        Ok(_) => continue,
                        Err(_) => t.to_string(),
                    };
                    if crate::css::values::parse_length(&css.to_ascii_lowercase()).is_some() {
                        push(&shown(name, v), tag, vec![(name, css)]);
                    }
                }
            }
        }
        "iframe" => {
            if let Some(v) = attr("frameborder") {
                if matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "no") {
                    push(
                        &shown("frameborder", v),
                        tag,
                        vec![("border-width", "0".into())],
                    );
                }
            }
        }
        "img" => {
            if let Some(v) = attr("align") {
                match v.trim().to_ascii_lowercase().as_str() {
                    "left" => push(&shown("align", v), tag, vec![("float", "left".into())]),
                    "right" => push(&shown("align", v), tag, vec![("float", "right".into())]),
                    _ => {}
                }
            }
            if let Some(v) = attr("hspace") {
                if let Some(n) = non_negative(v) {
                    push(
                        &shown("hspace", v),
                        tag,
                        vec![
                            ("margin-left", format!("{n}px")),
                            ("margin-right", format!("{n}px")),
                        ],
                    );
                }
            }
            if let Some(v) = attr("vspace") {
                if let Some(n) = non_negative(v) {
                    push(
                        &shown("vspace", v),
                        tag,
                        vec![
                            ("margin-top", format!("{n}px")),
                            ("margin-bottom", format!("{n}px")),
                        ],
                    );
                }
            }
            if let Some(v) = attr("border") {
                if let Some(n) = non_negative(v) {
                    let mut d: Vec<(&'static str, String)> = Vec::new();
                    for side in ["top", "right", "bottom", "left"] {
                        d.push((side_prop(side, "width"), format!("{n}px")));
                        d.push((side_prop(side, "style"), "solid".into()));
                    }
                    push(&shown("border", v), tag, d);
                }
            }
        }
        "caption" => {
            if let Some(v) = attr("align") {
                if v.trim().eq_ignore_ascii_case("bottom") {
                    push(
                        &shown("align", v),
                        tag,
                        vec![("caption-side", "bottom".into())],
                    );
                }
            }
        }
        "col" | "colgroup" => {
            if let Some(v) = attr("width") {
                if let Some(d) = dim(v, true) {
                    push(&shown("width", v), tag, vec![("width", d)]);
                }
            }
        }
        _ => {}
    }

    if matches!(tag, "thead" | "tbody" | "tfoot" | "tr" | "td" | "th") {
        if let Some(v) = attr("align") {
            let ta = match v.trim().to_ascii_lowercase().as_str() {
                "left" => Some("left"),
                "right" => Some("right"),
                "center" | "middle" => Some("center"),
                "justify" => Some("justify"),
                _ => None,
            };
            if let Some(ta) = ta {
                push(&shown("align", v), tag, vec![("text-align", ta.into())]);
            }
        }
        if let Some(v) = attr("valign") {
            let va = match v.trim().to_ascii_lowercase().as_str() {
                "top" => Some("top"),
                "middle" | "center" => Some("middle"),
                "bottom" => Some("bottom"),
                "baseline" => Some("baseline"),
                _ => None,
            };
            if let Some(va) = va {
                push(
                    &shown("valign", v),
                    tag,
                    vec![("vertical-align", va.into())],
                );
            }
        }
        if let Some(v) = attr("height") {
            if let Some(d) = dim(v, true) {
                push(&shown("height", v), tag, vec![("height", d)]);
            }
        }
    }

    if matches!(tag, "td" | "th") {
        if let Some(v) = attr("width") {
            if let Some(d) = dim(v, true) {
                push(&shown("width", v), tag, vec![("width", d)]);
            }
        }
        if attr("nowrap").is_some() {
            push("nowrap", tag, vec![("text-wrap-mode", "nowrap".into())]);
        }
        if let Some(table) = owning_table(doc, id) {
            let tel = doc.element(table).expect("table is an element");
            if let Some(v) = tel.attr("cellpadding") {
                if let Some(n) = non_negative(v) {
                    push(
                        &shown("cellpadding", v),
                        "table",
                        [
                            "padding-top",
                            "padding-right",
                            "padding-bottom",
                            "padding-left",
                        ]
                        .into_iter()
                        .map(|p| (p, format!("{n}px")))
                        .collect(),
                    );
                }
            }
            if let Some(v) = tel.attr("border") {
                if non_negative(v).unwrap_or(1) > 0 {
                    let color = tel
                        .attr("bordercolor")
                        .and_then(legacy_color)
                        .unwrap_or_else(|| "gray".into());
                    let mut decls = Vec::new();
                    for side in ["top", "right", "bottom", "left"] {
                        decls.push((side_prop(side, "width"), "1px".to_string()));
                        decls.push((side_prop(side, "style"), "inset".to_string()));
                        decls.push((side_prop(side, "color"), color.clone()));
                    }
                    push(&shown("border", v), "table", decls);
                }
            }
        }
    }
    out
}

fn side_prop(side: &str, kind: &str) -> &'static str {
    match (side, kind) {
        ("top", "width") => "border-top-width",
        ("right", "width") => "border-right-width",
        ("bottom", "width") => "border-bottom-width",
        ("left", "width") => "border-left-width",
        ("top", "style") => "border-top-style",
        ("right", "style") => "border-right-style",
        ("bottom", "style") => "border-bottom-style",
        ("left", "style") => "border-left-style",
        ("top", _) => "border-top-color",
        ("right", _) => "border-right-color",
        ("bottom", _) => "border-bottom-color",
        _ => "border-left-color",
    }
}
