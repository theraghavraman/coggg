//! The look of CoGgg's own controls (5.3): light and airy, a lilac-to-blush
//! frame, white cards that float, round pills, a violet-pink-sunny glow on
//! what is active, and a letter badge in its own colour for every site.
//! Only the browser's controls use it; pages keep their own colours.

use crate::canvas::{rgb, rgba, Canvas};
use coggg_engine::css::values::Color;
use coggg_engine::display::GradientGeometry;
use coggg_engine::{FontSet, FontSpec, Rect, TextMeasurer};

/// The frame around the page (toolbar and tab strip), left to right.
pub const FRAME_LEFT: u32 = 0xf3edff;
pub const FRAME_RIGHT: u32 = 0xffeef6;
/// The same in a private window: a cooler mint-to-lilac, so it can't be
/// mistaken for a normal one.
pub const PRIVATE_LEFT: u32 = 0xe3f7ef;
pub const PRIVATE_RIGHT: u32 = 0xe9e4ff;

/// Cards (the address bar, the tab you are on, menus).
pub const CARD: u32 = 0xffffff;
/// Soft fills for buttons, hovered rows and fields at rest.
pub const SOFT: u32 = 0xebe4ff;
pub const SOFT_HOVER: u32 = 0xe0d6ff;
pub const LINE: u32 = 0xe2dbf5;

pub const INK: u32 = 0x1b1533;
pub const INK_SOFT: u32 = 0x544c74;
pub const INK_FAINT: u32 = 0x8f88ad;
pub const INK_OFF: u32 = 0xc3bdd8;

pub const VIOLET: u32 = 0x7c3aed;
pub const PINK: u32 = 0xff3d9a;
pub const SUNNY: u32 = 0xffb020;
/// "Secure": acid lime with dark ink.
pub const LIME: u32 = 0xc8f560;
pub const LIME_INK: u32 = 0x2b4a00;
pub const WARN: u32 = 0xffe08a;
pub const WARN_INK: u32 = 0x6b4200;
pub const STAR: u32 = 0xf59e0b;
pub const DANGER: u32 = 0xe11d48;

/// Text being typed, its caret and its selection.
pub const FIELD_INK: u32 = INK;
pub const FIELD_SELECTION: u32 = 0xd9c8ff;

/// The colours of the letter badges.
const BADGES: [u32; 8] = [
    0x7c3aed, 0xff3d9a, 0xf97316, 0x10b981, 0x0ea5e9, 0xeab308, 0xef4444, 0x6366f1,
];

pub fn c(hex: u32) -> Color {
    rgb(hex)
}

/// Fill `r`, rounded by `radius`, with the glow from left to right.
pub fn glow(canvas: &mut Canvas, r: Rect, radius: f32, clip: Rect) {
    glow_with(canvas, r, radius, 255, clip);
}

/// The glow at `alpha` of 255.
pub fn glow_with(canvas: &mut Canvas, r: Rect, radius: f32, alpha: u8, clip: Rect) {
    canvas.fill_gradient(
        r,
        [radius; 4],
        GradientGeometry::Linear {
            x0: r.x,
            y0: r.y,
            x1: r.right(),
            y1: r.bottom(),
        },
        &[
            (0.0, rgba(VIOLET, alpha)),
            (0.55, rgba(PINK, alpha)),
            (1.0, rgba(SUNNY, alpha)),
        ],
        false,
        clip,
    );
}

/// The frame's soft gradient across `r`.
pub fn frame(canvas: &mut Canvas, r: Rect, private: bool) {
    let (a, b) = if private {
        (PRIVATE_LEFT, PRIVATE_RIGHT)
    } else {
        (FRAME_LEFT, FRAME_RIGHT)
    };
    canvas.fill_gradient(
        r,
        [0.0; 4],
        GradientGeometry::Linear {
            x0: r.x,
            y0: r.y,
            x1: r.right(),
            y1: r.y,
        },
        &[(0.0, rgb(a)), (1.0, rgb(b))],
        false,
        r,
    );
}

/// A white card that floats a little above what is behind it.
pub fn card(canvas: &mut Canvas, r: Rect, radius: f32, clip: Rect) {
    lift(canvas, r, radius, 10.0, 34, clip);
    canvas.rounded_rect(r, radius, rgb(CARD), Some(rgb(LINE)));
}

