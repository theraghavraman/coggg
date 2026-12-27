//! The rows and columns of a grid: what a page writes about them, and how
//! large each becomes (CSS Grid Layout, 11).

/// The least a track takes.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(clippy::enum_variant_names)] // as CSS calls them
pub(super) enum Min {
    Px(f32),
    Auto,
    MinContent,
    MaxContent,
}

/// The most it takes.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(clippy::enum_variant_names)] // as CSS calls them
pub(super) enum Max {
    Px(f32),
    Fr(f32),
    Auto,
    MinContent,
    MaxContent,
    /// `fit-content(limit)`
    Fit(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Track {
    pub min: Min,
    pub max: Max,
}

impl Track {
    pub const AUTO: Track = Track {
        min: Min::Auto,
        max: Max::Auto,
    };

    pub fn px(v: f32) -> Track {
        Track {
            min: Min::Px(v),
            max: Max::Px(v),
        }
    }

    pub fn fr(&self) -> f32 {
        match self.max {
            Max::Fr(f) => f,
            _ => 0.0,
        }
    }

    fn flexes(&self) -> bool {
        matches!(self.max, Max::Fr(_))
    }

    /// Its size, if that doesn't go by anything else.
    pub fn fixed(&self) -> Option<f32> {
        match (self.min, self.max) {
            (Min::Px(a), Max::Px(b)) if b <= a => Some(a),
            _ => None,
        }
    }

    /// The size it has for `auto-fill` to count with.
    pub fn known(&self) -> f32 {
        let least = match self.min {
            Min::Px(p) => p,
            _ => 0.0,
        };
        match self.max {
            Max::Px(p) => p.max(least),
            _ => least,
        }
    }
}

/// What lengths in a grid's templates are of.
#[derive(Clone, Copy, Debug)]
pub(super) struct Units {
    /// The container's size along the axis; percentages of an unknown one
    /// are `auto`.
    pub size: Option<f32>,
    /// The size `auto-fill` fills, or else the least it has to reach.
    pub fill: Option<f32>,
    pub least: f32,
    pub em: f32,
    pub rem: f32,
}

pub(super) fn split_top(s: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut cur = String::new();
    for c in s.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
        if depth == 0 && (c == sep || (sep == ' ' && c.is_whitespace())) {
            if !cur.trim().is_empty() {
                out.push(cur.trim().to_string());
            }
            cur.clear();
        } else {
            cur.push(c);
            // `[a]1fr[b]` needs no spaces.
            if depth == 0 && c == ']' && sep == ' ' {
                out.push(cur.trim().to_string());
                cur.clear();
            }
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// A length; `Some(None)` for a percentage of nothing known.
fn length(t: &str, u: &Units) -> Option<Option<f32>> {
    use crate::css::values::Length;
    Some(match crate::css::values::parse_length(t.trim())? {
        Length::Px(v) => Some(v),
        Length::Em(e) => Some(e * u.em),
        Length::Rem(e) => Some(e * u.rem),
        Length::Percent(p) => u.size.map(|s| p / 100.0 * s),
        Length::Calc(p, n) => u.size.map(|s| (p / 100.0 * s + n).max(0.0)),
        Length::Math(m) => u.size.map(|s| m.resolve(s).max(0.0)),
    })
}

pub(super) fn track(t: &str, u: &Units) -> Option<Track> {
    let t = t.trim().to_ascii_lowercase();
    let single = |t: &str| -> Option<Track> {
        if let Some(fr) = t.strip_suffix("fr") {
            let f: f32 = fr.parse().ok().filter(|f| *f >= 0.0)?;
            return Some(Track {
                min: Min::Auto,
                max: Max::Fr(f),
            });
        }
        Some(match t {
            "auto" => Track::AUTO,
            "min-content" => Track {
                min: Min::MinContent,
                max: Max::MinContent,
            },
            "max-content" => Track {
                min: Min::MaxContent,
                max: Max::MaxContent,
            },
            _ => match length(t, u)? {
                Some(v) => Track::px(v.max(0.0)),
                None => Track::AUTO,
            },
        })
    };
    if let Some(inner) = t.strip_prefix("minmax(").and_then(|r| r.strip_suffix(')')) {
        let parts = split_top(inner, ',');
        let [a, b] = &parts[..] else { return None };
        let (a, b) = (single(a)?, single(b)?);
        if a.flexes() {
            return None;
        }
        return Some(Track {
            min: a.min,
            max: b.max,
        });
    }
    if let Some(inner) = t
        .strip_prefix("fit-content(")
        .and_then(|r| r.strip_suffix(')'))
    {
        return Some(match length(inner, u)? {
            Some(v) => Track {
                min: Min::Auto,
                max: Max::Fit(v.max(0.0)),
            },
            None => Track {
                min: Min::Auto,
                max: Max::MaxContent,
            },
        });
    }
    single(&t)
}

/// How much one item needs of the tracks it lies in.
#[derive(Clone, Copy, Debug)]
pub(super) struct Need {
    pub start: usize,
    pub span: usize,
    /// The least it can be given.
    pub least: f32,
    /// That is only what its content asks for, so tracks of a fixed size
    /// may overrule it.
    pub soft: bool,
    /// What sticks out of the item is cut off, so `auto` tracks can always be
    /// smaller than its content.
    pub cut: bool,
    pub min: f32,
    pub max: f32,
}

/// The space the tracks have together.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Room {
    Px(f32),
    /// As much as they need (a grid's rows when it has no height).
    Open,
    /// As little as they need, to know how narrow the grid can be.
    MinContent,
    /// Room for everything, to know how wide the grid gets.
    MaxContent,
}

struct Sizer<'a> {
    tracks: &'a [Track],
    gap: f32,
    base: Vec<f32>,
    limit: Vec<f32>,
}

/// Which of an item's needs a step is about.
#[derive(Clone, Copy, PartialEq)]
enum Which {
    Least,
    /// Its min-content size, up to what fixed tracks allow.
    Limited,
    Min,
    /// Its max-content size, up to what fixed tracks allow.
    LimitedMax,
    Max,
}

const NEAR: f32 = 0.001;

impl Sizer<'_> {
    /// Share `extra` out among tracks, equally or by their `fr`, up to what
    /// each has room for. What nobody has room for is returned.
    fn share(
        extra: f32,
        to: &[usize],
        weight: &dyn Fn(usize) -> f32,
        out: &mut [f32],
        room: &dyn Fn(usize) -> f32,
    ) -> f32 {
        let mut left = extra;
        let mut open: Vec<usize> = to.to_vec();
        for _ in 0..to.len() + 1 {
            open.retain(|&i| room(i) - out[i] > NEAR);
            let total: f32 = open.iter().map(|&i| weight(i)).sum();
            if left <= NEAR || open.is_empty() || total <= 0.0 {
                break;
            }
            // As much as the first of them to be full allows.
            let step = open
                .iter()
                .map(|&i| (room(i) - out[i]) / weight(i).max(f32::MIN_POSITIVE))
                .fold(left / total, f32::min);
            for &i in &open {
                out[i] += step * weight(i);
            }
            left -= step * total;
        }
        left.max(0.0)
    }

    /// Make the least (or, for `limits`, the most) of the tracks for which
    /// `on` holds large enough for the items.
    fn grow(
        &mut self,
        items: &[Need],
        which: Which,
        limits: bool,
        (flexible, asked): (bool, bool),
        on: &dyn Fn(&Track) -> bool,
    ) {
        let n = self.tracks.len();
        let mut plan = vec![0.0f32; n];
        for it in items {
            let span = it.start..it.start + it.span;
            let to: Vec<usize> = span
                .clone()
                .filter(|&i| on(&self.tracks[i]) && (!flexible || self.tracks[i].flexes()))
                .collect();
            if to.is_empty() {
                continue;
            }
            let now = |i: usize| match limits && self.limit[i].is_finite() {
                true => self.limit[i],
                false => self.base[i],
            };
            let have: f32 = span.clone().map(now).sum::<f32>() + self.gap * (it.span - 1) as f32;
            let mut want = match which {
                Which::Least => it.least,
                Which::Limited if it.cut => it.least,
                Which::Limited | Which::Min => it.min,
                Which::Max | Which::LimitedMax => it.max,
            };
            if which == Which::Least && it.soft
                || which == Which::Limited
                || which == Which::LimitedMax
            {
                // No more than fixed tracks can be.
                let most: Option<f32> = span
                    .clone()
                    .map(|i| match self.tracks[i].max {
                        Max::Px(p) => Some(p),
                        _ => None,
                    })
                    .sum();
                if let Some(m) = most {
                    want = want.min(m + self.gap * (it.span - 1) as f32);
                }
                if which == Which::Limited {
                    want = want.max(it.least.min(it.min));
                }
            }
            if flexible && asked && which != Which::Least {
                // A sum of `fr` below one takes that part of it.
                let part = |i: usize| self.tracks[i].fr();
                let sum: f32 = span.clone().map(part).sum();
                let stiff = |i: &usize| !self.tracks[*i].flexes();
                let fixed: f32 = span.clone().filter(stiff).map(now).sum();
                let least = if which == Which::Limited {
                    it.least
                } else {
                    0.0
                };
                want = least.max(fixed + (want - fixed).max(0.0) * sum.min(1.0));
            }
            let extra = want - have;
            if extra <= 0.0 {
                continue;
            }
            let mut own = vec![0.0f32; n];
            let total: f32 = to.iter().map(|&i| self.tracks[i].fr()).sum();
            let weight = |i: usize| match flexible && total > 0.0 {
                true => self.tracks[i].fr(),
                false => 1.0,
            };
            if limits {
                let cap = |i: usize| match self.tracks[i].max {
                    Max::Fit(f) if which == Which::Max => (f - now(i)).max(0.0),
                    _ => f32::INFINITY,
                };
                Self::share(extra, &to, &weight, &mut own, &cap);
            } else {
                let cap = |i: usize| (self.limit[i] - self.base[i]).max(0.0);
                let left = Self::share(extra, &to, &weight, &mut own, &cap);
                if left > 0.0 {
                    // Beyond the most they should be, those whose most goes
                    // by their content first.
                    let soft = |t: &Track| match which {
                        Which::Max | Which::LimitedMax => {
                            matches!(t.max, Max::Auto | Max::MaxContent | Max::Fit(_))
                        }
                        _ => !matches!(t.max, Max::Px(_)),
                    };
                    let some: Vec<usize> = to
                        .iter()
                        .copied()
                        .filter(|&i| soft(&self.tracks[i]))
                        .collect();
                    let to = if some.is_empty() { &to } else { &some };
                    let before = own.clone();
                    let none = |_: usize| f32::INFINITY;
                    let mut more = vec![0.0; n];
                    Self::share(left, to, &weight, &mut more, &none);
                    for i in 0..n {
                        own[i] = before[i] + more[i];
                    }
                }
            }
            for i in 0..n {
                plan[i] = plan[i].max(own[i]);
            }
        }
        for (i, p) in plan.into_iter().enumerate() {
            if limits {
                if self.limit[i].is_finite() {
                    self.limit[i] += p;
                } else if p > 0.0
                    || items
                        .iter()
                        .any(|it| (it.start..it.start + it.span).contains(&i))
                        && on(&self.tracks[i])
                {
                    self.limit[i] = self.base[i] + p;
                }
            } else {
                self.base[i] += p;
            }
        }
    }

    fn step(&mut self, items: &[Need], room: Room, flexible: bool) {
        let content = |t: &Track| !matches!(t.min, Min::Px(_));
        let asked = matches!(room, Room::MinContent | Room::MaxContent);
        let least = if asked { Which::Limited } else { Which::Least };
        let flexible = (flexible, asked);
        self.grow(items, least, false, flexible, &content);
        let by_content = |t: &Track| matches!(t.min, Min::MinContent | Min::MaxContent);
        self.grow(items, Which::Min, false, flexible, &by_content);
        if room == Room::MaxContent {
            // Tracks that ask for it come before those that merely let it.
            let asks = |it: &Need| {
                let over = &self.tracks[it.start..it.start + it.span];
                over.iter().any(|t| t.min == Min::MaxContent)
            };
            let rest: Vec<Need> = items.iter().filter(|i| !asks(i)).cloned().collect();
            let open = |t: &Track| t.min == Min::Auto && t.max != Max::MinContent;
            self.grow(&rest, Which::LimitedMax, false, flexible, &open);
        }
        let widest = |t: &Track| t.min == Min::MaxContent;
        self.grow(items, Which::Max, false, flexible, &widest);
        for i in 0..self.tracks.len() {
            self.limit[i] = self.limit[i].max(self.base[i]);
        }
        if flexible.0 {
            return;
        }
        let soft = |t: &Track| !matches!(t.max, Max::Px(_) | Max::Fr(_));
        self.grow(items, Which::Min, true, (false, asked), &soft);
        let soft = |t: &Track| matches!(t.max, Max::Auto | Max::MaxContent | Max::Fit(_));
        self.grow(items, Which::Max, true, (false, asked), &soft);
        for i in 0..self.tracks.len() {
            self.limit[i] = self.limit[i].max(self.base[i]);
        }
    }

    /// The size of 1fr when these tracks fill `space`.
    fn one_fr(&self, tracks: std::ops::Range<usize>, space: f32) -> f32 {
        let gaps = self.gap * tracks.len().saturating_sub(1) as f32;
        let mut stiff: Vec<bool> = tracks.clone().map(|i| !self.tracks[i].flexes()).collect();
        for _ in 0..tracks.len() + 1 {
            let mut left = space - gaps;
            let mut sum = 0.0;
            for (k, i) in tracks.clone().enumerate() {
                if stiff[k] {
                    left -= self.base[i];
                } else {
                    sum += self.tracks[i].fr();
                }
            }
            let one = left / sum.max(1.0);
            let mut again = false;
            for (k, i) in tracks.clone().enumerate() {
                if !stiff[k] && one * self.tracks[i].fr() < self.base[i] - NEAR {
                    stiff[k] = true;
                    again = true;
                }
            }
            if !again {
                return if stiff.iter().all(|s| *s) {
                    0.0
                } else {
                    one.max(0.0)
                };
            }
        }
        0.0
    }
}

/// How large each track becomes. `stretch`: what is left over goes to the
/// `auto` ones.
pub(super) fn size(
    tracks: &[Track],
    needs: &[Need],
    gap: f32,
    room: Room,
    stretch: bool,
) -> Vec<f32> {
    let n = tracks.len();
    let base: Vec<f32> = tracks
        .iter()
        .map(|t| match t.min {
            Min::Px(p) => p,
            _ => 0.0,
        })
        .collect();
    let limit: Vec<f32> = tracks
        .iter()
        .zip(&base)
        .map(|(t, b)| match t.max {
            Max::Px(p) => p.max(*b),
            _ => f32::INFINITY,
        })
        .collect();
    let mut s = Sizer {
        tracks,
        gap,
        base,
        limit,
    };
    let flexible = |it: &&Need| {
        tracks[it.start..it.start + it.span]
            .iter()
            .any(Track::flexes)
    };
    let mut plain: Vec<Need> = needs.iter().filter(|i| !flexible(i)).copied().collect();
    let over: Vec<Need> = needs.iter().filter(flexible).copied().collect();
    plain.sort_by_key(|i| i.span);
    for group in plain.chunk_by(|a, b| a.span == b.span) {
        s.step(group, room, false);
    }
    if !over.is_empty() {
        s.step(&over, room, true);
    }
    for (i, t) in tracks.iter().enumerate().take(n) {
        if !s.limit[i].is_finite() {
            s.limit[i] = s.base[i];
        }
        if let Max::Fit(f) = t.max {
            s.limit[i] = s.limit[i].min(f).max(s.base[i]);
        }
    }
    let gaps = gap * n.saturating_sub(1) as f32;
    let used = |s: &Sizer| s.base.iter().sum::<f32>() + gaps;
    match room {
        Room::Px(w) => {
            let free = w - used(&s);
            if free > 0.0 {
                let all: Vec<usize> = (0..n).collect();
                let mut more = vec![0.0; n];
                let limits: Vec<f32> = (0..n).map(|i| s.limit[i] - s.base[i]).collect();
                Sizer::share(free, &all, &|_| 1.0, &mut more, &|i| limits[i]);
                for (base, more) in s.base.iter_mut().zip(&more) {
                    *base += more;
                }
            }
        }
        Room::MaxContent | Room::Open => s.base.clone_from(&s.limit),
        Room::MinContent => {}
    }
    if tracks.iter().any(Track::flexes) {
        let one = match room {
            Room::Px(w) => s.one_fr(0..n, w),
            Room::MinContent => 0.0,
            Room::MaxContent | Room::Open => {
                let own = (0..n)
                    .filter(|&i| tracks[i].flexes())
                    .map(|i| s.base[i] / tracks[i].fr().max(1.0))
                    .fold(0.0, f32::max);
                over.iter()
                    .map(|it| s.one_fr(it.start..it.start + it.span, it.max))
                    .fold(own, f32::max)
            }
        };
        for (i, t) in tracks.iter().enumerate().take(n) {
            if t.flexes() {
                s.base[i] = s.base[i].max(one * t.fr());
            }
        }
    }
    if let (Room::Px(w), true) = (room, stretch) {
        let free = w - used(&s);
        let autos: Vec<usize> = (0..n).filter(|&i| tracks[i].max == Max::Auto).collect();
        if free > 0.0 && !autos.is_empty() {
            for i in &autos {
                s.base[*i] += free / autos.len() as f32;
            }
        }
    }
    s.base
}

#[cfg(test)]
mod tests {
    use super::*;

