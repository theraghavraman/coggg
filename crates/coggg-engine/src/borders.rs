//! Painting borders: solid ones, dashes and dots, double lines, and the
//! styles that look like something carved or raised.

use crate::css::values::Color;
use crate::display::{Clip, DisplayItem, Paint};
use crate::dom::NodeId;
use crate::layout::Rect;
use crate::style::BorderStyle;

/// The borders of a box; lists go top, right, bottom, left.
pub(crate) struct Borders {
    pub radii: [f32; 4],
    pub widths: [f32; 4],
    pub colors: [Color; 4],
    pub styles: [BorderStyle; 4],
}

/// `c` with its strongest part made as much as `to` says, and the others
/// along with it.
fn stronger(c: Color, to: impl Fn(f32) -> f32) -> Color {
    let v = f32::from(c.r.max(c.g).max(c.b)) / 255.0;
    let by = to(v) / v;
    let part = |x: u8| (f32::from(x) / 255.0 * by * 255.99).clamp(0.0, 255.0) as u8;
    Color {
        r: part(c.r),
        g: part(c.g),
        b: part(c.b),
        a: c.a,
    }
}

/// How far a colour is from a grey, squared.
fn far(c: Color, grey: i32) -> i32 {
    [c.r, c.g, c.b]
        .map(|x| (i32::from(x) - grey).pow(2))
        .iter()
        .sum()
}

/// The darker of the two shades of a border that looks raised or carved;
/// what is almost black stays.
fn darker(c: Color) -> Color {
    if far(c, 0) <= 3 * 0x20 * 0x20 {
        return c;
    }
    stronger(c, |v| (v - 0.33).max(0.0))
}

/// The lighter one; what is almost white stays.
fn lighter(c: Color) -> Color {
    if far(c, 255) <= 3 * 20 * 20 {
        return c;
    }
    if (c.r, c.g, c.b) == (0, 0, 0) {
        return Color {
            a: c.a,
            ..Color::rgb(84, 84, 84)
        };
    }
    stronger(c, |v| (v + 0.33).min(1.0))
}

/// The colour of a side that looks sunk (`inset`) or raised.
fn shade(c: Color, side: usize, sunk: bool) -> Color {
    if (side == 0 || side == 3) == sunk {
        darker(c)
    } else {
        lighter(c)
    }
}

/// How far apart dashes of a length are on a line, so that it ends with a
/// whole one (or, all around a box, so that the last meets the first).
fn gap_for(line: f32, dash: f32, gap: f32, around: bool) -> f32 {
    let room = if around { line } else { line + gap };
    let least = (room / (dash + gap)).floor();
    let gaps = |n: f32| if around { n } else { n - 1.0 };
    let (few, many) = (gaps(least), gaps(least + 1.0));
    if few <= 0.0 && many <= 0.0 {
        return gap;
    }
    let wide = if few > 0.0 {
        (line - least * dash) / few
    } else {
        f32::INFINITY
    };
    let narrow = (line - (least + 1.0) * dash) / many;
    if narrow <= 0.0 || (wide - gap).abs() < (narrow - gap).abs() {
        wide
    } else {
        narrow
    }
}

/// Lengths of the dashes and of the gaps between them, as other browsers
/// have them.
fn pattern(style: BorderStyle, w: f32) -> (f32, f32) {
    match style {
        BorderStyle::Dotted => (w, w),
        _ if w >= 3.0 => (w * 2.0, w),
        _ => (w * 3.0, w * 2.0),
    }
}

/// Most dashes or dots one border has.
const MOST: usize = 4000;

