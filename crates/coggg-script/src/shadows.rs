//! What `shadow.js` asks of the shadow trees, which are the engine's
//! (`coggg_engine::shadow`), and of components.

use crate::{arg_id, arg_str, host, ids_array, numbers, Host};
use coggg_engine::dom::NodeId;
use coggg_engine::shadow::Shadow;

use coggg_js::value::Value;
use coggg_js::vm::Vm;
use std::sync::Arc;

const OPEN: u32 = 1;
const DELEGATES: u32 = 2;
const MANUAL: u32 = 4;
const CLONABLE: u32 = 8;
const SERIALIZABLE: u32 = 16;
const DECLARED: u32 = 32;

fn flags(s: &Shadow) -> u32 {
    let bit = |on: bool, b: u32| if on { b } else { 0 };
    bit(s.open, OPEN)
        | bit(s.delegates_focus, DELEGATES)
        | bit(s.manual, MANUAL)
        | bit(s.clonable, CLONABLE)
        | bit(s.serializable, SERIALIZABLE)
        | bit(s.declared, DECLARED)
}

fn or_none(n: Option<NodeId>) -> Value {
    Value::from(n.map_or(-1.0, |n| n.0 as f64))
}

/// Components at or under `id`: `(element, name)` of those scripts defined.
fn components(h: &Host, id: NodeId) -> Vec<NodeId> {
    let names = &h.doc.custom_elements;
    if names.is_empty() {
        return Vec::new();
    }
    let mut all = h.doc.whole(id);
    all.retain(|n| {
        h.doc.shadows.named.contains(n)
            || h.doc.element(*n).is_some_and(|e| {
                (e.tag.contains('-') && names.contains(&e.tag))
                    || e.attr("is").is_some_and(|i| names.contains(i))
            })
    });
    all
}

