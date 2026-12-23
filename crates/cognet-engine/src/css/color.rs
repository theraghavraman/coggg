//! CSS colours: hex, names, `rgb()`, `hsl()`, `hwb()`, `lab()`, `lch()`,
//! `oklab()`, `oklch()`, `color()`, `color-mix()` and `light-dark()`
//! (CSS Color 4 and 5). Colours a screen can't show are clipped to sRGB.

use super::values::Color;

/// Parse a colour. The caller replaces `currentcolor`.
pub fn parse(input: &str) -> Option<Color> {
    let s = input.trim().to_ascii_lowercase();
    if s == "transparent" {
        return Some(Color::TRANSPARENT);
    }
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex);
    }
    let Some((name, args)) = s.split_once('(') else {
        return super::values::named_color(&s);
    };
    let args = args.strip_suffix(')')?;
    match name.trim() {
        "color-mix" => mix(args),
        "light-dark" => {
            // Pages are shown light (see `prefers-color-scheme`).
            let [light, _] = split_commas(args)[..] else {
                return None;
            };
            parse(light)
        }
        "color" => {
            let (space, rest) = args.trim().split_once(char::is_whitespace)?;
            let (c, alpha) = channels(rest, [1.0; 3])?;
            let rgb = match space {
                "srgb" => c,
                "srgb-linear" => c.map(encode),
                "display-p3" => p3_to_srgb(c),
                "xyz" | "xyz-d65" => xyz_to_srgb(c),
                "xyz-d50" => xyz_to_srgb(d50_to_d65(c)),
                _ => return None,
            };
            Some(finish(rgb, alpha))
        }
        f => {
            let space = Space::named(f)?;
            let (c, alpha) = channels(args, space.percent_of())?;
            Some(finish(space.to_srgb(space.scale_css(c)), alpha))
        }
    }
}

fn parse_hex(hex: &str) -> Option<Color> {
    let d: Vec<u8> = hex
        .chars()
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect::<Option<_>>()?;
    let two = |i: usize| d[i] * 16 + d[i + 1];
    let (r, g, b, a) = match d.len() {
        3 => (d[0] * 17, d[1] * 17, d[2] * 17, 255),
        4 => (d[0] * 17, d[1] * 17, d[2] * 17, d[3] * 17),
        6 => (two(0), two(2), two(4), 255),
        8 => (two(0), two(2), two(4), two(6)),
        _ => return None,
    };
    Some(Color { r, g, b, a })
}

/// The colour spaces with a function of their own.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Space {
    Rgb,
    RgbLinear,
    Hsl,
    Hwb,
    Lab,
    Lch,
    Oklab,
    Oklch,
    Xyz,
}

impl Space {
    fn named(s: &str) -> Option<Space> {
        Some(match s {
            "rgb" | "rgba" | "srgb" => Space::Rgb,
            "srgb-linear" => Space::RgbLinear,
            "hsl" | "hsla" => Space::Hsl,
            "hwb" => Space::Hwb,
            "lab" => Space::Lab,
            "lch" => Space::Lch,
            "oklab" => Space::Oklab,
            "oklch" => Space::Oklch,
            "xyz" | "xyz-d65" => Space::Xyz,
            _ => return None,
        })
    }

    /// What 100% means for each channel, in the units CSS writes them in.
    fn percent_of(self) -> [f64; 3] {
        match self {
            Space::Rgb => [255.0; 3],
            Space::RgbLinear | Space::Xyz => [1.0; 3],
            Space::Hsl | Space::Hwb => [360.0, 100.0, 100.0],
            Space::Lab => [100.0, 125.0, 125.0],
            Space::Lch => [100.0, 150.0, 360.0],
            Space::Oklab => [1.0, 0.4, 0.4],
            Space::Oklch => [1.0, 0.4, 360.0],
        }
    }

