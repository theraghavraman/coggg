//! Raster target. All drawing (browser controls, page display list,
//! inspector) goes through [`Canvas`], which works in logical pixels and
//! applies the window's scale factor. Rectangles and paths are filled by
//! `tiny-skia`; glyphs are rasterized by `fontdue` and blended here.

use coggg_engine::css::values::Color;
use coggg_engine::image::{Pixels, RgbaImage};
use coggg_engine::{FontSet, FontSpec, Rect};
use std::collections::HashMap;
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

type GlyphKey = (usize, u16, u32);

pub struct Canvas {
    pub pixmap: Pixmap,
    pub scale: f32,
    glyphs: HashMap<GlyphKey, coggg_engine::webfont::Glyph>,
}

/// The pixels behind the round corners of a box.
pub struct Corners(Vec<Corner>);

struct Corner {
    from: (u32, u32),
    to: (u32, u32),
    centre: (f32, f32),
    radius: f32,
    left: bool,
    top: bool,
    behind: Vec<tiny_skia::PremultipliedColorU8>,
}

/// tan(14°): the slant of synthesized oblique text (CSS Fonts 4 default).
const OBLIQUE_SLANT: f32 = 0.2493;

/// The edge between two pixels that `v` is nearest to. Halfway it is the
/// next one, also where the sums that lead there are rounded a little
/// differently: a part of the page that is drawn again meets the rest.
pub(crate) fn snap(v: f32) -> f32 {
    (v + 0.51).floor()
}

fn sk_color(c: Color) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a)
}

pub fn rgb(hex: u32) -> Color {
    Color::rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub fn rgba(hex: u32, a: u8) -> Color {
    Color { a, ..rgb(hex) }
}

fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let r = a.right().min(b.right());
    let bt = a.bottom().min(b.bottom());
    if r > x && bt > y {
        Some(Rect::new(x, y, r - x, bt - y))
    } else {
        None
    }
}

impl Canvas {
    pub fn new(physical_w: u32, physical_h: u32, scale: f32) -> Canvas {
        Canvas {
            pixmap: Pixmap::new(physical_w.max(1), physical_h.max(1)).expect("pixmap"),
            scale,
            glyphs: HashMap::new(),
        }
    }

    pub fn resize(&mut self, physical_w: u32, physical_h: u32, scale: f32) {
        if self.pixmap.width() != physical_w.max(1) || self.pixmap.height() != physical_h.max(1) {
            self.pixmap = Pixmap::new(physical_w.max(1), physical_h.max(1)).expect("pixmap");
        }
        if (self.scale - scale).abs() > f32::EPSILON {
            self.glyphs.clear();
        }
        self.scale = scale;
    }

    /// An empty canvas for a part of what is drawn, with the letters that
    /// are known here. Give it back with [`Canvas::take_back`].
    pub fn child(&mut self, physical_w: u32, physical_h: u32, scale: f32) -> Canvas {
        Canvas {
            glyphs: std::mem::take(&mut self.glyphs),
            ..Canvas::new(physical_w, physical_h, scale)
        }
    }

    pub fn take_back(&mut self, child: Canvas) {
        self.glyphs = child.glyphs;
    }

    pub fn logical_size(&self) -> (f32, f32) {
        (
            self.pixmap.width() as f32 / self.scale,
            self.pixmap.height() as f32 / self.scale,
        )
    }

    pub fn clear(&mut self, c: Color) {
        self.pixmap.fill(sk_color(c));
    }

