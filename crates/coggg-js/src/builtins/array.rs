//! `Array`.

use super::*;
use crate::string::{JsStr, MAX_LEN};

pub fn setup(vm: &mut Vm) {
    let c = vm.add_class("Array", 1, constructor, P::Array);
    vm.intr.array = c;
    vm.add_getter(c, sym::SPECIES, "[Symbol.species]", return_this);
    vm.add_fns(
        c,
        &[
            ("from", 1, from),
            ("fromAsync", 1, from_async),
            ("isArray", 1, is_array),
            ("of", 0, of),
        ],
    );
    let p = vm.heap.proto(P::Array);
    vm.add_fns(
        p,
        &[
            ("at", 1, at),
            ("concat", 1, concat),
            ("copyWithin", 2, copy_within),
            ("entries", 0, entries),
            ("every", 1, every),
            ("fill", 1, fill),
            ("filter", 1, filter),
            ("find", 1, find),
            ("findIndex", 1, find_index),
            ("findLast", 1, find_last),
            ("findLastIndex", 1, find_last_index),
            ("flat", 0, flat),
            ("flatMap", 1, flat_map),
            ("forEach", 1, for_each),
            ("includes", 1, includes),
            ("indexOf", 1, index_of),
            ("join", 1, join),
            ("keys", 0, keys),
            ("lastIndexOf", 1, last_index_of),
            ("map", 1, map),
            ("pop", 0, pop),
            ("push", 1, push),
            ("reduce", 1, reduce),
            ("reduceRight", 1, reduce_right),
            ("reverse", 0, reverse),
            ("shift", 0, shift),
            ("slice", 2, slice),
            ("some", 1, some),
            ("sort", 1, sort),
            ("splice", 2, splice),
            ("toLocaleString", 0, to_locale_string),
            ("toReversed", 0, to_reversed),
            ("toSorted", 1, to_sorted),
            ("toSpliced", 2, to_spliced),
            ("toString", 0, to_string),
            ("unshift", 1, unshift),
            ("with", 2, with),
        ],
    );
    let v = vm.add_fn(p, "values", 0, values);
    vm.intr.array_values = v;
    vm.def(p, sym::ITERATOR, v, WC);
    let u = vm.alloc(None, Kind::Ordinary);
    for name in [
        "at",
        "copyWithin",
        "entries",
        "fill",
        "find",
        "findIndex",
        "findLast",
        "findLastIndex",
        "flat",
        "flatMap",
        "includes",
        "keys",
        "toReversed",
        "toSorted",
        "toSpliced",
        "values",
    ] {
        let k = vm.atom(name);
        vm.def(u, k, true, WEC);
    }
    vm.def(p, sym::UNSCOPABLES, u, C);
}

/// A place counted from the end if negative, within `0..=len`.
pub fn place(vm: &mut Vm, v: &Value, len: f64, missing: f64) -> Res<f64> {
    if v.is_undefined() {
        return Ok(missing);
    }
    let i = vm.to_integer(v)?;
    Ok(if i < 0.0 {
        (len + i).max(0.0)
    } else {
        i.min(len)
    })
}

const TOO_LONG: &str = "Pushing elements past 2^53 - 1 is not allowed";
const MOST: f64 = 9007199254740991.0;

impl Vm {
    /// An array whose elements can be used as they are: none missing,
    /// nothing special.
    pub fn dense(&self, o: ObjId) -> bool {
        let x = self.heap.obj(o);
        let odd = flag::SPARSE | flag::EXOTIC | flag::FIXED | flag::LENGTH_FIXED;
        x.flags & flag::ARRAY != 0 && x.flags & odd == 0 && !x.elems.iter().any(Value::is_empty)
    }

    /// Only looks at what kind it is, not at each element.
    pub fn simple(&self, o: ObjId) -> bool {
        let f = self.heap.obj(o).flags;
        let odd = flag::SPARSE | flag::EXOTIC | flag::FIXED | flag::LENGTH_FIXED;
        f & flag::ARRAY != 0 && f & odd == 0 && self.usual_array(o)
    }

    /// An element, with the short way for plain arrays.
    #[inline]
    fn elem_at(&mut self, o: ObjId, i: f64) -> Res<Value> {
        let x = self.heap.obj(o);
        if x.flags & flag::EXOTIC == 0 {
            if let Some(v) = x.elems.get(i as usize) {
                if !v.is_empty() {
                    return Ok(v.clone());
                }
            }
        }
        let k = self.key_num(i);
        self.get(o, k)
    }

    /// The same, or nothing if there is no such element.
    fn elem_if(&mut self, o: ObjId, i: f64) -> Res<Option<Value>> {
        let x = self.heap.obj(o);
        if x.flags & flag::EXOTIC == 0 {
            if let Some(v) = x.elems.get(i as usize) {
                if !v.is_empty() {
                    return Ok(Some(v.clone()));
                }
            }
        }
        let k = self.key_num(i);
        if !self.has(o, k)? {
            return Ok(None);
        }
        self.get(o, k).map(Some)
    }

    fn put_at(&mut self, o: ObjId, i: f64, v: Value) -> Res<()> {
        let k = self.key_num(i);
        self.put(o, k, v)
    }

    fn create_at(&mut self, o: ObjId, i: f64, v: Value) -> Res<()> {
        let k = self.key_num(i);
        self.create(o, k, v)
    }

    fn delete_at(&mut self, o: ObjId, i: f64) -> Res<()> {
        let k = self.key_num(i);
        self.delete_or_throw(o, k)
    }

    fn put_length(&mut self, o: ObjId, len: f64) -> Res<()> {
        self.put(o, n::LENGTH, Value::Num(len))
    }

