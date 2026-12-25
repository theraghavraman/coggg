//! What `motion.js` asks of the page's animations, which are the engine's
//! (`coggg_engine::animate`).

use crate::{arg_str, array, host, s, type_err, Host};
use coggg_engine::animate::{
    Anim, Composite, Direction, Easing, Fill, Keyframe, Origin, Phase, Timing,
};
use coggg_engine::css::{expand_shorthand, Declaration};
use coggg_engine::dom::NodeId;
use coggg_engine::style::{accepts, computed_by_name, knows_property, longhands, Probe};

use coggg_js::value::Value;
use coggg_js::vm::{Res, Vm};
use std::sync::Arc;

const WAYS: [Direction; 4] = [
    Direction::Normal,
    Direction::Reverse,
    Direction::Alternate,
    Direction::AlternateReverse,
];
const FILLS: [&str; 4] = ["none", "forwards", "backwards", "both"];
/// Between the parts of keyframes, and between keyframes.
const PART: char = '\u{2}';
const FRAME: char = '\u{1}';

fn list(vm: &mut Vm, v: &Value) -> Res<Vec<f64>> {
    crate::canvas::list(vm, v)
}

fn nothing_if_nan(v: f64) -> Option<f64> {
    (!v.is_nan()).then_some(v)
}

fn or_null(v: Option<f64>) -> Value {
    v.map_or(Value::Null, Value::from)
}

fn timing(n: &[f64], easing: &str) -> Timing {
    let at = |i: usize| n.get(i).copied().unwrap_or(0.0);
    let fill = at(6) as usize;
    Timing {
        delay: at(0),
        end_delay: at(1),
        duration: at(2),
        iterations: at(3),
        iteration_start: at(4),
        direction: WAYS.get(at(5) as usize).copied().unwrap_or_default(),
        fill: Fill {
            back: fill == 2 || fill == 3,
            forth: fill == 1 || fill == 3,
        },
        easing: Easing::parse(easing).unwrap_or(Easing::Linear),
    }
}

fn mix_name(c: Composite) -> &'static str {
    match c {
        Composite::Replace => "replace",
        Composite::Add => "add",
        Composite::Accumulate => "accumulate",
    }
}

fn mix_of(t: &str) -> Option<Composite> {
    Some(match t {
        "replace" => Composite::Replace,
        "add" => Composite::Add,
        "accumulate" => Composite::Accumulate,
        _ => return None,
    })
}

/// Shorthands in keyframes stand for all they set.
fn declared(name: &str, value: &str) -> Vec<(String, String)> {
    if name.starts_with("--") {
        return vec![(name.to_string(), value.to_string())];
    }
    let parts = expand_shorthand(Declaration {
        property: name.to_string(),
        value: value.to_string(),
        important: false,
        line: 0,
        shorthand: None,
    });
    parts.into_iter().map(|d| (d.property, d.value)).collect()
}

fn frames(text: &str) -> Vec<Keyframe> {
    let one = |t: &str| {
        let mut p = t.split(PART);
        let offset = p.next()?.parse().ok()?;
        let easing = Easing::parse(p.next()?)?;
        let composite = mix_of(p.next()?);
        let mut values: Vec<(String, String)> = Vec::new();
        // Longhands win over shorthands, whatever their order.
        let mut given: Vec<(&str, &str)> = Vec::new();
        while let (Some(n), Some(v)) = (p.next(), p.next()) {
            given.push((n, v));
        }
        given.sort_by_key(|(n, _)| std::cmp::Reverse(longhands(n).map_or(1, |l| l.len())));
        for (n, v) in given {
            for (n, v) in declared(n, v) {
                values.retain(|(m, _)| *m != n);
                values.push((n, v));
            }
        }
        Some(Keyframe {
            offset,
            easing,
            composite,
            values,
        })
    };
    text.split(FRAME)
        .filter(|t| !t.is_empty())
        .filter_map(one)
        .collect()
}

fn frames_text(all: &[Keyframe]) -> String {
    let one = |k: &Keyframe| {
        let mut parts = vec![
            k.offset.to_string(),
            k.easing.css(),
            k.composite.map_or("auto", mix_name).to_string(),
        ];
        for (n, v) in &k.values {
            parts.push(n.clone());
            parts.push(v.clone());
        }
        parts.join(&PART.to_string())
    };
    let all: Vec<String> = all.iter().map(one).collect();
    all.join(&FRAME.to_string())
}

