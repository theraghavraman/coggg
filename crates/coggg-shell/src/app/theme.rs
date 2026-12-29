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