    pub fn array_of_length(&mut self, len: f64) -> Res<ObjId> {
        if len > u32::MAX as f64 {
            return self.range_error("Invalid array length");
        }
        let o = self.new_array(Vec::new());
        if len > 0.0 {
            self.heap.set_array_len(o, len as u32);
        }
        Ok(o)
    }

    /// The array for a method's result, of the same class as `o`.
    fn array_species(&mut self, o: ObjId, len: f64) -> Res<ObjId> {
        if !self.is_array(&Value::Obj(o))? {
            return self.array_of_length(len);
        }
        let mut c = self.get(o, n::CONSTRUCTOR)?;
        if let Value::Obj(x) = c {
            if x == self.intr.array {
                // The usual getter gives the usual class.
                let s = self.heap.find(x, Key::Sym(sym::SPECIES));
                if s.is_some_and(|s| s.1 & ACC != 0) {
                    return self.array_of_length(len);
                }
            }
            // What another realm's `Array` would make is made here instead.
            c = if self.is_foreign_array(x) {
                Value::Undefined
            } else {
                self.get(x, sym::SPECIES)?
            };
            if matches!(c, Value::Null) {
                c = Value::Undefined;
            }
        }
        if c.is_undefined() {
            return self.array_of_length(len);
        }
        let Value::Obj(f) = c else {
            return self.type_error("object.constructor[Symbol.species] is not a constructor");
        };
        if !self.is_constructor(&c) {
            return self.type_error("object.constructor[Symbol.species] is not a constructor");
        }
        let r = self.construct(f, &[Value::Num(len)], f)?;
        match r {
            Value::Obj(o) => Ok(o),
            _ => self.type_error("Species constructor did not return an object"),
        }
    }
}

fn target(vm: &mut Vm, a: Args) -> Res<(ObjId, f64)> {
    let v = vm.this(a);
    let o = vm.to_object(&v)?;
    let len = vm.length_of(o)? as f64;
    Ok((o, len))
}

fn constructor(vm: &mut Vm, a: Args) -> Res<Value> {
    let proto = vm.new_proto(a, P::Array)?;
    let o = if a.n == 1 {
        match vm.arg(a, 0) {
            Value::Num(l) => {
                if l < 0.0 || l.fract() != 0.0 || !(l <= u32::MAX as f64) {
                    return vm.range_error("Invalid array length");
                }
                vm.array_of_length(l)?
            }
            v => vm.new_array(vec![v]),
        }
    } else {
        let v = vm.args_from(a, 0);
        vm.new_array(v)
    };
    if proto != vm.heap.proto(P::Array) {
        vm.heap.set_proto(o, Some(proto));
    }
    Ok(Value::Obj(o))
}

fn is_array(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    Ok(vm.is_array(&v)?.into())
}

/// `new this(…)` for the static methods, or a plain array.
fn made_by(vm: &mut Vm, a: Args, len: Option<f64>) -> Res<ObjId> {
    let c = vm.this(a);
    if c.obj() == Some(vm.intr.array) || !vm.is_constructor(&c) {
        return vm.array_of_length(len.unwrap_or(0.0));
    }
    let Value::Obj(c) = c else { unreachable!() };
    let args: Vec<Value> = len.into_iter().map(Value::Num).collect();
    match vm.construct(c, &args, c)? {
        Value::Obj(o) => Ok(o),
        _ => vm.type_error("Constructor did not return an object"),
    }
}

fn of(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = made_by(vm, a, Some(a.n as f64))?;
    for i in 0..a.n {
        let v = vm.arg(a, i);
        vm.create(o, i as u32, v)?;
    }
    vm.put_length(o, a.n as f64)?;
    Ok(Value::Obj(o))
}

fn from(vm: &mut Vm, a: Args) -> Res<Value> {
    let (items, f, this) = (vm.arg(a, 0), vm.arg(a, 1), vm.arg(a, 2));
    if !f.is_undefined() {
        vm.need_fn(&f)?;
    }
    let mapped = |vm: &mut Vm, v: Value, i: f64| {
        if f.is_undefined() {
            return Ok(v);
        }
        vm.call(&f, &this, &[v, Value::Num(i)])
    };
    let method = if items.is_nullish() {
        let s = vm.show(&items);
        return vm.type_error(&format!("{s} is not iterable"));
    } else {
        vm.method(&items, sym::ITERATOR)?
    };
    if method.is_some() {
        let o = made_by(vm, a, None)?;
        let mut i = 0.0;
        vm.iterate(&items, |vm, v| {
            let v = mapped(vm, v, i)?;
            vm.create_at(o, i, v)?;
            i += 1.0;
            Ok(())
        })?;
        vm.put_length(o, i)?;
        return Ok(Value::Obj(o));
    }
    let like = vm.to_object(&items)?;
    let len = vm.length_of(like)? as f64;
    let o = made_by(vm, a, Some(len))?;
    let mut i = 0.0;
    while i < len {
        vm.tick(1)?;
        let v = vm.elem_at(like, i)?;
        let v = mapped(vm, v, i)?;
        vm.create_at(o, i, v)?;
        i += 1.0;
    }
    vm.put_length(o, len)?;
    Ok(Value::Obj(o))
}

