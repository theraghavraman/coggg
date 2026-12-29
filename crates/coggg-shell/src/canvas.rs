//! Raster target. All drawing (browser controls, page display list,
//! inspector) goes through [`Canvas`], which works in logical pixels and
//! applies the window's scale factor. Rectangles and paths are filled by
//! `tiny-skia`; letters are filled by the engine and blended here.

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

/// The two rows or columns of a picture that a pixel lies between, and how
/// much of the second is in it, of 256.
struct Near {
    low: usize,
    high: usize,
    share: u32,
}

impl Near {
    /// For each of the pixels `to`, where a picture of `most` rows or columns
    /// begins at `at` and is `long`; or, in its `own` size, the one that is
    /// there.
    fn all(to: std::ops::Range<i32>, at: f32, long: f32, most: usize, own: bool) -> Vec<Near> {
        let keep = |v: f32| (v.max(0.0) as usize).min(most - 1);
        let step = most as f32 / long;
        to.map(|i| {
            if own {
                let v = keep(i as f32 - snap(at));
                return Near {
                    low: v,
                    high: v,
                    share: 0,
                };
            }
            let v = (i as f32 + 0.5 - at) * step - 0.5;
            let low = v.floor();
            Near {
                low: keep(low),
                high: keep(low + 1.0),
                share: ((v - low) * 256.0 + 0.5) as u32,
            }
        })
        .collect()
    }
}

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
        let radius = match sigma > 0.3 {
            true => ((sigma * 3.0f32.sqrt()) / 1.5).round().max(1.0),
            false => 0.0,
        };
        // The area to work in, in device pixels: no more than what shows, and
        // as far around that as the blur reaches.
        let area = if inset { cutout } else { r };
        let reach = 3.0 * radius + 1.0;
        let (pw, ph) = (self.pixmap.width() as f32, self.pixmap.height() as f32);
        let span = |at: f32, long: f32, from: f32, to: f32, all: f32| {
            let low = (at * s - margin).floor();
            let high = low + (long * s + 2.0 * margin).ceil() + 1.0;
            let seen = ((from * s).floor().max(0.0), (to * s).ceil().min(all));
            let (low, high) = (low.max(seen.0 - reach), high.min(seen.1 + reach));
            (seen.0 < seen.1 && low < high).then_some((low, (high - low) as u32))
        };
        let across = span(area.x, area.width, clip.x, clip.right(), pw);
        let down = span(area.y, area.height, clip.y, clip.bottom(), ph);
        let (Some((x0, w)), Some((y0, h))) = (across, down) else {
            return;
        };
        if w > 8192 || h > 8192 || w * h > 16_000_000 {
            return;
        }
        let (Some(mut cast), Some(mut tmp)) = (tiny_skia::Mask::new(w, h), Pixmap::new(w, h))
        else {
            return;
        };
        if let Some(shape) = Self::rounded_path(r, radii, s, x0, y0) {
            cast.fill_path(&shape, FillRule::Winding, true, Transform::identity());
        }
        if inset {
            // Everything around the inner shape casts the shadow.
            cast.invert();
        }
        if radius > 0.0 {
            blur_boxes::<1>(cast.data_mut(), w as usize, h as usize, radius as usize);
        }
        // In the colour, with its own alpha.
        let shades: Vec<[u8; 4]> = (0..=255u32)
            .map(|v| {
                let a = (v * c.a as u32 + 127) / 255;
                let of = |k: u8| ((k as u32 * a + 127) / 255) as u8;
                [of(c.r), of(c.g), of(c.b), a as u8]
            })
            .collect();
        for (d, v) in (tmp.data_mut().as_chunks_mut::<4>().0.iter_mut()).zip(cast.data()) {
            *d = shades[*v as usize];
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

    /// Stroke connected line segments (round joins and caps) without
    /// clipping: for the controls' icons (5.3), drawn every frame.
    pub fn stroke_lines(&mut self, points: &[(f32, f32)], width: f32, c: Color) {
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
        let mut p = Self::paint(c);
        p.anti_alias = true;
        let stroke = tiny_skia::Stroke {
            width: width * s,
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..Default::default()
        };
        self.pixmap
            .stroke_path(&path, &p, &stroke, Transform::identity(), None);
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

    /// A rounded rectangle filled with a linear gradient from `from` to
    /// `to` (logical px), without clipping: for controls (5.3), where
    /// [`Canvas::fill_gradient`]'s clip mask costs too much every frame.
    pub fn rounded_gradient(
        &mut self,
        r: Rect,
        radius: f32,
        from: (f32, f32),
        to: (f32, f32),
        stops: &[(f32, Color)],
    ) {
        let s = self.scale;
        if stops.is_empty() || r.width <= 0.0 || r.height <= 0.0 {
            return;
        }
        let sk_stops: Vec<tiny_skia::GradientStop> = stops
            .iter()
            .map(|(p, c)| tiny_skia::GradientStop::new(*p, sk_color(*c)))
            .collect();
        let (a, b) = if (from.0 - to.0).abs() < 1e-3 && (from.1 - to.1).abs() < 1e-3 {
            (from, (from.0 + 1.0, from.1))
        } else {
            (from, to)
        };
        let Some(shader) = tiny_skia::LinearGradient::new(
            tiny_skia::Point::from_xy(a.0 * s, a.1 * s),
            tiny_skia::Point::from_xy(b.0 * s, b.1 * s),
            sk_stops,
            tiny_skia::SpreadMode::Pad,
            Transform::identity(),
        ) else {
            return;
        };
        let Some(path) = Self::rounded_path(r, [radius; 4], s, 0.0, 0.0) else {
            return;
        };
        let p = Paint {
            shader,
            anti_alias: true,
            ..Paint::default()
        };
        self.pixmap
            .fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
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
        // A clear fill (a ring alone) costs nothing.
        if fill.a > 0 {
            let mut p = Self::paint(fill);
            p.anti_alias = true;
            self.pixmap
                .fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
        }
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
        let (iw, ih) = (img.width as usize, img.height as usize);
        // A picture in its own size goes onto whole pixels.
        let own =
            (dst.width * s - iw as f32).abs() < 0.01 && (dst.height * s - ih as f32).abs() < 0.01;
        let cols = Near::all(x0..x1, dst.x * s, dst.width * s, iw, own);
        let rows = Near::all(y0..y1, dst.y * s, dst.height * s, ih, own);
        let data = self.pixmap.data_mut();
        for (py, r) in (y0..y1).zip(&rows) {
            let to = &mut data[((py * pw + x0) * 4) as usize..][..(x1 - x0) as usize * 4];
            let line = |y: usize| pixels[y * iw * 4..][..iw * 4].as_chunks::<4>().0;
            let (above, below) = (line(r.low), line(r.high));
            for (d, c) in to.as_chunks_mut::<4>().0.iter_mut().zip(&cols) {
                let p = [above[c.low], above[c.high], below[c.low], below[c.high]];
                let alphas = p[0][3] as u32 + p[1][3] as u32 + p[2][3] as u32 + p[3][3] as u32;
                if alphas == 0 {
                    continue;
                }
                let part = [
                    (256 - r.share) * (256 - c.share),
                    (256 - r.share) * c.share,
                    r.share * (256 - c.share),
                    r.share * c.share,
                ];
                if alphas == 4 * 255 {
                    if p[0] == p[1] && p[0] == p[2] && p[0] == p[3] {
                        *d = p[0];
                        continue;
                    }
                    for k in 0..3 {
                        let v: u32 = (0..4).map(|i| part[i] * p[i][k] as u32).sum();
                        d[k] = ((v + 0x8000) >> 16) as u8;
                    }
                    d[3] = 255;
                    continue;
                }
                // Premultiplied, so that clear pixels don't bleed colour.
                let part = [0, 1, 2, 3].map(|i| part[i] * p[i][3] as u32);
                let a = (part.iter().sum::<u32>() + 0x8000) >> 16;
                let rest = 255 - a;
                for k in 0..3 {
                    let v: u32 = (0..4).map(|i| part[i] * p[i][k] as u32).sum();
                    let v = (v / 255 + 0x8000) >> 16;
                    d[k] = (v + (d[k] as u32 * rest + 127) / 255).min(255) as u8;
                }
                d[3] = (a + (d[3] as u32 * rest + 127) / 255).min(255) as u8;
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
    blur_boxes::<4>(data, w, h, r);
}

/// The same for pixels of `N` bytes.
fn blur_boxes<const N: usize>(data: &mut [u8], w: usize, h: usize, r: usize) {
    if w == 0 || h == 0 || r == 0 {
        return;
    }
    let mut tmp = vec![0u8; data.len()];
    for _ in 0..3 {
        for (from, to) in data.chunks_exact(w * N).zip(tmp.chunks_exact_mut(w * N)) {
            blur_row::<N>(from, to, r);
        }
        blur_down(&tmp, data, w * N, r);
    }
}

/// Divides sums of `2 * r + 1` bytes. The product is exact for them as long
/// as there are no more than some thousands.
fn mean(r: usize) -> impl Fn(u32) -> u8 {
    let n = (2 * r + 1) as u64;
    let by = (1u64 << 40).div_ceil(n);
    move |sum| ((sum as u64 * by) >> 40) as u8
}

/// One row, each pixel the mean of those up to `r` away. Around it there is
/// nothing.
fn blur_row<const N: usize>(from: &[u8], to: &mut [u8], r: usize) {
    let (from, to) = (from.as_chunks::<N>().0, to.as_chunks_mut::<N>().0);
    let mean = mean(r);
    let mut sum = [0u32; N];
    for p in &from[..r.min(from.len())] {
        for k in 0..N {
            sum[k] += p[k] as u32;
        }
    }
    for i in 0..from.len() {
        if let Some(p) = from.get(i + r) {
            for k in 0..N {
                sum[k] += p[k] as u32;
            }
        }
        for k in 0..N {
            to[i][k] = mean(sum[k]);
        }
        if i >= r {
            for k in 0..N {
                sum[k] -= from[i - r][k] as u32;
            }
        }
    }
}

/// All columns at once, row by row: that is how they lie in memory.
fn blur_down(from: &[u8], to: &mut [u8], w: usize, r: usize) {
    let mean = mean(r);
    let row = |i: usize| from.get(i * w..(i + 1) * w);
    let mut sums = vec![0u32; w];
    for p in (0..r).map_while(row) {
        sums.iter_mut().zip(p).for_each(|(s, v)| *s += *v as u32);
    }
    for (i, to) in to.chunks_exact_mut(w).enumerate() {
        if let Some(p) = row(i + r) {
            sums.iter_mut().zip(p).for_each(|(s, v)| *s += *v as u32);
        }
        to.iter_mut().zip(&sums).for_each(|(d, s)| *d = mean(*s));
        if let Some(p) = i.checked_sub(r).and_then(row) {
            sums.iter_mut().zip(p).for_each(|(s, v)| *s -= *v as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coggg_engine::image::ImageFormat;

    /// Bytes that look like chance.
    fn noise(n: usize) -> Vec<u8> {
        let mut x = 7u32;
        let mut next = || {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            if x >> 30 == 0 {
                255
            } else {
                (x >> 16) as u8
            }
        };
        (0..n).map(|_| next()).collect()
    }

    #[test]
    fn a_blur_is_the_mean_of_what_is_around() {
        for (w, h, r) in [(13, 9, 2), (5, 40, 7), (31, 3, 1), (4, 4, 30)] {
            let mut data = noise(w * h * 4);
            let mut want = data.clone();
            for _ in 0..3 {
                for (dx, dy) in [(1, 0), (0, 1)] {
                    let from = want.clone();
                    for (i, want) in want.iter_mut().enumerate() {
                        let (x, y, k) = (i / 4 % w, i / 4 / w, i % 4);
                        let r = r as isize;
                        let around = (-r..=r).filter_map(|o| {
                            let x = x.checked_add_signed(o * dx).filter(|x| *x < w)?;
                            let y = y.checked_add_signed(o * dy).filter(|y| *y < h)?;
                            Some(from[(y * w + x) * 4 + k] as u32)
                        });
                        *want = (around.sum::<u32>() / (2 * r as u32 + 1)) as u8;
                    }
                }
            }
            box_blur(&mut data, w, h, r);
            assert!(data == want, "{w} {h} {r}");
        }
        let all = mean(4000);
        for i in 0..=255 {
            let sum = i * 8001;
            assert_eq!(all(sum), i as u8);
            assert_eq!(all(sum + 8000), i as u8);
        }
    }

    /// What is painted anew of a shadow is as it was painted with the rest.
    #[test]
    fn a_part_of_a_shadow_is_like_the_whole() {
        let at = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        let shadow = |c: &mut Canvas, inset: bool, clip: Rect| {
            let (r, cut) = match inset {
                true => (at(33.0, 34.0, 88.0, 900.0), at(30.0, 30.0, 94.0, 908.0)),
                false => (at(30.0, 40.0, 100.0, 900.0), at(30.0, 30.0, 100.0, 900.0)),
            };
            let black = Color {
                a: 120,
                ..Color::rgb(9, 60, 200)
            };
            c.draw_shadow(r, [6.0; 4], 24.0, black, inset, cut, [8.0; 4], clip);
        };
        let page = at(0.0, 0.0, 160.0, 200.0);
        for inset in [false, true] {
            let mut whole = Canvas::new(160, 200, 1.0);
            shadow(&mut whole, inset, page);
            let mut parts = Canvas::new(160, 200, 1.0);
            for (x, y) in [(0.0, 0.0), (90.0, 0.0), (0.0, 77.0), (90.0, 77.0)] {
                let (w, h) = (
                    if x > 0.0 { 70.0 } else { 90.0 },
                    if y > 0.0 { 123.0 } else { 77.0 },
                );
                shadow(&mut parts, inset, at(x, y, w, h));
            }
            let sum = |c: &Canvas| c.pixmap.data().iter().map(|v| *v as u64).sum::<u64>();
            assert!(sum(&whole) > 0);
            assert!(whole.pixmap.data() == parts.pixmap.data(), "inset {inset}");
        }
    }

    fn drawn(img: &RgbaImage, dst: Rect) -> Vec<[u8; 4]> {
        let mut c = Canvas::new(4, 1, 1.0);
        c.clear(rgb(0xffffff));
        c.draw_image_pixels(img, &img.pixels, dst, Rect::new(0.0, 0.0, 4.0, 1.0));
        c.pixmap.data().as_chunks::<4>().0.to_vec()
    }

    #[test]
    fn pictures_in_their_own_size_and_others() {
        const WHITE: [u8; 4] = [255; 4];
        let (red, clear) = ([255, 0, 0, 255], [0, 255, 0, 0]);
        let picture =
            |p: &[[u8; 4]]| RgbaImage::still(p.len() as u32, 1, p.concat(), ImageFormat::Png);
        // Between pixels it goes to the nearest, and stays sharp.
        let own = drawn(
            &picture(&[red, clear, [0, 0, 255, 128]]),
            Rect::new(0.8, 0.0, 3.0, 1.0),
        );
        assert_eq!(own, [WHITE, red, WHITE, [127, 127, 255, 255]]);
        // Half as large, each pixel is a mix; clear ones have no colour.
        let half = drawn(
            &picture(&[red, red, red, clear]),
            Rect::new(1.0, 0.0, 2.0, 1.0),
        );
        assert_eq!(half, [WHITE, red, [255, 127, 127, 255], WHITE]);
    }
}