    /// From the numbers written in CSS to the ones used below, within their
    /// limits.
    fn scale_css(self, c: [f64; 3]) -> [f64; 3] {
        match self {
            Space::Rgb => c.map(|v| v / 255.0),
            Space::Hsl | Space::Hwb => {
                let part = |v: f64| v.clamp(0.0, 100.0) / 100.0;
                [c[0], part(c[1]), part(c[2])]
            }
            Space::Lab => [c[0].clamp(0.0, 100.0), c[1], c[2]],
            Space::Lch => [c[0].clamp(0.0, 100.0), c[1].max(0.0), c[2]],
            Space::Oklab => [c[0].clamp(0.0, 1.0), c[1], c[2]],
            Space::Oklch => [c[0].clamp(0.0, 1.0), c[1].max(0.0), c[2]],
            Space::RgbLinear | Space::Xyz => c,
        }
    }

    /// The channel that is an angle.
    fn hue(self) -> Option<usize> {
        match self {
            Space::Hsl | Space::Hwb => Some(0),
            Space::Lch | Space::Oklch => Some(2),
            _ => None,
        }
    }

    fn to_srgb(self, c: [f64; 3]) -> [f64; 3] {
        match self {
            Space::Rgb => c,
            Space::RgbLinear => c.map(encode),
            Space::Hsl => hsl_to_rgb(c),
            Space::Hwb => {
                let [h, w, b] = c;
                if w + b >= 1.0 {
                    return [w / (w + b); 3];
                }
                hsl_to_rgb([h, 1.0, 0.5]).map(|v| v * (1.0 - w - b) + w)
            }
            Space::Lab => lab_to_srgb(c),
            Space::Lch => lab_to_srgb(from_polar(c)),
            Space::Oklab => oklab_to_srgb(c),
            Space::Oklch => oklab_to_srgb(from_polar(c)),
            Space::Xyz => xyz_to_srgb(c),
        }
    }

    fn express_srgb(self, c: [f64; 3]) -> [f64; 3] {
        match self {
            Space::Rgb => c,
            Space::RgbLinear => c.map(decode),
            Space::Hsl => rgb_to_hsl(c),
            Space::Hwb => {
                let [r, g, b] = c;
                [rgb_to_hsl(c)[0], r.min(g).min(b), 1.0 - r.max(g).max(b)]
            }
            Space::Lab => srgb_to_lab(c),
            Space::Lch => to_polar(srgb_to_lab(c)),
            Space::Oklab => srgb_to_oklab(c),
            Space::Oklch => to_polar(srgb_to_oklab(c)),
            Space::Xyz => mul(LINEAR_TO_XYZ, c.map(decode)),
        }
    }
}

/// Three channels and an alpha, separated by commas or by spaces and a
/// slash. `percent` is what 100% stands for in each.
fn channels(args: &str, percent: [f64; 3]) -> Option<([f64; 3], f64)> {
    let parts: Vec<&str> = args
        .split([',', '/', ' ', '\t', '\n'])
        .filter(|p| !p.is_empty())
        .collect();
    if !matches!(parts.len(), 3 | 4) {
        return None;
    }
    let mut c = [0.0; 3];
    for i in 0..3 {
        c[i] = number(parts[i], percent[i])?;
    }
    let alpha = match parts.get(3) {
        Some(a) => number(a, 1.0)?.clamp(0.0, 1.0),
        None => 1.0,
    };
    Some((c, alpha))
}

/// A number, percentage or angle (in degrees); `none` is 0.
fn number(s: &str, percent_of: f64) -> Option<f64> {
    if s == "none" {
        return Some(0.0);
    }
    let v = if let Some(p) = s.strip_suffix('%') {
        p.parse::<f64>().ok()? / 100.0 * percent_of
    } else if let Some(n) = s.strip_suffix("deg") {
        n.parse().ok()?
    } else if let Some(n) = s.strip_suffix("grad") {
        n.parse::<f64>().ok()? * 0.9
    } else if let Some(n) = s.strip_suffix("rad") {
        n.parse::<f64>().ok()?.to_degrees()
    } else if let Some(n) = s.strip_suffix("turn") {
        n.parse::<f64>().ok()? * 360.0
    } else {
        s.parse().ok()?
    };
    v.is_finite().then_some(v)
}