/// Written in JavaScript, as it has to wait in many places.
const FROM_ASYNC: &str = "'use strict'; (function (iterator, asyncIterator, isConstructor, define) {
  return async function (C, items, mapfn, thisArg) {
    const mapping = mapfn !== undefined;
    if (mapping && typeof mapfn !== 'function') throw new TypeError('mapper is not a function');
    if (items === undefined || items === null) throw new TypeError(items + ' is not iterable');
    let method = items[asyncIterator];
    let sync;
    if (method === undefined || method === null) sync = items[iterator];
    else if (typeof method !== 'function') throw new TypeError('Symbol.asyncIterator is not a function');
    if (sync !== undefined && sync !== null && typeof sync !== 'function') throw new TypeError('Symbol.iterator is not a function');
    const make = isConstructor(C);
    if (method || sync) {
      const A = make ? new C() : [];
      let k = 0;
      const source = { __proto__: null };
      if (method) source[asyncIterator] = () => define(method, items);
      else source[iterator] = () => define(sync, items);
      for await (let v of source) {
        if (mapping) v = await define(mapfn, thisArg, v, k);
        define(A, k, v, 0, 1);
        k++;
      }
      A.length = k;
      return A;
    }
    const like = Object(items);
    let len = +like.length;
    len = len > 0 ? Math.min(Math.floor(len), 9007199254740991) : 0;
    const A = make ? new C(len) : define(len, 0, 0, 0, 2);
    for (let k = 0; k < len; k++) {
      let v = await like[k];
      if (mapping) v = await define(mapfn, thisArg, v, k);
      define(A, k, v, 0, 1);
    }
    A.length = len;
    return A;
  };
})";

fn from_async(vm: &mut Vm, a: Args) -> Res<Value> {
    fn is_ctor(vm: &mut Vm, a: Args) -> Res<Value> {
        let v = vm.arg(a, 0);
        Ok(vm.is_constructor(&v).into())
    }
    /// Three small helpers in one, told apart by the fifth argument.
    fn helper(vm: &mut Vm, a: Args) -> Res<Value> {
        match vm.arg(a, 4).num() {
            Some(1.0) => {
                let (o, k, v) = (vm.arg(a, 0), vm.arg(a, 1), vm.arg(a, 2));
                if let Value::Obj(o) = o {
                    vm.create_at(o, k.num().unwrap_or(0.0), v)?;
                }
                Ok(Value::Undefined)
            }
            Some(2.0) => {
                let len = vm.arg(a, 0).num().unwrap_or(0.0);
                Ok(Value::Obj(vm.array_of_length(len)?))
            }
            _ => {
                let (f, this) = (vm.arg(a, 0), vm.arg(a, 1));
                let args = vm.args_from(a, 2);
                vm.call(&f, &this, &args)
            }
        }
    }
    let f = match vm.internal.get("fromAsync").cloned() {
        Some(f) => f,
        None => {
            let x = Value::Obj(vm.native(n::EMPTY, 0, is_ctor, Vec::new()));
            let y = Value::Obj(vm.native(n::EMPTY, 0, helper, Vec::new()));
            let args = [
                Value::Sym(sym::ITERATOR),
                Value::Sym(sym::ASYNC_ITERATOR),
                x,
                y,
            ];
            vm.internal_fn("fromAsync", FROM_ASYNC, &args)?
        }
    };
    let args = [vm.this(a), vm.arg(a, 0), vm.arg(a, 1), vm.arg(a, 2)];
    vm.call(&f, &Value::Undefined, &args)
}

fn at(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = target(vm, a)?;
    let v = vm.arg(a, 0);
    let mut i = vm.to_integer(&v)?;
    if i < 0.0 {
        i += len;
    }
    if i < 0.0 || i >= len {
        return Ok(Value::Undefined);
    }
    vm.elem_at(o, i)
}

fn concat(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.this(a);
    let o = vm.to_object(&v)?;
    let out = vm.array_species(o, 0.0)?;
    let mut n = 0.0;
    let mut items = vec![Value::Obj(o)];
    items.extend(vm.args_from(a, 0));
    for v in items {
        let mut spread = false;
        if let Value::Obj(x) = v {
            let s = vm.get(x, sym::IS_CONCAT_SPREADABLE)?;
            spread = if s.is_undefined() {
                vm.is_array(&v)?
            } else {
                s.truthy()
            };
        }
        let (true, Value::Obj(x)) = (spread, &v) else {
            if n >= MOST {
                return vm.type_error(TOO_LONG);
            }
            vm.create_at(out, n, v)?;
            n += 1.0;
            continue;
        };
        let x = *x;
        if vm.dense(x) && vm.simple(out) && vm.heap.array_len(out) as f64 == n {
            let all = vm.heap.obj(x).elems.clone();
            if n + (all.len() as f64) < u32::MAX as f64 {
                vm.room_for(all.len() * 16)?;
                n += all.len() as f64;
                vm.heap.obj_mut(out).elems.extend(all);
                continue;
            }
        }
        let len = vm.length_of(x)? as f64;
        if n + len > MOST {
            return vm.type_error(TOO_LONG);
        }
        let mut i = 0.0;
        while i < len {
            vm.tick(1)?;
            if let Some(v) = vm.elem_if(x, i)? {
                vm.create_at(out, n + i, v)?;
            }
            i += 1.0;
        }
        n += len;
    }
    vm.put_length(out, n)?;
    Ok(Value::Obj(out))
}

fn copy_within(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = target(vm, a)?;
    let (x, y, z) = (vm.arg(a, 0), vm.arg(a, 1), vm.arg(a, 2));
    let mut to = place(vm, &x, len, 0.0)?;
    let mut from = place(vm, &y, len, 0.0)?;
    let end = place(vm, &z, len, len)?;
    let mut count = (end - from).min(len - to);
    let mut dir = 1.0;
    if from < to && to < from + count {
        dir = -1.0;
        from += count - 1.0;
        to += count - 1.0;
    }
    while count > 0.0 {
        vm.tick(1)?;
        match vm.elem_if(o, from)? {
            Some(v) => vm.put_at(o, to, v)?,
            None => vm.delete_at(o, to)?,
        }
        from += dir;
        to += dir;
        count -= 1.0;
    }
    Ok(Value::Obj(o))
}

