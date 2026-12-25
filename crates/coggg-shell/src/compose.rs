//! Pictures painted on their own first and then put onto the page: turned
//! and sized by `transform`, changed by `filter`, cut out by `clip-path`,
//! faded by `opacity` and mixed by `mix-blend-mode`.
//!
//! All pixels here are premultiplied RGBA.

use coggg_engine::style::visual::{Filter, Outline, Seg};
use tiny_skia::{BlendMode, FillRule, Mask, PathBuilder, Pixmap, PixmapPaint, Transform};

/// The blend modes in the order of [`coggg_engine::style::visual::BLENDS`].
pub fn blend_mode(n: u8) -> BlendMode {
    use BlendMode as B;
    match coggg_engine::style::visual::BLENDS.get(n as usize) {
        Some(&"multiply") => B::Multiply,
        Some(&"screen") => B::Screen,
        Some(&"overlay") => B::Overlay,
        Some(&"darken") => B::Darken,
        Some(&"lighten") => B::Lighten,
        Some(&"color-dodge") => B::ColorDodge,
        Some(&"color-burn") => B::ColorBurn,
        Some(&"hard-light") => B::HardLight,
        Some(&"soft-light") => B::SoftLight,
        Some(&"difference") => B::Difference,
        Some(&"exclusion") => B::Exclusion,
        Some(&"hue") => B::Hue,
        Some(&"saturation") => B::Saturation,
        Some(&"color") => B::Color,
        Some(&"luminosity") => B::Luminosity,
        Some(&"plus-lighter") => B::Plus,
        _ => B::SourceOver,
    }
}

/// A rectangle of whole pixels: left, top, right, bottom.
pub type Area = (i32, i32, i32, i32);

