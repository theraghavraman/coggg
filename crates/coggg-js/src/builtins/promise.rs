//! `Promise`, async generators, and the queue of what is left to do.

use super::*;
use crate::code::Op;
use crate::string::JsStr;

pub fn setup(vm: &mut Vm) {
    let c = vm.add_class("Promise", 1, constructor, P::Promise);
    vm.intr.promise = c;
    vm.add_getter(c, sym::SPECIES, "[Symbol.species]", return_this);
    vm.add_fns(
        c,
        &[
            ("all", 1, all),
            ("allSettled", 1, all_settled),
            ("any", 1, any),
            ("race", 1, race),
            ("resolve", 1, resolve),
            ("reject", 1, reject),
            ("withResolvers", 0, with_resolvers),
            ("try", 1, promise_try),
        ],
    );
    let p = vm.heap.proto(P::Promise);
    vm.intr.promise_then = vm.add_fn(p, "then", 2, then);
    vm.add_fns(p, &[("catch", 1, catch), ("finally", 1, finally)]);
    vm.add_tag(p, "Promise");
    let g = vm.heap.proto(P::AsyncGenerator);
    vm.add_fns(
        g,
        &[
            ("next", 1, gen_next),
            ("return", 1, gen_return),
            ("throw", 1, gen_throw),
        ],
    );
    vm.add_tag(g, "AsyncGenerator");
}

impl Vm {
    pub fn new_promise(&mut self) -> ObjId {
        let p = Promise {
            state: State::Pending,
            value: Value::Undefined,
            reactions: Vec::new(),
            handled: false,
        };
        self.alloc_as(P::Promise, Kind::Promise(Box::new(p)))
    }

    fn as_promise(&mut self, o: ObjId) -> Option<&mut Promise> {
        match &mut self.heap.obj_mut(o).kind {
            Kind::Promise(p) => Some(p),
            _ => None,
        }
    }

    fn settle(&mut self, p: ObjId, state: State, v: Value) {
        let Some(x) = self.as_promise(p) else { return };
        if x.state != State::Pending {
            return;
        }
        x.state = state;
        x.value = v.clone();
        let all = std::mem::take(&mut x.reactions);
        if state == State::Rejected && !x.handled {
            self.unhandled.push(p);
        }
        for r in all {
            self.jobs.push_back(Job::React(r, state, v.clone()));
        }
    }

    /// What a promise's `resolve` function does.
    pub fn resolve_promise(&mut self, p: ObjId, v: Value) {
        let Value::Obj(o) = v else {
            return self.settle(p, State::Fulfilled, v);
        };
        if o == p {
            let e = self.make_error(
                P::TypeError,
                "Chaining cycle detected for promise #<Promise>",
            );
            return self.settle(p, State::Rejected, e);
        }
        self.guard(p);
        self.keep(&v);
        match self.get(o, n::THEN) {
            Ok(f) if self.callable(&f) => self.jobs.push_back(Job::Thenable(p, v, f)),
            Ok(_) => self.settle(p, State::Fulfilled, v),
            Err(Halt::Throw(e)) => self.settle(p, State::Rejected, e),
            Err(Halt::Stop) => {}
        }
    }

    pub fn reject_promise(&mut self, p: ObjId, v: Value) {
        self.settle(p, State::Rejected, v);
    }

    /// A promise for any value: itself if it is one.
    pub fn promise_of(&mut self, v: &Value) -> Res<ObjId> {
        if let Value::Obj(o) = v {
            if self.as_promise(*o).is_some() {
                let c = self.get(*o, n::CONSTRUCTOR)?;
                if c.obj() == Some(self.intr.promise) {
                    return Ok(*o);
                }
            }
        }
        let p = self.new_promise();
        self.resolve_promise(p, v.clone());
        Ok(p)
    }

    /// A promise that is fulfilled already.
    pub fn settled(&mut self, v: Value) -> ObjId {
        let p = self.new_promise();
        self.resolve_promise(p, v);
        p
    }

    /// Do something when a promise is settled, or soon if it is already.
    pub fn on_settled(&mut self, p: ObjId, r: Reaction) {
        let Some(x) = self.as_promise(p) else { return };
        x.handled = true;
        if x.state == State::Pending {
            x.reactions.push(r);
            return;
        }
        let (state, v) = (x.state, x.value.clone());
        self.jobs.push_back(Job::React(r, state, v));
    }

