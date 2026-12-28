//! Styles that change with time: CSS animations, transitions, and what
//! scripts do with `element.animate()`, all in one model (Web Animations).
//!
//! An [`Anim`] says what happens to one element; [`Motion`] holds all of a
//! page's, and the time. The cascade asks for the values of an element at
//! that time ([`Motion::values`]) and puts them over what the rules say.
//! Values are CSS text in between, computed ones, so that one function
//! ([`mix`]) knows how to go from any value to any other.

use crate::css::values::{parse_color, split_components, Color};
use crate::dom::NodeId;
use crate::style::effects::Shadow;
use crate::style::visual::{self, commas, number, size_css, Em, Filter, Matrix, Move};
use crate::style::{Property, Size};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

// ------------------------------------------------------------------ easing

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Jump {
    Start,
    End,
    Both,
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Easing {
    Linear,
    Cubic([f64; 4]),
    Steps(u32, Jump),
    /// `linear(…)`: (at, value).
    Points(Vec<(f64, f64)>),
}

impl Easing {
    pub const EASE: Easing = Easing::Cubic([0.25, 0.1, 0.25, 1.0]);

    pub fn parse(t: &str) -> Option<Easing> {
        let t = t.trim().to_ascii_lowercase();
        Some(match t.as_str() {
            "linear" => Easing::Linear,
            "ease" => Easing::EASE,
            "ease-in" => Easing::Cubic([0.42, 0.0, 1.0, 1.0]),
            "ease-out" => Easing::Cubic([0.0, 0.0, 0.58, 1.0]),
            "ease-in-out" => Easing::Cubic([0.42, 0.0, 0.58, 1.0]),
            "step-start" => Easing::Steps(1, Jump::Start),
            "step-end" => Easing::Steps(1, Jump::End),
            _ => {
                let (name, args) = visual::functions(&t)?.pop()?;
                let a = commas(&args);
                match (name.as_str(), a.len()) {
                    ("cubic-bezier", 4) => {
                        let v: Vec<f64> =
                            a.iter().map(|x| x.parse().ok()).collect::<Option<_>>()?;
                        let ok = v.iter().all(|x: &f64| x.is_finite())
                            && (0.0..=1.0).contains(&v[0])
                            && (0.0..=1.0).contains(&v[2]);
                        if !ok {
                            return None;
                        }
                        Easing::Cubic([v[0], v[1], v[2], v[3]])
                    }
                    ("steps", 1 | 2) => {
                        let n: u32 = a[0].parse().ok()?;
                        let jump = match a.get(1).copied().unwrap_or("end") {
                            "start" | "jump-start" => Jump::Start,
                            "end" | "jump-end" => Jump::End,
                            "jump-both" => Jump::Both,
                            "jump-none" => Jump::None,
                            _ => return None,
                        };
                        if n < 1 + (jump == Jump::None) as u32 {
                            return None;
                        }
                        Easing::Steps(n, jump)
                    }
                    ("linear", _) => points(&a)?,
                    _ => return None,
                }
            }
        })
    }

    pub fn css(&self) -> String {
        let n = |v: f64| number(v as f32);
        match self {
            Easing::Linear => "linear".into(),
            Easing::Cubic(c) => {
                for (name, e) in [
                    ("ease", Easing::EASE),
                    ("ease-in", Easing::Cubic([0.42, 0.0, 1.0, 1.0])),
                    ("ease-out", Easing::Cubic([0.0, 0.0, 0.58, 1.0])),
                    ("ease-in-out", Easing::Cubic([0.42, 0.0, 0.58, 1.0])),
                ] {
                    if e == *self {
                        return name.into();
                    }
                }
                format!("cubic-bezier({})", c.map(n).join(", "))
            }
            Easing::Steps(k, Jump::End) => format!("steps({k})"),
            Easing::Steps(k, j) => {
                let j = match j {
                    Jump::Start => "start",
                    Jump::Both => "jump-both",
                    _ => "jump-none",
                };
                format!("steps({k}, {j})")
            }
            Easing::Points(p) => {
                let l: Vec<String> = p
                    .iter()
                    .map(|(at, v)| format!("{} {}%", n(*v), n(at * 100.0)))
                    .collect();
                format!("linear({})", l.join(", "))
            }
        }
    }

    /// Where it is after the share `x` of the time. `before`: it hasn't
    /// begun yet, which matters for steps.
    pub fn at(&self, x: f64, before: bool) -> f64 {
        match self {
            Easing::Linear => x,
            Easing::Cubic([x1, y1, x2, y2]) => {
                if x <= 0.0 {
                    // Straight on, the way it begins.
                    let slope = if *x1 > 0.0 {
                        y1 / x1
                    } else if *y1 == 0.0 && *x2 > 0.0 {
                        y2 / x2
                    } else {
                        0.0
                    };
                    return slope * x;
                }
                if x >= 1.0 {
                    let slope = if *x2 < 1.0 {
                        (y2 - 1.0) / (x2 - 1.0)
                    } else if *y2 == 1.0 && *x1 < 1.0 {
                        (y1 - 1.0) / (x1 - 1.0)
                    } else {
                        0.0
                    };
                    return 1.0 + slope * (x - 1.0);
                }
                let curve = |a: f64, b: f64, t: f64| {
                    let u = 1.0 - t;
                    3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
                };
                let (mut lo, mut hi) = (0.0, 1.0);
                for _ in 0..50 {
                    let mid = (lo + hi) / 2.0;
                    if curve(*x1, *x2, mid) < x {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                curve(*y1, *y2, (lo + hi) / 2.0)
            }
            Easing::Steps(n, jump) => {
                let n = f64::from(*n);
                let mut step = (x * n + 1e-9).floor();
                if matches!(jump, Jump::Start | Jump::Both) {
                    step += 1.0;
                }
                let whole = (x * n).fract() == 0.0 && x * n == (x * n).floor();
                if before && whole {
                    step -= 1.0;
                }
                if x >= 0.0 {
                    step = step.max(0.0);
                }
                let jumps = match jump {
                    Jump::Both => n + 1.0,
                    Jump::None => n - 1.0,
                    _ => n,
                };
                if x <= 1.0 {
                    step = step.min(jumps);
                }
                step / jumps
            }
            Easing::Points(p) => {
                if p.len() == 1 {
                    return p[0].1;
                }
                // The part `x` is in; beyond the ends the nearest one goes on.
                let last = p.len() - 2;
                let i = p[1..=last].iter().take_while(|q| q.0 <= x).count();
                let ((a, va), (b, vb)) = (p[i], p[i + 1]);
                if a == b {
                    return vb;
                }
                va + (vb - va) * (x - a) / (b - a)
            }
        }
    }
}

fn points(args: &[&str]) -> Option<Easing> {
    let mut out: Vec<(Option<f64>, f64)> = Vec::new();
    for a in args {
        let mut value = None;
        let mut at = Vec::new();
        for w in a.split_ascii_whitespace() {
            match w.strip_suffix('%') {
                Some(p) => at.push(p.parse::<f64>().ok()? / 100.0),
                None if value.is_none() => value = Some(w.parse::<f64>().ok()?),
                None => return None,
            }
        }
        let value = value?;
        match at[..] {
            [] => out.push((None, value)),
            [a] => out.push((Some(a), value)),
            [a, b] => out.extend([(Some(a), value), (Some(b), value)]),
            _ => return None,
        }
    }
    if out.len() < 2 && args.len() < 2 && out.first()?.0.is_none() {
        // One value alone is a constant.
        return Some(Easing::Points(vec![(0.0, out[0].1), (1.0, out[0].1)]));
    }
    let n = out.len();
    if out[0].0.is_none() {
        out[0].0 = Some(0.0);
    }
    if out[n - 1].0.is_none() {
        out[n - 1].0 = Some(1.0);
    }
    let mut most = f64::MIN;
    for p in &mut out {
        if let Some(a) = &mut p.0 {
            most = most.max(*a);
            *a = most;
        }
    }
    let mut i = 0;
    while i < n {
        if out[i].0.is_none() {
            let end = (i..n).find(|j| out[*j].0.is_some())?;
            let (a, b) = (out[i - 1].0?, out[end].0?);
            let parts = (end - i + 1) as f64;
            for (j, p) in out[i..end].iter_mut().enumerate() {
                p.0 = Some(a + (b - a) * (j + 1) as f64 / parts);
            }
            i = end;
        }
        i += 1;
    }
    Some(Easing::Points(
        out.into_iter()
            .map(|(a, v)| (a.unwrap_or(0.0), v))
            .collect(),
    ))
}

// ------------------------------------------------------------------ timing

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    #[default]
    Normal,
    Reverse,
    Alternate,
    AlternateReverse,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fill {
    pub back: bool,
    pub forth: bool,
}

/// All in milliseconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Timing {
    pub delay: f64,
    pub end_delay: f64,
    pub duration: f64,
    pub iterations: f64,
    pub iteration_start: f64,
    pub direction: Direction,
    pub fill: Fill,
    pub easing: Easing,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            delay: 0.0,
            end_delay: 0.0,
            duration: 0.0,
            iterations: 1.0,
            iteration_start: 0.0,
            direction: Direction::Normal,
            fill: Fill::default(),
            easing: Easing::Linear,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd)]
pub enum Phase {
    #[default]
    Idle,
    Before,
    Active,
    After,
}

/// Where an animation is at some time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub phase: Phase,
    /// How far through one round, after the timing's own easing. `None`: it
    /// has no effect now.
    pub progress: Option<f64>,
    pub iteration: f64,
}

