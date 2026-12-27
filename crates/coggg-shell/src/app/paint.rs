//! Drawing a page's display list.

use super::*;
use crate::canvas::snap;
use crate::compose;
use coggg_engine::display::{DisplayItem, DisplayList, Group};
use coggg_engine::style::visual::Matrix;

/// Where and with what the items of a display list are drawn.
pub(crate) struct Brush {
    /// From the page's coordinates to the canvas's.
    pub ox: f32,
    pub oy: f32,
    /// What can be seen, in the canvas's coordinates.
    pub window: Rect,
    /// For moving pictures: how long the page is shown.
    pub elapsed_ms: u64,
    /// When the next picture of one of them is due.
    pub next_frame: Option<u64>,
    /// On the canvas of a group: how much larger than usual it is.
    pub stretch: Option<f32>,
}

/// Most pixels a group is painted with. A larger one is painted smaller and
/// enlarged.
const MOST_PIXELS: f32 = 24_000_000.0;

impl BrowserApp {
    pub(crate) fn draw_items(
        &mut self,
        canvas: &mut Canvas,
        dl: &DisplayList,
        items: &[DisplayItem],
        b: &mut Brush,
    ) {
        let (ox, oy) = (b.ox, b.oy);
        let window = b.window;
        let visible = Rect::new(window.x - ox, window.y - oy, window.width, window.height);
        // Boxes with round corners that are being drawn into.
        let mut open: Vec<(u32, crate::canvas::Corners)> = Vec::new();
        let mut i = 0;
        while i < items.len() {
            let item = &items[i];
            i += 1;
            let mut inside: &[DisplayItem] = &[];
            if matches!(item.paint, Paint::Begin(_)) {
                let end = end_of(items, i);
                inside = &items[i..end];
                i = (end + 1).min(items.len());
            }
            if !item.reach().intersects(&visible) {
                continue;
            }
            // Clip from `overflow` (document coordinates) within the page.
            let pr = match item.clip {
                Some(c) => {
                    let c = Rect::new(c.x + ox, c.y + oy, c.width, c.height);
                    match c.intersection(&window) {
                        Some(c) => c,
                        None => continue,
                    }
                }
                None => window,
            };
            let rounds = dl.rounds_of(item.clip);
            let same = rounds.iter().zip(&open);
            let same = same.take_while(|(r, o)| o.0 == **r).count();
            while open.len() > same {
                open.pop().into_iter().for_each(|o| canvas.round_off(o.1));
            }
            for n in &rounds[same..] {
                let r = &dl.rounds[*n as usize - 1];
                let at = Rect::new(r.rect.x + ox, r.rect.y + oy, r.rect.width, r.rect.height);
                open.push((*n, canvas.corners(at, r.radii)));
            }
            if let Paint::Begin(g) = &item.paint {
                self.draw_group(canvas, dl, g, inside, pr, b);
                continue;
            }
            match &item.paint {
                Paint::Rect { rect, color } => {
                    canvas.fill_rect(
                        Rect::new(rect.x + ox, rect.y + oy, rect.width, rect.height),
                        *color,
                        pr,
                    );
                }
                Paint::RoundedRect { rect, radii, color } => canvas.fill_rounded(
                    Rect::new(rect.x + ox, rect.y + oy, rect.width, rect.height),
                    *radii,
                    *color,
                    pr,
                ),
                Paint::Polyline {
                    points,
                    width,
                    color,
                } => {
                    let pts: Vec<(f32, f32)> =
                        points.iter().map(|(x, y)| (x + ox, y + oy)).collect();
                    canvas.stroke_polyline(&pts, *width, *color, pr)
                }
                Paint::RoundedBorder {
                    rect,
                    radii,
                    widths,
                    color,
                    part,
                } => {
                    let part: Vec<(f32, f32)> =
                        part.iter().map(|(x, y)| (x + ox, y + oy)).collect();
                    canvas.fill_rounded_ring(
                        Rect::new(rect.x + ox, rect.y + oy, rect.width, rect.height),
                        *radii,
                        *widths,
                        *color,
                        &part,
                        pr,
                    )
                }
                Paint::Polygon { points, color } => {
                    let pts: Vec<(f32, f32)> =
                        points.iter().map(|(x, y)| (x + ox, y + oy)).collect();
                    canvas.fill_polygon(&pts, *color, pr)
                }
                Paint::Text {
                    x,
                    baseline,
                    text,
                    font,
                    color,
                } => canvas.draw_text(&self.fonts, text, x + ox, baseline + oy, *font, *color, pr),
                Paint::Frame { rect } => {
                    let Some(n) = item.node else { continue };
                    let at = b.stretch.map(|k| {
                        let z = self.zoom;
                        let there =
                            |r: Rect| Rect::new(r.x * z, r.y * z, r.width * z, r.height * z);
                        let r = Rect::new(rect.x + ox, rect.y + oy, rect.width, rect.height);
                        (there(r), there(pr), k)
                    });
                    self.draw_frame(n, canvas, at);
                }
                Paint::Controls { rect } => {
                    let Some(n) = item.node else { continue };
                    let r = Rect::new(rect.x + ox, rect.y + oy, rect.width, rect.height);
                    self.draw_film_controls(n, canvas, r, pr);
                }
                Paint::Begin(_) | Paint::End => {}
                Paint::Image { rect, image } => {
                    let dst = Rect::new(rect.x + ox, rect.y + oy, rect.width, rect.height);
                    let (pixels, next) = image.frame_at(b.elapsed_ms);
                    if let Some(n) = next.filter(|_| self.anim_clock.is_some()) {
                        if dst.intersection(&pr).is_some() {
                            b.next_frame = Some(b.next_frame.map_or(n, |m: u64| m.min(n)));
                        }
                    }
                    if let (Some(_), Some(n)) = (&image.live, item.node) {
                        let s = canvas.scale;
                        self.film_drawn(n, dst.width * s, dst.height * s);
                    }
                    canvas.draw_image_pixels(image, pixels, dst, pr)
                }
                Paint::Gradient {
                    rect,
                    radii,
                    geometry,
                    stops,
                    repeating,
                } => {
                    use coggg_engine::display::GradientGeometry as G;
                    let g = match *geometry {
                        G::Linear { x0, y0, x1, y1 } => G::Linear {
                            x0: x0 + ox,
                            y0: y0 + oy,
                            x1: x1 + ox,
                            y1: y1 + oy,
                        },
                        G::Radial { cx, cy, rx, ry } => G::Radial {
                            cx: cx + ox,
                            cy: cy + oy,
                            rx,
                            ry,
                        },
                    };
                    canvas.fill_gradient(
                        Rect::new(rect.x + ox, rect.y + oy, rect.width, rect.height),
                        *radii,
                        g,
                        stops,
                        *repeating,
                        pr,
                    )
                }
                Paint::Shadow {
                    rect,
                    radii,
                    blur,
                    color,
                    inset,
                    cutout,
                    cutout_radii,
                } => canvas.draw_shadow(
                    Rect::new(rect.x + ox, rect.y + oy, rect.width, rect.height),
                    *radii,
                    *blur,
                    *color,
                    *inset,
                    Rect::new(cutout.x + ox, cutout.y + oy, cutout.width, cutout.height),
                    *cutout_radii,
                    pr,
                ),
                Paint::ClippedText {
                    clip,
                    x,
                    baseline,
                    text,
                    font,
                    color,
                } => {
                    let c = Rect::new(clip.x + ox, clip.y + oy, clip.width, clip.height);
                    if let Some(c) = c.intersection(&pr) {
                        canvas.draw_text(
                            &self.fonts,
                            text,
                            x + ox,
                            baseline + oy,
                            *font,
                            *color,
                            c,
                        );
                    }
                }
            }
        }
        while let Some(o) = open.pop() {
            canvas.round_off(o.1);
        }
    }

