//! Iterators: those of arrays, strings, maps and generators, and the
//! methods all of them have.

use super::*;
use crate::string::JsStr;

pub fn setup(vm: &mut Vm) {
    let c = vm.add_class("Iterator", 0, constructor, P::Iterator);
    vm.intr.iterator = c;
    vm.add_fns(c, &[("from", 1, from), ("concat", 0, concat)]);
    let p = vm.heap.proto(P::Iterator);
    vm.add_sym_fn(p, sym::ITERATOR, "[Symbol.iterator]", 0, return_this);
    vm.add_sym_fn(p, sym::DISPOSE, "[Symbol.dispose]", 0, dispose);
    vm.add_fns(
        p,
        &[
            ("drop", 1, drop_some),
            ("every", 1, every),
            ("filter", 1, filter),
            ("find", 1, find),
            ("flatMap", 1, flat_map),
            ("forEach", 1, for_each),
            ("map", 1, map),
            ("reduce", 1, reduce),
            ("some", 1, some),
            ("take", 1, take),
            ("toArray", 0, to_array),
        ],
    );
    let tag = "[Symbol.toStringTag]";
    vm.heap.remove(p, Key::Str(n::CONSTRUCTOR));
    vm.add_accessor(p, sym::TO_STRING_TAG, tag, tag_get, Some(tag_set));
    vm.add_accessor(p, n::CONSTRUCTOR, "constructor", ctor_get, Some(ctor_set));

    let a = vm.heap.proto(P::AsyncIterator);
    vm.add_sym_fn(
        a,
        sym::ASYNC_ITERATOR,
        "[Symbol.asyncIterator]",
        0,
        return_this,
    );
    vm.add_sym_fn(
        a,
        sym::ASYNC_DISPOSE,
        "[Symbol.asyncDispose]",
        0,
        async_dispose,
    );

    let p = vm.heap.proto(P::ArrayIterator);
    vm.intr.array_iter_next = vm.add_fn(p, "next", 0, array_next);
    vm.add_tag(p, "Array Iterator");
    let p = vm.heap.proto(P::StringIterator);
    vm.intr.string_iter_next = vm.add_fn(p, "next", 0, string_next);
    vm.add_tag(p, "String Iterator");
    let p = vm.heap.proto(P::MapIterator);
    vm.intr.map_iter_next = vm.add_fn(p, "next", 0, map_next);
    vm.add_tag(p, "Map Iterator");
    let p = vm.heap.proto(P::SetIterator);
    vm.intr.set_iter_next = vm.add_fn(p, "next", 0, set_next);
    vm.add_tag(p, "Set Iterator");

    let p = vm.heap.proto(P::Generator);
    vm.intr.generator_next = vm.add_fn(p, "next", 1, gen_next);
    vm.add_fns(p, &[("return", 1, gen_return), ("throw", 1, gen_throw)]);
    vm.add_tag(p, "Generator");

    let p = vm.heap.proto(P::IteratorHelper);
    vm.add_fns(p, &[("next", 0, helper_next), ("return", 0, helper_return)]);
    vm.add_tag(p, "Iterator Helper");
    let p = vm.heap.proto(P::WrapForValidIterator);
    vm.add_fns(
        p,
        &[("next", 0, wrapped_next), ("return", 0, wrapped_return)],
    );
    let p = vm.heap.proto(P::AsyncFromSyncIterator);
    vm.add_fns(
        p,
        &[
            ("next", 1, sync_next),
            ("return", 1, sync_return),
            ("throw", 1, sync_throw),
        ],
    );
}

