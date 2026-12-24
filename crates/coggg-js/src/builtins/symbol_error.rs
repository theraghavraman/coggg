//! `Symbol`, the errors, and `DisposableStack`.

use super::*;
use crate::string::JsStr;

pub fn setup(vm: &mut Vm) {
    let c = vm.add_class("Symbol", 0, symbol, P::Symbol);
    for (i, name) in sym::NAMES.iter().enumerate() {
        let k = vm.atom(name);
        vm.def(c, k, Value::Sym(SymId(i as u32)), 0);
    }
    vm.add_fns(c, &[("for", 1, symbol_for), ("keyFor", 1, key_for)]);
    let p = vm.heap.proto(P::Symbol);
    vm.add_fns(
        p,
        &[
            ("toString", 0, |vm, a| {
                let s = this_symbol(vm, a)?;
                Ok(vm.key_text(Key::Sym(s)).into())
            }),
            ("valueOf", 0, |vm, a| Ok(Value::Sym(this_symbol(vm, a)?))),
        ],
    );
    vm.add_getter(p, n::DESCRIPTION, "description", |vm, a| {
        let s = this_symbol(vm, a)?;
        let d = vm.heap.symbols[s.0 as usize].0.clone();
        Ok(d.map_or(Value::Undefined, Value::Str))
    });
    let a = vm.atom("[Symbol.toPrimitive]");
    let f = vm.native(
        a,
        1,
        |vm, a| Ok(Value::Sym(this_symbol(vm, a)?)),
        Vec::new(),
    );
    vm.def(p, sym::TO_PRIMITIVE, f, C);
    vm.add_tag(p, "Symbol");

    let mut base = None;
    for (i, (p, name)) in ERRORS.iter().enumerate() {
        let length = if *p == P::AggregateError { 2 } else { 1 };
        let c = vm.add_class(name, length, error, *p);
        if let Kind::Native(f) = &mut vm.heap.obj_mut(c).kind {
            f.data = vec![i.into()];
        }
        match base {
            None => base = Some(c),
            Some(_) => {
                vm.heap.wake(c);
                vm.heap.set_proto(c, base);
            }
        }
        let proto = vm.heap.proto(*p);
        vm.def(proto, n::NAME, *name, WC);
        vm.def(proto, n::MESSAGE, "", WC);
    }
    let c = vm.add_class("SuppressedError", 3, suppressed, P::SuppressedError);
    vm.heap.wake(c);
    vm.heap.set_proto(c, base);
    let proto = vm.heap.proto(P::SuppressedError);
    vm.def(proto, n::NAME, "SuppressedError", WC);
    vm.def(proto, n::MESSAGE, "", WC);
    let p = vm.heap.proto(P::Error);
    vm.add_fn(p, "toString", 0, error_to_string);
    if let Some(c) = base {
        vm.add_fns(
            c,
            &[("isError", 1, is_error), ("captureStackTrace", 2, capture)],
        );
        let k = vm.atom("stackTraceLimit");
        vm.def(c, k, 10, WEC);
    }

    stack_class::<false>(vm, "DisposableStack", P::DisposableStack);
    stack_class::<true>(vm, "AsyncDisposableStack", P::AsyncDisposableStack);
}

/// The class for one kind of stack; `A` says whether it is async.
fn stack_class<const A: bool>(vm: &mut Vm, name: &str, p: P) {
    vm.add_class(name, 0, stack::<A>, p);
    let p = vm.heap.proto(p);
    vm.add_fns(
        p,
        &[
            ("adopt", 2, adopt::<A>),
            ("defer", 1, defer::<A>),
            ("move", 0, move_all::<A>),
            ("use", 1, use_it::<A>),
        ],
    );
    let k = vm.atom("disposed");
    vm.add_getter(p, k, "disposed", |vm, a| {
        let o = this_stack::<A>(vm, a, None)?;
        Ok(state(vm, o).disposed.into())
    });
    vm.add_tag(p, name);
    if A {
        let f = vm.add_fn(p, "disposeAsync", 0, dispose_async);
        vm.def(p, sym::ASYNC_DISPOSE, f, WC);
    } else {
        let f = vm.add_fn(p, "dispose", 0, dispose);
        vm.def(p, sym::DISPOSE, f, WC);
    }
}