    pub fn promise_state(&self, p: ObjId) -> Option<(State, Value)> {
        match &self.heap.obj(p).kind {
            Kind::Promise(p) => Some((p.state, p.value.clone())),
            _ => None,
        }
    }

    /// The two functions a promise is settled with; only the first call of
    /// either counts.
    pub fn resolving_functions(&mut self, p: ObjId) -> (Value, Value) {
        fn go(vm: &mut Vm, a: Args) -> Res<Value> {
            if let Value::Env(e) = vm.data(a, 1) {
                let done = &mut vm.heap.envs[e.0 as usize].vals[0];
                if std::mem::replace(done, Value::Bool(true)).truthy() {
                    return Ok(Value::Undefined);
                }
            }
            let v = vm.arg(a, 0);
            if let Value::Obj(p) = vm.data(a, 0) {
                if vm.data(a, 2).truthy() {
                    vm.resolve_promise(p, v);
                } else {
                    vm.reject_promise(p, v);
                }
            }
            Ok(Value::Undefined)
        }
        let done = self.heap.alloc_env(NO_ENV, vec![Value::Bool(false)]);
        let make = |vm: &mut Vm, ok: bool| {
            let d = vec![Value::Obj(p), Value::Env(done), ok.into()];
            Value::Obj(vm.native(n::EMPTY, 1, go, d))
        };
        (make(self, true), make(self, false))
    }

    /// A new promise of a class, with its two functions. For the usual
    /// class they aren't made: `undefined` stands for them.
    pub fn new_capability(&mut self, c: &Value) -> Res<Capability> {
        if c.obj() == Some(self.intr.promise) {
            return Ok(Capability {
                promise: Value::Obj(self.new_promise()),
                resolve: Value::Undefined,
                reject: Value::Undefined,
            });
        }
        self.capability(c)
    }

    fn capability(&mut self, c: &Value) -> Res<Capability> {
        fn executor(vm: &mut Vm, a: Args) -> Res<Value> {
            if !vm.data(a, 0).is_undefined() || !vm.data(a, 1).is_undefined() {
                return vm.type_error(
                    "Promise executor has already been invoked with non-undefined arguments",
                );
            }
            let (x, y) = (vm.arg(a, 0), vm.arg(a, 1));
            vm.set_data(a, 0, x);
            vm.set_data(a, 1, y);
            Ok(Value::Undefined)
        }
        if !self.is_constructor(c) {
            let s = self.show(c);
            return self.type_error(&format!("{s} is not a constructor"));
        }
        let Value::Obj(c) = *c else { unreachable!() };
        let data = vec![Value::Undefined, Value::Undefined];
        let e = self.native(n::EMPTY, 2, executor, data);
        let promise = self.construct(c, &[Value::Obj(e)], c)?;
        let (mut resolve, mut reject) = (Value::Undefined, Value::Undefined);
        if let Kind::Native(x) = &self.heap.obj(e).kind {
            (resolve, reject) = (x.data[0].clone(), x.data[1].clone());
        }
        if !self.callable(&resolve) || !self.callable(&reject) {
            return self.type_error("Promise resolve or reject function is not callable");
        }
        Ok(Capability {
            promise,
            resolve,
            reject,
        })
    }

    /// The same, always with functions.
    fn full_capability(&mut self, c: &Value) -> Res<Capability> {
        if c.obj() == Some(self.intr.promise) {
            let p = self.new_promise();
            let (resolve, reject) = self.resolving_functions(p);
            return Ok(Capability {
                promise: Value::Obj(p),
                resolve,
                reject,
            });
        }
        self.capability(c)
    }

    pub fn cap_resolve(&mut self, c: &Capability, v: Value) -> Res<()> {
        match (&c.resolve, &c.promise) {
            (Value::Undefined, Value::Obj(p)) => self.resolve_promise(*p, v),
            (f, _) => drop(self.call(f, &Value::Undefined, &[v])?),
        }
        Ok(())
    }