fn iterator(vm: &mut Vm, a: Args, each: Each) -> Res<Value> {
    let v = vm.this(a);
    let o = vm.to_object(&v)?;
    Ok(vm.array_iterator(Value::Obj(o), each))
}
fn keys(vm: &mut Vm, a: Args) -> Res<Value> {
    iterator(vm, a, Each::Keys)
}
fn values(vm: &mut Vm, a: Args) -> Res<Value> {
    iterator(vm, a, Each::Values)
}
fn entries(vm: &mut Vm, a: Args) -> Res<Value> {
    iterator(vm, a, Each::Entries)
}

fn fill(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = target(vm, a)?;
    let v = vm.arg(a, 0);
    let (x, y) = (vm.arg(a, 1), vm.arg(a, 2));
    let mut i = place(vm, &x, len, 0.0)?;
    let end = place(vm, &y, len, len)?;
    if vm.simple(o) && len == vm.heap.obj(o).elems.len() as f64 && i <= end {
        let shut = vm.heap.obj(o).flags & (flag::FROZEN | flag::SEALED) != 0;
        if !shut {
            vm.heap.obj_mut(o).elems[i as usize..end as usize].fill(v);
            return Ok(Value::Obj(o));
        }
    }
    while i < end {
        vm.tick(1)?;
        vm.put_at(o, i, v.clone())?;
        i += 1.0;
    }
    Ok(Value::Obj(o))
}

/// Go over the elements with the function in the first argument. `skip`:
/// not over missing ones. `go` gets the element, its place and the answer,
/// and may end it.
fn each(
    vm: &mut Vm,
    a: Args,
    o: ObjId,
    len: f64,
    skip: bool,
    back: bool,
    mut go: impl FnMut(&mut Vm, Value, f64, Value) -> Res<Option<Value>>,
) -> Res<Option<Value>> {
    let (f, this) = (vm.arg(a, 0), vm.arg(a, 1));
    let me = Value::Obj(o);
    let mark = vm.temps.len();
    let mut n = 0.0;
    while n < len {
        vm.tick(1)?;
        let i = if back { len - 1.0 - n } else { n };
        n += 1.0;
        let v = if skip {
            match vm.elem_if(o, i)? {
                Some(v) => v,
                None => continue,
            }
        } else {
            vm.elem_at(o, i)?
        };
        vm.keep(&v);
        let r = vm.call(&f, &this, &[v.clone(), Value::Num(i), me.clone()])?;
        if let Some(r) = go(vm, v, i, r)? {
            return Ok(Some(r));
        }
        vm.temps.truncate(mark);
    }
    Ok(None)
}

fn with_fn(vm: &mut Vm, a: Args) -> Res<(ObjId, f64)> {
    let t = target(vm, a)?;
    let f = vm.arg(a, 0);
    vm.need_fn(&f)?;
    Ok(t)
}

fn for_each(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = with_fn(vm, a)?;
    each(vm, a, o, len, true, false, |_, _, _, _| Ok(None))?;
    Ok(Value::Undefined)
}

fn every(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = with_fn(vm, a)?;
    let r = each(vm, a, o, len, true, false, |_, _, _, r| {
        Ok((!r.truthy()).then_some(false.into()))
    })?;
    Ok(r.unwrap_or(true.into()))
}

fn some(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = with_fn(vm, a)?;
    let r = each(vm, a, o, len, true, false, |_, _, _, r| {
        Ok(r.truthy().then_some(true.into()))
    })?;
    Ok(r.unwrap_or(false.into()))
}

fn map(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = with_fn(vm, a)?;
    let out = vm.array_species(o, len)?;
    each(vm, a, o, len, true, false, |vm, _, i, r| {
        vm.create_at(out, i, r)?;
        Ok(None)
    })?;
    Ok(Value::Obj(out))
}

fn filter(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = with_fn(vm, a)?;
    let out = vm.array_species(o, 0.0)?;
    let mut n = 0.0;
    each(vm, a, o, len, true, false, |vm, v, _, r| {
        if r.truthy() {
            vm.create_at(out, n, v)?;
            n += 1.0;
        }
        Ok(None)
    })?;
    Ok(Value::Obj(out))
}

fn search(vm: &mut Vm, a: Args, back: bool, place: bool) -> Res<Value> {
    let (o, len) = with_fn(vm, a)?;
    let r = each(vm, a, o, len, false, back, |_, v, i, r| {
        Ok(r.truthy().then(|| if place { Value::Num(i) } else { v }))
    })?;
    Ok(r.unwrap_or(if place {
        Value::Num(-1.0)
    } else {
        Value::Undefined
    }))
}
fn find(vm: &mut Vm, a: Args) -> Res<Value> {
    search(vm, a, false, false)
}
fn find_index(vm: &mut Vm, a: Args) -> Res<Value> {
    search(vm, a, false, true)
}
fn find_last(vm: &mut Vm, a: Args) -> Res<Value> {
    search(vm, a, true, false)
}
fn find_last_index(vm: &mut Vm, a: Args) -> Res<Value> {
    search(vm, a, true, true)
}

fn flatten(
    vm: &mut Vm,
    to: ObjId,
    mut n: f64,
    from: ObjId,
    len: f64,
    depth: f64,
    f: Option<(&Value, &Value)>,
) -> Res<f64> {
    if crate::stack::low() {
        return vm.range_error("Maximum call stack size exceeded");
    }
    let mut i = 0.0;
    while i < len {
        vm.tick(1)?;
        if let Some(mut v) = vm.elem_if(from, i)? {
            if let Some((f, this)) = f {
                v = vm.call(f, this, &[v, Value::Num(i), Value::Obj(from)])?;
            }
            vm.keep(&v);
            match v {
                Value::Obj(x) if depth > 0.0 && vm.is_array(&v)? => {
                    let len = vm.length_of(x)? as f64;
                    n = flatten(vm, to, n, x, len, depth - 1.0, None)?;
                }
                v => {
                    vm.create_at(to, n, v)?;
                    n += 1.0;
                }
            }
        }
        i += 1.0;
    }
    Ok(n)
}