fn symbol(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_some() {
        return vm.type_error("Symbol is not a constructor");
    }
    let d = vm.arg(a, 0);
    let d = if d.is_undefined() {
        None
    } else {
        Some(vm.to_str(&d)?)
    };
    Ok(Value::Sym(vm.heap.new_symbol(d, false)))
}

fn this_symbol(vm: &mut Vm, a: Args) -> Res<SymId> {
    match vm.this(a) {
        Value::Sym(s) => return Ok(s),
        Value::Obj(o) => {
            if let Kind::Sym(s) = vm.heap.obj(o).kind {
                return Ok(s);
            }
        }
        _ => {}
    }
    vm.type_error("Symbol method called on a value that is not a Symbol")
}

fn symbol_for(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let k = vm.to_str(&v)?;
    if let Some(s) = vm.symbol_registry.get(&k) {
        return Ok(Value::Sym(*s));
    }
    let s = vm.heap.new_symbol(Some(k.clone()), false);
    vm.symbol_registry.insert(k, s);
    Ok(Value::Sym(s))
}

fn key_for(vm: &mut Vm, a: Args) -> Res<Value> {
    let Value::Sym(s) = vm.arg(a, 0) else {
        let v = vm.arg(a, 0);
        let v = vm.show(&v);
        return vm.type_error(&format!("{v} is not a symbol"));
    };
    let found = vm.symbol_registry.iter().find(|x| *x.1 == s);
    Ok(found.map_or(Value::Undefined, |x| Value::Str(x.0.clone())))
}

impl Vm {
    /// Symbols from `Symbol.for` can't be held weakly.
    pub fn weak_key(&self, v: &Value) -> Option<WeakKey> {
        match v {
            Value::Obj(o) => Some(WeakKey::Obj(*o)),
            Value::Sym(s) if !self.symbol_registry.values().any(|x| x == s) => {
                Some(WeakKey::Sym(*s))
            }
            _ => None,
        }
    }
}

// ---- errors ----

/// Message and cause, as all errors take them.
fn fill(vm: &mut Vm, o: ObjId, message: &Value, options: &Value) -> Res<()> {
    if !message.is_undefined() {
        let m = vm.to_str(message)?;
        vm.def(o, n::MESSAGE, m, WC);
    }
    if let Value::Obj(x) = options {
        if vm.has(*x, n::CAUSE)? {
            let c = vm.get(*x, n::CAUSE)?;
            vm.def(o, n::CAUSE, c, WC);
        }
    }
    vm.add_stack(o);
    Ok(())
}

fn error(vm: &mut Vm, a: Args) -> Res<Value> {
    let which = vm.data(a, 0).num().unwrap_or(0.0) as usize;
    let kind = ERRORS[which].0;
    let p = vm.new_proto(a, kind)?;
    let o = vm.alloc(Some(p), Kind::Error);
    let many = kind == P::AggregateError;
    let i = many as usize;
    let (m, options) = (vm.arg(a, i), vm.arg(a, i + 1));
    fill(vm, o, &m, &options)?;
    if many {
        let list = vm.arg(a, 0);
        let all = vm.list_from(&list)?;
        let all = vm.new_array(all);
        vm.def(o, n::ERRORS, all, WC);
    }
    Ok(Value::Obj(o))
}

fn suppressed(vm: &mut Vm, a: Args) -> Res<Value> {
    let p = vm.new_proto(a, P::SuppressedError)?;
    let o = vm.alloc(Some(p), Kind::Error);
    let m = vm.arg(a, 2);
    if !m.is_undefined() {
        let m = vm.to_str(&m)?;
        vm.def(o, n::MESSAGE, m, WC);
    }
    for (i, name) in ["error", "suppressed"].into_iter().enumerate() {
        let k = vm.atom(name);
        let v = vm.arg(a, i);
        vm.def(o, k, v, WC);
    }
    vm.add_stack(o);
    Ok(Value::Obj(o))
}