    pub fn cap_reject(&mut self, c: &Capability, v: Value) -> Res<()> {
        match (&c.reject, &c.promise) {
            (Value::Undefined, Value::Obj(p)) => self.reject_promise(*p, v),
            (f, _) => drop(self.call(f, &Value::Undefined, &[v])?),
        }
        Ok(())
    }

    fn keep_cap(&mut self, c: &Capability) {
        self.keep(&c.promise);
        self.keep(&c.resolve);
        self.keep(&c.reject);
    }

    /// Settle with what a function gave.
    fn cap_settle(&mut self, c: &Capability, r: Res<Value>) -> Res<()> {
        match r {
            Ok(v) => self.cap_resolve(c, v),
            Err(Halt::Throw(e)) => self.cap_reject(c, e),
            Err(h) => Err(h),
        }
    }

    pub fn run_job(&mut self, j: Job) -> Res<()> {
        match j {
            Job::Call(f, args) => {
                self.keep(&f);
                args.iter().for_each(|a| self.keep(a));
                self.call(&f, &Value::Undefined, &args)?;
            }
            Job::Thenable(p, v, then) => {
                self.guard(p);
                self.keep(&v);
                self.keep(&then);
                if let (Value::Obj(o), true) = (&v, then.obj() == Some(self.intr.promise_then)) {
                    if self.plain_promise(*o) {
                        // One promise follows another: no functions needed.
                        let next = Capability {
                            promise: Value::Obj(p),
                            resolve: Value::Undefined,
                            reject: Value::Undefined,
                        };
                        let r = Reaction::Then {
                            ok: Value::Undefined,
                            err: Value::Undefined,
                            next: Some(next),
                        };
                        self.on_settled(*o, r);
                        return Ok(());
                    }
                }
                let (a, b) = self.resolving_functions(p);
                match self.call(&then, &v, &[a, b.clone()]) {
                    Err(Halt::Throw(e)) => drop(self.call(&b, &Value::Undefined, &[e])?),
                    r => drop(r?),
                }
            }
            Job::React(Reaction::Resume(co), state, v) => {
                self.guard(co);
                self.keep(&v);
                let how = (state == State::Rejected) as u8;
                if let Kind::AsyncGenerator(g) = &mut self.heap.obj_mut(co).kind {
                    g.waiting = false;
                    self.gen_go(co, how, v)?;
                    self.gen_drain(co)?;
                } else {
                    self.resume(co, how, v)?;
                }
            }
            Job::React(Reaction::Then { ok, err, next }, state, v) => {
                self.keep(&v);
                if let Some(c) = &next {
                    self.keep_cap(c);
                }
                let f = if state == State::Fulfilled { ok } else { err };
                if f.is_undefined() {
                    if let Some(c) = &next {
                        if state == State::Fulfilled {
                            self.cap_resolve(c, v)?;
                        } else {
                            self.cap_reject(c, v)?;
                        }
                    }
                    return Ok(());
                }
                self.keep(&f);
                let r = self.call(&f, &Value::Undefined, &[v]);
                match &next {
                    Some(c) => self.cap_settle(c, r)?,
                    None => drop(r?),
                }
            }
        }
        Ok(())
    }

    /// A promise of the usual class, with nothing of its own.
    fn plain_promise(&mut self, o: ObjId) -> bool {
        let p = self.heap.proto(P::Promise);
        let x = self.heap.obj(o);
        let plain = matches!(x.kind, Kind::Promise(_)) && x.slots.is_empty();
        if !plain || self.heap.proto_of(o) != Some(p) {
            return false;
        }
        match self.heap.find(p, Key::Str(n::CONSTRUCTOR)) {
            Some((slot, _)) => {
                self.heap.obj(p).slots[slot as usize].obj() == Some(self.intr.promise)
            }
            None => false,
        }
    }

    /// `p.then(ok, err)` for the engine's own functions.
    pub fn when_settled(&mut self, p: ObjId, ok: NativeFn, err: NativeFn, data: Vec<Value>) {
        let a = self.native(n::EMPTY, 1, ok, data.clone());
        let b = self.native(n::EMPTY, 1, err, data);
        self.on_settled(
            p,
            Reaction::Then {
                ok: Value::Obj(a),
                err: Value::Obj(b),
                next: None,
            },
        );
    }

