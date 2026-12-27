//! What `media.js` tells the page of its films (3.6): how large they are and
//! what their controls show. The pictures come by themselves, from whoever
//! plays the film.

use crate::canvas::{self, lend};
use crate::{arg_str, host, Host};
use coggg_canvas::Picture;
use coggg_engine::dom::NodeId;
use coggg_engine::film::Film;
use coggg_js::heap::Args;
use coggg_js::value::Value;
use coggg_js::vm::{Res, Vm};
use std::rc::Rc;

/// The picture a film shows now, whether scripts may read it, and how many
/// of its pixels there are for one of the film's.
pub(crate) fn picture(h: &mut Host, node: NodeId) -> Option<(Rc<Picture>, bool, f64)> {
    let film = h.doc.films.get_mut(&node)?;
    let (width, _) = film.size?;
    // From now on they come as they are, not as large as they are shown.
    film.whole = true;
    let p = film.screen.get();
    if p.is_empty() {
        return None;
    }
    let k = f64::from(p.width) / f64::from(width.max(1));
    Some((Rc::new(p.clone()), film.clean, k))
}

fn film(vm: &mut Vm, a: Args) -> Res<Value> {
    let what = arg_str(vm, a, 0)?;
    let node = NodeId(vm.arg(a, 1).num().unwrap_or(0.0).max(0.0) as usize);
    let n = |vm: &Vm, i: usize| vm.arg(a, i).num().unwrap_or(0.0);
    let on = |vm: &Vm, i: usize| matches!(vm.arg(a, i), Value::Bool(true));
    match what.as_str() {
        // A new one in place of what was there: its number for `ask`.
        "open" => {
            let number = host(vm, |h| {
                let f = Film::default();
                let number = lend(f.screen.clone());
                h.doc.films.insert(node, Film { number, ..f });
                h.changed();
                Ok(number)
            })?;
            Ok(Value::from(number as f64))
        }
        "size" => {
            let (size, clean) = ((n(vm, 2) as u32, n(vm, 3) as u32), on(vm, 4));
            host(vm, |h| {
                if let Some(f) = h.doc.films.get_mut(&node) {
                    (f.size, f.clean) = (Some(size).filter(|s| s.0 > 0 && s.1 > 0), clean);
                    h.changed();
                }
                Ok(Value::Undefined)
            })
        }
        "begun" => {
            let begun = on(vm, 2);
            host(vm, |h| {
                let poster = h
                    .doc
                    .element(node)
                    .is_some_and(|e| e.attr("poster").is_some());
                if let Some(f) = h.doc.films.get_mut(&node).filter(|f| f.begun != begun) {
                    f.begun = begun;
                    if poster {
                        h.changed();
                    }
                }
                Ok(Value::Undefined)
            })
        }
        "state" => {
            let (time, duration, volume) = (n(vm, 2), n(vm, 3), n(vm, 4));
            let flags = n(vm, 5) as u32;
            let list = vm.arg(a, 6).clone();
            let ranges = canvas::list(vm, &list)?;
            let why = arg_str(vm, a, 7).unwrap_or_default();
            host(vm, |h| {
                let shown = h
                    .doc
                    .element(node)
                    .is_some_and(|e| e.attr("controls").is_some());
                {
                    // One that isn't loaded has controls as well.
                    let f = h.doc.films.entry(node).or_default();
                    let s = &mut f.state;
                    (s.time, s.volume) = (time, volume);
                    s.duration = (!duration.is_nan()).then_some(duration);
                    let flag = |i: u32| flags >> i & 1 == 1;
                    (s.paused, s.ended, s.waits) = (flag(0), flag(1), flag(2));
                    (s.failed, s.muted, s.sound) = (flag(3), flag(4), flag(5));
                    s.why = why.chars().take(300).collect();
                    s.buffered = ranges
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|r| (r[0], r[1]))
                        .collect();
                    h.out.painted |= shown;
                }
                Ok(Value::Undefined)
            })
        }
        "words" => {
            let words = arg_str(vm, a, 2)?;
            host(vm, |h| {
                h.doc.films.entry(node).or_default().words = words;
                h.out.painted = true;
                Ok(Value::Undefined)
            })
        }
        "close" => host(vm, |h| {
            if h.doc.films.remove(&node).is_some() {
                h.changed();
            }
            Ok(Value::Undefined)
        }),
        _ => Ok(Value::Undefined),
    }
}

pub(crate) fn install(vm: &mut Vm) {
    native!(vm, "__c_film", 2, film);
}
