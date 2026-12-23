//! The inspector panel: turns an engine [`Explanation`] into lines of text
//! and a box-model diagram, wraps them to the panel width and draws them.

use crate::canvas::{rgb, rgba, Canvas};
use cognet_engine::css::values::Color;
use cognet_engine::inspect::{
    flex_summary, image_summary, media_summary, BoxInfo, DeclReport, DeclStatus, Explanation,
    PropertyReport, ValueKind,
};
use cognet_engine::layout::Dimensions;
use cognet_engine::style::{format_px as px, Property};
use cognet_engine::{FontSet, FontSpec, NodeId, Rect, TextMeasurer};

#[derive(Clone, Debug)]
pub enum LineKind {
    Text,
    Heading,
    BoxModel(Dimensions),
    Gap(f32),
}

#[derive(Clone, Debug)]
pub struct PLine {
    pub kind: LineKind,
    pub text: String,
    pub color: Color,
    pub size: f32,
    pub bold: bool,
    pub mono: bool,
    pub indent: f32,
    pub strike: bool,
    pub swatch: Option<Color>,
    /// Clicking the line selects this element.
    pub action: Option<NodeId>,
}

impl PLine {
    fn text(text: impl Into<String>) -> PLine {
        PLine {
            kind: LineKind::Text,
            text: text.into(),
            color: rgb(0x1f2937),
            size: 13.0,
            bold: false,
            mono: false,
            indent: 0.0,
            strike: false,
            swatch: None,
            action: None,
        }
    }
    fn heading(text: &str) -> PLine {
        PLine {
            kind: LineKind::Heading,
            size: 11.5,
            bold: true,
            color: rgb(0x475569),
            ..PLine::text(text.to_uppercase())
        }
    }
    fn gap(h: f32) -> PLine {
        PLine {
            kind: LineKind::Gap(h),
            ..PLine::text("")
        }
    }
    fn dim(mut self) -> PLine {
        self.color = rgb(0x64748b);
        self.size = 12.0;
        self
    }
    fn indent(mut self, i: f32) -> PLine {
        self.indent = i;
        self
    }
    fn bold(mut self) -> PLine {
        self.bold = true;
        self
    }
    fn mono(mut self) -> PLine {
        self.mono = true;
        self
    }
}

fn color_of(p: Property, value: &str) -> Option<Color> {
    let is_color = matches!(
        p,
        Property::Color
            | Property::BackgroundColor
            | Property::BorderTopColor
            | Property::BorderRightColor
            | Property::BorderBottomColor
            | Property::BorderLeftColor
    );
    if is_color {
        cognet_engine::css::values::parse_color(value)
    } else {
        None
    }
}

fn source_line(d: &DeclReport) -> String {
    let mut s = if d.selector == "style attribute" {
        d.location.clone()
    } else {
        format!("{}  ·  {}", d.selector, d.location)
    };
    if d.specificity != "inline" {
        s.push_str(&format!("  ·  specificity {}", d.specificity));
    }
    if let Some(sh) = &d.shorthand {
        s.push_str(&format!("  ·  from {sh} shorthand"));
    }
    s
}

pub fn empty_lines() -> Vec<PLine> {
    vec![
        PLine::text("Click any element on the page.").bold(),
        PLine::gap(6.0),
        PLine::text(
            "Cognet will highlight its box and show the declaration that won each CSS property, \
             where it came from, what it beat, what was inherited, and the layout decisions \
             behind the box size.",
        )
        .dim(),
        PLine::gap(8.0),
        PLine::text("Hovering outlines the element under the pointer. Press Esc to clear the selection, F12 to leave Inspect mode.").dim(),
    ]
}