    // ---- async generators ----

    fn gen_state(&mut self, g: ObjId) -> Option<&mut AsyncGenerator> {
        match &mut self.heap.obj_mut(g).kind {
            Kind::AsyncGenerator(g) => Some(g),
            _ => None,
        }
    }

    /// Answer the call that waits longest.
    fn gen_answer(&mut self, g: ObjId, r: Result<Value, Value>, done: bool) -> Res<()> {
        let Some((_, _, c)) = self.gen_state(g).and_then(|g| g.queue.pop_front()) else {
            return Ok(());
        };
        self.keep_cap(&c);
        match r {
            Ok(v) => {
                let r = self.iter_result(v, done);
                self.cap_resolve(&c, r)
            }
            Err(e) => self.cap_reject(&c, e),
        }
    }

    fn gen_go(&mut self, g: ObjId, how: u8, v: Value) -> Res<()> {
        let r = self.resume(g, how, v);
        let end = match r {
            Ok(v) => match self.signal {
                Signal::Await => {
                    if let Some(g) = self.gen_state(g) {
                        g.waiting = true;
                    }
                    return Ok(());
                }
                Signal::Yield => {
                    self.resumed = 0;
                    self.keep(&v);
                    return self.gen_answer(g, Ok(v), false);
                }
                Signal::Done => Ok(v),
            },
            Err(Halt::Throw(e)) => Err(e),
            Err(h) => return Err(h),
        };
        if let Some(g) = self.gen_state(g) {
            g.done = true;
        }
        let (Ok(v) | Err(v)) = &end;
        self.keep(v);
        self.gen_answer(g, end, true)
    }

    /// Serve the calls that wait, as far as possible.
    fn gen_drain(&mut self, g: ObjId) -> Res<()> {
        loop {
            self.tick(1)?;
            let Some(x) = self.gen_state(g) else {
                return Ok(());
            };
            if x.co.running || x.waiting || x.draining {
                return Ok(());
            }
            let Some((how, v, _)) = x.queue.front() else {
                return Ok(());
            };
            let (how, v) = (*how, v.clone());
            if how != 0 && x.co.fresh && !x.done {
                x.done = true;
                x.co = Coroutine::default();
            }
            let delegates =
                |f: &Frame| matches!(f.code.ops[f.pc as usize - 1], Op::YieldStar { .. });
            let inner = !x.done && how == 2 && x.co.frame.as_deref().is_some_and(delegates);
            if !x.done && !inner {
                self.gen_go(g, how, v)?;
                continue;
            }
            match how {
                0 => self.gen_answer(g, Ok(Value::Undefined), true)?,
                1 => self.gen_answer(g, Err(v), true)?,
                _ => {
                    x.draining = true;
                    match self.promise_of(&v) {
                        Ok(p) => {
                            self.when_settled(
                                p,
                                returned,
                                return_failed,
                                vec![Value::Obj(g), inner.into()],
                            );
                            return Ok(());
                        }
                        Err(Halt::Throw(e)) => {
                            if let Some(x) = self.gen_state(g) {
                                x.draining = false;
                            }
                            if inner {
                                self.gen_go(g, 1, e)?;
                            } else {
                                self.gen_answer(g, Err(e), true)?;
                            }
                        }
                        Err(h) => return Err(h),
                    }
                }
            }
        }
    }
}

fn after_return(vm: &mut Vm, a: Args, ok: bool) -> Res<Value> {
    let v = vm.arg(a, 0);
    if let Value::Obj(g) = vm.data(a, 0) {
        if let Some(x) = vm.gen_state(g) {
            x.draining = false;
        }
        if vm.data(a, 1).truthy() {
            // `yield*` hears of a `return` only now.
            vm.gen_go(g, if ok { 2 } else { 1 }, v)?;
        } else {
            vm.gen_answer(g, if ok { Ok(v) } else { Err(v) }, true)?;
        }
        vm.gen_drain(g)?;
    }
    Ok(Value::Undefined)
}
fn returned(vm: &mut Vm, a: Args) -> Res<Value> {
    after_return(vm, a, true)
}
fn return_failed(vm: &mut Vm, a: Args) -> Res<Value> {
    after_return(vm, a, false)
}