fn describe(vm: &mut Vm, a: &Anim) -> Value {
    let (kind, name) = match &a.origin {
        Origin::Css { name, .. } => ("css", name.as_str()),
        Origin::Transition { property, .. } => ("transition", property.as_str()),
        Origin::Script => ("script", ""),
    };
    let t = &a.timing;
    let way = match t.direction {
        Direction::Normal => "normal",
        Direction::Reverse => "reverse",
        Direction::Alternate => "alternate",
        Direction::AlternateReverse => "alternate-reverse",
    };
    let values = vec![
        a.node
            .map_or(Value::from(-1.0), |n| Value::from(n.0 as f64)),
        s(kind),
        s(name),
        or_null(a.start),
        or_null(a.hold),
        Value::from(a.rate),
        Value::from(t.delay),
        Value::from(t.end_delay),
        Value::from(t.duration),
        Value::from(t.iterations),
        Value::from(t.iteration_start),
        s(way),
        s(FILLS[usize::from(t.fill.forth) + 2 * usize::from(t.fill.back)]),
        s(&t.easing.css()),
        s(mix_name(a.composite)),
        Value::from(if a.pending { 1.0 } else { 0.0 }),
        Value::from(a.overridden.play),
        Value::from(a.overridden.timing),
    ];
    array(vm, values)
}

/// Something about an animation changed: styles are no longer what they
/// were.
fn moved(h: &mut Host) {
    h.out.moved = true;
    h.stale = true;
    h.version = crate::unique();
    h.env.laid_out = false;
}