/// Put `src` onto `dst` within `area`. `back` goes from a point of `dst` to
/// one of `src`, both in pixels: a 3 × 3 matrix, row by row.
pub fn put(dst: &mut Pixmap, src: &Pixmap, back: &[f32; 9], area: Area, opacity: f32, blend: u8) {
    let (w, h) = (dst.width() as i32, dst.height() as i32);
    let (x0, y0) = (area.0.max(0), area.1.max(0));
    let (x1, y1) = (area.2.min(w), area.3.min(h));
    if x1 <= x0 || y1 <= y0 || opacity <= 0.0 {
        return;
    }
    let mode = blend_mode(blend);
    if mode != BlendMode::SourceOver {
        // Warp first, then let tiny-skia mix.
        let Some(mut own) = Pixmap::new((x1 - x0) as u32, (y1 - y0) as u32) else {
            return;
        };
        let mut moved = *back;
        for r in 0..3 {
            moved[r * 3 + 2] += back[r * 3] * x0 as f32 + back[r * 3 + 1] * y0 as f32;
        }
        let whole = (0, 0, x1 - x0, y1 - y0);
        put(&mut own, src, &moved, whole, 1.0, 0);
        let paint = PixmapPaint {
            opacity,
            blend_mode: mode,
            ..Default::default()
        };
        dst.draw_pixmap(x0, y0, own.as_ref(), &paint, Transform::identity(), None);
        return;
    }
    let fade = (opacity.clamp(0.0, 1.0) * 256.0).round() as u32;
    let (sw, sh) = (src.width() as i32, src.height() as i32);
    let from = src.data();
    let stride = w as usize * 4;
    let data = dst.data_mut();
    let near = |v: f32| (v - v.round()).abs() < 1e-3;
    let plain = near(back[2]) && near(back[5]) && {
        let one = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0];
        let own = [0, 1, 3, 4, 6, 7, 8].map(|i| back[i]);
        one.iter().zip(own).all(|(a, b)| (a - b).abs() < 1e-6)
    };
    if plain {
        // Pixel for pixel.
        let (dx, dy) = (back[2].round() as i32, back[5].round() as i32);
        let (x0, x1) = (x0.max(-dx), x1.min(sw - dx));
        if x1 <= x0 {
            return;
        }
        for y in y0.max(-dy)..y1.min(sh - dy) {
            let s = (((y + dy) * sw + x0 + dx) * 4) as usize;
            let line = &from[s..s + (x1 - x0) as usize * 4];
            let d = y as usize * stride + x0 as usize * 4;
            let row = &mut data[d..d + (x1 - x0) as usize * 4];
            for (d, s) in row
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(line.as_chunks::<4>().0)
            {
                over(d, *s, fade);
            }
        }
        return;
    }
    let texel = |x: i32, y: i32| -> [u32; 4] {
        if x < 0 || y < 0 || x >= sw || y >= sh {
            return [0; 4];
        }
        let i = ((y * sw + x) * 4) as usize;
        let p = &from[i..i + 4];
        [p[0] as u32, p[1] as u32, p[2] as u32, p[3] as u32]
    };
    let flat = back[6].abs() < 1e-9 && back[7].abs() < 1e-9;
    for y in y0..y1 {
        let row = &mut data[y as usize * stride..][..stride];
        let fy = y as f32 + 0.5;
        for x in x0..x1 {
            let fx = x as f32 + 0.5;
            let mut u = back[0] * fx + back[1] * fy + back[2];
            let mut v = back[3] * fx + back[4] * fy + back[5];
            let q = back[6] * fx + back[7] * fy + back[8];
            if !flat || (q - 1.0).abs() > 1e-6 {
                if q.abs() < 1e-9 {
                    continue;
                }
                u /= q;
                v /= q;
            }
            let (u, v) = (u - 0.5, v - 0.5);
            if !(u > -1.0 && v > -1.0 && u < sw as f32 && v < sh as f32) {
                continue;
            }
            let (fu, fv) = (u.floor(), v.floor());
            let (wx, wy) = (((u - fu) * 256.0) as u32, ((v - fv) * 256.0) as u32);
            let (iu, iv) = (fu as i32, fv as i32);
            let (a, b) = (texel(iu, iv), texel(iu + 1, iv));
            let (c, d) = (texel(iu, iv + 1), texel(iu + 1, iv + 1));
            let mut p = [0u8; 4];
            for k in 0..4 {
                let up = a[k] * (256 - wx) + b[k] * wx;
                let down = c[k] * (256 - wx) + d[k] * wx;
                p[k] = ((up * (256 - wy) + down * wy + 0x8000) >> 16) as u8;
            }
            let at = x as usize * 4;
            if let Some(d) = row[at..].first_chunk_mut::<4>() {
                over(d, p, fade);
            }
        }
    }
}

fn over(d: &mut [u8; 4], s: [u8; 4], fade: u32) {
    if s[3] == 0 && s == [0; 4] {
        return;
    }
    if s[3] == 255 && fade >= 256 {
        *d = s;
        return;
    }
    let s = s.map(|v| (v as u32 * fade + 128) >> 8);
    let rest = 255 - s[3].min(255);
    for k in 0..4 {
        d[k] = (s[k] + (d[k] as u32 * rest + 127) / 255).min(255) as u8;
    }
}

/// Keep only what is inside the outline, which is in pixels already.
pub fn cut_out(p: &mut Pixmap, outline: &Outline) {
    let mut pb = PathBuilder::new();
    let mut open = false;
    for s in &outline.segs {
        match *s {
            Seg::To(x, y) => {
                pb.move_to(x, y);
                open = true;
            }
            Seg::Line(x, y) if open => pb.line_to(x, y),
            Seg::Curve([a, b, c, d, x, y]) if open => pb.cubic_to(a, b, c, d, x, y),
            Seg::Close if open => pb.close(),
            _ => {}
        }
    }
    let path = pb.finish();
    let Some((path, mut mask)) = path.zip(Mask::new(p.width(), p.height())) else {
        p.fill(tiny_skia::Color::TRANSPARENT);
        return;
    };
    let rule = if outline.holes {
        FillRule::EvenOdd
    } else {
        FillRule::Winding
    };
    mask.fill_path(&path, rule, true, Transform::identity());
    p.apply_mask(&mask);
}

