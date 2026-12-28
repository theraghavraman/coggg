//! Where the cascade and [`crate::animate`] meet: which animations and
//! transitions an element's style asks for, and the values they give it.

use super::visual::{commas, time};
use super::{computed_text, Cascade, ComputedStyle, Display, NodeStyle, Overlay, Property};
use crate::animate::{Composite, Compute, Direction, Easing, Fill, Keyframe, Timing, Wanted};
use crate::css::KeyframesRule;
use crate::dom::{Document, NodeId};

/// A `@keyframes` rule as steps in order, those at the same place together.
pub(super) fn keyframes(rule: &KeyframesRule) -> Vec<Keyframe> {
    let mut out: Vec<Keyframe> = Vec::new();
    for (offsets, declarations) in &rule.frames {
        let mut easing = Easing::EASE;
        let mut timed = false;
        let mut composite = None;
        let mut values = Vec::new();
        for d in declarations {
            match d.property.as_str() {
                "animation-timing-function" => {
                    if let Some(e) = Easing::parse(&d.value) {
                        easing = e;
                        timed = true;
                    }
                }
                "animation-composition" => composite = composite_of(&d.value),
                _ => {
                    values.retain(|(n, _): &(String, String)| *n != d.property);
                    values.push((d.property.clone(), d.value.clone()));
                }
            }
        }
        for o in offsets {
            // Later rules for the same place win over earlier ones.
            let same = out.iter_mut().find(|k| {
                k.offset == *o && (!timed || k.easing == easing) && k.composite == composite
            });
            match same {
                Some(k) => {
                    for (n, v) in &values {
                        k.values.retain(|(m, _)| m != n);
                        k.values.push((n.clone(), v.clone()));
                    }
                }
                None => out.push(Keyframe {
                    offset: *o,
                    // A mark for "the element's own", put in by `follow`.
                    easing: if timed { easing.clone() } else { OWN },
                    composite,
                    values: values.clone(),
                }),
            }
        }
    }
    out.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    out
}

/// Stands for the element's `animation-timing-function` in keyframes that
/// don't say anything themselves: no page can write it.
const OWN: Easing = Easing::Points(Vec::new());

fn composite_of(t: &str) -> Option<Composite> {
    Some(match t.trim().to_ascii_lowercase().as_str() {
        "replace" => Composite::Replace,
        "add" => Composite::Add,
        "accumulate" => Composite::Accumulate,
        _ => return None,
    })
}

/// The `i`th entry of a list property, which begins again at its end.
fn nth(cs: &ComputedStyle, p: Property, i: usize) -> String {
    let t = cs.drawn_text(p).unwrap_or(p.initial_text());
    let l = commas(t);
    l[i % l.len()].to_string()
}

fn ms(t: &str) -> f64 {
    time(t).unwrap_or(0.0) * 1000.0
}

/// The animations that `animation-name` and its kin ask for.
fn wanted(cs: &ComputedStyle) -> Vec<(Wanted, Easing)> {
    use Property as P;
    let Some(names) = cs.drawn_text(P::AnimationName) else {
        return Vec::new();
    };
    commas(names)
        .into_iter()
        .enumerate()
        .map(|(i, name)| {
            let get = |p| nth(cs, p, i);
            let fill = get(P::AnimationFillMode);
            let count = get(P::AnimationIterationCount);
            let easing = Easing::parse(&get(P::AnimationTimingFunction)).unwrap_or(Easing::EASE);
            let timing = Timing {
                delay: ms(&get(P::AnimationDelay)),
                duration: ms(&get(P::AnimationDuration)),
                iterations: if count == "infinite" {
                    f64::INFINITY
                } else {
                    count.parse().unwrap_or(1.0)
                },
                direction: match get(P::AnimationDirection).as_str() {
                    "reverse" => Direction::Reverse,
                    "alternate" => Direction::Alternate,
                    "alternate-reverse" => Direction::AlternateReverse,
                    _ => Direction::Normal,
                },
                fill: Fill {
                    back: matches!(fill.as_str(), "backwards" | "both"),
                    forth: matches!(fill.as_str(), "forwards" | "both"),
                },
                // The style's timing function is that of each step.
                ..Timing::default()
            };
            let w = Wanted {
                name: name.trim_matches(['"', '\'']).to_string(),
                timing,
                paused: get(P::AnimationPlayState) == "paused",
                composite: composite_of(&get(P::AnimationComposition)).unwrap_or_default(),
            };
            (w, easing)
        })
        .collect()
}