impl Vm {
    /// The next value of a built-in iterator, if this is one and `f` its
    /// usual `next`.
    pub fn quick_step(&mut self, o: ObjId, f: ObjId) -> Option<Res<Option<Value>>> {
        let i = &self.intr;
        match &self.heap.obj(o).kind {
            Kind::ArrayIter(_) if f == i.array_iter_next => Some(self.array_step(o)),
            Kind::TableIter(t)
                if f == if t.of_set {
                    i.set_iter_next
                } else {
                    i.map_iter_next
                } =>
            {
                Some(Ok(self.table_step(o)))
            }
            Kind::StringIter(..) if f == i.string_iter_next => Some(Ok(self.string_step(o))),
            Kind::Generator(_) if f == i.generator_next => {
                Some(match self.gen_step(o, 0, Value::Undefined) {
                    Ok(Stepped::Value(v)) => Ok(Some(v)),
                    Ok(Stepped::Done(_)) => Ok(None),
                    Ok(Stepped::Result(r)) => match r {
                        Value::Obj(o) => match self.get(o, n::DONE) {
                            Ok(d) if d.truthy() => Ok(None),
                            Ok(_) => self.get(o, n::VALUE).map(Some),
                            Err(e) => Err(e),
                        },
                        _ => Ok(None),
                    },
                    Err(e) => Err(e),
                })
            }
            _ => None,
        }
    }

    fn array_step(&mut self, o: ObjId) -> Res<Option<Value>> {
        let Kind::ArrayIter(i) = &mut self.heap.obj_mut(o).kind else {
            return Ok(None);
        };
        let Value::Obj(t) = i.target else {
            return Ok(None);
        };
        let (at, each) = (i.next, i.each);
        let len =
            match &self.heap.obj(t).kind {
                Kind::Array => self.heap.array_len(t) as usize,
                Kind::Typed(x) => match self.typed_len(x) {
                    Some(l) => l,
                    None => return self.type_error(
                        "Cannot perform %ArrayIteratorPrototype%.next on a detached ArrayBuffer",
                    ),
                },
                _ => self.length_of(t)?,
            };
        if let Kind::ArrayIter(i) = &mut self.heap.obj_mut(o).kind {
            i.next = at + 1;
        }
        if at >= len {
            if let Kind::ArrayIter(i) = &mut self.heap.obj_mut(o).kind {
                i.target = Value::Undefined;
            }
            return Ok(None);
        }
        if each == Each::Keys {
            return Ok(Some(at.into()));
        }
        let k = self.key_num(at as f64);
        let v = self.get(t, k)?;
        if each == Each::Values {
            return Ok(Some(v));
        }
        self.keep(&v);
        Ok(Some(Value::Obj(self.new_array(vec![at.into(), v]))))
    }

    fn table_step(&mut self, o: ObjId) -> Option<Value> {
        let Kind::TableIter(i) = &self.heap.obj(o).kind else {
            return None;
        };
        let (t, mut at, each, of_set) = (i.table?, i.at, i.each, i.of_set);
        let next = match &self.heap.obj(t).kind {
            Kind::Map(t) | Kind::Set(t) => t.step(&mut at),
            _ => None,
        };
        if let Kind::TableIter(i) = &mut self.heap.obj_mut(o).kind {
            i.at = at;
            if next.is_none() {
                i.table = None;
            }
        }
        let (k, v) = next?;
        Some(match each {
            Each::Keys => k,
            Each::Values if of_set => k,
            Each::Values => v,
            Each::Entries => {
                let v = if of_set { k.clone() } else { v };
                Value::Obj(self.new_array(vec![k, v]))
            }
        })
    }

    fn string_step(&mut self, o: ObjId) -> Option<Value> {
        let Kind::StringIter(x) = &mut self.heap.obj_mut(o).kind else {
            return None;
        };
        let (s, at) = &mut **x;
        if *at >= s.len() {
            *at = usize::MAX;
            return None;
        }
        let (c, size) = s.code_point_at(*at);
        let from = *at;
        *at += size;
        if c < 256 {
            return Some(Value::Str(self.char_str(c as u8)));
        }
        Some(Value::Str(s.slice(from, from + size)))
    }

