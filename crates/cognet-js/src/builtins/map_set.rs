//! `Map`, `Set` and their weak kinds.

use super::*;

pub fn setup(vm: &mut Vm) {
    let c = vm.add_class("Map", 0, map, P::Map);
    vm.add_getter(c, sym::SPECIES, "[Symbol.species]", return_this);
    vm.add_fn(c, "groupBy", 2, |vm, a| {
        let groups = group_by(vm, a, false)?;
        let mut t = Table::default();
        for (k, all) in groups {
            t.set(k, Value::Obj(vm.new_array(all)));
        }
        Ok(Value::Obj(vm.alloc_as(P::Map, Kind::Map(Box::new(t)))))
    });
    let p = vm.heap.proto(P::Map);
    vm.add_fns(
        p,
        &[
            ("clear", 0, |vm, a| {
                table(vm, a, false, "clear")?.clear();
                Ok(Value::Undefined)
            }),
            ("delete", 1, |vm, a| {
                let k = vm.arg(a, 0);
                Ok(table(vm, a, false, "delete")?.remove(&k).into())
            }),
            ("forEach", 1, |vm, a| for_each(vm, a, false)),
            ("get", 1, |vm, a| {
                let k = vm.arg(a, 0);
                Ok(table(vm, a, false, "get")?
                    .get(&k)
                    .cloned()
                    .unwrap_or_default())
            }),
            ("getOrInsert", 2, |vm, a| {
                let (k, v) = (vm.arg(a, 0), vm.arg(a, 1));
                let t = table(vm, a, false, "getOrInsert")?;
                if let Some(v) = t.get(&k) {
                    return Ok(v.clone());
                }
                t.set(k, v.clone());
                vm.heap.bytes += 100;
                Ok(v)
            }),
            ("getOrInsertComputed", 2, |vm, a| {
                let (k, f) = (vm.arg(a, 0), vm.arg(a, 1));
                table(vm, a, false, "getOrInsertComputed")?;
                vm.need_fn(&f)?;
                let k = match k {
                    Value::Num(x) => Value::Num(x + 0.0),
                    k => k,
                };
                if let Some(v) = table(vm, a, false, "")?.get(&k) {
                    return Ok(v.clone());
                }
                let v = vm.call(&f, &Value::Undefined, std::slice::from_ref(&k))?;
                table(vm, a, false, "")?.set(k, v.clone());
                vm.heap.bytes += 100;
                Ok(v)
            }),
            ("has", 1, |vm, a| {
                let k = vm.arg(a, 0);
                Ok(table(vm, a, false, "has")?.has(&k).into())
            }),
            ("keys", 0, |vm, a| iterator(vm, a, false, Each::Keys)),
            ("set", 2, |vm, a| {
                let (k, v) = (vm.arg(a, 0), vm.arg(a, 1));
                table(vm, a, false, "set")?.set(k, v);
                vm.heap.bytes += 100;
                Ok(vm.this(a))
            }),
            ("values", 0, |vm, a| iterator(vm, a, false, Each::Values)),
        ],
    );
    vm.intr.map_set = vm.method_named(p, n::SET);
    let f = vm.add_fn(p, "entries", 0, |vm, a| {
        iterator(vm, a, false, Each::Entries)
    });
    vm.def(p, sym::ITERATOR, f, WC);
    vm.add_getter(p, n::SIZE, "size", |vm, a| {
        Ok(table(vm, a, false, "size")?.len().into())
    });
    vm.add_tag(p, "Map");

    let c = vm.add_class("Set", 0, set, P::Set);
    vm.add_getter(c, sym::SPECIES, "[Symbol.species]", return_this);
    let p = vm.heap.proto(P::Set);
    vm.add_fns(
        p,
        &[
            ("add", 1, |vm, a| {
                let k = vm.arg(a, 0);
                let t = table(vm, a, true, "add")?;
                t.set(k, Value::Undefined);
                vm.heap.bytes += 100;
                Ok(vm.this(a))
            }),
            ("clear", 0, |vm, a| {
                table(vm, a, true, "clear")?.clear();
                Ok(Value::Undefined)
            }),
            ("delete", 1, |vm, a| {
                let k = vm.arg(a, 0);
                Ok(table(vm, a, true, "delete")?.remove(&k).into())
            }),
            ("entries", 0, |vm, a| iterator(vm, a, true, Each::Entries)),
            ("forEach", 1, |vm, a| for_each(vm, a, true)),
            ("has", 1, |vm, a| {
                let k = vm.arg(a, 0);
                Ok(table(vm, a, true, "has")?.has(&k).into())
            }),
            ("union", 1, union),
            ("intersection", 1, intersection),
            ("difference", 1, difference),
            ("symmetricDifference", 1, symmetric_difference),
            ("isSubsetOf", 1, is_subset),
            ("isSupersetOf", 1, is_superset),
            ("isDisjointFrom", 1, is_disjoint),
        ],
    );
    vm.intr.set_add = vm.method_named(p, n::ADD);
    let f = vm.add_fn(p, "values", 0, |vm, a| iterator(vm, a, true, Each::Values));
    vm.def(p, n::KEYS, f, WC);
    vm.def(p, sym::ITERATOR, f, WC);
    vm.add_getter(p, n::SIZE, "size", |vm, a| {
        Ok(table(vm, a, true, "size")?.len().into())
    });
    vm.add_tag(p, "Set");

    vm.add_class("WeakMap", 0, weak_map, P::WeakMap);
    let p = vm.heap.proto(P::WeakMap);
    vm.add_fns(
        p,
        &[
            ("delete", 1, |vm, a| {
                let k = key(vm, a);
                let t = weak(vm, a)?;
                Ok(k.is_some_and(|k| t.remove(&k).is_some()).into())
            }),
            ("get", 1, |vm, a| {
                let k = key(vm, a);
                let t = weak(vm, a)?;
                Ok(k.and_then(|k| t.get(&k).cloned()).unwrap_or_default())
            }),
            ("getOrInsert", 2, |vm, a| {
                let (k, v) = (key(vm, a), vm.arg(a, 1));
                let t = weak(vm, a)?;
                match k {
                    Some(k) => Ok(t.entry(k).or_insert(v).clone()),
                    None => bad_key(vm, a),
                }
            }),
            ("getOrInsertComputed", 2, |vm, a| {
                let (k, f) = (key(vm, a), vm.arg(a, 1));
                weak(vm, a)?;
                let Some(k) = k else { return bad_key(vm, a) };
                vm.need_fn(&f)?;
                if let Some(v) = weak(vm, a)?.get(&k) {
                    return Ok(v.clone());
                }
                let x = vm.arg(a, 0);
                let v = vm.call(&f, &Value::Undefined, &[x])?;
                weak(vm, a)?.insert(k, v.clone());
                Ok(v)
            }),
            ("has", 1, |vm, a| {
                let k = key(vm, a);
                let t = weak(vm, a)?;
                Ok(k.is_some_and(|k| t.contains_key(&k)).into())
            }),
            ("set", 2, |vm, a| {
                let (k, v) = (key(vm, a), vm.arg(a, 1));
                let t = weak(vm, a)?;
                match k {
                    Some(k) => t.insert(k, v),
                    None => return bad_key(vm, a),
                };
                vm.heap.bytes += 64;
                Ok(vm.this(a))
            }),
        ],
    );
    vm.add_tag(p, "WeakMap");

    vm.add_class("WeakSet", 0, weak_set, P::WeakSet);
    let p = vm.heap.proto(P::WeakSet);
    vm.add_fns(
        p,
        &[
            ("add", 1, |vm, a| {
                let k = key(vm, a);
                let t = weak_keys(vm, a)?;
                match k {
                    Some(k) => t.insert(k),
                    None => return bad_key(vm, a),
                };
                vm.heap.bytes += 48;
                Ok(vm.this(a))
            }),
            ("delete", 1, |vm, a| {
                let k = key(vm, a);
                let t = weak_keys(vm, a)?;
                Ok(k.is_some_and(|k| t.remove(&k)).into())
            }),
            ("has", 1, |vm, a| {
                let k = key(vm, a);
                let t = weak_keys(vm, a)?;
                Ok(k.is_some_and(|k| t.contains(&k)).into())
            }),
        ],
    );
    vm.add_tag(p, "WeakSet");

    vm.add_class("WeakRef", 1, weak_ref, P::WeakRef);
    let p = vm.heap.proto(P::WeakRef);
    vm.add_fn(p, "deref", 0, |vm, a| {
        if let Value::Obj(o) = vm.this(a) {
            if let Kind::WeakRef(k) = vm.heap.obj(o).kind {
                return Ok(match k {
                    Some(WeakKey::Obj(o)) => Value::Obj(o),
                    Some(WeakKey::Sym(s)) => Value::Sym(s),
                    None => Value::Undefined,
                });
            }
        }
        vm.wrong_this(a, "WeakRef.prototype.deref")
    });
    vm.add_tag(p, "WeakRef");

    vm.add_class("FinalizationRegistry", 1, registry, P::FinalizationRegistry);
    let p = vm.heap.proto(P::FinalizationRegistry);
    vm.add_fns(
        p,
        &[
            ("register", 2, register),
            ("unregister", 1, unregister),
            ("cleanupSome", 0, cleanup),
        ],
    );
    vm.add_tag(p, "FinalizationRegistry");
}