pub(crate) fn install(vm: &mut Vm) {
    native!(vm, "__c_anim", 1, |vm, a| {
        let what = arg_str(vm, a, 0)?;
        let text = |vm: &mut Vm, i: usize| -> Res<String> { arg_str(vm, a, i) };
        let num = |vm: &Vm, i: usize| vm.arg(a, i).num().unwrap_or(-1.0);
        let id = num(vm, 1) as u64;
        match what.as_str() {
            "new" => host(vm, |h| Ok(Value::from(h.doc.motion.lock().number() as f64))),
            "flush" => host(vm, |h| {
                h.geometry();
                Ok(Value::Undefined)
            }),
            "easing" => {
                let t = text(vm, 1)?;
                Ok(Easing::parse(&t).map_or(Value::Null, |e| s(&e.css())))
            }
            "animates" => {
                let n = text(vm, 1)?;
                let still = [
                    "animation",
                    "transition",
                    "direction",
                    "unicode-bidi",
                    "writing-mode",
                ];
                let known = n.starts_with("--") || knows_property(&n);
                Ok(Value::from(
                    known && !still.iter().any(|s| n.starts_with(s)),
                ))
            }
            "valid" => {
                let (n, v) = (text(vm, 1)?, text(vm, 2)?);
                Ok(Value::from(accepts(&n, v.trim())))
            }
            "longhands" => {
                let n = text(vm, 1)?;
                let all = longhands(&n).map_or(vec![n.clone()], |l| {
                    l.iter().map(|x| x.to_string()).collect()
                });
                let all = all.iter().map(|n| s(n)).collect();
                Ok(array(vm, all))
            }
            "place" => {
                let v = vm.arg(a, 1);
                let n = list(vm, &v)?;
                let easing = text(vm, 2)?;
                let local = vm.arg(a, 3).num();
                let back = vm.arg(a, 4).truthy();
                let p = timing(&n, &easing).at(local, back);
                let iteration = (p.progress.is_some()).then_some(p.iteration);
                Ok(array(vm, vec![or_null(p.progress), or_null(iteration)]))
            }
            "node" => {
                // The node of an element, or of what is generated in it.
                let part = text(vm, 2)?;
                host(vm, |h| {
                    let n = NodeId(id as usize);
                    let n = match part.as_str() {
                        "" => Some(n),
                        p => h.doc.pseudo(n, p.trim_start_matches(':')),
                    };
                    Ok(Value::from(n.map_or(-1.0, |n| n.0 as f64)))
                })
            }
            "owner" => {
                let v = num(vm, 1);
                let (n, part) = host(vm, |h| {
                    if v < 0.0 || v as usize >= h.doc.nodes.len() {
                        return Ok((-1.0, String::new()));
                    }
                    let n = NodeId(v as usize);
                    Ok(match h.doc.generated(n) {
                        Some(p) => (
                            h.doc.parent(n).map_or(-1.0, |p| p.0 as f64),
                            format!("::{p}"),
                        ),
                        None => (v, String::new()),
                    })
                })?;
                Ok(array(vm, vec![Value::from(n), s(&part)]))
            }
            "list" => {
                let (node, deep) = (num(vm, 1), vm.arg(a, 2).truthy());
                let ids = host(vm, |h| {
                    let motion = h.doc.motion.lock();
                    let root = (node >= 0.0).then_some(NodeId(node as usize));
                    let mut order = std::collections::HashMap::new();
                    let mut all: Vec<&Anim> = motion
                        .anims
                        .values()
                        .filter(|a| {
                            let Some(n) = a.node else { return false };
                            match root {
                                _ if !h.doc.is_attached(n) => false,
                                None => true,
                                Some(r) if !deep => n == r,
                                Some(r) => {
                                    let mut at = Some(n);
                                    while let Some(x) = at.filter(|x| *x != r) {
                                        at = h.doc.parent(x);
                                    }
                                    at.is_some()
                                }
                            }
                        })
                        .collect();
                    if all.len() > 1 {
                        for (i, n) in h.doc.descendants(h.doc.root()).into_iter().enumerate() {
                            order.insert(n, i);
                        }
                    }
                    all.sort_by_key(|a| {
                        let at = a.node.and_then(|n| order.get(&n)).copied();
                        a.turn(at.unwrap_or(usize::MAX))
                    });
                    Ok(all.iter().map(|a| a.id as f64).collect::<Vec<_>>())
                })?;
                Ok(array(vm, ids.into_iter().map(Value::from).collect()))
            }
            "get" => {
                let one = host(vm, |h| {
                    let mut motion = h.doc.motion.lock();
                    let a = motion.anims.get_mut(&id);
                    Ok(a.map(|a| {
                        a.kept = true;
                        a.clone()
                    }))
                })?;
                Ok(match one {
                    Some(a) => describe(vm, &a),
                    None => Value::Null,
                })
            }
            "frames" => host(vm, |h| {
                let motion = h.doc.motion.lock();
                let a = motion.anims.get(&id);
                Ok(a.map_or(Value::Null, |a| s(&frames_text(&a.frames))))
            }),
            "own-easing" => Ok(Value::Null),
            "computed" => {
                // Without the size of the box, as styles keep it.
                let name = text(vm, 2)?;
                host(vm, |h| {
                    let Some(styles) = h.env.styles.clone() else {
                        return Ok(Value::Null);
                    };
                    let probe = h.probe.get_or_insert_with(|| Probe::new(&styles));
                    let node = probe.node(&h.doc, NodeId(id as usize), h.version);
                    let v = node.and_then(|n| match name.starts_with("--") {
                        true => n.custom.get(&name).cloned(),
                        false => computed_by_name(&name, &n.computed),
                    });
                    Ok(v.map_or(Value::Null, |v| s(&v)))
                })
            }
            "under" => {
                // What a property is without any animation.
                let name = text(vm, 2)?;
                host(vm, |h| {
                    let styles = h.env.styles.clone();
                    let node = styles.as_ref().and_then(|s| s.node(NodeId(id as usize)));
                    let v = node.and_then(|n| {
                        if name.starts_with("--") {
                            return n.custom.get(&name).cloned();
                        }
                        computed_by_name(&name, n.base.as_deref().unwrap_or(&n.computed))
                    });
                    Ok(s(&v.unwrap_or_default()))
                })
            }
            "set" => {
                let node = num(vm, 2);
                let v = vm.arg(a, 3);
                let clock = list(vm, &v)?;
                let v = vm.arg(a, 4);
                let t = list(vm, &v)?;
                let easing = text(vm, 5)?;
                let mix = text(vm, 6)?;
                let (more, play) = (vm.arg(a, 7).truthy(), num(vm, 8) > 0.0);
                host(vm, |h| {
                    if node < 0.0 || node as usize >= h.doc.nodes.len() {
                        return Err(type_err("not a node"));
                    }
                    {
                        let mut motion = h.doc.motion.lock();
                        let a = motion.with_number(id);
                        a.node = Some(NodeId(node as usize));
                        a.accumulates = more;
                        let css = a.origin != Origin::Script;
                        if !css || play {
                            a.start = nothing_if_nan(clock[0]);
                            a.hold = nothing_if_nan(clock[1]);
                            a.rate = clock[2];
                            a.pending = false;
                            a.overridden.play = css;
                        } else {
                            a.overridden.timing = true;
                        }
                        if !css || a.overridden.timing {
                            a.timing = timing(&t, &easing);
                            a.composite = mix_of(&mix).unwrap_or_default();
                        }
                    }
                    moved(h);
                    Ok(Value::Undefined)
                })
            }
            "setFrames" => {
                let t = text(vm, 2)?;
                host(vm, |h| {
                    if let Some(a) = h.doc.motion.lock().anims.get_mut(&id) {
                        a.frames = Arc::new(frames(&t));
                        a.overridden.frames = a.origin != Origin::Script;
                    }
                    moved(h);
                    Ok(Value::Undefined)
                })
            }
            "drop" | "cancel" => host(vm, |h| {
                let was = {
                    let mut motion = h.doc.motion.lock();
                    let css = motion
                        .anims
                        .get(&id)
                        .is_some_and(|a| a.origin != Origin::Script);
                    match css {
                        // The style must not begin it again.
                        true if what == "cancel" => motion.stop(id),
                        _ => motion.anims.remove(&id).is_some(),
                    }
                };
                if was {
                    moved(h);
                }
                Ok(Value::Undefined)
            }),
            _ => Ok(Value::Undefined),
        }
    });
}

/// What happened to animations, as `motion.js` takes it.
pub(crate) fn notes(vm: &mut Vm, all: &[coggg_engine::animate::Notice]) -> Value {
    let one = |n: &coggg_engine::animate::Notice| {
        [
            Value::from(n.node.0 as f64),
            s(n.kind),
            s(&n.name),
            Value::from(n.elapsed),
            Value::from(n.id as f64),
        ]
    };
    array(vm, all.iter().flat_map(one).collect())
}

/// Whether an animation is over, for tests.
#[allow(dead_code)]
pub(crate) fn is_over(a: &Anim, now: f64) -> bool {
    a.place(now).phase == Phase::After
}