    fn paint(c: Color) -> Paint<'static> {
        let mut p = Paint::default();
        p.set_color(sk_color(c));
        p.anti_alias = false;
        p
    }

    /// What is behind the corners of a box with round ones, before anything
    /// in the box is drawn. [`Canvas::round_off`] puts it back afterwards.
    pub fn corners(&self, r: Rect, radii: [f32; 4]) -> Corners {
        let s = self.scale;
        let (x0, y0) = (r.x * s, r.y * s);
        let (x1, y1) = (r.right() * s, r.bottom() * s);
        let (w, h) = (self.pixmap.width() as f32, self.pixmap.height() as f32);
        let mut all = Vec::new();
        for (i, radius) in radii.iter().enumerate() {
            let (left, top) = (matches!(i, 0 | 3), i < 2);
            let radius = radius * s;
            let cx = if left { x0 + radius } else { x1 - radius };
            let cy = if top { y0 + radius } else { y1 - radius };
            let xs = if left { (x0, cx) } else { (cx, x1) };
            let ys = if top { (y0, cy) } else { (cy, y1) };
            let px = |v: f32, most: f32| v.clamp(0.0, most) as u32;
            let (fx, tx) = (px(xs.0.floor(), w), px(xs.1.ceil(), w));
            let (fy, ty) = (px(ys.0.floor(), h), px(ys.1.ceil(), h));
            if radius < 0.5 || fx >= tx || fy >= ty {
                continue;
            }
            let width = self.pixmap.width() as usize;
            let pixels = self.pixmap.pixels();
            let mut behind = Vec::with_capacity(((tx - fx) * (ty - fy)) as usize);
            for y in fy as usize..ty as usize {
                behind.extend_from_slice(&pixels[y * width + fx as usize..y * width + tx as usize]);
            }
            all.push(Corner {
                from: (fx, fy),
                to: (tx, ty),
                centre: (cx, cy),
                radius,
                left,
                top,
                behind,
            });
        }
        Corners(all)
    }

    pub fn round_off(&mut self, c: Corners) {
        let width = self.pixmap.width() as usize;
        let pixels = self.pixmap.pixels_mut();
        for c in c.0 {
            let mut behind = c.behind.iter();
            for y in c.from.1..c.to.1 {
                let row = &mut pixels[y as usize * width..][c.from.0 as usize..c.to.0 as usize];
                let dy = y as f32 + 0.5 - c.centre.1;
                for (x, (now, before)) in (c.from.0..).zip(row.iter_mut().zip(&mut behind)) {
                    let dx = x as f32 + 0.5 - c.centre.0;
                    // Beyond the centre the box goes straight on.
                    let dx = if c.left { dx.min(0.0) } else { dx.max(0.0) };
                    let dy = if c.top { dy.min(0.0) } else { dy.max(0.0) };
                    let out = (dx * dx + dy * dy).sqrt() - c.radius + 0.5;
                    if out <= 0.0 || now == before {
                        continue;
                    }
                    let out = (out.min(1.0) * 256.0) as u32;
                    let mix =
                        |a: u8, b: u8| ((a as u32 * (256 - out) + b as u32 * out + 128) >> 8) as u8;
                    let a = mix(now.alpha(), before.alpha());
                    let part = |n: u8, b: u8| mix(n, b).min(a);
                    let mixed = tiny_skia::PremultipliedColorU8::from_rgba(
                        part(now.red(), before.red()),
                        part(now.green(), before.green()),
                        part(now.blue(), before.blue()),
                        a,
                    );
                    *now = mixed.unwrap_or(*before);
                }
            }
        }
    }

    /// Fill `r` (logical px), clipped to `clip`.
    pub fn fill_rect(&mut self, r: Rect, c: Color, clip: Rect) {
        if c.a == 0 {
            return;
        }
        let Some(r) = intersect(r, clip) else { return };
        let s = self.scale;
        let x0 = snap(r.x * s);
        let y0 = snap(r.y * s);
        let x1 = snap(r.right() * s);
        let y1 = snap(r.bottom() * s);
        if let Some(rect) = tiny_skia::Rect::from_ltrb(x0, y0, x1.max(x0 + 1.0), y1.max(y0 + 1.0)) {
            self.pixmap
                .fill_rect(rect, &Self::paint(c), Transform::identity(), None);
        }
    }

    /// Outline of `r` with the given stroke width, drawn inside `r`.
    pub fn stroke_rect(&mut self, r: Rect, c: Color, w: f32, clip: Rect) {
        self.fill_rect(Rect::new(r.x, r.y, r.width, w), c, clip);
        self.fill_rect(Rect::new(r.x, r.bottom() - w, r.width, w), c, clip);
        self.fill_rect(Rect::new(r.x, r.y, w, r.height), c, clip);
        self.fill_rect(Rect::new(r.right() - w, r.y, w, r.height), c, clip);
    }

    /// Fill the area between `outer` and `inner` (a ring), clipped.
    pub fn fill_ring(&mut self, outer: Rect, inner: Rect, c: Color, clip: Rect) {
        self.fill_rect(
            Rect::new(outer.x, outer.y, outer.width, inner.y - outer.y),
            c,
            clip,
        );
        self.fill_rect(
            Rect::new(
                outer.x,
                inner.bottom(),
                outer.width,
                outer.bottom() - inner.bottom(),
            ),
            c,
            clip,
        );
        self.fill_rect(
            Rect::new(outer.x, inner.y, inner.x - outer.x, inner.height),
            c,
            clip,
        );
        self.fill_rect(
            Rect::new(
                inner.right(),
                inner.y,
                outer.right() - inner.right(),
                inner.height,
            ),
            c,
            clip,
        );
    }

    /// Add a rounded rectangle (physical px) with per-corner radii
    /// (top-left, top-right, bottom-right, bottom-left) to a path.
    fn add_rounded(pb: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32, r: [f32; 4]) {
        let lim = |v: f32| v.max(0.0).min(w / 2.0).min(h / 2.0);
        let [tl, tr, br, bl] = r.map(lim);
        let k = 0.552_284_8;
        pb.move_to(x + tl, y);
        pb.line_to(x + w - tr, y);
        pb.cubic_to(
            x + w - tr + k * tr,
            y,
            x + w,
            y + tr - k * tr,
            x + w,
            y + tr,
        );
        pb.line_to(x + w, y + h - br);
        pb.cubic_to(
            x + w,
            y + h - br + k * br,
            x + w - br + k * br,
            y + h,
            x + w - br,
            y + h,
        );
        pb.line_to(x + bl, y + h);
        pb.cubic_to(
            x + bl - k * bl,
            y + h,
            x,
            y + h - bl + k * bl,
            x,
            y + h - bl,
        );
        pb.line_to(x, y + tl);
        pb.cubic_to(x, y + tl - k * tl, x + tl - k * tl, y, x + tl, y);
        pb.close();
    }

    /// A mask that lets drawing through only inside `clip` (logical px).
    fn clip_mask(&self, clip: Rect) -> Option<tiny_skia::Mask> {
        let s = self.scale;
        let mut mask = tiny_skia::Mask::new(self.pixmap.width(), self.pixmap.height())?;
        let rect = tiny_skia::Rect::from_xywh(
            clip.x * s,
            clip.y * s,
            (clip.width * s).max(0.0),
            (clip.height * s).max(0.0),
        )?;
        let path = PathBuilder::from_rect(rect);
        mask.fill_path(&path, FillRule::Winding, false, Transform::identity());
        Some(mask)
    }

    /// Fill a rounded rectangle (CSS `border-radius`), clipped.
    pub fn fill_rounded(&mut self, r: Rect, radii: [f32; 4], c: Color, clip: Rect) {
        if c.a == 0 || intersect(r, clip).is_none() {
            return;
        }
        let s = self.scale;
        let mut pb = PathBuilder::new();
        Self::add_rounded(
            &mut pb,
            r.x * s,
            r.y * s,
            r.width * s,
            r.height * s,
            radii.map(|v| v * s),
        );
        let Some(path) = pb.finish() else { return };
        // A mask is as large as the window: only make one when it's needed.
        let inside = r.x >= clip.x
            && r.y >= clip.y
            && r.right() <= clip.right()
            && r.bottom() <= clip.bottom();
        let mask = if inside { None } else { self.clip_mask(clip) };
        if !inside && mask.is_none() {
            return;
        }
        let mut p = Self::paint(c);
        p.anti_alias = true;
        self.pixmap.fill_path(
            &path,
            &p,
            FillRule::Winding,
            Transform::identity(),
            mask.as_ref(),
        );
    }

    fn rounded_path(r: Rect, radii: [f32; 4], s: f32, dx: f32, dy: f32) -> Option<tiny_skia::Path> {
        let mut pb = PathBuilder::new();
        if radii.iter().any(|v| *v > 0.0) {
            Self::add_rounded(
                &mut pb,
                r.x * s - dx,
                r.y * s - dy,
                r.width * s,
                r.height * s,
                radii.map(|v| v * s),
            );
        } else {
            let rect = tiny_skia::Rect::from_xywh(
                r.x * s - dx,
                r.y * s - dy,
                (r.width * s).max(0.01),
                (r.height * s).max(0.01),
            )?;
            pb.push_rect(rect);
        }
        pb.finish()
    }

    /// Fill a (rounded) rectangle with a CSS gradient (CoGgg 2.0).
    pub fn fill_gradient(
        &mut self,
        r: Rect,
        radii: [f32; 4],
        geometry: coggg_engine::display::GradientGeometry,
        stops: &[(f32, Color)],
        repeating: bool,
        clip: Rect,
    ) {
        use coggg_engine::display::GradientGeometry as G;
        if stops.is_empty() || intersect(r, clip).is_none() {
            return;
        }
        let s = self.scale;
        // A repeating gradient repeats the span from its first to its last
        // stop; tiny-skia repeats 0..1, so rescale.
        let (first, last) = (stops[0].0, stops[stops.len() - 1].0);
        let span = (last - first).max(1e-4);
        let norm = |p: f32| {
            if repeating {
                ((p - first) / span).clamp(0.0, 1.0)
            } else {
                p.clamp(0.0, 1.0)
            }
        };
        let sk_stops: Vec<tiny_skia::GradientStop> = stops
            .iter()
            .map(|(p, c)| tiny_skia::GradientStop::new(norm(*p), sk_color(*c)))
            .collect();
        let mode = if repeating {
            tiny_skia::SpreadMode::Repeat
        } else {
            tiny_skia::SpreadMode::Pad
        };
        let shader = match geometry {
            G::Linear { x0, y0, x1, y1 } => {
                let (a, b) = if repeating {
                    (
                        (x0 + (x1 - x0) * first, y0 + (y1 - y0) * first),
                        (x0 + (x1 - x0) * last, y0 + (y1 - y0) * last),
                    )
                } else {
                    ((x0, y0), (x1, y1))
                };
                if (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3 {
                    return;
                }
                tiny_skia::LinearGradient::new(
                    tiny_skia::Point::from_xy(a.0 * s, a.1 * s),
                    tiny_skia::Point::from_xy(b.0 * s, b.1 * s),
                    sk_stops,
                    mode,
                    Transform::identity(),
                )
            }
            G::Radial { cx, cy, rx, ry } => {
                let k = if repeating { last.max(1e-3) } else { 1.0 };
                tiny_skia::RadialGradient::new(
                    tiny_skia::Point::from_xy(0.0, 0.0),
                    tiny_skia::Point::from_xy(0.0, 0.0),
                    1.0,
                    sk_stops,
                    mode,
                    Transform::from_row(rx * s * k, 0.0, 0.0, ry * s * k, cx * s, cy * s),
                )
            }
        };
        let Some(shader) = shader else { return };
        let Some(path) = Self::rounded_path(r, radii, s, 0.0, 0.0) else {
            return;
        };
        let Some(mask) = self.clip_mask(clip) else {
            return;
        };
        let p = Paint {
            shader,
            anti_alias: true,
            ..Paint::default()
        };
        self.pixmap.fill_path(
            &path,
            &p,
            FillRule::Winding,
            Transform::identity(),
            Some(&mask),
        );
    }

    /// Draw a `box-shadow` (CoGgg 2.0): the shape blurred (three box-blur
    /// passes, close to a Gaussian with sigma = blur / 2), kept outside
    /// `cutout` for an outer shadow or inside it for an inset one.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_shadow(
        &mut self,
        r: Rect,
        radii: [f32; 4],
        blur: f32,
        c: Color,
        inset: bool,
        cutout: Rect,
        cutout_radii: [f32; 4],
        clip: Rect,
    ) {
        if c.a == 0 {
            return;
        }
        let s = self.scale;
        let sigma = blur * s / 2.0;
        let margin = (sigma * 3.0).ceil().max(1.0);
        // The area to work in, in device pixels.
        let area = if inset { cutout } else { r };
        let x0 = (area.x * s - margin).floor();
        let y0 = (area.y * s - margin).floor();
        let w = (area.width * s + 2.0 * margin).ceil() as u32 + 1;
        let h = (area.height * s + 2.0 * margin).ceil() as u32 + 1;
        if w > 8192 || h > 8192 || w * h > 16_000_000 {
            return;
        }
        let Some(mut tmp) = Pixmap::new(w.max(1), h.max(1)) else {
            return;
        };
        let solid = Self::paint(Color { a: 255, ..c });
        if inset {
            // Everything around the inner shape casts the shadow.
            tmp.fill(sk_color(Color { a: 255, ..c }));
            if let Some(inner) = Self::rounded_path(r, radii, s, x0, y0) {
                let clear = Paint {
                    blend_mode: tiny_skia::BlendMode::Clear,
                    anti_alias: true,
                    ..Paint::default()
                };
                tmp.fill_path(
                    &inner,
                    &clear,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        } else if let Some(shape) = Self::rounded_path(r, radii, s, x0, y0) {
            let mut p = solid.clone();
            p.anti_alias = true;
            tmp.fill_path(&shape, &p, FillRule::Winding, Transform::identity(), None);
        }
        if sigma > 0.3 {
            let radius = ((sigma * 3.0f32.sqrt()) / 1.5).round().max(1.0) as usize;
            let (tw, th) = (tmp.width() as usize, tmp.height() as usize);
            box_blur(tmp.data_mut(), tw, th, radius);
        }
        // The colour's own alpha.
        if c.a < 255 {
            let f = c.a as f32 / 255.0;
            for v in tmp.data_mut().iter_mut() {
                *v = (*v as f32 * f).round() as u8;
            }
        }
        let Some(cut) = Self::rounded_path(cutout, cutout_radii, s, x0, y0) else {
            return;
        };
        if !inset {
            let clear = Paint {
                blend_mode: tiny_skia::BlendMode::Clear,
                anti_alias: true,
                ..Paint::default()
            };
            tmp.fill_path(&cut, &clear, FillRule::Winding, Transform::identity(), None);
        }
        let Some(mut mask) = self.clip_mask(clip) else {
            return;
        };
        if inset {
            if let Some(p) = Self::rounded_path(cutout, cutout_radii, s, 0.0, 0.0) {
                mask.intersect_path(&p, FillRule::Winding, true, Transform::identity());
            }
        }
        self.pixmap.draw_pixmap(
            x0 as i32,
            y0 as i32,
            tmp.as_ref(),
            &tiny_skia::PixmapPaint::default(),
            Transform::identity(),
            Some(&mask),
        );
    }

    /// Stroke connected line segments (round joins and caps).
    pub fn stroke_polyline(&mut self, points: &[(f32, f32)], width: f32, c: Color, clip: Rect) {
        if c.a == 0 || points.len() < 2 {
            return;
        }
        let s = self.scale;
        let mut pb = PathBuilder::new();
        pb.move_to(points[0].0 * s, points[0].1 * s);
        for &(x, y) in &points[1..] {
            pb.line_to(x * s, y * s);
        }
        let Some(path) = pb.finish() else { return };
        let Some(mask) = self.clip_mask(clip) else {
            return;
        };
        let mut p = Self::paint(c);
        p.anti_alias = true;
        let stroke = tiny_skia::Stroke {
            width: width * s,
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..Default::default()
        };
        self.pixmap
            .stroke_path(&path, &p, &stroke, Transform::identity(), Some(&mask));
    }

    /// The closed path through `points` (logical px). Corners go to whole
    /// pixels, as the edges of rectangles do.
    fn polygon(&self, points: &[(f32, f32)]) -> Option<tiny_skia::Path> {
        let s = self.scale;
        let mut pb = PathBuilder::new();
        for (i, &(x, y)) in points.iter().enumerate() {
            let (x, y) = (snap(x * s), snap(y * s));
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        pb.close();
        pb.finish()
    }

    /// Fill a shape with straight sides, clipped.
    pub fn fill_polygon(&mut self, points: &[(f32, f32)], c: Color, clip: Rect) {
        if c.a == 0 {
            return;
        }
        let Some(path) = self.polygon(points) else {
            return;
        };
        let b = path.bounds();
        let s = self.scale;
        let inside = b.left() >= clip.x * s
            && b.top() >= clip.y * s
            && b.right() <= clip.right() * s
            && b.bottom() <= clip.bottom() * s;
        let mask = if inside { None } else { self.clip_mask(clip) };
        if !inside && mask.is_none() {
            return;
        }
        let mut p = Self::paint(c);
        p.anti_alias = true;
        self.pixmap.fill_path(
            &path,
            &p,
            FillRule::Winding,
            Transform::identity(),
            mask.as_ref(),
        );
    }

    /// Fill the ring of a rounded border: `r` minus `r` shrunk by `widths`
    /// (top, right, bottom, left), with inner radii reduced by the widths.
    /// Only the part inside the polygon `part` is filled, if it has points.
    pub fn fill_rounded_ring(
        &mut self,
        r: Rect,
        radii: [f32; 4],
        widths: [f32; 4],
        c: Color,
        part: &[(f32, f32)],
        clip: Rect,
    ) {
        if c.a == 0 || intersect(r, clip).is_none() {
            return;
        }
        let s = self.scale;
        let [t, rt, b, l] = widths;
        let mut pb = PathBuilder::new();
        Self::add_rounded(
            &mut pb,
            r.x * s,
            r.y * s,
            r.width * s,
            r.height * s,
            radii.map(|v| v * s),
        );
        let inner = Rect::new(
            r.x + l,
            r.y + t,
            (r.width - l - rt).max(0.0),
            (r.height - t - b).max(0.0),
        );
        if inner.width > 0.0 && inner.height > 0.0 {
            let ir = [
                (radii[0] - t.max(l)).max(0.0),
                (radii[1] - t.max(rt)).max(0.0),
                (radii[2] - b.max(rt)).max(0.0),
                (radii[3] - b.max(l)).max(0.0),
            ];
            Self::add_rounded(
                &mut pb,
                inner.x * s,
                inner.y * s,
                inner.width * s,
                inner.height * s,
                ir.map(|v| v * s),
            );
        }
        let Some(path) = pb.finish() else { return };
        let Some(mut mask) = self.clip_mask(clip) else {
            return;
        };
        if !part.is_empty() {
            let Some(cut) = self.polygon(part) else {
                return;
            };
            mask.intersect_path(&cut, FillRule::Winding, true, Transform::identity());
        }
        let mut p = Self::paint(c);
        p.anti_alias = true;
        self.pixmap.fill_path(
            &path,
            &p,
            FillRule::EvenOdd,
            Transform::identity(),
            Some(&mask),
        );
    }

    /// Anti-aliased rounded rectangle (no clipping; used for controls).
    pub fn rounded_rect(&mut self, r: Rect, radius: f32, fill: Color, stroke: Option<Color>) {
        let s = self.scale;
        let (x, y, w, h) = (r.x * s, r.y * s, r.width * s, r.height * s);
        let rad = (radius * s).min(w / 2.0).min(h / 2.0);
        let k = 0.552_284_8 * rad;
        let mut pb = PathBuilder::new();
        pb.move_to(x + rad, y);
        pb.line_to(x + w - rad, y);
        pb.cubic_to(x + w - rad + k, y, x + w, y + rad - k, x + w, y + rad);
        pb.line_to(x + w, y + h - rad);
        pb.cubic_to(
            x + w,
            y + h - rad + k,
            x + w - rad + k,
            y + h,
            x + w - rad,
            y + h,
        );
        pb.line_to(x + rad, y + h);
        pb.cubic_to(x + rad - k, y + h, x, y + h - rad + k, x, y + h - rad);
        pb.line_to(x, y + rad);
        pb.cubic_to(x, y + rad - k, x + rad - k, y, x + rad, y);
        pb.close();
        let Some(path) = pb.finish() else { return };
        let mut p = Self::paint(fill);
        p.anti_alias = true;
        self.pixmap
            .fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
        if let Some(sc) = stroke {
            let mut p = Self::paint(sc);
            p.anti_alias = true;
            let st = tiny_skia::Stroke {
                width: s,
                ..Default::default()
            };
            self.pixmap
                .stroke_path(&path, &p, &st, Transform::identity(), None);
        }
    }

    /// Draw text with its baseline at `baseline`, using the same pen
    /// positions the layout engine measured.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &mut self,
        fonts: &FontSet,
        text: &str,
        x: f32,
        baseline: f32,
        font: FontSpec,
        color: Color,
        clip: Rect,
    ) {
        if color.a == 0 {
            return;
        }
        let s = self.scale;
        let px = font.size * s;
        let key_size = (px * 4.0).round() as u32;
        let raster_px = key_size as f32 / 4.0;
        let clip_x0 = (clip.x * s + 0.01).floor().max(0.0) as i32;
        let clip_y0 = (clip.y * s + 0.01).floor().max(0.0) as i32;
        let clip_x1 = ((clip.right() * s - 0.01).ceil() as i32).min(self.pixmap.width() as i32);
        let clip_y1 = ((clip.bottom() * s - 0.01).ceil() as i32).min(self.pixmap.height() as i32);
        let base_y = baseline * s;
        if self.glyphs.len() > 30_000 {
            self.glyphs.clear();
        }
        let pw = self.pixmap.width() as i32;
        for l in fonts.letters(text, &font) {
            let (face, off) = (l.face, l.x);
            let key = (face, l.glyph, key_size);
            let slants = fonts.slants(face, &font);
            let m = &*self
                .glyphs
                .entry(key)
                .or_insert_with(|| fonts.draw(face, l.glyph, raster_px));
            let gx = snap((x + off) * s + m.x as f32) as i32;
            let gy = snap(base_y - l.y * s - m.y as f32 - m.height as f32) as i32;
            if gx >= clip_x1
                || gy >= clip_y1
                || gx + m.width as i32 <= clip_x0
                || gy + m.height as i32 <= clip_y0
            {
                continue;
            }
            let data = self.pixmap.data_mut();
            let mut put = |pxx: i32, py: i32, cov: u32| {
                if pxx < clip_x0 || pxx >= clip_x1 || cov == 0 {
                    return;
                }
                let a = cov * color.a as u32 / 255;
                let i = ((py * pw + pxx) * 4) as usize;
                let blend = |dst: u8, src: u8| -> u8 {
                    ((src as u32 * a + dst as u32 * (255 - a) + 127) / 255) as u8
                };
                data[i] = blend(data[i], color.r);
                data[i + 1] = blend(data[i + 1], color.g);
                data[i + 2] = blend(data[i + 2], color.b);
                data[i + 3] = blend(data[i + 3], 255);
            };
            for row in 0..m.height as i32 {
                let py = gy + row;
                if py < clip_y0 || py >= clip_y1 {
                    continue;
                }
                // Synthesized oblique: shear each row right by tan(14°) of
                // its height above the baseline, splitting coverage between
                // the two pixels it lands on.
                let shear = if slants {
                    (base_y - (py as f32 + 0.5)) * OBLIQUE_SLANT
                } else {
                    0.0
                };
                let whole = shear.floor();
                let frac = shear - whole;
                let whole = whole as i32;
                for col in 0..m.width as i32 {
                    let cov = m.coverage[(row as usize) * m.width + col as usize] as u32;
                    if cov == 0 {
                        continue;
                    }
                    let pxx = gx + col + whole;
                    if frac < 0.01 {
                        put(pxx, py, cov);
                    } else {
                        let right = (cov as f32 * frac).round() as u32;
                        put(pxx, py, cov - right);
                        put(pxx + 1, py, right);
                    }
                }
            }
        }
    }

    /// Draw decoded image pixels scaled into `dst` (logical px), clipped to
    /// `clip`. Sampling is bilinear on the image's straight RGBA, and pixels
    /// are blended over what is already drawn, so PNG transparency shows
    /// the page behind the image.
    pub fn draw_image(&mut self, img: &RgbaImage, dst: Rect, clip: Rect) {
        self.draw_image_pixels(img, &img.pixels, dst, clip)
    }

    /// Draw `pixels` (one frame of `img`, same size) scaled into `dst`.
    pub fn draw_image_pixels(&mut self, img: &RgbaImage, pixels: &[u8], dst: Rect, clip: Rect) {
        if let Some(live) = &img.live {
            self.draw_live(&live.get(), dst, clip);
            return;
        }
        if pixels.len() < (img.width as usize * img.height as usize * 4) {
            return;
        }
        if img.width == 0 || img.height == 0 || dst.width <= 0.0 || dst.height <= 0.0 {
            return;
        }
        let Some(vis) = intersect(dst, clip) else {
            return;
        };
        let s = self.scale;
        let pw = self.pixmap.width() as i32;
        let ph = self.pixmap.height() as i32;
        let x0 = (snap(vis.x * s) as i32).max(0);
        let y0 = (snap(vis.y * s) as i32).max(0);
        let x1 = (snap(vis.right() * s) as i32).min(pw);
        let y1 = (snap(vis.bottom() * s) as i32).min(ph);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let (dx, dy) = (dst.x * s, dst.y * s);
        let sx = img.width as f32 / (dst.width * s);
        let sy = img.height as f32 / (dst.height * s);
        let (iw, ih) = (img.width as i32, img.height as i32);
        let src = pixels;
        let texel = |x: i32, y: i32| -> [f32; 4] {
            let x = x.clamp(0, iw - 1);
            let y = y.clamp(0, ih - 1);
            let i = ((y * iw + x) * 4) as usize;
            let a = src[i + 3] as f32;
            // Premultiply so transparent texels don't bleed colour.
            [
                src[i] as f32 * a / 255.0,
                src[i + 1] as f32 * a / 255.0,
                src[i + 2] as f32 * a / 255.0,
                a,
            ]
        };
        let data = self.pixmap.data_mut();
        for py in y0..y1 {
            let fy = (py as f32 + 0.5 - dy) * sy - 0.5;
            let ty = fy.floor();
            let wy = fy - ty;
            let ty = ty as i32;
            for px in x0..x1 {
                let fx = (px as f32 + 0.5 - dx) * sx - 0.5;
                let tx = fx.floor();
                let wx = fx - tx;
                let tx = tx as i32;
                let (a, b, c, d) = (
                    texel(tx, ty),
                    texel(tx + 1, ty),
                    texel(tx, ty + 1),
                    texel(tx + 1, ty + 1),
                );
                let mut out = [0f32; 4];
                for k in 0..4 {
                    let top = a[k] + (b[k] - a[k]) * wx;
                    let bot = c[k] + (d[k] - c[k]) * wx;
                    out[k] = top + (bot - top) * wy;
                }
                let alpha = out[3] / 255.0;
                if alpha <= 0.0 {
                    continue;
                }
                let i = ((py * pw + px) * 4) as usize;
                for k in 0..4 {
                    let v = out[k] + data[i + k] as f32 * (1.0 - alpha);
                    data[i + k] = v.round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    /// Draw what a script drew on its canvas.
    fn draw_live(&mut self, p: &Pixels, dst: Rect, clip: Rect) {
        let Some(vis) = intersect(dst, clip) else {
            return;
        };
        let (w, h) = (p.width as usize, p.height as usize);
        if w == 0 || h == 0 || p.data.len() < w * h * 4 {
            return;
        }
        let s = self.scale;
        let pw = self.pixmap.width() as i32;
        let ph = self.pixmap.height() as i32;
        let x0 = (snap(vis.x * s) as i32).max(0);
        let y0 = (snap(vis.y * s) as i32).max(0);
        let x1 = (snap(vis.right() * s) as i32).min(pw);
        let y1 = (snap(vis.bottom() * s) as i32).min(ph);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        // Its own pixels or, larger or smaller, a mix of the nearest four.
        let exact =
            (dst.width * s - w as f32).abs() < 0.01 && (dst.height * s - h as f32).abs() < 0.01;
        let places =
            |from: i32, to: i32, at: f32, step: f32, most: usize| -> Vec<(usize, usize, u32)> {
                let keep = |v: f32| (v.max(0.0) as usize).min(most - 1);
                (from..to)
                    .map(|i| {
                        if exact {
                            let v = keep((i as f32 - at.round()).max(0.0));
                            return (v, v, 0);
                        }
                        let v = (i as f32 + 0.5 - at) * step - 0.5;
                        let low = v.floor();
                        (keep(low), keep(low + 1.0), ((v - low) * 256.0) as u32)
                    })
                    .collect()
            };
        let cols = places(x0, x1, dst.x * s, w as f32 / (dst.width * s), w);
        let rows = places(y0, y1, dst.y * s, h as f32 / (dst.height * s), h);
        let data = self.pixmap.data_mut();
        for (py, &(top, low, fy)) in (y0..y1).zip(&rows) {
            let row = &mut data[((py * pw + x0) * 4) as usize..][..(x1 - x0) as usize * 4];
            let (a, b) = (
                &p.data[top * w * 4..][..w * 4],
                &p.data[low * w * 4..][..w * 4],
            );
            for (d, &(l, r, fx)) in row.as_chunks_mut::<4>().0.iter_mut().zip(&cols) {
                let mut q = [a[l * 4], a[l * 4 + 1], a[l * 4 + 2], a[l * 4 + 3]];
                if fx != 0 || fy != 0 {
                    for (k, v) in q.iter_mut().enumerate() {
                        let up = *v as u32 * (256 - fx) + a[r * 4 + k] as u32 * fx;
                        let down = b[l * 4 + k] as u32 * (256 - fx) + b[r * 4 + k] as u32 * fx;
                        *v = ((up * (256 - fy) + down * fy + 0x8000) >> 16) as u8;
                    }
                }
                if q[3] == 255 {
                    *d = q;
                } else if q != [0; 4] {
                    // Drawn in 3D, a colour can be brighter than it is opaque.
                    let rest = 255 - q[3] as u32;
                    for k in 0..4 {
                        d[k] = (q[k] as u32 + (d[k] as u32 * rest + 127) / 255).min(255) as u8;
                    }
                }
            }
        }
    }

    /// Copy into a softbuffer-style 0x00RRGGBB buffer.
    pub fn copy_to_xrgb(&self, out: &mut [u32]) {
        for (dst, px) in out.iter_mut().zip(self.pixmap.data().as_chunks::<4>().0) {
            *dst = ((px[0] as u32) << 16) | ((px[1] as u32) << 8) | px[2] as u32;
        }
    }
}

/// Three passes of a box blur over premultiplied RGBA, horizontal then
/// vertical: a close, fast stand-in for a Gaussian blur.
pub fn box_blur(data: &mut [u8], w: usize, h: usize, r: usize) {
    if w == 0 || h == 0 || r == 0 {
        return;
    }
    let mut tmp = vec![0u8; data.len()];
    for _ in 0..3 {
        blur_pass(data, &mut tmp, w, h, r, true);
        blur_pass(&tmp.clone(), data, w, h, r, false);
    }
}

fn blur_pass(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize, horizontal: bool) {
    let (outer, inner) = if horizontal { (h, w) } else { (w, h) };
    let idx = |o: usize, i: usize| -> usize {
        if horizontal {
            (o * w + i) * 4
        } else {
            (i * w + o) * 4
        }
    };
    let div = (2 * r + 1) as u32;
    for o in 0..outer {
        for ch in 0..4 {
            let mut sum: u32 = 0;
            // Window centred on i = 0, edges padded with transparency.
            for k in 0..=r.min(inner - 1) {
                sum += src[idx(o, k) + ch] as u32;
            }
            for i in 0..inner {
                dst[idx(o, i) + ch] = (sum / div) as u8;
                let add = i + r + 1;
                if add < inner {
                    sum += src[idx(o, add) + ch] as u32;
                }
                if i >= r {
                    sum -= src[idx(o, i - r) + ch] as u32;
                }
            }
        }
    }
}