    /// Go on with a generator: with a value, an error or a `return`.
    fn gen_step(&mut self, o: ObjId, how: u8, v: Value) -> Res<Stepped> {
        let Kind::Generator(c) = &mut self.heap.obj_mut(o).kind else {
            return Ok(Stepped::Done(Value::Undefined));
        };
        if c.running {
            return self.type_error("Generator is already running");
        }
        if how != 0 && c.fresh {
            **c = Coroutine::default();
        }
        if c.frame.is_none() {
            return match how {
                0 => Ok(Stepped::Done(Value::Undefined)),
                1 => Err(Halt::Throw(v)),
                _ => Ok(Stepped::Done(v)),
            };
        }
        let r = self.resume(o, how, v)?;
        let as_is = std::mem::take(&mut self.resumed) == 1;
        Ok(match self.signal {
            Signal::Yield if as_is => Stepped::Result(r),
            Signal::Yield => Stepped::Value(r),
            _ => Stepped::Done(r),
        })
    }

    pub fn array_iterator(&mut self, target: Value, each: Each) -> Value {
        let i = ArrayIter {
            target,
            next: 0,
            each,
        };
        Value::Obj(self.alloc_as(P::ArrayIterator, Kind::ArrayIter(Box::new(i))))
    }

    /// Go one further without looking at the value. False at the end.
    fn iterator_skip(&mut self, i: &Value, next: &Value) -> Res<bool> {
        let r = self.call(next, i, &[])?;
        let Value::Obj(o) = r else {
            let s = self.show(&r);
            return self.type_error(&format!("Iterator result {s} is not an object"));
        };
        Ok(!self.get(o, n::DONE)?.truthy())
    }

    /// An object that is to be used as an iterator, and its `next`.
    fn direct(&mut self, o: ObjId) -> Res<(Value, Value)> {
        Ok((Value::Obj(o), self.get(o, n::NEXT)?))
    }

    /// The iterator of something iterable, or the thing itself.
    fn flattenable(&mut self, v: &Value, strings: bool) -> Res<(Value, Value)> {
        if v.obj().is_none() && !(strings && matches!(v, Value::Str(_))) {
            let s = self.show(v);
            return self.type_error(&format!("{s} is not an object"));
        }
        let i = match self.method(v, sym::ITERATOR)? {
            Some(f) => self.call(&f, v, &[])?,
            None => v.clone(),
        };
        match i {
            Value::Obj(o) => self.direct(o),
            _ => {
                let s = self.show(&i);
                self.type_error(&format!("{s} is not an object"))
            }
        }
    }
}

enum Stepped {
    Value(Value),
    Done(Value),
    /// The inner iterator's own answer, from `yield*`.
    Result(Value),
}

fn wrong<T>(vm: &mut Vm, a: Args, what: &str) -> Res<T> {
    let v = vm.this(a);
    let v = vm.show(&v);
    vm.type_error(&format!(
        "Method {what}.prototype.next called on incompatible receiver {v}"
    ))
}

fn give(vm: &mut Vm, v: Option<Value>) -> Res<Value> {
    Ok(match v {
        Some(v) => vm.iter_result(v, false),
        None => vm.iter_result(Value::Undefined, true),
    })
}

fn array_next(vm: &mut Vm, a: Args) -> Res<Value> {
    match vm.this(a) {
        Value::Obj(o) if matches!(vm.heap.obj(o).kind, Kind::ArrayIter(_)) => {
            let v = vm.array_step(o)?;
            give(vm, v)
        }
        _ => wrong(vm, a, "Array Iterator"),
    }
}

fn table_next(vm: &mut Vm, a: Args, set: bool) -> Res<Value> {
    match vm.this(a) {
        Value::Obj(o) if matches!(&vm.heap.obj(o).kind, Kind::TableIter(t) if t.of_set == set) => {
            let v = vm.table_step(o);
            give(vm, v)
        }
        _ => wrong(vm, a, if set { "Set Iterator" } else { "Map Iterator" }),
    }
}
fn map_next(vm: &mut Vm, a: Args) -> Res<Value> {
    table_next(vm, a, false)
}
fn set_next(vm: &mut Vm, a: Args) -> Res<Value> {
    table_next(vm, a, true)
}

fn string_next(vm: &mut Vm, a: Args) -> Res<Value> {
    match vm.this(a) {
        Value::Obj(o) if matches!(vm.heap.obj(o).kind, Kind::StringIter(..)) => {
            let v = vm.string_step(o);
            give(vm, v)
        }
        _ => wrong(vm, a, "String Iterator"),
    }
}

