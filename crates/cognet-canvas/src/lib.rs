//! # Cognet's canvas (3.2)
//!
//! What a page's scripts draw on: `CanvasRenderingContext2D` without the
//! JavaScript. A [`Canvas`] has pixels, a state (colours, line, matrix, clip,
//! font …) and a path. Shapes are filled with `tiny-skia`; gradients,
//! patterns, pictures, shadows and letters are worked out here.

mod paint;
mod shape;
mod text;
mod thin;

pub use paint::{
    from_straight, premultiply, straighten, Along, Area, Gradient, Pattern, Picture, Style,
};
pub use shape::{Matrix, Shape};
pub use text::{Align, Baseline, Letters, Measured};

use cognet_engine::css::values::Color;
use cognet_engine::image::{Live, Pixels};
use cognet_engine::text::FontSpec;
use paint::Laid;
use std::cell::OnceCell;
use std::rc::Rc;
use tiny_skia::{
    BlendMode, FillRule, FilterQuality, LineCap, LineJoin, Mask, Paint, Path, PathBuilder, Pixmap,
    PixmapMut, PixmapPaint, PixmapRef, Shader, SpreadMode, Stroke, StrokeDash, Transform,
};

/// Longest side of a canvas, and most pixels it may have.
pub const MAX_SIDE: u32 = 16_384;
pub const MAX_PIXELS: u64 = 64 << 20;

/// Whether a canvas may be this large.
pub fn fits(width: u32, height: u32) -> bool {
    width <= MAX_SIDE && height <= MAX_SIDE && width as u64 * height as u64 <= MAX_PIXELS
}

/// Where drawing shows.
#[derive(Clone, Debug)]
struct Clip {
    /// All of it lies in here.
    area: Area,
    /// How much of each pixel it covers; `None` for all of `area`.
    mask: Option<Rc<Mask>>,
    /// `area` as a mask, once needed.
    boxed: OnceCell<Rc<Mask>>,
}

#[derive(Clone, Debug)]
struct Shadow {
    color: Color,
    blur: f64,
    x: f64,
    y: f64,
}

#[derive(Clone, Debug)]
struct State {
    matrix: Matrix,
    clip: Clip,
    fill: Style,
    stroke: Style,
    alpha: f64,
    blend: BlendMode,
    smooth: bool,
    width: f64,
    cap: LineCap,
    join: LineJoin,
    miter: f64,
    dash: Vec<f32>,
    dash_from: f64,
    shadow: Shadow,
    font: FontSpec,
    align: Align,
    baseline: Baseline,
}

impl State {
    fn new(width: u32, height: u32) -> State {
        State {
            matrix: Matrix::ONE,
            clip: Clip {
                area: Area::new(0, 0, width as i32, height as i32),
                mask: None,
                boxed: OnceCell::new(),
            },
            fill: Style::Color(Color::BLACK),
            stroke: Style::Color(Color::BLACK),
            alpha: 1.0,
            blend: BlendMode::SourceOver,
            smooth: true,
            width: 1.0,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter: 10.0,
            dash: Vec::new(),
            dash_from: 0.0,
            shadow: Shadow {
                color: Color::TRANSPARENT,
                blur: 0.0,
                x: 0.0,
                y: 0.0,
            },
            font: FontSpec {
                size: 10.0,
                ..FontSpec::PLAIN
            },
            align: Align::Left,
            baseline: Baseline::Alphabetic,
        }
    }
}

/// Which of the two styles a shape is painted with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum With {
    Fill,
    Stroke,
}

pub struct Canvas {
    pub live: Live,
    /// Nothing that belongs to another site has been drawn on it, so that
    /// scripts may read it.
    pub clean: bool,
    st: State,
    saved: Vec<State>,
    path: Shape,
}

/// Most `save()`s without a `restore()`.
const MOST_SAVED: usize = 10_000;

impl Canvas {
    pub fn new(width: u32, height: u32) -> Canvas {
        Canvas::on(Live::new(Pixels::new(width, height)))
    }

    /// Drawing on pixels that are there already.
    pub fn on(live: Live) -> Canvas {
        let (w, h) = {
            let p = live.get();
            (p.width, p.height)
        };
        Canvas {
            live,
            clean: true,
            st: State::new(w, h),
            saved: Vec::new(),
            path: Shape::default(),
        }
    }

    /// Another size, or the same: all is as in the beginning.
    pub fn reset(&mut self, width: u32, height: u32) {
        *self.live.get() = Pixels::new(width, height);
        self.clean = true;
        self.st = State::new(width, height);
        self.saved.clear();
        self.path = Shape::default();
    }

    pub fn size(&self) -> (u32, u32) {
        let p = self.live.get();
        (p.width, p.height)
    }

    /// What is on it now.
    pub fn picture(&self) -> Picture {
        self.live.get().clone()
    }

    // ---------------------------------------------------------- the state

    pub fn save(&mut self) {
        if self.saved.len() < MOST_SAVED {
            self.saved.push(self.st.clone());
        }
    }

    pub fn restore(&mut self) {
        if let Some(s) = self.saved.pop() {
            self.st = s;
        }
    }

