//! Stage 4: layout boxes → display list.
//!
//! A flat list of paint commands in painting order. Each item records the
//! element it paints for, so the inspector can say which commands an element
//! produced. The shell rasterizes this list; it never looks at the DOM.

use crate::borders::{self, Borders};
use crate::css::values::Color;
use crate::dom::{Document, NodeId};
use crate::image::RgbaImage;
use crate::layout::kids::{Kid, Painted};
use crate::layout::{ImageLayoutInfo, Layer, LayoutBox, LayoutTree, Rect, Turned};
use crate::style::visual::{Filter, Matrix, Outline};
use crate::style::{BgPos, BgRepeat, BgSize, BorderStyle, ComputedStyle, ObjectFit, Styles};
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
        text: Arc<str>,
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
    /// The place of a film's captions and controls, which whoever draws the
    /// list draws there: they change while it plays.
    Controls {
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
    /// Everything up to the [`Paint::End`] that belongs to it is painted on
    /// its own first, and then together.
    Begin(Arc<Group>),
    End,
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

/// How things painted together get onto what is below them.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// Around all that is in it, before its filters and its matrix.
    pub bounds: Rect,
    /// From where it is laid out to where it is seen.
    pub matrix: Option<Matrix>,
    pub opacity: f32,
    pub filters: Vec<Filter>,
    /// The shape cut out of it, where it was laid out.
    pub shape: Option<Outline>,
    /// Which of [`crate::style::visual::BLENDS`] mixes it with what is
    /// below.
    pub blend: u8,
    /// Filters for what is behind this box (with its corners' radii).
    pub behind: Option<(Vec<Filter>, Rect, [f32; 4])>,
}

impl Group {
    /// Around what it paints, where it is seen.
    pub fn seen(&self) -> Rect {
        let mut r = self.bounds;
        if let Some(s) = &self.shape {
            let b = s.bounds();
            r = r.intersection(&b).unwrap_or(Rect::new(r.x, r.y, 0.0, 0.0));
        }
        let mut e: f32 = 0.0;
        for f in &self.filters {
            e += f.reach();
        }
        if let Some((_, b, _)) = &self.behind {
            r = r.union(b);
        }
        let r = Rect::new(r.x - e, r.y - e, r.width + 2.0 * e, r.height + 2.0 * e);
        match &self.matrix {
            Some(m) => m.around(r),
            None => r,
        }
    }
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
    /// What keeps it inside (from `overflow` other than `visible` on an
    /// ancestor, or a background's border box), in document coordinates.
    pub clip: Option<Clip>,
}

/// A clip: a rectangle, and the round corners inside it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clip {
    pub rect: Rect,
    /// Its innermost [`Round`] in [`DisplayList::rounds`], counted from 1;
    /// 0 if there is none.
    pub round: u32,
}

impl From<Rect> for Clip {
    fn from(rect: Rect) -> Clip {
        Clip { rect, round: 0 }
    }
}

impl std::ops::Deref for Clip {
    type Target = Rect;
    fn deref(&self) -> &Rect {
        &self.rect
    }
}

/// A box with round corners that what is in it doesn't reach over.
#[derive(Clone, Debug, PartialEq)]
pub struct Round {
    pub rect: Rect,
    /// Top left, top right, bottom right, bottom left.
    pub radii: [f32; 4],
    /// The one around it, as in [`Clip::round`].
    pub within: u32,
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

    /// Whether it is so far above or below that it can't be seen: quicker
    /// to say than where it is.
    pub fn is_far(&self, seen: &Rect) -> bool {
        match &self.paint {
            Paint::Text { baseline, font, .. } => {
                let e = font.size * 2.0;
                baseline + e < seen.y || baseline - e > seen.bottom()
            }
            Paint::Rect { rect, .. } => rect.bottom() < seen.y || rect.y > seen.bottom(),
            _ => false,
        }
    }

    /// Around all that it can paint: letters can stick out a little.
    pub fn reach(&self) -> Rect {
        let (Paint::Text { font, .. } | Paint::ClippedText { font, .. }) = &self.paint else {
            return self.bounds();
        };
        let r = self.paint_bounds();
        let e = font.size * 0.6;
        let r = Rect::new(r.x - e, r.y - e, r.width + 2.0 * e, r.height + 2.0 * e);
        match &self.clip {
            Some(c) => r.intersection(c).unwrap_or(Rect::new(r.x, r.y, 0.0, 0.0)),
            None => r,
        }
    }