/// Begin, change and end the element's animations by its new style.
pub(super) fn follow(
    cascade: &Cascade,
    doc: &Document,
    id: NodeId,
    cs: &ComputedStyle,
    old: Option<&NodeStyle>,
    up: &super::Up,
) {
    if cs.display == Display::None {
        return;
    }
    let names = wanted(cs);
    let had = {
        let motion = doc.motion.lock();
        !motion.anims.is_empty() && !motion.of(id).is_empty()
    };
    if (had || !names.is_empty()) && in_nothing(doc, id, up) {
        // What isn't shown doesn't move, and stops if it did.
        doc.motion.lock().leave(id);
        return;
    }
    if had || !names.is_empty() {
        let list: Vec<Wanted> = names.iter().map(|w| w.0.clone()).collect();
        let frames = |name: &str| {
            let k = cascade.ready.keyframes.get(name)?;
            let easing = names
                .iter()
                .find(|(w, _)| w.name == name)
                .map_or(Easing::EASE, |w| w.1.clone());
            if !k.iter().any(|f| f.easing == OWN) {
                return Some(k.clone());
            }
            let mut own = (**k).clone();
            for f in own.iter_mut().filter(|f| f.easing == OWN) {
                f.easing.clone_from(&easing);
            }
            Some(std::sync::Arc::new(own))
        };
        doc.motion.lock().css(id, &list, &frames);
    }
    transitions(doc, id, cs, old, up);
}

/// Whether something around the element has `display: none`.
pub(super) fn in_nothing(doc: &Document, id: NodeId, up: &super::Up) -> bool {
    let mut at = doc.flat_parent(id);
    while let Some(n) = at {
        if up(n).is_some_and(|s| s.computed.display == Display::None) {
            return true;
        }
        at = doc.flat_parent(n);
    }
    false
}

/// Whether its style asks for animations.
pub(super) fn asks(cs: &ComputedStyle) -> bool {
    cs.drawn_text(Property::AnimationName).is_some()
}

fn transitions(
    doc: &Document,
    id: NodeId,
    cs: &ComputedStyle,
    old: Option<&NodeStyle>,
    up: &super::Up,
) {
    use Property as P;
    let long = cs.drawn_text(P::TransitionDuration).is_some()
        || cs.drawn_text(P::TransitionDelay).is_some();
    let Some(old) = old else { return };
    let before = old.base.as_deref().unwrap_or(&old.computed);
    if before.display == Display::None {
        return;
    }
    let running: Vec<(u64, String, String)> = {
        let motion = doc.motion.lock();
        if motion.anims.is_empty() {
            Vec::new()
        } else {
            motion
                .of(id)
                .into_iter()
                .filter_map(|a| match &a.origin {
                    crate::animate::Origin::Transition { property, to, .. } => {
                        Some((a.id, property.clone(), to.clone()))
                    }
                    _ => None,
                })
                .collect()
        }
    };
    let list = cs
        .drawn_text(P::TransitionProperty)
        .unwrap_or(P::TransitionProperty.initial_text());
    let list: Vec<String> = commas(list).into_iter().map(str::to_string).collect();
    // The last entry that names a property is the one for it.
    let entry = |p: &str| -> Option<usize> {
        list.iter().rposition(|n| {
            n == "all"
                || n == p
                || super::shorthand_longhands(n).is_some_and(|l| l.iter().any(|x| x == p))
        })
    };
    let mut motion = None;
    for (n, p, to) in &running {
        let Some(prop) = P::from_name(p) else {
            continue;
        };
        // One whose property isn't in the list any more, or that now goes
        // somewhere else, at once.
        let now = computed_text(prop, cs);
        let gone = entry(p).is_none() || (!long && now != *to);
        if gone {
            motion.get_or_insert_with(|| doc.motion.lock()).cancel(*n);
        }
    }
    drop(motion);
    if !long || before == cs || in_nothing(doc, id, up) {
        return;
    }
    for p in P::ALL {
        if matches!(
            p,
            P::AnimationName
                | P::AnimationDuration
                | P::AnimationDelay
                | P::AnimationTimingFunction
                | P::AnimationIterationCount
                | P::AnimationDirection
                | P::AnimationFillMode
                | P::AnimationPlayState
                | P::AnimationComposition
                | P::TransitionProperty
                | P::TransitionDuration
                | P::TransitionDelay
                | P::TransitionTimingFunction
                | P::TransitionBehavior
        ) {
            continue;
        }
        let Some(i) = entry(p.name()) else { continue };
        let duration = ms(&nth(cs, P::TransitionDuration, i));
        let delay = ms(&nth(cs, P::TransitionDelay, i));
        let (a, b) = (computed_text(*p, before), computed_text(*p, cs));
        if a == b {
            continue;
        }
        if duration.max(0.0) + delay <= 0.0 {
            // Another value at once: one on its way has nowhere to go.
            if let Some((n, ..)) = running.iter().find(|r| r.1 == p.name() && r.2 != b) {
                doc.motion.lock().cancel(*n);
            }
            continue;
        }
        let easing =
            Easing::parse(&nth(cs, P::TransitionTimingFunction, i)).unwrap_or(Easing::EASE);
        let discrete = nth(cs, P::TransitionBehavior, i) == "allow-discrete";
        doc.motion
            .lock()
            .transition(id, p.name(), &a, &b, (delay, duration), easing, discrete);
    }
}