fn finish(rgb: [f64; 3], alpha: f64) -> Color {
    let [r, g, b] = rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    Color {
        r,
        g,
        b,
        a: (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
    }
}

/// Split at commas outside parentheses.
fn split_commas(s: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0i32, 0);
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out
}

/// `color-mix(in SPACE [HUE hue], COLOR [P%], COLOR [P%])`.
fn mix(args: &str) -> Option<Color> {
    let [method, a, b] = split_commas(args)[..] else {
        return None;
    };
    let mut words = method.strip_prefix("in ")?.split_whitespace();
    let space = Space::named(words.next()?)?;
    let hue = words.next().unwrap_or("shorter");
    let part = |s: &str| -> Option<(Color, Option<f64>)> {
        // The percentage may come before or after the colour.
        let pct = |p: &str| p.strip_suffix('%')?.parse::<f64>().ok();
        if let Some((c, p)) = s.rsplit_once(' ') {
            if let Some(p) = pct(p) {
                return Some((parse(c)?, Some(p)));
            }
        }
        if let Some((p, c)) = s.split_once(' ') {
            if let Some(p) = pct(p) {
                return Some((parse(c)?, Some(p)));
            }
        }
        Some((parse(s)?, None))
    };
    let ((ca, pa), (cb, pb)) = (part(a)?, part(b)?);
    let (pa, pb) = match (pa, pb) {
        (None, None) => (50.0, 50.0),
        (Some(p), None) => (p, 100.0 - p),
        (None, Some(p)) => (100.0 - p, p),
        (Some(p), Some(q)) => (p, q),
    };
    if pa < 0.0 || pb < 0.0 || pa + pb <= 0.0 {
        return None;
    }
    // Less than 100% in all makes the result more transparent.
    let strength = ((pa + pb) / 100.0).min(1.0);
    let t = pb / (pa + pb);
    let read = |c: Color| {
        let rgb = [c.r, c.g, c.b].map(|v| v as f64 / 255.0);
        (space.express_srgb(rgb), c.a as f64 / 255.0)
    };
    let ((mut x, xa), (mut y, ya)) = (read(ca), read(cb));
    // A colour without a hue (grey) or without any colour (transparent)
    // takes the other's.
    if let Some(h) = space.hue() {
        let grey = |c: Color| c.r == c.g && c.g == c.b;
        if grey(ca) || ca.a == 0 {
            x[h] = y[h];
        } else if grey(cb) || cb.a == 0 {
            y[h] = x[h];
        }
        let d = (y[h] - x[h]).rem_euclid(360.0);
        y[h] = x[h]
            + match hue {
                "longer" if d < 180.0 && d > 0.0 => d - 360.0,
                "longer" => d,
                "increasing" => d,
                "decreasing" if d > 0.0 => d - 360.0,
                "decreasing" => 0.0,
                _ if d > 180.0 => d - 360.0,
                _ => d,
            };
    }
    let alpha = xa * (1.0 - t) + ya * t;
    if alpha <= 0.0 {
        return Some(Color::TRANSPARENT);
    }
    let mut out = [0.0; 3];
    for i in 0..3 {
        out[i] = if space.hue() == Some(i) {
            x[i] * (1.0 - t) + y[i] * t
        } else {
            (x[i] * xa * (1.0 - t) + y[i] * ya * t) / alpha
        };
    }
    Some(finish(space.to_srgb(out), alpha * strength))
}

fn from_polar([l, c, h]: [f64; 3]) -> [f64; 3] {
    let h = h.to_radians();
    [l, c * h.cos(), c * h.sin()]
}

