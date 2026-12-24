//! Sizing of form controls (`<input>`, `<textarea>`, `<select>`,
//! `<button>`). They are replaced elements: CoGgg draws them itself, so
//! layout gives each one an intrinsic content size from its font and its
//! attributes (`size`, `cols`, `rows`), which CSS `width`/`height` and
//! `min-`/`max-` override. The text to draw is decided here too, so the
//! display list and the shell agree on it.

use super::replaced::ImageLayoutInfo;
use super::Ctx;
use crate::css::values::Color;
use crate::dom::NodeId;
use crate::forms::{self, ControlType};
use crate::style::{fmt_size, format_px as px, Size};
use crate::text::FontSpec;

/// What to draw inside a form control's content box.
#[derive(Clone, Debug, PartialEq)]
pub struct ControlPaint {
    pub kind: ControlType,
    /// Lines of text with their widths: the value, the placeholder, a
    /// button's label or the chosen option. A text area's value is
    /// wrapped to its width.
    pub lines: Vec<(String, f32)>,
    /// `lines` is the placeholder (drawn grey).
    pub placeholder: bool,
    pub checked: bool,
    pub disabled: bool,
    /// How far a one-line field's text is scrolled left so its end shows.
    pub scroll_x: f32,
    pub line_height: f32,
    /// Offset from the top of a line to its baseline.
    pub baseline: f32,
    pub font: FontSpec,
    pub color: Color,
    /// A list box (`<select multiple>` or `size` > 1): each option's label
    /// and whether it is selected.
    pub rows: Vec<(String, bool)>,
    /// `<input type=color>`: the chosen colour.
    pub swatch: Option<Color>,
    /// `<input type=range>`: where the thumb sits, 0 to 1.
    pub fraction: f32,
    /// `<input type=file>`: width of its "Choose File" button.
    pub file_button_w: f32,
}

/// Grey of placeholder and disabled text.
pub const PLACEHOLDER: Color = Color {
    r: 0x75,
    g: 0x75,
    b: 0x75,
    a: 255,
};

/// Width reserved for a drop-down's arrow.
pub const SELECT_ARROW_W: f32 = 18.0;

fn wrap(ctx: &Ctx, text: &str, font: &FontSpec, width: f32) -> Vec<(String, f32)> {
    let mut out = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split_inclusive(' ') {
            let candidate = format!("{line}{word}");
            if !line.is_empty() && ctx.measurer.width(candidate.trim_end(), font) > width {
                let w = ctx.measurer.width(&line, font);
                out.push((std::mem::take(&mut line), w));
                // A word longer than the line is broken by character.
                let mut rest = word.to_string();
                while ctx.measurer.width(rest.trim_end(), font) > width && rest.chars().count() > 1
                {
                    let mut cut = String::new();
                    for c in rest.chars() {
                        let mut next = cut.clone();
                        next.push(c);
                        if ctx.measurer.width(&next, font) > width && !cut.is_empty() {
                            break;
                        }
                        cut = next;
                    }
                    let w = ctx.measurer.width(&cut, font);
                    rest = rest[cut.len()..].to_string();
                    out.push((cut, w));
                }
                line = rest;
            } else {
                line = candidate;
            }
        }
        let w = ctx.measurer.width(&line, font);
        out.push((line, w));
    }
    out
}