// ---- generators ----

fn gen_call(vm: &mut Vm, a: Args, how: u8) -> Res<Value> {
    let o = match vm.this(a) {
        Value::Obj(o) if matches!(vm.heap.obj(o).kind, Kind::Generator(_)) => o,
        v => {
            let v = vm.show(&v);
            let name = ["next", "throw", "return"][how as usize];
            return vm.type_error(&format!(
                "{name} method called on incompatible receiver {v}"
            ));
        }
    };
    let v = vm.arg(a, 0);
    Ok(match vm.gen_step(o, how, v)? {
        Stepped::Value(v) => vm.iter_result(v, false),
        Stepped::Done(v) => vm.iter_result(v, true),
        Stepped::Result(v) => v,
    })
}
fn gen_next(vm: &mut Vm, a: Args) -> Res<Value> {
    gen_call(vm, a, 0)
}
fn gen_throw(vm: &mut Vm, a: Args) -> Res<Value> {
    gen_call(vm, a, 1)
}
fn gen_return(vm: &mut Vm, a: Args) -> Res<Value> {
    gen_call(vm, a, 2)
}

// ---- Iterator and its helpers ----

fn constructor(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        return vm.needs_new("Iterator");
    }
    if a.target == Some(vm.callee(a)) {
        return vm.type_error("Abstract class Iterator not directly constructable");
    }
    let p = vm.new_proto(a, P::Iterator)?;
    Ok(Value::Obj(vm.alloc(Some(p), Kind::Ordinary)))
}

fn tag_get(_: &mut Vm, _: Args) -> Res<Value> {
    Ok("Iterator".into())
}
fn ctor_get(vm: &mut Vm, _: Args) -> Res<Value> {
    Ok(Value::Obj(vm.intr.iterator))
}

/// These two properties can be set on objects behind `Iterator.prototype`
/// as if they were plain ones.
fn odd_set(vm: &mut Vm, a: Args, k: Key) -> Res<Value> {
    let Value::Obj(o) = vm.this(a) else {
        return vm.type_error("Iterator.prototype setter called on non-object");
    };
    if o == vm.heap.proto(P::Iterator) {
        return vm.type_error("Cannot assign to this property on Iterator.prototype");
    }
    let v = vm.arg(a, 0);
    if vm.get_own(o, k)?.is_none() {
        vm.create(o, k, v)?;
    } else {
        vm.put(o, k, v)?;
    }
    Ok(Value::Undefined)
}
fn tag_set(vm: &mut Vm, a: Args) -> Res<Value> {
    odd_set(vm, a, Key::Sym(sym::TO_STRING_TAG))
}
fn ctor_set(vm: &mut Vm, a: Args) -> Res<Value> {
    odd_set(vm, a, Key::Str(n::CONSTRUCTOR))
}

fn dispose(vm: &mut Vm, a: Args) -> Res<Value> {
    let this = vm.this(a);
    if let Some(f) = vm.method(&this, n::RETURN)? {
        vm.call(&f, &this, &[])?;
    }
    Ok(Value::Undefined)
}

fn async_dispose(vm: &mut Vm, a: Args) -> Res<Value> {
    fn nothing(_: &mut Vm, _: Args) -> Res<Value> {
        Ok(Value::Undefined)
    }
    let this = vm.this(a);
    let p = vm.new_promise();
    let r = (|| {
        let Some(f) = vm.method(&this, n::RETURN)? else {
            vm.resolve_promise(p, Value::Undefined);
            return Ok(());
        };
        let r = vm.call(&f, &this, &[])?;
        let w = vm.promise_of(&r)?;
        let ok = Value::Obj(vm.native(n::EMPTY, 1, nothing, Vec::new()));
        follow(vm, w, p, ok, Value::Undefined);
        Ok(())
    })();
    rejected(vm, p, r)
}

/// `w.then(ok, err)`, with `p` as the promise of the result.
fn follow(vm: &mut Vm, w: ObjId, p: ObjId, ok: Value, err: Value) {
    let next = Some(Capability {
        promise: Value::Obj(p),
        resolve: Value::Undefined,
        reject: Value::Undefined,
    });
    vm.on_settled(w, Reaction::Then { ok, err, next });
}