/// Apply one filter. Lengths are in CSS pixels, `scale` device pixels each.
pub fn filter(p: &mut Pixmap, f: &Filter, scale: f32) {
    // A colour matrix, row by row, for straight colours from 0 to 1.
    let grey = |k: f32| {
        // As in the Filter Effects specification.
        let k = 1.0 - k.clamp(0.0, 1.0);
        [
            0.2126 + 0.7874 * k,
            0.7152 - 0.7152 * k,
            0.0722 - 0.0722 * k,
            0.2126 - 0.2126 * k,
            0.7152 + 0.2848 * k,
            0.0722 - 0.0722 * k,
            0.2126 - 0.2126 * k,
            0.7152 - 0.7152 * k,
            0.0722 + 0.9278 * k,
        ]
    };
    match *f {
        Filter::Url(_) => {}
        Filter::Blur(r) => blur(p, r * scale),
        Filter::Brightness(k) => straight(p, |c| c.map(|v| v * k)),
        Filter::Contrast(k) => straight(p, |c| c.map(|v| (v - 0.5) * k + 0.5)),
        Filter::Invert(k) => {
            let k = k.clamp(0.0, 1.0);
            straight(p, |c| c.map(|v| v * (1.0 - 2.0 * k) + k));
        }
        Filter::Grayscale(k) => mixed(p, grey(k)),
        Filter::Saturate(k) => mixed(
            p,
            [
                0.213 + 0.787 * k,
                0.715 - 0.715 * k,
                0.072 - 0.072 * k,
                0.213 - 0.213 * k,
                0.715 + 0.285 * k,
                0.072 - 0.072 * k,
                0.213 - 0.213 * k,
                0.715 - 0.715 * k,
                0.072 + 0.928 * k,
            ],
        ),
        Filter::Sepia(k) => {
            let k = 1.0 - k.clamp(0.0, 1.0);
            mixed(
                p,
                [
                    0.393 + 0.607 * k,
                    0.769 - 0.769 * k,
                    0.189 - 0.189 * k,
                    0.349 - 0.349 * k,
                    0.686 + 0.314 * k,
                    0.168 - 0.168 * k,
                    0.272 - 0.272 * k,
                    0.534 - 0.534 * k,
                    0.131 + 0.869 * k,
                ],
            );
        }
        Filter::HueRotate(deg) => {
            let (s, c) = deg.to_radians().sin_cos();
            mixed(
                p,
                [
                    0.213 + c * 0.787 - s * 0.213,
                    0.715 - c * 0.715 - s * 0.715,
                    0.072 - c * 0.072 + s * 0.928,
                    0.213 - c * 0.213 + s * 0.143,
                    0.715 + c * 0.285 + s * 0.140,
                    0.072 - c * 0.072 - s * 0.283,
                    0.213 - c * 0.213 - s * 0.787,
                    0.715 - c * 0.715 + s * 0.715,
                    0.072 + c * 0.928 + s * 0.072,
                ],
            );
        }
        Filter::Opacity(k) => {
            let k = (k.clamp(0.0, 1.0) * 256.0).round() as u32;
            for v in p.data_mut() {
                *v = ((*v as u32 * k + 128) >> 8) as u8;
            }
        }
        Filter::DropShadow {
            dx,
            dy,
            blur: r,
            color,
        } => {
            let Some(mut shade) = Pixmap::new(p.width(), p.height()) else {
                return;
            };
            let a = color.a as u32;
            let c = [color.r as u32, color.g as u32, color.b as u32, 255];
            let own = p.data().as_chunks::<4>().0;
            for (d, s) in shade.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(own) {
                let v = s[3] as u32 * a;
                *d = c.map(|c| ((c * v + 32512) / 65025) as u8);
            }
            blur(&mut shade, r * scale / 2.0);
            let (dx, dy) = ((dx * scale).round(), (dy * scale).round());
            let mut out = Pixmap::new(p.width(), p.height()).expect("as large as before");
            let whole = (0, 0, p.width() as i32, p.height() as i32);
            let at = [1.0, 0.0, -dx, 0.0, 1.0, -dy, 0.0, 0.0, 1.0];
            put(&mut out, &shade, &at, whole, 1.0, 0);
            let same = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
            put(&mut out, p, &same, whole, 1.0, 0);
            *p = out;
        }
    }
}