/// A soft shadow under `r`.
pub fn lift(canvas: &mut Canvas, r: Rect, radius: f32, blur: f32, alpha: u8, clip: Rect) {
    canvas.draw_shadow(
        Rect::new(r.x, r.y + blur / 4.0, r.width, r.height),
        [radius; 4],
        blur,
        rgba(0x3b1d8f, alpha),
        false,
        r,
        [radius; 4],
        clip,
    );
}

/// The ring that shows where the keyboard is.
pub fn focus_ring(canvas: &mut Canvas, r: Rect, radius: f32) {
    let outer = Rect::new(r.x - 2.0, r.y - 2.0, r.width + 4.0, r.height + 4.0);
    canvas.rounded_rect(outer, radius + 2.0, rgba(VIOLET, 0), Some(rgb(VIOLET)));
    let mid = Rect::new(r.x - 1.0, r.y - 1.0, r.width + 2.0, r.height + 2.0);
    canvas.rounded_rect(mid, radius + 1.0, rgba(VIOLET, 0), Some(rgb(VIOLET)));
}

/// The colour that belongs to a site or title: the same one every time.
pub fn badge_color(seed: &str) -> u32 {
    let h = seed
        .bytes()
        .fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    BADGES[(h % BADGES.len() as u32) as usize]
}

/// The first letter or digit of `seed`, upper case.
pub fn badge_letter(seed: &str) -> String {
    seed.chars()
        .find(|c| c.is_alphanumeric())
        .map_or("•".to_string(), |c| c.to_uppercase().collect())
}

/// A round badge with the first letter of `name`, coloured by `seed`.
pub fn badge(canvas: &mut Canvas, fonts: &FontSet, r: Rect, name: &str, seed: &str, clip: Rect) {
    canvas.rounded_rect(r, r.width / 2.0, rgb(badge_color(seed)), None);
    let f = FontSpec {
        size: (r.height * 0.58).round(),
        bold: true,
        ..FontSpec::PLAIN
    };
    let t = badge_letter(name);
    let w = fonts.width(&t, &f);
    canvas.draw_text(
        fonts,
        &t,
        r.x + (r.width - w) / 2.0,
        r.y + r.height * 0.5 + f.size * 0.36,
        f,
        rgb(0xffffff),
        clip,
    );
}

/// A small rounded chip of text with `bg` behind `fg`, its right edge at
/// `right`; returns its rectangle.
#[allow(clippy::too_many_arguments)]
pub fn chip(
    canvas: &mut Canvas,
    fonts: &FontSet,
    text: &str,
    right: f32,
    mid_y: f32,
    bg: u32,
    fg: u32,
    clip: Rect,
) -> Rect {
    let f = FontSpec {
        size: 11.5,
        bold: true,
        ..FontSpec::PLAIN
    };
    let w = fonts.width(text, &f) + 16.0;
    let r = Rect::new(right - w, mid_y - 10.0, w, 20.0);
    canvas.rounded_rect(r, 10.0, rgb(bg), None);
    canvas.draw_text(fonts, text, r.x + 8.0, r.y + 14.0, f, rgb(fg), clip);
    r
}

/// The icons of the controls, drawn as lines on a 24 by 24 grid (5.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Back,
    Forward,
    Reload,
    Stop,
    Plus,
    Star,
    StarFilled,
    Menu,
    Inspect,
    Close,
    Up,
    Down,
}