impl Timing {
    pub fn active(&self) -> f64 {
        if self.duration == 0.0 || self.iterations == 0.0 {
            0.0
        } else {
            self.duration * self.iterations
        }
    }

    pub fn end(&self) -> f64 {
        (self.delay + self.active() + self.end_delay).max(0.0)
    }

    pub fn at(&self, local: Option<f64>, backwards: bool) -> Place {
        let Some(local) = local else {
            return Place::default();
        };
        let (active, end) = (self.active(), self.end());
        let begins = self.delay.clamp(0.0, end);
        let ends = (self.delay + active).clamp(0.0, end);
        let phase = if local < begins || (backwards && local == begins) {
            Phase::Before
        } else if local > ends || (!backwards && local == ends) {
            Phase::After
        } else {
            Phase::Active
        };
        let time = match phase {
            Phase::Before if self.fill.back => Some((local - self.delay).max(0.0)),
            Phase::Active => Some(local - self.delay),
            Phase::After if self.fill.forth => {
                Some((local - self.delay).clamp(0.0, active.max(0.0)))
            }
            _ => None,
        };
        let Some(time) = time else {
            return Place {
                phase,
                ..Place::default()
            };
        };
        let overall = self.iteration_start
            + if self.duration == 0.0 {
                if phase == Phase::Before {
                    0.0
                } else {
                    self.iterations
                }
            } else {
                time / self.duration
            };
        let mut simple = if overall.is_infinite() {
            self.iteration_start % 1.0
        } else {
            overall % 1.0
        };
        let at_end = (phase == Phase::Active || phase == Phase::After)
            && time == active
            && self.iterations != 0.0;
        if simple == 0.0 && at_end {
            simple = 1.0;
        }
        let iteration = if phase == Phase::After && self.iterations.is_infinite() {
            f64::INFINITY
        } else if simple == 1.0 {
            overall.floor() - 1.0
        } else {
            overall.floor()
        };
        let odd = iteration.is_finite() && iteration.rem_euclid(2.0) >= 1.0;
        let back = match self.direction {
            Direction::Normal => false,
            Direction::Reverse => true,
            Direction::Alternate => odd,
            Direction::AlternateReverse => !odd,
        };
        let directed = if back { 1.0 - simple } else { simple };
        let before = (phase == Phase::Before && !back) || (phase == Phase::After && back);
        Place {
            phase,
            progress: Some(self.easing.at(directed, before)),
            iteration,
        }
    }
}

// -------------------------------------------------------------- animations

/// How a value goes together with what is there without it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Composite {
    #[default]
    Replace,
    Add,
    Accumulate,
}

/// One step of an animation.
#[derive(Clone, Debug, PartialEq)]
pub struct Keyframe {
    pub offset: f64,
    pub easing: Easing,
    pub composite: Option<Composite>,
    /// Longhands and custom properties, as the page wrote them.
    pub values: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Origin {
    /// `animation-name`, and which one of that name it is.
    Css {
        name: String,
        index: usize,
    },
    Transition {
        property: String,
        from: String,
        to: String,
        /// What it goes back to when it is turned around half way, and how
        /// much of its time that takes.
        back: String,
        shorter: f64,
    },
    Script,
}

#[derive(Clone, Debug)]
pub struct Anim {
    pub id: u64,
    /// `None` when a script took its target away.
    pub node: Option<NodeId>,
    pub origin: Origin,
    pub frames: Arc<Vec<Keyframe>>,
    pub timing: Timing,
    pub composite: Composite,
    pub accumulates: bool,
    /// On the page's clock; `None` while it is paused or idle.
    pub start: Option<f64>,
    /// Its own time, where it doesn't go on.
    pub hold: Option<f64>,
    pub rate: f64,
    /// Set by a script: the style sheet has no say any more.
    pub overridden: Overridden,
    /// The style's word is that it is paused.
    pub css_paused: bool,
    /// It begins (again) with the next frame.
    pub pending: bool,
    /// A script holds it, so it stays when it is over.
    pub kept: bool,
    /// A transition that has come to its end.
    pub over: bool,
    last: Place,
    told: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Overridden {
    pub play: bool,
    pub timing: bool,
    pub frames: bool,
}

impl Anim {
    /// Its own time now.
    pub fn time(&self, now: f64) -> Option<f64> {
        self.hold
            .or_else(|| self.start.map(|s| (now - s) * self.rate))
    }

    pub fn place(&self, now: f64) -> Place {
        self.timing.at(self.time(now), self.rate < 0.0)
    }

    /// Whether what it does may change without anybody doing anything.
    pub fn runs(&self, now: f64) -> bool {
        if self.over {
            return false;
        }
        if self.pending {
            return true;
        }
        if self.hold.is_some() || self.start.is_none() || self.rate == 0.0 {
            return false;
        }
        let t = self.time(now).unwrap_or(0.0);
        if self.rate > 0.0 {
            t < self.timing.end()
        } else {
            t > 0.0
        }
    }

    /// Its turn among others on the same element: transitions, then CSS
    /// animations, then those of scripts.
    pub fn rank(&self) -> (u8, usize, u64) {
        match &self.origin {
            Origin::Transition { .. } => (0, 0, self.id),
            Origin::Css { index, .. } => (1, *index, self.id),
            Origin::Script => (2, 0, self.id),
        }
    }

    /// Its turn among all of a page's, for one whose element is the `at`th.
    pub fn turn(&self, at: usize) -> (u8, u64, usize, usize, u64) {
        match &self.origin {
            // Those begun together go by their elements.
            Origin::Transition { .. } => {
                let begun = self.start.unwrap_or(f64::MAX);
                (0, begun.to_bits(), at, 0, self.id)
            }
            Origin::Css { index, .. } => (1, 0, at, *index, self.id),
            Origin::Script => (2, 0, 0, 0, self.id),
        }
    }
}

/// What the page is to be told.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub node: NodeId,
    /// `animationstart`, `transitionend` …
    pub kind: &'static str,
    /// The animation's name or the property.
    pub name: String,
    /// In seconds.
    pub elapsed: f64,
    pub id: u64,
}

/// An element's `animation-*` properties for one name.
#[derive(Clone, Debug, PartialEq)]
pub struct Wanted {
    pub name: String,
    pub timing: Timing,
    pub paused: bool,
    pub composite: Composite,
}

#[derive(Debug, Default)]
pub struct Inner {
    /// The page's clock, in milliseconds.
    pub now: f64,
    next: u64,
    pub anims: BTreeMap<u64, Anim>,
    /// The styles of elements that scripts have looked at since the last
    /// time all were worked out: transitions go on from there.
    pub looked: std::collections::HashMap<NodeId, (u64, Arc<crate::style::NodeStyle>)>,
    notices: Vec<Notice>,
}

/// All of a page's animations. Copies of the document share them.
#[derive(Clone, Debug, Default)]
pub struct Motion(Arc<Mutex<Inner>>);

impl Motion {
    pub fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// All of it as it is now, for another document.
    pub fn copy(&self) -> Motion {
        let m = self.lock();
        Motion(Arc::new(Mutex::new(Inner {
            now: m.now,
            next: m.next,
            anims: m.anims.clone(),
            looked: m.looked.clone(),
            notices: m.notices.clone(),
        })))
    }