/// An error on the way rejects the promise instead.
fn rejected(vm: &mut Vm, p: ObjId, r: Res<()>) -> Res<Value> {
    match r {
        Err(Halt::Throw(e)) => vm.reject_promise(p, e),
        r => r?,
    }
    Ok(Value::Obj(p))
}

fn this_object(vm: &mut Vm, a: Args) -> Res<ObjId> {
    match vm.this(a) {
        Value::Obj(o) => Ok(o),
        v => {
            let v = vm.show(&v);
            vm.type_error(&format!("Iterator helper called on non-object {v}"))
        }
    }
}

/// If there was an error, the iterator is closed.
fn or_close<T>(vm: &mut Vm, i: &Value, r: Res<T>) -> Res<T> {
    if let Err(Halt::Throw(e)) = &r {
        vm.keep(e);
        vm.close_iterator(i, true)?;
    }
    r
}

/// The iterator `this` is, and the function in the first argument.
fn with_fn(vm: &mut Vm, a: Args) -> Res<(Value, Value, Value)> {
    let o = this_object(vm, a)?;
    let f = vm.arg(a, 0);
    let r = vm.need_fn(&f);
    or_close(vm, &Value::Obj(o), r)?;
    let (i, next) = vm.direct(o)?;
    vm.keep(&next);
    Ok((i, next, f))
}

const MAP: u8 = 0;
const FILTER: u8 = 1;
const TAKE: u8 = 2;
const DROP: u8 = 3;
const FLAT_MAP: u8 = 4;
const CONCAT: u8 = 5;

fn helper(vm: &mut Vm, what: u8, iter: Value, next: Value, f: Value, count: f64) -> Value {
    let h = Helper {
        what,
        iter,
        next,
        f,
        count,
        inner: None,
        more: Vec::new(),
        done: false,
        running: false,
        started: false,
    };
    Value::Obj(vm.alloc_as(P::IteratorHelper, Kind::Helper(Box::new(h))))
}

fn map(vm: &mut Vm, a: Args) -> Res<Value> {
    let (i, next, f) = with_fn(vm, a)?;
    Ok(helper(vm, MAP, i, next, f, 0.0))
}
fn filter(vm: &mut Vm, a: Args) -> Res<Value> {
    let (i, next, f) = with_fn(vm, a)?;
    Ok(helper(vm, FILTER, i, next, f, 0.0))
}
fn flat_map(vm: &mut Vm, a: Args) -> Res<Value> {
    let (i, next, f) = with_fn(vm, a)?;
    Ok(helper(vm, FLAT_MAP, i, next, f, 0.0))
}

fn limited(vm: &mut Vm, a: Args, what: u8) -> Res<Value> {
    let o = this_object(vm, a)?;
    let v = vm.arg(a, 0);
    let r = vm.to_number(&v).and_then(|l| {
        let i = crate::conv::to_integer(l);
        if l.is_nan() || i < 0.0 || (i > 9007199254740991.0 && i.is_finite()) {
            let v = vm.show(&v);
            return vm.range_error(&format!("{v} must be positive"));
        }
        Ok(i)
    });
    let limit = or_close(vm, &Value::Obj(o), r)?;
    let (i, next) = vm.direct(o)?;
    vm.keep(&next);
    Ok(helper(vm, what, i, next, Value::Undefined, limit))
}
fn take(vm: &mut Vm, a: Args) -> Res<Value> {
    limited(vm, a, TAKE)
}
fn drop_some(vm: &mut Vm, a: Args) -> Res<Value> {
    limited(vm, a, DROP)
}