fn table<'a>(vm: &'a mut Vm, a: Args, of_set: bool, name: &str) -> Res<&'a mut Table> {
    let there = match vm.this(a) {
        Value::Obj(o) => match &vm.heap.obj(o).kind {
            Kind::Map(_) if !of_set => Some(o),
            Kind::Set(_) if of_set => Some(o),
            _ => None,
        },
        _ => None,
    };
    let Some(o) = there else {
        let what = if of_set { "Set" } else { "Map" };
        return vm.wrong_this(a, &format!("{what}.prototype.{name}"));
    };
    match &mut vm.heap.obj_mut(o).kind {
        Kind::Map(t) | Kind::Set(t) => Ok(t),
        _ => unreachable!(),
    }
}

fn iterator(vm: &mut Vm, a: Args, of_set: bool, each: Each) -> Res<Value> {
    table(vm, a, of_set, "[Symbol.iterator]")?;
    let i = TableIter {
        table: vm.this(a).obj(),
        at: Cursor::default(),
        each,
        of_set,
    };
    let p = if of_set {
        P::SetIterator
    } else {
        P::MapIterator
    };
    Ok(Value::Obj(vm.alloc_as(p, Kind::TableIter(Box::new(i)))))
}

fn for_each(vm: &mut Vm, a: Args, of_set: bool) -> Res<Value> {
    table(vm, a, of_set, "forEach")?;
    let (f, this, me) = (vm.arg(a, 0), vm.arg(a, 1), vm.this(a));
    vm.need_fn(&f)?;
    let mut at = Cursor::default();
    let mark = vm.temps.len();
    while let Some((k, v)) = table(vm, a, of_set, "forEach")?.step(&mut at) {
        vm.tick(1)?;
        let v = if of_set { k.clone() } else { v };
        vm.keep(&k);
        vm.keep(&v);
        vm.call(&f, &this, &[v, k, me.clone()])?;
        vm.temps.truncate(mark);
    }
    Ok(Value::Undefined)
}