    const U: Units = Units {
        size: Some(600.0),
        fill: Some(600.0),
        least: 0.0,
        em: 10.0,
        rem: 16.0,
    };

    fn sized(list: &str, needs: &[(usize, usize, f32, f32)], room: Room) -> Vec<f32> {
        let tracks: Vec<Track> = split_top(list, ' ')
            .iter()
            .map(|t| track(t, &U).unwrap())
            .collect();
        let needs: Vec<Need> = needs
            .iter()
            .map(|&(start, span, min, max)| Need {
                start,
                span,
                least: min,
                soft: true,
                cut: false,
                min,
                max,
            })
            .collect();
        size(&tracks, &needs, 0.0, room, true)
    }

    #[test]
    fn sizes() {
        let w = Room::Px(600.0);
        assert_eq!(
            sized("100px 1fr 2fr", &[], w),
            [100.0, 500.0 / 3.0, 1000.0 / 3.0]
        );
        // A long word keeps a flexible column open.
        assert_eq!(sized("1fr 1fr", &[(0, 1, 400.0, 500.0)], w), [400.0, 200.0]);
        assert_eq!(
            sized("minmax(0, 1fr) 1fr", &[(0, 1, 400.0, 500.0)], w),
            [300.0, 300.0]
        );
        assert_eq!(sized("auto 1fr", &[(0, 1, 50.0, 120.0)], w), [120.0, 480.0]);
        // Both want more than there is.
        let two = [(0, 1, 100.0, 500.0), (1, 1, 100.0, 300.0)];
        assert_eq!(sized("auto auto", &two, w), [300.0, 300.0]);
        assert_eq!(sized("auto auto", &two, Room::MaxContent), [500.0, 300.0]);
        assert_eq!(sized("auto auto", &two, Room::MinContent), [100.0, 100.0]);
        assert_eq!(
            sized("fit-content(200px) 1fr", &[(0, 1, 50.0, 400.0)], w),
            [200.0, 400.0]
        );
        // Over two columns: half each.
        assert_eq!(
            sized("min-content min-content", &[(0, 2, 100.0, 200.0)], w),
            [50.0, 50.0]
        );
        assert_eq!(sized("10% 2em", &[], w), [60.0, 20.0]);
        assert!(track("minmax(1fr, 2px)", &U).is_none());
    }
}