fn concat(vm: &mut Vm, a: Args) -> Res<Value> {
    let mut more = Vec::new();
    for v in vm.args_from(a, 0) {
        if v.obj().is_none() {
            let v = vm.show(&v);
            return vm.type_error(&format!("{v} is not an object"));
        }
        let Some(f) = vm.method(&v, sym::ITERATOR)? else {
            let v = vm.show(&v);
            return vm.type_error(&format!("{v} is not iterable"));
        };
        vm.keep(&f);
        more.extend([f, v]);
    }
    // The first pair is to come off first.
    more.reverse();
    let h = helper(
        vm,
        CONCAT,
        Value::Undefined,
        Value::Undefined,
        Value::Undefined,
        0.0,
    );
    if let Value::Obj(o) = h {
        if let Kind::Helper(h) = &mut vm.heap.obj_mut(o).kind {
            h.more = more;
        }
    }
    Ok(h)
}

fn state(vm: &mut Vm, o: ObjId) -> &mut Helper {
    match &mut vm.heap.obj_mut(o).kind {
        Kind::Helper(h) => h,
        _ => unreachable!(),
    }
}

fn this_helper(vm: &mut Vm, a: Args) -> Res<ObjId> {
    match vm.this(a) {
        Value::Obj(o) if matches!(vm.heap.obj(o).kind, Kind::Helper(_)) => {
            if state(vm, o).running {
                return vm.type_error("Generator is already running");
            }
            Ok(o)
        }
        _ => wrong(vm, a, "Iterator Helper"),
    }
}

fn helper_next(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_helper(vm, a)?;
    let h = state(vm, o);
    if h.done {
        return give(vm, None);
    }
    h.started = true;
    h.running = true;
    let r = helper_step(vm, o);
    let h = state(vm, o);
    h.running = false;
    if !matches!(r, Ok(Some(_))) {
        h.done = true;
    }
    give(vm, r?)
}

fn helper_step(vm: &mut Vm, o: ObjId) -> Res<Option<Value>> {
    let h = state(vm, o);
    let what = h.what;
    let (i, next, f) = (h.iter.clone(), h.next.clone(), h.f.clone());
    let counted = |vm: &mut Vm| {
        let h = state(vm, o);
        h.count += 1.0;
        Value::Num(h.count - 1.0)
    };
    loop {
        vm.tick(1)?;
        match what {
            MAP | FILTER => {
                let Some(v) = vm.iterator_step(&i, &next)? else {
                    return Ok(None);
                };
                let c = counted(vm);
                let r = vm.call(&f, &Value::Undefined, &[v.clone(), c]);
                let r = or_close(vm, &i, r)?;
                if what == MAP {
                    return Ok(Some(r));
                }
                if r.truthy() {
                    return Ok(Some(v));
                }
            }
            TAKE => {
                let h = state(vm, o);
                if h.count == 0.0 {
                    vm.close_iterator(&i, false)?;
                    return Ok(None);
                }
                h.count -= 1.0;
                return vm.iterator_step(&i, &next);
            }
            DROP => {
                let h = state(vm, o);
                let more = h.count > 0.0;
                if !more {
                    return vm.iterator_step(&i, &next);
                }
                h.count -= 1.0;
                if !vm.iterator_skip(&i, &next)? {
                    return Ok(None);
                }
            }
            _ => {
                if let Some((x, y)) = state(vm, o).inner.clone() {
                    let r = vm.iterator_step(&x, &y);
                    let r = if what == FLAT_MAP {
                        or_close(vm, &i, r)?
                    } else {
                        r?
                    };
                    if r.is_some() {
                        return Ok(r);
                    }
                    state(vm, o).inner = None;
                }
                let inner = if what == FLAT_MAP {
                    let Some(v) = vm.iterator_step(&i, &next)? else {
                        return Ok(None);
                    };
                    let c = counted(vm);
                    let r = vm.call(&f, &Value::Undefined, &[v, c]);
                    let r = r.and_then(|v| vm.flattenable(&v, false));
                    or_close(vm, &i, r)?
                } else {
                    let h = state(vm, o);
                    let (Some(f), Some(v)) = (h.more.pop(), h.more.pop()) else {
                        return Ok(None);
                    };
                    vm.iterator_from(&v, &f)?
                };
                state(vm, o).inner = Some(inner);
            }
        }
    }
}