/// The part of a border that belongs to one side: where two sides meet, the
/// corner is split along the diagonal, which is what makes a box without a
/// size and with one coloured side a triangle. `reach` extends the part
/// inwards, up to where its two diagonals meet, for a rounded border to be
/// cut with.
fn side_shape(bb: Rect, widths: [f32; 4], side: usize, reach: bool) -> Vec<(f32, f32)> {
    // Seen from the side: its width, the widths of the sides at its start
    // and end, its length and the room behind it.
    let [t, r, b, l] = widths;
    let (w, start, end, length, room) = match side {
        0 => (t, l, r, bb.width, bb.height),
        1 => (r, t, b, bb.height, bb.width),
        2 => (b, l, r, bb.width, bb.height),
        _ => (l, t, b, bb.height, bb.width),
    };
    let mut depth = w;
    if reach {
        // The other half is the opposite side's.
        depth = room * w / (w + widths[(side + 2) % 4]);
        if start + end > 0.0 {
            depth = depth.min(length * w / (start + end));
        }
    }
    let (s, e) = (start / w * depth, end / w * depth);
    let points = [(0.0, 0.0), (length, 0.0), (length - e, depth), (s, depth)];
    points
        .into_iter()
        .map(|(along, inwards)| match side {
            0 => (bb.x + along, bb.y + inwards),
            1 => (bb.right() - inwards, bb.y + along),
            2 => (bb.x + along, bb.bottom() - inwards),
            _ => (bb.x + inwards, bb.y + along),
        })
        .collect()
}