fn flat(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = target(vm, a)?;
    let d = vm.arg(a, 0);
    let depth = if d.is_undefined() {
        1.0
    } else {
        vm.to_integer(&d)?.max(0.0)
    };
    let out = vm.array_species(o, 0.0)?;
    flatten(vm, out, 0.0, o, len, depth, None)?;
    Ok(Value::Obj(out))
}

fn flat_map(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = with_fn(vm, a)?;
    let out = vm.array_species(o, 0.0)?;
    let (f, this) = (vm.arg(a, 0), vm.arg(a, 1));
    flatten(vm, out, 0.0, o, len, 1.0, Some((&f, &this)))?;
    Ok(Value::Obj(out))
}

fn includes(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = target(vm, a)?;
    if len == 0.0 {
        return Ok(false.into());
    }
    let (x, from) = (vm.arg(a, 0), vm.arg(a, 1));
    let mut i = place(vm, &from, len, 0.0)?;
    if vm.simple(o) {
        // Missing elements are asked for in the prototype.
        let e = &vm.heap.obj(o).elems;
        if !e.iter().any(Value::is_empty) {
            let r = e.iter().skip(i as usize).any(|v| v.same_value_zero(&x));
            return Ok(r.into());
        }
    }
    while i < len {
        vm.tick(1)?;
        if vm.elem_at(o, i)?.same_value_zero(&x) {
            return Ok(true.into());
        }
        i += 1.0;
    }
    Ok(false.into())
}

fn index_of(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = target(vm, a)?;
    if len == 0.0 {
        return Ok((-1).into());
    }
    let (x, from) = (vm.arg(a, 0), vm.arg(a, 1));
    let mut i = place(vm, &from, len, 0.0)?;
    if vm.dense(o) {
        let e = &vm.heap.obj(o).elems;
        let r = e.iter().skip(i as usize).position(|v| v.same(&x));
        return Ok(r.map_or((-1).into(), |p| Value::Num(p as f64 + i)));
    }
    while i < len {
        vm.tick(1)?;
        if vm.elem_if(o, i)?.is_some_and(|v| v.same(&x)) {
            return Ok(Value::Num(i));
        }
        i += 1.0;
    }
    Ok((-1).into())
}

fn last_index_of(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = target(vm, a)?;
    if len == 0.0 {
        return Ok((-1).into());
    }
    let x = vm.arg(a, 0);
    let mut i = len - 1.0;
    if a.n > 1 {
        let from = vm.arg(a, 1);
        let f = vm.to_integer(&from)?;
        i = if f < 0.0 { len + f } else { f.min(i) };
    }
    while i >= 0.0 {
        vm.tick(1)?;
        if vm.elem_if(o, i)?.is_some_and(|v| v.same(&x)) {
            return Ok(Value::Num(i));
        }
        i -= 1.0;
    }
    Ok((-1).into())
}

/// Puts strings together without copying what is there again and again.
#[derive(Default)]
pub struct Builder {
    narrow: Vec<u8>,
    wide: Option<Vec<u16>>,
}

impl Builder {
    pub fn push(&mut self, s: &JsStr) {
        use crate::string::Flat;
        match (s.flat(), &mut self.wide) {
            (Flat::L(b), None) => self.narrow.extend_from_slice(b),
            (Flat::L(b), Some(w)) => w.extend(b.iter().map(|c| *c as u16)),
            (Flat::W(b), Some(w)) => w.extend_from_slice(b),
            (Flat::W(b), None) => {
                let mut w: Vec<u16> = self.narrow.iter().map(|c| *c as u16).collect();
                w.extend_from_slice(b);
                self.wide = Some(w);
                self.narrow = Vec::new();
            }
        }
    }
    pub fn push_str(&mut self, s: &str) {
        match &mut self.wide {
            None if s.is_ascii() => self.narrow.extend_from_slice(s.as_bytes()),
            _ => self.push(&s.into()),
        }
    }
    pub fn len(&self) -> usize {
        self.wide.as_ref().map_or(self.narrow.len(), Vec::len)
    }
    pub fn finish(self) -> JsStr {
        match self.wide {
            Some(w) => JsStr::from_units(&w),
            None => JsStr::from_latin1(self.narrow),
        }
    }
}

/// Arrays being joined now: one inside itself gives nothing.
fn joined(vm: &mut Vm, o: ObjId, len: f64, sep: &JsStr, locale: bool) -> Res<Value> {
    if vm.joining.contains(&o) {
        return Ok("".into());
    }
    if crate::stack::low() {
        return vm.range_error("Maximum call stack size exceeded");
    }
    vm.joining.push(o);
    let r = join_go(vm, o, len, sep, locale);
    vm.joining.pop();
    r
}

fn join_go(vm: &mut Vm, o: ObjId, len: f64, sep: &JsStr, locale: bool) -> Res<Value> {
    let mut out = Builder::default();
    let mut i = 0.0;
    while i < len {
        vm.tick(1)?;
        if i > 0.0 {
            out.push(sep);
        }
        let v = vm.elem_at(o, i)?;
        i += 1.0;
        if v.is_nullish() {
            if out.len() > MAX_LEN {
                break;
            }
            continue;
        }
        vm.keep(&v);
        let s = if locale {
            let f = vm.get_v(&v, n::TO_LOCALE_STRING)?;
            let r = vm.call(&f, &v, &[])?;
            vm.to_str(&r)?
        } else {
            vm.to_str(&v)?
        };
        out.push(&s);
        if out.len() > MAX_LEN {
            break;
        }
    }
    if out.len() > MAX_LEN {
        return vm.range_error("Invalid string length");
    }
    vm.heap.bytes += out.len();
    Ok(Value::Str(out.finish()))
}

