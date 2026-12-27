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
use crate::style::{fmt_size, format_px as px, Size, TextAlign};
use crate::text::{FontSpec, TextMeasurer};

/// What to draw inside a form control's content box.
#[derive(Clone, Debug, PartialEq)]
pub struct ControlPaint {
    pub kind: ControlType,
    /// `appearance: none`: without what the browser adds of its own.
    pub plain: bool,
    /// Lines of text with their widths: the value, the placeholder, a
    /// button's label or the chosen option. A text area's value is
    /// wrapped to its width.
    pub lines: Vec<(String, f32)>,
    /// The byte of the text each of `lines` begins at.
    pub starts: Vec<usize>,
    /// `lines` is the placeholder (drawn grey).
    pub placeholder: bool,
    pub checked: bool,
    pub disabled: bool,
    /// Which share of a line's free room is on its left: 0, ½ or 1.
    pub align: f32,
    pub line_height: f32,
    /// Offset from the top of a line to its baseline.
    pub baseline: f32,
    pub font: FontSpec,
    pub color: Color,
    /// A list box (`<select multiple>` or `size` > 1): each option's label,
    /// its width and whether it is selected.
    pub rows: Vec<(String, f32, bool)>,
    /// `<input type=color>`: the chosen colour.
    pub swatch: Option<Color>,
    /// `<input type=range>`: where the thumb sits, 0 to 1.
    pub fraction: f32,
    /// `<input type=file>`: width of its "Choose File" button.
    pub file_button_w: f32,
}

impl ControlPaint {
    /// Where line `i` begins in a box `width` wide. Of a line that is too
    /// long the end shows, where people type, and of a placeholder its
    /// beginning.
    pub fn line_x(&self, i: usize, width: f32) -> f32 {
        let free = width - self.lines.get(i).map_or(0.0, |l| l.1);
        if free >= 0.0 {
            return free * self.align;
        }
        let wraps = self.kind == ControlType::TextArea;
        if (self.placeholder || wraps) == self.font.rtl {
            free
        } else {
            0.0
        }
    }

    /// The line the caret is in when it stands before byte `at`.
    fn line_of(&self, at: usize) -> usize {
        self.starts.partition_point(|s| *s <= at).max(1) - 1
    }

    /// Where the caret stands before byte `at` of the text: px from the left
    /// edge of a box `width` wide, and the line.
    pub fn caret(&self, m: &dyn TextMeasurer, width: f32, at: usize) -> (f32, usize) {
        let i = self.line_of(at);
        let Some((line, _)) = self.lines.get(i).filter(|_| !self.placeholder) else {
            return (width * self.align, 0);
        };
        let at = at - self.starts[i];
        let stops = m.stops(line, &self.font);
        let stop = stops.iter().rev().find(|s| s.0 <= at);
        (self.line_x(i, width) + stop.map_or(0.0, |s| s.1), i)
    }

    /// What to mark for the bytes `from..to`: the line, and px from the left
    /// edge. In a line with both directions they may stand apart.
    pub fn marks(
        &self,
        m: &dyn TextMeasurer,
        width: f32,
        from: usize,
        to: usize,
    ) -> Vec<(usize, f32, f32)> {
        let mut out: Vec<(usize, f32, f32)> = Vec::new();
        for (i, (line, w)) in self.lines.iter().enumerate().skip(self.line_of(from)) {
            let start = self.starts[i];
            if start >= to {
                break;
            }
            let left = self.line_x(i, width);
            for s in m.stops(line, &self.font).windows(2) {
                if start + s[0].0 < from || start + s[0].0 >= to || s[0].1 == s[1].1 {
                    continue;
                }
                let (a, b) = (left + s[0].1.min(s[1].1), left + s[0].1.max(s[1].1));
                match out.last_mut().filter(|l| l.0 == i) {
                    Some(l) if (l.2 - a).abs() < 0.01 => l.2 = b,
                    Some(l) if (l.1 - b).abs() < 0.01 => l.1 = a,
                    _ => out.push((i, a, b)),
                }
            }
            // The end of the line itself is chosen too, where Enter was hit.
            let end = start + line.len();
            if to > end && self.starts.get(i + 1).is_some_and(|n| *n > end) {
                match self.font.rtl {
                    true => out.push((i, 0.0, left)),
                    false => out.push((i, left + w, width)),
                }
            }
        }
        out
    }