    pub fn matrix(&self) -> Matrix {
        self.st.matrix
    }

    pub fn set_matrix(&mut self, m: Matrix) {
        self.st.matrix = m;
    }

    /// Something else before what the matrix does now.
    pub fn transform(&mut self, m: &Matrix) {
        self.st.matrix = self.st.matrix.after(m);
    }

    pub fn set_style(&mut self, with: With, s: Style) {
        match with {
            With::Fill => self.st.fill = s,
            With::Stroke => self.st.stroke = s,
        }
    }

    pub fn set_alpha(&mut self, a: f64) {
        self.st.alpha = a;
    }

    /// `globalCompositeOperation`; false for a name it doesn't know.
    pub fn set_blend(&mut self, name: &str) -> bool {
        use BlendMode::*;
        self.st.blend = match name {
            "source-over" => SourceOver,
            "source-in" => SourceIn,
            "source-out" => SourceOut,
            "source-atop" => SourceAtop,
            "destination-over" => DestinationOver,
            "destination-in" => DestinationIn,
            "destination-out" => DestinationOut,
            "destination-atop" => DestinationAtop,
            "lighter" => Plus,
            "copy" => Source,
            "xor" => Xor,
            "multiply" => Multiply,
            "screen" => Screen,
            "overlay" => Overlay,
            "darken" => Darken,
            "lighten" => Lighten,
            "color-dodge" => ColorDodge,
            "color-burn" => ColorBurn,
            "hard-light" => HardLight,
            "soft-light" => SoftLight,
            "difference" => Difference,
            "exclusion" => Exclusion,
            "hue" => Hue,
            "saturation" => Saturation,
            "color" => Color,
            "luminosity" => Luminosity,
            _ => return false,
        };
        true
    }

    pub fn set_smooth(&mut self, on: bool) {
        self.st.smooth = on;
    }

    pub fn set_line(&mut self, width: f64, miter: f64, dash_from: f64) {
        self.st.width = width;
        self.st.miter = miter;
        self.st.dash_from = dash_from;
    }

    pub fn set_cap(&mut self, name: &str) -> bool {
        self.st.cap = match name {
            "butt" => LineCap::Butt,
            "round" => LineCap::Round,
            "square" => LineCap::Square,
            _ => return false,
        };
        true
    }

    pub fn set_join(&mut self, name: &str) -> bool {
        self.st.join = match name {
            "miter" => LineJoin::Miter,
            "round" => LineJoin::Round,
            "bevel" => LineJoin::Bevel,
            _ => return false,
        };
        true
    }

    pub fn set_dash(&mut self, dash: &[f64]) {
        self.st.dash = dash.iter().map(|v| *v as f32).collect();
        if dash.len() % 2 == 1 {
            self.st.dash.extend_from_within(..);
        }
    }

    pub fn set_shadow(&mut self, color: Color, blur: f64, x: f64, y: f64) {
        self.st.shadow = Shadow { color, blur, x, y };
    }

    pub fn set_font(&mut self, f: FontSpec) {
        self.st.font = f;
    }

    pub fn font(&self) -> FontSpec {
        self.st.font
    }

    pub fn set_align(&mut self, a: Align, b: Baseline) {
        self.st.align = a;
        self.st.baseline = b;
    }

    // ------------------------------------------------------------ the path

    pub fn begin_path(&mut self) {
        self.path = Shape::default();
    }

    /// The path, and the matrix its new points go through.
    pub fn path(&mut self) -> (&mut Shape, Matrix) {
        (&mut self.path, self.st.matrix)
    }

    /// A shape of its own, where the matrix puts it.
    fn placed(&self, own: Option<&Shape>) -> Shape {
        match own {
            None => self.path.clone(),
            Some(s) => {
                let mut out = Shape::default();
                out.add(s, &self.st.matrix);
                out
            }
        }
    }

    pub fn clip(&mut self, own: Option<&Shape>, even_odd: bool) {
        let shape = self.placed(own);
        let near = |v: f64| (v - v.round()).abs() < 1.0 / 256.0;
        if let Some(r) = shape.as_rect().filter(|r| r.iter().all(|v| near(*v))) {
            let [x0, y0, x1, y1] = r.map(|v| v.round() as i32);
            let area = self.st.clip.area.meet(&Area::new(x0, y0, x1, y1));
            self.st.clip.area = area;
            self.st.clip.boxed = OnceCell::new();
            return;
        }
        let (w, h) = self.size();
        let path = shape.path();
        let area = path.as_ref().map_or(Area::new(0, 0, 0, 0), bounds);
        let before = self.st.clip.mask.clone();
        self.st.clip.area = self.st.clip.area.meet(&area);
        self.st.clip.boxed = OnceCell::new();
        if self.st.clip.area.is_empty() {
            return;
        }
        let (Some(path), Some(mut mask)) = (path, Mask::new(w, h)) else {
            return;
        };
        mask.fill_path(&path, rule(even_odd), true, Transform::identity());
        if let Some(old) = before {
            for (a, b) in mask.data_mut().iter_mut().zip(old.data()) {
                *a = ((*a as u32 * *b as u32 + 127) / 255) as u8;
            }
        }
        self.st.clip.mask = Some(Rc::new(mask));
    }