fn helper_return(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_helper(vm, a)?;
    let h = state(vm, o);
    if h.done {
        return give(vm, None);
    }
    h.done = true;
    let (i, inner, what) = (h.iter.clone(), h.inner.take(), h.what);
    // One that never began may be asked again on the way.
    h.running = h.started;
    let r = (|| {
        if let Some((x, _)) = inner {
            let r = vm.close_iterator(&x, false);
            if what == FLAT_MAP {
                or_close(vm, &i, r)?;
            } else {
                r?;
            }
        }
        if what != CONCAT {
            vm.close_iterator(&i, false)?;
        }
        Ok(())
    })();
    state(vm, o).running = false;
    r?;
    give(vm, None)
}

fn to_array(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_object(vm, a)?;
    let (i, next) = vm.direct(o)?;
    vm.keep(&next);
    let mut out = Vec::new();
    while let Some(v) = vm.iterator_step(&i, &next)? {
        vm.tick(1)?;
        out.push(v);
    }
    Ok(Value::Obj(vm.new_array(out)))
}

/// Call the function on each value until it says to stop.
fn each(
    vm: &mut Vm,
    a: Args,
    stop: impl Fn(&Value, &Value) -> Option<Value>,
) -> Res<Option<Value>> {
    let (i, next, f) = with_fn(vm, a)?;
    let mut count = 0.0;
    while let Some(v) = vm.iterator_step(&i, &next)? {
        vm.tick(1)?;
        let mark = vm.temps.len();
        let r = vm.call(&f, &Value::Undefined, &[v.clone(), Value::Num(count)]);
        let r = or_close(vm, &i, r)?;
        if let Some(r) = stop(&r, &v) {
            vm.close_iterator(&i, false)?;
            return Ok(Some(r));
        }
        vm.temps.truncate(mark);
        count += 1.0;
    }
    Ok(None)
}

fn for_each(vm: &mut Vm, a: Args) -> Res<Value> {
    each(vm, a, |_, _| None)?;
    Ok(Value::Undefined)
}
fn some(vm: &mut Vm, a: Args) -> Res<Value> {
    let r = each(vm, a, |r, _| r.truthy().then_some(true.into()))?;
    Ok(r.unwrap_or(false.into()))
}
fn every(vm: &mut Vm, a: Args) -> Res<Value> {
    let r = each(vm, a, |r, _| (!r.truthy()).then_some(false.into()))?;
    Ok(r.unwrap_or(true.into()))
}
fn find(vm: &mut Vm, a: Args) -> Res<Value> {
    Ok(each(vm, a, |r, v| r.truthy().then(|| v.clone()))?.unwrap_or_default())
}

fn reduce(vm: &mut Vm, a: Args) -> Res<Value> {
    let (i, next, f) = with_fn(vm, a)?;
    let mut count = 0.0;
    let mut sum = if a.n > 1 {
        vm.arg(a, 1)
    } else {
        count = 1.0;
        match vm.iterator_step(&i, &next)? {
            Some(v) => v,
            None => return vm.type_error("Reduce of a done iterator with no initial value"),
        }
    };
    while let Some(v) = vm.iterator_step(&i, &next)? {
        vm.tick(1)?;
        let r = vm.call(&f, &Value::Undefined, &[sum, v, Value::Num(count)]);
        sum = or_close(vm, &i, r)?;
        count += 1.0;
    }
    Ok(sum)
}

fn from(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let (i, next) = vm.flattenable(&v, true)?;
    vm.keep(&next);
    let p = vm.heap.proto(P::Iterator);
    if let Value::Obj(o) = i {
        let mut at = vm.get_proto(o)?;
        while let Some(x) = at {
            if x == p {
                return Ok(i);
            }
            at = vm.get_proto(x)?;
        }
    }
    Ok(Value::Obj(vm.alloc_as(
        P::WrapForValidIterator,
        Kind::Wrapped(Box::new((i, next))),
    )))
}