    /// Paint a group's items on a canvas of their own, and that onto this
    /// one within `clip`.
    fn draw_group(
        &mut self,
        canvas: &mut Canvas,
        dl: &DisplayList,
        g: &Group,
        items: &[DisplayItem],
        clip: Rect,
        b: &mut Brush,
    ) {
        let s = canvas.scale;
        // From where it is laid out to the canvas, in its coordinates.
        let m = Matrix::shift(b.ox, b.oy, 0.0).times(&g.matrix.unwrap_or(Matrix::ONE));
        let Some(back) = m.back() else { return };
        let reach: f32 = g.filters.iter().map(|f| f.reach()).sum();
        if let Some((filters, rect, radii)) = &g.behind {
            self.draw_behind(canvas, filters, m.around(*rect), *radii, clip, g);
        }
        // What of it may be seen.
        let grown =
            |r: Rect, e: f32| Rect::new(r.x - e, r.y - e, r.width + 2.0 * e, r.height + 2.0 * e);
        let mut area = g.bounds;
        if let (Some(o), true) = (&g.shape, g.filters.is_empty()) {
            area = match area.intersection(&o.bounds()) {
                Some(a) => a,
                None => return,
            };
        }
        let area = grown(area, reach);
        let seen = Matrix::from_plane(&back).around(clip);
        let Some(area) = area.intersection(&grown(seen, reach + 2.0 / s)) else {
            return;
        };
        if area.width <= 0.0 || area.height <= 0.0 {
            return;
        }
        // As many pixels as it will have on the screen.
        let k = stretch(&m, area).clamp(0.02, 12.0);
        let mut own = s * k;
        let pixels = area.width * area.height * own * own;
        if pixels > MOST_PIXELS {
            own *= (MOST_PIXELS / pixels).sqrt();
        }
        let most = 8000.0;
        own = own.min(most / area.width).min(most / area.height);
        // Its pixels are those of this canvas where they can be.
        let v = &m.0;
        let grid =
            |from: f32, shift: f32| ((from * own + shift * s).floor() - 1.0 - shift * s) / own;
        let (x, y) = (grid(area.x, v[12]), grid(area.y, v[13]));
        let w = ((area.right() - x) * own).ceil() + 1.0;
        let h = ((area.bottom() - y) * own).ceil() + 1.0;
        let mut inner = canvas.child(w as u32, h as u32, own);
        let mut brush = Brush {
            ox: -x,
            oy: -y,
            window: Rect::new(0.0, 0.0, w / own, h / own),
            elapsed_ms: b.elapsed_ms,
            next_frame: b.next_frame,
            stretch: Some(own / s * b.stretch.unwrap_or(1.0)),
        };
        self.draw_items(&mut inner, dl, items, &mut brush);
        b.next_frame = brush.next_frame;
        for f in &g.filters {
            compose::filter(&mut inner.pixmap, f, own);
        }
        if let Some(o) = &g.shape {
            let mut o = o.clone();
            o.shift(-x, -y);
            o.scale(own);
            compose::cut_out(&mut inner.pixmap, &o);
        }
        // From this canvas's pixels to its own.
        let to = |p: [f32; 9]| {
            // back: canvas coordinates → layout; then into its pixels.
            let mut r = p;
            for c in 0..3 {
                r[c] = (p[c] - x * p[6 + c]) * own;
                r[3 + c] = (p[3 + c] - y * p[6 + c]) * own;
            }
            for r in r.as_chunks_mut::<3>().0 {
                r[0] /= s;
                r[1] /= s;
            }
            let last = r[8];
            r.map(|v| v / last)
        };
        let on = clip.intersection(&m.around(grown(area, 1.0 / own)));
        if let Some(on) = on {
            let on = (
                snap(on.x * s) as i32,
                snap(on.y * s) as i32,
                snap(on.right() * s) as i32,
                snap(on.bottom() * s) as i32,
            );
            let back = to(back);
            compose::put(
                &mut canvas.pixmap,
                &inner.pixmap,
                &back,
                on,
                g.opacity,
                g.blend,
            );
        }
        canvas.take_back(inner);
    }