/// Fill a new collection from the first argument with its own `set` or
/// `add`.
fn filled(vm: &mut Vm, a: Args, o: ObjId, pairs: bool) -> Res<Value> {
    let list = vm.arg(a, 0);
    let me = Value::Obj(o);
    if list.is_nullish() {
        return Ok(me);
    }
    let name = if pairs { n::SET } else { n::ADD };
    let f = vm.get(o, name)?;
    vm.need_fn(&f)?;
    // With the usual method nobody can notice that it isn't called.
    let usual = match &vm.heap.obj(o).kind {
        Kind::Map(_) => f.obj() == Some(vm.intr.map_set),
        Kind::Set(_) => f.obj() == Some(vm.intr.set_add),
        _ => false,
    };
    vm.iterate(&list, |vm, v| {
        if !pairs {
            if usual {
                if let Kind::Set(t) = &mut vm.heap.obj_mut(o).kind {
                    t.set(v, Value::Undefined);
                    vm.heap.bytes += 100;
                }
                return Ok(());
            }
            vm.call(&f, &me, &[v])?;
            return Ok(());
        }
        let Value::Obj(e) = v else {
            let e = vm.show(&v);
            return vm.type_error(&format!("Iterator value {e} is not an entry object"));
        };
        let k = vm.get(e, 0u32)?;
        vm.keep(&k);
        let v = vm.get(e, 1u32)?;
        if usual {
            if let Kind::Map(t) = &mut vm.heap.obj_mut(o).kind {
                t.set(k, v);
                vm.heap.bytes += 100;
            }
            return Ok(());
        }
        vm.call(&f, &me, &[k, v])?;
        Ok(())
    })?;
    Ok(me)
}