fn error_to_string(vm: &mut Vm, a: Args) -> Res<Value> {
    let Value::Obj(o) = vm.this(a) else {
        return vm.type_error("Error.prototype.toString requires that 'this' be an Object");
    };
    let v = vm.get(o, n::NAME)?;
    let name = if v.is_undefined() {
        "Error".into()
    } else {
        vm.to_str(&v)?
    };
    let v = vm.get(o, n::MESSAGE)?;
    let m = if v.is_undefined() {
        JsStr::empty()
    } else {
        vm.to_str(&v)?
    };
    if name.is_empty() {
        return Ok(Value::Str(m));
    }
    if m.is_empty() {
        return Ok(Value::Str(name));
    }
    let head = JsStr::concat(&name, &": ".into());
    Ok(Value::Str(vm.concat(&head, &m)?))
}

fn is_error(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let is = v
        .obj()
        .is_some_and(|o| matches!(vm.heap.obj(o).kind, Kind::Error));
    Ok(is.into())
}

fn capture(vm: &mut Vm, a: Args) -> Res<Value> {
    let Value::Obj(o) = vm.arg(a, 0) else {
        return vm.type_error("Invalid object passed to captureStackTrace");
    };
    vm.add_stack(o);
    Ok(Value::Undefined)
}

// ---- stacks of things to dispose of ----

fn stack<const A: bool>(vm: &mut Vm, a: Args) -> Res<Value> {
    let (p, name) = if A {
        (P::AsyncDisposableStack, "AsyncDisposableStack")
    } else {
        (P::DisposableStack, "DisposableStack")
    };
    if a.target.is_none() {
        return vm.needs_new(name);
    }
    let p = vm.new_proto(a, p)?;
    let d = Disposables {
        is_async: A,
        ..Default::default()
    };
    Ok(Value::Obj(vm.alloc(Some(p), Kind::Stack(Box::new(d)))))
}

fn state(vm: &mut Vm, o: ObjId) -> &mut Disposables {
    match &mut vm.heap.obj_mut(o).kind {
        Kind::Stack(s) => s,
        _ => unreachable!(),
    }
}

fn this_stack<const A: bool>(vm: &mut Vm, a: Args, live: Option<&str>) -> Res<ObjId> {
    if let Value::Obj(o) = vm.this(a) {
        if let Kind::Stack(s) = &vm.heap.obj(o).kind {
            if s.is_async == A {
                if let (Some(what), true) = (live, s.disposed) {
                    let m = format!("Cannot {what} a disposed stack");
                    return vm.throw(P::ReferenceError, &m);
                }
                return Ok(o);
            }
        }
    }
    vm.type_error("Method called on an object that is not a stack of disposables")
}

/// How a thing is disposed of: 0 calls the method on it, 1 calls a function
/// with it, 2 just calls a function; 4 more if an async stack got a method
/// that isn't async.
fn add(vm: &mut Vm, o: ObjId, v: Value, f: Value, how: u8) {
    state(vm, o).list.push((v, f, how));
}

fn use_it<const A: bool>(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_stack::<A>(vm, a, Some("add to"))?;
    let v = vm.arg(a, 0);
    if v.is_nullish() {
        if A {
            add(vm, o, Value::Undefined, Value::Undefined, 0);
        }
        return Ok(v);
    }
    if v.obj().is_none() {
        let s = vm.show(&v);
        return vm.type_error(&format!("{s} is not an object"));
    }
    let mut how = 0;
    let mut f = None;
    if A {
        f = vm.method(&v, sym::ASYNC_DISPOSE)?;
    }
    if f.is_none() {
        f = vm.method(&v, sym::DISPOSE)?;
        how = 4 * A as u8;
    }
    let Some(f) = f else {
        return vm.type_error("The value is not disposable");
    };
    add(vm, o, v.clone(), f, how);
    Ok(v)
}

fn adopt<const A: bool>(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_stack::<A>(vm, a, Some("add to"))?;
    let (v, f) = (vm.arg(a, 0), vm.arg(a, 1));
    vm.need_fn(&f)?;
    add(vm, o, v.clone(), f, 1);
    Ok(v)
}

fn defer<const A: bool>(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_stack::<A>(vm, a, Some("add to"))?;
    let f = vm.arg(a, 0);
    vm.need_fn(&f)?;
    add(vm, o, Value::Undefined, f, 2);
    Ok(Value::Undefined)
}

