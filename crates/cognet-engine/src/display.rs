//! Stage 4: layout boxes → display list.
//!
//! A flat list of paint commands in painting order. Each item records the
//! element it paints for, so the inspector can say which commands an element
//! produced. The shell rasterizes this list; it never looks at the DOM.

use crate::css::values::Color;
use crate::dom::{Document, NodeId};
use crate::image::RgbaImage;
use crate::layout::{ImageLayoutInfo, Layer, LayoutBox, LayoutTree, Rect};
use crate::style::{BgPos, BgRepeat, BgSize, ComputedStyle, ObjectFit, Styles};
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
    /// The place of an `<iframe>`'s page, which whoever draws the list
    /// draws there.
    Frame {
        rect: Rect,
    },
    /// A filled rectangle with rounded corners (`border-radius`); radii are
    /// top-left, top-right, bottom-right, bottom-left.
    RoundedRect {
        rect: Rect,
        radii: [f32; 4],
        color: Color,
    },
    /// A rounded border: the ring between `rect` and `rect` shrunk by
    /// `widths` (top, right, bottom, left). When the sides differ in colour,
    /// `part` outlines the piece of the ring that has this one.
    RoundedBorder {
        rect: Rect,
        radii: [f32; 4],
        widths: [f32; 4],
        color: Color,
        part: Vec<(f32, f32)>,
    },
    /// A filled shape with straight sides (a border next to one of another
    /// colour).
    Polygon {
        points: Vec<(f32, f32)>,
        color: Color,
    },
    /// Connected line segments (a tick mark, a drop-down arrow).
    Polyline {
        points: Vec<(f32, f32)>,
        width: f32,
        color: Color,
    },
    /// A gradient filling `rect` (rounded by `radii`), 2.0. `geometry`
    /// gives the gradient's shape in document coordinates; `stops` are
    /// fractions along it.
    Gradient {
        rect: Rect,
        radii: [f32; 4],
        geometry: GradientGeometry,
        stops: Vec<(f32, Color)>,
        repeating: bool,
    },
    /// A `box-shadow` (2.0): the shape `rect` (rounded by `radii`) blurred
    /// by `blur` px. An outer shadow is not painted inside `cutout` (the
    /// element's border box); an inset one only inside it.
    Shadow {
        rect: Rect,
        radii: [f32; 4],
        blur: f32,
        color: Color,
        inset: bool,
        cutout: Rect,
        cutout_radii: [f32; 4],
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientGeometry {
    /// From (x0, y0) to (x1, y1).
    Linear { x0: f32, y0: f32, x1: f32, y1: f32 },
    /// Centre and radii.
    Radial { cx: f32, cy: f32, rx: f32, ry: f32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct DisplayItem {
    pub node: Option<NodeId>,
    pub paint: Paint,
    /// Clip rectangle in document coordinates (from `overflow` other than
    /// `visible` on an ancestor, or a background's border box).
    pub clip: Option<Rect>,
}

impl DisplayItem {
    /// Approximate bounds, for culling.
    pub fn bounds(&self) -> Rect {
        let b = self.paint_bounds();
        match &self.clip {
            Some(c) => b.intersection(c).unwrap_or(Rect::new(b.x, b.y, 0.0, 0.0)),
            None => b,
        }
    }

    fn paint_bounds(&self) -> Rect {
        match &self.paint {
            Paint::Rect { rect, .. }
            | Paint::RoundedRect { rect, .. }
            | Paint::RoundedBorder { rect, .. } => *rect,
            Paint::Image { rect, .. } | Paint::Frame { rect } => *rect,
            Paint::Gradient { rect, .. } => *rect,
            Paint::Shadow {
                rect,
                blur,
                inset,
                cutout,
                ..
            } => {
                if *inset {
                    *cutout
                } else {
                    let e = blur * 1.5;
                    Rect::new(
                        rect.x - e,
                        rect.y - e,
                        rect.width + 2.0 * e,
                        rect.height + 2.0 * e,
                    )
                }
            }
            Paint::ClippedText { clip, .. } => *clip,
            Paint::Polygon { points, .. } => {
                let xs = points.iter().map(|p| p.0);
                let ys = points.iter().map(|p| p.1);
                let (x0, y0) = (
                    xs.clone().fold(f32::MAX, f32::min),
                    ys.clone().fold(f32::MAX, f32::min),
                );
                Rect::new(
                    x0,
                    y0,
                    xs.fold(f32::MIN, f32::max) - x0,
                    ys.fold(f32::MIN, f32::max) - y0,
                )
            }
            Paint::Polyline { points, width, .. } => {
                let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                for &(x, y) in points {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                }
                Rect::new(
                    x0 - width,
                    y0 - width,
                    x1 - x0 + 2.0 * width,
                    y1 - y0 + 2.0 * width,
                )
            }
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
    /// `position: fixed` content (2.0), in window coordinates as laid out
    /// at scroll 0: painted over the page without scrolling.
    pub fixed: Vec<DisplayItem>,
    /// Canvas background (from the root element, or body if the root has
    /// none).
    pub canvas: Color,
    /// Whether the page itself says what it is. A page in a frame that
    /// doesn't lets the one around it through.
    pub painted: bool,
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
    let painted = skip_bg.is_some();
    let mut items = Vec::new();
    let mut fixed = Vec::new();
    if let Some(root) = &layout.root {
        let p = Painter {
            styles,
            skip_bg,
            images: &layout.images,
            backgrounds: &layout.backgrounds,
            clips: &layout.clips,
            scrollers: &layout.scrollers,
            fixed: std::cell::RefCell::new(Vec::new()),
            doc,
            window: Rect::new(0.0, 0.0, layout.viewport_width, layout.viewport_height),
        };
        p.paint_stack(root, None, &mut items);
        let mut layers = p.fixed.into_inner();
        layers.sort_by_key(|(z, _)| *z);
        fixed = layers.into_iter().flat_map(|(_, v)| v).collect();
    }
    apply_visibility_and_opacity(doc, styles, &mut items);
    apply_visibility_and_opacity(doc, styles, &mut fixed);
    DisplayList {
        items,
        fixed,
        canvas,
        painted,
        width: layout.viewport_width,
        height: layout.height,
    }
}

/// The part of a border that belongs to one side (top, right, bottom, left):
/// where two sides meet, the corner is split along the diagonal, which is
/// what makes a box without a size and with one coloured side a triangle.
/// `reach` extends the part inwards, up to where its two diagonals meet, for
/// a rounded border to be cut with.
fn side_shape(bb: Rect, widths: [f32; 4], side: usize, reach: bool) -> Vec<(f32, f32)> {
    // Seen from the side: its width, the widths of the sides at its start
    // and end, its length and the room behind it.
    let [t, r, b, l] = widths;
    let (w, start, end, length, room) = match side {
        0 => (t, l, r, bb.width, bb.height),
        1 => (r, t, b, bb.height, bb.width),
        2 => (b, l, r, bb.width, bb.height),
        _ => (l, t, b, bb.height, bb.width),
    };
    let mut depth = w;
    if reach {
        depth = room;
        if start + end > 0.0 {
            depth = depth.min(length * w / (start + end));
        }
    }
    let (s, e) = (start / w * depth, end / w * depth);
    let points = [(0.0, 0.0), (length, 0.0), (length - e, depth), (s, depth)];
    points
        .into_iter()
        .map(|(along, inwards)| match side {
            0 => (bb.x + along, bb.y + inwards),
            1 => (bb.right() - inwards, bb.y + along),
            2 => (bb.x + along, bb.bottom() - inwards),
            _ => (bb.x + inwards, bb.y + along),
        })
        .collect()
}

/// Paint the borders of a box; widths and colours are top, right, bottom,
/// left.
fn paint_borders(
    node: NodeId,
    bb: Rect,
    radii: [f32; 4],
    widths: [f32; 4],
    colors: [Color; 4],
    clip: Option<Rect>,
    out: &mut Vec<DisplayItem>,
) {
    let mut push = |paint| {
        out.push(DisplayItem {
            node: Some(node),
            paint,
            clip,
        })
    };
    let there: Vec<usize> = (0..4).filter(|&i| widths[i] > 0.0).collect();
    let Some(&first) = there.first() else { return };
    let one_color = there.iter().all(|&i| colors[i] == colors[first]);
    if one_color && colors[first].is_transparent() {
        return;
    }
    let rounded = radii.iter().any(|r| *r > 0.0);
    if rounded {
        for &i in if one_color { &there[..1] } else { &there[..] } {
            if colors[i].is_transparent() {
                continue;
            }
            push(Paint::RoundedBorder {
                rect: bb,
                radii,
                widths,
                color: colors[i],
                part: if one_color {
                    Vec::new()
                } else {
                    side_shape(bb, widths, i, true)
                },
            });
        }
        return;
    }
    let [t, r, b, l] = widths;
    for i in there {
        let color = colors[i];
        if color.is_transparent() {
            continue;
        }
        // One colour: the top and bottom take the corners.
        let between = (bb.height - t - b).max(0.0);
        let rect = match i {
            0 => Rect::new(bb.x, bb.y, bb.width, t),
            1 => Rect::new(bb.right() - r, bb.y + t, r, between),
            2 => Rect::new(bb.x, bb.bottom() - b, bb.width, b),
            _ => Rect::new(bb.x, bb.y + t, l, between),
        };
        let alone = widths[(i + 1) % 4] == 0.0 && widths[(i + 3) % 4] == 0.0;
        if one_color || alone {
            if rect.width > 0.0 && rect.height > 0.0 {
                push(Paint::Rect { rect, color });
            }
        } else {
            push(Paint::Polygon {
                points: side_shape(bb, widths, i, false),
                color,
            });
        }
    }
}

/// Background and borders of an inline replaced box (border box `bb`).
fn paint_inline_box(
    node: NodeId,
    st: &ComputedStyle,
    bb: Rect,
    clip: Option<Rect>,
    out: &mut Vec<DisplayItem>,
) {
    let radii: [f32; 4] = std::array::from_fn(|i| {
        st.border_radius[i]
            .resolve(bb.width)
            .unwrap_or(0.0)
            .min(bb.width / 2.0)
            .min(bb.height / 2.0)
            .max(0.0)
    });
    let rounded = radii.iter().any(|r| *r > 0.0);
    if !st.background_color.is_transparent() {
        out.push(DisplayItem {
            node: Some(node),
            paint: if rounded {
                Paint::RoundedRect {
                    rect: bb,
                    radii,
                    color: st.background_color,
                }
            } else {
                Paint::Rect {
                    rect: bb,
                    color: st.background_color,
                }
            },
            clip,
        });
    }
    paint_borders(
        node,
        bb,
        radii,
        st.used_border(),
        st.border_color,
        clip,
        out,
    );
}

/// `object-fit` and `object-position`: where the whole picture goes, and
/// the clip that keeps it inside its box.
fn fit_object(
    st: &ComputedStyle,
    img: &RgbaImage,
    content: Rect,
    clip: Option<Rect>,
) -> (Rect, Option<Rect>) {
    let (iw, ih) = (img.css_size().0 as f32, img.css_size().1 as f32);
    if st.object_fit == ObjectFit::Fill || iw <= 0.0 || ih <= 0.0 {
        return (content, clip);
    }
    let contain = (content.width / iw).min(content.height / ih);
    let scale = match st.object_fit {
        ObjectFit::Fill => return (content, clip),
        ObjectFit::Contain => contain,
        ObjectFit::Cover => (content.width / iw).max(content.height / ih),
        ObjectFit::None => 1.0,
        ObjectFit::ScaleDown => contain.min(1.0),
    };
    let (w, h) = (iw * scale, ih * scale);
    let at = |p: BgPos, free: f32| match p {
        BgPos::Px(v) => v,
        BgPos::Percent(q) => free * q / 100.0,
    };
    let rect = Rect::new(
        content.x + at(st.object_position.0, content.width - w),
        content.y + at(st.object_position.1, content.height - h),
        w,
        h,
    );
    let spills = w > content.width + 0.01 || h > content.height + 0.01;
    let clip = if spills || st.object_position != (BgPos::Percent(50.0), BgPos::Percent(50.0)) {
        clip_with(clip, content)
    } else {
        clip
    };
    (rect, clip)
}

/// Paint an image's pixels, or its alt-text fallback box, into `content`.
fn paint_image(
    node: NodeId,
    content: Rect,
    info: Option<&ImageLayoutInfo>,
    styles: &Styles,
    clip: Option<Rect>,
    out: &mut Vec<DisplayItem>,
) {
    let Some(info) = info else { return };
    if let Some(c) = &info.control {
        crate::paint_control::paint_control(node, content, c, clip, out);
        return;
    }
    if content.width <= 0.0 || content.height <= 0.0 {
        return;
    }
    if info.frame {
        out.push(DisplayItem {
            node: Some(node),
            paint: Paint::Frame { rect: content },
            clip,
        });
        return;
    }
    if let Some(img) = &info.pixels {
        let (rect, clip) = match styles.get(node) {
            Some(st) => fit_object(st, img, content, clip),
            None => (content, clip),
        };
        out.push(DisplayItem {
            node: Some(node),
            paint: Paint::Image {
                rect,
                image: img.clone(),
            },
            clip,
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
            clip,
        });
    }
    let font = st.font();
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
        clip,
    });
}

struct Painter<'a> {
    styles: &'a Styles,
    skip_bg: Option<NodeId>,
    images: &'a HashMap<NodeId, ImageLayoutInfo>,
    backgrounds: &'a HashMap<NodeId, Arc<RgbaImage>>,
    clips: &'a HashMap<NodeId, Rect>,
    scrollers: &'a [crate::layout::Scroller],
    /// Fixed layers found while painting: (z-index, their paint).
    fixed: std::cell::RefCell<Vec<(i32, Vec<DisplayItem>)>>,
    doc: &'a Document,
    window: Rect,
}

impl Painter<'_> {
    /// What lies behind an open dialog or popover, over the whole window.
    fn backdrop(&self, node: NodeId, out: &mut Vec<DisplayItem>) {
        let own = self.doc.node(node).children.iter();
        let own = own
            .filter(|c| self.doc.tag(**c) == Some(crate::dom::BACKDROP_TAG))
            .find_map(|c| self.styles.get(*c));
        let color = match own {
            Some(st) if st.display == crate::style::Display::None => return,
            Some(st) => {
                let c = st.background_color;
                Color {
                    a: (f32::from(c.a) * st.opacity.clamp(0.0, 1.0)).round() as u8,
                    ..c
                }
            }
            None if self.doc.is_modal(node) => Color {
                r: 0,
                g: 0,
                b: 0,
                a: 26,
            },
            None => return,
        };
        if !color.is_transparent() {
            out.push(DisplayItem {
                node: None,
                paint: Paint::Rect {
                    rect: self.window,
                    color,
                },
                clip: None,
            });
        }
    }
}

fn clip_with(a: Option<Rect>, b: Rect) -> Option<Rect> {
    match a {
        Some(a) => Some(a.intersection(&b).unwrap_or(Rect::new(b.x, b.y, 0.0, 0.0))),
        None => Some(b),
    }
}

impl Painter<'_> {
    /// Paint a box as the root of a stacking layer: positioned boxes with a
    /// negative z-index first, then the box and its normal-flow content,
    /// then floats, then positioned boxes by z-index (document order for
    /// equal values).
    fn paint_stack(&self, b: &LayoutBox, clip: Option<Rect>, out: &mut Vec<DisplayItem>) {
        let mut normal = Vec::new();
        let mut floats: Vec<(&LayoutBox, Option<Rect>)> = Vec::new();
        // Each with the clip where it was found: a positioned box sits under
        // its containing block in the layout tree, so that is the clip of
        // the boxes that really contain it.
        let mut positioned: Vec<(i32, &LayoutBox, Option<Rect>)> = Vec::new();
        self.paint_flow(b, clip, true, &mut normal, &mut floats, &mut positioned);
        positioned.sort_by_key(|(z, b, _)| (*z, b.order));
        for (_, pb, pclip) in positioned.iter().filter(|(z, ..)| *z < 0) {
            self.paint_stack(pb, *pclip, out);
        }
        out.append(&mut normal);
        for (fb, fclip) in floats {
            self.paint_stack(fb, fclip, out);
        }
        for (_, pb, pclip) in positioned.iter().filter(|(z, ..)| *z >= 0) {
            self.paint_stack(pb, *pclip, out);
        }
    }

    fn paint_flow<'b>(
        &self,
        b: &'b LayoutBox,
        clip: Option<Rect>,
        is_root: bool,
        out: &mut Vec<DisplayItem>,
        floats: &mut Vec<(&'b LayoutBox, Option<Rect>)>,
        positioned: &mut Vec<(i32, &'b LayoutBox, Option<Rect>)>,
    ) {
        if !is_root {
            match b.layer {
                Layer::Normal => {}
                Layer::Float => {
                    floats.push((b, clip));
                    return;
                }
                Layer::Positioned { z } => {
                    positioned.push((z, b, clip));
                    return;
                }
                Layer::Fixed { z } => {
                    let mut own = Vec::new();
                    let st = b.node.and_then(|n| self.styles.get(n));
                    if let Some(n) = b.node.filter(|_| st.is_some_and(|s| s.top_layer > 0)) {
                        self.backdrop(n, &mut own);
                    }
                    self.paint_stack(b, None, &mut own);
                    self.fixed.borrow_mut().push((z, own));
                    return;
                }
            }
        }
        let mut child_clip = clip;
        if let Some(node) = b.node {
            let st = self.styles.get(node).expect("styled");
            self.paint_background_and_borders(b, node, st, clip, out);
            if self.images.contains_key(&node) && b.lines.is_empty() && b.children.is_empty() {
                paint_image(
                    node,
                    b.dims.content,
                    self.images.get(&node),
                    self.styles,
                    clip,
                    out,
                );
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
                    clip,
                });
            }
            if let Some(r) = self.clips.get(&node) {
                child_clip = clip_with(clip, *r);
            }
        }
        for c in &b.children {
            self.paint_flow(c, child_clip, false, out, floats, positioned);
        }
        self.paint_lines(b, child_clip, out);
        self.paint_scroll_thumb(b, clip, out);
    }

    /// A thin bar at the right of a scrolling box that shows how far its
    /// content is scrolled.
    fn paint_scroll_thumb(&self, b: &LayoutBox, clip: Option<Rect>, out: &mut Vec<DisplayItem>) {
        let Some(node) = b.node else {
            return;
        };
        let Some(s) = self.scrollers.iter().find(|s| s.node == node) else {
            return;
        };
        if s.max <= 0.5 || s.rect.height < 12.0 {
            return;
        }
        let track = s.rect.height - 4.0;
        let len = (track * s.rect.height / (s.rect.height + s.max))
            .max(16.0)
            .min(track);
        let y = s.rect.y + 2.0 + (track - len) * (s.offset / s.max);
        out.push(DisplayItem {
            node: Some(node),
            paint: Paint::RoundedRect {
                rect: Rect::new(s.rect.right() - 6.0, y, 4.0, len),
                radii: [2.0; 4],
                color: Color {
                    r: 120,
                    g: 120,
                    b: 120,
                    a: 150,
                },
            },
            clip,
        });
    }

    fn paint_background_and_borders(
        &self,
        b: &LayoutBox,
        node: NodeId,
        st: &ComputedStyle,
        clip: Option<Rect>,
        out: &mut Vec<DisplayItem>,
    ) {
        let bb = b.dims.border_box();
        let radii: [f32; 4] = std::array::from_fn(|i| {
            st.border_radius[i]
                .resolve(bb.width)
                .unwrap_or(0.0)
                .min(bb.width / 2.0)
                .min(bb.height / 2.0)
                .max(0.0)
        });
        let rounded = radii.iter().any(|r| *r > 0.0);
        // Outer shadows go under the background, last layer first.
        for sh in st.box_shadow.iter().rev().filter(|s| !s.inset) {
            let r = Rect::new(
                bb.x + sh.dx - sh.spread,
                bb.y + sh.dy - sh.spread,
                (bb.width + 2.0 * sh.spread).max(0.0),
                (bb.height + 2.0 * sh.spread).max(0.0),
            );
            out.push(DisplayItem {
                node: Some(node),
                paint: Paint::Shadow {
                    rect: r,
                    radii: radii.map(|x| {
                        if x > 0.0 {
                            (x + sh.spread).max(0.0)
                        } else {
                            0.0
                        }
                    }),
                    blur: sh.blur,
                    color: sh.color,
                    inset: false,
                    cutout: bb,
                    cutout_radii: radii,
                },
                clip,
            });
        }
        let masked = st.background_mask().is_some();
        if !st.background_color.is_transparent() && !masked && Some(node) != self.skip_bg {
            out.push(DisplayItem {
                node: Some(node),
                paint: if rounded {
                    Paint::RoundedRect {
                        rect: bb,
                        radii,
                        color: st.background_color,
                    }
                } else {
                    Paint::Rect {
                        rect: bb,
                        color: st.background_color,
                    }
                },
                clip,
            });
        }
        if let Some(g) = &st.background_gradient {
            if !masked && (Some(node) != self.skip_bg || st.background_color.is_transparent()) {
                out.push(gradient_item(node, g, bb, radii, clip));
            }
        }
        if let Some(img) = self.backgrounds.get(&node) {
            if !masked {
                let how = (
                    st.background_size,
                    st.background_position,
                    st.background_repeat,
                );
                paint_background_image(node, how, b, img, clip, out);
            } else if !st.background_color.is_transparent() {
                // Until the mask arrives nothing is painted, as in other
                // browsers.
                let how = (st.mask_size, st.mask_position, st.mask_repeat);
                let tinted = Arc::new(img.tinted(st.background_color));
                paint_background_image(node, how, b, &tinted, clip, out);
            }
        }
        // Inset shadows: inside the padding box, over the background.
        for sh in st.box_shadow.iter().rev().filter(|s| s.inset) {
            let pb = b.dims.padding_box();
            let r = Rect::new(
                pb.x + sh.dx + sh.spread,
                pb.y + sh.dy + sh.spread,
                (pb.width - 2.0 * sh.spread).max(0.0),
                (pb.height - 2.0 * sh.spread).max(0.0),
            );
            out.push(DisplayItem {
                node: Some(node),
                paint: Paint::Shadow {
                    rect: r,
                    radii,
                    blur: sh.blur,
                    color: sh.color,
                    inset: true,
                    cutout: pb,
                    cutout_radii: radii,
                },
                clip,
            });
        }
        let bw = b.dims.border;
        paint_borders(
            node,
            bb,
            radii,
            [bw.top, bw.right, bw.bottom, bw.left],
            b.border_colors.unwrap_or(st.border_color),
            clip,
            out,
        );
    }

    fn paint_lines(&self, b: &LayoutBox, clip: Option<Rect>, out: &mut Vec<DisplayItem>) {
        for line in &b.lines {
            for ib in &line.inline_boxes {
                // An image or form control paints its own box below.
                let replaced = line
                    .fragments
                    .iter()
                    .any(|f| f.owner == ib.node && f.image_content.is_some());
                if replaced {
                    continue;
                }
                if let Some(st) = self.styles.get(ib.node) {
                    let bw = st.used_border();
                    let pt = st.padding[0].resolve(0.0).unwrap_or(0.0) + bw[0];
                    let pb = st.padding[2].resolve(0.0).unwrap_or(0.0) + bw[2];
                    let decorated = bw.iter().any(|w| *w > 0.0)
                        || pt > 0.0
                        || pb > 0.0
                        || st
                            .border_radius
                            .iter()
                            .any(|r| r.resolve(1.0).is_some_and(|v| v > 0.0));
                    if decorated {
                        // Vertical padding and borders spread past the
                        // line's text without moving it (CSS 2 10.6.1).
                        let rect = Rect::new(
                            ib.rect.x,
                            ib.rect.y - pt,
                            ib.rect.width,
                            ib.rect.height + pt + pb,
                        );
                        paint_inline_box(ib.node, st, rect, clip, out);
                    } else if !st.background_color.is_transparent() {
                        out.push(DisplayItem {
                            node: Some(ib.node),
                            paint: Paint::Rect {
                                rect: ib.rect,
                                color: st.background_color,
                            },
                            clip,
                        });
                    }
                }
            }
            for f in &line.fragments {
                if let Some(content) = f.image_content {
                    // Inline image or control: its background and borders,
                    // then pixels, fallback or the control's content.
                    if let Some(st) = self.styles.get(f.owner) {
                        paint_inline_box(f.owner, st, f.rect, clip, out);
                    }
                    paint_image(
                        f.owner,
                        content,
                        self.images.get(&f.owner),
                        self.styles,
                        clip,
                        out,
                    );
                    continue;
                }
                if f.text.is_empty() {
                    // An inline-block's place on the line: it paints itself.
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
                    clip,
                });
                let thickness = (f.font.size / 14.0).max(1.0);
                let mut deco = |y: f32| {
                    out.push(DisplayItem {
                        node: Some(f.owner),
                        paint: Paint::Rect {
                            rect: Rect::new(f.rect.x, y, f.rect.width, thickness),
                            color: f.color,
                        },
                        clip,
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
}

/// Most tiles one background image may produce.
const MAX_TILES: usize = 4000;

/// Tile a background image over a box's border box, sized by
/// `background-size` against the padding box and positioned by
/// `background-position`.
fn paint_background_image(
    node: NodeId,
    (size, position, repeat): (BgSize, (BgPos, BgPos), BgRepeat),
    b: &LayoutBox,
    img: &Arc<RgbaImage>,
    clip: Option<Rect>,
    out: &mut Vec<DisplayItem>,
) {
    let area = b.dims.padding_box();
    let paint_area = b.dims.border_box();
    if img.width == 0 || img.height == 0 || area.width <= 0.0 || area.height <= 0.0 {
        return;
    }
    let (iw, ih) = (img.css_size().0 as f32, img.css_size().1 as f32);
    let (w, h) = match size {
        BgSize::Auto => (iw, ih),
        BgSize::Cover => {
            let s = (area.width / iw).max(area.height / ih);
            (iw * s, ih * s)
        }
        BgSize::Contain => {
            let s = (area.width / iw).min(area.height / ih);
            (iw * s, ih * s)
        }
        BgSize::Explicit(sw, sh) => {
            let w = sw.and_then(|s| s.resolve(area.width));
            let h = sh.and_then(|s| s.resolve(area.height));
            match (w, h) {
                (Some(w), Some(h)) => (w, h),
                (Some(w), None) => (w, w * ih / iw),
                (None, Some(h)) => (h * iw / ih, h),
                (None, None) => (iw, ih),
            }
        }
    };
    if w < 0.5 || h < 0.5 {
        return;
    }
    let pos = |p: BgPos, room: f32| match p {
        BgPos::Px(v) => v,
        BgPos::Percent(q) => room * q / 100.0,
    };
    let x0 = area.x + pos(position.0, area.width - w);
    let y0 = area.y + pos(position.1, area.height - h);
    let (rx, ry) = match repeat {
        BgRepeat::Repeat => (true, true),
        BgRepeat::RepeatX => (true, false),
        BgRepeat::RepeatY => (false, true),
        BgRepeat::NoRepeat => (false, false),
    };
    let start = |o: f32, lo: f32, step: f32, rep: bool| {
        if rep {
            o - ((o - lo) / step).ceil().max(0.0) * step
        } else {
            o
        }
    };
    let xs = start(x0, paint_area.x, w, rx);
    let ys = start(y0, paint_area.y, h, ry);
    let tile_clip = clip_with(clip, paint_area);
    let mut count = 0;
    let mut y = ys;
    loop {
        let mut x = xs;
        loop {
            out.push(DisplayItem {
                node: Some(node),
                paint: Paint::Image {
                    rect: Rect::new(x, y, w, h),
                    image: img.clone(),
                },
                clip: tile_clip,
            });
            count += 1;
            x += w;
            if !rx || x >= paint_area.right() || count >= MAX_TILES {
                break;
            }
        }
        y += h;
        if !ry || y >= paint_area.bottom() || count >= MAX_TILES {
            break;
        }
    }
}

/// The display item for a gradient background over `bb`.
fn gradient_item(
    node: NodeId,
    g: &crate::style::effects::Gradient,
    bb: Rect,
    radii: [f32; 4],
    clip: Option<Rect>,
) -> DisplayItem {
    use crate::style::effects::GradientKind;
    let (geometry, len) = match g.kind {
        GradientKind::Linear { angle } => {
            let a = angle.to_radians();
            let (dx, dy) = (a.sin(), -a.cos());
            let len = (bb.width * dx).abs() + (bb.height * dy).abs();
            let (cx, cy) = (bb.x + bb.width / 2.0, bb.y + bb.height / 2.0);
            (
                GradientGeometry::Linear {
                    x0: cx - dx * len / 2.0,
                    y0: cy - dy * len / 2.0,
                    x1: cx + dx * len / 2.0,
                    y1: cy + dy * len / 2.0,
                },
                len,
            )
        }
        GradientKind::Radial { circle, cx, cy } => {
            let (px, py) = (bb.x + bb.width * cx, bb.y + bb.height * cy);
            // farthest-corner, the default size.
            let fx = (px - bb.x).abs().max((bb.right() - px).abs());
            let fy = (py - bb.y).abs().max((bb.bottom() - py).abs());
            let (rx, ry) = if circle {
                let r = (fx * fx + fy * fy).sqrt();
                (r, r)
            } else {
                (fx * std::f32::consts::SQRT_2, fy * std::f32::consts::SQRT_2)
            };
            (
                GradientGeometry::Radial {
                    cx: px,
                    cy: py,
                    rx: rx.max(0.5),
                    ry: ry.max(0.5),
                },
                rx.max(ry),
            )
        }
    };
    DisplayItem {
        node: Some(node),
        paint: Paint::Gradient {
            rect: bb,
            radii,
            geometry,
            stops: g.resolved_stops(len),
            repeating: g.repeating,
        },
        clip,
    }
}

fn scale_alpha(c: &mut Color, f: f32) {
    c.a = (c.a as f32 * f).round().clamp(0.0, 255.0) as u8;
}

/// `visibility: hidden` drops an element's own paint; `opacity` fades an
/// element and everything inside it (applied to each paint command, which
/// matches group opacity wherever the element's parts don't overlap).
fn apply_visibility_and_opacity(doc: &Document, styles: &Styles, items: &mut Vec<DisplayItem>) {
    let mut cache: HashMap<NodeId, f32> = HashMap::new();
    let mut opacity = |n: NodeId| -> f32 {
        if let Some(v) = cache.get(&n) {
            return *v;
        }
        let mut f = 1.0;
        let mut cur = Some(n);
        while let Some(e) = cur {
            if let Some(st) = styles.get(e) {
                f *= st.opacity;
            }
            cur = doc.parent_element(e);
        }
        cache.insert(n, f);
        f
    };
    items.retain(|it| {
        let hidden = it.node.and_then(|n| styles.get(n));
        // A page in the page is there or not, nothing between.
        let faded = matches!(it.paint, Paint::Frame { .. });
        hidden.is_none_or(|st| !st.invisible)
            && !(faded && it.node.is_some_and(|n| opacity(n) < 0.02))
    });
    for it in items.iter_mut() {
        let Some(n) = it.node else { continue };
        let f = opacity(n);
        if f >= 0.999 {
            continue;
        }
        match &mut it.paint {
            Paint::Rect { color, .. }
            | Paint::Text { color, .. }
            | Paint::RoundedRect { color, .. }
            | Paint::RoundedBorder { color, .. }
            | Paint::Polyline { color, .. }
            | Paint::Polygon { color, .. }
            | Paint::ClippedText { color, .. }
            | Paint::Shadow { color, .. } => scale_alpha(color, f),
            Paint::Gradient { stops, .. } => {
                for (_, c) in stops.iter_mut() {
                    scale_alpha(c, f);
                }
            }
            Paint::Frame { .. } => {}
            Paint::Image { image, .. } => {
                let mut img = (**image).clone();
                for px in img.pixels.as_chunks_mut::<4>().0 {
                    px[3] = (px[3] as f32 * f).round() as u8;
                }
                for fr in img.frames.iter_mut() {
                    for px in fr.pixels.as_chunks_mut::<4>().0 {
                        px[3] = (px[3] as f32 * f).round() as u8;
                    }
                }
                img.has_alpha = true;
                *image = Arc::new(img);
            }
        }
    }
}
