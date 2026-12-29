//! CoGgg's themes (5.3): the colours of its own controls and pages. The
//! one in use is chosen in Settings and kept with them; this module keeps
//! which one that is for the whole process, so that the window's controls
//! and CoGgg's own pages agree.

use std::sync::atomic::{AtomicUsize, Ordering};

/// One theme. Colours are 0xRRGGBB.
#[derive(Debug, PartialEq, Eq)]
pub struct Look {
    pub id: &'static str,
    pub name: &'static str,
    /// What it is like, in a few words, for Settings.
    pub about: &'static str,
    pub dark: bool,
    /// The frame around the page, left to right.
    pub frame: [u32; 2],
    /// The frame in a private window.
    pub private: [u32; 2],
    /// Cards: the address bar, the tab you are on, menus.
    pub card: u32,
    /// Soft fills for buttons, hovered rows and fields.
    pub soft: u32,
    pub soft_hover: u32,
    pub line: u32,
    pub ink: u32,
    pub ink_soft: u32,
    pub ink_faint: u32,
    pub ink_off: u32,
    /// The glow, in three colours; the first is the main accent.
    pub accent: [u32; 3],
    pub selection: u32,
    pub star: u32,
    pub danger: u32,
    /// The background of CoGgg's own pages, corner to corner.
    pub page: [u32; 4],
}

pub const LOOKS: &[Look] = &[
    Look {
        id: "lilac",
        name: "Lilac",
        about: "Soft lilac and blush, violet to pink",
        dark: false,
        frame: [0xf3edff, 0xffeef6],
        private: [0xe3f7ef, 0xe9e4ff],
        card: 0xffffff,
        soft: 0xebe4ff,
        soft_hover: 0xe0d6ff,
        line: 0xe2dbf5,
        ink: 0x1b1533,
        ink_soft: 0x544c74,
        ink_faint: 0x8f88ad,
        ink_off: 0xc3bdd8,
        accent: [0x7c3aed, 0xff3d9a, 0xffb020],
        selection: 0xd9c8ff,
        star: 0xf59e0b,
        danger: 0xe11d48,
        page: [0xf1e9ff, 0xfdf2fa, 0xfff7ee, 0xecfbf3],
    },
    Look {
        id: "peach",
        name: "Peach",
        about: "Warm peach and coral, like a sunset",
        dark: false,
        frame: [0xfff1e6, 0xffe9ef],
        private: [0xe9f2ff, 0xf1e9ff],
        card: 0xffffff,
        soft: 0xffe6d9,
        soft_hover: 0xffd8c6,
        line: 0xf6e1d6,
        ink: 0x2a1a14,
        ink_soft: 0x6b4f45,
        ink_faint: 0xa88d82,
        ink_off: 0xdcc9c0,
        accent: [0xff6b3d, 0xff3d7f, 0xffb020],
        selection: 0xffd2bf,
        star: 0xf59e0b,
        danger: 0xe11d48,
        page: [0xfff0e4, 0xfff6ef, 0xffeef3, 0xfff9ec],
    },
    Look {
        id: "mint",
        name: "Mint",
        about: "Fresh mint and sky, green to teal",
        dark: false,
        frame: [0xe6fbf1, 0xe6f4ff],
        private: [0xf1e9ff, 0xffeef6],
        card: 0xffffff,
        soft: 0xd8f5e8,
        soft_hover: 0xc6efdc,
        line: 0xd3ece1,
        ink: 0x0f2a20,
        ink_soft: 0x3f6155,
        ink_faint: 0x7c9a8f,
        ink_off: 0xbcd3ca,
        accent: [0x059669, 0x0891b2, 0x84cc16],
        selection: 0xbdeed8,
        star: 0xf59e0b,
        danger: 0xe11d48,
        page: [0xe4faef, 0xf0fbff, 0xf4fff6, 0xe8f5ff],
    },
    Look {
        id: "ocean",
        name: "Ocean",
        about: "Cool blues with a touch of violet",
        dark: false,
        frame: [0xe7f0ff, 0xebe8ff],
        private: [0xe3f7ef, 0xfff1e6],
        card: 0xffffff,
        soft: 0xdde8ff,
        soft_hover: 0xcddcff,
        line: 0xd8e1f4,
        ink: 0x101a33,
        ink_soft: 0x46557a,
        ink_faint: 0x8593b3,
        ink_off: 0xc0c9dc,
        accent: [0x2563eb, 0x7c3aed, 0x06b6d4],
        selection: 0xc9dbff,
        star: 0xf59e0b,
        danger: 0xe11d48,
        page: [0xe6efff, 0xf1f0ff, 0xeef9ff, 0xeef3ff],
    },
    Look {
        id: "bubblegum",
        name: "Bubblegum",
        about: "Loud pink, purple and blue",
        dark: false,
        frame: [0xffe3f2, 0xe9efff],
        private: [0xe3f7ef, 0xfff3d6],
        card: 0xffffff,
        soft: 0xffddef,
        soft_hover: 0xffcbe6,
        line: 0xf6d5e7,
        ink: 0x2d0f22,
        ink_soft: 0x6e3d5c,
        ink_faint: 0xab88a0,
        ink_off: 0xe0c4d6,
        accent: [0xff2e93, 0xa855f7, 0x38bdf8],
        selection: 0xffc8e4,
        star: 0xf59e0b,
        danger: 0xe11d48,
        page: [0xffe4f2, 0xf6e9ff, 0xe8f2ff, 0xfff0f8],
    },
    Look {
        id: "mono",
        name: "Mono",
        about: "Plain greys and black, nothing loud",
        dark: false,
        frame: [0xf4f4f5, 0xf1f1f3],
        private: [0xe7e5f2, 0xe9e7f4],
        card: 0xffffff,
        soft: 0xebebee,
        soft_hover: 0xdfdfe4,
        line: 0xe2e2e6,
        ink: 0x18181b,
        ink_soft: 0x52525b,
        ink_faint: 0x8b8b93,
        ink_off: 0xc8c8cf,
        accent: [0x18181b, 0x3f3f46, 0x71717a],
        selection: 0xd4d4d8,
        star: 0xf59e0b,
        danger: 0xdc2626,
        page: [0xf6f6f7, 0xfafafa, 0xf3f3f5, 0xf8f8f9],
    },
    Look {
        id: "midnight",
        name: "Midnight",
        about: "Dark, with a violet-to-pink glow",
        dark: true,
        frame: [0x161129, 0x1e1134],
        private: [0x0d2420, 0x18163a],
        card: 0x241c40,
        soft: 0x2e2553,
        soft_hover: 0x3a2f66,
        line: 0x382d5e,
        ink: 0xf5f3ff,
        ink_soft: 0xc4bce0,
        ink_faint: 0x958cbc,
        ink_off: 0x5d5484,
        accent: [0x8b5cf6, 0xec4899, 0xfb923c],
        selection: 0x5b21b6,
        star: 0xfacc15,
        danger: 0xfb7185,
        page: [0x150f28, 0x1b1030, 0x1d0f2b, 0x101a24],
    },
];

