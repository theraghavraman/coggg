//! Display items for a form control's content box. The control's
//! background and border come from CSS (the user-agent sheet gives the
//! defaults); this draws what is inside: text, ticks, arrows, the slider.

use crate::css::values::Color;
use crate::display::{Clip, DisplayItem, Paint};
use crate::dom::NodeId;
use crate::forms::ControlType;
use crate::layout::{ControlPaint, Rect, SELECT_ARROW_W};

/// Accent colour of ticked boxes and sliders.
pub const ACCENT: Color = Color {
    r: 0x00,
    g: 0x75,
    b: 0xff,
    a: 255,
};
const EDGE: Color = Color {
    r: 0x76,
    g: 0x76,
    b: 0x76,
    a: 255,
};
const TRACK: Color = Color {
    r: 0xef,
    g: 0xef,
    b: 0xef,
    a: 255,
};
const SELECTED_ROW: Color = Color {
    r: 0xce,
    g: 0xce,
    b: 0xce,
    a: 255,
};

fn push(out: &mut Vec<DisplayItem>, node: NodeId, clip: Option<Clip>, paint: Paint) {
    out.push(DisplayItem {
        node: Some(node),
        paint,
        clip,
    });
}

fn circle(r: Rect) -> [f32; 4] {
    [r.width.min(r.height) / 2.0; 4]
}