fn gen_call(vm: &mut Vm, a: Args, how: u8) -> Res<Value> {
    let p = vm.new_promise();
    let g = match vm.this(a) {
        Value::Obj(g) if vm.gen_state(g).is_some() => g,
        v => {
            let v = vm.show(&v);
            let e = format!("next method called on incompatible receiver {v}");
            let e = vm.make_error(P::TypeError, &e);
            vm.reject_promise(p, e);
            return Ok(Value::Obj(p));
        }
    };
    let c = Capability {
        promise: Value::Obj(p),
        resolve: Value::Undefined,
        reject: Value::Undefined,
    };
    let v = vm.arg(a, 0);
    if let Some(x) = vm.gen_state(g) {
        x.queue.push_back((how, v, c));
    }
    vm.gen_drain(g)?;
    Ok(Value::Obj(p))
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

// ---- Promise ----

fn constructor(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        return vm.type_error("Promise constructor cannot be invoked without 'new'");
    }
    let f = vm.arg(a, 0);
    if !vm.callable(&f) {
        let f = vm.show(&f);
        return vm.type_error(&format!("Promise resolver {f} is not a function"));
    }
    let proto = vm.new_proto(a, P::Promise)?;
    let p = vm.new_promise();
    vm.heap.set_proto(p, Some(proto));
    let (ok, err) = vm.resolving_functions(p);
    match vm.call(&f, &Value::Undefined, &[ok, err.clone()]) {
        Err(Halt::Throw(e)) => drop(vm.call(&err, &Value::Undefined, &[e])?),
        r => drop(r?),
    }
    Ok(Value::Obj(p))
}

/// `this` must be a class of promises.
fn class(vm: &mut Vm, a: Args, name: &str) -> Res<ObjId> {
    match vm.this(a) {
        Value::Obj(c) => Ok(c),
        _ => vm.type_error(&format!("Promise.{name} called on non-object")),
    }
}

fn resolve_with(vm: &mut Vm, c: ObjId, v: Value) -> Res<Value> {
    if let Value::Obj(o) = v {
        if vm.as_promise(o).is_some() && vm.get(o, n::CONSTRUCTOR)?.obj() == Some(c) {
            return Ok(v);
        }
    }
    let cap = vm.new_capability(&Value::Obj(c))?;
    vm.cap_resolve(&cap, v)?;
    Ok(cap.promise)
}

fn resolve(vm: &mut Vm, a: Args) -> Res<Value> {
    let c = class(vm, a, "resolve")?;
    let v = vm.arg(a, 0);
    resolve_with(vm, c, v)
}

fn reject(vm: &mut Vm, a: Args) -> Res<Value> {
    let c = class(vm, a, "reject")?;
    let cap = vm.new_capability(&Value::Obj(c))?;
    let v = vm.arg(a, 0);
    vm.cap_reject(&cap, v)?;
    Ok(cap.promise)
}

fn with_resolvers(vm: &mut Vm, a: Args) -> Res<Value> {
    let c = class(vm, a, "withResolvers")?;
    let cap = vm.full_capability(&Value::Obj(c))?;
    let o = vm.new_object();
    vm.def(o, n::PROMISE, cap.promise, WEC);
    vm.def(o, n::RESOLVE, cap.resolve, WEC);
    vm.def(o, n::REJECT, cap.reject, WEC);
    Ok(Value::Obj(o))
}

fn promise_try(vm: &mut Vm, a: Args) -> Res<Value> {
    let c = class(vm, a, "try")?;
    let f = vm.arg(a, 0);
    let args = vm.args_from(a, 1);
    match vm.call(&f, &Value::Undefined, &args) {
        Ok(v) => resolve_with(vm, c, v),
        Err(Halt::Throw(e)) => {
            vm.keep(&e);
            let cap = vm.new_capability(&Value::Obj(c))?;
            vm.cap_reject(&cap, e)?;
            Ok(cap.promise)
        }
        Err(h) => Err(h),
    }
}