/// Build the panel content for an explanation.
pub fn build_lines(e: &Explanation) -> Vec<PLine> {
    let mut out = Vec::new();
    out.push(PLine::text(e.start_tag.clone()).mono().bold());
    if let Some((parent, label)) = e.ancestors.last() {
        let mut l = PLine::text(format!("↑ Select parent: {label}"));
        l.color = rgb(0x1d4ed8);
        l.size = 12.0;
        l.action = Some(*parent);
        out.push(l);
    }
    let path: Vec<&str> = e.ancestors.iter().map(|(_, l)| l.as_str()).collect();
    if !path.is_empty() {
        out.push(PLine::text(format!("in {}", path.join(" › "))).dim());
    }

    out.push(
        PLine::text(format!(
            "Viewport {} wide · media queries are evaluated against this width",
            px(e.viewport_width)
        ))
        .dim(),
    );

    out.push(PLine::gap(10.0));
    out.push(PLine::heading("Box"));
    match &e.box_info {
        BoxInfo::Block(d) => {
            out.push(PLine::text(format!(
                "Block box · content {} × {} at ({}, {})",
                px(d.content.width),
                px(d.content.height),
                px(d.content.x),
                px(d.content.y)
            )));
            out.push(PLine {
                kind: LineKind::BoxModel(*d),
                ..PLine::text("")
            });
        }
        BoxInfo::Inline(rects) => {
            out.push(PLine::text(format!(
                "Inline box on {} line(s)",
                rects.len()
            )));
            for r in rects.iter().take(8) {
                out.push(
                    PLine::text(format!(
                        "{} × {} at ({}, {})",
                        px(r.width),
                        px(r.height),
                        px(r.x),
                        px(r.y)
                    ))
                    .dim()
                    .indent(10.0),
                );
            }
        }
        BoxInfo::NotRendered(why) => out.push(PLine::text(format!("No box: {why}"))),
    }
    if let Some(img) = &e.image {
        out.push(PLine::gap(8.0));
        out.push(PLine::heading("Image"));
        for (i, line) in image_summary(img).into_iter().enumerate() {
            let mut l = PLine::text(line).indent(2.0);
            if i == 2 {
                l.bold = true;
                if !img.loaded {
                    l.color = rgb(0xb91c1c);
                }
            }
            if i == 0 {
                l = l.mono();
            }
            out.push(l);
        }
    }
    if let Some(f) = &e.flex_item {
        out.push(PLine::gap(8.0));
        out.push(PLine::heading("Flex item"));
        for (i, line) in flex_summary(f).into_iter().enumerate() {
            let mut l = PLine::text(line).indent(2.0);
            if i == 0 {
                l.bold = true;
            }
            out.push(l);
        }
    }
    if !e.layout_notes.is_empty() || !e.style_notes.is_empty() {
        out.push(PLine::gap(8.0));
        out.push(PLine::heading("Layout decisions"));
        for n in e.layout_notes.iter().chain(&e.style_notes) {
            out.push(PLine::text(format!("• {n}")).indent(2.0));
        }
    }
    out.push(
        PLine::text(format!(
            "Painted with {} display-list command(s).",
            e.paint_items
        ))
        .dim(),
    );

    let declared: Vec<_> = e
        .properties
        .iter()
        .filter(|p| p.kind == ValueKind::Declared)
        .collect();
    let inherited: Vec<_> = e
        .properties
        .iter()
        .filter(|p| p.kind == ValueKind::Inherited)
        .collect();
    let defaults: Vec<_> = e
        .properties
        .iter()
        .filter(|p| p.kind == ValueKind::Default)
        .collect();

    out.push(PLine::gap(10.0));
    out.push(PLine::heading(&format!("Declared ({})", declared.len())));
    if declared.is_empty() {
        out.push(PLine::text("No declarations apply to this element.").dim());
    }
    for p in declared {
        let w = p.winner.as_ref().expect("declared has winner");
        let mut l = PLine::text(format!("{}: {}", p.property.name(), p.value))
            .mono()
            .bold();
        l.swatch = color_of(p.property, &p.value);
        out.push(l);
        let mut src = PLine::text(format!(
            "{}{}",
            if w.declaration.ends_with("!important") {
                "!important · "
            } else {
                ""
            },
            source_line(w)
        ))
        .dim()
        .indent(12.0);
        src.color = rgb(0x0f766e);
        out.push(src);
        if let Some(m) = media_summary(w, e.viewport_width) {
            let mut l = PLine::text(m).dim().indent(12.0);
            l.color = rgb(0x7c3aed);
            out.push(l);
        }
        push_others(&mut out, p, e.viewport_width);
    }

    out.push(PLine::gap(10.0));
    out.push(PLine::heading(&format!("Inherited ({})", inherited.len())));
    if inherited.is_empty() {
        out.push(PLine::text("Nothing inherited from a declaration on an ancestor.").dim());
    }
    for p in inherited {
        let mut l = PLine::text(format!("{}: {}", p.property.name(), p.value)).mono();
        l.swatch = color_of(p.property, &p.value);
        out.push(l);
        let from = p
            .inherited_from
            .as_ref()
            .map(|(_, l)| l.as_str())
            .unwrap_or("ancestor");
        let detail = match &p.inherited_decl {
            Some(d) => format!(
                "from {from}: {} {{ {} }} · {}",
                d.selector, d.declaration, d.location
            ),
            None => format!("from {from}"),
        };
        let mut l = PLine::text(detail).dim().indent(12.0);
        if let Some((n, _)) = p.inherited_from {
            l.action = Some(n);
            l.color = rgb(0x1d4ed8);
        }
        out.push(l);
        push_others(&mut out, p, e.viewport_width);
    }
    out.push(PLine::gap(10.0));
    out.push(PLine::heading(&format!("Defaults ({})", defaults.len())));
    out.push(PLine::text("No declaration in the chain: the property's initial value.").dim());
    for p in defaults {
        let init = p.property.initial_text();
        let text = if init == p.value || (init == "0" && p.value == "0px") {
            format!("{}: {}", p.property.name(), p.value)
        } else {
            format!("{}: {} (initial {init})", p.property.name(), p.value)
        };
        let mut l = PLine::text(text).mono().dim();
        l.swatch = color_of(p.property, &p.value);
        out.push(l);
        push_others(&mut out, p, e.viewport_width);
    }
    out.push(PLine::gap(16.0));
    out
}