fn map(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        return vm.needs_new("Map");
    }
    let p = vm.new_proto(a, P::Map)?;
    let o = vm.alloc(Some(p), Kind::Map(Box::default()));
    filled(vm, a, o, true)
}

fn set(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        return vm.needs_new("Set");
    }
    let p = vm.new_proto(a, P::Set)?;
    let o = vm.alloc(Some(p), Kind::Set(Box::default()));
    filled(vm, a, o, false)
}

/// `Object.groupBy` and `Map.groupBy`.
pub fn group_by(vm: &mut Vm, a: Args, by_key: bool) -> Res<Vec<(Value, Vec<Value>)>> {
    let (list, f) = (vm.arg(a, 0), vm.arg(a, 1));
    if list.is_nullish() {
        let s = vm.show(&list);
        return vm.type_error(&format!("{s} is not iterable"));
    }
    vm.need_fn(&f)?;
    let mut places = Table::default();
    let mut out: Vec<(Value, Vec<Value>)> = Vec::new();
    let mut i = 0.0;
    vm.iterate(&list, |vm, v| {
        vm.keep(&v);
        let k = vm.call(&f, &Value::Undefined, &[v.clone(), Value::Num(i)])?;
        i += 1.0;
        let k = if by_key {
            let k = vm.to_key(&k)?;
            vm.key_value(k)
        } else {
            match k {
                Value::Num(x) => Value::Num(x + 0.0),
                k => k,
            }
        };
        match places.get(&k).and_then(Value::num) {
            Some(p) => out[p as usize].1.push(v),
            None => {
                places.set(k.clone(), out.len().into());
                out.push((k, vec![v]));
            }
        }
        Ok(())
    })?;
    Ok(out)
}

// ---- sets with one another ----

struct Other {
    me: Value,
    size: f64,
    has: Value,
    keys: Value,
}

fn other(vm: &mut Vm, a: Args, name: &str) -> Res<Other> {
    table(vm, a, true, name)?;
    let me = vm.arg(a, 0);
    let Value::Obj(o) = me else {
        let s = vm.show(&me);
        return vm.type_error(&format!("{s} is not a set"));
    };
    let size = vm.get(o, n::SIZE)?;
    let size = vm.to_number(&size)?;
    if size.is_nan() {
        return vm.type_error("The 'size' property must be a number");
    }
    let size = crate::conv::to_integer(size);
    if size < 0.0 {
        return vm.range_error("The 'size' property must not be negative");
    }
    let has = vm.get(o, n::HAS)?;
    vm.need_fn(&has)?;
    let keys = vm.get(o, n::KEYS)?;
    vm.need_fn(&keys)?;
    Ok(Other {
        me,
        size,
        has,
        keys,
    })
}

impl Other {
    fn has(&self, vm: &mut Vm, k: &Value) -> Res<bool> {
        Ok(vm
            .call(&self.has, &self.me, std::slice::from_ref(k))?
            .truthy())
    }

    /// Run `f` on each key; it says whether to go on.
    fn each(&self, vm: &mut Vm, mut f: impl FnMut(&mut Vm, Value) -> Res<bool>) -> Res<()> {
        let i = vm.call(&self.keys, &self.me, &[])?;
        let Value::Obj(o) = i else {
            return vm.type_error("The result of 'keys' is not an object");
        };
        let next = vm.get(o, n::NEXT)?;
        vm.keep(&next);
        while let Some(v) = vm.iterator_step(&i, &next)? {
            vm.tick(1)?;
            if !f(vm, v)? {
                return vm.close_iterator(&i, false);
            }
        }
        Ok(())
    }
}

/// Run `f` on each of `this`; also those added on the way.
fn mine(vm: &mut Vm, a: Args, mut f: impl FnMut(&mut Vm, Value) -> Res<bool>) -> Res<()> {
    let mut at = Cursor::default();
    while let Some((k, _)) = table(vm, a, true, "")?.step(&mut at) {
        vm.tick(1)?;
        vm.keep(&k);
        if !f(vm, k)? {
            break;
        }
    }
    Ok(())
}