fn then(vm: &mut Vm, a: Args) -> Res<Value> {
    let this = vm.this(a);
    let p = match this {
        Value::Obj(p) if vm.as_promise(p).is_some() => p,
        _ => return vm.wrong_this(a, "Promise.prototype.then"),
    };
    let usual = vm.intr.promise;
    let c = vm.species(p, usual)?;
    let cap = vm.new_capability(&Value::Obj(c))?;
    let handler = |vm: &Vm, i: usize| {
        let f = vm.arg(a, i);
        if vm.callable(&f) {
            f
        } else {
            Value::Undefined
        }
    };
    let r = Reaction::Then {
        ok: handler(vm, 0),
        err: handler(vm, 1),
        next: Some(cap.clone()),
    };
    vm.on_settled(p, r);
    Ok(cap.promise)
}

fn invoke_then(vm: &mut Vm, p: &Value, args: &[Value]) -> Res<Value> {
    let f = vm.get_v(p, n::THEN)?;
    vm.need_fn(&f)?;
    vm.call(&f, p, args)
}

fn catch(vm: &mut Vm, a: Args) -> Res<Value> {
    let (p, f) = (vm.this(a), vm.arg(a, 0));
    invoke_then(vm, &p, &[Value::Undefined, f])
}

fn finally(vm: &mut Vm, a: Args) -> Res<Value> {
    fn after(vm: &mut Vm, a: Args) -> Res<Value> {
        let (f, c, ok) = (vm.data(a, 0), vm.data(a, 1), vm.data(a, 2));
        let r = vm.call(&f, &Value::Undefined, &[])?;
        let Value::Obj(c) = c else { unreachable!() };
        let p = resolve_with(vm, c, r)?;
        vm.keep(&p);
        let v = vm.arg(a, 0);
        let g = vm.native(n::EMPTY, 0, give, vec![v, ok]);
        invoke_then(vm, &p, &[Value::Obj(g)])
    }
    fn give(vm: &mut Vm, a: Args) -> Res<Value> {
        let v = vm.data(a, 0);
        if vm.data(a, 1).truthy() {
            Ok(v)
        } else {
            Err(Halt::Throw(v))
        }
    }
    let this = vm.this(a);
    let Value::Obj(p) = this else {
        return vm.type_error("Promise.prototype.finally called on a non-object");
    };
    let usual = vm.intr.promise;
    let c = vm.species(p, usual)?;
    let f = vm.arg(a, 0);
    if !vm.callable(&f) {
        return invoke_then(vm, &this, &[f.clone(), f]);
    }
    let make = |vm: &mut Vm, ok: bool| {
        let d = vec![f.clone(), Value::Obj(c), ok.into()];
        Value::Obj(vm.native(n::EMPTY, 1, after, d))
    };
    let (x, y) = (make(vm, true), make(vm, false));
    invoke_then(vm, &this, &[x, y])
}

#[derive(Clone, Copy, PartialEq)]
enum Many {
    All,
    Settled,
    Any,
    Race,
}

fn many(vm: &mut Vm, a: Args, how: Many, name: &str) -> Res<Value> {
    let c = class(vm, a, name)?;
    let cap = vm.full_capability(&Value::Obj(c))?;
    vm.keep_cap(&cap);
    let r = many_go(vm, a, c, &cap, how);
    if let Err(Halt::Throw(e)) = r {
        vm.cap_reject(&cap, e)?;
        return Ok(cap.promise);
    }
    r?;
    Ok(cap.promise)
}