pub(crate) fn paint_control(
    node: NodeId,
    content: Rect,
    c: &ControlPaint,
    clip: Option<Clip>,
    out: &mut Vec<DisplayItem>,
) {
    // Text is clipped to the content box, and to any ancestor clip.
    let text_clip = match clip {
        Some(cl) => cl
            .intersection(&content)
            .unwrap_or(Rect::new(content.x, content.y, 0.0, 0.0)),
        None => content,
    };
    let text = |out: &mut Vec<DisplayItem>, x: f32, baseline: f32, s: &str, color: Color| {
        if s.is_empty() {
            return;
        }
        push(
            out,
            node,
            clip,
            Paint::ClippedText {
                clip: text_clip,
                x,
                baseline,
                text: s.to_string(),
                font: c.font,
                color,
            },
        );
    };
    // One line, centred vertically in the content box.
    let line_top = content.y + ((content.height - c.line_height) / 2.0).max(0.0);
    let one_baseline = line_top + c.baseline;
    let accent = if c.disabled {
        Color::rgb(0xb0, 0xb0, 0xb0)
    } else {
        ACCENT
    };
    match c.kind {
        ControlType::Text | ControlType::Password => {
            if let Some((s, _)) = c.lines.first() {
                let x = content.x + c.line_x(0, content.width);
                text(out, x, one_baseline, s, c.color);
            }
        }
        ControlType::TextArea => {
            for (i, (s, _)) in c.lines.iter().enumerate() {
                let top = content.y + i as f32 * c.line_height;
                if top > content.bottom() {
                    break;
                }
                let x = content.x + c.line_x(i, content.width);
                text(out, x, top + c.baseline, s, c.color);
            }
        }
        ControlType::Submit
        | ControlType::Reset
        | ControlType::Button
        | ControlType::ImageButton => {
            if let Some((s, w)) = c.lines.first() {
                let x = content.x + ((content.width - w) / 2.0).max(0.0);
                text(out, x, one_baseline, s, c.color);
            }
        }
        ControlType::Select if !c.rows.is_empty() => {
            for (i, (label, w, selected)) in c.rows.iter().enumerate() {
                let top = content.y + i as f32 * c.line_height;
                if top >= content.bottom() {
                    break;
                }
                if *selected {
                    let r = Rect::new(content.x, top, content.width, c.line_height)
                        .intersection(&content);
                    if let Some(r) = r {
                        push(
                            out,
                            node,
                            clip,
                            Paint::Rect {
                                rect: r,
                                color: SELECTED_ROW,
                            },
                        );
                    }
                }
                let mut x = content.x + 4.0;
                if c.font.rtl {
                    x = content.right() - 4.0 - w;
                }
                text(out, x, top + c.baseline, label, c.color);
            }
        }
        ControlType::Select => {
            let rtl = c.font.rtl;
            if let Some((s, w)) = c.lines.first() {
                let clip_w = (content.width - SELECT_ARROW_W).max(0.0);
                let left = content.x + if rtl { content.width - clip_w } else { 0.0 };
                let r = Rect::new(left, content.y, clip_w, content.height);
                let x = if rtl { r.right() - w } else { r.x };
                let r = match clip {
                    Some(cl) => cl.intersection(&r).unwrap_or(Rect::new(r.x, r.y, 0.0, 0.0)),
                    None => r,
                };
                if !s.is_empty() {
                    push(
                        out,
                        node,
                        clip,
                        Paint::ClippedText {
                            clip: r,
                            x,
                            baseline: one_baseline,
                            text: s.clone(),
                            font: c.font,
                            color: c.color,
                        },
                    );
                }
            }
            if c.plain {
                return;
            }
            // The arrow: a small chevron.
            let cx = match rtl {
                true => content.x + SELECT_ARROW_W / 2.0,
                false => content.right() - SELECT_ARROW_W / 2.0,
            };
            let cy = content.y + content.height / 2.0;
            push(
                out,
                node,
                clip,
                Paint::Polyline {
                    points: vec![(cx - 4.0, cy - 2.0), (cx, cy + 2.0), (cx + 4.0, cy - 2.0)],
                    width: 1.5,
                    color: c.color,
                },
            );
        }
        ControlType::Checkbox => {
            let s = content.width.min(content.height);
            let r = Rect::new(content.x, content.y + (content.height - s) / 2.0, s, s);
            if c.checked {
                push(
                    out,
                    node,
                    clip,
                    Paint::RoundedRect {
                        rect: r,
                        radii: [2.0; 4],
                        color: accent,
                    },
                );
                push(
                    out,
                    node,
                    clip,
                    Paint::Polyline {
                        points: vec![
                            (r.x + s * 0.22, r.y + s * 0.52),
                            (r.x + s * 0.42, r.y + s * 0.72),
                            (r.x + s * 0.78, r.y + s * 0.3),
                        ],
                        width: (s / 7.0).max(1.5),
                        color: Color::WHITE,
                    },
                );
            } else {
                push(
                    out,
                    node,
                    clip,
                    Paint::RoundedRect {
                        rect: r,
                        radii: [2.0; 4],
                        color: Color::WHITE,
                    },
                );
                push(
                    out,
                    node,
                    clip,
                    Paint::RoundedBorder {
                        rect: r,
                        radii: [2.0; 4],
                        widths: [1.0; 4],
                        color: if c.disabled {
                            Color::rgb(0xc4, 0xc4, 0xc4)
                        } else {
                            EDGE
                        },
                        part: Vec::new(),
                    },
                );
            }
        }
        ControlType::Radio => {
            let s = content.width.min(content.height);
            let r = Rect::new(content.x, content.y + (content.height - s) / 2.0, s, s);
            push(
                out,
                node,
                clip,
                Paint::RoundedRect {
                    rect: r,
                    radii: circle(r),
                    color: Color::WHITE,
                },
            );
            push(
                out,
                node,
                clip,
                Paint::RoundedBorder {
                    rect: r,
                    radii: circle(r),
                    widths: [if c.checked { 1.5 } else { 1.0 }; 4],
                    color: if c.checked { accent } else { EDGE },
                    part: Vec::new(),
                },
            );
            if c.checked {
                let d = s * 0.25;
                let dot = Rect::new(r.x + d, r.y + d, s - 2.0 * d, s - 2.0 * d);
                push(
                    out,
                    node,
                    clip,
                    Paint::RoundedRect {
                        rect: dot,
                        radii: circle(dot),
                        color: accent,
                    },
                );
            }
        }
        ControlType::Range => {
            let cy = content.y + content.height / 2.0;
            let track = Rect::new(content.x, cy - 2.0, content.width, 4.0);
            push(
                out,
                node,
                clip,
                Paint::RoundedRect {
                    rect: track,
                    radii: [2.0; 4],
                    color: TRACK,
                },
            );
            push(
                out,
                node,
                clip,
                Paint::RoundedBorder {
                    rect: track,
                    radii: [2.0; 4],
                    widths: [1.0; 4],
                    color: Color::rgb(0xb2, 0xb2, 0xb2),
                    part: Vec::new(),
                },
            );
            let thumb_d = 16.0f32.min(content.height.max(8.0));
            let tx = content.x + c.fraction * (content.width - thumb_d).max(0.0);
            let filled = Rect::new(content.x, cy - 2.0, tx - content.x + thumb_d / 2.0, 4.0);
            push(
                out,
                node,
                clip,
                Paint::RoundedRect {
                    rect: filled,
                    radii: [2.0; 4],
                    color: accent,
                },
            );
            let thumb = Rect::new(tx, cy - thumb_d / 2.0, thumb_d, thumb_d);
            push(
                out,
                node,
                clip,
                Paint::RoundedRect {
                    rect: thumb,
                    radii: circle(thumb),
                    color: accent,
                },
            );
        }
        ControlType::Color => {
            let sw = Rect::new(
                content.x + 2.0,
                content.y + 2.0,
                (content.width - 4.0).max(0.0),
                (content.height - 4.0).max(0.0),
            );
            push(
                out,
                node,
                clip,
                Paint::Rect {
                    rect: sw,
                    color: c.swatch.unwrap_or(Color::BLACK),
                },
            );
            push(
                out,
                node,
                clip,
                Paint::RoundedBorder {
                    rect: sw,
                    radii: [0.0; 4],
                    widths: [1.0; 4],
                    color: EDGE,
                    part: Vec::new(),
                },
            );
        }
        ControlType::File => {
            let b = Rect::new(content.x, content.y, c.file_button_w, content.height);
            push(
                out,
                node,
                clip,
                Paint::RoundedRect {
                    rect: b,
                    radii: [3.0; 4],
                    color: TRACK,
                },
            );
            push(
                out,
                node,
                clip,
                Paint::RoundedBorder {
                    rect: b,
                    radii: [3.0; 4],
                    widths: [1.0; 4],
                    color: EDGE,
                    part: Vec::new(),
                },
            );
            if let [(button, _), (name, _)] = c.lines.as_slice() {
                text(out, b.x + 6.0, one_baseline, button, c.color);
                text(out, b.right() + 6.0, one_baseline, name, c.color);
            }
        }
        ControlType::Hidden => {}
    }
}