/// Change each colour with nothing shining through it.
fn straight(p: &mut Pixmap, f: impl Fn([f32; 3]) -> [f32; 3]) {
    let mut last = ([0u8; 4], [0u8; 4]);
    for px in p.data_mut().as_chunks_mut::<4>().0 {
        if px[3] == 0 {
            continue;
        }
        if *px == last.0 {
            *px = last.1;
            continue;
        }
        let was = *px;
        let a = px[3] as f32;
        let c = f([px[0], px[1], px[2]].map(|v| v as f32 / a));
        for (d, v) in px.iter_mut().zip(c) {
            *d = (v.clamp(0.0, 1.0) * a).round() as u8;
        }
        last = (was, *px);
    }
}

fn mixed(p: &mut Pixmap, m: [f32; 9]) {
    straight(p, |[r, g, b]| {
        [
            m[0] * r + m[1] * g + m[2] * b,
            m[3] * r + m[4] * g + m[5] * b,
            m[6] * r + m[7] * g + m[8] * b,
        ]
    });
}

/// A Gaussian blur, near enough, with this standard deviation in pixels.
pub fn blur(p: &mut Pixmap, sigma: f32) {
    if sigma < 0.3 {
        return;
    }
    let radius = ((sigma * 3.0f32.sqrt()) / 1.5).round().max(1.0) as usize;
    let (w, h) = (p.width() as usize, p.height() as usize);
    crate::canvas::box_blur(p.data_mut(), w, h, radius);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dot() -> Pixmap {
        let mut p = Pixmap::new(4, 4).unwrap();
        p.fill(tiny_skia::Color::from_rgba8(200, 0, 0, 255));
        p
    }

    fn at(p: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        let c = p.pixel(x, y).unwrap();
        [c.red(), c.green(), c.blue(), c.alpha()]
    }

    #[test]
    fn puts_pixels_where_they_belong() {
        let mut page = Pixmap::new(10, 10).unwrap();
        page.fill(tiny_skia::Color::WHITE);
        let all = (0, 0, 10, 10);
        let moved = [1.0, 0.0, -3.0, 0.0, 1.0, -2.0, 0.0, 0.0, 1.0];
        put(&mut page, &dot(), &moved, all, 0.5, 0);
        assert_eq!(at(&page, 2, 2), [255; 4]);
        // Half of each, rounded one way or the other.
        let half = at(&page, 3, 2);
        assert!(half
            .iter()
            .zip([228u8, 128, 128, 255])
            .all(|(a, b)| a.abs_diff(b) <= 1));
        assert_eq!(at(&page, 7, 2), [255; 4]);
        // Twice as large.
        let twice = [0.5, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 1.0];
        page.fill(tiny_skia::Color::WHITE);
        put(&mut page, &dot(), &twice, all, 1.0, 0);
        assert_eq!(at(&page, 5, 5), [200, 0, 0, 255]);
        assert_eq!(at(&page, 9, 9), [255; 4]);
    }

    #[test]
    fn mixes_and_filters() {
        let mut page = Pixmap::new(4, 4).unwrap();
        page.fill(tiny_skia::Color::from_rgba8(100, 100, 100, 255));
        let same = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let multiply = 1;
        put(&mut page, &dot(), &same, (0, 0, 4, 4), 1.0, multiply);
        let c = at(&page, 1, 1);
        assert!((c[0] as i32 - 78).abs() < 2 && c[1] == 0, "{c:?}");
        let mut p = dot();
        filter(&mut p, &Filter::Invert(1.0), 1.0);
        assert_eq!(at(&p, 0, 0), [55, 255, 255, 255]);
        let mut p = dot();
        filter(&mut p, &Filter::Grayscale(1.0), 1.0);
        let c = at(&p, 0, 0);
        assert!(c[0] == c[1] && c[1] == c[2]);
        let mut p = dot();
        filter(&mut p, &Filter::Opacity(0.5), 1.0);
        assert_eq!(at(&p, 0, 0), [100, 0, 0, 128]);
    }
}