fn to_polar([l, a, b]: [f64; 3]) -> [f64; 3] {
    [l, a.hypot(b), b.atan2(a).to_degrees().rem_euclid(360.0)]
}

fn hsl_to_rgb([h, s, l]: [f64; 3]) -> [f64; 3] {
    let f = |n: f64| {
        let k = (n + h.rem_euclid(360.0) / 30.0) % 12.0;
        l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    [f(0.0), f(8.0), f(4.0)]
}

fn rgb_to_hsl([r, g, b]: [f64; 3]) -> [f64; 3] {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((max + min) / 2.0, max - min);
    if d == 0.0 {
        return [0.0, 0.0, l];
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [h * 60.0, s, l]
}

/// sRGB's transfer curve, and back.
fn encode(v: f64) -> f64 {
    let a = v.abs();
    if a <= 0.003_130_8 {
        v * 12.92
    } else {
        v.signum() * (1.055 * a.powf(1.0 / 2.4) - 0.055)
    }
}

fn decode(v: f64) -> f64 {
    let a = v.abs();
    if a <= 0.040_45 {
        v / 12.92
    } else {
        v.signum() * ((a + 0.055) / 1.055).powf(2.4)
    }
}

type Matrix = [[f64; 3]; 3];

fn mul(m: Matrix, v: [f64; 3]) -> [f64; 3] {
    m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
}

const LINEAR_TO_XYZ: Matrix = [
    [
        0.412_390_799_265_959_5,
        0.357_584_339_383_878,
        0.180_480_788_401_834_3,
    ],
    [
        0.212_639_005_871_510_36,
        0.715_168_678_767_756,
        0.072_192_315_360_733_71,
    ],
    [
        0.019_330_818_715_591_85,
        0.119_194_779_794_625_99,
        0.950_532_152_249_660_6,
    ],
];
const XYZ_TO_LINEAR: Matrix = [
    [
        3.240_969_941_904_521,
        -1.537_383_177_570_093,
        -0.498_610_760_293,
    ],
    [
        -0.969_243_636_280_87,
        1.875_967_501_507_72,
        0.041_555_057_407_175,
    ],
    [
        0.055_630_079_696_993,
        -0.203_976_958_888_97,
        1.056_971_514_242_878,
    ],
];
const P3_TO_XYZ: Matrix = [
    [
        0.486_570_948_648_216,
        0.265_667_693_169_093,
        0.198_217_285_234_362,
    ],
    [
        0.228_974_564_069_749,
        0.691_738_521_836_506,
        0.079_286_914_093_745,
    ],
    [0.0, 0.045_113_381_858_903, 1.043_944_368_900_976],
];
const D50_TO_D65: Matrix = [
    [
        0.955_473_421_488_075,
        -0.023_098_454_948_764,
        0.063_259_308_661_022,
    ],
    [
        -0.028_369_709_333_863,
        1.009_995_398_081_304,
        0.021_041_441_191_917,
    ],
    [
        0.012_314_014_864_482,
        -0.020_507_649_298_9,
        1.330_365_926_242_124,
    ],
];
const D65_TO_D50: Matrix = [
    [
        1.047_929_792_822_455,
        0.022_946_870_601_87,
        -0.050_192_266_289_205,
    ],
    [
        0.029_627_808_774_005,
        0.990_434_426_753_887,
        -0.017_073_799_063_419,
    ],
    [
        -0.009_243_040_646_204,
        0.015_055_191_490_298,
        0.751_874_281_428_137,
    ],
];

fn xyz_to_srgb(c: [f64; 3]) -> [f64; 3] {
    mul(XYZ_TO_LINEAR, c).map(encode)
}

fn d50_to_d65(c: [f64; 3]) -> [f64; 3] {
    mul(D50_TO_D65, c)
}

fn p3_to_srgb(c: [f64; 3]) -> [f64; 3] {
    xyz_to_srgb(mul(P3_TO_XYZ, c.map(decode)))
}

/// The D50 white point, which `lab()` and `lch()` are relative to.
const WHITE_D50: [f64; 3] = [0.964_295_676_429_567, 1.0, 0.825_104_602_510_46];

fn lab_to_srgb([l, a, b]: [f64; 3]) -> [f64; 3] {
    const K: f64 = 24389.0 / 27.0;
    const E: f64 = 216.0 / 24389.0;
    let fy = (l + 16.0) / 116.0;
    let (fx, fz) = (a / 500.0 + fy, fy - b / 200.0);
    let f = |t: f64| {
        if t.powi(3) > E {
            t.powi(3)
        } else {
            (116.0 * t - 16.0) / K
        }
    };
    let y = if l > K * E { fy.powi(3) } else { l / K };
    xyz_to_srgb(d50_to_d65([f(fx) * WHITE_D50[0], y, f(fz) * WHITE_D50[2]]))
}

fn srgb_to_lab(c: [f64; 3]) -> [f64; 3] {
    const K: f64 = 24389.0 / 27.0;
    const E: f64 = 216.0 / 24389.0;
    let xyz = mul(D65_TO_D50, mul(LINEAR_TO_XYZ, c.map(decode)));
    let f = |i: usize| {
        let v = xyz[i] / WHITE_D50[i];
        if v > E {
            v.cbrt()
        } else {
            (K * v + 16.0) / 116.0
        }
    };
    let (x, y, z) = (f(0), f(1), f(2));
    [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
}

fn oklab_to_srgb([l, a, b]: [f64; 3]) -> [f64; 3] {
    let lms = [
        l + 0.396_337_777_376_175 * a + 0.215_803_757_309_914 * b,
        l - 0.105_561_345_815_659 * a - 0.063_854_172_825_813 * b,
        l - 0.089_484_177_529_812 * a - 1.291_485_548_019_409 * b,
    ]
    .map(|v| v.powi(3));
    mul(
        [
            [4.076_741_662_1, -3.307_711_591_3, 0.230_969_929_2],
            [-1.268_438_004_6, 2.609_757_401_1, -0.341_319_396_5],
            [-0.004_196_086_3, -0.703_418_614_7, 1.707_614_701],
        ],
        lms,
    )
    .map(encode)
}

fn srgb_to_oklab(c: [f64; 3]) -> [f64; 3] {
    let lms = mul(
        [
            [0.412_221_470_8, 0.536_332_536_3, 0.051_445_994_5],
            [0.211_903_498_2, 0.680_699_545_1, 0.107_396_956_6],
            [0.088_302_461_9, 0.281_718_837_6, 0.629_978_700_5],
        ],
        c.map(decode),
    )
    .map(f64::cbrt);
    mul(
        [
            [0.210_454_255_3, 0.793_617_785, -0.004_072_046_8],
            [1.977_998_495_1, -2.428_592_205, 0.450_593_709_9],
            [0.025_904_037_1, 0.782_771_766_2, -0.808_675_766],
        ],
        lms,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(s: &str) -> (u8, u8, u8, u8) {
        let c = parse(s).unwrap_or_else(|| panic!("{s}"));
        (c.r, c.g, c.b, c.a)
    }

    /// Within one step of what Chrome computes.
    fn near(s: &str, want: (u8, u8, u8, u8)) {
        let got = c(s);
        let d = |a: u8, b: u8| a.abs_diff(b) <= 1;
        assert!(
            d(got.0, want.0) && d(got.1, want.1) && d(got.2, want.2) && d(got.3, want.3),
            "{s}: {got:?}, want {want:?}"
        );
    }

    #[test]
    fn rgb_and_hex() {
        assert_eq!(c("#f80"), (255, 136, 0, 255));
        assert_eq!(c("#11223344"), (17, 34, 51, 68));
        assert_eq!(c("rgb(1, 2, 3)"), (1, 2, 3, 255));
        assert_eq!(c("rgba(100% 0% 50% / 50%)"), (255, 0, 128, 128));
        assert_eq!(c("RGB(300 -5 none / .5)"), (255, 0, 0, 128));
        for bad in [
            "rgb(1 2)",
            "#12",
            "#ggg",
            "hsl(a b c)",
            "nocolor",
            "color-mix(red, blue)",
            "lab()",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn hue_functions() {
        assert_eq!(c("hsl(120, 100%, 25%)"), (0, 128, 0, 255));
        assert_eq!(c("hsla(0, 0%, 100%, .4)"), (255, 255, 255, 102));
        assert_eq!(c("hsl(0.5turn 100 50 / 20%)"), (0, 255, 255, 51));
        assert_eq!(c("hsl(-120deg 100% 50%)"), (0, 0, 255, 255));
        assert_eq!(c("hwb(0 50% 0%)"), (255, 128, 128, 255));
        assert_eq!(c("hwb(90 80% 80%)"), (128, 128, 128, 255));
    }

    #[test]
    fn perceptual_functions() {
        near("oklch(0.628 0.2577 29.23)", (255, 0, 0, 255));
        near("oklch(62.3% .214 259.815)", (43, 127, 255, 255)); // Tailwind blue-500
        near("oklab(0.51975 -0.1403 0.10768)", (0, 128, 0, 255));
        near("lab(54.29 80.8 69.89)", (255, 0, 0, 255));
        near("lch(29.57% 131.2 301.36)", (0, 0, 255, 255));
        near("oklch(1 0 0 / 50%)", (255, 255, 255, 128));
        near("color(srgb 1 0.5 0)", (255, 128, 0, 255));
        near("color(display-p3 1 1 1)", (255, 255, 255, 255));
        near("color(xyz 0.9505 1 1.089)", (255, 255, 255, 255));
    }

    #[test]
    fn mixing() {
        near("color-mix(in srgb, red, blue)", (128, 0, 128, 255));
        near("color-mix(in srgb, #006dad 5%, #fff)", (242, 248, 251, 255));
        near("color-mix(in srgb, white 25%, black)", (64, 64, 64, 255));
        near("color-mix(in srgb, 25% white, black)", (64, 64, 64, 255));
        near("color-mix(in srgb, blue 20%, transparent)", (0, 0, 255, 51));
        near("color-mix(in srgb, red 20%, blue 20%)", (128, 0, 128, 102));
        near("color-mix(in oklab, white, black)", (99, 99, 99, 255));
        near("color-mix(in hsl, red, blue)", (255, 0, 255, 255));
        near("color-mix(in hsl longer hue, red, blue)", (0, 255, 0, 255));
        near(
            "color-mix(in srgb, rgb(0 0 0 / 10%) 50%, color-mix(in srgb, red, red))",
            (232, 0, 0, 140),
        );
        near("light-dark(#123, rgb(1 2 3))", (17, 34, 51, 255));
    }

    #[test]
    fn every_space_goes_there_and_back() {
        for space in [
            Space::Rgb,
            Space::RgbLinear,
            Space::Hsl,
            Space::Hwb,
            Space::Lab,
            Space::Lch,
            Space::Oklab,
            Space::Oklch,
            Space::Xyz,
        ] {
            for rgb in [
                [0.1, 0.5, 0.9],
                [1.0, 0.0, 0.0],
                [0.2, 0.2, 0.2],
                [1.0, 1.0, 1.0],
                [0.9, 0.8, 0.1],
            ] {
                let back = space.to_srgb(space.express_srgb(rgb));
                for i in 0..3 {
                    assert!(
                        (back[i] - rgb[i]).abs() < 1e-3,
                        "{space:?} {rgb:?} {back:?}"
                    );
                }
            }
        }
    }
}