    pub fn is_empty(&self) -> bool {
        self.lock().anims.is_empty()
    }
}

/// How an animated element's values follow from one another: computed text
/// for what the page wrote, and the value without this animation.
pub trait Compute {
    /// `value` of `property` on this element as computed text.
    fn computed(&self, property: &str, value: &str) -> Option<String>;
    /// What it has underneath.
    fn under(&self, property: &str) -> String;
}

impl Inner {
    /// A number for a new animation.
    pub fn number(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// The animation with this number, a script's if there is none yet.
    pub fn with_number(&mut self, id: u64) -> &mut Anim {
        self.anim(id, None, Origin::Script)
    }

    pub fn add(&mut self, node: Option<NodeId>, origin: Origin) -> &mut Anim {
        let id = self.number();
        self.anim(id, node, origin)
    }

    fn anim(&mut self, id: u64, node: Option<NodeId>, origin: Origin) -> &mut Anim {
        self.anims.entry(id).or_insert(Anim {
            id,
            node,
            origin,
            frames: Arc::default(),
            timing: Timing::default(),
            composite: Composite::Replace,
            accumulates: false,
            start: None,
            hold: None,
            rate: 1.0,
            overridden: Overridden::default(),
            css_paused: false,
            pending: false,
            kept: false,
            over: false,
            last: Place::default(),
            told: false,
        })
    }

    /// The animations of an element, in the order they count.
    pub fn of(&self, node: NodeId) -> Vec<&Anim> {
        let mut l: Vec<&Anim> = self
            .anims
            .values()
            .filter(|a| a.node == Some(node) && !a.over)
            .collect();
        l.sort_by_key(|a| a.rank());
        l
    }

    /// Whether the page has to be drawn again before long.
    pub fn waits(&self) -> bool {
        !self.notices.is_empty() || self.anims.values().any(|a| !a.told || a.runs(self.now))
    }

    /// The page is looked at now, though nothing in it moves: what begins,
    /// begins now.
    pub fn at_least(&mut self, now: f64) {
        if now - self.now > 50.0 && !self.runs() {
            self.now = now;
        }
    }

    /// Whether time alone changes anything.
    pub fn runs(&self) -> bool {
        self.anims.values().any(|a| a.runs(self.now))
    }

    /// When something is to be told, or comes to its end, while the
    /// animations go on: the page's time, or `INFINITY`. With `rounds`, each
    /// new round counts. `None` if that is with the next frame.
    pub fn next_news(&self, rounds: bool) -> Option<f64> {
        let mut first = f64::INFINITY;
        if self.has_news() {
            return None;
        }
        for a in self.anims.values().filter(|a| !a.over) {
            if !a.told || a.pending {
                return None;
            }
            if !a.runs(self.now) {
                continue;
            }
            let start = a.start.filter(|_| a.rate > 0.0)?;
            let t = &a.timing;
            let at = (self.now - start) * a.rate;
            let mut next = |own: f64| {
                if own > at {
                    first = first.min(start + own / a.rate);
                }
            };
            next(t.delay);
            next(t.delay + t.active());
            next(t.end());
            if rounds && t.duration > 0.0 {
                let gone = (at - t.delay) / t.duration + t.iteration_start;
                next(t.delay + (gone.floor() + 1.0 - t.iteration_start) * t.duration);
            }
        }
        Some(first)
    }

    /// Follow an element's `animation` properties.
    pub fn css(
        &mut self,
        node: NodeId,
        wanted: &[Wanted],
        frames: &dyn Fn(&str) -> Option<Arc<Vec<Keyframe>>>,
    ) {
        let now = self.now;
        let mut old: Vec<u64> = self
            .anims
            .values()
            .filter(|a| a.node == Some(node) && matches!(a.origin, Origin::Css { .. }))
            .map(|a| a.id)
            .collect();
        // From the last one on, as the last one of a name counts.
        for (i, w) in wanted.iter().enumerate().rev() {
            let Some(frames) = frames(&w.name).filter(|_| w.name != "none") else {
                continue;
            };
            let known = old.iter().rposition(
                |id| matches!(&self.anims[id].origin, Origin::Css { name, .. } if *name == w.name),
            );
            let a = match known {
                Some(k) => {
                    let id = old.remove(k);
                    self.anims.get_mut(&id).expect("listed")
                }
                None => {
                    let origin = Origin::Css {
                        name: w.name.clone(),
                        index: i,
                    };
                    let a = self.add(Some(node), origin);
                    a.hold = Some(0.0);
                    a.pending = !w.paused;
                    a.css_paused = w.paused;
                    a
                }
            };
            if let Origin::Css { index, .. } = &mut a.origin {
                *index = i;
            }
            if !a.overridden.frames {
                a.frames = frames;
            }
            if !a.overridden.timing {
                a.timing = w.timing.clone();
                a.composite = w.composite;
            }
            if w.paused != a.css_paused {
                a.css_paused = w.paused;
                if !a.overridden.play {
                    if w.paused {
                        a.hold = a.time(now);
                        a.start = None;
                        a.pending = false;
                    } else {
                        a.pending = a.hold.is_some();
                    }
                }
            }
        }
        for id in old {
            self.cancel(id);
        }
    }

    /// Take an animation of the style sheet's away.
    pub fn cancel(&mut self, id: u64) {
        let Some(a) = self.anims.get_mut(&id) else {
            return;
        };
        let now = self.now;
        let running = a.told && a.last.phase != Phase::After && a.last.phase != Phase::Idle;
        let elapsed = a
            .time(now)
            .map_or(0.0, |t| (t - a.timing.delay).clamp(0.0, a.timing.active()));
        let (kind, name) = match &a.origin {
            Origin::Css { name, .. } => ("animationcancel", name.clone()),
            Origin::Transition { property, .. } => ("transitioncancel", property.clone()),
            Origin::Script => {
                self.anims.remove(&id);
                return;
            }
        };
        if let Some(node) = a.node.filter(|_| running) {
            self.notices.push(Notice {
                node,
                kind,
                name,
                elapsed: elapsed / 1000.0,
                id,
            });
        }
        self.anims.remove(&id);
    }

    /// A script has cancelled an animation of the style sheet's: it does
    /// nothing any more, and doesn't begin again by itself.
    pub fn stop(&mut self, id: u64) -> bool {
        let Some(a) = self.anims.get(&id) else {
            return false;
        };
        let copy = a.clone();
        self.cancel(id);
        if matches!(copy.origin, Origin::Css { .. }) {
            let a = Anim {
                start: None,
                hold: None,
                pending: false,
                overridden: Overridden {
                    play: true,
                    ..copy.overridden
                },
                last: Place::default(),
                told: true,
                ..copy
            };
            self.anims.insert(id, a);
        }
        true
    }

    /// An element is gone, or isn't shown any more.
    pub fn leave(&mut self, node: NodeId) {
        let ids: Vec<u64> = self
            .anims
            .values()
            .filter(|a| a.node == Some(node) && a.origin != Origin::Script)
            .map(|a| a.id)
            .collect();
        for id in ids {
            self.cancel(id);
        }
    }

    /// The property goes from one value to another: begin a transition, go
    /// on with the one there is, or end it.
    #[allow(clippy::too_many_arguments)]
    pub fn transition(
        &mut self,
        node: NodeId,
        property: &str,
        from: &str,
        to: &str,
        (delay, duration): (f64, f64),
        easing: Easing,
        discrete: bool,
    ) {
        let now = self.now;
        let running = self.anims.values().find(|a| {
            a.node == Some(node)
                && !a.over
                && matches!(&a.origin, Origin::Transition { property: p, .. } if p == property)
        });
        let mut from = from.to_string();
        let mut shorter = 1.0;
        let (mut delay, mut duration) = (delay, duration);
        let mut back = from.clone();
        let mut old = None;
        if let Some(a) = running {
            let Origin::Transition {
                to: end,
                back: was,
                shorter: s,
                ..
            } = &a.origin
            else {
                return;
            };
            if end == to {
                return;
            }
            old = Some(a.id);
            let live = a.place(now);
            let at = live
                .progress
                .unwrap_or(if live.phase == Phase::After { 1.0 } else { 0.0 });
            if live.phase != Phase::After {
                if let Some(v) = a
                    .frames
                    .first()
                    .zip(a.frames.last())
                    .and_then(|(x, y)| mix(property, &x.values[0].1, &y.values[0].1, at))
                {
                    from = v;
                }
                if was == to {
                    // Turned around half way: back in as much time as it took.
                    shorter = (at * s + (1.0 - s)).abs().clamp(0.0, 1.0);
                    duration *= shorter;
                    if delay < 0.0 {
                        delay *= shorter;
                    }
                    back.clone_from(end);
                } else {
                    back.clone_from(&from);
                }
            }
        }
        if let Some(id) = old {
            self.cancel(id);
        }
        if from == to || delay + duration <= 0.0 {
            return;
        }
        if mix(property, &from, to, 0.5).is_none() && !discrete {
            return;
        }
        let frame = |offset: f64, v: &str| Keyframe {
            offset,
            easing: Easing::Linear,
            composite: None,
            values: vec![(property.to_string(), v.to_string())],
        };
        let frames = Arc::new(vec![frame(0.0, &from), frame(1.0, to)]);
        let a = self.add(
            Some(node),
            Origin::Transition {
                property: property.to_string(),
                from,
                to: to.to_string(),
                back,
                shorter,
            },
        );
        a.frames = frames;
        a.timing = Timing {
            delay,
            duration,
            easing,
            fill: Fill {
                back: true,
                forth: false,
            },
            ..Timing::default()
        };
        a.hold = Some(0.0);
        a.pending = true;
    }

    /// The values an element's animations give it now, in the order they
    /// are to be applied.
    pub fn values(&self, node: NodeId, with: &dyn Compute) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        for a in self.of(node) {
            let place = a.place(self.now);
            let Some(p) = place.progress else { continue };
            for (name, value) in sample(a, p, place.iteration, &out, with) {
                match out.iter_mut().find(|(n, _)| *n == name) {
                    Some((_, v)) => *v = value,
                    None => out.push((name, value)),
                }
            }
        }
        out
    }