    /// `backdrop-filter`: change what is already there behind a box.
    fn draw_behind(
        &mut self,
        canvas: &mut Canvas,
        filters: &[coggg_engine::style::visual::Filter],
        rect: Rect,
        radii: [f32; 4],
        clip: Rect,
        g: &Group,
    ) {
        let s = canvas.scale;
        let Some(seen) = rect.intersection(&clip) else {
            return;
        };
        let reach: f32 = filters.iter().map(|f| f.reach()).sum();
        let (cw, ch) = (canvas.pixmap.width() as f32, canvas.pixmap.height() as f32);
        let x0 = ((seen.x - reach) * s).floor().clamp(0.0, cw);
        let y0 = ((seen.y - reach) * s).floor().clamp(0.0, ch);
        let x1 = ((seen.right() + reach) * s).ceil().clamp(0.0, cw);
        let y1 = ((seen.bottom() + reach) * s).ceil().clamp(0.0, ch);
        let area = tiny_skia::IntRect::from_ltrb(x0 as i32, y0 as i32, x1 as i32, y1 as i32);
        let Some(mut own) = area.and_then(|a| canvas.pixmap.clone_rect(a)) else {
            return;
        };
        for f in filters {
            compose::filter(&mut own, f, s);
        }
        let corners = canvas.corners(rect, radii);
        let on = (
            snap(seen.x * s) as i32,
            snap(seen.y * s) as i32,
            snap(seen.right() * s) as i32,
            snap(seen.bottom() * s) as i32,
        );
        let back = [1.0, 0.0, -x0, 0.0, 1.0, -y0, 0.0, 0.0, 1.0];
        compose::put(&mut canvas.pixmap, &own, &back, on, g.opacity, 0);
        canvas.round_off(corners);
    }
}

/// Where the group whose first item is at `from` ends.
pub(crate) fn end_of(items: &[DisplayItem], from: usize) -> usize {
    let mut depth = 0;
    for (i, item) in items.iter().enumerate().skip(from) {
        match item.paint {
            Paint::Begin(_) => depth += 1,
            Paint::End if depth == 0 => return i,
            Paint::End => depth -= 1,
            _ => {}
        }
    }
    items.len()
}

/// How much larger a matrix makes things in `area`, at most.
fn stretch(m: &Matrix, area: Rect) -> f32 {
    let (x, y) = (area.x + area.width / 2.0, area.y + area.height / 2.0);
    let o = m.point(x, y);
    let far = |p: (f32, f32)| ((p.0 - o.0).powi(2) + (p.1 - o.1).powi(2)).sqrt();
    let k = far(m.point(x + 1.0, y)).max(far(m.point(x, y + 1.0)));
    // The same in every part of the area, and whole numbers stay exact.
    if (k - k.round()).abs() < 1e-3 {
        k.round()
    } else {
        (k * 2048.0).round() / 2048.0
    }
}