    pub fn has_point(&self, own: Option<&Shape>, x: f64, y: f64, even_odd: bool) -> bool {
        self.placed(own).contains(x, y, even_odd)
    }

    pub fn has_point_on_line(&self, own: Option<&Shape>, x: f64, y: f64) -> bool {
        self.outline(&self.placed(own))
            .is_some_and(|p| shape::path_contains(&p, x, y, false))
    }

    // ------------------------------------------------------------- drawing

    pub fn fill(&mut self, own: Option<&Shape>, even_odd: bool) {
        let path = self.placed(own).path();
        self.paint(path, rule(even_odd), With::Fill);
    }

    pub fn stroke(&mut self, own: Option<&Shape>) {
        let shape = self.placed(own);
        if self.thin_line(&shape) {
            return;
        }
        let path = self.outline(&shape);
        self.paint(path, FillRule::Winding, With::Stroke);
    }

    /// A line of one colour no wider than a pixel is drawn as such, which is
    /// much quicker than filling the outline of it.
    fn thin_line(&mut self, shape: &Shape) -> bool {
        let st = &self.st;
        let Style::Color(c) = st.stroke else {
            return false;
        };
        let scale = st.matrix.a.hypot(st.matrix.b);
        let even = (st.matrix.c.hypot(st.matrix.d) - scale).abs() < 1e-6
            && (st.matrix.a * st.matrix.c + st.matrix.b * st.matrix.d).abs() < 1e-6;
        let width = st.width * scale;
        if !even || width > 1.0 || st.blend != BlendMode::SourceOver || self.casts_shadow() {
            return false;
        }
        let Some(path) = shape.path() else {
            return true;
        };
        let path = if st.dash.is_empty() {
            path
        } else {
            let dash = st.dash.iter().map(|v| v * scale as f32).collect();
            let from = (st.dash_from * scale) as f32;
            let dashed = StrokeDash::new(dash, from).and_then(|d| path.dash(&d, 1.0));
            let Some(p) = dashed else { return false };
            p
        };
        let more = match st.cap {
            LineCap::Butt => 0.0,
            LineCap::Round => width as f32 * 0.4,
            LineCap::Square => width as f32 / 2.0,
        };
        let mut color = [c.r, c.g, c.b, (c.a as f64 * st.alpha).round() as u8];
        premultiply(&mut color);
        let live = self.live.clone();
        let mut p = live.get();
        let around = bounds(&path);
        let area = Area::new(around.x0 - 1, around.y0 - 1, around.x1 + 1, around.y1 + 1);
        let area = area.meet(&self.st.clip.area);
        if area.is_empty() {
            return true;
        }
        let mask = self.mask(&area, &p);
        let wide = p.width as usize;
        // Where pieces meet, a pixel is covered once.
        let once = path.len() <= 2;
        let mut cover = vec![
            0u8;
            if once {
                0
            } else {
                area.width() * area.height()
            }
        ];
        let n = area.width();
        let size = (n as i32, area.height() as i32);
        let (ox, oy) = (area.x0 as f32, area.y0 as f32);
        let mut lay = |x: i32, y: i32, c: u32| {
            let at = (area.y0 + y) as usize * wide + (area.x0 + x) as usize;
            let c = match &mask {
                Some(m) => c * m.data()[at] as u32 / 255,
                None => c,
            };
            paint::over_covered(
                &mut p.data[at * 4..at * 4 + 4],
                &color,
                256,
                [c].into_iter(),
            );
        };
        thin::pieces(&path, |a, b| {
            let line = ((a.0 - ox, a.1 - oy), (b.0 - ox, b.1 - oy));
            thin::line(line, width as f32, more, size, |x, y, c| {
                if once {
                    lay(x, y, (c * 256.0) as u32);
                } else {
                    let at = &mut cover[y as usize * n + x as usize];
                    // Pieces of one line follow each other: together they
                    // cover what each of them does, but never more than all.
                    *at = at.saturating_add((c * 255.0) as u8);
                }
            });
        });
        for (i, c) in cover.iter().enumerate() {
            if *c != 0 {
                let c = *c as u32 + (*c as u32 >> 7);
                lay((i % n) as i32, (i / n) as i32, c);
            }
        }
        true
    }

