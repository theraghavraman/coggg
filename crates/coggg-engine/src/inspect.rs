//! The inspector's explanation model.
//!
//! [`explain`] reads the engine's own outputs for one element (the cascade
//! result in [`Styles`], the boxes in [`LayoutTree`] and the commands in
//! [`DisplayList`]) and turns them into a report: which declaration won each
//! property and from where, what it beat, what was inherited or defaulted,
//! the box model and the layout decisions. Nothing is recomputed here.

use crate::css::Origin;
use crate::display::DisplayList;
use crate::dom::{Document, NodeId};
use crate::layout::{Dimensions, FlexItemInfo, ImageLayoutInfo, LayoutTree, Rect};
use crate::style::{computed_text, format_px as px, Property, Source, Styles, TextDecoration};
use std::fmt::Write as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeclStatus {
    /// Won the cascade.
    Winner,
    /// Valid, but lost to a higher-priority declaration.
    Overridden,
    /// Ranked higher but its value is invalid for the property, so ignored.
    Invalid,
    /// Its selector matches, but its `@media` condition is false at the
    /// current viewport width, so it took no part in the cascade.
    MediaInactive,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeclReport {
    /// e.g. `color: #c0392b !important`
    pub declaration: String,
    /// Selector text, or `style attribute`.
    pub selector: String,
    pub specificity: String,
    /// e.g. `style.css, line 12`
    pub location: String,
    pub origin: Origin,
    pub status: DeclStatus,
    /// Shorthand the longhand was expanded from, e.g. `margin`.
    pub shorthand: Option<String>,
    /// `@media` condition around the rule, e.g. `(min-width: 720px)`.
    pub media: Option<String>,
    /// Line of the `@media` keyword.
    pub media_line: Option<usize>,
    /// The `@media` condition uses syntax CoGgg does not support, so the
    /// rule never applies.
    pub media_unsupported: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueKind {
    Declared,
    Inherited,
    Default,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PropertyReport {
    pub property: Property,
    /// Computed value as text.
    pub value: String,
    pub kind: ValueKind,
    pub winner: Option<DeclReport>,
    /// Losing or invalid declarations, highest priority first.
    pub others: Vec<DeclReport>,
    /// For inherited values: the ancestor that declared it.
    pub inherited_from: Option<(NodeId, String)>,
    /// For inherited values: the declaration on that ancestor.
    pub inherited_decl: Option<DeclReport>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BoxInfo {
    Block(Dimensions),
    /// Inline element: one rectangle per line it appears on.
    Inline(Vec<Rect>),
    NotRendered(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Explanation {
    pub node: NodeId,
    pub start_tag: String,
    pub label: String,
    /// Ancestors from `html` down to the parent.
    pub ancestors: Vec<(NodeId, String)>,
    pub box_info: BoxInfo,
    pub layout_notes: Vec<String>,
    pub style_notes: Vec<String>,
    pub properties: Vec<PropertyReport>,
    pub paint_items: usize,
    /// Viewport width (CSS px) media queries were evaluated against.
    pub viewport_width: f32,
    /// Flex sizing from the layout pass, when the element is a flex item.
    pub flex_item: Option<Box<FlexItemInfo>>,
    /// Image source, status and sizing, when the element is an `<img>`.
    pub image: Option<ImageLayoutInfo>,
}

/// An image's source, status and sizing in plain words, one line each.
pub fn image_summary(i: &ImageLayoutInfo) -> Vec<String> {
    let mut out = Vec::new();
    out.push(format!("src=\"{}\"", i.src));
    out.push(match &i.url {
        Some(u) => format!("Resolved source: {u}"),
        None => "Resolved source: none (the src could not be resolved)".to_string(),
    });
    out.push(format!("Status: {}", i.status));
    out.push(match i.intrinsic {
        Some((w, h)) => format!("Intrinsic size: {w}×{h} px"),
        None => "Intrinsic size: unknown (no decoded image)".to_string(),
    });
    let attr = |a: &Option<String>| {
        a.as_deref()
            .map(|v| format!("\"{v}\""))
            .unwrap_or_else(|| "none".into())
    };
    out.push(format!(
        "HTML attributes: width {}, height {}",
        attr(&i.attr_width),
        attr(&i.attr_height)
    ));
    out.push(format!(
        "Rendered content size: {} × {}",
        px(i.width),
        px(i.height)
    ));
    out.push(format!("Width from: {}", i.width_source));
    out.push(format!("Height from: {}", i.height_source));
    for s in &i.steps {
        out.push(s.clone());
    }
    if let Some(t) = &i.fallback_text {
        out.push(format!("Showing the alt text instead: \"{t}\""));
    }
    out
}

/// How a winning or losing declaration relates to its `@media` block, in
/// words, e.g. `@media (min-width: 720px), line 12: matches at 850px`.
pub fn media_summary(d: &DeclReport, viewport_width: f32) -> Option<String> {
    let cond = d.media.as_ref()?;
    if d.media_unsupported {
        return Some(format!(
            "@media {cond} (line {}): unsupported media query, never applied",
            d.media_line.unwrap_or(0)
        ));
    }
    let verdict = if d.status == DeclStatus::MediaInactive {
        "does not match"
    } else {
        "matches"
    };
    Some(format!(
        "@media {cond} (line {}): {verdict} at viewport width {}",
        d.media_line.unwrap_or(0),
        px(viewport_width)
    ))
}

/// Flex sizing in plain words, one line per step.
pub fn flex_summary(f: &FlexItemInfo) -> Vec<String> {
    let axis = f.axis_size_name();
    let mut first = format!(
        "Flex item {} of {} in a {} container",
        f.index + 1,
        f.item_count,
        f.direction.css()
    );
    if f.line_count > 1 {
        first.push_str(&format!(", on line {} of {}", f.line + 1, f.line_count));
    }
    let mut out = vec![first];
    out.push(format!(
        "Flex base size {}: {}",
        px(f.flex_base),
        f.basis_source
    ));
    if (f.hypothetical - f.flex_base).abs() > 0.01 {
        out.push(format!(
            "Hypothetical size {}: the base size clamped by its min ({}) and max sizes",
            px(f.hypothetical),
            f.min_source
        ));
    }
    match f.available_main {
        Some(a) => out.push(format!(
            "Free space {} = available {axis} {} − outer sizes on the line {} − gaps {}",
            px(f.free_space),
            px(a),
            px(f.sum_outer_bases),
            px(f.total_gaps)
        )),
        None => out.push("No free space: the container's height is auto".into()),
    }
    if f.share > 0.01 {
        out.push(format!(
            "Grew by {}: free space × flex-grow {} / {} ({:.0}%)",
            px(f.share),
            f.grow,
            f.total_grow.max(1.0),
            f.share_fraction() * 100.0
        ));
    } else if f.share < -0.01 {
        out.push(format!(
            "Shrank by {}: flex-shrink {} × base {} is {:.0}% of the line's total",
            px(-f.share),
            f.shrink,
            px(f.flex_base),
            f.share_fraction() * 100.0
        ));
    } else if f.free_space > 0.0 {
        out.push(format!("Did not grow: flex-grow is {}", f.grow));
    } else if f.free_space < 0.0 {
        out.push(format!(
            "Did not shrink: flex-shrink is {}, or its minimum size stopped it",
            f.shrink
        ));
    } else {
        out.push("No change from the base size".into());
    }
    if let Some(c) = &f.clamp_note {
        out.push(c.clone());
    }
    out.push(format!(
        "Resulting {axis} {} (content box); {} with padding, border and margins",
        px(f.main_size),
        px(f.outer_main)
    ));
    if let Some(m) = &f.main_note {
        out.push(m.clone());
    }
    if let Some(c) = &f.cross_note {
        out.push(c.clone());
    }
    out
}

impl Explanation {
    pub fn property(&self, p: Property) -> Option<&PropertyReport> {
        self.properties.iter().find(|r| r.property == p)
    }

    /// Plain-text rendering, used by `coggg --explain` and tests.
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        let _ = writeln!(s, "{}", self.start_tag);
        let path: Vec<&str> = self.ancestors.iter().map(|(_, l)| l.as_str()).collect();
        if !path.is_empty() {
            let _ = writeln!(s, "in: {}", path.join(" > "));
        }
        match &self.box_info {
            BoxInfo::Block(d) => {
                let c = d.content;
                let _ = writeln!(
                    s,
                    "box: block, content {} × {} at ({}, {})",
                    px(c.width),
                    px(c.height),
                    px(c.x),
                    px(c.y)
                );
                let e = |e: &crate::layout::Edges| {
                    format!(
                        "{} {} {} {}",
                        px(e.top),
                        px(e.right),
                        px(e.bottom),
                        px(e.left)
                    )
                };
                let _ = writeln!(s, "padding: {}", e(&d.padding));
                let _ = writeln!(s, "border: {}", e(&d.border));
                let _ = writeln!(s, "margin: {}", e(&d.margin));
            }
            BoxInfo::Inline(rects) => {
                let _ = writeln!(s, "box: inline, {} line fragment(s)", rects.len());
                for r in rects {
                    let _ = writeln!(
                        s,
                        "  {} × {} at ({}, {})",
                        px(r.width),
                        px(r.height),
                        px(r.x),
                        px(r.y)
                    );
                }
            }
            BoxInfo::NotRendered(why) => {
                let _ = writeln!(s, "box: none ({why})");
            }
        }
        let _ = writeln!(
            s,
            "viewport: {} wide (media queries are evaluated against this)",
            px(self.viewport_width)
        );
        if let Some(i) = &self.image {
            for line in image_summary(i) {
                let _ = writeln!(s, "image: {line}");
            }
        }
        if let Some(f) = &self.flex_item {
            for line in flex_summary(f) {
                let _ = writeln!(s, "flex: {line}");
            }
        }
        for n in self.layout_notes.iter().chain(&self.style_notes) {
            let _ = writeln!(s, "note: {n}");
        }
        for r in &self.properties {
            let how = match r.kind {
                ValueKind::Declared => {
                    let w = r.winner.as_ref().unwrap();
                    match media_summary(w, self.viewport_width) {
                        Some(m) => format!(
                            "{} {{ {} }} — {} — {m}",
                            w.selector, w.declaration, w.location
                        ),
                        None => format!("{} {{ {} }} — {}", w.selector, w.declaration, w.location),
                    }
                }
                ValueKind::Inherited => match (&r.inherited_from, &r.inherited_decl) {
                    (Some((_, l)), Some(d)) => {
                        format!(
                            "inherited from {l} ({} {{ {} }} — {})",
                            d.selector, d.declaration, d.location
                        )
                    }
                    (Some((_, l)), None) => format!("inherited from {l}"),
                    _ => "inherited".into(),
                },
                ValueKind::Default => "default (initial value)".into(),
            };
            let _ = writeln!(s, "{}: {} ← {}", r.property.name(), r.value, how);
            for o in &r.others {
                let tag = match o.status {
                    DeclStatus::Overridden => "overridden",
                    DeclStatus::Invalid => "invalid",
                    DeclStatus::Winner => "winner",
                    DeclStatus::MediaInactive => "media not matching",
                };
                let media = media_summary(o, self.viewport_width)
                    .map(|m| format!(" — {m}"))
                    .unwrap_or_default();
                let _ = writeln!(
                    s,
                    "    [{tag}] {} {{ {} }} {} — {}{media}",
                    o.selector, o.declaration, o.specificity, o.location
                );
            }
        }
        s
    }
}

fn decl_report(
    styles: &Styles,
    node: &crate::style::NodeStyle,
    idx: usize,
    status: DeclStatus,
) -> DeclReport {
    matched_report(styles, node, &node.matched[idx], status)
}

fn matched_report(
    styles: &Styles,
    node: &crate::style::NodeStyle,
    m: &crate::style::Matched,
    status: DeclStatus,
) -> DeclReport {
    let d = styles.declaration(node, m);
    DeclReport {
        declaration: format!(
            "{}: {}{}",
            d.property,
            d.value,
            if d.important { " !important" } else { "" }
        ),
        selector: styles.selector_text(node, m),
        specificity: m.specificity.to_string(),
        location: styles.location(node, m),
        origin: styles.sheet(node, m).origin,
        status,
        shorthand: d.shorthand.clone(),
        media: styles.media_text(node, m),
        media_line: styles.media_line(node, m),
        media_unsupported: styles.media_unsupported(node, m),
    }
}

/// Build the explanation for `node` (an element, or a text node, in which
/// case its parent element is explained).
pub fn explain(
    doc: &Document,
    styles: &Styles,
    layout: &LayoutTree,
    display: &DisplayList,
    node: NodeId,
) -> Option<Explanation> {
    let node = doc.element_or_parent(node)?;
    let ns = styles.node(node)?;
    let path = doc.element_path(node);
    let ancestors = path[..path.len() - 1]
        .iter()
        .map(|&n| (n, doc.label(n)))
        .collect();

    let mut layout_notes = Vec::new();
    let mut flex_item = None;
    let box_info = if let Some(b) = layout.find(node) {
        flex_item = b.flex_item.clone();
        layout_notes.extend(b.notes.iter().cloned());
        let frags: usize = b.lines.iter().map(|l| l.fragments.len()).sum();
        if !b.lines.is_empty() {
            layout_notes.push(format!(
                "Inline content broken into {} line(s), {} text fragment(s)",
                b.lines.len(),
                frags
            ));
        }
        if let Some(m) = &b.marker {
            layout_notes.push(format!(
                "List marker \"{}\" placed left of the content box",
                m.text
            ));
        }
        BoxInfo::Block(b.dims)
    } else {
        let rects = layout.inline_rects(node);
        if rects.is_empty() {
            let why = if ns.computed.hidden {
                "visually hidden (screen-reader-only text)"
            } else if ns.computed.display == crate::style::Display::None {
                "display: none"
            } else {
                "generates no visible box"
            };
            BoxInfo::NotRendered(why.into())
        } else {
            if layout.images.contains_key(&node) {
                layout_notes.push(
                    "Inline image: sits in its line box with its bottom margin edge on the text baseline; its size comes from image sizing (see Image)".to_string(),
                );
            } else {
                layout_notes.push(format!(
                    "Inline box: flows inside its block container's line boxes and spans {} line(s); width and height come from its text",
                    rects.len()
                ));
            }
            BoxInfo::Inline(rects)
        }
    };

    // Text decorations propagate from ancestors.
    if !ns.computed.text_decoration.any() {
        let inherited: Vec<String> = path[..path.len() - 1]
            .iter()
            .filter(|&&a| {
                styles
                    .get(a)
                    .is_some_and(|s| s.text_decoration != TextDecoration::default())
            })
            .map(|&a| doc.label(a))
            .collect();
        if !inherited.is_empty() {
            layout_notes.push(format!(
                "Text decoration is drawn because ancestor {} sets text-decoration (decorations propagate to descendants)",
                inherited.join(", ")
            ));
        }
    }

    let mut properties = Vec::new();
    for &prop in Property::ALL {
        let source = ns.source(prop);
        let cands = styles.candidates(ns, prop);
        let value = computed_text(prop, &ns.computed);
        let mut report = PropertyReport {
            property: prop,
            value,
            kind: ValueKind::Default,
            winner: None,
            others: Vec::new(),
            inherited_from: None,
            inherited_decl: None,
        };
        let winner_idx = match source {
            Source::Declared(i) => Some(i),
            _ => None,
        };
        let mut seen_winner = false;
        for ci in cands {
            if Some(ci) == winner_idx {
                report.winner = Some(decl_report(styles, ns, ci, DeclStatus::Winner));
                seen_winner = true;
            } else {
                let status = if seen_winner {
                    DeclStatus::Overridden
                } else {
                    DeclStatus::Invalid
                };
                report.others.push(decl_report(styles, ns, ci, status));
            }
        }
        for m in styles.inactive_candidates(ns, prop) {
            report
                .others
                .push(matched_report(styles, ns, &m, DeclStatus::MediaInactive));
        }
        match source {
            Source::Declared(_) => report.kind = ValueKind::Declared,
            Source::Inherited { from } => {
                report.kind = ValueKind::Inherited;
                report.inherited_from = Some((from, doc.label(from)));
                if let Some(ans) = styles.node(from) {
                    if let Source::Declared(i) = ans.source(prop) {
                        report.inherited_decl =
                            Some(decl_report(styles, ans, i, DeclStatus::Winner));
                    }
                }
            }
            Source::Initial => report.kind = ValueKind::Default,
        }
        properties.push(report);
    }

    Some(Explanation {
        node,
        start_tag: doc.start_tag(node),
        label: doc.label(node),
        ancestors,
        box_info,
        layout_notes,
        style_notes: ns.notes.clone(),
        properties,
        paint_items: display.items_for(node),
        viewport_width: styles.viewport_width,
        flex_item,
        image: layout.images.get(&node).map(|i| (**i).clone()),
    })
}