/// Points along the middle of a rounded border, from the top left corner's
/// end around to there again.
fn way_around(bb: Rect, radii: [f32; 4], w: f32) -> Vec<(f32, f32)> {
    let (h, r) = (w / 2.0, radii.map(|r| (r - w / 2.0).max(0.0)));
    let (x0, y0, x1, y1) = (bb.x + h, bb.y + h, bb.right() - h, bb.bottom() - h);
    // The middle of each corner's circle, and the angle it begins with.
    let corners = [
        (x1 - r[1], y0 + r[1], r[1], -90.0f32),
        (x1 - r[2], y1 - r[2], r[2], 0.0),
        (x0 + r[3], y1 - r[3], r[3], 90.0),
        (x0 + r[0], y0 + r[0], r[0], 180.0),
    ];
    let mut out = vec![(x0 + r[0], y0)];
    for (cx, cy, r, from) in corners {
        let steps = (r.sqrt() * 3.0).ceil().clamp(1.0, 40.0) as i32;
        for i in 0..=steps {
            let a = (from + 90.0 * i as f32 / steps as f32).to_radians();
            out.push((cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    out
}

/// The pieces of a line from one distance to another.
fn cut(line: &[(f32, f32)], from: f32, to: f32) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = Vec::new();
    let mut at = 0.0;
    for p in line.windows(2) {
        let (dx, dy) = (p[1].0 - p[0].0, p[1].1 - p[0].1);
        let len = dx.hypot(dy);
        if len > 0.0 && at + len >= from && at <= to {
            let point = |d: f32| {
                let t = ((d - at) / len).clamp(0.0, 1.0);
                (p[0].0 + dx * t, p[0].1 + dy * t)
            };
            if out.is_empty() {
                out.push(point(from));
            }
            out.push(point(to));
        }
        at += len;
    }
    out
}

/// The outline of a line `w` wide.
fn band(line: &[(f32, f32)], w: f32) -> Vec<(f32, f32)> {
    let side = |i: usize, by: f32| {
        let (a, b) = (line[i.saturating_sub(1)], line[(i + 1).min(line.len() - 1)]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = dx.hypot(dy).max(1e-6);
        (line[i].0 - dy / len * by, line[i].1 + dx / len * by)
    };
    let there = (0..line.len()).map(|i| side(i, w / 2.0));
    let back = (0..line.len()).rev().map(|i| side(i, -w / 2.0));
    there.chain(back).collect()
}

struct Painting<'a> {
    node: NodeId,
    clip: Option<Clip>,
    out: &'a mut Vec<DisplayItem>,
}

impl Painting<'_> {
    fn push(&mut self, paint: Paint) {
        self.out.push(DisplayItem {
            node: Some(self.node),
            paint,
            clip: self.clip,
        });
    }

    fn rect(&mut self, rect: Rect, color: Color) {
        if rect.width > 0.0 && rect.height > 0.0 && !color.is_transparent() {
            self.push(Paint::Rect { rect, color });
        }
    }

    /// Solid borders, each side with its colour.
    fn solid(&mut self, bb: Rect, radii: [f32; 4], widths: [f32; 4], colors: [Color; 4]) {
        let there: Vec<usize> = (0..4).filter(|&i| widths[i] > 0.0).collect();
        let Some(&first) = there.first() else { return };
        let one_color = there.iter().all(|&i| colors[i] == colors[first]);
        if one_color && colors[first].is_transparent() {
            return;
        }
        if radii.iter().any(|r| *r > 0.0) {
            for &i in if one_color { &there[..1] } else { &there[..] } {
                if colors[i].is_transparent() {
                    continue;
                }
                self.push(Paint::RoundedBorder {
                    rect: bb,
                    radii,
                    widths,
                    color: colors[i],
                    part: if one_color {
                        Vec::new()
                    } else {
                        side_shape(bb, widths, i, true)
                    },
                });
            }
            return;
        }
        let [t, r, b, l] = widths;
        for i in there {
            let color = colors[i];
            if color.is_transparent() {
                continue;
            }
            // One colour: the top and bottom take the corners.
            let between = (bb.height - t - b).max(0.0);
            let rect = match i {
                0 => Rect::new(bb.x, bb.y, bb.width, t),
                1 => Rect::new(bb.right() - r, bb.y + t, r, between),
                2 => Rect::new(bb.x, bb.bottom() - b, bb.width, b),
                _ => Rect::new(bb.x, bb.y + t, l, between),
            };
            let alone = widths[(i + 1) % 4] == 0.0 && widths[(i + 3) % 4] == 0.0;
            if one_color || alone {
                self.rect(rect, color);
            } else {
                self.push(Paint::Polygon {
                    points: side_shape(bb, widths, i, false),
                    color,
                });
            }
        }
    }

    /// Dashes or dots along one straight side.
    fn dashes(&mut self, side: Rect, down: bool, style: BorderStyle, color: Color) {
        let (length, w) = if down {
            (side.height, side.width)
        } else {
            (side.width, side.height)
        };
        if length <= 0.0 || w <= 0.0 || color.is_transparent() {
            return;
        }
        let (dash, gap) = pattern(style, w);
        let step = dash + gap_for(length, dash, gap, false);
        let round = style == BorderStyle::Dotted && w >= 3.0;
        let mut at = 0.0;
        for _ in 0..MOST {
            // The last one ends where the side does.
            let rest = length - at;
            if rest <= 0.01 || (round && rest < w * 0.9) {
                break;
            }
            let d = dash.min(rest);
            let rect = if down {
                Rect::new(side.x, side.y + at, w, d)
            } else {
                Rect::new(side.x + at, side.y, d, w)
            };
            if round {
                self.push(Paint::RoundedRect {
                    rect,
                    radii: [w / 2.0; 4],
                    color,
                });
            } else {
                self.rect(rect, color);
            }
            at += step;
        }
    }

    /// The same around a box with rounded corners.
    fn dashes_around(
        &mut self,
        bb: Rect,
        radii: [f32; 4],
        w: f32,
        style: BorderStyle,
        color: Color,
    ) {
        let line = way_around(bb, radii, w);
        let far = |p: &[(f32, f32)]| (p[1].0 - p[0].0).hypot(p[1].1 - p[0].1);
        let length: f32 = line.windows(2).map(far).sum();
        let (dash, gap) = pattern(style, w);
        let step = dash + gap_for(length, dash, gap, true);
        let many = ((length / step).round() as usize).min(MOST);
        for i in 0..many {
            let at = i as f32 * step;
            if style == BorderStyle::Dotted {
                let Some(p) = cut(&line, at + w / 2.0, at + w / 2.0).first().copied() else {
                    continue;
                };
                self.push(Paint::RoundedRect {
                    rect: Rect::new(p.0 - w / 2.0, p.1 - w / 2.0, w, w),
                    radii: [w / 2.0; 4],
                    color,
                });
            } else {
                let points = band(&cut(&line, at, at + dash), w);
                self.push(Paint::Polygon { points, color });
            }
        }
    }
}

/// `bb` and its corners without `by` of the border's width on each side.
pub(crate) fn shrunk(bb: Rect, radii: [f32; 4], by: [f32; 4]) -> (Rect, [f32; 4]) {
    let [t, r, b, l] = by;
    let rect = Rect::new(
        bb.x + l,
        bb.y + t,
        (bb.width - l - r).max(0.0),
        (bb.height - t - b).max(0.0),
    );
    let less = [t.max(l), t.max(r), b.max(r), b.max(l)];
    let radii = std::array::from_fn(|i| (radii[i] - less[i]).max(0.0));
    (rect, radii)
}

/// Paint the borders of a box.
pub(crate) fn paint(
    node: NodeId,
    bb: Rect,
    b: &Borders,
    clip: Option<Clip>,
    out: &mut Vec<DisplayItem>,
) {
    use BorderStyle::*;
    let mut p = Painting { node, clip, out };
    let there: Vec<usize> = (0..4).filter(|&i| b.widths[i] > 0.0).collect();
    let Some(&first) = there.first() else { return };
    // Lines too thin for two of them or for two shades are plain.
    let style = |i: usize| match b.styles[i] {
        Double if b.widths[i] < 3.0 => Solid,
        Groove if b.widths[i] < 2.0 => Inset,
        Ridge if b.widths[i] < 2.0 => Outset,
        s => s,
    };
    // Each side by itself, as if it were all there is.
    let only = |i: usize, w: f32| {
        let mut all = [0.0; 4];
        all[i] = w;
        all
    };
    let color = |i: usize| match style(i) {
        Inset => shade(b.colors[i], i, true),
        Outset => shade(b.colors[i], i, false),
        _ => b.colors[i],
    };
    let plain = |i: &usize| matches!(style(*i), Solid | Inset | Outset);
    if there.iter().all(plain) {
        return p.solid(bb, b.radii, b.widths, std::array::from_fn(color));
    }
    let alike = there.iter().all(|&i| style(i) == style(first));
    if alike && matches!(style(first), Double | Groove | Ridge) {
        // Two borders, one in the other.
        let s = style(first);
        let share = if s == Double { 3.0 } else { 2.0 };
        let outer = b.widths.map(|w| (w / share).round().max(1.0).min(w));
        let inner: [f32; 4] = if s == Double {
            outer.map(|w| w)
        } else {
            std::array::from_fn(|i| b.widths[i] - outer[i])
        };
        let to_inner = std::array::from_fn(|i| (b.widths[i] - inner[i]).max(0.0));
        let tone = |sunk: bool| -> [Color; 4] {
            std::array::from_fn(|i| match s {
                Double => b.colors[i],
                _ => shade(b.colors[i], i, sunk),
            })
        };
        p.solid(bb, b.radii, outer, tone(s == Groove));
        let (rect, radii) = shrunk(bb, b.radii, to_inner);
        return p.solid(rect, radii, inner, tone(s != Groove));
    }
    let rounded = b.radii.iter().any(|r| *r > 0.0);
    let one = there.len() == 4
        && alike
        && (there.iter()).all(|&i| b.colors[i] == b.colors[0] && b.widths[i] == b.widths[0]);
    if rounded && one && !b.colors[0].is_transparent() {
        return p.dashes_around(bb, b.radii, b.widths[0], style(0), b.colors[0]);
    }
    for i in there {
        let w = b.widths[i];
        let side = match i {
            0 => Rect::new(bb.x, bb.y, bb.width, w),
            1 => Rect::new(bb.right() - w, bb.y, w, bb.height),
            2 => Rect::new(bb.x, bb.bottom() - w, bb.width, w),
            _ => Rect::new(bb.x, bb.y, w, bb.height),
        };
        match style(i) {
            Dashed | Dotted => p.dashes(side, i % 2 == 1, style(i), b.colors[i]),
            Double => {
                let third = (w / 3.0).round();
                p.solid(bb, [0.0; 4], only(i, third), b.colors);
                let (rect, _) = shrunk(bb, b.radii, only(i, w - third));
                p.solid(rect, [0.0; 4], only(i, third), b.colors);
            }
            _ => {
                let mut colors = [Color::TRANSPARENT; 4];
                colors[i] = color(i);
                p.solid(bb, b.radii, b.widths, colors);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paints(style: BorderStyle, w: f32, radius: f32) -> Vec<Paint> {
        let mut out = Vec::new();
        let b = Borders {
            radii: [radius; 4],
            widths: [w; 4],
            colors: [Color::rgb(0xee, 0xee, 0xee); 4],
            styles: [style; 4],
        };
        let bb = Rect::new(10.0, 10.0, 100.0, 50.0);
        paint(NodeId(1), bb, &b, None, &mut out);
        out.into_iter().map(|i| i.paint).collect()
    }

    #[test]
    fn a_side_of_a_rounded_border_keeps_to_its_half() {
        let bb = Rect::new(0.0, 0.0, 200.0, 30.0);
        let bottom = side_shape(bb, [1.0; 4], 2, true);
        assert!(bottom.iter().all(|p| p.1 >= 15.0), "{bottom:?}");
        let left = side_shape(bb, [1.0; 4], 3, true);
        assert!(left.iter().all(|p| p.0 <= 15.0), "{left:?}");
    }

    #[test]
    fn dashes_fit_their_side() {
        let all = paints(BorderStyle::Dashed, 4.0, 0.0);
        let top: Vec<Rect> = (all.iter())
            .filter_map(|p| match p {
                Paint::Rect { rect, .. } if rect.y == 10.0 && rect.height == 4.0 => Some(*rect),
                _ => None,
            })
            .collect();
        assert_eq!(top.first().map(|r| r.x), Some(10.0));
        assert!(
            (top.last().unwrap().right() - 110.0).abs() < 0.01,
            "{top:?}"
        );
        assert_eq!(top.len(), 9);
        assert!(top.iter().all(|r| (r.width - 8.0).abs() < 0.01));
    }

    #[test]
    fn dots_go_around_corners() {
        let all = paints(BorderStyle::Dotted, 4.0, 20.0);
        assert!((25..45).contains(&all.len()), "{}", all.len());
        for p in all {
            let Paint::RoundedRect { rect, .. } = p else {
                panic!("a dot")
            };
            assert!(
                rect.x >= 9.9 && rect.right() <= 110.1 && rect.y >= 9.9 && rect.bottom() <= 60.1
            );
        }
    }

    #[test]
    fn carved_and_raised() {
        let shades = |s| -> Vec<Color> {
            let of = |p: &Paint| match p {
                Paint::Polygon { color, .. } => *color,
                p => panic!("{p:?}"),
            };
            paints(s, 2.0, 0.0).iter().map(of).collect()
        };
        let (dark, light) = (Color::rgb(154, 154, 154), Color::rgb(0xee, 0xee, 0xee));
        assert_eq!(shades(BorderStyle::Inset), [dark, light, light, dark]);
        assert_eq!(shades(BorderStyle::Outset), [light, dark, dark, light]);
        assert_eq!(shades(BorderStyle::Groove).len(), 8);
        assert_eq!(darker(Color::BLACK), Color::BLACK);
        assert_eq!(lighter(Color::BLACK), Color::rgb(84, 84, 84));
        let c = Color::rgb(204, 102, 0);
        assert_eq!(darker(c), Color::rgb(120, 60, 0));
        assert_eq!(lighter(c), Color::rgb(255, 127, 0));
    }
}