    pub fn fill_rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        if w == 0.0 || h == 0.0 {
            return;
        }
        let mut s = Shape::default();
        s.rect(&self.st.matrix, x, y, w, h);
        if let (Some(r), Style::Color(c)) = (s.as_rect(), &self.st.fill) {
            if self.quick_rect(r, *c) {
                return;
            }
        }
        self.paint(s.path(), FillRule::Winding, With::Fill);
    }

    pub fn stroke_rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let mut s = Shape::default();
        if w == 0.0 && h == 0.0 {
            return;
        }
        if w == 0.0 || h == 0.0 {
            s.move_to(&self.st.matrix, x, y);
            s.line_to(&self.st.matrix, x + w, y + h);
        } else {
            s.rect(&self.st.matrix, x, y, w, h);
        }
        let path = self.outline(&s);
        self.paint(path, FillRule::Winding, With::Stroke);
    }

    pub fn clear_rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let mut s = Shape::default();
        s.rect(&self.st.matrix, x, y, w, h);
        let live = self.live.clone();
        let mut p = live.get();
        if let Some(r) = s.as_rect().filter(|_| self.st.clip.mask.is_none()) {
            let near = |v: f64| (v - v.round()).abs() < 1.0 / 256.0;
            let area = Area::around(r[0], r[1], r[2], r[3]).meet(&self.st.clip.area);
            let whole = r.iter().all(|v| near(*v)) || {
                let c = self.st.clip.area;
                r[0] <= c.x0 as f64
                    && r[1] <= c.y0 as f64
                    && r[2] >= c.x1 as f64
                    && r[3] >= c.y1 as f64
            };
            if whole {
                if area.is_empty() {
                    return;
                }
                let area = if r.iter().all(|v| near(*v)) {
                    let [x0, y0, x1, y1] = r.map(|v| v.round() as i32);
                    Area::new(x0, y0, x1, y1).meet(&self.st.clip.area)
                } else {
                    area
                };
                if area.is_empty() {
                    return;
                }
                each_row(&mut p, &area, |_, row| row.fill(0));
                return;
            }
        }
        let Some(path) = s.path() else { return };
        let area = bounds(&path).meet(&self.st.clip.area);
        let mask = self.mask(&area, &p);
        let Some(mut target) = target(&mut p) else {
            return;
        };
        // Taken away by as much as is covered.
        let mut paint = Paint {
            blend_mode: BlendMode::DestinationOut,
            ..Paint::default()
        };
        paint.set_color_rgba8(0, 0, 0, 255);
        let mask = mask.as_deref();
        target.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            mask,
        );
    }

    /// Draw part of `pic` (left, top, width, height, in its pixels) into a
    /// rectangle.
    pub fn draw_picture(&mut self, pic: &Picture, part: [f64; 4], to: [f64; 4]) {
        let [mut sx, mut sy, mut sw, mut sh] = part;
        let [mut dx, mut dy, mut dw, mut dh] = to;
        if pic.is_empty() || sw == 0.0 || sh == 0.0 || dw == 0.0 || dh == 0.0 {
            return;
        }
        for (at, size) in [
            (&mut sx, &mut sw),
            (&mut sy, &mut sh),
            (&mut dx, &mut dw),
            (&mut dy, &mut dh),
        ] {
            if *size < 0.0 {
                *at += *size;
                *size = -*size;
            }
        }
        // Only what the picture has.
        let (kx, ky) = (dw / sw, dh / sh);
        let (x0, y0) = (sx.max(0.0), sy.max(0.0));
        let (x1, y1) = (
            (sx + sw).min(pic.width as f64),
            (sy + sh).min(pic.height as f64),
        );
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let place = self
            .st
            .matrix
            .after(&Matrix::moved(dx - sx * kx, dy - sy * ky))
            .after(&Matrix::scaled(kx, ky));
        let laid = Laid {
            picture: pic,
            part: [x0, y0, x1 - x0, y1 - y0],
            place,
            smooth: self.st.smooth,
        };
        let small = laid.reduced();
        let laid = match &small {
            Some((picture, part, place)) => Laid {
                picture,
                part: *part,
                place: *place,
                smooth: true,
            },
            None => laid,
        };
        self.lay(&laid);
    }

    fn lay(&mut self, laid: &Laid) {
        let [x, y, w, h] = laid.part;
        let m = laid.place;
        if m.det() == 0.0 || m.parts().iter().any(|v| !v.is_finite()) {
            return;
        }
        let plain = self.st.blend == BlendMode::SourceOver && !self.casts_shadow();
        if plain && m.is_upright() {
            let ((ax, ay), (bx, by)) = (m.at(x, y), m.at(x + w, y + h));
            let edge = [ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)];
            self.lay_upright(laid, edge);
            return;
        }
        let mut quad = Shape::default();
        quad.rect(&m, x, y, w, h);
        let Some(path) = quad.path() else { return };
        let alpha = self.st.alpha as f32;
        self.compose(&path, |target, blend, mask, area| {
            let Some(mut colors) = Pixmap::new(area.width() as u32, area.height() as u32) else {
                return;
            };
            laid.shade(area, colors.data_mut());
            fill_with(
                target,
                &path,
                FillRule::Winding,
                &colors,
                area,
                (blend, alpha),
                mask,
            );
        });
    }

    /// An upright picture, the usual case: pixel by pixel.
    fn lay_upright(&mut self, laid: &Laid, edge: [f64; 4]) {
        // Edges close enough to a whole pixel are on it.
        let edge = edge.map(|v| {
            if (v - v.round()).abs() < 1.0 / 256.0 {
                v.round()
            } else {
                v
            }
        });
        let area = Area::around(edge[0], edge[1], edge[2], edge[3]).meet(&self.st.clip.area);
        if area.is_empty() {
            return;
        }
        let alpha = (self.st.alpha * 256.0).round() as u32;
        let part = |a: f64, b: f64, at: i32| {
            let c = (b.min(at as f64 + 1.0) - a.max(at as f64)).clamp(0.0, 1.0);
            (c * 256.0).round() as u32
        };
        let cols: Vec<u32> = (area.x0..area.x1)
            .map(|x| part(edge[0], edge[2], x))
            .collect();
        let sharp = cols.iter().all(|c| *c == 256);
        let clip = self.st.clip.mask.clone();
        let live = self.live.clone();
        let mut p = live.get();
        let wide = p.width as usize;
        laid.rows(&area, &mut |y, src| {
            let at = y as usize * wide + area.x0 as usize;
            let dst = &mut p.data[at * 4..][..src.len()];
            let row = part(edge[1], edge[3], y);
            match &clip {
                None if sharp => paint::over(dst, src, (alpha * row) >> 8),
                None => paint::over_covered(dst, src, (alpha * row) >> 8, cols.iter().copied()),
                Some(m) => {
                    let m = &m.data()[at..][..cols.len()];
                    // 255 is all of it.
                    let cover = m
                        .iter()
                        .zip(&cols)
                        .map(|(m, c)| ((*m as u32 + (*m as u32 >> 7)) * c) >> 8);
                    paint::over_covered(dst, src, (alpha * row) >> 8, cover);
                }
            }
        });
    }

    /// `getImageData`: straight colours. Outside the canvas all is empty.
    pub fn read(&self, x: i32, y: i32, w: u32, h: u32) -> Vec<u8> {
        let mut out = vec![0u8; w as usize * h as usize * 4];
        let p = self.live.get();
        let want = Area::new(x, y, x.saturating_add(w as i32), y.saturating_add(h as i32));
        let area = want.meet(&Area::new(0, 0, p.width as i32, p.height as i32));
        if area.is_empty() {
            return out;
        }
        let n = area.width() * 4;
        for row in area.y0..area.y1 {
            let from = (row as usize * p.width as usize + area.x0 as usize) * 4;
            let to = ((row - y) as usize * w as usize + (area.x0 - x) as usize) * 4;
            let line = &mut out[to..to + n];
            line.copy_from_slice(&p.data[from..from + n]);
            for q in line.as_chunks_mut::<4>().0 {
                straighten(q);
            }
        }
        out
    }

    /// `putImageData`: `part` (left, top, right, bottom) of a `w`×`h`
    /// picture with straight colours, whatever the state.
    pub fn write(&mut self, data: &[u8], w: u32, h: u32, x: i32, y: i32, part: Area) {
        let part = part.meet(&Area::new(0, 0, w as i32, h as i32));
        if part.is_empty() || data.len() < w as usize * h as usize * 4 {
            return;
        }
        let mut p = self.live.get();
        let all = Area::new(0, 0, p.width as i32, p.height as i32);
        let area = Area::new(
            x.saturating_add(part.x0),
            y.saturating_add(part.y0),
            x.saturating_add(part.x1),
            y.saturating_add(part.y1),
        )
        .meet(&all);
        if area.is_empty() {
            return;
        }
        each_row(&mut p, &area, |row, dst| {
            let from = ((row - y) as usize * w as usize + (area.x0 - x) as usize) * 4;
            dst.copy_from_slice(&data[from..from + dst.len()]);
            for q in dst.as_chunks_mut::<4>().0 {
                premultiply(q);
            }
        });
    }

    /// The outline of the lines along a path.
    fn outline(&self, s: &Shape) -> Option<Path> {
        let st = &self.st;
        let path = s.path()?;
        // The pen is as wide as the matrix makes it, now.
        let m = st.matrix;
        let back = m.inverse()?;
        let own = path.transform(back.skia())?;
        let scale = m.det().abs().sqrt() as f32;
        let dash = (!st.dash.is_empty())
            .then(|| StrokeDash::new(st.dash.clone(), st.dash_from as f32))
            .flatten();
        let stroke = Stroke {
            width: st.width as f32,
            miter_limit: st.miter as f32,
            line_cap: st.cap,
            line_join: st.join,
            dash: None,
        };
        let own = match dash {
            Some(d) => own.dash(&d, scale)?,
            None => own,
        };
        own.stroke(&stroke, scale)?.transform(m.skia())
    }

    fn casts_shadow(&self) -> bool {
        let s = &self.st.shadow;
        s.color.a > 0 && (s.blur > 0.0 || s.x != 0.0 || s.y != 0.0)
    }

    fn mask(&self, area: &Area, p: &Pixels) -> Option<Rc<Mask>> {
        let clip = &self.st.clip;
        if clip.mask.is_none() && clip.area.holds(area) {
            return None;
        }
        let (w, h) = (p.width, p.height);
        let boxed = clip.boxed.get_or_init(|| {
            let mut m = Mask::new(w, h).expect("a canvas has a size");
            let wide = w as usize;
            let a = clip.area;
            for y in a.y0..a.y1 {
                let row = &mut m.data_mut()[y as usize * wide..][a.x0 as usize..a.x1 as usize];
                match &clip.mask {
                    None => row.fill(255),
                    Some(old) => {
                        let old = &old.data()[y as usize * wide..][a.x0 as usize..a.x1 as usize];
                        row.copy_from_slice(old);
                    }
                }
            }
            Rc::new(m)
        });
        Some(boxed.clone())
    }

    /// Draw a shape the way the state says: with its shadow, through the
    /// clip, mixed with what is there. `draw` puts the shape itself on a
    /// surface.
    fn compose(
        &mut self,
        path: &Path,
        draw: impl Fn(&mut PixmapMut, BlendMode, Option<&Mask>, &Area),
    ) {
        use BlendMode::*;
        let live = self.live.clone();
        let mut p = live.get();
        let all = Area::new(0, 0, p.width as i32, p.height as i32);
        // Some ways of mixing also change what the shape doesn't touch.
        let everywhere = matches!(
            self.st.blend,
            Source | SourceIn | SourceOut | DestinationIn | DestinationAtop
        );
        let around = bounds(path);
        let area = around.meet(&self.st.clip.area);
        let shadow = self.casts_shadow().then(|| self.shadow(path, &all, &draw));
        let shadow = shadow.flatten();
        if self.st.clip.area.is_empty() || !everywhere && shadow.is_none() && area.is_empty() {
            return;
        }
        let paint = |blend| PixmapPaint {
            opacity: 1.0,
            blend_mode: blend,
            quality: FilterQuality::Nearest,
        };
        let one = Transform::identity();
        if everywhere {
            let Some(mut layer) = Pixmap::new(p.width, p.height) else {
                return;
            };
            if let Some(s) = &shadow {
                layer.draw_pixmap(0, 0, s.as_ref(), &paint(SourceOver), one, None);
            }
            let own = around.meet(&all);
            if !own.is_empty() {
                draw(&mut layer.as_mut(), SourceOver, None, &own);
            }
            let mask = self.mask(&all, &p);
            let old = mask.as_ref().map(|_| p.data.clone());
            if let Some(mut t) = target(&mut p) {
                let paint = paint(self.st.blend);
                t.draw_pixmap(0, 0, layer.as_ref(), &paint, one, None);
            }
            // Outside the clip all stays as it was.
            if let (Some(mask), Some(old)) = (mask, old) {
                let pixels = p.data.as_chunks_mut::<4>().0.iter_mut();
                for ((d, o), m) in pixels.zip(old.as_chunks::<4>().0).zip(mask.data()) {
                    match *m as u32 {
                        255 => {}
                        0 => *d = *o,
                        m => {
                            for k in 0..4 {
                                let v = d[k] as u32 * m + o[k] as u32 * (255 - m);
                                d[k] = ((v + 127) / 255) as u8;
                            }
                        }
                    }
                }
            }
            return;
        }
        if let Some(s) = &shadow {
            let mask = self.mask(&all, &p);
            if let Some(mut t) = target(&mut p) {
                let paint = paint(self.st.blend);
                t.draw_pixmap(0, 0, s.as_ref(), &paint, one, mask.as_deref());
            }
        }
        if !area.is_empty() {
            let mask = self.mask(&around, &p);
            if let Some(mut t) = target(&mut p) {
                draw(&mut t, self.st.blend, mask.as_deref(), &area);
            }
        }
    }

    /// The shadow of what `draw` draws, as large as the canvas.
    fn shadow(
        &self,
        path: &Path,
        all: &Area,
        draw: &impl Fn(&mut PixmapMut, BlendMode, Option<&Mask>, &Area),
    ) -> Option<Pixmap> {
        let s = &self.st.shadow;
        // What lies outside the canvas can still throw a shadow onto it.
        let reach = (s.blur * 1.5).ceil().min(2000.0) as i32 + 1;
        let (dx, dy) = (
            s.x.round().clamp(-1e6, 1e6) as i32,
            s.y.round().clamp(-1e6, 1e6) as i32,
        );
        let seen = Area::new(
            all.x0 - dx - reach,
            all.y0 - dy - reach,
            all.x1 - dx + reach,
            all.y1 - dy + reach,
        );
        let from = bounds(path).meet(&seen);
        if from.is_empty() {
            return None;
        }
        // Only what is on the canvas is drawn by `draw`; the rest is filled
        // from the shape, which is all its shadow needs.
        let room = Area::new(
            from.x0 - reach,
            from.y0 - reach,
            from.x1 + reach,
            from.y1 + reach,
        );
        let (w, h) = (room.width(), room.height());
        let mut alpha = vec![0u8; w * h];
        let on = from.meet(all);
        if from == on {
            let mut layer = Pixmap::new(all.x1 as u32, all.y1 as u32)?;
            draw(&mut layer.as_mut(), BlendMode::SourceOver, None, &on);
            let wide = all.x1 as usize;
            for y in on.y0..on.y1 {
                let src = &layer.data()[(y as usize * wide + on.x0 as usize) * 4..];
                let dst = &mut alpha[(y - room.y0) as usize * w + (on.x0 - room.x0) as usize..];
                for (a, p) in dst.iter_mut().zip(src.as_chunks::<4>().0).take(on.width()) {
                    *a = p[3];
                }
            }
        } else {
            let mut mask = Mask::new(w as u32, h as u32)?;
            let at = Transform::from_translate(-room.x0 as f32, -room.y0 as f32);
            mask.fill_path(path, FillRule::Winding, true, at);
            alpha.copy_from_slice(mask.data());
            let k = (self.st.alpha * 256.0) as u32;
            for a in &mut alpha {
                *a = ((*a as u32 * k) >> 8) as u8;
            }
        }
        blur(&mut alpha, w, h, s.blur / 2.0);
        let mut out = Pixmap::new(all.x1 as u32, all.y1 as u32)?;
        let to = Area::new(room.x0 + dx, room.y0 + dy, room.x1 + dx, room.y1 + dy).meet(all);
        if to.is_empty() {
            return None;
        }
        let wide = all.x1 as usize;
        let c = s.color;
        for y in to.y0..to.y1 {
            let src = &alpha[(y - dy - room.y0) as usize * w + (to.x0 - dx - room.x0) as usize..];
            let dst = &mut out.data_mut()[(y as usize * wide + to.x0 as usize) * 4..];
            for (p, a) in dst
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(src)
                .take(to.width())
            {
                let a = (*a as u32 * c.a as u32 + 127) / 255;
                *p = [c.r, c.g, c.b, a as u8];
                premultiply(p);
            }
        }
        Some(out)
    }

    fn paint(&mut self, path: Option<Path>, rule: FillRule, with: With) {
        let Some(path) = path else {
            // A shape of nothing still wipes the canvas for these.
            if matches!(
                self.st.blend,
                BlendMode::Source
                    | BlendMode::SourceIn
                    | BlendMode::SourceOut
                    | BlendMode::DestinationIn
                    | BlendMode::DestinationAtop
            ) {
                let c = self.st.clip.area;
                let far = Shape::default();
                let mut b = PathBuilder::new();
                b.move_to(-10.0, -10.0);
                b.line_to(-9.0, -10.0);
                b.line_to(-9.0, -9.0);
                if let (Some(p), false, true) = (b.finish(), c.is_empty(), far.is_empty()) {
                    self.compose(&p, |_, _, _, _| {});
                }
            }
            return;
        };
        let style = match with {
            With::Fill => self.st.fill.clone(),
            With::Stroke => self.st.stroke.clone(),
        };
        let alpha = self.st.alpha as f32;
        if let Style::Color(c) = style {
            let color = solid(c, alpha);
            self.compose(&path, |target, blend_mode, mask, _| {
                let paint = Paint {
                    shader: Shader::SolidColor(color),
                    blend_mode,
                    ..Paint::default()
                };
                target.fill_path(&path, &paint, rule, Transform::identity(), mask);
            });
            return;
        }
        let Some(back) = self.st.matrix.inverse() else {
            return;
        };
        let smooth = self.st.smooth;
        self.compose(&path, |target, blend, mask, area| {
            let Some(mut colors) = Pixmap::new(area.width() as u32, area.height() as u32) else {
                return;
            };
            style.shade(&back, area, smooth, colors.data_mut());
            fill_with(target, &path, rule, &colors, area, (blend, alpha), mask);
        });
    }

    /// One colour over an upright rectangle, the most usual thing of all.
    fn quick_rect(&mut self, r: [f64; 4], c: Color) -> bool {
        let near = |v: f64| (v - v.round()).abs() < 1.0 / 256.0;
        let plain = self.st.blend == BlendMode::SourceOver
            && !self.casts_shadow()
            && self.st.clip.mask.is_none()
            && r.iter().all(|v| near(*v));
        if !plain {
            return false;
        }
        let [x0, y0, x1, y1] = r.map(|v| v.round() as i32);
        let area = Area::new(x0, y0, x1, y1).meet(&self.st.clip.area);
        let alpha = (c.a as f64 * self.st.alpha).round() as u8;
        if area.is_empty() || alpha == 0 {
            return true;
        }
        let mut q = [c.r, c.g, c.b, alpha];
        premultiply(&mut q);
        let mut p = self.live.get();
        each_row(&mut p, &area, |_, row| {
            let row = row.as_chunks_mut::<4>().0;
            if alpha == 255 {
                row.fill(q);
                return;
            }
            let rest = 255 - alpha as u32;
            for d in row {
                for k in 0..4 {
                    let v = d[k] as u32 * rest + 128;
                    d[k] = q[k].saturating_add(((v + (v >> 8)) >> 8) as u8);
                }
            }
        });
        true
    }
}