/// Losing, invalid and media-inactive declarations under a property.
fn push_others(out: &mut Vec<PLine>, p: &PropertyReport, viewport: f32) {
    {
        for o in &p.others {
            let why = match o.status {
                DeclStatus::Overridden => "overridden".to_string(),
                DeclStatus::Invalid => "invalid value, ignored".to_string(),
                DeclStatus::Winner => String::new(),
                DeclStatus::MediaInactive if o.media_unsupported => format!(
                    "not applied: @media {} is not supported by Cognet",
                    o.media.as_deref().unwrap_or("")
                ),
                DeclStatus::MediaInactive => format!(
                    "not applied: @media {} does not match at {}",
                    o.media.as_deref().unwrap_or(""),
                    px(viewport)
                ),
            };
            let mut l = PLine::text(format!("{} {{ {} }}", o.selector, o.declaration))
                .mono()
                .dim()
                .indent(12.0);
            l.strike = true;
            l.color = match o.status {
                DeclStatus::Invalid => rgb(0xb91c1c),
                DeclStatus::MediaInactive => rgb(0xa78bfa),
                _ => rgb(0x94a3b8),
            };
            out.push(l);
            out.push(
                PLine::text(format!("{why} · {} · {}", o.location, o.specificity))
                    .dim()
                    .indent(24.0),
            );
        }
    }
}

/// A wrapped, positioned panel row.
pub struct Row {
    pub y: f32,
    pub h: f32,
    pub line: usize,
    pub text: String,
    pub first: bool,
}

fn font_of(l: &PLine) -> FontSpec {
    FontSpec {
        size: l.size,
        bold: l.bold,
        mono: l.mono,
        italic: false,
        serif: false,
        ..FontSpec::PLAIN
    }
}

const BOX_MODEL_H: f32 = 150.0;

/// Wrap lines to `width`; returns rows and total height.
pub fn layout_rows(lines: &[PLine], width: f32, fonts: &FontSet) -> (Vec<Row>, f32) {
    let mut rows = Vec::new();
    let mut y = 0.0;
    for (i, l) in lines.iter().enumerate() {
        match &l.kind {
            LineKind::Gap(h) => y += h,
            LineKind::BoxModel(_) => {
                rows.push(Row {
                    y,
                    h: BOX_MODEL_H,
                    line: i,
                    text: String::new(),
                    first: true,
                });
                y += BOX_MODEL_H + 6.0;
            }
            LineKind::Text | LineKind::Heading => {
                let font = font_of(l);
                let lh = (l.size * 1.45).round();
                let avail =
                    (width - l.indent - if l.swatch.is_some() { 18.0 } else { 0.0 }).max(40.0);
                let mut cur = String::new();
                let mut first = true;
                let push =
                    |cur: &mut String, rows: &mut Vec<Row>, y: &mut f32, first: &mut bool| {
                        rows.push(Row {
                            y: *y,
                            h: lh,
                            line: i,
                            text: std::mem::take(cur),
                            first: *first,
                        });
                        *first = false;
                        *y += lh;
                    };
                for word in l.text.split(' ') {
                    let cand = if cur.is_empty() {
                        word.to_string()
                    } else {
                        format!("{cur} {word}")
                    };
                    if fonts.width(&cand, &font) <= avail || cur.is_empty() {
                        // Hard-break a single overlong word.
                        if cur.is_empty() && fonts.width(&cand, &font) > avail {
                            let mut piece = String::new();
                            for c in word.chars() {
                                piece.push(c);
                                if fonts.width(&piece, &font) > avail {
                                    piece.pop();
                                    cur = std::mem::take(&mut piece);
                                    push(&mut cur, &mut rows, &mut y, &mut first);
                                    piece.push(c);
                                }
                            }
                            cur = piece;
                        } else {
                            cur = cand;
                        }
                    } else {
                        push(&mut cur, &mut rows, &mut y, &mut first);
                        cur = word.to_string();
                    }
                }
                push(&mut cur, &mut rows, &mut y, &mut first);
                if matches!(l.kind, LineKind::Heading) {
                    y += 2.0;
                }
            }
        }
    }
    (rows, y)
}