/// Size the control `node`; see [`super::replaced::size_image`] for the
/// meaning of the arguments.
pub(crate) fn size_control(
    ctx: &Ctx,
    node: NodeId,
    cb_width: Option<f32>,
    forced_width: Option<f32>,
) -> ImageLayoutInfo {
    let doc = ctx.doc;
    let st = ctx.style(node);
    let el = doc.element(node).expect("control element");
    let kind = forms::control_type(doc, node).unwrap_or(ControlType::Text);
    let font = ctx.font(node);
    let vm = ctx.measurer.metrics(&font);
    let lh = st.line_height_px().max(vm.ascent + vm.descent);
    let baseline = (lh - (vm.ascent + vm.descent)) / 2.0 + vm.ascent;
    let cw = ctx.measurer.width("0", &font).max(1.0);
    let measure = |t: &str| ctx.measurer.width(t, &font);
    let attr_num = |n: &str| {
        el.attr(n)
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|v| *v > 0.0)
    };
    let disabled = forms::is_disabled(doc, node);
    let mut steps = Vec::new();
    let mut paint = ControlPaint {
        kind,
        lines: Vec::new(),
        placeholder: false,
        checked: forms::is_checked(doc, node),
        disabled,
        scroll_x: 0.0,
        line_height: lh,
        baseline,
        font,
        color: if disabled { PLACEHOLDER } else { st.color },
        rows: Vec::new(),
        swatch: None,
        fraction: 0.0,
        file_button_w: 0.0,
    };

    // Intrinsic content size and what decided it.
    let (iw, ih, why): (f32, f32, String) = match kind {
        ControlType::Checkbox | ControlType::Radio => (13.0, 13.0, "a tick box is 13×13 px".into()),
        ControlType::Range => (129.0, 16.0, "a slider is 129×16 px".into()),
        ControlType::Color => (44.0, 19.0, "a colour well is 44×19 px".into()),
        ControlType::Submit
        | ControlType::Reset
        | ControlType::Button
        | ControlType::ImageButton => {
            let label = forms::button_label(doc, node);
            let w = measure(&label);
            paint.lines = vec![(label, w)];
            (w, lh, "the width of its label, one line tall".into())
        }
        ControlType::File => {
            let b = "Choose File";
            let bw = measure(b) + 12.0;
            let n = forms::NO_FILE;
            paint.file_button_w = bw;
            paint.lines = vec![(n.to_string(), measure(n))];
            (
                bw + 6.0 + measure(n),
                lh + 4.0,
                "its button and \"No file chosen\"".into(),
            )
        }
        ControlType::Select => {
            let opts = forms::select_options(doc, node);
            let widest = opts.iter().map(|o| measure(&o.label)).fold(0.0, f32::max);
            let rows = forms::select_rows(doc, node);
            if rows > 1 {
                paint.rows = opts.iter().map(|o| (o.label.clone(), o.selected)).collect();
                (
                    widest + 8.0,
                    rows as f32 * lh,
                    format!("its widest option, {rows} rows tall"),
                )
            } else {
                let chosen = opts
                    .iter()
                    .find(|o| o.selected)
                    .map(|o| o.label.clone())
                    .unwrap_or_default();
                let w = measure(&chosen);
                paint.lines = vec![(chosen, w)];
                (
                    widest + SELECT_ARROW_W + 4.0,
                    lh,
                    "its widest option plus the arrow".into(),
                )
            }
        }
        ControlType::TextArea => {
            let cols = attr_num("cols").unwrap_or(20.0);
            let rows = attr_num("rows").unwrap_or(2.0);
            (
                cols * cw,
                rows * lh,
                format!("cols={cols} characters wide, rows={rows} lines tall"),
            )
        }
        ControlType::Hidden => (0.0, 0.0, "hidden".into()),
        ControlType::Text | ControlType::Password => {
            let size = attr_num("size").unwrap_or(20.0);
            (
                size * cw,
                lh,
                format!("size={size} characters wide, one line tall"),
            )
        }
    };

    // CSS width and height, min and max.
    let declared_w = forced_width
        .map(|f| (f, format!("set by the flex container ({})", px(f))))
        .or_else(|| match st.width {
            Size::Px(v) => Some((v, format!("CSS width ({})", px(v)))),
            Size::Percent(p) => cb_width.map(|cb| {
                (
                    p / 100.0 * cb,
                    format!("CSS width {p}% of the containing block's {}", px(cb)),
                )
            }),
            Size::Calc(..) | Size::Math(_) => cb_width.and_then(|cb| {
                let css = fmt_size(&st.width, "auto");
                st.width
                    .resolve_size(cb)
                    .map(|w| (w, format!("CSS width {css} of {}", px(cb))))
            }),
            Size::Auto => None,
        });
    let (mut width, mut w_src) = match declared_w {
        Some(d) => d,
        None => (iw, format!("intrinsic: {why}")),
    };
    let cbw = cb_width.unwrap_or(f32::INFINITY);
    if let Some(mx) = st.max_width.resolve_size(cbw).filter(|m| m.is_finite()) {
        if width > mx {
            steps.push(format!(
                "max-width clamps the width from {} to {}",
                px(width),
                px(mx)
            ));
            width = mx;
            w_src = format!("max-width ({})", px(mx));
        }
    }
    if let Some(mn) = st.min_width.resolve_size(cb_width.unwrap_or(0.0)) {
        if width < mn {
            steps.push(format!(
                "min-width raises the width from {} to {}",
                px(width),
                px(mn)
            ));
            width = mn;
            w_src = format!("min-width ({})", px(mn));
        }
    }
    let (mut height, mut h_src) = match st.height {
        Size::Px(v) => (v, format!("CSS height ({})", px(v))),
        _ => (ih, format!("intrinsic: {why}")),
    };
    if let Some(mx) = st
        .max_height
        .resolve_size(f32::INFINITY)
        .filter(|m| m.is_finite())
    {
        if height > mx {
            height = mx;
            h_src = format!("max-height ({})", px(mx));
        }
    }
    if let Some(mn) = st.min_height.resolve_size(0.0) {
        if height < mn {
            height = mn;
            h_src = format!("min-height ({})", px(mn));
        }
    }
    let width = width.max(0.0);
    let height = height.max(0.0);

    // Text that depends on the final width.
    match kind {
        ControlType::Text | ControlType::Password | ControlType::TextArea => {
            let value = forms::value(doc, node);
            let shown = if value.is_empty() {
                match el.attr("placeholder").filter(|p| !p.is_empty()) {
                    Some(p) => {
                        paint.placeholder = true;
                        p.replace(['\r', '\n'], " ")
                    }
                    None => String::new(),
                }
            } else if kind == ControlType::Password {
                "•".repeat(value.chars().count())
            } else {
                value
            };
            if paint.placeholder && !disabled {
                paint.color = PLACEHOLDER;
            }
            if kind == ControlType::TextArea {
                paint.lines = wrap(ctx, &shown, &font, width.max(cw));
            } else {
                let one = shown.replace(['\r', '\n'], "");
                let w = measure(&one);
                if w > width && !paint.placeholder {
                    paint.scroll_x = w - width;
                }
                paint.lines = vec![(one, w)];
            }
        }
        ControlType::Color => {
            paint.swatch = crate::css::values::parse_color(&forms::value(doc, node));
        }
        ControlType::Range => {
            let num = |n: &str, d: f32| {
                el.attr(n)
                    .and_then(|v| v.trim().parse::<f32>().ok())
                    .unwrap_or(d)
            };
            let (min, max) = (num("min", 0.0), num("max", 100.0));
            let v: f32 = forms::value(doc, node).parse().unwrap_or(min);
            paint.fraction = if max > min {
                ((v - min) / (max - min)).clamp(0.0, 1.0)
            } else {
                0.0
            };
        }
        _ => {}
    }

    ImageLayoutInfo {
        node,
        src: String::new(),
        url: None,
        status: format!("form control ({})", control_name(kind)),
        loaded: true,
        failure: None,
        intrinsic: None,
        attr_width: None,
        attr_height: None,
        width,
        height,
        width_source: w_src,
        height_source: h_src,
        steps,
        fallback_text: None,
        pixels: None,
        frame: false,
        control: Some(Box::new(paint)),
    }
}

pub fn control_name(kind: ControlType) -> &'static str {
    match kind {
        ControlType::Text => "text field",
        ControlType::Password => "password field",
        ControlType::Checkbox => "checkbox",
        ControlType::Radio => "radio button",
        ControlType::Submit => "submit button",
        ControlType::Reset => "reset button",
        ControlType::Button => "button",
        ControlType::ImageButton => "image submit button",
        ControlType::File => "file picker",
        ControlType::Hidden => "hidden field",
        ControlType::Range => "slider",
        ControlType::Color => "colour picker",
        ControlType::TextArea => "text area",
        ControlType::Select => "drop-down",
    }
}