/// Draw `icon` `size` wide, centred in `r`.
pub fn icon(canvas: &mut Canvas, icon: Icon, r: Rect, size: f32, color: Color, clip: Rect) {
    let k = size / 24.0;
    let (ox, oy) = (r.x + (r.width - size) / 2.0, r.y + (r.height - size) / 2.0);
    let p = |x: f32, y: f32| (ox + x * k, oy + y * k);
    let w = (2.0 * k).max(1.4);
    let line = |canvas: &mut Canvas, pts: &[(f32, f32)]| {
        let pts: Vec<(f32, f32)> = pts.iter().map(|&(x, y)| p(x, y)).collect();
        canvas.stroke_polyline(&pts, w, color, clip);
    };
    match icon {
        Icon::Back => {
            line(canvas, &[(19.0, 12.0), (5.0, 12.0)]);
            line(canvas, &[(11.0, 18.0), (5.0, 12.0), (11.0, 6.0)]);
        }
        Icon::Forward => {
            line(canvas, &[(5.0, 12.0), (19.0, 12.0)]);
            line(canvas, &[(13.0, 6.0), (19.0, 12.0), (13.0, 18.0)]);
        }
        Icon::Reload => {
            // Most of a circle, clockwise, with an arrowhead at its end.
            let (from, to, rad) = (20.0f32, 318.0f32, 7.5);
            let at = |deg: f32| {
                let a = deg.to_radians();
                (12.0 + rad * a.cos(), 12.0 + rad * a.sin())
            };
            let pts: Vec<(f32, f32)> = (0..=28)
                .map(|i| at(from + (to - from) * i as f32 / 28.0))
                .collect();
            line(canvas, &pts);
            let end = at(to);
            let t = to.to_radians();
            let dir = (-t.sin(), t.cos());
            let head = |s: f32| {
                let (c, n) = (40f32.to_radians().cos(), 40f32.to_radians().sin() * s);
                let d = (dir.0 * c - dir.1 * n, dir.0 * n + dir.1 * c);
                (end.0 - 5.0 * d.0, end.1 - 5.0 * d.1)
            };
            line(canvas, &[head(1.0), end, head(-1.0)]);
        }
        Icon::Stop | Icon::Close => {
            let (a, b) = if icon == Icon::Close {
                (7.0, 17.0)
            } else {
                (6.0, 18.0)
            };
            line(canvas, &[(a, a), (b, b)]);
            line(canvas, &[(b, a), (a, b)]);
        }
        Icon::Plus => {
            line(canvas, &[(12.0, 5.0), (12.0, 19.0)]);
            line(canvas, &[(5.0, 12.0), (19.0, 12.0)]);
        }
        Icon::Star | Icon::StarFilled => {
            let pts: Vec<(f32, f32)> = (0..=10)
                .map(|i| {
                    let a = (-90.0 + 36.0 * i as f32).to_radians();
                    let rad = if i % 2 == 0 { 9.5 } else { 4.2 };
                    (12.0 + rad * a.cos(), 12.8 + rad * a.sin())
                })
                .collect();
            if icon == Icon::StarFilled {
                let shape: Vec<(f32, f32)> = pts.iter().map(|&(x, y)| p(x, y)).collect();
                canvas.fill_polygon(&shape, color, clip);
            }
            line(canvas, &pts);
        }
        Icon::Menu => {
            for y in [7.0, 12.0, 17.0] {
                line(canvas, &[(5.0, y), (19.0, y)]);
            }
        }
        Icon::Inspect => {
            // The corners of a box, and a pointer at the fourth.
            line(canvas, &[(4.0, 9.0), (4.0, 4.0), (9.0, 4.0)]);
            line(canvas, &[(15.0, 4.0), (20.0, 4.0), (20.0, 9.0)]);
            line(canvas, &[(4.0, 15.0), (4.0, 20.0), (9.0, 20.0)]);
            let arrow = [(11.5, 11.5), (21.5, 15.2), (17.0, 17.0), (15.2, 21.5)];
            let shape: Vec<(f32, f32)> = arrow.iter().map(|&(x, y)| p(x, y)).collect();
            canvas.fill_polygon(&shape, color, clip);
            line(canvas, &[arrow[0], arrow[1], arrow[2], arrow[3], arrow[0]]);
        }
        Icon::Up => line(canvas, &[(6.0, 15.0), (12.0, 9.0), (18.0, 15.0)]),
        Icon::Down => line(canvas, &[(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)]),
    }
}

/// A small label under a control, saying what it does.
pub fn tooltip(canvas: &mut Canvas, fonts: &FontSet, text: &str, under: Rect, window: Rect) {
    let f = FontSpec {
        size: 12.0,
        bold: true,
        ..FontSpec::PLAIN
    };
    // "What it does  keys": the keys quieter.
    let (what, keys) = text.split_once("  ").unwrap_or((text, ""));
    let gap = if keys.is_empty() { 0.0 } else { 8.0 };
    let w = fonts.width(what, &f) + gap + fonts.width(keys, &f) + 20.0;
    let x = (under.x + under.width / 2.0 - w / 2.0)
        .min(window.right() - w - 6.0)
        .max(window.x + 6.0);
    let r = Rect::new(x, under.bottom() + 8.0, w, 24.0);
    lift(canvas, r, 12.0, 10.0, 50, window);
    canvas.rounded_rect(r, 12.0, rgb(INK), None);
    canvas.draw_text(
        fonts,
        what,
        r.x + 10.0,
        r.y + 16.5,
        f,
        rgb(0xffffff),
        window,
    );
    let kx = r.x + 10.0 + fonts.width(what, &f) + gap;
    canvas.draw_text(fonts, keys, kx, r.y + 16.5, f, rgb(0xb9b0dc), window);
}
