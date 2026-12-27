//! Where a caret can stand in the page, for `edit.js` (4.1).

use crate::{arg_id, array, host, numbers, Does, Host, PageScript};
use crate::{call_global, Env, Outcome};
use coggg_engine::caret::{By, Rows, Spot};
use coggg_engine::dom::{Document, NodeId};
use coggg_engine::layout::{LayoutTree, Rect};
use coggg_engine::text::TextMeasurer;
use coggg_js::heap::Args;
use coggg_js::value::Value;
use coggg_js::vm::Vm;
use std::rc::Rc;
use std::sync::Arc;

/// Measures the page's letters.
#[derive(Clone)]
pub struct Letters(pub Rc<dyn TextMeasurer>);

impl std::fmt::Debug for Letters {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Letters")
    }
}

/// What is edited, and the part of it that is looked at (all if `None`).
type What = (Option<NodeId>, Option<NodeId>);

/// The lines asked about last: of which layout, and of what in it.
#[derive(Default)]
pub(crate) struct Kept(Option<(Arc<LayoutTree>, Parts)>);
type Parts = Vec<(What, Rc<Rows>)>;

impl Host {
    fn rows(&mut self, within: Option<NodeId>) -> Option<Rc<Rows>> {
        self.rows_of((within, None))
    }

    fn rows_of(&mut self, what: What) -> Option<Rc<Rows>> {
        let g = self.geometry()?.clone();
        let kept = self.lines.0.take();
        let kept = kept.filter(|k| Arc::ptr_eq(&k.0, &g.layout));
        let mut kept = kept.unwrap_or_else(|| (g.layout.clone(), Vec::new()));
        let known = kept.1.iter().find(|k| k.0 == what || k.0 == (what.0, None));
        let rows = match known {
            Some(k) => k.1.clone(),
            None => {
                let letters = self.env.letters.clone()?;
                let (doc, letters) = (&self.doc, &*letters.0);
                let rows = Rows::of_part(doc, &g.styles, &g.layout, letters, what.0, what.1);
                let rows = Rc::new(rows);
                kept.1.truncate(3);
                kept.1.insert(0, (what, rows.clone()));
                rows
            }
        };
        self.lines = Kept(Some(kept));
        Some(rows)
    }

    /// Ask the lines between two places first, then all, if these don't know.
    fn ask<R>(
        &mut self,
        within: Option<NodeId>,
        (a, b): (NodeId, NodeId),
        f: impl Fn(&Rows, &Document) -> Option<R>,
    ) -> Option<R> {
        let layout = self.geometry()?.layout.clone();
        let part = Rows::part_around(&self.doc, &layout, within, a, b);
        if part.is_some() && part != within {
            let rows = self.rows_of((within, part))?;
            if let Some(r) = f(&rows, &self.doc) {
                return Some(r);
            }
        }
        let rows = self.rows(within)?;
        f(&rows, &self.doc)
    }

    /// A box on the page as it is seen in the window.
    fn in_window(&mut self, n: NodeId, r: Rect) -> Rect {
        let (sx, sy) = (self.env.scroll_x, self.env.scroll_y);
        let mut of = Some(n);
        while let Some(n) = of.filter(|n| self.doc.element(*n).is_none()) {
            of = self.doc.parent(n);
        }
        let (Some(n), Some(g)) = (of, self.geometry().cloned()) else {
            return r;
        };
        let r = g.layout.seen(&self.doc, n, r);
        match g.fixed.contains(&n) {
            true => r,
            false => Rect::new(r.x - sx, r.y - sy, r.width, r.height),
        }
    }
}

fn number(vm: &Vm, a: Args, i: usize) -> f64 {
    vm.arg(a, i).num().unwrap_or(-1.0)
}

/// The place that three arguments from `i` on name: a node, how far into
/// it, and whether it is at the end of a line.
fn spot(vm: &Vm, a: Args, i: usize) -> ([f64; 3], bool) {
    let n = [number(vm, a, i), number(vm, a, i + 1).max(0.0), 0.0];
    (n, vm.arg(a, i + 2).truthy())
}

fn of(h: &Host, (n, up): ([f64; 3], bool)) -> Does<Spot> {
    Ok(Spot {
        node: arg_id(h, n, 0)?,
        at: n[1] as usize,
        up,
    })
}

fn node(h: &Host, n: f64) -> Option<NodeId> {
    (n >= 0.0 && (n as usize) < h.doc.nodes.len()).then_some(NodeId(n as usize))
}

fn told(vm: &mut Vm, spots: &[Spot]) -> Value {
    if spots.is_empty() {
        return Value::Null;
    }
    let one = |s: &Spot| [Value::from(s.node.0), Value::from(s.at), Value::from(s.up)];
    array(vm, spots.iter().flat_map(one).collect())
}

fn boxes(vm: &mut Vm, all: Vec<Rect>) -> Value {
    let one = |r: Rect| [r.x, r.y, r.width, r.height].map(|v| Value::from(v as f64));
    array(vm, all.into_iter().flat_map(one).collect())
}