    /// The byte of the text before which the caret stands after a click at
    /// `x` in the line `i`.
    pub fn byte_at(&self, m: &dyn TextMeasurer, width: f32, i: usize, x: f32) -> usize {
        let i = i.min(self.lines.len().max(1) - 1);
        let Some((line, _)) = self.lines.get(i).filter(|_| !self.placeholder) else {
            return 0;
        };
        let x = x - self.line_x(i, width);
        let mut stops = m.stops(line, &self.font);
        // The next line begins where this one ends if it was cut in two.
        if self.starts.get(i + 1) == Some(&(self.starts[i] + line.len())) && stops.len() > 1 {
            stops.pop();
        }
        let near =
            |a: &&(usize, f32), b: &&(usize, f32)| (a.1 - x).abs().total_cmp(&(b.1 - x).abs());
        self.starts[i] + stops.iter().min_by(near).map_or(0, |s| s.0)
    }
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

/// The lines of a text area's text, and where each begins.
fn wrap(ctx: &Ctx, text: &str, font: &FontSpec, width: f32) -> (Vec<(String, f32)>, Vec<usize>) {
    let measure = |t: &str| ctx.measurer.width(t, font);
    let (mut lines, mut starts) = (Vec::new(), Vec::new());
    let mut para_at = 0;
    for para in text.split('\n') {
        // The line so far, as bytes of the paragraph.
        let (mut from, mut to) = (0, 0);
        let mut put = |from: usize, to: usize| {
            lines.push((para[from..to].to_string(), measure(&para[from..to])));
            starts.push(para_at + from);
        };
        for (at, word) in para.split_inclusive(' ').scan(0, |at, w| {
            *at += w.len();
            Some((*at - w.len(), w))
        }) {
            let end = at + word.len();
            if measure(para[from..end].trim_end()) > width {
                if to > from {
                    put(from, to);
                    from = to;
                }
                // A word longer than the line is cut where it must be.
                while measure(para[from..end].trim_end()) > width {
                    let cuts = para[from..end].char_indices().map(|(i, _)| from + i);
                    let mut cuts = cuts.skip(1).peekable();
                    let Some(mut cut) = cuts.next() else { break };
                    while let Some(next) = cuts.next_if(|n| measure(&para[from..*n]) <= width) {
                        cut = next;
                    }
                    put(from, cut);
                    from = cut;
                }
            }
            to = end;
        }
        put(from, to);
        para_at += para.len() + 1;
    }
    (lines, starts)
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
    let sz = st.sizes(cb_width.unwrap_or(0.0));
    let el = doc.element(node).expect("control element");
    let kind = forms::control_type(doc, node).unwrap_or(ControlType::Text);
    let mut font = ctx.font(node);
    font.rtl = st.rtl;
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
        plain: !st.looks_native(),
        lines: Vec::new(),
        starts: vec![0],
        placeholder: false,
        checked: forms::is_checked(doc, node),
        disabled,
        align: match st.text_align {
            TextAlign::Center => 0.5,
            TextAlign::Right => 1.0,
            TextAlign::Left => 0.0,
            TextAlign::Start | TextAlign::Justify | TextAlign::JustifyAll => st.rtl as u8 as f32,
            TextAlign::End => !st.rtl as u8 as f32,
        },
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
            let b = forms::file_button(doc, node);
            let bw = measure(b) + 12.0;
            // As wide as "No file chosen", whatever was chosen.
            let room = measure(forms::NO_FILE);
            let n = forms::file_label(doc, node);
            paint.file_button_w = bw;
            paint.lines = vec![(b.to_string(), measure(b)), (n.clone(), measure(&n))];
            (
                bw + 6.0 + room,
                lh + 4.0,
                "its button and \"No file chosen\"".into(),
            )
        }
        ControlType::Select => {
            let opts = forms::select_options(doc, node);
            let widest = opts.iter().map(|o| measure(&o.label)).fold(0.0, f32::max);
            let rows = forms::select_rows(doc, node);
            if rows > 1 {
                paint.rows = opts
                    .iter()
                    .map(|o| (o.label.clone(), measure(&o.label), o.selected))
                    .collect();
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
        .or_else(|| match sz.width {
            Size::Px(v) => Some((v, format!("CSS width ({})", px(v)))),
            Size::Percent(p) => cb_width.map(|cb| {
                (
                    p / 100.0 * cb,
                    format!("CSS width {p}% of the containing block's {}", px(cb)),
                )
            }),
            Size::Calc(..) | Size::Math(_) => cb_width.and_then(|cb| {
                let css = fmt_size(&sz.width, "auto");
                sz.width
                    .resolve_size(cb)
                    .map(|w| (w, format!("CSS width {css} of {}", px(cb))))
            }),
            Size::Auto | Size::Key(_) | Size::FitIn(_) => None,
        });
    let (mut width, mut w_src) = match declared_w {
        Some(d) => d,
        None => (iw, format!("intrinsic: {why}")),
    };
    let cbw = cb_width.unwrap_or(f32::INFINITY);
    if let Some(mx) = sz.max_width.resolve_size(cbw).filter(|m| m.is_finite()) {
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
    if let Some(mn) = sz.min_width.resolve_size(cb_width.unwrap_or(0.0)) {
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
    // Percentages count where the height around it is known.
    let of = |s: &Size| ctx.height_for(st, s, cb_width.unwrap_or(0.0));
    let (mut height, mut h_src) = match of(&sz.height) {
        Some(v) => (v, format!("CSS height ({})", px(v))),
        None => (ih, format!("intrinsic: {why}")),
    };
    if let Some(mx) = of(&sz.max_height).filter(|mx| height > *mx) {
        height = mx;
        h_src = format!("max-height ({})", px(mx));
    }
    if let Some(mn) = of(&sz.min_height).filter(|mn| height < *mn) {
        height = mn;
        h_src = format!("min-height ({})", px(mn));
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
                (paint.lines, paint.starts) = wrap(ctx, &shown, &font, width.max(cw));
            } else {
                let one = shown.replace(['\r', '\n'], "");
                let w = measure(&one);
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
        controls: false,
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