static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// The theme in use.
pub fn current() -> &'static Look {
    &LOOKS[CURRENT.load(Ordering::Relaxed).min(LOOKS.len() - 1)]
}

/// The theme called `id`.
pub fn find(id: &str) -> Option<&'static Look> {
    LOOKS.iter().find(|l| l.id == id)
}

/// Use the theme called `id`; false if there is none.
pub fn set(id: &str) -> bool {
    match LOOKS.iter().position(|l| l.id == id) {
        Some(i) => {
            CURRENT.store(i, Ordering::Relaxed);
            true
        }
        None => false,
    }
}

/// `#rrggbb`.
pub fn hex(c: u32) -> String {
    format!("#{:06x}", c & 0xff_ffff)
}

/// `rgba(r, g, b, a)`.
pub fn rgba(c: u32, a: f32) -> String {
    format!(
        "rgba({}, {}, {}, {a})",
        (c >> 16) & 0xff,
        (c >> 8) & 0xff,
        c & 0xff
    )
}

/// `css` with the theme's colours in place of `@name@`.
pub fn paint_css(css: &str, l: &Look) -> String {
    let [a0, a1, a2] = l.accent;
    let [p0, p1, p2, p3] = l.page;
    let pairs = [
        ("@card@", hex(l.card)),
        ("@soft@", hex(l.soft)),
        ("@soft_hover@", hex(l.soft_hover)),
        ("@line@", hex(l.line)),
        ("@ink@", hex(l.ink)),
        ("@ink_soft@", hex(l.ink_soft)),
        ("@faint@", hex(l.ink_faint)),
        ("@off@", hex(l.ink_off)),
        ("@a0@", hex(a0)),
        ("@a1@", hex(a1)),
        ("@a2@", hex(a2)),
        ("@sel@", hex(l.selection)),
        ("@danger@", hex(l.danger)),
        ("@p0@", hex(p0)),
        ("@p1@", hex(p1)),
        ("@p2@", hex(p2)),
        ("@p3@", hex(p3)),
        ("@glass@", rgba(l.card, 0.72)),
        (
            "@shadow@",
            rgba(if l.dark { 0x000000 } else { 0x3b1d8f }, 0.09),
        ),
        ("@glow@", rgba(a0, 0.14)),
    ];
    let mut out = css.to_string();
    for (k, v) in pairs {
        out = out.replace(k, &v);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_theme_can_be_found_and_used() {
        for l in LOOKS {
            assert_eq!(find(l.id), Some(l));
        }
        assert!(!set("no such theme"));
        // Settings keep only themes that exist.
        let mut s = crate::settings::Settings::default();
        assert_eq!(s.theme, "lilac");
        assert!(s.set("theme", "midnight").is_ok());
        assert_eq!(s.theme, "midnight");
        assert!(s.set("theme", "neon").is_err());
        assert_eq!(s.theme, "midnight");
        let css = paint_css("a { color: @ink@; background: @glass@ }", &LOOKS[0]);
        assert_eq!(
            css,
            "a { color: #1b1533; background: rgba(255, 255, 255, 0.72) }"
        );
    }
}