struct Values<'a> {
    base: &'a NodeStyle,
    parent: &'a ComputedStyle,
    root: f32,
}

impl Compute for Values<'_> {
    fn computed(&self, property: &str, value: &str) -> Option<String> {
        let cs = &self.base.computed;
        let filled;
        let value = if value.contains("var(") {
            filled = super::vars::substitute(value, &self.base.custom)?;
            &filled
        } else {
            value
        };
        if property.starts_with("--") {
            return Some(value.trim().to_string());
        }
        let p = Property::from_name(property)?;
        let mut scratch = (**cs).clone();
        let ctx = super::Ctx {
            parent: self.parent,
            root_font_size: self.root,
        };
        let em = if p == Property::FontSize {
            self.parent.font_size
        } else {
            cs.font_size
        };
        let value = super::vars::resolve_units(
            value,
            &super::vars::UnitCtx {
                em,
                rem: self.root,
                vw: super::DEFAULT_VIEWPORT_WIDTH,
                vh: super::DEFAULT_VIEWPORT_HEIGHT,
                cq: (0.0, 0.0),
            },
        );
        super::apply_value(p, &value, &mut scratch, &ctx, &mut Vec::new())
            .then(|| computed_text(p, &scratch))
    }

    fn under(&self, property: &str) -> String {
        match Property::from_name(property) {
            Some(p) => computed_text(p, &self.base.computed),
            None => self.base.custom.get(property).cloned().unwrap_or_default(),
        }
    }
}

/// What the element's animations make of it now.
pub(super) fn overlay(
    doc: &Document,
    id: NodeId,
    base: &NodeStyle,
    root: f32,
    up: &super::Up,
) -> Overlay {
    let motion = doc.motion.lock();
    if motion.anims.is_empty() {
        return Overlay::default();
    }
    let own = motion.of(id);
    if own.is_empty() {
        return Overlay::default();
    }
    let first: Vec<String> = own
        .iter()
        .filter_map(|a| match &a.origin {
            crate::animate::Origin::Transition { property, .. } => Some(property.clone()),
            _ => None,
        })
        .collect();
    let initial = ComputedStyle::initial();
    let parent = doc.flat_parent(id).and_then(up);
    let with = Values {
        base,
        parent: parent.map_or(&initial, |p| &p.computed),
        root,
    };
    motion
        .values(id, &with)
        .into_iter()
        .map(|(n, v)| {
            let before_all = first.contains(&n);
            (n, (v, before_all))
        })
        .collect()
}