pub(crate) fn install(vm: &mut Vm) {
    native!(vm, "__c_editing", 1, |vm, a| {
        // editing(node): the element that is edited together with it (-1 for
        // none), and whether only plain text can be typed there.
        let n = numbers(vm, a);
        let (host, plain) = host(vm, |h| {
            let n = arg_id(h, n, 0)?;
            let host = h.doc.editing_host(n);
            Ok((host, host.is_some_and(|n| h.doc.edits_plainly(n))))
        })?;
        let host = Value::from(host.map_or(-1.0, |n| n.0 as f64));
        Ok(array(vm, vec![host, Value::from(plain)]))
    });
    native!(vm, "__c_caretBox", 4, |vm, a| {
        // caretBox(node, at, up, within): x, y, width and height.
        let s = spot(vm, a, 0);
        let within = number(vm, a, 3);
        let r = host(vm, |h| {
            let s = of(h, s)?;
            let within = node(h, within);
            let r = h.ask(within, (s.node, s.node), |r, doc| r.rect(doc, s));
            Ok(r.map(|r| h.in_window(s.node, r)))
        })?;
        Ok(r.map_or(Value::Null, |r| boxes(vm, vec![r])))
    });
    native!(vm, "__c_textBoxes", 5, |vm, a| {
        // textBoxes(node, at, node, at, within): of what is between them.
        let (from, to) = (spot(vm, a, 0), spot(vm, a, 2));
        let within = number(vm, a, 4);
        let all = host(vm, |h| {
            let (from, to) = (of(h, (from.0, false))?, of(h, (to.0, false))?);
            let within = node(h, within);
            let all = h.ask(within, (from.node, to.node), |r, doc| {
                Some(r.rects(doc, from, to)).filter(|r| !r.is_empty())
            });
            let all = all.unwrap_or_default().into_iter();
            Ok(all.map(|r| h.in_window(from.node, r)).collect())
        })?;
        Ok(boxes(vm, all))
    });
    native!(vm, "__c_caretAt", 3, |vm, a| {
        // caretAt(x, y, within): the place nearest to a point of the window.
        let n = numbers(vm, a);
        let s = host(vm, |h| {
            let within = node(h, n[2]);
            let (sx, sy) = (h.env.scroll_x, h.env.scroll_y);
            let fixed = h.geometry().cloned().zip(within);
            let fixed = fixed.is_some_and(|(g, n)| g.fixed.contains(&n));
            let (sx, sy) = if fixed { (0.0, 0.0) } else { (sx, sy) };
            let rows = h.rows(within);
            Ok(rows.and_then(|r| r.at_point(n[0] as f32 + sx, n[1] as f32 + sy)))
        })?;
        Ok(told(vm, s.as_slice()))
    });
    native!(vm, "__c_caretStep", 7, |vm, a| {
        // caretStep(node, at, up, by, on, x, within): the next place.
        let s = spot(vm, a, 0);
        let by = match number(vm, a, 3) as i32 {
            0 => By::Letter,
            1 => By::Word,
            2 => By::Line,
            3 => By::LineEnd,
            4 => By::Block,
            _ => By::All,
        };
        let on = vm.arg(a, 4).truthy();
        let x = vm.arg(a, 5).num();
        let within = number(vm, a, 6);
        let s = host(vm, |h| {
            let s = of(h, s)?;
            let within = node(h, within);
            let sx = h.env.scroll_x;
            let x = x.map(|x| x as f32 + sx);
            if matches!(by, By::Block | By::All) {
                let rows = h.rows(within);
                return Ok(rows.and_then(|r| r.step(&h.doc, s, by, on, x)));
            }
            Ok(h.ask(within, (s.node, s.node), |r, doc| r.step(doc, s, by, on, x)))
        })?;
        Ok(told(vm, s.as_slice()))
    });
    native!(vm, "__c_wordAt", 3, |vm, a| {
        // wordAt(node, at, within): where the word there begins and ends.
        let n = numbers(vm, a);
        let s = host(vm, |h| {
            let s = Spot::new(arg_id(h, n, 0)?, n[1].max(0.0) as usize);
            let within = node(h, n[2]);
            Ok(h.ask(within, (s.node, s.node), |r, doc| r.word_around(doc, s)))
        })?;
        Ok(told(vm, s.map(|(a, b)| [a, b]).as_ref().map_or(&[], |l| l)))
    });
}

/// What is marked in the page: from where, and to where the caret is.
pub type Marked = Option<(Spot, Spot)>;

/// `a i up b j up`, as `edit.js` says it.
pub(crate) fn read_marked(v: &str) -> Marked {
    let mut n = v.split(' ').map(|n| n.parse::<usize>().ok());
    let mut spot = || {
        Some(Spot {
            node: NodeId(n.next()??),
            at: n.next()??,
            up: n.next()?? == 1,
        })
    };
    Some((spot()?, spot()?))
}

impl PageScript {
    /// Somebody marks something in the page, or puts the caret there.
    pub fn marks(&mut self, doc: &mut Document, env: Env, m: Marked) -> Outcome {
        let args: Vec<Value> = match m {
            Some((a, b)) => [a, b]
                .iter()
                .flat_map(|s| [Value::from(s.node.0), Value::from(s.at), Value::from(s.up)])
                .collect(),
            None => Vec::new(),
        };
        self.enter(doc, env, |vm| call_global(vm, "__coggg_marks", &args))
            .1
    }

    /// Something is done to what is edited: `what` is one of the words that
    /// `edit.js` knows. Whether it took it, and what came of it.
    pub fn edit(&mut self, doc: &mut Document, env: Env, what: &str, data: [&str; 2]) -> Outcome {
        let args = [
            Value::from(what),
            Value::from(data[0]),
            Value::from(data[1]),
        ];
        let (v, mut out) = self.enter(doc, env, |vm| call_global(vm, "__coggg_edit", &args));
        out.default_prevented = v.is_some_and(|v| v.truthy());
        out
    }
}