fn move_all<const A: bool>(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_stack::<A>(vm, a, Some("move"))?;
    let s = state(vm, o);
    s.disposed = true;
    let d = Disposables {
        list: std::mem::take(&mut s.list),
        disposed: false,
        is_async: s.is_async,
    };
    let p = if d.is_async {
        P::AsyncDisposableStack
    } else {
        P::DisposableStack
    };
    Ok(Value::Obj(vm.alloc_as(p, Kind::Stack(Box::new(d)))))
}

fn dispose_one(vm: &mut Vm, (v, f, how): &(Value, Value, u8)) -> Res<Value> {
    vm.keep(v);
    vm.keep(f);
    match how & 3 {
        _ if f.is_undefined() => Ok(Value::Undefined),
        0 => vm.call(f, v, &[]),
        1 => vm.call(f, &Value::Undefined, std::slice::from_ref(v)),
        _ => vm.call(f, &Value::Undefined, &[]),
    }
}

fn dispose(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_stack::<false>(vm, a, None)?;
    let s = state(vm, o);
    s.disposed = true;
    let all = std::mem::take(&mut s.list);
    let mut error: Option<Value> = None;
    for x in all.iter().rev() {
        vm.keep(&x.0);
        vm.keep(&x.1);
    }
    for x in all.iter().rev() {
        match dispose_one(vm, x) {
            Err(Halt::Throw(e)) => {
                error = Some(match error {
                    Some(old) => vm.suppressed_error(e, old),
                    None => e,
                });
            }
            r => drop(r?),
        }
    }
    match error {
        Some(e) => Err(Halt::Throw(e)),
        None => Ok(Value::Undefined),
    }
}

/// Written in JavaScript, as it waits for each. `next` disposes of the last
/// thing: it gives nothing at the end, or a list with what to wait for.
const DISPOSE_ASYNC: &str = "(function (next, suppress) {
  return async function (stack) {
    let error, failed = false, needed = false, waited = false;
    for (;;) {
      try {
        const step = next(stack);
        if (step === undefined) break;
        if (step === null) { needed = true; continue; }
        waited = true;
        await step.value;
      } catch (e) {
        error = failed ? suppress(e, error) : e;
        failed = true;
      }
    }
    if (needed && !waited) await undefined;
    if (failed) throw error;
  };
})";

fn dispose_async(vm: &mut Vm, a: Args) -> Res<Value> {
    fn next(vm: &mut Vm, a: Args) -> Res<Value> {
        let Value::Obj(o) = vm.arg(a, 0) else {
            return Ok(Value::Undefined);
        };
        let Some(x) = state(vm, o).list.pop() else {
            return Ok(Value::Undefined);
        };
        if x.1.is_undefined() {
            return Ok(Value::Null);
        }
        let r = dispose_one(vm, &x);
        let r = match r {
            Err(Halt::Throw(e)) => return Err(Halt::Throw(e)),
            r => r?,
        };
        let o = vm.new_object();
        let r = if x.2 & 4 != 0 { Value::Undefined } else { r };
        vm.def(o, n::VALUE, r, WEC);
        Ok(Value::Obj(o))
    }
    fn suppress(vm: &mut Vm, a: Args) -> Res<Value> {
        let (e, old) = (vm.arg(a, 0), vm.arg(a, 1));
        Ok(vm.suppressed_error(e, old))
    }
    let o = match this_stack::<true>(vm, a, None) {
        Ok(o) => o,
        Err(Halt::Throw(e)) => {
            let p = vm.new_promise();
            vm.reject_promise(p, e);
            return Ok(Value::Obj(p));
        }
        Err(h) => return Err(h),
    };
    if state(vm, o).disposed {
        return Ok(Value::Obj(vm.settled(Value::Undefined)));
    }
    state(vm, o).disposed = true;
    let f = match vm.internal.get("disposeAsync").cloned() {
        Some(f) => f,
        None => {
            let x = Value::Obj(vm.native(n::EMPTY, 0, next, Vec::new()));
            let y = Value::Obj(vm.native(n::EMPTY, 0, suppress, Vec::new()));
            vm.internal_fn("disposeAsync", DISPOSE_ASYNC, &[x, y])?
        }
    };
    vm.call(&f, &Value::Undefined, &[Value::Obj(o)])
}