pub(crate) fn install(vm: &mut Vm) {
    native!(vm, "__c_shadow", 3, |vm, a| {
        let what = arg_str(vm, a, 0)?;
        let n = [1, 2, 3].map(|i| vm.arg(a, i).num().unwrap_or(-1.0));
        let ids = match what.as_str() {
            "attach" => {
                // attach(host, flags): the root, or -1 if it has one already.
                return host(vm, |h| {
                    let id = arg_id(h, n, 0)?;
                    let f = n[1] as u32;
                    let had = h.doc.shadows.of.get(&id).cloned();
                    if let Some(old) = had {
                        let Some(root) = old.root.filter(|_| old.declared) else {
                            return Ok(Value::from(-1.0));
                        };
                        if old.open != (f & OPEN > 0) {
                            return Ok(Value::from(-1.0));
                        }
                        // One that came with the page is given to its script,
                        // empty.
                        h.sheets_under(root);
                        for c in h.doc.node(root).children.clone() {
                            h.doc.detach(c);
                        }
                        if let Some(s) = h.doc.shadows.of.get_mut(&id) {
                            s.declared = false;
                        }
                        h.changed();
                        return Ok(or_none(Some(root)));
                    }
                    let root = h.doc.attach_shadow(
                        id,
                        Shadow {
                            open: f & OPEN > 0,
                            delegates_focus: f & DELEGATES > 0,
                            manual: f & MANUAL > 0,
                            clonable: f & CLONABLE > 0,
                            serializable: f & SERIALIZABLE > 0,
                            ..Shadow::default()
                        },
                    );
                    h.changed();
                    Ok(or_none(Some(root)))
                });
            }
            "any" => return host(vm, |h| Ok(Value::from(h.doc.has_shadows()))),
            "watch" => {
                return host(vm, |h| {
                    h.doc.shadows.watched = true;
                    Ok(Value::Undefined)
                })
            }
            "flags" => {
                return host(vm, |h| {
                    let of = h.doc.host_of(arg_id(h, n, 0)?);
                    let s = of.and_then(|o| h.doc.shadows.of.get(&o));
                    Ok(Value::from(s.map_or(0.0, |s| f64::from(flags(s)))))
                })
            }
            // Its content is as a script wants it: it is no longer the
            // page's own.
            "claim" => {
                return host(vm, |h| {
                    let id = arg_id(h, n, 0)?;
                    if let Some(s) = h.doc.shadows.of.get_mut(&id) {
                        s.declared = false;
                    }
                    Ok(Value::Undefined)
                })
            }
            "declare" => {
                return host(vm, |h| {
                    let id = arg_id(h, n, 0)?;
                    h.doc.declare_shadows(Some(id));
                    h.new_rules = true;
                    h.changed();
                    Ok(Value::Undefined)
                })
            }
            "assigned" => host(vm, |h| {
                let id = arg_id(h, n, 0)?;
                Ok(h.doc.assigned(id))
            })?,
            "changes" => host(vm, |h| Ok(h.doc.slot_changes()))?,
            "assign" => {
                let count = a.n;
                let nodes: Vec<f64> = (2..count)
                    .map(|i| vm.arg(a, i).num().unwrap_or(-1.0))
                    .collect();
                host(vm, |h| {
                    let slot = arg_id(h, n, 0)?;
                    let of = nodes.iter().map(|i| arg_id(h, [*i, 0.0, 0.0], 0));
                    let nodes = of.collect::<Result<Vec<_>, _>>()?;
                    h.doc.assign(slot, nodes);
                    h.changed();
                    Ok(Vec::new())
                })?
            }
            "adopt" => {
                let count = a.n;
                let mut texts: Vec<Arc<str>> = Vec::new();
                for i in 2..count {
                    texts.push(arg_str(vm, a, i)?.into());
                }
                host(vm, |h| {
                    let tree = arg_id(h, n, 0)?;
                    if texts.is_empty() {
                        h.doc.shadows.adopted.remove(&tree);
                    } else {
                        h.doc.shadows.adopted.insert(tree, texts);
                    }
                    h.new_rules = true;
                    h.doc.note(tree);
                    h.changed();
                    Ok(Vec::new())
                })?
            }
            // Whether it is among the content of a <template>.
            "stock" => {
                return host(vm, |h| {
                    let top = h.doc.tree_root(arg_id(h, n, 0)?);
                    Ok(Value::from(h.doc.stocks.contains(&top)))
                })
            }
            // It is one though its name doesn't say so.
            "component" => {
                return host(vm, |h| {
                    let id = arg_id(h, n, 0)?;
                    h.doc.shadows.named.insert(id);
                    Ok(Value::Undefined)
                })
            }
            // Which of its states `:state()` finds.
            "state" => {
                let name = arg_str(vm, a, 2)?;
                let on = vm.arg(a, 3).truthy();
                host(vm, |h| {
                    let id = arg_id(h, n, 0)?;
                    let all = h.doc.shadows.states.entry(id).or_default();
                    if on {
                        all.insert(name);
                    } else {
                        all.remove(&name);
                    }
                    h.doc.note(id);
                    h.changed();
                    Ok(Vec::new())
                })?
            }
            _ => Vec::new(),
        };
        Ok(ids_array(vm, &ids))
    });
    // The shadow tree's root of an element, the host of a root, the slot
    // that a node is in, the top of the tree it is in.
    native!(vm, "__c_rootIn", 1, |vm, a| {
        let n = numbers(vm, a);
        host(vm, |h| Ok(or_none(h.doc.shadow_root(arg_id(h, n, 0)?))))
    });
    native!(vm, "__c_hostOf", 1, |vm, a| {
        let n = numbers(vm, a);
        host(vm, |h| Ok(or_none(h.doc.host_of(arg_id(h, n, 0)?))))
    });
    native!(vm, "__c_slotOf", 1, |vm, a| {
        let n = numbers(vm, a);
        host(vm, |h| Ok(or_none(h.doc.slot_of(arg_id(h, n, 0)?))))
    });
    native!(vm, "__c_top", 1, |vm, a| {
        let n = numbers(vm, a);
        host(vm, |h| Ok(or_none(Some(h.doc.tree_root(arg_id(h, n, 0)?)))))
    });
    native!(vm, "__c_attached", 1, |vm, a| {
        let n = numbers(vm, a);
        host(vm, |h| Ok(Value::from(h.doc.is_attached(arg_id(h, n, 0)?))))
    });
    native!(vm, "__c_components", 1, |vm, a| {
        let n = numbers(vm, a);
        let ids = host(vm, |h| Ok(components(h, arg_id(h, n, 0)?)))?;
        Ok(ids_array(vm, &ids))
    });
}