fn copy(vm: &mut Vm, a: Args) -> Res<Table> {
    let mut t = Table::default();
    let keys: Vec<Value> = table(vm, a, true, "")?
        .pairs()
        .map(|p| p.0.clone())
        .collect();
    for k in keys {
        vm.keep(&k);
        t.set(k, Value::Undefined);
    }
    Ok(t)
}

fn finish(vm: &mut Vm, t: Table) -> Res<Value> {
    vm.heap.bytes += t.len() * 100;
    Ok(Value::Obj(vm.alloc_as(P::Set, Kind::Set(Box::new(t)))))
}

fn union(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = other(vm, a, "union")?;
    let i = vm.call(&o.keys, &o.me, &[])?;
    let Value::Obj(it) = i else {
        return vm.type_error("The result of 'keys' is not an object");
    };
    let next = vm.get(it, n::NEXT)?;
    vm.keep(&next);
    let mut t = copy(vm, a)?;
    while let Some(v) = vm.iterator_step(&i, &next)? {
        vm.tick(1)?;
        t.set(v, Value::Undefined);
    }
    finish(vm, t)
}

fn intersection(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = other(vm, a, "intersection")?;
    let mut t = Table::default();
    if table(vm, a, true, "")?.len() as f64 <= o.size {
        mine(vm, a, |vm, k| {
            if o.has(vm, &k)? {
                t.set(k, Value::Undefined);
            }
            Ok(true)
        })?;
    } else {
        o.each(vm, |vm, k| {
            if table(vm, a, true, "")?.has(&k) {
                t.set(k, Value::Undefined);
            }
            Ok(true)
        })?;
    }
    finish(vm, t)
}

fn difference(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = other(vm, a, "difference")?;
    let mut t = copy(vm, a)?;
    if t.len() as f64 <= o.size {
        mine(vm, a, |vm, k| {
            if o.has(vm, &k)? {
                t.remove(&k);
            }
            Ok(true)
        })?;
    } else {
        o.each(vm, |_, k| {
            t.remove(&k);
            Ok(true)
        })?;
    }
    finish(vm, t)
}

fn symmetric_difference(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = other(vm, a, "symmetricDifference")?;
    let i = vm.call(&o.keys, &o.me, &[])?;
    let Value::Obj(it) = i else {
        return vm.type_error("The result of 'keys' is not an object");
    };
    let next = vm.get(it, n::NEXT)?;
    vm.keep(&next);
    let mut t = copy(vm, a)?;
    while let Some(k) = vm.iterator_step(&i, &next)? {
        vm.tick(1)?;
        if table(vm, a, true, "")?.has(&k) {
            t.remove(&k);
        } else {
            t.set(k, Value::Undefined);
        }
    }
    finish(vm, t)
}

fn is_subset(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = other(vm, a, "isSubsetOf")?;
    if table(vm, a, true, "")?.len() as f64 > o.size {
        return Ok(false.into());
    }
    let mut yes = true;
    mine(vm, a, |vm, k| {
        yes = o.has(vm, &k)?;
        Ok(yes)
    })?;
    Ok(yes.into())
}

fn is_superset(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = other(vm, a, "isSupersetOf")?;
    if (table(vm, a, true, "")?.len() as f64) < o.size {
        return Ok(false.into());
    }
    let mut yes = true;
    o.each(vm, |vm, k| {
        yes = table(vm, a, true, "")?.has(&k);
        Ok(yes)
    })?;
    Ok(yes.into())
}

fn is_disjoint(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = other(vm, a, "isDisjointFrom")?;
    let mut yes = true;
    if table(vm, a, true, "")?.len() as f64 <= o.size {
        mine(vm, a, |vm, k| {
            yes = !o.has(vm, &k)?;
            Ok(yes)
        })?;
    } else {
        o.each(vm, |vm, k| {
            yes = !table(vm, a, true, "")?.has(&k);
            Ok(yes)
        })?;
    }
    Ok(yes.into())
}

// ---- weak ones ----

fn key(vm: &Vm, a: Args) -> Option<WeakKey> {
    vm.weak_key(&vm.arg(a, 0))
}

fn bad_key<T>(vm: &mut Vm, a: Args) -> Res<T> {
    let v = vm.arg(a, 0);
    let v = vm.show(&v);
    vm.type_error(&format!(
        "Invalid value used as weak map key or in weak set: {v}"
    ))
}