    /// Move the clock, note what has happened, and forget transitions that
    /// are over. Whether any style may have changed.
    pub fn tick(&mut self, now: f64) -> bool {
        let moved = now != self.now;
        let mut changed = moved && self.runs();
        self.now = now.max(self.now);
        let now = self.now;
        let mut done = Vec::new();
        for a in self.anims.values_mut().filter(|a| !a.over) {
            if std::mem::take(&mut a.pending) {
                let hold = a.hold.take().unwrap_or(0.0);
                a.start = Some(now - hold / a.rate);
                changed = true;
            }
            let place = a.place(now);
            let was = if a.told { a.last } else { Place::default() };
            changed |= place != was;
            let (Some(node), true) = (a.node, a.origin != Origin::Script) else {
                a.last = place;
                a.told = true;
                continue;
            };
            let active = a.timing.active();
            let begun = (-a.timing.delay).clamp(0.0, active) / 1000.0;
            let ended = active / 1000.0;
            let mut say = |kind: &'static str, name: &str, elapsed: f64| {
                self.notices.push(Notice {
                    node,
                    kind,
                    name: name.to_string(),
                    elapsed,
                    id: a.id,
                });
            };
            use Phase::{Active, After, Before, Idle};
            match &a.origin {
                Origin::Css { name, .. } => match (was.phase, place.phase) {
                    (Idle | Before, Active) => say("animationstart", name, begun),
                    (Idle | Before, After) => {
                        say("animationstart", name, begun);
                        say("animationend", name, ended);
                    }
                    (Active, After) => say("animationend", name, ended),
                    (Active, Before) => say("animationend", name, 0.0),
                    (After, Active) => say("animationstart", name, ended),
                    (After, Before) => {
                        say("animationstart", name, ended);
                        say("animationend", name, 0.0);
                    }
                    (Active, Active) if was.iteration != place.iteration => {
                        let i = if a.rate < 0.0 {
                            place.iteration + 1.0
                        } else {
                            place.iteration
                        };
                        let t = (i - a.timing.iteration_start) * a.timing.duration;
                        say("animationiteration", name, t / 1000.0);
                    }
                    _ => {}
                },
                Origin::Transition { property, .. } => {
                    if was.phase == Idle && place.phase != Idle {
                        say("transitionrun", property, begun);
                    }
                    match (was.phase, place.phase) {
                        (Idle | Before, Active) => say("transitionstart", property, begun),
                        (Idle | Before, After) => {
                            say("transitionstart", property, begun);
                            say("transitionend", property, ended);
                        }
                        (Active, After) => say("transitionend", property, ended),
                        _ => {}
                    }
                    if place.phase == After {
                        done.push(a.id);
                    }
                }
                Origin::Script => {}
            }
            a.last = place;
            a.told = true;
        }
        for id in done {
            match self.anims.get_mut(&id) {
                Some(a) if a.kept => a.over = true,
                _ => drop(self.anims.remove(&id)),
            }
        }
        changed
    }

    pub fn has_news(&self) -> bool {
        !self.notices.is_empty()
    }

    pub fn take_notices(&mut self) -> Vec<Notice> {
        let mut all = std::mem::take(&mut self.notices);
        all.sort_by_key(|n| {
            // `run` before `start` before `end`, whatever the order they
            // were found in.
            match n.kind {
                "transitionrun" => 0,
                "transitionstart" | "animationstart" => 1,
                _ => 2,
            }
        });
        all
    }
}

/// An animation's values at one point of its way.
fn sample(
    a: &Anim,
    progress: f64,
    iteration: f64,
    before: &[(String, String)],
    with: &dyn Compute,
) -> Vec<(String, String)> {
    let mut names: Vec<&str> = Vec::new();
    for (n, _) in a.frames.iter().flat_map(|f| &f.values) {
        if !names.contains(&n.as_str()) {
            names.push(n);
        }
    }
    let mut out = Vec::new();
    for name in names {
        let under = || {
            let earlier = before.iter().find(|(n, _)| n == name);
            earlier.map_or_else(|| with.under(name), |(_, v)| v.clone())
        };
        // This property's own steps; the ends are what it is without.
        type Step = (f64, Option<String>, Easing, Composite);
        let mut steps: Vec<Step> = Vec::new();
        for f in a.frames.iter() {
            let Some((_, v)) = f.values.iter().rev().find(|(n, _)| n == name) else {
                continue;
            };
            let Some(v) = with.computed(name, v) else {
                continue;
            };
            let c = f.composite.unwrap_or(a.composite);
            steps.push((f.offset, Some(v), f.easing.clone(), c));
        }
        if steps.is_empty() {
            continue;
        }
        if steps[0].0 > 0.0 {
            // The easing towards the first step is that of the first frame.
            let e = a.frames.first().filter(|f| f.offset == 0.0);
            let e = e.map_or_else(|| a.frames[0].easing.clone(), |f| f.easing.clone());
            steps.insert(0, (0.0, None, e, Composite::Replace));
        }
        if steps.last().is_some_and(|s| s.0 < 1.0) {
            steps.push((1.0, None, Easing::Linear, Composite::Replace));
        }
        let whole = |s: &Step| match &s.1 {
            None => under(),
            Some(v) if s.3 == Composite::Replace => v.clone(),
            Some(v) => join(name, &under(), v, s.3),
        };
        // Steps at the same place: the last one of those at 0 and the first
        // one of those at 1.
        let first_one = steps.iter().filter(|s| s.0 == 0.0).count().max(1) - 1;
        let last_one = steps.len() - steps.iter().filter(|s| s.0 == 1.0).count().max(1);
        let i = if progress < 0.0 && steps[0].0 == 0.0 && first_one > 0 {
            out.push((name.to_string(), whole(&steps[0])));
            continue;
        } else if progress >= 1.0 && steps.len() - 1 > last_one {
            out.push((name.to_string(), whole(&steps[steps.len() - 1])));
            continue;
        } else {
            let next = steps.iter().rposition(|s| s.0 <= progress && s.0 < 1.0);
            next.unwrap_or(first_one).min(last_one.saturating_sub(1))
        };
        let (from, to) = (&steps[i], &steps[(i + 1).min(steps.len() - 1)]);
        let span = to.0 - from.0;
        let local = if span == 0.0 {
            0.0
        } else {
            (progress - from.0) / span
        };
        let local = from.2.at(local, false);
        let (va, vb) = (whole(from), whole(to));
        let mut v = match mix(name, &va, &vb, local) {
            Some(v) => v,
            None if local < 0.5 => va,
            None => vb,
        };
        if a.accumulates && iteration >= 1.0 && iteration.is_finite() {
            let end = whole(&steps[steps.len() - 1]);
            for _ in 0..(iteration as usize).min(1000) {
                v = join(name, &v, &end, Composite::Accumulate);
            }
        }
        out.push((name.to_string(), v));
    }
    out
}

// -------------------------------------------------------- between two values

fn blend(a: f32, b: f32, t: f64) -> f32 {
    (f64::from(a) * (1.0 - t) + f64::from(b) * t) as f32
}

const EM: Em = Em {
    own: 16.0,
    root: 16.0,
};

/// The value at `t` of the way from one computed value to another. `None`
/// if there is nothing in between.
pub fn mix(property: &str, a: &str, b: &str, t: f64) -> Option<String> {
    let (a, b) = (a.trim(), b.trim());
    match property {
        "transform" => return mix_transforms(a, b, t),
        "translate" | "scale" | "rotate" => return mix_single(property, a, b, t),
        "filter" | "backdrop-filter" => return mix_filters(a, b, t),
        "visibility" => {
            let seen = a == "visible" || b == "visible";
            return (seen && a != b).then(|| {
                let v = match (t <= 0.0, t >= 1.0) {
                    (true, _) => a,
                    (_, true) => b,
                    _ => "visible",
                };
                v.to_string()
            });
        }
        "box-shadow" | "text-shadow" => return mix_shadows(a, b, t, property == "text-shadow"),
        "display" | "position" | "float" | "clear" | "content" | "animation-name"
        | "container-type" | "container-name" => return None,
        _ => {}
    }
    if a == b {
        return Some(a.to_string());
    }
    if property.starts_with("--") {
        return None;
    }
    let v = mix_text(a, b, t)?;
    // Whole numbers stay whole, and some can't be below zero.
    Some(match property {
        "z-index" | "order" | "column-count" => {
            let n: f64 = v.parse().ok()?;
            let n = (n + 0.5).floor();
            let n = if property == "column-count" {
                n.max(1.0)
            } else {
                n
            };
            format!("{n}")
        }
        "opacity" | "flex-grow" | "flex-shrink" | "font-weight" | "line-height" | "font-size"
        | "width" | "height" | "min-width" | "min-height" | "max-width" | "max-height"
        | "row-gap" | "column-gap" | "column-width" | "column-rule-width" | "stroke-width"
        | "perspective" => floor_at_zero(property, v),
        p if p.starts_with("padding") || p.ends_with("-width") || p.ends_with("-radius") => {
            floor_at_zero(property, v)
        }
        _ => v,
    })
}

fn floor_at_zero(property: &str, v: String) -> String {
    if property == "font-weight" {
        return match v.parse::<f32>() {
            Ok(n) => number(n.clamp(1.0, 1000.0)),
            Err(_) => v,
        };
    }
    if v.starts_with('-') {
        let unit = v.trim_start_matches(|c: char| !c.is_ascii_alphabetic() && c != '%');
        return format!("0{unit}");
    }
    v
}

/// Lists of values that have the same form.
fn mix_text(a: &str, b: &str, t: f64) -> Option<String> {
    let (la, lb) = (commas(a), commas(b));
    if la.len() != lb.len() {
        return None;
    }
    let mut out = Vec::new();
    for (x, y) in la.iter().zip(&lb) {
        let (cx, cy) = (split_components(x), split_components(y));
        if cx.len() != cy.len() || cx.is_empty() {
            return None;
        }
        let parts: Vec<String> = cx
            .iter()
            .zip(&cy)
            .map(|(x, y)| mix_one(x, y, t))
            .collect::<Option<_>>()?;
        out.push(parts.join(" "));
    }
    Some(out.join(", "))
}

