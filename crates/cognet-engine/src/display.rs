//! Stage 4: layout boxes → display list.
//!
//! A flat list of paint commands in painting order. Each item records the
//! element it paints for, so the inspector can say which commands an element
//! produced. The shell rasterizes this list; it never looks at the DOM.

use crate::css::values::Color;
use crate::dom::{Document, NodeId};
use crate::image::RgbaImage;
use crate::layout::{ImageLayoutInfo, LayoutBox, LayoutTree, Rect};
use crate::style::Styles;
use crate::text::FontSpec;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    Rect {
        rect: Rect,
        color: Color,
    },
    Text {
        x: f32,
        baseline: f32,
        text: String,
        font: FontSpec,
        color: Color,
    },
    /// Decoded image pixels scaled into `rect`.
    Image {
        rect: Rect,
        image: Arc<RgbaImage>,
    },
    /// Text clipped to `clip` (an image's alt-text fallback).
    ClippedText {
        clip: Rect,
        x: f32,
        baseline: f32,
        text: String,
        font: FontSpec,
        color: Color,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct DisplayItem {
    pub node: Option<NodeId>,
    pub paint: Paint,
}

impl DisplayItem {
    /// Approximate bounds, for culling.
    pub fn bounds(&self) -> Rect {
        match &self.paint {
            Paint::Rect { rect, .. } => *rect,
            Paint::Image { rect, .. } => *rect,
            Paint::ClippedText { clip, .. } => *clip,
            Paint::Text {
                x,
                baseline,
                font,
                text,
                ..
            } => Rect::new(
                *x,
                baseline - font.size * 1.2,
                font.size * text.chars().count() as f32,
                font.size * 1.6,
            ),
        }
    }
}

#[derive(Clone, Debug)]
pub struct DisplayList {
    pub items: Vec<DisplayItem>,
    /// Canvas background (from the root element, or body if the root has
    /// none).
    pub canvas: Color,
    pub width: f32,
    pub height: f32,
}

impl DisplayList {
    pub fn items_for(&self, node: NodeId) -> usize {
        self.items.iter().filter(|i| i.node == Some(node)).count()
    }
}

pub fn build_display_list(doc: &Document, styles: &Styles, layout: &LayoutTree) -> DisplayList {
    let html = doc.document_element();
    let body = doc.body();
    let html_bg = html.and_then(|h| styles.get(h)).map(|s| s.background_color);
    let body_bg = body.and_then(|b| styles.get(b)).map(|s| s.background_color);
    // Background propagation to the canvas.
    let (canvas, skip_bg) = match (html_bg, body_bg) {
        (Some(h), _) if !h.is_transparent() => (h, html),
        (_, Some(b)) if !b.is_transparent() => (b, body),
        _ => (Color::WHITE, None),
    };
    let mut items = Vec::new();
    if let Some(root) = &layout.root {
        paint_box(root, styles, skip_bg, &layout.images, &mut items);
    }
    DisplayList {
        items,
        canvas,
        width: layout.viewport_width,
        height: layout.height,
    }
}

/// Paint an image's pixels, or its alt-text fallback box, into `content`.
fn paint_image(
    node: NodeId,
    content: Rect,
    info: Option<&ImageLayoutInfo>,
    styles: &Styles,
    out: &mut Vec<DisplayItem>,
) {
    let Some(info) = info else { return };
    if content.width <= 0.0 || content.height <= 0.0 {
        return;
    }
    if let Some(img) = &info.pixels {
        out.push(DisplayItem {
            node: Some(node),
            paint: Paint::Image {
                rect: content,
                image: img.clone(),
            },
        });
        return;
    }
    let Some(text) = &info.fallback_text else {
        return;
    };
    let st = styles.get(node).expect("styled");
    let edge = Color::rgb(0xb0, 0xb7, 0xc3);
    for rect in [
        Rect::new(content.x, content.y, content.width, 1.0),
        Rect::new(content.x, content.bottom() - 1.0, content.width, 1.0),
        Rect::new(content.x, content.y, 1.0, content.height),
        Rect::new(content.right() - 1.0, content.y, 1.0, content.height),
    ] {
        out.push(DisplayItem {
            node: Some(node),
            paint: Paint::Rect { rect, color: edge },
        });
    }
    let font = FontSpec {
        size: st.font_size,
        bold: st.is_bold(),
        mono: st.font_family == crate::style::FontFamily::Monospace,
    };
    out.push(DisplayItem {
        node: Some(node),
        paint: Paint::ClippedText {
            clip: content,
            x: content.x + 4.0,
            baseline: content.y + 2.0 + font.size,
            text: text.clone(),
            font,
            color: Color::rgb(0x55, 0x5f, 0x6d),
        },
    });
}

fn paint_box(
    b: &LayoutBox,
    styles: &Styles,
    skip_bg: Option<NodeId>,
    images: &HashMap<NodeId, ImageLayoutInfo>,
    out: &mut Vec<DisplayItem>,
) {
    if let Some(node) = b.node {
        let st = styles.get(node).expect("styled");
        let bb = b.dims.border_box();
        if !st.background_color.is_transparent() && Some(node) != skip_bg {
            out.push(DisplayItem {
                node: Some(node),
                paint: Paint::Rect {
                    rect: bb,
                    color: st.background_color,
                },
            });
        }
        let bw = b.dims.border;
        let sides = [
            (Rect::new(bb.x, bb.y, bb.width, bw.top), st.border_color[0]),
            (
                Rect::new(bb.right() - bw.right, bb.y, bw.right, bb.height),
                st.border_color[1],
            ),
            (
                Rect::new(bb.x, bb.bottom() - bw.bottom, bb.width, bw.bottom),
                st.border_color[2],
            ),
            (
                Rect::new(bb.x, bb.y, bw.left, bb.height),
                st.border_color[3],
            ),
        ];
        for (rect, color) in sides {
            if rect.width > 0.0 && rect.height > 0.0 && !color.is_transparent() {
                out.push(DisplayItem {
                    node: Some(node),
                    paint: Paint::Rect { rect, color },
                });
            }
        }
        if images.contains_key(&node) && b.lines.is_empty() && b.children.is_empty() {
            paint_image(node, b.dims.content, images.get(&node), styles, out);
        }
        if let Some(m) = &b.marker {
            out.push(DisplayItem {
                node: Some(node),
                paint: Paint::Text {
                    x: m.x,
                    baseline: m.baseline,
                    text: m.text.clone(),
                    font: m.font,
                    color: m.color,
                },
            });
        }
    }
    for c in &b.children {
        paint_box(c, styles, skip_bg, images, out);
    }
    for line in &b.lines {
        for ib in &line.inline_boxes {
            if let Some(st) = styles.get(ib.node) {
                if !st.background_color.is_transparent() {
                    out.push(DisplayItem {
                        node: Some(ib.node),
                        paint: Paint::Rect {
                            rect: ib.rect,
                            color: st.background_color,
                        },
                    });
                }
            }
        }
        for f in &line.fragments {
            if let Some(content) = f.image_content {
                // Inline image: its borders, then pixels or fallback.
                if let Some(st) = styles.get(f.owner) {
                    let bw = st.used_border();
                    let bb = f.rect;
                    let sides = [
                        (Rect::new(bb.x, bb.y, bb.width, bw[0]), st.border_color[0]),
                        (
                            Rect::new(bb.right() - bw[1], bb.y, bw[1], bb.height),
                            st.border_color[1],
                        ),
                        (
                            Rect::new(bb.x, bb.bottom() - bw[2], bb.width, bw[2]),
                            st.border_color[2],
                        ),
                        (Rect::new(bb.x, bb.y, bw[3], bb.height), st.border_color[3]),
                    ];
                    for (rect, color) in sides {
                        if rect.width > 0.0 && rect.height > 0.0 && !color.is_transparent() {
                            out.push(DisplayItem {
                                node: Some(f.owner),
                                paint: Paint::Rect { rect, color },
                            });
                        }
                    }
                }
                paint_image(f.owner, content, images.get(&f.owner), styles, out);
                continue;
            }
            out.push(DisplayItem {
                node: Some(f.owner),
                paint: Paint::Text {
                    x: f.rect.x,
                    baseline: f.baseline,
                    text: f.text.clone(),
                    font: f.font,
                    color: f.color,
                },
            });
            let thickness = (f.font.size / 14.0).max(1.0);
            let mut deco = |y: f32| {
                out.push(DisplayItem {
                    node: Some(f.owner),
                    paint: Paint::Rect {
                        rect: Rect::new(f.rect.x, y, f.rect.width, thickness),
                        color: f.color,
                    },
                });
            };
            if f.decoration.underline {
                deco(f.baseline + (f.font.size * 0.1).max(1.0));
            }
            if f.decoration.line_through {
                deco(f.baseline - f.font.size * 0.3);
            }
            if f.decoration.overline {
                deco(f.rect.y);
            }
        }
    }
}