/// The canvas as `tiny-skia` wants it.
fn target(p: &mut Pixels) -> Option<PixmapMut<'_>> {
    PixmapMut::from_bytes(&mut p.data, p.width, p.height)
}

fn rule(even_odd: bool) -> FillRule {
    if even_odd {
        FillRule::EvenOdd
    } else {
        FillRule::Winding
    }
}

fn solid(c: Color, alpha: f32) -> tiny_skia::Color {
    let mut color = tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a);
    color.apply_opacity(alpha);
    color
}

fn bounds(p: &Path) -> Area {
    let b = p.bounds();
    Area::around(
        b.left() as f64,
        b.top() as f64,
        b.right() as f64,
        b.bottom() as f64,
    )
}

/// Calls `f` with each row of `area`, which lies on the canvas.
fn each_row(p: &mut Pixels, area: &Area, mut f: impl FnMut(i32, &mut [u8])) {
    let wide = p.width as usize * 4;
    for y in area.y0..area.y1 {
        let row = &mut p.data[y as usize * wide..][..wide];
        f(y, &mut row[area.x0 as usize * 4..area.x1 as usize * 4]);
    }
}

/// Fill a path with colours worked out for `area`.
fn fill_with(
    target: &mut PixmapMut,
    path: &Path,
    rule: FillRule,
    colors: &Pixmap,
    area: &Area,
    (blend_mode, opacity): (BlendMode, f32),
    mask: Option<&Mask>,
) {
    if blend_mode == BlendMode::SourceOver && opacity <= 1.0 {
        let alpha = (opacity * 256.0).round() as u32;
        cover_with(target, path, rule, colors, area, alpha, mask);
        return;
    }
    let colors: PixmapRef = colors.as_ref();
    let paint = Paint {
        shader: tiny_skia::Pattern::new(
            colors,
            SpreadMode::Pad,
            FilterQuality::Nearest,
            opacity,
            Transform::from_translate(area.x0 as f32, area.y0 as f32),
        ),
        blend_mode,
        ..Paint::default()
    };
    target.fill_path(path, &paint, rule, Transform::identity(), mask);
}