fn mix_one(a: &str, b: &str, t: f64) -> Option<String> {
    if a == b {
        return Some(a.to_string());
    }
    if let (Ok(x), Ok(y)) = (a.parse::<f32>(), b.parse::<f32>()) {
        return Some(number(blend(x, y, t)));
    }
    let len = |s: &str| visual::size(s, EM);
    if let (Some(x), Some(y)) = (len(a), len(b)) {
        return Some(size_css(&mix_size(&x, &y, t)));
    }
    if let (Some(x), Some(y)) = (visual::angle(a), visual::angle(b)) {
        return Some(format!("{}deg", number(blend(x, y, t))));
    }
    if let (Some(x), Some(y)) = (visual::time(a), visual::time(b)) {
        return Some(format!("{}s", number(blend(x as f32, y as f32, t))));
    }
    if let (Some(x), Some(y)) = (parse_color(a), parse_color(b)) {
        return Some(color_css(mix_color(x, y, t)));
    }
    let (fa, fb) = (visual::functions(a)?, visual::functions(b)?);
    match (&fa[..], &fb[..]) {
        ([(na, xa)], [(nb, xb)]) if na == nb && na != "url" => {
            Some(format!("{na}({})", mix_text(xa, xb, t)?))
        }
        _ => None,
    }
}

/// The percentage and the pixels of a size; `None` for one with functions.
fn parts(s: &Size) -> Option<(f32, f32)> {
    match s {
        Size::Px(v) => Some((0.0, *v)),
        Size::Percent(p) => Some((*p, 0.0)),
        Size::Calc(p, v) => Some((*p, *v)),
        Size::Auto => Some((0.0, 0.0)),
        Size::Math(_) | Size::Key(_) | Size::FitIn(_) => None,
    }
}

pub fn mix_size(a: &Size, b: &Size, t: f64) -> Size {
    let (Some(x), Some(y)) = (parts(a), parts(b)) else {
        let (a, b) = (a.to_math(), b.to_math());
        return Size::from_math(a.times(1.0 - t as f32).plus(b.times(t as f32)));
    };
    let (p, v) = (blend(x.0, y.0, t), blend(x.1, y.1, t));
    match (a, b) {
        (Size::Px(_), Size::Px(_)) => Size::Px(v),
        (Size::Percent(_), Size::Percent(_)) => Size::Percent(p),
        (Size::Px(0.0), Size::Percent(_)) | (Size::Percent(_), Size::Px(0.0)) => Size::Percent(p),
        _ if p == 0.0 && v == 0.0 => Size::Px(0.0),
        _ => Size::Calc(p, v),
    }
}

/// Between two colours, with what shines through counted in.
pub fn mix_color(a: Color, b: Color, t: f64) -> Color {
    let alpha = blend(f32::from(a.a), f32::from(b.a), t).clamp(0.0, 255.0);
    let one = |x: u8, y: u8| {
        if alpha <= 0.0 {
            return 0;
        }
        let (x, y) = (f32::from(x) * f32::from(a.a), f32::from(y) * f32::from(b.a));
        (blend(x, y, t) / alpha).round().clamp(0.0, 255.0) as u8
    };
    Color {
        r: one(a.r, b.r),
        g: one(a.g, b.g),
        b: one(a.b, b.b),
        a: alpha.round() as u8,
    }
}

pub fn color_css(c: Color) -> String {
    if c.a == 255 {
        format!("rgb({}, {}, {})", c.r, c.g, c.b)
    } else {
        let a = f32::from(c.a) / 255.0;
        let two = (a * 100.0).round() / 100.0;
        let a = if (two * 255.0).round() as u8 == c.a {
            two
        } else {
            (a * 1000.0).round() / 1000.0
        };
        format!("rgba({}, {}, {}, {})", c.r, c.g, c.b, number(a))
    }
}

/// A step of the same kind that does nothing.
fn nothing(m: &Move) -> Move {
    let zero = Size::Px(0.0);
    match m {
        Move::Translate(..) => Move::Translate(zero.clone(), zero, 0.0),
        Move::Scale(..) => Move::Scale(1.0, 1.0, 1.0),
        Move::Rotate(axis, _) => Move::Rotate(*axis, 0.0),
        Move::Skew(..) => Move::Skew(0.0, 0.0),
        Move::Matrix(_) => Move::Matrix(Matrix::ONE),
        Move::Perspective(_) => Move::Perspective(None),
    }
}

fn mix_move(a: &Move, b: &Move, t: f64) -> Option<Move> {
    Some(match (a, b) {
        (Move::Translate(x, y, z), Move::Translate(p, q, r)) => {
            Move::Translate(mix_size(x, p, t), mix_size(y, q, t), blend(*z, *r, t))
        }
        (Move::Scale(x, y, z), Move::Scale(p, q, r)) => {
            Move::Scale(blend(*x, *p, t), blend(*y, *q, t), blend(*z, *r, t))
        }
        (Move::Rotate(x, a), Move::Rotate(y, b)) => {
            let (x, y) = (unit(*x), unit(*y));
            let near = x.iter().zip(&y).all(|(p, q)| (p - q).abs() < 1e-5);
            if near || *b == 0.0 {
                Move::Rotate(x, blend(*a, *b, t))
            } else if *a == 0.0 {
                Move::Rotate(y, blend(*a, *b, t))
            } else {
                let q = between(turning(x, *a), turning(y, *b), t);
                let (axis, angle) = turned(q);
                Move::Rotate(axis, angle)
            }
        }
        (Move::Skew(x, y), Move::Skew(p, q)) => Move::Skew(blend(*x, *p, t), blend(*y, *q, t)),
        (Move::Perspective(a), Move::Perspective(b)) => {
            // Between how strong they are, not how far away.
            let k = |d: &Option<f32>| d.map_or(0.0, |d| 1.0 / d.max(1.0));
            let v = blend(k(a), k(b), t);
            Move::Perspective((v > 0.0).then(|| 1.0 / v))
        }
        (Move::Rotate(..) | Move::Matrix(_), Move::Rotate(..) | Move::Matrix(_)) => {
            Move::Matrix(mix_matrix(&a.matrix(0.0, 0.0), &b.matrix(0.0, 0.0), t)?)
        }
        _ => return None,
    })
}

fn mix_transforms(a: &str, b: &str, t: f64) -> Option<String> {
    let (mut x, mut y) = (
        visual::parse_transform(a, EM)?,
        visual::parse_transform(b, EM)?,
    );
    if x.is_empty() && y.is_empty() {
        return Some("none".into());
    }
    for i in 0..x.len().max(y.len()) {
        if i >= x.len() {
            x.push(nothing(&y[i]));
        } else if i >= y.len() {
            y.push(nothing(&x[i]));
        }
    }
    let mut out = Vec::new();
    for i in 0..x.len() {
        match mix_move(&x[i], &y[i], t) {
            Some(m) => out.push(m),
            None => {
                // The rest together, as matrices.
                let all = |l: &[Move]| {
                    l.iter()
                        .fold(Matrix::ONE, |m, s| m.times(&s.matrix(0.0, 0.0)))
                };
                out.push(Move::Matrix(mix_matrix(&all(&x[i..]), &all(&y[i..]), t)?));
                break;
            }
        }
    }
    Some(out.iter().map(Move::css).collect::<Vec<_>>().join(" "))
}

/// An axis of length 1.
fn unit(a: [f32; 3]) -> [f32; 3] {
    let len = a.iter().map(|v| v * v).sum::<f32>().sqrt();
    if len == 0.0 || (len - 1.0).abs() < 1e-6 {
        a
    } else {
        a.map(|v| v / len)
    }
}

/// A turn in space: x, y, z and w of a quaternion.
type Turn = [f64; 4];

fn turning(axis: [f32; 3], deg: f32) -> Turn {
    let (s, c) = (f64::from(deg).to_radians() / 2.0).sin_cos();
    let [x, y, z] = axis.map(f64::from);
    [x * s, y * s, z * s, c]
}

/// The axis and the angle in degrees.
fn turned(q: Turn) -> ([f32; 3], f32) {
    let s = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt();
    if s < 1e-9 {
        return ([0.0, 0.0, 1.0], 0.0);
    }
    let deg = 2.0 * s.atan2(q[3]).to_degrees();
    ([q[0] / s, q[1] / s, q[2] / s].map(|v| v as f32), deg as f32)
}