fn join(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = target(vm, a)?;
    let s = vm.arg(a, 0);
    let sep = if s.is_undefined() {
        ",".into()
    } else {
        vm.to_str(&s)?
    };
    joined(vm, o, len, &sep, false)
}

fn to_string(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.this(a);
    let o = vm.to_object(&v)?;
    let f = vm.get(o, n::JOIN)?;
    if vm.callable(&f) {
        return vm.call(&f, &Value::Obj(o), &[]);
    }
    super::object::to_string(vm, a)
}

fn to_locale_string(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = target(vm, a)?;
    joined(vm, o, len, &",".into(), true)
}

fn pop(vm: &mut Vm, a: Args) -> Res<Value> {
    if let Value::Obj(o) = vm.this(a) {
        let shut = flag::FROZEN | flag::SEALED;
        if vm.simple(o) && vm.heap.obj(o).flags & shut == 0 {
            if let Some(Value::Empty) = vm.heap.obj(o).elems.last() {
            } else {
                return Ok(vm.heap.obj_mut(o).elems.pop().unwrap_or_default());
            }
        }
    }
    let (o, len) = target(vm, a)?;
    if len == 0.0 {
        vm.put_length(o, 0.0)?;
        return Ok(Value::Undefined);
    }
    let v = vm.elem_at(o, len - 1.0)?;
    vm.keep(&v);
    vm.delete_at(o, len - 1.0)?;
    vm.put_length(o, len - 1.0)?;
    Ok(v)
}

fn push(vm: &mut Vm, a: Args) -> Res<Value> {
    if let Value::Obj(o) = vm.this(a) {
        if vm.simple(o) && vm.heap.obj(o).elems.len() < u32::MAX as usize - a.n {
            let args = a.at + 1..a.at + 1 + a.n;
            let e = &mut vm.heap.objs[o.0 as usize].elems;
            let before = e.capacity();
            e.extend_from_slice(&vm.stack[args]);
            let len = e.len();
            let more = (e.capacity() - before) * 16;
            vm.heap.bytes += more;
            return Ok(len.into());
        }
    }
    let (o, mut len) = target(vm, a)?;
    if len + a.n as f64 > MOST {
        return vm.type_error(TOO_LONG);
    }
    for i in 0..a.n {
        let v = vm.arg(a, i);
        vm.put_at(o, len, v)?;
        len += 1.0;
    }
    vm.put_length(o, len)?;
    Ok(Value::Num(len))
}

fn fold(vm: &mut Vm, a: Args, back: bool) -> Res<Value> {
    let (o, len) = with_fn(vm, a)?;
    let f = vm.arg(a, 0);
    let mut n = 0.0;
    let mut sum = (a.n > 1).then(|| vm.arg(a, 1));
    let mark = vm.temps.len();
    while n < len {
        vm.tick(1)?;
        let i = if back { len - 1.0 - n } else { n };
        n += 1.0;
        let Some(v) = vm.elem_if(o, i)? else { continue };
        sum = Some(match sum {
            None => v,
            Some(s) => {
                let r = vm.call(&f, &Value::Undefined, &[s, v, Value::Num(i), Value::Obj(o)])?;
                vm.temps.truncate(mark);
                vm.keep(&r);
                r
            }
        });
    }
    match sum {
        Some(v) => Ok(v),
        None => vm.type_error("Reduce of empty array with no initial value"),
    }
}
fn reduce(vm: &mut Vm, a: Args) -> Res<Value> {
    fold(vm, a, false)
}
fn reduce_right(vm: &mut Vm, a: Args) -> Res<Value> {
    fold(vm, a, true)
}

fn reverse(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = target(vm, a)?;
    if vm.dense(o) {
        vm.heap.obj_mut(o).elems.reverse();
        return Ok(Value::Obj(o));
    }
    let (mut i, mut j) = (0.0, len - 1.0);
    while i < j {
        vm.tick(1)?;
        let x = vm.elem_if(o, i)?;
        if let Some(x) = &x {
            vm.keep(x);
        }
        let y = vm.elem_if(o, j)?;
        match (x, y) {
            (Some(x), Some(y)) => {
                vm.put_at(o, i, y)?;
                vm.put_at(o, j, x)?;
            }
            (None, Some(y)) => {
                vm.put_at(o, i, y)?;
                vm.delete_at(o, j)?;
            }
            (Some(x), None) => {
                vm.delete_at(o, i)?;
                vm.put_at(o, j, x)?;
            }
            _ => {}
        }
        i += 1.0;
        j -= 1.0;
    }
    Ok(Value::Obj(o))
}

fn shift(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = target(vm, a)?;
    if len == 0.0 {
        vm.put_length(o, 0.0)?;
        return Ok(Value::Undefined);
    }
    if vm.dense(o) {
        vm.tick(1 + len as u32 / 64)?;
        return Ok(vm.heap.obj_mut(o).elems.remove(0));
    }
    let first = vm.elem_at(o, 0.0)?;
    vm.keep(&first);
    let mut i = 1.0;
    while i < len {
        vm.tick(1)?;
        match vm.elem_if(o, i)? {
            Some(v) => vm.put_at(o, i - 1.0, v)?,
            None => vm.delete_at(o, i - 1.0)?,
        }
        i += 1.0;
    }
    vm.delete_at(o, len - 1.0)?;
    vm.put_length(o, len - 1.0)?;
    Ok(first)
}