/// The usual way of mixing, quicker: the shape as a mask, then row by row.
fn cover_with(
    target: &mut PixmapMut,
    path: &Path,
    rule: FillRule,
    colors: &Pixmap,
    area: &Area,
    alpha: u32,
    mask: Option<&Mask>,
) {
    let wide = target.width() as usize;
    let n = area.width();
    // An upright rectangle on whole pixels covers all of them.
    let b = path.bounds();
    let sides = [b.left(), b.top(), b.right(), b.bottom()];
    let whole = path.len() <= 6
        && sides.iter().all(|v| v.fract() == 0.0)
        && path.points().iter().all(|p| {
            (p.x == b.left() || p.x == b.right()) && (p.y == b.top() || p.y == b.bottom())
        });
    let cover = if whole {
        None
    } else {
        let Some(mut m) = Mask::new(n as u32, area.height() as u32) else {
            return;
        };
        let at = Transform::from_translate(-area.x0 as f32, -area.y0 as f32);
        m.fill_path(path, rule, true, at);
        Some(m)
    };
    // 255 is all of it.
    let full = |v: u8| v as u32 + (v as u32 >> 7);
    for (i, y) in (area.y0..area.y1).enumerate() {
        let at = y as usize * wide + area.x0 as usize;
        let dst = &mut target.data_mut()[at * 4..][..n * 4];
        let src = &colors.data()[i * n * 4..][..n * 4];
        let own = cover.as_ref().map(|m| &m.data()[i * n..][..n]);
        let clip = mask.map(|m| &m.data()[at..][..n]);
        match (own, clip) {
            (None, None) => paint::over(dst, src, alpha),
            (Some(m), None) | (None, Some(m)) => {
                paint::over_covered(dst, src, alpha, m.iter().map(|v| full(*v)))
            }
            (Some(a), Some(b)) => {
                let both = a.iter().zip(b).map(|(a, b)| (full(*a) * full(*b)) >> 8);
                paint::over_covered(dst, src, alpha, both)
            }
        }
    }
}