/// Draw rows into `area`, scrolled by `scroll`. `hover_line` underlines a
/// clickable line.
#[allow(clippy::too_many_arguments)]
pub fn draw_rows(
    canvas: &mut Canvas,
    fonts: &FontSet,
    lines: &[PLine],
    rows: &[Row],
    area: Rect,
    scroll: f32,
    hover_line: Option<usize>,
) {
    for row in rows {
        let y = area.y + row.y - scroll;
        if y + row.h < area.y || y > area.bottom() {
            continue;
        }
        let l = &lines[row.line];
        match &l.kind {
            LineKind::BoxModel(d) => draw_box_model(
                canvas,
                fonts,
                d,
                Rect::new(area.x, y, area.width, row.h),
                area,
            ),
            _ => {
                let font = font_of(l);
                let mut x = area.x + l.indent;
                if let (Some(c), true) = (l.swatch, row.first) {
                    let sw = Rect::new(x, y + (row.h - 11.0) / 2.0, 11.0, 11.0);
                    canvas.fill_rect(sw, c, area);
                    canvas.stroke_rect(sw, rgb(0x94a3b8), 1.0, area);
                }
                if l.swatch.is_some() {
                    x += 18.0;
                }
                let baseline = y + row.h * 0.72;
                canvas.draw_text(fonts, &row.text, x, baseline, font, l.color, area);
                let w = fonts.width(&row.text, &font);
                if l.strike {
                    canvas.fill_rect(
                        Rect::new(x, baseline - l.size * 0.32, w, 1.0),
                        l.color,
                        area,
                    );
                }
                if l.action.is_some() && hover_line == Some(row.line) {
                    canvas.fill_rect(Rect::new(x, baseline + 2.0, w, 1.0), l.color, area);
                }
            }
        }
    }
}

fn draw_box_model(canvas: &mut Canvas, fonts: &FontSet, d: &Dimensions, r: Rect, clip: Rect) {
    let small = FontSpec {
        size: 11.0,
        bold: false,
        mono: false,
        italic: false,
        serif: false,
        ..FontSpec::PLAIN
    };
    let label_font = FontSpec {
        size: 10.0,
        bold: false,
        mono: false,
        italic: false,
        serif: false,
        ..FontSpec::PLAIN
    };
    let layers = [
        ("margin", rgba(0xf9cc9d, 255), d.margin),
        ("border", rgba(0xfddd9b, 255), d.border),
        ("padding", rgba(0xc3d08b, 255), d.padding),
    ];
    let inset = 22.0;
    let mut cur = Rect::new(r.x + 4.0, r.y + 2.0, r.width - 8.0, r.height - 4.0);
    for (name, color, e) in layers {
        canvas.fill_rect(cur, color, clip);
        canvas.stroke_rect(cur, rgb(0x9ca3af), 1.0, clip);
        canvas.draw_text(
            fonts,
            name,
            cur.x + 4.0,
            cur.y + 11.0,
            label_font,
            rgb(0x374151),
            clip,
        );
        let vals = [e.top, e.right, e.bottom, e.left];
        let center = |t: &str| fonts.width(t, &small) / 2.0;
        let t = px(vals[0]);
        canvas.draw_text(
            fonts,
            &t,
            cur.x + cur.width / 2.0 - center(&t),
            cur.y + 15.0,
            small,
            rgb(0x111827),
            clip,
        );
        let t = px(vals[2]);
        canvas.draw_text(
            fonts,
            &t,
            cur.x + cur.width / 2.0 - center(&t),
            cur.bottom() - 6.0,
            small,
            rgb(0x111827),
            clip,
        );
        let t = px(vals[3]);
        canvas.draw_text(
            fonts,
            &t,
            cur.x + 3.0,
            cur.y + cur.height / 2.0 + 4.0,
            small,
            rgb(0x111827),
            clip,
        );
        let t = px(vals[1]);
        canvas.draw_text(
            fonts,
            &t,
            cur.right() - 3.0 - 2.0 * center(&t),
            cur.y + cur.height / 2.0 + 4.0,
            small,
            rgb(0x111827),
            clip,
        );
        cur = Rect::new(
            cur.x + inset + 12.0,
            cur.y + inset - 4.0,
            cur.width - 2.0 * (inset + 12.0),
            cur.height - 2.0 * (inset - 4.0),
        );
    }
    canvas.fill_rect(cur, rgb(0x8cb6c0), clip);
    canvas.stroke_rect(cur, rgb(0x6b7280), 1.0, clip);
    let t = format!("{} × {}", px(d.content.width), px(d.content.height));
    let w = fonts.width(&t, &small);
    canvas.draw_text(
        fonts,
        &t,
        cur.x + (cur.width - w) / 2.0,
        cur.y + cur.height / 2.0 + 4.0,
        small,
        rgb(0x0f172a),
        clip,
    );
}