fn unshift(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = target(vm, a)?;
    let count = a.n as f64;
    let args = vm.args_from(a, 0);
    if vm.simple(o) && vm.dense(o) && len + count < u32::MAX as f64 {
        vm.tick(1 + len as u32 / 64)?;
        vm.heap.bytes += a.n * 16;
        vm.heap.obj_mut(o).elems.splice(0..0, args);
        return Ok(Value::Num(len + count));
    }
    if a.n > 0 {
        if len + count > MOST {
            return vm.type_error(TOO_LONG);
        }
        let mut i = len;
        while i > 0.0 {
            vm.tick(1)?;
            i -= 1.0;
            match vm.elem_if(o, i)? {
                Some(v) => vm.put_at(o, i + count, v)?,
                None => vm.delete_at(o, i + count)?,
            }
        }
        for (i, v) in args.into_iter().enumerate() {
            vm.put_at(o, i as f64, v)?;
        }
    }
    vm.put_length(o, len + count)?;
    Ok(Value::Num(len + count))
}

fn slice(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = target(vm, a)?;
    let (x, y) = (vm.arg(a, 0), vm.arg(a, 1));
    let mut i = place(vm, &x, len, 0.0)?;
    let end = place(vm, &y, len, len)?;
    let count = (end - i).max(0.0);
    let out = vm.array_species(o, count)?;
    if vm.dense(o)
        && out != o
        && vm.simple(out)
        && vm.heap.obj(out).elems.len() as f64 == count
        && end <= vm.heap.obj(o).elems.len() as f64
    {
        if count > 0.0 {
            let part = vm.heap.obj(o).elems[i as usize..end as usize].to_vec();
            vm.heap.obj_mut(out).elems = part;
        }
        return Ok(Value::Obj(out));
    }
    let mut n = 0.0;
    while i < end {
        vm.tick(1)?;
        if let Some(v) = vm.elem_if(o, i)? {
            vm.create_at(out, n, v)?;
        }
        i += 1.0;
        n += 1.0;
    }
    vm.put_length(out, n)?;
    Ok(Value::Obj(out))
}

/// Where a splice begins, how much it takes out, and what it puts in.
fn cut(vm: &mut Vm, a: Args, len: f64) -> Res<(f64, f64, Vec<Value>)> {
    let (x, y) = (vm.arg(a, 0), vm.arg(a, 1));
    let start = place(vm, &x, len, 0.0)?;
    let count = match a.n {
        0 => 0.0,
        1 => len - start,
        _ => vm.to_integer(&y)?.clamp(0.0, len - start),
    };
    Ok((start, count, vm.args_from(a, 2)))
}

fn splice(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = target(vm, a)?;
    let (start, count, new) = cut(vm, a, len)?;
    let more = new.len() as f64;
    if len + more - count > MOST {
        return vm.type_error(TOO_LONG);
    }
    let out = vm.array_species(o, count)?;
    let end = start + count;
    if out != o
        && vm.dense(o)
        && vm.simple(o)
        && vm.simple(out)
        && vm.heap.obj(o).elems.len() as f64 == len
        && vm.heap.obj(out).elems.len() as f64 == count
        && len + more < u32::MAX as f64
    {
        vm.tick(1 + len as u32 / 64)?;
        vm.heap.bytes += new.len() * 16;
        let range = start as usize..end as usize;
        let gone: Vec<Value> = vm.heap.obj_mut(o).elems.splice(range, new).collect();
        vm.heap.obj_mut(out).elems = gone;
        return Ok(Value::Obj(out));
    }
    let mut i = 0.0;
    while i < count {
        vm.tick(1)?;
        if let Some(v) = vm.elem_if(o, start + i)? {
            vm.create_at(out, i, v)?;
        }
        i += 1.0;
    }
    vm.put_length(out, count)?;
    if more < count {
        let mut i = start;
        while i < len - count {
            vm.tick(1)?;
            match vm.elem_if(o, i + count)? {
                Some(v) => vm.put_at(o, i + more, v)?,
                None => vm.delete_at(o, i + more)?,
            }
            i += 1.0;
        }
        let mut i = len;
        while i > len - count + more {
            vm.tick(1)?;
            vm.delete_at(o, i - 1.0)?;
            i -= 1.0;
        }
    } else if more > count {
        let mut i = len - count;
        while i > start {
            vm.tick(1)?;
            match vm.elem_if(o, i + count - 1.0)? {
                Some(v) => vm.put_at(o, i + more - 1.0, v)?,
                None => vm.delete_at(o, i + more - 1.0)?,
            }
            i -= 1.0;
        }
    }
    for (i, v) in new.into_iter().enumerate() {
        vm.put_at(o, start + i as f64, v)?;
    }
    vm.put_length(o, len - count + more)?;
    Ok(Value::Obj(out))
}

/// All elements, missing ones as `undefined`, for a method that makes a
/// changed copy.
fn copied(vm: &mut Vm, o: ObjId, from: f64, to: f64) -> Res<Vec<Value>> {
    let mut out = Vec::with_capacity((to - from).clamp(0.0, 1e6) as usize);
    let mut i = from;
    while i < to {
        vm.tick(1)?;
        let v = vm.elem_at(o, i)?;
        vm.keep(&v);
        out.push(v);
        i += 1.0;
    }
    Ok(out)
}

fn fits(vm: &mut Vm, len: f64) -> Res<()> {
    if len > u32::MAX as f64 {
        return vm.range_error("Invalid array length");
    }
    Ok(())
}

fn to_reversed(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = target(vm, a)?;
    fits(vm, len)?;
    let mut out = Vec::new();
    let mut i = len;
    while i > 0.0 {
        vm.tick(1)?;
        i -= 1.0;
        let v = vm.elem_at(o, i)?;
        vm.keep(&v);
        out.push(v);
    }
    Ok(Value::Obj(vm.new_array(out)))
}