/// Three box blurs, which together come close to a Gaussian one.
fn blur(a: &mut Vec<u8>, w: usize, h: usize, sigma: f64) {
    if sigma <= 0.0 || w == 0 || h == 0 {
        return;
    }
    // Widths of the three boxes, as CSS and SVG say.
    let d = ((sigma * 3.0 * std::f64::consts::TAU.sqrt() / 4.0 + 0.5).floor() as usize).max(1);
    let boxes = if d % 2 == 1 {
        [(d / 2, d / 2); 3]
    } else {
        [(d / 2, d / 2 - 1), (d / 2 - 1, d / 2), (d / 2, d / 2)]
    };
    let mut other = vec![0u8; a.len()];
    for turn in 0..2 {
        // Across, then down: each pass also swaps rows and columns.
        let (w, h) = if turn == 0 { (w, h) } else { (h, w) };
        for (back, on) in boxes {
            for (src, dst) in a.chunks_exact(w).zip(other.chunks_exact_mut(w)) {
                let n = (back + on + 1) as u32;
                let mut sum: u32 = src.iter().take(on).map(|v| *v as u32).sum();
                for i in 0..w {
                    sum += src.get(i + on).map_or(0, |v| *v as u32);
                    dst[i] = ((sum + n / 2) / n) as u8;
                    if i >= back {
                        sum -= src[i - back] as u32;
                    }
                }
            }
            std::mem::swap(a, &mut other);
        }
        for (y, row) in a.chunks_exact(w).enumerate() {
            for (x, v) in row.iter().enumerate() {
                other[x * h + y] = *v;
            }
        }
        std::mem::swap(a, &mut other);
    }
}

/// A PNG file of straight pixels.
pub fn png(width: u32, height: u32, straight: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    enc.set_filter(png::FilterType::Sub);
    let mut w = enc.write_header().ok()?;
    w.write_image_data(straight).ok()?;
    w.finish().ok()?;
    Some(out)
}