/// First `b`, then `a`.
fn after(a: Turn, b: Turn) -> Turn {
    let ([ax, ay, az, aw], [bx, by, bz, bw]) = (a, b);
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

fn between(a: Turn, b: Turn, t: f64) -> Turn {
    let product = a.iter().zip(&b).map(|(x, y)| x * y).sum::<f64>();
    let product = product.clamp(-1.0, 1.0);
    if product.abs() >= 1.0 - 1e-12 {
        return a;
    }
    let theta = product.acos();
    let w = (t * theta).sin() / (1.0 - product * product).sqrt();
    let k = (t * theta).cos() - product * w;
    std::array::from_fn(|i| a[i] * k + b[i] * w)
}

/// A matrix taken apart: moved, sized, slanted, seen from and turned (CSS
/// Transforms 2, 12.1).
#[derive(Clone, Copy)]
struct Parts {
    shift: [f64; 3],
    scale: [f64; 3],
    skew: [f64; 3],
    view: [f64; 4],
    turn: Turn,
}

fn apart(m: &Matrix) -> Option<Parts> {
    let v = m.0.map(f64::from);
    if v[15] == 0.0 {
        return None;
    }
    let v = v.map(|x| x / v[15]);
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let mut row = [[v[0], v[1], v[2]], [v[4], v[5], v[6]], [v[8], v[9], v[10]]];
    let det = dot(row[0], cross(row[1], row[2]));
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let shift = [v[12], v[13], v[14]];
    let mut view = [v[3], v[7], v[11], 1.0];
    if view[..3] != [0.0; 3] {
        // Solve p · M = (m03, m13, m23, 1), M without its perspective.
        let inv = [
            cross(row[1], row[2]),
            cross(row[2], row[0]),
            cross(row[0], row[1]),
        ];
        let p: [f64; 3] =
            std::array::from_fn(|i| (0..3).map(|k| inv[k][i] * view[k]).sum::<f64>() / det);
        view = [p[0], p[1], p[2], 1.0 - dot(p, shift)];
    }
    let comb =
        |a: [f64; 3], b: [f64; 3], k: f64| -> [f64; 3] { std::array::from_fn(|i| a[i] + b[i] * k) };
    let mut scale = [0.0; 3];
    let mut skew = [0.0; 3];
    scale[0] = dot(row[0], row[0]).sqrt();
    row[0] = row[0].map(|x| x / scale[0]);
    skew[0] = dot(row[0], row[1]);
    row[1] = comb(row[1], row[0], -skew[0]);
    scale[1] = dot(row[1], row[1]).sqrt();
    row[1] = row[1].map(|x| x / scale[1]);
    skew[0] /= scale[1];
    skew[1] = dot(row[0], row[2]);
    row[2] = comb(row[2], row[0], -skew[1]);
    skew[2] = dot(row[1], row[2]);
    row[2] = comb(row[2], row[1], -skew[2]);
    scale[2] = dot(row[2], row[2]).sqrt();
    row[2] = row[2].map(|x| x / scale[2]);
    skew[1] /= scale[2];
    skew[2] /= scale[2];
    if dot(row[0], cross(row[1], row[2])) < 0.0 {
        scale = scale.map(|x| -x);
        row = row.map(|r| r.map(|x| -x));
    }
    let r = row;
    let half = |v: f64| 0.5 * v.max(0.0).sqrt();
    let mut turn = [
        half(1.0 + r[0][0] - r[1][1] - r[2][2]),
        half(1.0 - r[0][0] + r[1][1] - r[2][2]),
        half(1.0 - r[0][0] - r[1][1] + r[2][2]),
        half(1.0 + r[0][0] + r[1][1] + r[2][2]),
    ];
    if r[1][2] < r[2][1] {
        turn[0] = -turn[0];
    }
    if r[2][0] < r[0][2] {
        turn[1] = -turn[1];
    }
    if r[0][1] < r[1][0] {
        turn[2] = -turn[2];
    }
    Some(Parts {
        shift,
        scale,
        skew,
        view,
        turn,
    })
}

fn together(p: &Parts) -> Matrix {
    let mul = |a: &[f64; 16], b: &[f64; 16]| -> [f64; 16] {
        std::array::from_fn(|i| {
            let (c, r) = (i / 4, i % 4);
            (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum()
        })
    };
    let one: [f64; 16] = std::array::from_fn(|i| if i % 5 == 0 { 1.0 } else { 0.0 });
    let mut m = one;
    [m[3], m[7], m[11], m[15]] = p.view;
    let mut s = one;
    [s[12], s[13], s[14]] = p.shift;
    m = mul(&m, &s);
    let [x, y, z, w] = p.turn;
    let mut r = one;
    (r[0], r[1], r[2]) = (
        1.0 - 2.0 * (y * y + z * z),
        2.0 * (x * y + z * w),
        2.0 * (x * z - y * w),
    );
    (r[4], r[5], r[6]) = (
        2.0 * (x * y - z * w),
        1.0 - 2.0 * (x * x + z * z),
        2.0 * (y * z + x * w),
    );
    (r[8], r[9], r[10]) = (
        2.0 * (x * z + y * w),
        2.0 * (y * z - x * w),
        1.0 - 2.0 * (x * x + y * y),
    );
    m = mul(&m, &r);
    let mut k = one;
    (k[4], k[8], k[9]) = (p.skew[0], p.skew[1], p.skew[2]);
    m = mul(&m, &k);
    for (i, s) in p.scale.iter().enumerate() {
        for v in &mut m[i * 4..i * 4 + 4] {
            *v *= s;
        }
    }
    // What went back and forth between angles isn't quite what it was.
    Matrix(m.map(|v| {
        let r = (v * 1e9).round() / 1e9;
        (if r == 0.0 { 0.0 } else { r }) as f32
    }))
}

fn mix_matrix(a: &Matrix, b: &Matrix, t: f64) -> Option<Matrix> {
    let (x, y) = (apart(a)?, apart(b)?);
    let go = |p: f64, q: f64| p * (1.0 - t) + q * t;
    Some(together(&Parts {
        shift: std::array::from_fn(|i| go(x.shift[i], y.shift[i])),
        scale: std::array::from_fn(|i| go(x.scale[i], y.scale[i])),
        skew: std::array::from_fn(|i| go(x.skew[i], y.skew[i])),
        view: std::array::from_fn(|i| go(x.view[i], y.view[i])),
        turn: between(x.turn, y.turn, t),
    }))
}

/// As far again from doing nothing: `a` and `b` accumulated.
fn add_matrix(a: &Matrix, b: &Matrix) -> Option<Matrix> {
    let (x, y) = (apart(a)?, apart(b)?);
    let one = |p: f64, q: f64| p + q - 1.0;
    Some(together(&Parts {
        shift: std::array::from_fn(|i| x.shift[i] + y.shift[i]),
        scale: std::array::from_fn(|i| one(x.scale[i], y.scale[i])),
        skew: std::array::from_fn(|i| x.skew[i] + y.skew[i]),
        view: std::array::from_fn(|i| match i {
            3 => one(x.view[3], y.view[3]),
            _ => x.view[i] + y.view[i],
        }),
        turn: after(x.turn, y.turn),
    }))
}

fn mix_single(property: &str, a: &str, b: &str, t: f64) -> Option<String> {
    if a == "none" && b == "none" {
        return Some("none".into());
    }
    let read = |v: &str| match v {
        "none" => Some(None),
        _ => visual::single_move(property, v, EM).map(Some),
    };
    let (x, y) = (read(a)?, read(b)?);
    let x1 = x.clone().or_else(|| y.as_ref().map(nothing))?;
    let y1 = y.or_else(|| x.as_ref().map(nothing))?;
    single_text(property, &mix_move(&x1, &y1, t)?)
}

/// `translate`, `scale` or `rotate` as text.
fn single_text(property: &str, m: &Move) -> Option<String> {
    let p = Property::from_name(property)?;
    let text = match m {
        Move::Translate(x, y, z) => format!("{} {} {}px", size_css(x), size_css(y), number(*z)),
        Move::Scale(x, y, z) => format!("{} {} {}", number(*x), number(*y), number(*z)),
        Move::Rotate([x, y, z], a) => {
            let (x, y, z) = (number(*x), number(*y), number(*z));
            format!("{x} {y} {z} {}deg", number(*a))
        }
        _ => return None,
    };
    visual::canonical(p, &text, &text, EM)
}

fn mix_filters(a: &str, b: &str, t: f64) -> Option<String> {
    let (x, y) = (visual::parse_filter(a, EM)?, visual::parse_filter(b, EM)?);
    let none = |f: &Filter| match f {
        Filter::Blur(_) => Filter::Blur(0.0),
        Filter::Brightness(_) => Filter::Brightness(1.0),
        Filter::Contrast(_) => Filter::Contrast(1.0),
        Filter::Grayscale(_) => Filter::Grayscale(0.0),
        Filter::HueRotate(_) => Filter::HueRotate(0.0),
        Filter::Invert(_) => Filter::Invert(0.0),
        Filter::Opacity(_) => Filter::Opacity(1.0),
        Filter::Saturate(_) => Filter::Saturate(1.0),
        Filter::Sepia(_) => Filter::Sepia(0.0),
        Filter::Url(u) => Filter::Url(u.clone()),
        Filter::DropShadow { .. } => Filter::DropShadow {
            dx: 0.0,
            dy: 0.0,
            blur: 0.0,
            color: Color::TRANSPARENT,
        },
    };
    if x.iter().chain(&y).any(|f| matches!(f, Filter::Url(_))) {
        return None;
    }
    let mut out = Vec::new();
    for i in 0..x.len().max(y.len()) {
        let p = x.get(i).cloned().or_else(|| y.get(i).map(none))?;
        let q = y.get(i).cloned().or_else(|| x.get(i).map(none))?;
        let up = |a: f32, b: f32| blend(a, b, t).max(0.0);
        let to_one = |a: f32, b: f32| blend(a, b, t).clamp(0.0, 1.0);
        out.push(match (p, q) {
            (Filter::Blur(a), Filter::Blur(b)) => Filter::Blur(up(a, b)),
            (Filter::Brightness(a), Filter::Brightness(b)) => Filter::Brightness(up(a, b)),
            (Filter::Contrast(a), Filter::Contrast(b)) => Filter::Contrast(up(a, b)),
            (Filter::Grayscale(a), Filter::Grayscale(b)) => Filter::Grayscale(to_one(a, b)),
            (Filter::HueRotate(a), Filter::HueRotate(b)) => Filter::HueRotate(blend(a, b, t)),
            (Filter::Invert(a), Filter::Invert(b)) => Filter::Invert(to_one(a, b)),
            (Filter::Opacity(a), Filter::Opacity(b)) => Filter::Opacity(to_one(a, b)),
            (Filter::Saturate(a), Filter::Saturate(b)) => Filter::Saturate(up(a, b)),
            (Filter::Sepia(a), Filter::Sepia(b)) => Filter::Sepia(to_one(a, b)),
            (
                Filter::DropShadow {
                    dx,
                    dy,
                    blur,
                    color,
                },
                Filter::DropShadow {
                    dx: x,
                    dy: y,
                    blur: r,
                    color: c,
                },
            ) => Filter::DropShadow {
                dx: blend(dx, x, t),
                dy: blend(dy, y, t),
                blur: up(blur, r),
                color: mix_color(color, c, t),
            },
            _ => return None,
        });
    }
    if out.is_empty() {
        return Some("none".into());
    }
    Some(out.iter().map(Filter::css).collect::<Vec<_>>().join(" "))
}

fn mix_shadows(a: &str, b: &str, t: f64, text: bool) -> Option<String> {
    let read = |v: &str| match v {
        "none" => Some(Vec::new()),
        _ => crate::style::effects::parse_shadows(v, Color::BLACK, 16.0, 16.0),
    };
    let (x, y) = (read(a)?, read(b)?);
    if x.is_empty() && y.is_empty() {
        return Some("none".into());
    }
    let mut out = Vec::new();
    for i in 0..x.len().max(y.len()) {
        let none = |s: &Shadow| Shadow {
            dx: 0.0,
            dy: 0.0,
            blur: 0.0,
            spread: 0.0,
            color: Color::TRANSPARENT,
            inset: s.inset,
        };
        let p = x.get(i).copied().or_else(|| y.get(i).map(none))?;
        let q = y.get(i).copied().or_else(|| x.get(i).map(none))?;
        if p.inset != q.inset {
            return None;
        }
        out.push(Shadow {
            dx: blend(p.dx, q.dx, t),
            dy: blend(p.dy, q.dy, t),
            blur: blend(p.blur, q.blur, t).max(0.0),
            spread: blend(p.spread, q.spread, t),
            color: mix_color(p.color, q.color, t),
            inset: p.inset,
        });
    }
    Some(shadows_css(&out, text))
}

fn shadows_css(all: &[Shadow], text: bool) -> String {
    let one = |s: &Shadow| {
        let n = |v: f32| format!("{}px", number(v));
        let mut t = format!(
            "{} {} {} {}",
            color_css(s.color),
            n(s.dx),
            n(s.dy),
            n(s.blur)
        );
        if !text {
            t += &format!(" {}", n(s.spread));
        }
        if s.inset {
            t += " inset";
        }
        t
    };
    if all.is_empty() {
        return "none".into();
    }
    all.iter().map(one).collect::<Vec<_>>().join(", ")
}

fn add_size(a: &Size, b: &Size) -> Size {
    let (Some(x), Some(y)) = (parts(a), parts(b)) else {
        return Size::from_math(a.to_math().plus(b.to_math()));
    };
    match (x.0 + y.0, x.1 + y.1) {
        (0.0, v) => Size::Px(v),
        (p, 0.0) => Size::Percent(p),
        (p, v) => Size::Calc(p, v),
    }
}

fn add_colors(p: Color, q: Color) -> Color {
    let add = |a: u8, b: u8| a.saturating_add(b);
    Color {
        r: add(p.r, q.r),
        g: add(p.g, q.g),
        b: add(p.b, q.b),
        a: add(p.a, q.a),
    }
}

/// Lists of values, one by one.
fn add_text(a: &str, b: &str) -> Option<String> {
    let one = |x: &String, y: &String| -> Option<String> {
        if let (Ok(p), Ok(q)) = (x.parse::<f32>(), y.parse::<f32>()) {
            return Some(number(p + q));
        }
        if let (Some(p), Some(q)) = (parse_color(x), parse_color(y)) {
            return Some(color_css(add_colors(p, q)));
        }
        let (p, q) = (visual::size(x, EM)?, visual::size(y, EM)?);
        Some(size_css(&add_size(&p, &q)))
    };
    let (la, lb) = (split_components(a), split_components(b));
    if la.len() != lb.len() {
        return None;
    }
    let l: Vec<String> = la
        .iter()
        .zip(&lb)
        .map(|(x, y)| one(x, y))
        .collect::<Option<_>>()?;
    Some(l.join(" "))
}

/// Two steps of the same kind as one.
fn add_moves(a: &Move, b: &Move) -> Option<Move> {
    Some(match (a, b) {
        (Move::Translate(a0, a1, a2), Move::Translate(b0, b1, b2)) => {
            Move::Translate(add_size(a0, b0), add_size(a1, b1), a2 + b2)
        }
        (Move::Scale(a0, a1, a2), Move::Scale(b0, b1, b2)) => {
            Move::Scale(a0 + b0 - 1.0, a1 + b1 - 1.0, a2 + b2 - 1.0)
        }
        (Move::Rotate(x, a), Move::Rotate(y, b)) => {
            let (x, y) = (unit(*x), unit(*y));
            if x == y || *b == 0.0 {
                Move::Rotate(x, a + b)
            } else if *a == 0.0 {
                Move::Rotate(y, *b)
            } else {
                let (axis, deg) = turned(after(turning(x, *a), turning(y, *b)));
                Move::Rotate(axis, deg)
            }
        }
        (Move::Skew(a, b), Move::Skew(c, d)) => Move::Skew(a + c, b + d),
        (Move::Perspective(a), Move::Perspective(b)) => {
            let k = |d: &Option<f32>| d.map_or(0.0, |d| 1.0 / d.max(1.0));
            let v = k(a) + k(b);
            Move::Perspective((v > 0.0).then(|| 1.0 / v))
        }
        (Move::Matrix(a), Move::Matrix(b)) => Move::Matrix(add_matrix(a, b)?),
        _ => return None,
    })
}

fn add_filters(a: &Filter, b: &Filter) -> Option<Filter> {
    use Filter as F;
    let most = |v: f32| v.clamp(0.0, 1.0);
    let one = |a: f32, b: f32| (a + b - 1.0).max(0.0);
    Some(match (a, b) {
        (F::Blur(a), F::Blur(b)) => F::Blur(a + b),
        (F::Brightness(a), F::Brightness(b)) => F::Brightness(one(*a, *b)),
        (F::Contrast(a), F::Contrast(b)) => F::Contrast(one(*a, *b)),
        (F::Saturate(a), F::Saturate(b)) => F::Saturate(one(*a, *b)),
        (F::Opacity(a), F::Opacity(b)) => F::Opacity(most(a + b - 1.0)),
        (F::Grayscale(a), F::Grayscale(b)) => F::Grayscale(most(a + b)),
        (F::Invert(a), F::Invert(b)) => F::Invert(most(a + b)),
        (F::Sepia(a), F::Sepia(b)) => F::Sepia(most(a + b)),
        (F::HueRotate(a), F::HueRotate(b)) => F::HueRotate(a + b),
        (
            F::DropShadow {
                dx,
                dy,
                blur,
                color,
            },
            F::DropShadow {
                dx: x,
                dy: y,
                blur: r,
                color: c,
            },
        ) => F::DropShadow {
            dx: dx + x,
            dy: dy + y,
            blur: blur + r,
            color: add_colors(*color, *c),
        },
        _ => return None,
    })
}

/// `v` on top of `under`, as `add` or `accumulate` has it.
fn join(property: &str, under: &str, v: &str, how: Composite) -> String {
    let both = |sep: &str| match (under, v) {
        ("none", v) => v.to_string(),
        (u, "none") => u.to_string(),
        (u, v) => format!("{u}{sep}{v}"),
    };
    let done = match property {
        "transform" | "filter" | "backdrop-filter" if how == Composite::Add => Some(both(" ")),
        "box-shadow" | "text-shadow" if how == Composite::Add => Some(both(", ")),
        "box-shadow" | "text-shadow" => (|| {
            let read = |t: &str| crate::style::effects::parse_shadows(t, Color::BLACK, 16.0, 16.0);
            let (x, y) = (read(under)?, read(v)?);
            let mut all = Vec::new();
            for i in 0..x.len().max(y.len()) {
                all.push(match (x.get(i), y.get(i)) {
                    (Some(a), Some(b)) if a.inset == b.inset => Shadow {
                        dx: a.dx + b.dx,
                        dy: a.dy + b.dy,
                        blur: a.blur + b.blur,
                        spread: a.spread + b.spread,
                        color: add_colors(a.color, b.color),
                        inset: a.inset,
                    },
                    (Some(_), Some(_)) => return None,
                    (Some(a), None) | (None, Some(a)) => *a,
                    (None, None) => break,
                });
            }
            Some(shadows_css(&all, property == "text-shadow"))
        })(),
        "filter" | "backdrop-filter" => (|| {
            let (x, y) = (
                visual::parse_filter(under, EM)?,
                visual::parse_filter(v, EM)?,
            );
            let mut all = Vec::new();
            for i in 0..x.len().max(y.len()) {
                all.push(match (x.get(i), y.get(i)) {
                    (Some(a), Some(b)) => add_filters(a, b)?,
                    (Some(a), None) | (None, Some(a)) => a.clone(),
                    (None, None) => break,
                });
            }
            let l: Vec<String> = all.iter().map(Filter::css).collect();
            Some(if l.is_empty() {
                "none".into()
            } else {
                l.join(" ")
            })
        })(),
        "transform" => (|| {
            let (x, y) = (
                visual::parse_transform(under, EM)?,
                visual::parse_transform(v, EM)?,
            );
            let mut out = Vec::new();
            for i in 0..x.len().max(y.len()) {
                match (x.get(i), y.get(i)) {
                    (Some(a), Some(b)) => match add_moves(a, b) {
                        Some(m) => out.push(m),
                        None => {
                            // The rest together, as matrices.
                            let all = |l: &[Move]| {
                                l.iter()
                                    .fold(Matrix::ONE, |m, s| m.times(&s.matrix(0.0, 0.0)))
                            };
                            out.push(Move::Matrix(add_matrix(&all(&x[i..]), &all(&y[i..]))?));
                            break;
                        }
                    },
                    (Some(a), None) | (None, Some(a)) => out.push(a.clone()),
                    (None, None) => break,
                }
            }
            Some(if out.is_empty() {
                "none".into()
            } else {
                out.iter().map(Move::css).collect::<Vec<_>>().join(" ")
            })
        })(),
        "translate" | "scale" | "rotate" => (|| {
            if under == "none" || v == "none" {
                return Some(both(""));
            }
            let (x, y) = (
                visual::single_move(property, under, EM)?,
                visual::single_move(property, v, EM)?,
            );
            let m = match (&x, &y) {
                // One after the other, not as far again.
                (Move::Scale(a, b, c), Move::Scale(p, q, r)) if how == Composite::Add => {
                    Move::Scale(a * p, b * q, c * r)
                }
                _ => add_moves(&x, &y)?,
            };
            single_text(property, &m)
        })(),
        "transform-origin" | "perspective-origin" => {
            let (a, b) = (split_components(under), split_components(v));
            let n = a.len().max(b.len());
            let fill = |mut l: Vec<String>| {
                l.resize(n, "0px".into());
                l.join(" ")
            };
            add_text(&fill(a), &fill(b))
        }
        _ => add_text(under, v),
    };
    done.unwrap_or_else(|| v.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_that_wait_for_layout_move_too() {
        let half = mix_one("10px", "min(100px, 50%)", 0.5).unwrap();
        assert_eq!(half, "calc(0.5 * min(100px, 50%) + 5px)");
        let s = visual::size(&half, EM).unwrap();
        assert_eq!(
            (s.resolve(400.0), s.resolve(100.0)),
            (Some(55.0), Some(30.0))
        );
        assert_eq!(
            add_text("10px", "min(100px, 50%)").unwrap(),
            "calc(min(100px, 50%) + 10px)"
        );
    }

    #[test]
    fn easing() {
        let e = Easing::parse("ease-in-out").unwrap();
        assert!((e.at(0.5, false) - 0.5).abs() < 1e-9);
        assert_eq!(e.at(0.0, false), 0.0);
        assert_eq!(e.at(1.0, false), 1.0);
        let s = Easing::parse("steps(2, start)").unwrap();
        assert_eq!(
            [0.0, 0.4, 0.5, 1.0].map(|x| s.at(x, false)),
            [0.5, 0.5, 1.0, 1.0]
        );
        assert_eq!(s.at(0.0, true), 0.0);
        let n = Easing::parse("steps(3, jump-none)").unwrap();
        assert_eq!([0.0, 0.4, 0.9].map(|x| n.at(x, false)), [0.0, 0.5, 1.0]);
        let l = Easing::parse("linear(0, 0.25 75%, 1)").unwrap();
        assert!((l.at(0.375, false) - 0.125).abs() < 1e-9);
        assert!((l.at(0.875, false) - 0.625).abs() < 1e-9);
        for bad in [
            "cubic-bezier(2,0,0,0)",
            "steps(0)",
            "steps(1, jump-none)",
            "foo",
            "linear()",
        ] {
            assert!(Easing::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn rounds_and_ends() {
        let t = Timing {
            delay: 100.0,
            duration: 200.0,
            iterations: 2.5,
            direction: Direction::Alternate,
            fill: Fill {
                back: true,
                forth: true,
            },
            ..Timing::default()
        };
        let at = |ms: f64| t.at(Some(ms), false);
        assert_eq!(
            (at(0.0).phase, at(0.0).progress),
            (Phase::Before, Some(0.0))
        );
        assert_eq!(at(200.0).progress, Some(0.5));
        assert_eq!((at(350.0).progress, at(350.0).iteration), (Some(0.75), 1.0));
        assert_eq!(
            (at(900.0).phase, at(900.0).progress),
            (Phase::After, Some(0.5))
        );
        assert_eq!(t.end(), 600.0);
        assert_eq!(t.at(None, false).progress, None);
    }

    #[test]
    fn values_between() {
        let m = |p: &str, a: &str, b: &str| mix(p, a, b, 0.5).unwrap_or("-".into());
        assert_eq!(m("width", "10px", "50%"), "calc(25% + 5px)");
        assert_eq!(
            m("color", "#ff0000", "rgba(0, 0, 255, 0)"),
            "rgba(255, 0, 0, 0.5)"
        );
        assert_eq!(
            m("transform", "none", "translate(10px, 20px) rotate(90deg)"),
            "translate(5px, 10px) rotate(45deg)"
        );
        assert_eq!(
            m("transform", "rotate(0deg)", "matrix(-1, 0, 0, -1, 0, 0)")
                .chars()
                .take(9)
                .collect::<String>(),
            "matrix(0,"
        );
        assert_eq!(m("scale", "none", "3"), "2");
        assert_eq!(m("filter", "none", "blur(4px)"), "blur(2px)");
        assert_eq!(
            m(
                "clip-path",
                "circle(10px at 0px 0px)",
                "circle(20px at 10px 50%)"
            ),
            "circle(15px at 5px 25%)"
        );
        assert_eq!(m("z-index", "1", "4"), "3");
        assert_eq!(m("width", "auto", "5px"), "-");
        assert_eq!(m("visibility", "hidden", "visible"), "visible");
        assert_eq!(mix("opacity", "0", "1", 1.5).unwrap(), "1.5");
        assert_eq!(mix("width", "10px", "0px", 1.5).unwrap(), "0px");
    }

    struct Plain;
    impl Compute for Plain {
        fn computed(&self, _: &str, v: &str) -> Option<String> {
            Some(v.into())
        }
        fn under(&self, p: &str) -> String {
            if p == "opacity" { "1" } else { "10px" }.into()
        }
    }

    fn frames(of: &[(f64, &str, &str)]) -> Arc<Vec<Keyframe>> {
        let one = |(o, n, v): &(f64, &str, &str)| Keyframe {
            offset: *o,
            easing: Easing::Linear,
            composite: None,
            values: vec![(n.to_string(), v.to_string())],
        };
        Arc::new(of.iter().map(one).collect())
    }

    #[test]
    fn an_animation_begins_goes_round_and_ends() {
        let mut m = Inner::default();
        let node = NodeId(1);
        let w = [Wanted {
            name: "fade".into(),
            timing: Timing {
                duration: 100.0,
                iterations: 2.0,
                ..Timing::default()
            },
            paused: false,
            composite: Composite::Replace,
        }];
        // From what it is without the animation to 0.
        let f = frames(&[(1.0, "opacity", "0")]);
        m.css(node, &w, &|_| Some(f.clone()));
        assert!(m.tick(0.0));
        assert_eq!(m.values(node, &Plain), [("opacity".into(), "1".into())]);
        m.tick(25.0);
        assert_eq!(m.values(node, &Plain)[0].1, "0.75");
        m.tick(150.0);
        m.tick(200.0);
        assert!(m.values(node, &Plain).is_empty() && !m.runs());
        let kinds: Vec<_> = m
            .take_notices()
            .iter()
            .map(|n| (n.kind, n.elapsed))
            .collect();
        assert_eq!(
            kinds,
            [
                ("animationstart", 0.0),
                ("animationiteration", 0.1),
                ("animationend", 0.2)
            ]
        );
        m.css(node, &[], &|_| None);
        assert!(m.anims.is_empty() && m.take_notices().is_empty());
    }

    #[test]
    fn a_transition_turned_around_takes_less_time() {
        let mut m = Inner::default();
        let node = NodeId(1);
        m.tick(0.0);
        let go = |m: &mut Inner, a: &str, b: &str| {
            m.transition(node, "width", a, b, (0.0, 1000.0), Easing::Linear, false)
        };
        go(&mut m, "0px", "100px");
        // It begins with the first frame it is seen in.
        m.tick(0.0);
        m.tick(250.0);
        assert_eq!(m.values(node, &Plain)[0].1, "25px");
        go(&mut m, "100px", "0px");
        m.tick(250.0);
        let a = m.anims.values().next().unwrap();
        assert_eq!((a.timing.duration, m.anims.len()), (250.0, 1));
        assert_eq!(m.values(node, &Plain)[0].1, "25px");
        m.tick(375.0);
        assert_eq!(m.values(node, &Plain)[0].1, "12.5px");
        m.tick(600.0);
        assert!(m.anims.is_empty());
        let kinds: Vec<_> = m.take_notices().iter().map(|n| n.kind).collect();
        assert_eq!(kinds.iter().filter(|k| **k == "transitionend").count(), 1);
        assert_eq!(
            kinds.iter().filter(|k| **k == "transitioncancel").count(),
            1
        );
    }
}