fn to_spliced(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = target(vm, a)?;
    let (start, count, new) = cut(vm, a, len)?;
    let size = len + new.len() as f64 - count;
    if size > MOST {
        return vm.type_error(TOO_LONG);
    }
    fits(vm, size)?;
    let mut out = copied(vm, o, 0.0, start)?;
    out.extend(new);
    out.extend(copied(vm, o, start + count, len)?);
    Ok(Value::Obj(vm.new_array(out)))
}

fn with(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, len) = target(vm, a)?;
    let v = vm.arg(a, 0);
    let mut i = vm.to_integer(&v)?;
    if i < 0.0 {
        i += len;
    }
    if i < 0.0 || i >= len {
        return vm.range_error("Invalid index : out of range");
    }
    fits(vm, len)?;
    let mut out = copied(vm, o, 0.0, i)?;
    out.push(vm.arg(a, 1));
    out.extend(copied(vm, o, i + 1.0, len)?);
    Ok(Value::Obj(vm.new_array(out)))
}

// ---- sorting ----

type Before<'a> = &'a mut dyn FnMut(&mut Vm, &Value, &Value) -> Res<bool>;

/// A stable sort whose comparison may run the program, and may fail.
/// `after(a, b)`: b must come before a.
fn merge_sort(vm: &mut Vm, mut v: Vec<Value>, after: Before) -> Res<Vec<Value>> {
    const RUN: usize = 8;
    let len = v.len();
    for part in v.chunks_mut(RUN) {
        for i in 1..part.len() {
            let mut j = i;
            while j > 0 && after(vm, &part[j - 1], &part[j])? {
                part.swap(j - 1, j);
                j -= 1;
            }
        }
    }
    let mut width = RUN;
    while width < len {
        let mut out = Vec::with_capacity(len);
        for part in v.chunks(width * 2) {
            let (a, b) = part.split_at(width.min(part.len()));
            // In order already?
            if b.is_empty() || !after(vm, &a[a.len() - 1], &b[0])? {
                out.extend_from_slice(part);
                continue;
            }
            let (mut i, mut j) = (0, 0);
            while i < a.len() && j < b.len() {
                if after(vm, &a[i], &b[j])? {
                    out.push(b[j].clone());
                    j += 1;
                } else {
                    out.push(a[i].clone());
                    i += 1;
                }
            }
            out.extend_from_slice(&a[i..]);
            out.extend_from_slice(&b[j..]);
        }
        v = out;
        width *= 2;
    }
    Ok(v)
}

/// Sort as `Array.prototype.sort` does; `undefined` goes to the end.
pub fn sorted(vm: &mut Vm, mut v: Vec<Value>, f: &Value, typed: bool) -> Res<Vec<Value>> {
    vm.temps
        .extend(v.iter().filter(|v| v.obj().is_some()).cloned());
    let all = v.len();
    if !typed {
        v.retain(|v| !v.is_undefined());
    }
    let mut out = if !f.is_undefined() {
        merge_sort(vm, v, &mut |vm, a, b| {
            vm.tick(1)?;
            let mark = vm.temps.len();
            let r = vm.call(f, &Value::Undefined, &[a.clone(), b.clone()])?;
            let r = vm.to_number(&r)?;
            vm.temps.truncate(mark);
            Ok(r > 0.0)
        })?
    } else {
        vm.tick(v.len() as u32 / 8)?;
        let mut keyed: Vec<(JsStr, Value)> = Vec::with_capacity(v.len());
        for x in v {
            keyed.push((vm.to_str(&x)?, x));
        }
        keyed.sort_by(|a, b| a.0.cmp(&b.0));
        keyed.into_iter().map(|k| k.1).collect()
    };
    out.resize(all, Value::Undefined);
    Ok(out)
}

fn comparer(vm: &mut Vm, a: Args) -> Res<Value> {
    let f = vm.arg(a, 0);
    if !f.is_undefined() && !vm.callable(&f) {
        return vm.type_error("The comparison function must be either a function or undefined");
    }
    Ok(f)
}

fn sort(vm: &mut Vm, a: Args) -> Res<Value> {
    let f = comparer(vm, a)?;
    let (o, len) = target(vm, a)?;
    if len < 2.0 {
        return Ok(Value::Obj(o));
    }
    let mut all = Vec::new();
    if vm.dense(o) {
        all = vm.heap.obj(o).elems.clone();
    } else {
        let mut i = 0.0;
        while i < len {
            vm.tick(1)?;
            if let Some(v) = vm.elem_if(o, i)? {
                vm.keep(&v);
                all.push(v);
            }
            i += 1.0;
        }
    }
    let there = all.len() as f64;
    let all = sorted(vm, all, &f, false)?;
    if there == len && vm.dense(o) && vm.heap.obj(o).elems.len() == all.len() {
        vm.heap.obj_mut(o).elems = all;
        return Ok(Value::Obj(o));
    }
    for (i, v) in all.into_iter().enumerate() {
        vm.put_at(o, i as f64, v)?;
    }
    let mut i = there;
    while i < len {
        vm.tick(1)?;
        vm.delete_at(o, i)?;
        i += 1.0;
    }
    Ok(Value::Obj(o))
}

fn to_sorted(vm: &mut Vm, a: Args) -> Res<Value> {
    let f = comparer(vm, a)?;
    let (o, len) = target(vm, a)?;
    fits(vm, len)?;
    let all = copied(vm, o, 0.0, len)?;
    let all = sorted(vm, all, &f, false)?;
    Ok(Value::Obj(vm.new_array(all)))
}