    fn paint_bounds(&self) -> Rect {
        match &self.paint {
            Paint::Rect { rect, .. }
            | Paint::RoundedRect { rect, .. }
            | Paint::RoundedBorder { rect, .. } => *rect,
            Paint::Image { rect, .. } | Paint::Frame { rect } | Paint::Controls { rect } => *rect,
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
            Paint::Begin(g) => g.seen(),
            Paint::End => Rect::new(0.0, 0.0, 0.0, 0.0),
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
    /// What [`Clip::round`] refers to.
    pub rounds: Vec<Round>,
}

impl Default for DisplayList {
    fn default() -> DisplayList {
        DisplayList {
            items: Vec::new(),
            fixed: Vec::new(),
            canvas: Color::WHITE,
            painted: false,
            width: 0.0,
            height: 0.0,
            rounds: Vec::new(),
        }
    }
}

impl DisplayList {
    /// The round corners of a clip, from the outside in.
    pub fn rounds_of(&self, clip: Option<Clip>) -> Vec<u32> {
        let mut all = Vec::new();
        let mut at = clip.map_or(0, |c| c.round);
        while let Some(r) = self.rounds.get((at as usize).wrapping_sub(1)) {
            all.push(at);
            at = r.within;
        }
        all.reverse();
        all
    }

    pub fn items_for(&self, node: NodeId) -> usize {
        self.items.iter().filter(|i| i.node == Some(node)).count()
    }
}

pub fn build_display_list(doc: &Document, styles: &Styles, layout: &LayoutTree) -> DisplayList {
    build(doc, styles, layout, false)
}

/// The same with nothing taken from the last time.
pub fn build_anew(doc: &Document, styles: &Styles, layout: &LayoutTree) -> DisplayList {
    build(doc, styles, layout, true)
}

fn build(doc: &Document, styles: &Styles, layout: &LayoutTree, anew: bool) -> DisplayList {
    let html = doc.document_element();
    let body = doc.body();
    // The background of the root element, or of the body if that has none,
    // is the whole page's.
    let has = |n: &NodeId| {
        styles.get(*n).is_some_and(|s| {
            let picture = layout.backgrounds.contains_key(n) || s.background_gradient.is_some();
            (picture || !s.background_color.is_transparent()) && s.background_mask().is_none()
        })
    };
    let skip_bg = html.filter(has).or(body.filter(has));
    let color = skip_bg
        .and_then(|n| styles.get(n))
        .map(|s| s.background_color);
    let plain = crate::css::plain_paper();
    let canvas = color
        .filter(|c| !c.is_transparent() && !plain)
        .unwrap_or(Color::WHITE);
    let painted = skip_bg.is_some();
    // A little more than there are lines and boxes.
    let much = layout.root.as_ref().map_or(0, |r| {
        r.children.kids().iter().map(|k| k.arc().whole.weight).sum()
    });
    let mut items = Vec::with_capacity(usize::min(much, 1 << 20));
    let mut fixed = Vec::new();
    let mut rounds = Vec::new();
    let mut grouped = Default::default();
    if let Some(root) = &layout.root {
        let p = Painter {
            styles,
            skip_bg,
            plain,
            images: &layout.images,
            layout,
            backgrounds: &layout.backgrounds,
            clips: &layout.clips,
            scrollers: &layout.scrollers,
            rounds: Default::default(),
            fixed: std::cell::RefCell::new(Vec::new()),
            turned: &layout.turned,
            outlines: &layout.outlines,
            grouped: Default::default(),
            fade: std::cell::Cell::new(1.0),
            loose: std::cell::Cell::new(0),
            anew: anew || plain,
            page: [html, body],
            doc,
            window: Rect::new(0.0, 0.0, layout.viewport_width, layout.viewport_height),
        };
        if let Some(n) = skip_bg {
            p.paint_canvas(n, root, layout, &mut items);
        }
        p.paint_stack(root, None, &mut items);
        grouped = p.grouped.into_inner();
        rounds = p.rounds.into_inner();
        let mut layers = p.fixed.into_inner();
        layers.sort_by_key(|(z, _)| *z);
        fixed = layers.into_iter().flat_map(|(_, v)| v).collect();
    }
    let faint = faint(styles, layout, &grouped);
    for list in [&mut items, &mut fixed] {
        apply_visibility_and_opacity(doc, styles, (&grouped, faint), list);
    }
    DisplayList {
        items,
        fixed,
        canvas,
        painted,
        width: layout.viewport_width,
        height: layout.height,
        rounds,
    }
}

/// Background and borders of an inline replaced box (border box `bb`).
fn paint_inline_box(
    node: NodeId,
    st: &ComputedStyle,
    bb: Rect,
    clip: Option<Clip>,
    out: &mut Vec<DisplayItem>,
) {
    let radii = radii_of(st, bb);
    let rounded = radii.iter().any(|r| *r > 0.0);
    if !st.background_color.is_transparent() && !crate::css::plain_paper() {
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
    let borders = Borders {
        radii,
        widths: st.used_border(),
        colors: st.border_color,
        styles: st.border_style,
    };
    borders::paint(node, bb, &borders, clip, out);
}

/// `object-fit` and `object-position`: where the whole picture goes, and
/// the clip that keeps it inside its box.
fn fit_object(
    st: &ComputedStyle,
    (iw, ih): (u32, u32),
    content: Rect,
    clip: Option<Clip>,
) -> (Rect, Option<Clip>) {
    let (iw, ih) = (iw as f32, ih as f32);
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
    clip: Option<Clip>,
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
    let controls = DisplayItem {
        node: Some(node),
        paint: Paint::Controls { rect: content },
        clip,
    };
    if let Some(img) = &info.pixels {
        // A film's pictures come in the size they are shown.
        let live = info.intrinsic.filter(|_| img.live.is_some());
        let size = live.unwrap_or(img.css_size());
        let (rect, clip) = match styles.get(node) {
            Some(st) => fit_object(st, size, content, clip),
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
        out.extend(info.controls.then_some(controls));
        return;
    }
    out.extend(info.controls.then_some(controls));
    let Some(text) = &info.fallback_text else {
        return;
    };
    let st = styles.get(node).unwrap_or(crate::style::unstyled());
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
    /// Printing without backgrounds.
    plain: bool,
    images: &'a HashMap<NodeId, Arc<ImageLayoutInfo>>,
    layout: &'a LayoutTree,
    backgrounds: &'a HashMap<NodeId, Arc<RgbaImage>>,
    clips: &'a HashMap<NodeId, Rect>,
    scrollers: &'a [crate::layout::Scroller],
    rounds: std::cell::RefCell<Vec<Round>>,
    /// Fixed layers found while painting: (z-index, their paint).
    fixed: std::cell::RefCell<Vec<(i32, Vec<DisplayItem>)>>,
    turned: &'a HashMap<NodeId, Turned>,
    outlines: &'a HashMap<NodeId, Outline>,
    /// Elements whose opacity is that of a group.
    grouped: std::cell::RefCell<std::collections::HashSet<NodeId>>,
    /// The opacity of all groups around what is painted now.
    fade: std::cell::Cell<f32>,
    /// How often something was painted that can change though its box is the
    /// same: pictures, controls and scroll bars.
    loose: std::cell::Cell<usize>,
    /// Take nothing from the last time.
    anew: bool,
    /// `<html>` and `<body>`, whose background may be that of the window.
    page: [Option<NodeId>; 2],
    doc: &'a Document,
    window: Rect,
}

impl Painter<'_> {
    /// The picture or gradient of `node` behind the whole page. It is laid
    /// out for the root element and repeated from there.
    fn paint_canvas(
        &self,
        node: NodeId,
        root: &LayoutBox,
        layout: &LayoutTree,
        out: &mut Vec<DisplayItem>,
    ) {
        let Some(st) = self.styles.get(node).filter(|_| !self.plain) else {
            return;
        };
        let all = Rect::new(
            0.0,
            0.0,
            layout.width.max(layout.viewport_width),
            layout.height.max(layout.viewport_height),
        );
        let area = root.dims.padding_box();
        if let Some(g) = &st.background_gradient {
            let (w, h) = (area.width.max(1.0), area.height.max(1.0));
            let mut y = area.y - ((area.y - all.y) / h).ceil().max(0.0) * h;
            let mut count = 0;
            while y < all.bottom() && count < 200 {
                let tile = Rect::new(area.x, y, w, h);
                out.push(gradient_item(node, g, tile, [0.0; 4], None));
                y += h;
                count += 1;
            }
        }
        if let Some(img) = self.backgrounds.get(&node) {
            let how = (
                &st.background_size,
                st.background_position,
                st.background_repeat,
            );
            paint_background_image(node, how, (area, all), img, None, out);
        }
    }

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

pub(crate) fn clip_with(a: Option<Clip>, b: Rect) -> Option<Clip> {
    Some(match a {
        Some(a) => Clip {
            rect: a.intersection(&b).unwrap_or(Rect::new(b.x, b.y, 0.0, 0.0)),
            round: a.round,
        },
        None => b.into(),
    })
}

/// `outline`: a ring around the border box `bb`, over what is in the box,
/// that takes no room. Its corners follow those of the border.
fn paint_outline(
    node: NodeId,
    st: &ComputedStyle,
    bb: Rect,
    clip: Option<Clip>,
    out: &mut Vec<DisplayItem>,
) {
    let Some(o) = st.visual.as_ref().and_then(|v| v.outline.as_ref()) else {
        return;
    };
    let by = o.offset + o.width;
    let r = Rect::new(
        bb.x - by,
        bb.y - by,
        bb.width + 2.0 * by,
        bb.height + 2.0 * by,
    );
    if r.width <= 0.0 || r.height <= 0.0 {
        return;
    }
    let radii = radii_of(st, bb).map(|c| match c > 0.0 {
        true => (c + by).max(0.0),
        false => 0.0,
    });
    let borders = Borders {
        radii,
        widths: [o.width; 4],
        colors: [o.color.unwrap_or(st.color); 4],
        styles: [o.style; 4],
    };
    borders::paint(node, r, &borders, clip, out);
}

/// The radii of a box's corners, of its border box `bb`.
fn radii_of(st: &ComputedStyle, bb: Rect) -> [f32; 4] {
    std::array::from_fn(|i| {
        st.border_radius[i]
            .resolve(bb.width)
            .unwrap_or(0.0)
            .min(bb.width / 2.0)
            .min(bb.height / 2.0)
            .max(0.0)
    })
}

impl Painter<'_> {
    /// `clip` with the box `inner` inside it, whose corners are as round as
    /// those of the border box `bb` leave them.
    fn clip_round(
        &self,
        clip: Option<Clip>,
        st: &ComputedStyle,
        bb: Rect,
        inner: Rect,
    ) -> Option<Clip> {
        let radii = radii_of(st, bb);
        let clip = clip_with(clip, inner)?;
        let by = [
            inner.y - bb.y,
            bb.right() - inner.right(),
            bb.bottom() - inner.bottom(),
            inner.x - bb.x,
        ];
        let (rect, radii) = borders::shrunk(bb, radii, by);
        if radii.iter().all(|r| *r < 0.5) {
            return Some(clip);
        }
        let mut rounds = self.rounds.borrow_mut();
        let new = Round {
            rect,
            radii,
            within: clip.round,
        };
        // The same one is asked for more than once.
        if rounds.last() != Some(&new) {
            rounds.push(new);
        }
        Some(Clip {
            round: rounds.len() as u32,
            ..clip
        })
    }

    /// The clip for a picture or page that is a box's content, if the box
    /// has round corners.
    fn clip_content(
        &self,
        clip: Option<Clip>,
        node: NodeId,
        bb: Rect,
        content: Rect,
    ) -> Option<Clip> {
        match self.styles.get(node) {
            Some(st) if radii_of(st, bb).iter().any(|r| *r > 0.0) => {
                let control = self.images.get(&node).is_some_and(|i| i.control.is_some());
                if control {
                    return clip;
                }
                self.clip_round(clip, st, bb, content)
            }
            _ => clip,
        }
    }

    /// Paint a box with all that is in it as one layer. What `opacity`,
    /// `transform`, `filter` and the like do is done to the whole.
    fn paint_stack(&self, b: &LayoutBox, clip: Option<Clip>, out: &mut Vec<DisplayItem>) {
        let group = b.node.and_then(|n| Some((n, self.group(n, &b.dims)?)));
        let Some((node, mut g)) = group else {
            return self.paint_layers(b, clip, out);
        };
        let turned = self.turned.get(&node);
        if turned.is_some_and(|t| t.holds) {
            let mut planes = Vec::new();
            self.paint_deep(b, Matrix::ONE, &mut planes);
            // What is further away first.
            planes.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, g, items) in planes {
                self.finish(g, items, clip, 0, out);
            }
            return;
        }
        if turned.is_some_and(|t| t.hides_back && t.matrix.shows_back()) {
            return;
        }
        let first = self.rounds.borrow().len();
        let before = self.fade.get();
        self.fade.set(before * g.opacity);
        self.grouped.borrow_mut().insert(node);
        let mut inner = Vec::new();
        self.paint_layers(b, None, &mut inner);
        self.fade.set(before);
        g.matrix = turned.map(|t| t.matrix);
        self.finish(g, inner, clip, first, out);
    }

    /// The group that an element's style asks for, still without bounds and
    /// matrix.
    fn group(&self, node: NodeId, dims: &crate::layout::Dimensions) -> Option<Group> {
        let st = self.styles.get(node)?;
        let turned = self.turned.contains_key(&node);
        let v = st.visual.as_ref();
        let paints = |v: &crate::style::visual::Visual| {
            !v.filter.is_empty()
                || !v.backdrop.is_empty()
                || v.clip.is_some()
                || v.blend != 0
                || v.isolated
        };
        if st.opacity >= 1.0 && !turned && !v.is_some_and(|v| paints(v)) {
            return None;
        }
        let bb = dims.border_box();
        let shape = self.outlines.get(&node).cloned();
        Some(Group {
            bounds: bb,
            matrix: None,
            opacity: st.opacity.clamp(0.0, 1.0),
            filters: v.map_or(Vec::new(), |v| v.filter.clone()),
            shape,
            blend: v.map_or(0, |v| v.blend),
            behind: v
                .filter(|v| !v.backdrop.is_empty())
                .map(|v| (v.backdrop.clone(), bb, radii_of(st, bb))),
        })
    }

    /// Put a group's items into the list, as a group only if it must be.
    fn finish(
        &self,
        mut g: Group,
        mut inner: Vec<DisplayItem>,
        clip: Option<Clip>,
        first_round: usize,
        out: &mut Vec<DisplayItem>,
    ) {
        if (inner.is_empty() && g.behind.is_none()) || g.opacity <= 0.0 {
            return;
        }
        let blends = inner
            .iter()
            .any(|i| matches!(&i.paint, Paint::Begin(g) if g.blend != 0));
        let moved = g
            .matrix
            .as_ref()
            .map_or(Some((0.0, 0.0)), Matrix::only_moves);
        let simple = g.filters.is_empty()
            && g.shape.is_none()
            && g.blend == 0
            && g.behind.is_none()
            && !blends;
        if let Some(by) = moved.filter(|_| simple) {
            let whole = g.opacity >= 0.999;
            if whole || apart(&inner) {
                if !whole {
                    for i in &mut inner {
                        fade_paint(&mut i.paint, g.opacity);
                    }
                }
                self.carry(&mut inner, first_round, by, clip);
                out.append(&mut inner);
                return;
            }
        }
        let mut all: Option<Rect> = None;
        for i in &inner {
            let r = i.bounds();
            if r.width > 0.0 && r.height > 0.0 {
                all = Some(all.map_or(r, |a| a.union(&r)));
            }
        }
        g.bounds = match all {
            Some(r) => r,
            None if g.behind.is_some() => Rect::new(g.bounds.x, g.bounds.y, 0.0, 0.0),
            None => return,
        };
        let item = |paint| DisplayItem {
            node: None,
            paint,
            clip,
        };
        out.push(item(Paint::Begin(Arc::new(g))));
        out.append(&mut inner);
        out.push(item(Paint::End));
    }

    /// Move items that were painted without anything around them to their
    /// place in `clip`.
    fn carry(
        &self,
        items: &mut [DisplayItem],
        first_round: usize,
        (dx, dy): (f32, f32),
        clip: Option<Clip>,
    ) {
        let outer = clip.map_or(0, |c| c.round);
        if let Some(own) = self.rounds.borrow_mut().get_mut(first_round..) {
            for r in own {
                r.rect.x += dx;
                r.rect.y += dy;
                if r.within == 0 {
                    r.within = outer;
                }
            }
        }
        let mut depth = 0;
        for i in items {
            if matches!(i.paint, Paint::End) {
                depth -= 1;
            }
            if dx != 0.0 || dy != 0.0 {
                move_paint(&mut i.paint, dx, dy);
            }
            // What is in a group is clipped where that is painted.
            if depth == 0 {
                i.clip = match i.clip {
                    None => clip,
                    Some(c) => {
                        let r =
                            Rect::new(c.rect.x + dx, c.rect.y + dy, c.rect.width, c.rect.height);
                        let round = if c.round == 0 { outer } else { c.round };
                        match clip {
                            Some(o) => clip_with(Some(o), r).map(|n| Clip { round, ..n }),
                            None => Some(Clip { rect: r, round }),
                        }
                    }
                };
            } else if let Some(c) = &mut i.clip {
                c.rect.x += dx;
                c.rect.y += dy;
            }
            if matches!(i.paint, Paint::Begin(_)) {
                depth += 1;
            }
        }
    }

    /// The planes of a box whose children share its space
    /// (`transform-style: preserve-3d`), each with how near it is.
    fn paint_deep(
        &self,
        b: &LayoutBox,
        above: Matrix,
        planes: &mut Vec<(f32, Group, Vec<DisplayItem>)>,
    ) {
        let Some(node) = b.node else { return };
        let Some(mut g) = self.group(node, &b.dims) else {
            return;
        };
        let turned = self.turned.get(&node);
        let matrix = turned.map_or(above, |t| above.times(&t.matrix));
        self.grouped.borrow_mut().insert(node);
        let mut inner = Vec::new();
        let mut deeper = Vec::new();
        if turned.is_some_and(|t| t.holds) {
            let (mut floats, mut positioned) = (Vec::new(), Vec::new());
            self.paint_flow(b, None, true, &mut inner, &mut floats, &mut positioned);
            for (f, c) in floats {
                self.paint_stack(f, c, &mut inner);
            }
            positioned.sort_by_key(|(z, b, _)| (*z, self.layout.place(b)));
            for (_, p, c) in positioned {
                let deep = p.node.and_then(|n| self.turned.get(&n));
                if deep.is_some_and(|t| t.deep) {
                    deeper.push(p);
                } else {
                    self.paint_stack(p, c, &mut inner);
                }
            }
        } else {
            self.paint_layers(b, None, &mut inner);
        }
        if !turned.is_some_and(|t| t.hides_back && matrix.shows_back()) {
            g.matrix = Some(matrix.pressed());
            planes.push((matrix.depth(b.dims.border_box()), g, inner));
        }
        for c in deeper {
            self.paint_deep(c, matrix, planes);
        }
    }

    /// Paint a box as the root of a stacking layer: positioned boxes with a
    /// negative z-index first, then the box and its normal-flow content,
    /// then floats, then positioned boxes by z-index (document order for
    /// equal values).
    fn paint_layers(&self, b: &LayoutBox, clip: Option<Clip>, out: &mut Vec<DisplayItem>) {
        let from = out.len();
        let mut floats: Vec<(&LayoutBox, Option<Clip>)> = Vec::new();
        // Each with the clip where it was found: a positioned box sits under
        // its containing block in the layout tree, so that is the clip of
        // the boxes that really contain it.
        let mut positioned: Vec<(i32, &LayoutBox, Option<Clip>)> = Vec::new();
        self.paint_flow(b, clip, true, out, &mut floats, &mut positioned);
        positioned.sort_by_key(|(z, b, _)| (*z, self.layout.place(b)));
        if positioned.first().is_some_and(|(z, ..)| *z < 0) {
            let mut normal = out.split_off(from);
            for (_, pb, pclip) in positioned.iter().filter(|(z, ..)| *z < 0) {
                self.paint_stack(pb, *pclip, out);
            }
            out.append(&mut normal);
        }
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
        clip: Option<Clip>,
        is_root: bool,
        out: &mut Vec<DisplayItem>,
        floats: &mut Vec<(&'b LayoutBox, Option<Clip>)>,
        positioned: &mut Vec<(i32, &'b LayoutBox, Option<Clip>)>,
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
                    // The groups around it don't hold it, but fade it.
                    let fade = self.fade.replace(1.0);
                    self.paint_stack(b, None, &mut own);
                    self.fade.set(fade);
                    if fade < 0.999 {
                        let whole = Group {
                            bounds: self.window,
                            matrix: None,
                            opacity: fade,
                            filters: Vec::new(),
                            shape: None,
                            blend: 0,
                            behind: None,
                        };
                        let first = self.rounds.borrow().len();
                        let items = std::mem::take(&mut own);
                        self.finish(whole, items, None, first, &mut own);
                    }
                    self.fixed.borrow_mut().push((z, own));
                    return;
                }
            }
        }
        let small = b.whole.weight <= FEW && !b.whole.layered && !self.anew;
        if !small || !b.node.is_some_and(|n| self.is_alone(n)) {
            return self.paint_box(b, clip, out, floats, positioned);
        }
        let (from, first) = (out.len(), self.rounds.borrow().len());
        let loose = self.loose.get();
        self.paint_box(b, None, out, floats, positioned);
        if first == self.rounds.borrow().len() && loose == self.loose.get() {
            let at = (b.dims.content.x, b.dims.content.y);
            let items = out[from..].to_vec();
            let _ = b.whole.paint.set(Painted { at, items });
        }
        if clip.is_some() {
            self.carry(&mut out[from..], first, (0.0, 0.0), clip);
        }
    }

    /// Whether nothing but its box says how an element is painted.
    fn is_alone(&self, n: NodeId) -> bool {
        !self.page.contains(&Some(n)) && !self.layout.around.contains(&n)
    }

    /// A small box is painted as it was, if it is the same and maybe in
    /// another place. What changes by itself is never kept.
    fn paint_again(&self, k: &Kid, clip: Option<Clip>, out: &mut Vec<DisplayItem>) -> bool {
        let b = k.arc();
        let Some(p) = b.whole.paint.get().filter(|_| !self.anew) else {
            return false;
        };
        if b.layer != Layer::Normal || !b.node.is_some_and(|n| self.is_alone(n)) {
            return false;
        }
        let (from, first) = (out.len(), self.rounds.borrow().len());
        out.extend_from_slice(&p.items);
        let c = &b.dims.content;
        let by = (c.x + k.by().0 - p.at.0, c.y + k.by().1 - p.at.1);
        if clip.is_some() || by != (0.0, 0.0) {
            self.carry(&mut out[from..], first, by, clip);
        }
        true
    }

    fn paint_box<'b>(
        &self,
        b: &'b LayoutBox,
        clip: Option<Clip>,
        out: &mut Vec<DisplayItem>,
        floats: &mut Vec<(&'b LayoutBox, Option<Clip>)>,
        positioned: &mut Vec<(i32, &'b LayoutBox, Option<Clip>)>,
    ) {
        let mut child_clip = clip;
        if let Some(node) = b.node {
            let st = self.styles.get(node).unwrap_or(crate::style::unstyled());
            // Its picture may still be on its way.
            let waits = st.background_image.is_some() || st.background_mask().is_some();
            if waits || self.doc.tag(node).is_some_and(crate::layout::is_replaced) {
                self.loose.set(self.loose.get() + 1);
            }
            self.paint_background_and_borders(b, node, st, clip, out);
            if self.images.contains_key(&node) && b.lines.is_empty() && b.children.is_empty() {
                self.loose.set(self.loose.get() + 1);
                paint_image(
                    node,
                    b.dims.content,
                    self.images.get(&node).map(|i| &**i),
                    self.styles,
                    self.clip_content(clip, node, b.dims.border_box(), b.dims.content),
                    out,
                );
            }
            if let Some(m) = &b.marker {
                out.push(DisplayItem {
                    node: Some(node),
                    paint: Paint::Text {
                        x: m.x,
                        baseline: m.baseline,
                        text: m.text.as_str().into(),
                        font: m.font,
                        color: m.color,
                    },
                    clip,
                });
            }
            if !b.rules.is_empty() {
                self.paint_rules(b, node, st, clip, out);
            }
            if let Some(r) = self.clips.get(&node) {
                child_clip = self.clip_round(clip, st, b.dims.border_box(), *r);
            }
        }
        for k in b.children.kids() {
            if !self.paint_again(k, child_clip, out) {
                self.paint_flow(k.there(), child_clip, false, out, floats, positioned);
            }
        }
        self.paint_lines(b, child_clip, out);
        self.paint_scroll_thumb(b, clip, out);
        if let Some(node) = b.node {
            let st = self.styles.get(node).unwrap_or(crate::style::unstyled());
            paint_outline(node, st, b.dims.border_box(), clip, out);
        }
    }

    /// The lines between columns, as if each were the left border of a box.
    fn paint_rules(
        &self,
        b: &LayoutBox,
        node: NodeId,
        st: &ComputedStyle,
        clip: Option<Clip>,
        out: &mut Vec<DisplayItem>,
    ) {
        let Some(c) = st.visual.as_ref().and_then(|v| v.columns.as_ref()) else {
            return;
        };
        if c.rule_width <= 0.0 || matches!(c.rule_style, BorderStyle::None | BorderStyle::Hidden) {
            return;
        }
        for r in &b.rules {
            let borders = Borders {
                radii: [0.0; 4],
                widths: [0.0, 0.0, 0.0, c.rule_width],
                colors: [c.rule_color.unwrap_or(st.color); 4],
                styles: [c.rule_style; 4],
            };
            borders::paint(node, *r, &borders, clip, out);
        }
    }

    /// A thin bar at the right of a scrolling box that shows how far its
    /// content is scrolled.
    fn paint_scroll_thumb(&self, b: &LayoutBox, clip: Option<Clip>, out: &mut Vec<DisplayItem>) {
        let Some(node) = b.node else {
            return;
        };
        let Some(s) = self.scrollers.iter().find(|s| s.node == node) else {
            return;
        };
        self.paint_thumb_across(node, s, clip, out);
        if !s.by_hand.1 || s.max <= 0.5 || s.rect.height < 12.0 {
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

    /// The same along the bottom, for what is wider than its box.
    fn paint_thumb_across(
        &self,
        node: NodeId,
        s: &crate::layout::Scroller,
        clip: Option<Clip>,
        out: &mut Vec<DisplayItem>,
    ) {
        let room = s.max_x - s.min_x;
        if !s.by_hand.0 || room <= 0.5 || s.rect.width < 12.0 || s.rect.height < 8.0 {
            return;
        }
        let track = s.rect.width - 4.0;
        let len = (track * s.rect.width / (s.rect.width + room))
            .max(16.0)
            .min(track);
        let x = s.rect.x + 2.0 + (track - len) * ((s.offset_x - s.min_x) / room);
        out.push(DisplayItem {
            node: Some(node),
            paint: Paint::RoundedRect {
                rect: Rect::new(x, s.rect.bottom() - 6.0, len, 4.0),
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
        clip: Option<Clip>,
        out: &mut Vec<DisplayItem>,
    ) {
        let bb = b.dims.border_box();
        let mut radii = radii_of(st, bb);
        // The sides on which it was cut in two are straight.
        if b.cut.0 {
            (radii[0], radii[1]) = (0.0, 0.0);
        }
        if b.cut.1 {
            (radii[2], radii[3]) = (0.0, 0.0);
        }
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
        let masked = st.background_mask().is_some() || self.plain;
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
            if !masked && Some(node) != self.skip_bg {
                out.push(gradient_item(node, g, bb, radii, clip));
            }
        }
        let own = Some(node) != self.skip_bg && !self.plain;
        if let Some(img) = self.backgrounds.get(&node).filter(|_| own) {
            self.loose.set(self.loose.get() + 1);
            let b = (b.dims.padding_box(), b.dims.border_box());
            let clip = if rounded {
                self.clip_round(clip, st, bb, bb)
            } else {
                clip
            };
            if !masked {
                let how = (
                    &st.background_size,
                    st.background_position,
                    st.background_repeat,
                );
                paint_background_image(node, how, b, img, clip, out);
            } else if !st.background_color.is_transparent() {
                // Until the mask arrives nothing is painted, as in other
                // browsers.
                let how = (&st.mask_size, st.mask_position, st.mask_repeat);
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
        let borders = Borders {
            radii,
            widths: [bw.top, bw.right, bw.bottom, bw.left],
            colors: b.border_colors.unwrap_or(st.border_color),
            // Of borders that cells share, only the colours are known here.
            styles: match b.border_colors {
                Some(_) => [BorderStyle::Solid; 4],
                None => st.border_style,
            },
        };
        borders::paint(node, bb, &borders, clip, out);
    }

    /// `text-shadow`: the text again, moved, in another colour and blurred.
    fn text_shadows(
        &self,
        f: &crate::layout::Fragment,
        shadows: &[crate::style::effects::Shadow],
        clip: Option<Clip>,
        out: &mut Vec<DisplayItem>,
    ) {
        for s in shadows.iter().rev().filter(|s| s.color.a > 0) {
            let item = |clip| DisplayItem {
                node: Some(f.owner),
                paint: Paint::Text {
                    x: f.rect.x + s.dx,
                    baseline: f.baseline + s.dy,
                    text: f.text.as_str().into(),
                    font: f.font,
                    color: s.color,
                },
                clip,
            };
            if s.blur < 0.5 {
                out.push(item(clip));
                continue;
            }
            let blurred = Group {
                bounds: f.rect,
                matrix: None,
                opacity: 1.0,
                filters: vec![Filter::Blur(s.blur / 2.0)],
                shape: None,
                blend: 0,
                behind: None,
            };
            let first = self.rounds.borrow().len();
            self.finish(blurred, vec![item(None)], clip, first, out);
        }
    }

    fn paint_lines(&self, b: &LayoutBox, clip: Option<Clip>, out: &mut Vec<DisplayItem>) {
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
                    let decorated = bw.iter().any(|w| *w > 0.0)
                        || st
                            .border_radius
                            .iter()
                            .any(|r| r.resolve(1.0).is_some_and(|v| v > 0.0));
                    if decorated {
                        paint_inline_box(ib.node, st, ib.rect, clip, out);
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
                    self.loose.set(self.loose.get() + 1);
                    // Inline image or control: its background and borders,
                    // then pixels, fallback or the control's content.
                    let dims = crate::layout::Dimensions {
                        content: f.rect,
                        ..Default::default()
                    };
                    let group = self.group(f.owner, &dims);
                    let first = self.rounds.borrow().len();
                    let mut own = Vec::new();
                    let clip_in = clip.filter(|_| group.is_none());
                    if let Some(st) = self.styles.get(f.owner) {
                        paint_inline_box(f.owner, st, f.rect, clip_in, &mut own);
                    }
                    paint_image(
                        f.owner,
                        content,
                        self.images.get(&f.owner).map(|i| &**i),
                        self.styles,
                        self.clip_content(clip_in, f.owner, f.rect, content),
                        &mut own,
                    );
                    if let Some(st) = self.styles.get(f.owner) {
                        paint_outline(f.owner, st, f.rect, clip_in, &mut own);
                    }
                    match group {
                        Some(mut g) => {
                            self.grouped.borrow_mut().insert(f.owner);
                            let turned = self.turned.get(&f.owner);
                            g.matrix = turned.map(|t| t.matrix);
                            if !turned.is_some_and(|t| t.hides_back && t.matrix.shows_back()) {
                                self.finish(g, own, clip, first, out);
                            }
                        }
                        None => out.append(&mut own),
                    }
                    continue;
                }
                if f.text.is_empty() {
                    // An inline-block's place on the line: it paints itself.
                    continue;
                }
                if let Some(l) = self
                    .styles
                    .get(f.owner)
                    .and_then(|s| s.text_shadow.as_ref())
                {
                    self.text_shadows(f, l, clip, out);
                }
                out.push(DisplayItem {
                    node: Some(f.owner),
                    paint: Paint::Text {
                        x: f.rect.x,
                        baseline: f.baseline,
                        text: f.text.as_str().into(),
                        font: f.font,
                        color: f.color,
                    },
                    clip,
                });
                let d = f.decoration;
                if d.any() {
                    decoration_lines(f, clip, out);
                }
            }
            // Outlines go over the line's text.
            for ib in &line.inline_boxes {
                let owns = |f: &crate::layout::Fragment| f.owner == ib.node;
                if line
                    .fragments
                    .iter()
                    .any(|f| owns(f) && f.image_content.is_some())
                {
                    continue;
                }
                if let Some(st) = self.styles.get(ib.node) {
                    paint_outline(ib.node, st, ib.rect, clip, out);
                }
            }
        }
    }
}

/// The underline, overline and line through a run of text, as the box that
/// asks for them says (CSS Text Decoration 3).
fn decoration_lines(f: &crate::layout::Fragment, clip: Option<Clip>, out: &mut Vec<DisplayItem>) {
    use crate::style::LineStyle;
    let d = f.decoration;
    let color = d.color.unwrap_or(f.color);
    let t = d
        .thickness
        .map_or((f.font.size / 14.0).max(1.0), |t| t as f32 / 64.0);
    if t <= 0.0 || color.a == 0 {
        return;
    }
    let (x0, w) = (f.rect.x, f.rect.width);
    let mut put = |paint: Paint| {
        out.push(DisplayItem {
            node: Some(f.owner),
            paint,
            clip,
        })
    };
    let mut line = |y: f32| {
        let rect = |x: f32, y: f32, w: f32, h: f32| Paint::Rect {
            rect: Rect::new(x, y, w, h),
            color,
        };
        match d.style {
            LineStyle::Solid => put(rect(x0, y, w, t)),
            LineStyle::Double => {
                put(rect(x0, y, w, t));
                put(rect(x0, y + 2.0 * t, w, t));
            }
            LineStyle::Dotted | LineStyle::Dashed => {
                let (on, off) = if d.style == LineStyle::Dotted {
                    (t, t)
                } else {
                    (3.0 * t, 2.0 * t)
                };
                let mut x = x0;
                while x < x0 + w {
                    put(rect(x, y, on.min(x0 + w - x), t));
                    x += on + off;
                }
            }
            LineStyle::Wavy => {
                let step = 2.0 * t.max(1.0);
                let mut points = Vec::new();
                let mut x = x0;
                let mut up = true;
                while x <= x0 + w {
                    points.push((x, y + t / 2.0 + if up { -t } else { t }));
                    x += step;
                    up = !up;
                }
                put(Paint::Polyline {
                    points,
                    width: t,
                    color,
                });
            }
        }
    };
    if d.underline {
        let descent = f.rect.y + f.rect.height - f.baseline;
        let y = match d.offset {
            Some(o) => f.baseline + o as f32 / 64.0,
            None if d.under => f.baseline + descent,
            None => f.baseline + (f.font.size * 0.1).max(1.0),
        };
        line(y);
    }
    if d.line_through {
        line(f.baseline - f.font.size * 0.3);
    }
    if d.overline {
        line(f.rect.y);
    }
}

/// What is painted is kept for boxes with so much in them at most: larger
/// ones are put together from those in them.
const FEW: usize = 24;

/// Most tiles one background image may produce.
const MAX_TILES: usize = 4000;

/// Tile a background image over a box's border box, sized by
/// `background-size` against the padding box and positioned by
/// `background-position`.
fn paint_background_image(
    node: NodeId,
    (size, position, repeat): (&BgSize, (BgPos, BgPos), BgRepeat),
    (area, paint_area): (Rect, Rect),
    img: &Arc<RgbaImage>,
    clip: Option<Clip>,
    out: &mut Vec<DisplayItem>,
) {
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
            let w = sw.as_ref().and_then(|s| s.resolve_size(area.width));
            let h = sh.as_ref().and_then(|s| s.resolve_size(area.height));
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
    clip: Option<Clip>,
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
/// element and everything inside it. That of boxes is up to their groups;
/// here it is applied to each paint command of elements without a box,
/// which looks the same wherever the element's parts don't overlap.
/// Whether an element's opacity counts that isn't the opacity of a group.
fn faint(
    styles: &Styles,
    layout: &LayoutTree,
    grouped: &std::collections::HashSet<NodeId>,
) -> bool {
    let thin = |n: &&NodeId| styles.get(**n).is_some_and(|s| s.opacity < 1.0);
    layout
        .around
        .iter()
        .filter(thin)
        .any(|n| !grouped.contains(n))
}

fn apply_visibility_and_opacity(
    doc: &Document,
    styles: &Styles,
    (grouped, faint): (&std::collections::HashSet<NodeId>, bool),
    items: &mut Vec<DisplayItem>,
) {
    let seen = |i: &DisplayItem| {
        !i.node
            .and_then(|n| styles.get(n))
            .is_some_and(|s| s.invisible)
    };
    if !faint {
        return items.retain(seen);
    }
    // How faint each node is, worked out once for each: from the nearest
    // one known on the way up, then down again.
    let mut cache: Vec<f32> = vec![f32::NAN; doc.nodes.len()];
    let mut chain = Vec::new();
    let mut opacity = |n: NodeId| -> f32 {
        let known = |c: &[f32], e: NodeId| c.get(e.0).copied().filter(|v| !v.is_nan());
        if let Some(v) = known(&cache, n) {
            return v;
        }
        let mut f = 1.0;
        let mut cur = Some(n);
        while let Some(e) = cur {
            if let Some(v) = known(&cache, e) {
                f = v;
                break;
            }
            chain.push(e);
            cur = doc.flat_parent(e);
        }
        while let Some(e) = chain.pop() {
            if let Some(st) = styles.get(e).filter(|_| !grouped.contains(&e)) {
                f *= st.opacity;
            }
            if let Some(c) = cache.get_mut(e.0) {
                *c = f;
            }
        }
        f
    };
    items.retain(|it| {
        let hidden = it.node.and_then(|n| styles.get(n));
        // A page in the page is there or not, nothing between.
        let faded = matches!(it.paint, Paint::Frame { .. } | Paint::Controls { .. });
        hidden.is_none_or(|st| !st.invisible)
            && !(faded && it.node.is_some_and(|n| opacity(n) < 0.02))
    });
    for it in items.iter_mut() {
        let Some(n) = it.node else { continue };
        let f = opacity(n);
        if f < 0.999 {
            fade_paint(&mut it.paint, f);
        }
    }
}

/// Paint something with that much opacity.
fn fade_paint(paint: &mut Paint, f: f32) {
    match paint {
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
        Paint::Frame { .. } | Paint::Controls { .. } | Paint::Begin(_) | Paint::End => {}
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

/// Whether no two of these paint over each other, so that fading each is
/// the same as fading all of them together.
fn apart(items: &[DisplayItem]) -> bool {
    if items.len() > 12 {
        return false;
    }
    let plain = |i: &DisplayItem| {
        !matches!(
            i.paint,
            Paint::Begin(_)
                | Paint::End
                | Paint::Image { .. }
                | Paint::Frame { .. }
                | Paint::Controls { .. }
        )
    };
    items.iter().all(plain)
        && (0..items.len()).all(|a| {
            (0..a).all(|b| {
                let both = items[a].bounds().intersection(&items[b].bounds());
                both.is_none_or(|r| r.width <= 0.01 || r.height <= 0.01)
            })
        })
}

/// Move what is painted.
fn move_paint(paint: &mut Paint, dx: f32, dy: f32) {
    let by = |r: &mut Rect| {
        r.x += dx;
        r.y += dy;
    };
    match paint {
        Paint::Rect { rect, .. }
        | Paint::Image { rect, .. }
        | Paint::Frame { rect }
        | Paint::Controls { rect }
        | Paint::RoundedRect { rect, .. }
        | Paint::RoundedBorder { rect, .. } => {
            by(rect);
            if let Paint::RoundedBorder { part, .. } = paint {
                for p in part {
                    p.0 += dx;
                    p.1 += dy;
                }
            }
        }
        Paint::Text { x, baseline, .. } => {
            *x += dx;
            *baseline += dy;
        }
        Paint::ClippedText {
            clip, x, baseline, ..
        } => {
            by(clip);
            *x += dx;
            *baseline += dy;
        }
        Paint::Polygon { points, .. } | Paint::Polyline { points, .. } => {
            for p in points {
                p.0 += dx;
                p.1 += dy;
            }
        }
        Paint::Gradient { rect, geometry, .. } => {
            by(rect);
            match geometry {
                GradientGeometry::Linear { x0, y0, x1, y1 } => {
                    *x0 += dx;
                    *x1 += dx;
                    *y0 += dy;
                    *y1 += dy;
                }
                GradientGeometry::Radial { cx, cy, .. } => {
                    *cx += dx;
                    *cy += dy;
                }
            }
        }
        Paint::Shadow { rect, cutout, .. } => {
            by(rect);
            by(cutout);
        }
        Paint::Begin(g) => {
            let g = Arc::make_mut(g);
            by(&mut g.bounds);
            if let Some(m) = &mut g.matrix {
                *m = Matrix::shift(dx, dy, 0.0)
                    .times(m)
                    .times(&Matrix::shift(-dx, -dy, 0.0));
            }
            if let Some(s) = &mut g.shape {
                s.shift(dx, dy);
            }
            if let Some((_, r, _)) = &mut g.behind {
                by(r);
            }
        }
        Paint::End => {}
    }
}
