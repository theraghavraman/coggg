//! The look of CoGgg's own controls (5.3): a dark "midnight" base with a
//! violet-to-pink glow for what is active, lime for what is safe, and
//! round pill shapes. Only the browser's controls use it; pages keep
//! their own colours.

use crate::canvas::{rgb, rgba, Canvas};
use coggg_engine::css::values::Color;
use coggg_engine::display::GradientGeometry;
use coggg_engine::Rect;

/// The toolbar and tab strip, top to bottom.
pub const BAR_TOP: u32 = 0x161129;
pub const BAR_BOTTOM: u32 = 0x0f0b1d;
/// The same in a private window: a deeper plum.
pub const PRIVATE_TOP: u32 = 0x22102e;
pub const PRIVATE_BOTTOM: u32 = 0x170a21;
/// Under the tabs.
pub const STRIP: u32 = 0x0c0917;

/// Fields, pills and buttons that rest on the bar.
pub const SURFACE: u32 = 0x1d1735;
pub const SURFACE_HOVER: u32 = 0x2a2149;
pub const SURFACE_ON: u32 = 0x332862;
pub const EDGE: u32 = 0x342a57;
/// Menus, suggestions and other boxes over the page.
pub const POPUP: u32 = 0x17122b;
pub const POPUP_EDGE: u32 = 0x3a2f62;

pub const INK: u32 = 0xf5f3ff;
pub const INK_SOFT: u32 = 0xb9b0dc;
pub const INK_FAINT: u32 = 0x8a80b2;
pub const INK_OFF: u32 = 0x5a5180;

/// The glow: violet, pink and a touch of orange.
pub const VIOLET: u32 = 0x8b5cf6;
pub const PINK: u32 = 0xec4899;
pub const ORANGE: u32 = 0xfb923c;
/// Where the keyboard is, and what is safe.
pub const LIME: u32 = 0xa3e635;
pub const STAR: u32 = 0xfacc15;
pub const DANGER: u32 = 0xfb7185;

/// Text being typed, its caret and its selection.
pub const FIELD_INK: u32 = 0xffffff;
pub const FIELD_SELECTION: u32 = 0x6d28d9;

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
            (0.6, rgba(PINK, alpha)),
            (1.0, rgba(ORANGE, alpha)),
        ],
        false,
        clip,
    );
}

/// A pill with a glowing edge `width` wide around `fill`.
pub fn glow_ring(canvas: &mut Canvas, r: Rect, radius: f32, width: f32, fill: u32, clip: Rect) {
    glow(canvas, r, radius, clip);
    let inner = Rect::new(
        r.x + width,
        r.y + width,
        r.width - 2.0 * width,
        r.height - 2.0 * width,
    );
    canvas.rounded_rect(inner, (radius - width).max(0.0), rgb(fill), None);
}

/// Fill a bar from `top` to `bottom`.
pub fn bar(canvas: &mut Canvas, r: Rect, top: u32, bottom: u32) {
    canvas.fill_gradient(
        r,
        [0.0; 4],
        GradientGeometry::Linear {
            x0: r.x,
            y0: r.y,
            x1: r.x,
            y1: r.bottom(),
        },
        &[(0.0, rgb(top)), (1.0, rgb(bottom))],
        false,
        r,
    );
}

/// The ring that shows where the keyboard is.
pub fn focus_ring(canvas: &mut Canvas, r: Rect, radius: f32) {
    let outer = Rect::new(r.x - 1.0, r.y - 1.0, r.width + 2.0, r.height + 2.0);
    canvas.rounded_rect(outer, radius + 1.0, rgba(LIME, 0), Some(rgb(LIME)));
    canvas.rounded_rect(r, radius, rgba(LIME, 0), Some(rgb(LIME)));
}