fn weak(vm: &mut Vm, a: Args) -> Res<&mut crate::string::QuickMap<WeakKey, Value>> {
    let o = match vm.this(a) {
        Value::Obj(o) if matches!(vm.heap.obj(o).kind, Kind::WeakMap(_)) => o,
        _ => return vm.wrong_this(a, "of WeakMap.prototype"),
    };
    match &mut vm.heap.obj_mut(o).kind {
        Kind::WeakMap(t) => Ok(t),
        _ => unreachable!(),
    }
}

fn weak_keys(vm: &mut Vm, a: Args) -> Res<&mut crate::string::QuickSet<WeakKey>> {
    let o = match vm.this(a) {
        Value::Obj(o) if matches!(vm.heap.obj(o).kind, Kind::WeakSet(_)) => o,
        _ => return vm.wrong_this(a, "of WeakSet.prototype"),
    };
    match &mut vm.heap.obj_mut(o).kind {
        Kind::WeakSet(t) => Ok(t),
        _ => unreachable!(),
    }
}

fn weak_map(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        return vm.needs_new("WeakMap");
    }
    let p = vm.new_proto(a, P::WeakMap)?;
    let o = vm.alloc(Some(p), Kind::WeakMap(Box::default()));
    filled(vm, a, o, true)
}

fn weak_set(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        return vm.needs_new("WeakSet");
    }
    let p = vm.new_proto(a, P::WeakSet)?;
    let o = vm.alloc(Some(p), Kind::WeakSet(Box::default()));
    filled(vm, a, o, false)
}

fn weak_ref(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        return vm.needs_new("WeakRef");
    }
    let Some(k) = key(vm, a) else {
        return vm.type_error("WeakRef: target must be an object or a symbol");
    };
    let p = vm.new_proto(a, P::WeakRef)?;
    Ok(Value::Obj(vm.alloc(Some(p), Kind::WeakRef(Some(k)))))
}

fn registry(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        return vm.needs_new("FinalizationRegistry");
    }
    let f = vm.arg(a, 0);
    if !vm.callable(&f) {
        return vm.type_error("FinalizationRegistry: cleanup must be callable");
    }
    let p = vm.new_proto(a, P::FinalizationRegistry)?;
    let r = Registry {
        callback: f.obj().unwrap_or(p),
        cells: Vec::new(),
    };
    Ok(Value::Obj(vm.alloc(Some(p), Kind::Registry(Box::new(r)))))
}

fn this_registry(vm: &mut Vm, a: Args) -> Res<ObjId> {
    match vm.this(a) {
        Value::Obj(o) if matches!(vm.heap.obj(o).kind, Kind::Registry(_)) => Ok(o),
        _ => vm.wrong_this(a, "of FinalizationRegistry.prototype"),
    }
}

fn register(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_registry(vm, a)?;
    let (t, held, token) = (vm.arg(a, 0), vm.arg(a, 1), vm.arg(a, 2));
    let Some(k) = vm.weak_key(&t) else {
        return vm.type_error("FinalizationRegistry.prototype.register: invalid target");
    };
    if t.same_value(&held) {
        return vm.type_error("target and holdings must not be same");
    }
    let token = match vm.weak_key(&token) {
        None if !token.is_undefined() => {
            return vm
                .type_error("FinalizationRegistry.prototype.register: invalid unregister token");
        }
        t => t,
    };
    if let Kind::Registry(r) = &mut vm.heap.obj_mut(o).kind {
        r.cells.push((k, held, token));
    }
    Ok(Value::Undefined)
}

fn unregister(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_registry(vm, a)?;
    let Some(t) = key(vm, a) else {
        return vm.type_error("Invalid unregisterToken");
    };
    let mut gone = false;
    if let Kind::Registry(r) = &mut vm.heap.obj_mut(o).kind {
        let before = r.cells.len();
        r.cells.retain(|c| c.2 != Some(t));
        gone = r.cells.len() < before;
    }
    Ok(gone.into())
}

fn cleanup(vm: &mut Vm, a: Args) -> Res<Value> {
    this_registry(vm, a)?;
    let f = vm.arg(a, 0);
    if !f.is_undefined() {
        vm.need_fn(&f)?;
    }
    Ok(Value::Undefined)
}