/// Shared by the functions for each promise: the results, how many are
/// missing, and what to call at the end.
fn many_go(vm: &mut Vm, a: Args, c: ObjId, cap: &Capability, how: Many) -> Res<()> {
    let f = vm.get(c, n::RESOLVE)?;
    if !vm.callable(&f) {
        return vm.type_error("Promise resolve or reject function is not callable");
    }
    let list = vm.arg(a, 0);
    let results = vm.new_array(Vec::new());
    let end = if how == Many::Any {
        cap.reject.clone()
    } else {
        cap.resolve.clone()
    };
    let shared = vec![Value::Num(1.0), Value::Obj(results), end];
    let env = vm.heap.alloc_env(NO_ENV, shared);
    vm.temps.push(Value::Env(env));
    let mut i = 0;
    vm.iterate(&list, |vm, v| {
        let p = vm.call(&f, &Value::Obj(c), &[v])?;
        if how == Many::Race {
            invoke_then(vm, &p, &[cap.resolve.clone(), cap.reject.clone()])?;
            return Ok(());
        }
        let done = vm.heap.alloc_env(NO_ENV, vec![Value::Bool(false)]);
        let make = |vm: &mut Vm, kind: u32| {
            let d = vec![
                Value::Env(done),
                Value::Env(env),
                Value::Num(i as f64),
                kind.into(),
                (how == Many::Any).into(),
            ];
            Value::Obj(vm.native(n::EMPTY, 1, one_done, d))
        };
        vm.heap.obj_mut(results).elems.push(Value::Undefined);
        let (x, y) = match how {
            Many::All => (make(vm, 0), cap.reject.clone()),
            Many::Settled => (make(vm, 1), make(vm, 2)),
            _ => (cap.resolve.clone(), make(vm, 0)),
        };
        let left = &mut vm.heap.envs[env.0 as usize].vals[0];
        *left = Value::Num(left.num().unwrap_or(0.0) + 1.0);
        i += 1;
        invoke_then(vm, &p, &[x, y])?;
        Ok(())
    })?;
    if how != Many::Race {
        one_less(vm, env, how == Many::Any)?;
    }
    Ok(())
}

fn one_less(vm: &mut Vm, env: EnvId, any: bool) -> Res<()> {
    let vals = &mut vm.heap.envs[env.0 as usize].vals;
    let left = vals[0].num().unwrap_or(0.0) - 1.0;
    vals[0] = Value::Num(left);
    if left > 0.0 {
        return Ok(());
    }
    let (results, end) = (vals[1].clone(), vals[2].clone());
    let v = if any {
        let e = vm.make_error(P::AggregateError, "All promises were rejected");
        if let Value::Obj(o) = e {
            vm.def(o, n::ERRORS, results, WC);
        }
        e
    } else {
        results
    };
    vm.call(&end, &Value::Undefined, &[v])?;
    Ok(())
}

fn one_done(vm: &mut Vm, a: Args) -> Res<Value> {
    let (Value::Env(done), Value::Env(env)) = (vm.data(a, 0), vm.data(a, 1)) else {
        return Ok(Value::Undefined);
    };
    let done = &mut vm.heap.envs[done.0 as usize].vals[0];
    if std::mem::replace(done, Value::Bool(true)).truthy() {
        return Ok(Value::Undefined);
    }
    let v = vm.arg(a, 0);
    let v = match vm.data(a, 3).num() {
        Some(0.0) => v,
        k => {
            let ok = k == Some(1.0);
            let o = vm.new_object();
            let status = if ok { "fulfilled" } else { "rejected" };
            vm.def(o, n::STATUS, status, WEC);
            vm.def(o, if ok { n::VALUE } else { n::REASON }, v, WEC);
            Value::Obj(o)
        }
    };
    let i = vm.data(a, 2).num().unwrap_or(0.0) as usize;
    let vals = &vm.heap.envs[env.0 as usize].vals;
    if let Some(l) = vals[1].obj() {
        if let Some(slot) = vm.heap.obj_mut(l).elems.get_mut(i) {
            *slot = v;
        }
    }
    let any = vm.data(a, 4).truthy();
    one_less(vm, env, any)?;
    Ok(Value::Undefined)
}

fn all(vm: &mut Vm, a: Args) -> Res<Value> {
    many(vm, a, Many::All, "all")
}
fn all_settled(vm: &mut Vm, a: Args) -> Res<Value> {
    many(vm, a, Many::Settled, "allSettled")
}
fn any(vm: &mut Vm, a: Args) -> Res<Value> {
    many(vm, a, Many::Any, "any")
}
fn race(vm: &mut Vm, a: Args) -> Res<Value> {
    many(vm, a, Many::Race, "race")
}

/// A promise's state, for the console.
pub fn describe(vm: &Vm, p: ObjId) -> Option<(JsStr, Value)> {
    let (s, v) = vm.promise_state(p)?;
    let s = match s {
        State::Pending => "<pending>",
        State::Fulfilled => "",
        State::Rejected => "<rejected> ",
    };
    Some((s.into(), v))
}