fn wrapped(vm: &mut Vm, a: Args) -> Res<(Value, Value)> {
    if let Value::Obj(o) = vm.this(a) {
        if let Kind::Wrapped(x) = &vm.heap.obj(o).kind {
            return Ok((**x).clone());
        }
    }
    wrong(vm, a, "Wrap for valid Iterator")
}
fn wrapped_next(vm: &mut Vm, a: Args) -> Res<Value> {
    let (i, next) = wrapped(vm, a)?;
    vm.call(&next, &i, &[])
}
fn wrapped_return(vm: &mut Vm, a: Args) -> Res<Value> {
    let (i, _) = wrapped(vm, a)?;
    match vm.method(&i, n::RETURN)? {
        Some(f) => vm.call(&f, &i, &[]),
        None => give(vm, None),
    }
}

// ---- `for await` over what isn't async ----

fn from_sync(vm: &mut Vm, a: Args) -> (Value, Value) {
    if let Value::Obj(o) = vm.this(a) {
        if let Kind::AsyncFromSync(x) = &vm.heap.obj(o).kind {
            return (**x).clone();
        }
    }
    (Value::Undefined, Value::Undefined)
}

/// Wait for the value in a result, and give it on.
fn go_on(vm: &mut Vm, r: Value, p: ObjId, i: &Value, close: bool) -> Res<()> {
    fn unwrap(vm: &mut Vm, a: Args) -> Res<Value> {
        let (v, done) = (vm.arg(a, 0), vm.data(a, 0).truthy());
        Ok(vm.iter_result(v, done))
    }
    fn close_it(vm: &mut Vm, a: Args) -> Res<Value> {
        let (e, i) = (vm.arg(a, 0), vm.data(a, 0));
        vm.close_iterator(&i, true)?;
        Err(Halt::Throw(e))
    }
    let Value::Obj(o) = r else {
        let r = vm.show(&r);
        return vm.type_error(&format!("Iterator result {r} is not an object"));
    };
    let done = vm.get(o, n::DONE)?.truthy();
    let v = vm.get(o, n::VALUE)?;
    vm.keep(&v);
    let w = vm.promise_of(&v);
    let w = if !done && close {
        or_close(vm, i, w)?
    } else {
        w?
    };
    let ok = Value::Obj(vm.native(n::EMPTY, 1, unwrap, vec![done.into()]));
    let err = if done || !close {
        Value::Undefined
    } else {
        Value::Obj(vm.native(n::EMPTY, 1, close_it, vec![i.clone()]))
    };
    follow(vm, w, p, ok, err);
    Ok(())
}

fn sync_next(vm: &mut Vm, a: Args) -> Res<Value> {
    let (i, next) = from_sync(vm, a);
    let p = vm.new_promise();
    let args = vm.args_from(a, 0);
    let r = vm.call(&next, &i, &args);
    let r = r.and_then(|r| go_on(vm, r, p, &i, true));
    rejected(vm, p, r)
}

fn sync_return(vm: &mut Vm, a: Args) -> Res<Value> {
    let (i, _) = from_sync(vm, a);
    let p = vm.new_promise();
    let r = (|| {
        let Some(f) = vm.method(&i, n::RETURN)? else {
            let v = vm.arg(a, 0);
            let r = vm.iter_result(v, true);
            vm.resolve_promise(p, r);
            return Ok(());
        };
        let args = vm.args_from(a, 0);
        let r = vm.call(&f, &i, &args)?;
        go_on(vm, r, p, &i, false)
    })();
    rejected(vm, p, r)
}

fn sync_throw(vm: &mut Vm, a: Args) -> Res<Value> {
    let (i, _) = from_sync(vm, a);
    let p = vm.new_promise();
    let r = (|| {
        let Some(f) = vm.method(&i, n::THROW)? else {
            vm.close_iterator(&i, false)?;
            return vm.type_error("The iterator does not provide a 'throw' method");
        };
        let args = vm.args_from(a, 0);
        let r = vm.call(&f, &i, &args)?;
        go_on(vm, r, p, &i, true)
    })();
    rejected(vm, p, r)
}

/// An iterator over a string's characters.
pub fn over_string(vm: &mut Vm, s: JsStr) -> Value {
    Value::Obj(vm.alloc_as(P::StringIterator, Kind::StringIter(Box::new((s, 0)))))
}
