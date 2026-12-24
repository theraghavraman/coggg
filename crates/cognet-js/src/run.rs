//! The loop that runs instructions, and how functions stop in the middle and
//! go on later.

use crate::code::*;
use crate::conv;
use crate::heap::*;
use crate::names as n;
use crate::ops::{modulo, Math};
use crate::string::JsStr;
use crate::value::*;
use crate::vm::*;
use std::cmp::Ordering;
use std::rc::Rc;

/// How to go on after an instruction.
pub(crate) enum Flow {
    Next,
    /// Another function is running now.
    Reload,
    Return(Value),
}

/// What to do after an error went up through functions without a handler.
enum Unwound {
    Go,
    Return(Value),
    Fail(Halt),
}

impl Vm {
    /// Run the function that was entered last until it returns.
    pub fn run(&mut self) -> Res<Value> {
        match self.quick_entry() {
            Some(to) => self.run_from(to),
            None => self.run_with(None),
        }
    }

    /// The same, in machine code from this place on.
    pub(crate) fn run_from(&mut self, to: usize) -> Res<Value> {
        let entry = self.frames.len();
        let pc = self.pc;
        let native = std::mem::replace(&mut self.in_native, false);
        let temps = std::mem::replace(&mut self.temps_from, self.temps.len());
        let r = match self.run_native(to) {
            Ok(Flow::Return(v)) => Ok(v),
            Ok(_) => self.run_on(entry, None),
            Err(h) => self.run_on(entry, Some(h)),
        };
        self.pc = pc;
        self.in_native = native;
        self.temps.truncate(self.temps_from);
        self.temps_from = temps;
        r
    }

    fn run_with(&mut self, first: Option<Halt>) -> Res<Value> {
        let entry = self.frames.len();
        let pc = self.pc;
        let native = std::mem::replace(&mut self.in_native, false);
        let temps = std::mem::replace(&mut self.temps_from, self.temps.len());
        if first.is_some() {
            self.pc = self.frames[entry - 1].pc.saturating_sub(1) as usize;
        }
        let r = self.run_on(entry, first);
        self.pc = pc;
        self.in_native = native;
        self.temps.truncate(self.temps_from);
        self.temps_from = temps;
        r
    }

    /// Run until the function that is the `entry`th is done, after an error if
    /// there is one.
    fn run_on(&mut self, entry: usize, mut error: Option<Halt>) -> Res<Value> {
        loop {
            if let Some(h) = error.take() {
                match self.unwind(h, entry) {
                    Unwound::Go => {}
                    Unwound::Return(v) => return Ok(v),
                    Unwound::Fail(h) => return Err(h),
                }
            }
            match self.exec() {
                Ok(v) => return Ok(v),
                Err(h) => error = Some(h),
            }
        }
    }

    fn unwind(&mut self, h: Halt, entry: usize) -> Unwound {
        let Halt::Throw(v) = h else {
            self.frames.truncate(entry - 1);
            return Unwound::Fail(h);
        };
        let mut pc = self.pc as At;
        loop {
            let i = self.frames.len() - 1;
            let f = &mut self.frames[i];
            let found = f.code.handlers.iter().find(|h| h.from <= pc && pc < h.to);
            if let Some(h) = found {
                f.pc = h.target;
                let at = f.base as usize + h.error as usize;
                self.stack[at] = v;
                return Unwound::Go;
            }
            let f = self.frames.pop().expect("a frame");
            if f.flags & ASYNC != 0 {
                let r = self.finish_async(&f, Err(v));
                if f.flags & ENTRY != 0 {
                    return Unwound::Return(r);
                }
                self.give(f.ret, r);
                return Unwound::Go;
            }
            if f.flags & ENTRY != 0 {
                return Unwound::Fail(Halt::Throw(v));
            }
            pc = self.frames[i - 1].pc - 1;
        }
    }

    /// Put a result into a register of the function on top.
    fn give(&mut self, r: R, v: Value) {
        if let Some(f) = self.frames.last() {
            self.stack[f.base as usize + r as usize] = v;
        }
    }

    /// An async function is done: settle its promise. What its caller gets.
    fn finish_async(&mut self, f: &Frame, r: Result<Value, Value>) -> Value {
        let Some(p) = f.promise() else {
            return Value::Undefined;
        };
        match r {
            Ok(v) => self.resolve_promise(p, v),
            Err(v) => self.reject_promise(p, v),
        }
        self.signal = Signal::Done;
        if f.flags & WAITED != 0 {
            Value::Undefined
        } else {
            Value::Obj(p)
        }
    }

    /// Run until the function that Rust called is done. Here are short ways
    /// for what programs do most, with the stack and the running function's
    /// registers at hand; anything else goes to [`Vm::exec_slow`].
    fn exec(&mut self) -> Res<Value> {
        let mut code = self.nothing.clone();
        let mut ops: &[Op];
        let mut base: usize;
        let mut pc: usize;
        let mut env: u32;
        let mut stack = std::mem::take(&mut self.stack);
        let mut regs: &mut [Value; WINDOW];
        macro_rules! window {
            () => {
                stack[base..].first_chunk_mut().expect("room on the stack")
            };
        }
        macro_rules! load {
            () => {{
                // While a function runs here, its code is here too, and its
                // frame has some other.
                let f = self.frames.top();
                std::mem::swap(&mut code, &mut f.code);
                ops = &code.ops;
                base = f.base as usize;
                pc = f.pc as usize;
                env = f.env;
                regs = window!();
            }};
        }
        macro_rules! r {
            ($x:expr) => {
                regs[$x as usize]
            };
        }
        macro_rules! num {
            ($d:expr, $v:expr) => {{
                let v: f64 = $v;
                // Most often there was a number before.
                match &mut r!($d) {
                    Value::Num(x) => *x = v,
                    x => *x = Value::Num(v),
                }
                continue;
            }};
        }
        /// Go over to machine code: back to a function that called this one,
        /// or if that is 0, at the beginning of the running function or of
        /// the loop it is in.
        macro_rules! native {
            ($to:expr) => {{
                let to: usize = $to;
                self.stack = stack;
                let f = self.frames.top();
                f.pc = pc as u32;
                std::mem::swap(&mut code, &mut f.code);
                let how = if to != 0 {
                    self.run_back(to)?
                } else if let Some(to) = self.hot(pc) {
                    self.run_native(to)?
                } else {
                    Flow::Reload
                };
                if let Flow::Return(v) = how {
                    return Ok(v);
                }
                stack = std::mem::take(&mut self.stack);
                load!();
            }};
        }
        load!();
        if pc == 0 && code.jit.called() {
            native!(0);
        }
        loop {
            let op = &ops[pc];
            #[cfg(feature = "stats")]
            stats::count(op);
            pc += 1;
            let mut safe = false;
            // Whether to go on in machine code, and where if that is known.
            let mut hot = false;
            let mut to = 0;
            // Between two rounds of a loop or after a call: look after memory
            // and time now and then, and see whether machine code is due.
            macro_rules! pause {
                () => {
                    pause!(false)
                };
                ($hot:expr) => {{
                    self.fuel -= 1;
                    if self.fuel == 0 || self.heap.bytes > self.heap.collect_at {
                        safe = true;
                    } else if $hot {
                        hot = true;
                    } else {
                        continue;
                    }
                }};
            }
            macro_rules! go {
                ($t:expr) => {{
                    let t = $t as usize;
                    if t < pc {
                        pc = t;
                        pause!(code.jit.round());
                    } else {
                        pc = t;
                        continue;
                    }
                }};
            }
            macro_rules! arith {
                ($d:expr, $a:expr, $b:expr, |$x:ident, $y:ident| $e:expr) => {
                    if let (Value::Num($x), Value::Num($y)) = (&r!($a), &r!($b)) {
                        let ($x, $y) = (*$x, *$y);
                        num!($d, $e)
                    }
                };
            }
            macro_rules! branch {
                ($a:expr, $b:expr, $t:expr, |$x:ident, $y:ident| $e:expr) => {
                    if let (Value::Num($x), Value::Num($y)) = (&r!($a), &r!($b)) {
                        if $e {
                            go!($t)
                        } else {
                            continue;
                        }
                    }
                };
            }
            macro_rules! compare {
                ($d:expr, $a:expr, $b:expr, |$x:ident, $y:ident| $e:expr) => {
                    if let (Value::Num($x), Value::Num($y)) = (&r!($a), &r!($b)) {
                        let v = $e;
                        r!($d) = Value::Bool(v);
                        continue;
                    }
                };
            }
            macro_rules! branch_with {
                ($a:expr, $v:expr, $t:expr, |$x:ident, $y:ident| $e:expr) => {
                    if let Value::Num($x) = &r!($a) {
                        let ($x, $y) = (*$x, $v as f64);
                        if $e {
                            go!($t)
                        } else {
                            continue;
                        }
                    }
                };
            }
            // Whatever gets to the end of its case has no short way.
            match *op {
                Op::Move { d, s } => {
                    r!(d) = r!(s).clone();
                    continue;
                }
                Op::K { d, k } => match &code.constants[k as usize] {
                    Constant::Num(v) => num!(d, *v),
                    Constant::Name(a) => {
                        r!(d) = Value::Str(self.heap.atoms.str(*a).clone());
                        continue;
                    }
                    _ => {}
                },
                Op::Int { d, v } => num!(d, v as f64),
                Op::Undef { d } => {
                    r!(d) = Value::Undefined;
                    continue;
                }
                Op::Null { d } => {
                    r!(d) = Value::Null;
                    continue;
                }
                Op::Bool { d, v } => {
                    r!(d) = Value::Bool(v);
                    continue;
                }
                Op::Clear { a, b } => {
                    if let Some(all) = regs.get_mut(a as usize..b as usize) {
                        all.fill(Value::Undefined);
                    }
                    continue;
                }

                Op::GetEnv { d, depth, slot } => {
                    let mut e = &self.heap.envs[env as usize];
                    for _ in 0..depth {
                        e = &self.heap.envs[e.parent as usize];
                    }
                    r!(d) = e.vals[slot as usize].clone();
                    continue;
                }
                Op::SetEnv { s, depth, slot } => {
                    let mut e = env;
                    for _ in 0..depth {
                        e = self.heap.envs[e as usize].parent;
                    }
                    self.heap.envs[e as usize].vals[slot as usize] = r!(s).clone();
                    continue;
                }
                Op::GetEnvChecked { d, depth, slot } => {
                    let mut e = &self.heap.envs[env as usize];
                    for _ in 0..depth {
                        e = &self.heap.envs[e.parent as usize];
                    }
                    let v = &e.vals[slot as usize];
                    if !v.is_empty() {
                        r!(d) = v.clone();
                        continue;
                    }
                }
                Op::Check { s, .. } => {
                    if !r!(s).is_empty() {
                        continue;
                    }
                }
                Op::GetGlobal { d, ic } => {
                    let c = code.caches[ic as usize].get();
                    if c.holder == LEXICAL {
                        let v = &self.lexical[c.slot as usize].1;
                        if !v.is_empty() {
                            r!(d) = v.clone();
                            continue;
                        }
                    } else {
                        let g = &self.heap.objs[self.global.0 as usize];
                        if c.shape == g.shape && c.epoch == self.lexical.len() as u32 {
                            r!(d) = g.slots[c.slot as usize].clone();
                            continue;
                        }
                    }
                }

                Op::SetGlobal { s, ic } => {
                    let c = code.caches[ic as usize].get();
                    if c.holder == LEXICAL {
                        self.lexical[c.slot as usize].1 = r!(s).clone();
                        continue;
                    }
                    let g = &mut self.heap.objs[self.global.0 as usize];
                    if c.shape == g.shape && c.epoch == self.lexical.len() as u32 {
                        g.slots[c.slot as usize] = r!(s).clone();
                        continue;
                    }
                }

                Op::Get { d, o, ic } => {
                    let id = match &r!(o) {
                        Value::Obj(o) => o.0,
                        Value::Str(_) => self.heap.protos.0[P::String as usize].0,
                        _ => u32::MAX,
                    };
                    if let Some(x) = self.heap.objs.get(id as usize) {
                        let c = code.caches[ic as usize].get();
                        if c.shape == x.shape {
                            if c.holder == OWN {
                                r!(d) = x.slots[c.slot as usize].clone();
                                continue;
                            }
                            if c.epoch == self.heap.epoch {
                                let h = &self.heap.objs[c.holder as usize];
                                r!(d) = h.slots[c.slot as usize].clone();
                                continue;
                            }
                        }
                    }
                }
                Op::Length { d, o, ic } => match &r!(o) {
                    Value::Str(s) => num!(d, s.len() as f64),
                    Value::Obj(o) => {
                        let x = &self.heap.objs[o.0 as usize];
                        if x.flags & (flag::ARRAY | flag::SPARSE) == flag::ARRAY {
                            num!(d, x.elems.len() as f64)
                        }
                        let c = code.caches[ic as usize].get();
                        if c.shape == x.shape {
                            if c.holder == OWN {
                                r!(d) = x.slots[c.slot as usize].clone();
                                continue;
                            }
                            if let (TYPED, Kind::Typed(t)) = (c.holder, &x.kind) {
                                if c.epoch == self.heap.epoch {
                                    num!(d, self.typed_len(t).unwrap_or(0) as f64)
                                }
                            }
                        }
                    }
                    _ => {}
                },
                Op::Set { o, s, ic } => {
                    if let Value::Obj(id) = r!(o) {
                        let c = code.caches[ic as usize].get();
                        let x = &mut self.heap.objs[id.0 as usize];
                        if c.shape == x.shape {
                            if c.holder == OWN {
                                x.slots[c.slot as usize] = r!(s).clone();
                                continue;
                            }
                            let busy = flag::FIXED | flag::PROTO;
                            if c.epoch == self.heap.epoch && x.flags & busy == 0 {
                                x.slots.push(r!(s).clone());
                                x.shape = c.slot;
                                self.heap.bytes += 16;
                                continue;
                            }
                        }
                    }
                }
                Op::GetAt { d, o, k } => {
                    if let (Value::Obj(id), Value::Num(i)) = (&r!(o), &r!(k)) {
                        let at = *i as i32;
                        let x = &self.heap.objs[id.0 as usize];
                        if at as f64 == *i && at >= 0 {
                            if x.flags & flag::EXOTIC == 0 {
                                // Sparse ones have none here.
                                if let Some(v) = x.elems.get(at as usize) {
                                    if !v.is_empty() {
                                        r!(d) = v.clone();
                                        continue;
                                    }
                                }
                            } else if let Kind::Typed(t) = &x.kind {
                                if let Some(v) = self.typed_fast(t, at as usize) {
                                    num!(d, v)
                                }
                            }
                        }
                    }
                }
                Op::SetAt { o, k, s } => {
                    if let (Value::Obj(id), Value::Num(i)) = (&r!(o), &r!(k)) {
                        let (id, at) = (id.0 as usize, *i as i32);
                        if at as f64 == *i && at >= 0 {
                            let at = at as usize;
                            let x = &mut self.heap.objs[id];
                            if x.flags & (flag::EXOTIC | flag::FROZEN) == 0 {
                                if let Some(v) = x.elems.get_mut(at) {
                                    if !v.is_empty() {
                                        *v = r!(s).clone();
                                        continue;
                                    }
                                }
                            } else if let Kind::Typed(t) = &x.kind {
                                if let Value::Num(v) = r!(s) {
                                    let t = **t;
                                    if self.typed_store(&t, at, v) {
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                }

                Op::NewObject { d, room } => {
                    let shape = self.heap.plain_shape();
                    let o = self.heap.alloc_with(shape, 0, Kind::Ordinary);
                    if room > 0 {
                        self.heap.objs[o.0 as usize]
                            .slots
                            .reserve_exact(room as usize);
                    }
                    r!(d) = Value::Obj(o);
                    continue;
                }
                Op::NewArray { d, room } => {
                    let v = Vec::with_capacity(room as usize);
                    r!(d) = Value::Obj(self.heap.alloc_array(v));
                    continue;
                }
                Op::Push { a, s } => {
                    if let Value::Obj(o) = r!(a) {
                        let v = r!(s).clone();
                        self.heap.obj_mut(o).elems.push(v);
                    }
                    continue;
                }
                Op::Define { o, s, ic } => {
                    if let Value::Obj(id) = r!(o) {
                        let c = code.caches[ic as usize].get();
                        let x = &mut self.heap.objs[id.0 as usize];
                        if c.shape == x.shape && c.holder == ADD {
                            x.slots.push(r!(s).clone());
                            x.shape = c.slot;
                            self.heap.bytes += 16;
                            continue;
                        }
                    }
                }
                Op::Closure { d, k } => {
                    if let Constant::Function(p) = &code.constants[k as usize] {
                        let p = p.clone();
                        r!(d) = Value::Obj(self.make_closure(p, EnvId(env)));
                        continue;
                    }
                }
                Op::GetFields { d, class } => {
                    if let Value::Obj(c) = r!(class) {
                        if let Kind::Function(x) = &self.heap.obj(c).kind {
                            r!(d) = x.fields.map_or(Value::Undefined, Value::Obj);
                            continue;
                        }
                    }
                }
                Op::Itself { d } => {
                    let f = self.frames.top().func;
                    if f != u32::MAX {
                        r!(d) = Value::Obj(ObjId(f));
                        continue;
                    }
                }

                Op::Call { d, base: b, n } => {
                    if let Value::Obj(id) = r!(b) {
                        let x = &self.heap.objs[id.0 as usize];
                        let at = base + b as usize + 1;
                        let argc = n as usize;
                        match &x.kind {
                            Kind::Function(c) => {
                                let next = c.proto.code.get();
                                let next = next.filter(|c| c.quick && c.realm == self.realm);
                                let room = at + argc + 2 * WINDOW < stack.len()
                                    && self.frames.len() < self.limits.frames;
                                let fits =
                                    |c: &Code| !c.old_this || matches!(stack[at], Value::Obj(_));
                                if let (Some(next), true, 0) =
                                    (next.filter(|c| fits(c)), room, x.flags & flag::CLASS)
                                {
                                    let new = c.env.0;
                                    let missing = (next.params as usize).saturating_sub(argc);
                                    if missing > 0 {
                                        stack[at + 1 + argc..][..missing].fill(Value::Undefined);
                                    }
                                    let f = self.frames.top();
                                    f.pc = pc as u32;
                                    std::mem::swap(&mut code, &mut f.code);
                                    let f = self.frames.one_more();
                                    if !Rc::ptr_eq(&f.code, next) {
                                        f.code = next.clone();
                                    }
                                    std::mem::swap(&mut code, &mut f.code);
                                    f.base = at as u32;
                                    f.env = new;
                                    f.func = id.0;
                                    f.target = None;
                                    f.argc = n as u32;
                                    f.ret = d;
                                    f.flags = 0;
                                    f.back = 0;
                                    (base, pc, env) = (at, 0, new);
                                    ops = &code.ops;
                                    regs = window!();
                                    pause!(code.jit.called());
                                }
                            }
                            Kind::Native(f) => {
                                let f = (f.f, f.realm);
                                let top = self.frames.top();
                                top.pc = pc as u32;
                                std::mem::swap(&mut code, &mut top.code);
                                self.pc = pc - 1;
                                self.sp = at + 1 + argc;
                                self.stack = stack;
                                let args = Args {
                                    at,
                                    n: argc,
                                    target: None,
                                };
                                let v = self.call_native(f, args)?;
                                stack = std::mem::take(&mut self.stack);
                                std::mem::swap(&mut code, &mut self.frames.top().code);
                                ops = &code.ops;
                                regs = window!();
                                r!(d) = v;
                                pause!();
                            }
                            _ => {}
                        }
                    }
                }
                Op::New { d, base: b, n } => {
                    if let Value::Obj(id) = r!(b) {
                        let x = &self.heap.objs[id.0 as usize];
                        let at = base + b as usize + 1;
                        let argc = n as usize;
                        if let Kind::Function(c) = &x.kind {
                            let m = c.made;
                            let room = at + argc + 2 * WINDOW < stack.len()
                                && self.frames.len() < self.limits.frames;
                            let known = m.of == x.shape
                                && m.room != Made::NOT_MADE
                                && (c.proto.code.get())
                                    .is_some_and(|c| c.quick && c.realm == self.realm)
                                && matches!(x.slots[m.slot as usize],
                                    Value::Obj(p) if p.0 == m.proto);
                            if known && room {
                                let new = c.env.0;
                                let o = self.heap.alloc_with(m.shape, 0, Kind::Ordinary);
                                if m.room > 0 {
                                    let slots = &mut self.heap.objs[o.0 as usize].slots;
                                    slots.reserve_exact(m.room as usize);
                                }
                                stack[at] = Value::Obj(o);
                                let Kind::Function(c) = &self.heap.objs[id.0 as usize].kind else {
                                    unreachable!()
                                };
                                let next = c.proto.code.get().expect("code that ran already");
                                let missing = (next.params as usize).saturating_sub(argc);
                                if missing > 0 {
                                    stack[at + 1 + argc..][..missing].fill(Value::Undefined);
                                }
                                let f = self.frames.top();
                                f.pc = pc as u32;
                                std::mem::swap(&mut code, &mut f.code);
                                let f = self.frames.one_more();
                                if !Rc::ptr_eq(&f.code, next) {
                                    f.code = next.clone();
                                }
                                std::mem::swap(&mut code, &mut f.code);
                                f.base = at as u32;
                                f.env = new;
                                f.func = id.0;
                                f.target = Some(id);
                                f.argc = n as u32;
                                f.ret = d;
                                f.flags = CONSTRUCT;
                                f.back = 0;
                                (base, pc, env) = (at, 0, new);
                                ops = &code.ops;
                                regs = window!();
                                pause!(code.jit.called());
                            }
                        }
                    }
                }
                Op::Ret { s } => {
                    let f = self.frames.top();
                    let plain = f.flags & CONSTRUCT == 0 || matches!(r!(s), Value::Obj(_));
                    if f.flags & (ENTRY | ASYNC | LEARN) == 0 && plain {
                        let ret = f.ret;
                        to = f.back;
                        let v = std::mem::take(&mut r!(s));
                        if f.more.is_some() {
                            f.more = None;
                        }
                        std::mem::swap(&mut code, &mut f.code);
                        self.frames.leave();
                        load!();
                        r!(ret) = v;
                        if to == 0 {
                            continue;
                        }
                    }
                }
                Op::RetUndef => {
                    let f = self.frames.top();
                    if f.flags & (ENTRY | ASYNC | LEARN) == 0 {
                        let ret = f.ret;
                        to = f.back;
                        let v = if f.flags & CONSTRUCT != 0 {
                            std::mem::take(&mut r!(0))
                        } else {
                            Value::Undefined
                        };
                        if f.more.is_some() {
                            f.more = None;
                        }
                        std::mem::swap(&mut code, &mut f.code);
                        self.frames.leave();
                        load!();
                        r!(ret) = v;
                        if to == 0 {
                            continue;
                        }
                    }
                }

                Op::Add { d, a, b } => arith!(d, a, b, |x, y| x + y),
                Op::Sub { d, a, b } => arith!(d, a, b, |x, y| x - y),
                Op::Mul { d, a, b } => arith!(d, a, b, |x, y| x * y),
                Op::Div { d, a, b } => arith!(d, a, b, |x, y| x / y),
                Op::Mod { d, a, b } => arith!(d, a, b, |x, y| modulo(x, y)),
                Op::BitAnd { d, a, b } => {
                    arith!(d, a, b, |x, y| (conv::to_int32(x) & conv::to_int32(y))
                        as f64)
                }
                Op::BitOr { d, a, b } => {
                    arith!(d, a, b, |x, y| (conv::to_int32(x) | conv::to_int32(y))
                        as f64)
                }
                Op::BitXor { d, a, b } => {
                    arith!(d, a, b, |x, y| (conv::to_int32(x) ^ conv::to_int32(y))
                        as f64)
                }
                Op::Shl { d, a, b } => arith!(d, a, b, |x, y| {
                    conv::to_int32(x).wrapping_shl(conv::to_int32(y) as u32) as f64
                }),
                Op::Shr { d, a, b } => arith!(d, a, b, |x, y| {
                    conv::to_int32(x).wrapping_shr(conv::to_int32(y) as u32) as f64
                }),
                Op::UShr { d, a, b } => arith!(d, a, b, |x, y| {
                    (conv::to_int32(x) as u32).wrapping_shr(conv::to_int32(y) as u32) as f64
                }),
                Op::AddI { d, a, v } => {
                    if let Value::Num(x) = &r!(a) {
                        num!(d, *x + v as f64)
                    }
                }
                Op::BitAndI { d, a, v } => {
                    if let Value::Num(x) = &r!(a) {
                        num!(d, (conv::to_int32(*x) & v) as f64)
                    }
                }
                Op::ShrI { d, a, v } => {
                    if let Value::Num(x) = &r!(a) {
                        num!(d, (conv::to_int32(*x) >> (v & 31)) as f64)
                    }
                }
                Op::ShlI { d, a, v } => {
                    if let Value::Num(x) = &r!(a) {
                        num!(d, (conv::to_int32(*x) << (v & 31)) as f64)
                    }
                }
                Op::UShrI { d, a, v } => {
                    if let Value::Num(x) = &r!(a) {
                        num!(d, (conv::to_int32(*x) as u32 >> (v & 31)) as f64)
                    }
                }
                Op::BitOrI { d, a, v } => {
                    if let Value::Num(x) = &r!(a) {
                        num!(d, (conv::to_int32(*x) | v) as f64)
                    }
                }
                Op::AddN { d, a, v } => {
                    if let Value::Num(x) = &r!(a) {
                        num!(d, *x + v as f64)
                    }
                }
                Op::MulI { d, a, v } => {
                    if let Value::Num(x) = &r!(a) {
                        num!(d, *x * v as f64)
                    }
                }
                Op::PostInc { d, s } => {
                    if let Value::Num(x) = &mut r!(s) {
                        let old = *x;
                        *x = old + 1.0;
                        num!(d, old)
                    }
                }
                Op::PostDec { d, s } => {
                    if let Value::Num(x) = &mut r!(s) {
                        let old = *x;
                        *x = old - 1.0;
                        num!(d, old)
                    }
                }
                Op::Inc { d, s } => {
                    if let Value::Num(x) = &r!(s) {
                        num!(d, *x + 1.0)
                    }
                }
                Op::Dec { d, s } => {
                    if let Value::Num(x) = &r!(s) {
                        num!(d, *x - 1.0)
                    }
                }
                Op::Neg { d, s } => {
                    if let Value::Num(x) = &r!(s) {
                        num!(d, -*x)
                    }
                }
                Op::ToNumeric { d, s } => {
                    if let Value::Num(x) = &r!(s) {
                        num!(d, *x)
                    }
                }
                Op::Not { d, s } => {
                    r!(d) = Value::Bool(!r!(s).truthy());
                    continue;
                }
                Op::Lt { d, a, b } => compare!(d, a, b, |x, y| x < y),
                Op::Le { d, a, b } => compare!(d, a, b, |x, y| x <= y),
                Op::Gt { d, a, b } => compare!(d, a, b, |x, y| x > y),
                Op::Ge { d, a, b } => compare!(d, a, b, |x, y| x >= y),
                Op::SEq { d, a, b } => {
                    r!(d) = Value::Bool(r!(a).same(&r!(b)));
                    continue;
                }
                Op::SNe { d, a, b } => {
                    r!(d) = Value::Bool(!r!(a).same(&r!(b)));
                    continue;
                }

                Op::Jump { t } => go!(t),
                Op::JTrue { s, t } => {
                    if r!(s).truthy() {
                        go!(t)
                    } else {
                        continue;
                    }
                }
                Op::JFalse { s, t } => {
                    if r!(s).truthy() {
                        continue;
                    } else {
                        go!(t)
                    }
                }
                Op::JNullish { s, t } => {
                    if r!(s).is_nullish() {
                        go!(t)
                    } else {
                        continue;
                    }
                }
                Op::JNotNullish { s, t } => {
                    if r!(s).is_nullish() {
                        continue;
                    } else {
                        go!(t)
                    }
                }
                Op::JUndef { s, t } => {
                    if r!(s).is_undefined() {
                        go!(t)
                    } else {
                        continue;
                    }
                }
                Op::JNotUndef { s, t } => {
                    if r!(s).is_undefined() {
                        continue;
                    } else {
                        go!(t)
                    }
                }
                Op::JNull { s, t } => {
                    if matches!(r!(s), Value::Null) {
                        go!(t)
                    } else {
                        continue;
                    }
                }
                Op::JNotNull { s, t } => {
                    if matches!(r!(s), Value::Null) {
                        continue;
                    } else {
                        go!(t)
                    }
                }
                Op::JLt { a, b, t } => branch!(a, b, t, |x, y| x < y),
                Op::JLe { a, b, t } => branch!(a, b, t, |x, y| x <= y),
                Op::JGt { a, b, t } => branch!(a, b, t, |x, y| x > y),
                Op::JGe { a, b, t } => branch!(a, b, t, |x, y| x >= y),
                Op::JNotLt { a, b, t } => branch!(a, b, t, |x, y| !(x < y)),
                Op::JNotLe { a, b, t } => branch!(a, b, t, |x, y| !(x <= y)),
                Op::JNotGt { a, b, t } => branch!(a, b, t, |x, y| !(x > y)),
                Op::JNotGe { a, b, t } => branch!(a, b, t, |x, y| !(x >= y)),
                Op::JSEq { a, b, t } => {
                    if r!(a).same(&r!(b)) {
                        go!(t)
                    } else {
                        continue;
                    }
                }
                Op::JSNe { a, b, t } => {
                    if r!(a).same(&r!(b)) {
                        continue;
                    } else {
                        go!(t)
                    }
                }
                Op::JEq { a, b, t } => {
                    if let Some(same) = r!(a).same_kind(&r!(b)) {
                        if same {
                            go!(t)
                        } else {
                            continue;
                        }
                    }
                }
                Op::JNe { a, b, t } => {
                    if let Some(same) = r!(a).same_kind(&r!(b)) {
                        if same {
                            continue;
                        } else {
                            go!(t)
                        }
                    }
                }
                Op::JLtI { a, v, t } => branch_with!(a, v, t, |x, y| x < y),
                Op::JNotLtI { a, v, t } => branch_with!(a, v, t, |x, y| !(x < y)),
                Op::JLeI { a, v, t } => branch_with!(a, v, t, |x, y| x <= y),
                Op::JNotLeI { a, v, t } => branch_with!(a, v, t, |x, y| !(x <= y)),
                Op::JGtI { a, v, t } => branch_with!(a, v, t, |x, y| x > y),
                Op::JNotGtI { a, v, t } => branch_with!(a, v, t, |x, y| !(x > y)),
                Op::JGeI { a, v, t } => branch_with!(a, v, t, |x, y| x >= y),
                Op::JNotGeI { a, v, t } => branch_with!(a, v, t, |x, y| !(x >= y)),
                Op::JEqI { a, v, t } => branch_with!(a, v, t, |x, y| x == y),
                Op::JNeI { a, v, t } => branch_with!(a, v, t, |x, y| x != y),
                Op::JSEqI { a, v, t } => {
                    if matches!(&r!(a), Value::Num(x) if *x == v as f64) {
                        go!(t)
                    } else {
                        continue;
                    }
                }
                Op::JSNeI { a, v, t } => {
                    if matches!(&r!(a), Value::Num(x) if *x == v as f64) {
                        continue;
                    } else {
                        go!(t)
                    }
                }
                Op::Step { it, d, .. } => {
                    if let (Value::Obj(o), Value::Num(i), Value::Bool(false)) =
                        (&r!(it), &r!(it + 1), &r!(it + 2))
                    {
                        let i = *i;
                        if let Some(v) = self.heap.objs[o.0 as usize].elems.get(i as usize) {
                            if !v.is_empty() {
                                r!(d) = v.clone();
                                r!(it + 1) = Value::Num(i + 1.0);
                                continue;
                            }
                        }
                    }
                }
                _ => {}
            }
            if hot || to != 0 {
                native!(to);
                continue;
            }
            self.pc = if safe { pc } else { pc - 1 };
            self.stack = stack;
            let mut at = pc;
            let op = if safe { Op::Safe } else { ops[pc - 1] };
            std::mem::swap(&mut code, &mut self.frames.top().code);
            if !safe {
                self.odd(pc - 1);
            }
            let how = self.exec_slow(op, base, &mut at)?;
            pc = at;
            match how {
                Flow::Next => {
                    stack = std::mem::take(&mut self.stack);
                    let f = self.frames.top();
                    std::mem::swap(&mut code, &mut f.code);
                    ops = &code.ops;
                    env = f.env;
                    regs = window!();
                }
                Flow::Reload => {
                    // Whoever called may want to go on in machine code.
                    let back = std::mem::take(&mut self.jit.back);
                    if back != 0 {
                        if let Flow::Return(v) = self.run_back(back)? {
                            return Ok(v);
                        }
                    }
                    stack = std::mem::take(&mut self.stack);
                    load!();
                    if pc == 0 && code.jit.called() {
                        native!(0);
                    }
                }
                Flow::Return(v) => return Ok(v),
            }
        }
    }

    /// Every instruction, and all its cases. The loop above comes here for
    /// whatever it has no short way for.
    #[inline(never)]
    #[allow(clippy::cognitive_complexity)]
    pub(crate) fn exec_slow(&mut self, op: Op, base: usize, pc: &mut usize) -> Res<Flow> {
        let code = &self.frames.top().code.clone();
        self.sp = base + code.registers as usize;
        macro_rules! r {
            ($x:expr) => {
                self.stack[base + $x as usize]
            };
        }
        macro_rules! save {
            () => {
                self.frames.last_mut().expect("a frame").pc = *pc as u32
            };
        }
        macro_rules! go {
            ($t:expr) => {{
                let t = $t as usize;
                if t < *pc {
                    self.step()?;
                }
                *pc = t;
            }};
        }
        /// A result for the caller, or for Rust if that called.
        macro_rules! leave {
            ($f:expr, $v:expr) => {{
                let f: Frame = $f;
                let v: Value = $v;
                if f.flags & ENTRY != 0 {
                    return Ok(Flow::Return(v));
                }
                self.give(f.ret, v);
                self.jit.back = f.back;
                return Ok(Flow::Reload);
            }};
        }
        macro_rules! arith {
            ($d:expr, $a:expr, $b:expr, $op:expr, |$x:ident, $y:ident| $e:expr) => {{
                let v = match (&r!($a), &r!($b)) {
                    (Value::Num($x), Value::Num($y)) => {
                        let ($x, $y) = (*$x, *$y);
                        Value::Num($e)
                    }
                    (a, b) => {
                        let (a, b) = (a.clone(), b.clone());
                        save!();
                        self.arith($op, &a, &b)?
                    }
                };
                r!($d) = v;
            }};
        }
        macro_rules! compare {
            ($a:expr, $b:expr, |$x:ident, $y:ident| $e:expr, $o:pat) => {
                match (&r!($a), &r!($b)) {
                    (Value::Num($x), Value::Num($y)) => $e,
                    (a, b) => {
                        let (a, b) = (a.clone(), b.clone());
                        save!();
                        matches!(self.less(&a, &b)?, Some($o))
                    }
                }
            };
        }
        match op {
            Op::Move { d, s } => r!(d) = r!(s).clone(),
            Op::K { d, k } => {
                r!(d) = match &code.constants[k as usize] {
                    Constant::Num(v) => Value::Num(*v),
                    Constant::Name(a) => Value::Str(self.heap.atoms.str(*a).clone()),
                    Constant::Str(s) => Value::Str(s.clone()),
                    Constant::Big(b) => Value::Big(b.clone()),
                    _ => Value::Undefined,
                }
            }
            Op::Int { d, v } => r!(d) = Value::Num(v as f64),
            Op::Undef { d } => r!(d) = Value::Undefined,
            Op::Null { d } => r!(d) = Value::Null,
            Op::Bool { d, v } => r!(d) = Value::Bool(v),
            Op::Empty { d } => r!(d) = Value::Empty,
            Op::Clear { a, b } => {
                self.stack[base + a as usize..base + b as usize].fill(Value::Undefined)
            }

            // Variables in memory.
            Op::PushEnv { vars, total } => {
                let f = self.frames.last_mut().expect("a frame");
                f.env = self
                    .heap
                    .alloc_scope(EnvId(f.env), vars as usize, total as usize)
                    .0;
            }
            Op::PopEnv { n } => {
                let f = self.frames.last_mut().expect("a frame");
                for _ in 0..n {
                    f.env = self.heap.envs[f.env as usize].parent;
                }
            }
            Op::CloneEnv => {
                let f = self.frames.last_mut().expect("a frame");
                let e = &self.heap.envs[f.env as usize];
                let (parent, vals) = (EnvId(e.parent), e.vals.clone());
                f.env = self.heap.alloc_env(parent, vals).0;
            }
            Op::SaveEnv { d } => {
                r!(d) = Value::Env(EnvId(self.frames.last().expect("a frame").env))
            }
            Op::RestoreEnv { s } => {
                if let Value::Env(e) = r!(s) {
                    self.frames.last_mut().expect("a frame").env = e.0;
                }
            }
            Op::GetEnv { d, depth, slot } => {
                let e = self.env_at(depth);
                r!(d) = self.heap.envs[e].vals[slot as usize].clone();
            }
            Op::SetEnv { s, depth, slot } => {
                let e = self.env_at(depth);
                self.heap.envs[e].vals[slot as usize] = r!(s).clone();
            }
            Op::GetEnvChecked { d, depth, slot } => {
                let e = self.env_at(depth);
                let v = self.heap.envs[e].vals[slot as usize].clone();
                if v.is_empty() {
                    let at = code.checked.iter().find(|c| c.0 as usize == *pc - 1);
                    let a = at.map_or(n::EMPTY, |c| c.1);
                    return self.unset_name(a);
                }
                r!(d) = v;
            }
            Op::Check { s, name } => {
                if r!(s).is_empty() {
                    return self.unset(code, name);
                }
            }
            Op::CheckUnset { s } => {
                if !r!(s).is_empty() {
                    return self.throw(
                        P::ReferenceError,
                        "Super constructor may only be called once",
                    );
                }
            }
            Op::ConstError { name } => {
                let a = name_of(code, name);
                if a == n::EMPTY {
                    return self.throw(P::ReferenceError, "Invalid left-hand side in assignment");
                }
                return self.type_error("Assignment to constant variable.");
            }

            Op::GetGlobal { d, ic } => {
                let c = code.caches[ic as usize].get();
                let g = self.heap.obj(self.global);
                r!(d) = if c.holder == LEXICAL && !self.lexical[c.slot as usize].1.is_empty() {
                    self.lexical[c.slot as usize].1.clone()
                } else if c.shape == g.shape && c.epoch == self.lexical.len() as u32 {
                    g.slots[c.slot as usize].clone()
                } else {
                    save!();
                    self.get_global(code, ic, false)?
                };
            }
            Op::TryGlobal { d, ic } => {
                save!();
                r!(d) = self.get_global(code, ic, true)?;
            }
            Op::SetGlobal { s, ic } => {
                save!();
                let v = r!(s).clone();
                self.set_global(code, ic, v)?;
            }
            Op::InitGlobal { s, name } => {
                let a = name_of(code, name);
                let v = r!(s).clone();
                if let Some(i) = self.lexical_index.get(&a) {
                    self.lexical[*i as usize].1 = v;
                }
            }
            Op::Declare { k } => {
                if let Constant::Declared(x) = &code.constants[k as usize] {
                    self.declare_globals(&x.clone())?;
                }
            }
            Op::DeleteGlobal { d, name } => {
                let a = name_of(code, name);
                if a == n::SUPER {
                    return self.throw(P::ReferenceError, "Unsupported reference to 'super'");
                }
                let known = self.lexical_index.contains_key(&a);
                let gone = !known && self.delete(self.global, Key::Str(a))?;
                r!(d) = Value::Bool(gone);
            }
            Op::GetImport { d, i } => r!(d) = self.get_import(code, i)?,

            Op::WithHas { d, o, name } => {
                save!();
                let k = Key::Str(name_of(code, name));
                let o = r!(o).clone();
                r!(d) = Value::Bool(self.with_has(&o, k)?);
            }
            Op::WithGet { d, o, name } => {
                save!();
                let k = Key::Str(name_of(code, name));
                let o = r!(o).clone();
                if let Value::Obj(x) = &o {
                    if !self.has(*x, k)? {
                        if code.strict {
                            let m = format!("{} is not defined", self.key_text(k));
                            return self.throw(P::ReferenceError, &m);
                        }
                        r!(d) = Value::Undefined;
                        return Ok(Flow::Next);
                    }
                }
                r!(d) = self.get_v(&o, k)?;
            }
            Op::WithSet { o, s, name } => {
                save!();
                let k = Key::Str(name_of(code, name));
                if let Value::Obj(o) = r!(o) {
                    let v = r!(s).clone();
                    let there = self.has(o, k)?;
                    if code.strict && !there {
                        let m = format!("{} is not defined", self.key_text(k));
                        return self.throw(P::ReferenceError, &m);
                    }
                    let ok = self.set_on(o, k, v, &Value::Obj(o))?;
                    if !ok && code.strict {
                        return self.cant_assign(o, k);
                    }
                }
            }
            Op::WithDelete { d, o, name } => {
                save!();
                let k = Key::Str(name_of(code, name));
                if let Value::Obj(o) = r!(o) {
                    let gone = self.delete(o, k)?;
                    r!(d) = Value::Bool(gone);
                }
            }

            // Properties.
            Op::Get { d, o, ic } => {
                let id = match &r!(o) {
                    Value::Obj(o) => Some(*o),
                    Value::Str(_) => Some(self.heap.protos.0[P::String as usize]),
                    _ => None,
                };
                if let Some(id) = id {
                    let x = &self.heap.objs[id.0 as usize];
                    let c = code.caches[ic as usize].get();
                    if c.shape == x.shape {
                        if c.holder == OWN {
                            r!(d) = x.slots[c.slot as usize].clone();
                            return Ok(Flow::Next);
                        }
                        if c.epoch == self.heap.epoch {
                            let h = &self.heap.objs[c.holder as usize];
                            r!(d) = h.slots[c.slot as usize].clone();
                            return Ok(Flow::Next);
                        }
                    }
                }
                save!();
                let v = r!(o).clone();
                r!(d) = self.get_slow(code, &v, ic)?;
            }
            Op::Length { d, o, ic } => {
                let len = match &r!(o) {
                    Value::Str(s) => Some(s.len()),
                    Value::Obj(o) => {
                        let x = &self.heap.objs[o.0 as usize];
                        let plain = x.flags & (flag::ARRAY | flag::SPARSE) == flag::ARRAY;
                        plain.then_some(x.elems.len())
                    }
                    _ => None,
                };
                match len {
                    Some(len) => r!(d) = Value::Num(len as f64),
                    None => {
                        save!();
                        let v = r!(o).clone();
                        r!(d) = self.get_slow(code, &v, ic)?;
                    }
                }
            }
            Op::Set { o, s, ic } => {
                if let Value::Obj(id) = r!(o) {
                    let c = code.caches[ic as usize].get();
                    let x = &mut self.heap.objs[id.0 as usize];
                    if c.shape == x.shape {
                        if c.holder == OWN {
                            x.slots[c.slot as usize] = self.stack[base + s as usize].clone();
                            return Ok(Flow::Next);
                        }
                        let busy = flag::FIXED | flag::PROTO;
                        if c.epoch == self.heap.epoch && x.flags & busy == 0 {
                            x.slots.push(self.stack[base + s as usize].clone());
                            x.shape = c.slot;
                            self.heap.bytes += 16;
                            return Ok(Flow::Next);
                        }
                    }
                }
                save!();
                let (o, v) = (r!(o).clone(), r!(s).clone());
                self.set_slow(code, &o, v, ic)?;
            }
            Op::GetAt { d, o, k } => {
                if let (Value::Obj(id), Value::Num(i)) = (&r!(o), &r!(k)) {
                    let at = *i as usize;
                    let x = &self.heap.objs[id.0 as usize];
                    if at as f64 == *i {
                        if x.flags & (flag::SPARSE | flag::EXOTIC) == 0 {
                            if let Some(v) = x.elems.get(at) {
                                if !v.is_empty() {
                                    r!(d) = v.clone();
                                    return Ok(Flow::Next);
                                }
                            }
                        } else if let Kind::Typed(t) = &x.kind {
                            if self.typed_len(t).is_some_and(|len| at < len) {
                                r!(d) = self.typed_read(t, at);
                                return Ok(Flow::Next);
                            }
                        }
                    }
                }
                save!();
                let (o, k) = (r!(o).clone(), r!(k).clone());
                r!(d) = self.get_at(&o, &k)?;
            }
            Op::SetAt { o, k, s } => {
                if let (Value::Obj(id), Value::Num(i)) = (&r!(o), &r!(k)) {
                    let (id, at) = (*id, *i as usize);
                    if at as f64 == *i {
                        let odd = flag::SPARSE | flag::EXOTIC | flag::FROZEN;
                        let x = &self.heap.objs[id.0 as usize];
                        if x.flags & odd == 0 {
                            if let Some(v) = x.elems.get(at) {
                                // Filling a gap is adding an element.
                                let open = x.flags & (flag::FIXED | flag::PROTO) == 0;
                                if !v.is_empty() || (open && self.usual_array(id)) {
                                    let x = &mut self.heap.objs[id.0 as usize];
                                    x.elems[at] = self.stack[base + s as usize].clone();
                                    return Ok(Flow::Next);
                                }
                            } else if at == x.elems.len()
                                && x.flags
                                    & (flag::ARRAY | flag::FIXED | flag::LENGTH_FIXED | flag::PROTO)
                                    == flag::ARRAY
                                && self.usual_array(id)
                            {
                                let x = &mut self.heap.objs[id.0 as usize];
                                x.elems.push(self.stack[base + s as usize].clone());
                                self.heap.bytes += 16;
                                return Ok(Flow::Next);
                            }
                        } else if let Kind::Typed(t) = &x.kind {
                            if let (Value::Num(_), false) =
                                (&self.stack[base + s as usize], t.elem.is_big())
                            {
                                let t = **t;
                                if self.typed_len(&t).is_some_and(|len| at < len) {
                                    let v = r!(s).clone();
                                    self.typed_write(&t, at, &v);
                                    return Ok(Flow::Next);
                                }
                            }
                        }
                    }
                }
                save!();
                let (o, k, v) = (r!(o).clone(), r!(k).clone(), r!(s).clone());
                self.set_at(&o, &k, v, code.strict)?;
            }
            Op::Delete { d, o, k } => {
                save!();
                let (o, k) = (r!(o).clone(), r!(k).clone());
                if o.is_nullish() {
                    return self.type_error("Cannot convert undefined or null to object");
                }
                let k = self.to_key(&k)?;
                let o = self.to_object(&o)?;
                r!(d) = Value::Bool(if code.strict {
                    self.delete_or_throw(o, k)?;
                    true
                } else {
                    self.delete(o, k)?
                });
            }
            Op::HasPrivate { d, o, k } => {
                let (o, k) = (r!(o).clone(), r!(k).clone());
                let (Value::Obj(o), Value::Sym(k)) = (&o, k) else {
                    let s = self.show(&o);
                    let m =
                        format!("Cannot use 'in' operator to search for a private field in {s}");
                    return self.type_error(&m);
                };
                r!(d) = Value::Bool(self.heap.find(*o, Key::Sym(k)).is_some());
            }
            Op::GetPrivate { d, o, k } => {
                save!();
                let (o, k) = (r!(o).clone(), r!(k).clone());
                r!(d) = self.get_private(&o, &k)?;
            }
            Op::SetPrivate { o, k, s } => {
                save!();
                let (o, k, v) = (r!(o).clone(), r!(k).clone(), r!(s).clone());
                self.set_private(&o, &k, v)?;
            }
            Op::AddPrivate { o, k, s } => {
                if let (Value::Obj(o), Value::Sym(k)) = (&r!(o), &r!(k)) {
                    let (o, k, v) = (*o, *k, r!(s).clone());
                    self.add_private(o, k, v, W)?;
                }
            }
            Op::AddPrivateMethod { o, k, f, kind } => {
                if let (Value::Obj(o), Value::Sym(k), Value::Obj(f)) = (&r!(o), &r!(k), &r!(f)) {
                    let (o, k, f) = (*o, *k, *f);
                    self.add_private_method(o, k, f, kind)?;
                }
            }
            Op::NewPrivate { d, name } => {
                let s = self.heap.atoms.str(name_of(code, name)).clone();
                r!(d) = Value::Sym(self.heap.new_symbol(Some(s), true));
            }
            Op::SuperBase { d, f } => {
                save!();
                let home = match r!(f) {
                    Value::Obj(f) => match &self.heap.obj(f).kind {
                        Kind::Function(c) => c.home,
                        _ => None,
                    },
                    _ => None,
                };
                r!(d) = match home {
                    Some(h) => Value::opt(self.get_proto(h)?),
                    None => Value::Undefined,
                };
            }
            Op::SuperGet { d, o, k } => {
                save!();
                let (this, k) = (r!(o + 1).clone(), r!(k).clone());
                let k = self.to_key(&k)?;
                let Value::Obj(o) = r!(o) else {
                    let name = self.key_text(k);
                    let m = format!("Cannot read properties of null (reading '{name}')");
                    return self.type_error(&m);
                };
                r!(d) = self.get_from(o, k, &this)?;
            }
            Op::SuperSet { o, k, s } => {
                save!();
                let (this, k, v) = (r!(o + 1).clone(), r!(k).clone(), r!(s).clone());
                let k = self.to_key(&k)?;
                let Value::Obj(o) = r!(o) else {
                    let name = self.key_text(k);
                    let m = format!("Cannot set properties of null (setting '{name}')");
                    return self.type_error(&m);
                };
                if !self.set_on(o, k, v, &this)? && code.strict {
                    return self.cant_assign(this.obj().unwrap_or(o), k);
                }
            }
            Op::ToKey { d, s } => {
                let v = match &r!(s) {
                    v @ (Value::Str(_) | Value::Num(_) | Value::Sym(_)) => v.clone(),
                    v => {
                        let v = v.clone();
                        save!();
                        let k = self.to_key(&v)?;
                        self.key_value(k)
                    }
                };
                r!(d) = v;
            }
            Op::NeedBase { s } => {
                if r!(s).is_nullish() {
                    save!();
                    let v = r!(s).clone();
                    let v = self.show(&v);
                    return self.type_error(&format!("Cannot read properties of {v}"));
                }
            }
            Op::NeedObject { s } => {
                if r!(s).is_nullish() {
                    let v = r!(s).clone();
                    let v = self.show(&v);
                    let m = format!("Cannot destructure '{v}' as it is {v}.");
                    return self.type_error(&m);
                }
            }

            // Making things.
            Op::NewObject { d, .. } => {
                let p = self.heap.protos.0[P::Object as usize];
                let shape = self.heap.root_shape(Some(p));
                r!(d) = Value::Obj(self.heap.alloc_with(shape, 0, Kind::Ordinary));
            }
            Op::NewArray { d, room } => {
                let v = Vec::with_capacity(room as usize);
                r!(d) = Value::Obj(self.heap.alloc_array(v));
            }
            Op::Push { a, s } => {
                if let Value::Obj(o) = r!(a) {
                    let v = r!(s).clone();
                    self.heap.obj_mut(o).elems.push(v);
                }
            }
            Op::PushHole { a } => {
                if let Value::Obj(o) = r!(a) {
                    self.heap.obj_mut(o).elems.push(Value::Empty);
                }
            }
            Op::PushAll { a, s } => {
                save!();
                let v = r!(s).clone();
                if let Value::Obj(o) = r!(a) {
                    self.push_all(o, &v)?;
                }
            }
            Op::Define { o, s, ic } => {
                if let Value::Obj(id) = r!(o) {
                    let v = r!(s).clone();
                    let c = code.caches[ic as usize].get();
                    let x = &mut self.heap.objs[id.0 as usize];
                    if c.shape == x.shape && c.holder == ADD {
                        x.slots.push(v);
                        x.shape = c.slot;
                        self.heap.bytes += 16;
                    } else {
                        save!();
                        self.define_slow(code, id, v, ic)?;
                    }
                }
            }
            Op::DefineAt { o, k, s } => {
                save!();
                if let Value::Obj(o) = r!(o) {
                    let (k, v) = (r!(k).clone(), r!(s).clone());
                    let k = self.to_key(&k)?;
                    self.create(o, k, v)?;
                }
            }
            Op::Method { o, k, f, kind } => {
                save!();
                if let (Value::Obj(o), Value::Obj(f)) = (&r!(o), &r!(f)) {
                    let (o, f, k) = (*o, *f, r!(k).clone());
                    let k = self.to_key(&k)?;
                    self.define_method(o, k, f, kind)?;
                }
            }
            Op::SetProto { o, s } => {
                let p = match r!(s) {
                    Value::Obj(p) => Some(p),
                    Value::Null => None,
                    _ => return Ok(Flow::Next),
                };
                if let Value::Obj(o) = r!(o) {
                    self.heap.set_proto(o, p);
                }
            }
            Op::Spread { o, s } => {
                save!();
                if let Value::Obj(o) = r!(o) {
                    let v = r!(s).clone();
                    self.copy_properties(o, &v, &[])?;
                }
            }
            Op::Rest { d, s, from, n } => {
                save!();
                let v = r!(s).clone();
                let mut without = Vec::new();
                if n == 255 {
                    for k in self.list_in(&r!(from).clone()) {
                        without.push(self.to_key(&k)?);
                    }
                } else {
                    for i in 0..n {
                        let k = r!(from + i).clone();
                        without.push(self.to_key(&k)?);
                    }
                }
                let o = self.new_object();
                // Safe in its register while getters run.
                r!(d) = Value::Obj(o);
                self.copy_properties(o, &v, &without)?;
                r!(d) = Value::Obj(o);
            }
            Op::Closure { d, k } => {
                let Constant::Function(p) = &code.constants[k as usize] else {
                    return Ok(Flow::Next);
                };
                let p = p.clone();
                let env = EnvId(self.frames.last().expect("a frame").env);
                r!(d) = Value::Obj(self.make_closure(p, env));
            }
            Op::SetHome { f, home } => {
                if let (Value::Obj(f), Value::Obj(h)) = (&r!(f), &r!(home)) {
                    let (f, h) = (*f, *h);
                    if let Kind::Function(c) = &mut self.heap.obj_mut(f).kind {
                        c.home = Some(h);
                    }
                }
            }
            Op::NameFn { f, k, prefix } => {
                if let Value::Obj(f) = r!(f) {
                    let k = r!(k).clone();
                    self.name_function(f, &k, prefix)?;
                }
            }
            Op::Class { d, p, derived, k } => {
                save!();
                let Constant::Function(proto) = &code.constants[k as usize] else {
                    return Ok(Flow::Next);
                };
                let proto = proto.clone();
                let parent = derived.then(|| r!(p).clone());
                let (f, o) = self.make_class(proto, parent)?;
                r!(d) = Value::Obj(f);
                r!(d + 1) = Value::Obj(o);
            }
            Op::SetFields { class, f } => {
                if let (Value::Obj(c), Value::Obj(f)) = (&r!(class), &r!(f)) {
                    let (c, f) = (*c, *f);
                    if let Kind::Function(x) = &mut self.heap.obj_mut(c).kind {
                        x.fields = Some(f);
                    }
                }
            }
            Op::GetFields { d, class } => {
                let f = match r!(class) {
                    Value::Obj(c) => match &self.heap.obj(c).kind {
                        Kind::Function(x) => x.fields,
                        _ => None,
                    },
                    _ => None,
                };
                r!(d) = f.map_or(Value::Undefined, Value::Obj);
            }
            Op::Regex { d, k } => {
                if let Constant::Regex(b, f) = &code.constants[k as usize] {
                    let (b, f) = (b.clone(), f.clone());
                    let p = self.heap.proto(P::RegExp);
                    r!(d) = Value::Obj(self.new_regexp(p, &b, &f)?);
                }
            }
            Op::TemplateObject { d, k } => {
                if let Constant::Template(t) = &code.constants[k as usize] {
                    r!(d) = Value::Obj(self.template_object(&t.clone()));
                }
            }
            Op::ToText { d, s } => {
                if !matches!(r!(s), Value::Str(_)) {
                    let v = r!(s).clone();
                    save!();
                    r!(d) = Value::Str(self.to_str(&v)?);
                } else if d != s {
                    r!(d) = r!(s).clone();
                }
            }
            Op::Text { d, from, n } => {
                let mut out = match &r!(from) {
                    Value::Str(s) => s.clone(),
                    _ => JsStr::empty(),
                };
                for i in 1..n {
                    if let Value::Str(s) = &r!(from + i) {
                        let s = s.clone();
                        out = self.concat(&out, &s)?;
                    }
                }
                r!(d) = Value::Str(out);
            }
            Op::Args { d, mapped } => r!(d) = Value::Obj(self.make_arguments(mapped)),
            Op::RestArgs { d, from } => {
                let f = self.frames.last_mut().expect("a frame");
                let _ = from;
                let v = std::mem::take(&mut f.more().extra);
                r!(d) = Value::Obj(self.heap.alloc_array(v));
            }

            Op::Stash { r, n } => {
                let from = r as usize;
                let all = (from..from + n as usize).map(|i| r!(i).clone()).collect();
                r!(r) = Value::Obj(self.heap.alloc_array(all));
            }
            Op::Unstash { r, n, s, d } => {
                let v = r!(s).clone();
                if let Value::Obj(o) = r!(r) {
                    let all = std::mem::take(&mut self.heap.obj_mut(o).elems);
                    for (i, x) in all.into_iter().take(n as usize).enumerate() {
                        r!(r as usize + i) = x;
                    }
                }
                r!(d) = v;
            }

            Op::ListFrom { a, n } => {
                if let Value::Obj(o) = r!(a) {
                    let all = &mut self.heap.obj_mut(o).elems;
                    all.drain(..all.len().min(n as usize));
                }
            }

            // Functions.
            Op::Itself { d } => {
                let f = self.frames.last().expect("a frame").func;
                r!(d) = if f == u32::MAX {
                    Value::Undefined
                } else {
                    Value::Obj(ObjId(f))
                };
            }
            Op::NewTarget { d } => {
                let t = self.frames.last().expect("a frame").target;
                r!(d) = t.map_or(Value::Undefined, Value::Obj);
            }
            Op::ImportMeta { d } => {
                save!();
                r!(d) = self.import_meta(code)?;
            }
            Op::Call { d, base: b, n } => {
                let at = base + b as usize + 1;
                let argc = n as usize;
                let Value::Obj(id) = self.stack[at - 1] else {
                    return self.not_a_function(code, b, at);
                };
                save!();
                match &self.heap.objs[id.0 as usize].kind {
                    Kind::Function(_) => {
                        self.enter(id, at, argc, None, d, 0)?;
                        self.step()?;
                        return Ok(Flow::Reload);
                    }
                    Kind::Native(f) => {
                        let f = (f.f, f.realm);
                        self.sp = at + 1 + argc;
                        let v = self.call_native(
                            f,
                            Args {
                                at,
                                n: argc,
                                target: None,
                            },
                        );
                        self.sp = base + code.registers as usize;
                        r!(d) = v?;
                        self.step()?;
                    }
                    _ if self.heap.has_flag(id, flag::CALLABLE) => {
                        self.sp = self.sp.max(at + 1 + argc);
                        let v = self.call_odd(id, at, argc);
                        self.sp = base + code.registers as usize;
                        r!(d) = v?;
                    }
                    _ => return self.not_a_function(code, b, at),
                }
            }
            Op::CallSpread { d, base: b } => {
                save!();
                let (f, this) = (r!(b).clone(), r!(b + 1).clone());
                if !self.callable(&f) {
                    return self.not_a_function(code, b, base + b as usize + 1);
                }
                let args = self.list_in(&r!(b + 2).clone());
                r!(d) = self.call(&f, &this, &args)?;
            }
            Op::New { d, base: b, n } => {
                save!();
                let at = base + b as usize + 1;
                let argc = n as usize;
                let f = self.stack[at - 1].clone();
                if !self.is_constructor(&f) {
                    return self.not_a_constructor(code, b, &f);
                }
                let Value::Obj(id) = f else { unreachable!() };
                if let Kind::Function(_) = &self.heap.objs[id.0 as usize].kind {
                    self.make_this(id, at, id)?;
                    let learn = if let (Value::Obj(_), Kind::Function(c)) =
                        (&self.stack[at], &self.heap.obj(id).kind)
                    {
                        c.proto.code.get().is_some_and(|c| c.plain) as u8 * LEARN
                    } else {
                        0
                    };
                    self.enter(id, at, argc, Some(id), d, CONSTRUCT | learn)?;
                    self.step()?;
                    return Ok(Flow::Reload);
                } else {
                    self.sp = at + 1 + argc;
                    let v = self.construct_placed(id, at, argc, id);
                    self.sp = base + code.registers as usize;
                    r!(d) = v?;
                    self.step()?;
                }
            }
            Op::NewSpread { d, base: b } => {
                save!();
                let f = r!(b).clone();
                if !self.is_constructor(&f) {
                    return self.not_a_constructor(code, b, &f);
                }
                let args = self.list_in(&r!(b + 2).clone());
                if let Value::Obj(f) = f {
                    r!(d) = self.construct(f, &args, f)?;
                }
            }
            Op::SuperClass { d, f } => {
                if let Value::Obj(f) = r!(f) {
                    let p = self.get_proto(f)?;
                    r!(d) = Value::opt(p);
                }
            }
            Op::Super { d, base: b, n, nt } => {
                save!();
                let at = base + b as usize + 1;
                let f = self.stack[at - 1].clone();
                if !self.is_constructor(&f) {
                    let s = self.show(&f);
                    let m =
                        format!("Super constructor {s} of anonymous class is not a constructor");
                    return self.type_error(&m);
                }
                if let (Value::Obj(f), Value::Obj(nt)) = (&f, &r!(nt)) {
                    if matches!(self.heap.obj(*f).kind, Kind::Function(_)) {
                        let (f, nt) = (*f, *nt);
                        self.make_this(f, at, nt)?;
                        self.enter(f, at, n as usize, Some(nt), d, CONSTRUCT)?;
                        self.step()?;
                        return Ok(Flow::Reload);
                    }
                }
                let args = self.stack[at + 1..at + 1 + n as usize].to_vec();
                if let (Value::Obj(f), Value::Obj(nt)) = (f, r!(nt).clone()) {
                    r!(d) = self.construct(f, &args, nt)?;
                    self.step()?;
                }
            }
            Op::SuperSpread { d, base: b, nt } => {
                save!();
                let f = r!(b).clone();
                if !self.is_constructor(&f) {
                    let s = self.show(&f);
                    let m =
                        format!("Super constructor {s} of anonymous class is not a constructor");
                    return self.type_error(&m);
                }
                let args = self.list_in(&r!(b + 2).clone());
                if let (Value::Obj(f), Value::Obj(nt)) = (f, r!(nt).clone()) {
                    r!(d) = self.construct(f, &args, nt)?;
                    self.step()?;
                }
            }
            Op::Eval { d, base: b, n, k } => {
                save!();
                let args = (0..n).map(|i| r!(b + 2 + i).clone()).collect();
                r!(d) = self.eval_call(code, base + b as usize, args, k)?;
            }
            Op::EvalSpread { d, base: b, k } => {
                save!();
                let args = self.list_in(&r!(b + 2).clone());
                r!(d) = self.eval_call(code, base + b as usize, args, k)?;
            }
            Op::Import { d, s, options } => {
                save!();
                let (s, o) = (r!(s).clone(), r!(options).clone());
                r!(d) = self.import_call(&s, &o, code)?;
            }
            Op::Ret { s } => {
                let v = r!(s).clone();
                let f = self.frames.pop().expect("a frame");
                let v = self.returned(&f, v);
                leave!(f, v);
            }
            Op::RetUndef => {
                let f = self.frames.pop().expect("a frame");
                let v = self.returned(&f, Value::Undefined);
                leave!(f, v);
            }
            Op::RetThis { s, this } => {
                let v = match &r!(s) {
                    v @ Value::Obj(_) => v.clone(),
                    Value::Undefined => {
                        let v = r!(this).clone();
                        if v.is_empty() {
                            let from = self.caller_realm();
                            return self.in_realm(from, |vm| vm.no_this());
                        }
                        v
                    }
                    _ => {
                        let m = "Derived constructors may only return object or undefined";
                        let from = self.caller_realm();
                        return self.in_realm(from, |vm| vm.type_error(m));
                    }
                };
                self.signal = Signal::Done;
                let f = self.frames.pop().expect("a frame");
                leave!(f, v);
            }

            // Arithmetic.
            Op::Add { d, a, b } => {
                let v = match (&r!(a), &r!(b)) {
                    (Value::Num(x), Value::Num(y)) => Value::Num(x + y),
                    (Value::Str(x), Value::Str(y)) => {
                        let (x, y) = (x.clone(), y.clone());
                        Value::Str(self.concat(&x, &y)?)
                    }
                    (x, y) => {
                        let (x, y) = (x.clone(), y.clone());
                        save!();
                        self.add(&x, &y)?
                    }
                };
                r!(d) = v;
            }
            Op::Sub { d, a, b } => arith!(d, a, b, Math::Sub, |x, y| x - y),
            Op::Mul { d, a, b } => arith!(d, a, b, Math::Mul, |x, y| x * y),
            Op::Div { d, a, b } => arith!(d, a, b, Math::Div, |x, y| x / y),
            Op::Mod { d, a, b } => arith!(d, a, b, Math::Mod, |x, y| modulo(x, y)),
            Op::Exp { d, a, b } => {
                arith!(d, a, b, Math::Exp, |x, y| crate::ops::power(x, y))
            }
            Op::BitAnd { d, a, b } => arith!(d, a, b, Math::And, |x, y| (conv::to_int32(x)
                & conv::to_int32(y))
                as f64),
            Op::BitOr { d, a, b } => arith!(d, a, b, Math::Or, |x, y| (conv::to_int32(x)
                | conv::to_int32(y))
                as f64),
            Op::BitXor { d, a, b } => arith!(d, a, b, Math::Xor, |x, y| (conv::to_int32(x)
                ^ conv::to_int32(y))
                as f64),
            Op::Shl { d, a, b } => arith!(d, a, b, Math::Shl, |x, y| conv::to_int32(x)
                .wrapping_shl(conv::to_int32(y) as u32)
                as f64),
            Op::Shr { d, a, b } => arith!(d, a, b, Math::Shr, |x, y| conv::to_int32(x)
                .wrapping_shr(conv::to_int32(y) as u32)
                as f64),
            Op::UShr { d, a, b } => arith!(d, a, b, Math::UShr, |x, y| (conv::to_int32(x) as u32)
                .wrapping_shr(conv::to_int32(y) as u32)
                as f64),
            Op::AddI { d, a, v } => {
                let x = match &r!(a) {
                    Value::Num(x) => Value::Num(x + v as f64),
                    x => {
                        let x = x.clone();
                        save!();
                        self.arith(Math::Sub, &x, &Value::Num(-(v as f64)))?
                    }
                };
                r!(d) = x;
            }
            Op::BitAndI { d, a, v } => {
                let x = match &r!(a) {
                    Value::Num(x) => Value::Num((conv::to_int32(*x) & v) as f64),
                    x => {
                        let x = x.clone();
                        save!();
                        self.arith(Math::And, &x, &Value::Num(v as f64))?
                    }
                };
                r!(d) = x;
            }
            Op::ShrI { d, a, v } => {
                let x = match &r!(a) {
                    Value::Num(x) => Value::Num((conv::to_int32(*x) >> v) as f64),
                    x => {
                        let x = x.clone();
                        save!();
                        self.arith(Math::Shr, &x, &Value::Num(v as f64))?
                    }
                };
                r!(d) = x;
            }
            Op::ShlI { d, a, v } => {
                save!();
                let x = r!(a).clone();
                r!(d) = self.arith(Math::Shl, &x, &Value::Num(v as f64))?;
            }
            Op::UShrI { d, a, v } => {
                save!();
                let x = r!(a).clone();
                r!(d) = self.arith(Math::UShr, &x, &Value::Num(v as f64))?;
            }
            Op::BitOrI { d, a, v } => {
                save!();
                let x = r!(a).clone();
                r!(d) = self.arith(Math::Or, &x, &Value::Num(v as f64))?;
            }
            Op::MulI { d, a, v } => {
                save!();
                let x = r!(a).clone();
                r!(d) = self.arith(Math::Mul, &x, &Value::Num(v as f64))?;
            }
            Op::AddN { d, a, v } => {
                save!();
                let x = r!(a).clone();
                r!(d) = self.add(&x, &Value::Num(v as f64))?;
            }
            Op::Lt { d, a, b } => r!(d) = Value::Bool(compare!(a, b, |x, y| x < y, Ordering::Less)),
            Op::Le { d, a, b } => {
                r!(d) = Value::Bool(compare!(
                    a,
                    b,
                    |x, y| x <= y,
                    Ordering::Less | Ordering::Equal
                ))
            }
            Op::Gt { d, a, b } => {
                r!(d) = Value::Bool(compare!(a, b, |x, y| x > y, Ordering::Greater))
            }
            Op::Ge { d, a, b } => {
                r!(d) = Value::Bool(compare!(
                    a,
                    b,
                    |x, y| x >= y,
                    Ordering::Greater | Ordering::Equal
                ))
            }
            Op::Eq { d, a, b } => {
                let (x, y) = (r!(a).clone(), r!(b).clone());
                save!();
                r!(d) = Value::Bool(self.loose_eq(&x, &y)?);
            }
            Op::Ne { d, a, b } => {
                let (x, y) = (r!(a).clone(), r!(b).clone());
                save!();
                r!(d) = Value::Bool(!self.loose_eq(&x, &y)?);
            }
            Op::SEq { d, a, b } => r!(d) = Value::Bool(r!(a).same(&r!(b))),
            Op::SNe { d, a, b } => r!(d) = Value::Bool(!r!(a).same(&r!(b))),
            Op::InstanceOf { d, a, b } => {
                save!();
                if let Value::Obj(y) = r!(b) {
                    let x = match r!(a) {
                        Value::Obj(x) => Some(x),
                        _ => None,
                    };
                    if let Some(yes) = self.quick_instance(x, y) {
                        r!(d) = Value::Bool(yes);
                        return Ok(Flow::Next);
                    }
                }
                let (x, y) = (r!(a).clone(), r!(b).clone());
                r!(d) = Value::Bool(self.instance_of(&x, &y)?);
                if let Value::Obj(f) = y {
                    if matches!(self.heap.obj(f).kind, Kind::Function(_)) {
                        self.learn(f, None);
                    }
                }
            }
            Op::In { d, a, b } => {
                save!();
                let (x, y) = (r!(a).clone(), r!(b).clone());
                r!(d) = Value::Bool(self.is_in(&x, &y)?);
            }
            Op::Neg { d, s } => {
                let v = match &r!(s) {
                    Value::Num(x) => Value::Num(-x),
                    v => {
                        let v = v.clone();
                        save!();
                        match self.to_numeric(&v)? {
                            Value::Big(b) => Value::Big(Rc::new(b.neg())),
                            Value::Num(x) => Value::Num(-x),
                            v => v,
                        }
                    }
                };
                r!(d) = v;
            }
            Op::ToNumber { d, s } => {
                let v = r!(s).clone();
                save!();
                r!(d) = Value::Num(self.to_number(&v)?);
            }
            Op::ToNumeric { d, s } => {
                let v = r!(s).clone();
                save!();
                r!(d) = self.to_numeric(&v)?;
            }
            Op::BitNot { d, s } => {
                let v = r!(s).clone();
                save!();
                r!(d) = match self.to_numeric(&v)? {
                    Value::Big(b) => Value::Big(Rc::new(b.not())),
                    Value::Num(x) => Value::Num(!conv::to_int32(x) as f64),
                    v => v,
                };
            }
            Op::Not { d, s } => r!(d) = Value::Bool(!r!(s).truthy()),
            Op::TypeOf { d, s } => {
                let a = self.type_of(&r!(s));
                r!(d) = Value::Str(self.heap.atoms.str(a).clone());
            }
            Op::Inc { d, s } | Op::Dec { d, s } => {
                let by = if let Op::Inc { .. } = op { 1 } else { -1 };
                let v = match &r!(s) {
                    Value::Num(x) => Value::Num(x + by as f64),
                    v => {
                        let v = v.clone();
                        save!();
                        match self.to_numeric(&v)? {
                            Value::Num(x) => Value::Num(x + by as f64),
                            Value::Big(b) => {
                                let one = crate::bigint::BigInt::from_i64(by);
                                Value::Big(Rc::new(b.add(&one)))
                            }
                            v => v,
                        }
                    }
                };
                r!(d) = v;
            }

            Op::PostInc { d, s } | Op::PostDec { d, s } => {
                let by = if let Op::PostInc { .. } = op { 1 } else { -1 };
                let v = r!(s).clone();
                save!();
                let old = self.to_numeric(&v)?;
                r!(s) = match &old {
                    Value::Big(b) => {
                        let one = crate::bigint::BigInt::from_i64(by);
                        Value::Big(Rc::new(b.add(&one)))
                    }
                    v => Value::Num(v.num().unwrap_or(f64::NAN) + by as f64),
                };
                r!(d) = old;
            }

            // Going elsewhere.
            Op::Jump { t } => go!(t),
            Op::JNull { s, t } => {
                if matches!(r!(s), Value::Null) {
                    go!(t)
                }
            }
            Op::JNotNull { s, t } => {
                if !matches!(r!(s), Value::Null) {
                    go!(t)
                }
            }
            Op::JEqI { a, v, t } => {
                let x = r!(a).clone();
                save!();
                if self.loose_eq(&x, &Value::Num(v as f64))? {
                    go!(t)
                }
            }
            Op::JNeI { a, v, t } => {
                let x = r!(a).clone();
                save!();
                if !self.loose_eq(&x, &Value::Num(v as f64))? {
                    go!(t)
                }
            }
            Op::JLeI { a, v, t }
            | Op::JNotLeI { a, v, t }
            | Op::JGtI { a, v, t }
            | Op::JNotGtI { a, v, t }
            | Op::JGeI { a, v, t }
            | Op::JNotGeI { a, v, t } => {
                let x = r!(a).clone();
                save!();
                let r = self.less(&x, &Value::Num(v as f64))?;
                let (less, equal) = (r == Some(Ordering::Less), r == Some(Ordering::Equal));
                let greater = r == Some(Ordering::Greater);
                let yes = match op {
                    Op::JLeI { .. } => less || equal,
                    Op::JNotLeI { .. } => !(less || equal),
                    Op::JGtI { .. } => greater,
                    Op::JNotGtI { .. } => !greater,
                    Op::JGeI { .. } => greater || equal,
                    _ => !(greater || equal),
                };
                if yes {
                    go!(t)
                }
            }
            Op::JTrue { s, t } => {
                if r!(s).truthy() {
                    go!(t)
                }
            }
            Op::JFalse { s, t } => {
                if !r!(s).truthy() {
                    go!(t)
                }
            }
            Op::JNullish { s, t } => {
                if r!(s).is_nullish() {
                    go!(t)
                }
            }
            Op::JNotNullish { s, t } => {
                if !r!(s).is_nullish() {
                    go!(t)
                }
            }
            Op::JUndef { s, t } => {
                if r!(s).is_undefined() {
                    go!(t)
                }
            }
            Op::JNotUndef { s, t } => {
                if !r!(s).is_undefined() {
                    go!(t)
                }
            }
            Op::JLt { a, b, t } => {
                if compare!(a, b, |x, y| x < y, Ordering::Less) {
                    go!(t)
                }
            }
            Op::JLe { a, b, t } => {
                if compare!(a, b, |x, y| x <= y, Ordering::Less | Ordering::Equal) {
                    go!(t)
                }
            }
            Op::JGt { a, b, t } => {
                if compare!(a, b, |x, y| x > y, Ordering::Greater) {
                    go!(t)
                }
            }
            Op::JGe { a, b, t } => {
                if compare!(a, b, |x, y| x >= y, Ordering::Greater | Ordering::Equal) {
                    go!(t)
                }
            }
            Op::JNotLt { a, b, t } => {
                if !compare!(a, b, |x, y| x < y, Ordering::Less) {
                    go!(t)
                }
            }
            Op::JNotLe { a, b, t } => {
                if !compare!(a, b, |x, y| x <= y, Ordering::Less | Ordering::Equal) {
                    go!(t)
                }
            }
            Op::JNotGt { a, b, t } => {
                if !compare!(a, b, |x, y| x > y, Ordering::Greater) {
                    go!(t)
                }
            }
            Op::JNotGe { a, b, t } => {
                if !compare!(a, b, |x, y| x >= y, Ordering::Greater | Ordering::Equal) {
                    go!(t)
                }
            }
            Op::JSEq { a, b, t } => {
                if r!(a).same(&r!(b)) {
                    go!(t)
                }
            }
            Op::JSNe { a, b, t } => {
                if !r!(a).same(&r!(b)) {
                    go!(t)
                }
            }
            Op::JEq { a, b, t } => {
                let (x, y) = (r!(a).clone(), r!(b).clone());
                save!();
                if self.loose_eq(&x, &y)? {
                    go!(t)
                }
            }
            Op::JNe { a, b, t } => {
                let (x, y) = (r!(a).clone(), r!(b).clone());
                save!();
                if !self.loose_eq(&x, &y)? {
                    go!(t)
                }
            }
            Op::JLtI { a, v, t } => {
                let yes = match &r!(a) {
                    Value::Num(x) => *x < v as f64,
                    x => {
                        let x = x.clone();
                        save!();
                        self.less(&x, &Value::Num(v as f64))? == Some(Ordering::Less)
                    }
                };
                if yes {
                    go!(t)
                }
            }
            Op::JNotLtI { a, v, t } => {
                let yes = match &r!(a) {
                    Value::Num(x) => *x < v as f64,
                    x => {
                        let x = x.clone();
                        save!();
                        self.less(&x, &Value::Num(v as f64))? == Some(Ordering::Less)
                    }
                };
                if !yes {
                    go!(t)
                }
            }
            Op::JSEqI { a, v, t } => {
                if matches!(&r!(a), Value::Num(x) if *x == v as f64) {
                    go!(t)
                }
            }
            Op::JSNeI { a, v, t } => {
                if !matches!(&r!(a), Value::Num(x) if *x == v as f64) {
                    go!(t)
                }
            }
            Op::Throw { s } => return Err(Halt::Throw(r!(s).clone())),

            // Going over things.
            Op::Iter { d, s } => {
                save!();
                let v = r!(s).clone();
                let (a, b) = self.iterator_of(&v)?;
                r!(d) = a;
                r!(d + 1) = b;
                r!(d + 2) = Value::Bool(false);
            }
            Op::Step { it, d, t } => {
                if let Value::Bool(true) = r!(it + 2) {
                    go!(t);
                    return Ok(Flow::Next);
                }
                if let (Value::Obj(o), Value::Num(i)) = (&r!(it), &r!(it + 1)) {
                    let (o, i) = (*o, *i as usize);
                    let v = match self.heap.objs[o.0 as usize].elems.get(i) {
                        Some(v) if !v.is_empty() => Some(v.clone()),
                        _ if i < self.heap.array_len(o) as usize => {
                            save!();
                            Some(self.get(o, i as u32)?)
                        }
                        _ => None,
                    };
                    match v {
                        Some(v) => {
                            r!(d) = v;
                            r!(it + 1) = Value::Num(i as f64 + 1.0);
                        }
                        None => {
                            r!(it + 2) = Value::Bool(true);
                            go!(t);
                        }
                    }
                    return Ok(Flow::Next);
                }
                save!();
                r!(it + 2) = Value::Bool(true);
                let (a, b) = (r!(it).clone(), r!(it + 1).clone());
                match self.iterator_step(&a, &b)? {
                    Some(v) => {
                        r!(it + 2) = Value::Bool(false);
                        r!(d) = v;
                    }
                    None => go!(t),
                }
            }
            Op::StepAll { it, d } => {
                save!();
                let out = self.new_array(Vec::new());
                r!(d) = Value::Obj(out);
                if !matches!(r!(it + 2), Value::Bool(true)) {
                    r!(it + 2) = Value::Bool(true);
                    let (a, mut b) = (r!(it).clone(), r!(it + 1).clone());
                    while let Some(v) = self.next_of(&a, &mut b)? {
                        self.heap.obj_mut(out).elems.push(v);
                        self.step()?;
                    }
                }
            }
            Op::Close { it, quiet } => {
                if !matches!(r!(it + 2), Value::Bool(true)) {
                    save!();
                    r!(it + 2) = Value::Bool(true);
                    if !matches!(r!(it + 1), Value::Num(_)) {
                        let a = r!(it).clone();
                        self.close_iterator(&a, quiet)?;
                    }
                }
            }
            Op::CheckObject { s } => {
                if r!(s).obj().is_none() {
                    let v = r!(s).clone();
                    let v = self.show(&v);
                    return self.type_error(&format!("{v} is not an object"));
                }
            }
            Op::AsyncIter { d, s } => {
                save!();
                let v = r!(s).clone();
                let (a, b) = self.async_iterator_of(&v)?;
                r!(d) = a;
                r!(d + 1) = b;
                r!(d + 2) = Value::Bool(false);
            }
            Op::AsyncStep { it, d } => {
                save!();
                r!(it + 2) = Value::Bool(true);
                let (a, b) = (r!(it).clone(), r!(it + 1).clone());
                r!(d) = self.call(&b, &a, &[])?;
            }
            Op::AsyncStepDone { it, d, t } => {
                save!();
                let v = r!(d).clone();
                let Value::Obj(o) = v else {
                    let v = self.show(&v);
                    return self.type_error(&format!("Iterator result {v} is not an object"));
                };
                if self.get(o, n::DONE)?.truthy() {
                    go!(t);
                } else {
                    r!(d) = self.get(o, n::VALUE)?;
                    r!(it + 2) = Value::Bool(false);
                }
            }
            Op::AsyncClose { it, d, quiet } => {
                r!(d) = Value::Undefined;
                if !matches!(r!(it + 2), Value::Bool(true)) {
                    save!();
                    r!(it + 2) = Value::Bool(true);
                    let a = r!(it).clone();
                    let r = self.async_close(&a);
                    match r {
                        Ok(v) => r!(d) = v,
                        Err(Halt::Throw(_)) if quiet => {}
                        Err(h) => return Err(h),
                    }
                }
            }
            Op::ForIn { d, s } => {
                save!();
                let v = r!(s).clone();
                r!(d) = self.for_in(&v)?;
            }
            Op::ForInNext { it, d, t } => {
                save!();
                match r!(it) {
                    Value::Obj(o) => match self.for_in_next(o)? {
                        Some(v) => r!(d) = v,
                        None => go!(t),
                    },
                    _ => go!(t),
                }
            }

            Op::Safe => self.step()?,

            // Stopping in the middle.
            Op::Start => {
                save!();
                let (f, v) = self.start()?;
                leave!(f, v);
            }
            Op::Yield { s, .. } => {
                save!();
                let v = r!(s).clone();
                self.park();
                self.signal = Signal::Yield;
                return Ok(Flow::Return(v));
            }
            Op::YieldStar { s, .. } => {
                save!();
                let v = r!(s).clone();
                self.park();
                self.signal = Signal::Yield;
                self.resumed = 1;
                return Ok(Flow::Return(v));
            }
            Op::JResumed { t } => {
                let f = self.frames.last_mut().expect("a frame");
                if f.flags & RETURNED == 0 {
                    *pc = t as usize;
                } else {
                    f.flags &= !RETURNED;
                }
            }
            Op::Await { s, .. } => {
                save!();
                let v = r!(s).clone();
                let p = self.promise_of(&v)?;
                let f = self.frames.last_mut().expect("a frame");
                let first = f.flags & (WAITED | ASYNC) == ASYNC;
                f.flags |= WAITED;
                let (entry, ret) = (f.flags & ENTRY != 0, f.ret);
                let v = match f.promise() {
                    Some(p) if first => Value::Obj(p),
                    _ => Value::Undefined,
                };
                let co = self.park();
                self.on_settled(p, Reaction::Resume(co));
                self.signal = Signal::Await;
                if entry {
                    return Ok(Flow::Return(v));
                }
                self.give(ret, v);
                return Ok(Flow::Reload);
            }
            Op::Delegate { it, s, d } => {
                save!();
                let how = r!(it + 2).num().unwrap_or(0.0) as u8;
                let (a, b, v) = (r!(it).clone(), r!(it + 1).clone(), r!(s).clone());
                let (r, how) = self.delegate(&a, &b, v, how)?;
                r!(d) = r;
                r!(it + 2) = Value::Num(how as f64);
            }
            Op::DelegateDone { it, d, t } => {
                if matches!(r!(it + 2), Value::Num(3.0)) {
                    go!(t);
                    return Ok(Flow::Next);
                }
                save!();
                let v = r!(d).clone();
                let Value::Obj(o) = v else {
                    let v = self.show(&v);
                    return self.type_error(&format!("Iterator result {v} is not an object"));
                };
                if self.get(o, n::DONE)?.truthy() {
                    r!(d) = self.get(o, n::VALUE)?;
                    if matches!(r!(it + 2), Value::Num(1.0)) {
                        r!(it + 2) = Value::Num(0.0);
                    }
                    go!(t);
                } else if self.is_async_frame() {
                    r!(d) = self.get(o, n::VALUE)?;
                }
            }

            Op::Using { list, s, wait } => {
                save!();
                let v = r!(s).clone();
                if let Value::Obj(l) = r!(list) {
                    self.using(l, &v, wait)?;
                }
            }
            Op::Dispose { list, d, t } => {
                save!();
                r!(d) = Value::Undefined;
                if let Value::Obj(l) = r!(list) {
                    match self.dispose_last(l)? {
                        Some(v) => r!(d) = v,
                        None => go!(t),
                    }
                }
            }
            Op::Suppress { list, s } => {
                let v = r!(s).clone();
                if let Value::Obj(l) = r!(list) {
                    self.suppress(l, v);
                }
            }
            Op::DisposeEnd { list } => {
                if let Value::Obj(l) = r!(list) {
                    if let Some(v) = self.suppressed(l) {
                        return Err(Halt::Throw(v));
                    }
                }
            }
        }
        Ok(Flow::Next)
    }

    // ---- parts of the loop that are long or rare ----

    #[inline(always)]
    fn env_at(&self, depth: u16) -> usize {
        let mut e = self.frames[self.frames.len() - 1].env as usize;
        for _ in 0..depth {
            e = self.heap.envs[e].parent as usize;
        }
        e
    }

    #[cold]
    fn unset<T>(&mut self, code: &Code, name: u32) -> Res<T> {
        self.unset_name(name_of(code, name))
    }

    fn unset_name<T>(&mut self, a: crate::string::Atom) -> Res<T> {
        if a == n::THIS_VAR {
            return self.no_this();
        }
        let s = self.heap.atoms.str(a).to_rust();
        let m = format!("Cannot access '{s}' before initialization");
        self.throw(P::ReferenceError, &m)
    }

    fn no_this<T>(&mut self) -> Res<T> {
        self.throw(P::ReferenceError, "Must call super constructor in derived class before accessing 'this' or returning from derived constructor")
    }

    fn returned(&mut self, f: &Frame, v: Value) -> Value {
        self.signal = Signal::Done;
        if f.flags & (CONSTRUCT | ASYNC) == 0 {
            return v;
        }
        if f.flags & LEARN != 0 {
            if let Value::Obj(o) = self.stack[f.base as usize] {
                self.learn(ObjId(f.func), Some(o));
            }
        }
        if f.flags & ASYNC != 0 {
            return self.finish_async(f, Ok(v));
        }
        match v {
            Value::Obj(_) => v,
            _ => self.stack[f.base as usize].clone(),
        }
    }

    /// The code from the place of a call up to its arguments, for messages.
    fn called_text(&self, code: &Code) -> Option<String> {
        let source = code.source.as_ref()?;
        let from = code.place(self.pc) as usize;
        let mut s = String::new();
        let mut i = from;
        let mut word = true;
        while let Some(c) = source.text.get(i) {
            let ch = char::from_u32(c as u32)?;
            let part = ch.is_alphanumeric() || ch == '_' || ch == '$' || ch == '#';
            if !part && !(ch == '.' && !word) {
                break;
            }
            word = ch == '.';
            s.push(ch);
            i += 1;
        }
        if s.starts_with("new") && source.text.get(i) == Some(32) {
            s = String::new();
            i += 1;
            while let Some(c) = source.text.get(i) {
                let ch = char::from_u32(c as u32)?;
                if !(ch.is_alphanumeric() || "_$#.".contains(ch)) {
                    break;
                }
                s.push(ch);
                i += 1;
            }
            return (!s.is_empty()).then_some(s);
        }
        let next = source.text.get(i)?;
        let whole = next == b'(' as u16 || next == b'`' as u16;
        (whole && !s.is_empty() && s.len() < 100).then_some(s)
    }

    #[cold]
    fn not_a_function<T>(&mut self, code: &Code, b: R, at: usize) -> Res<T> {
        if let Some(s) = self.called_text(code) {
            return self.type_error(&format!("{s} is not a function"));
        }
        // The property it was fetched from, if there is one.
        let from = code.ops[..self.pc].iter().rev().take(64);
        let mut name = None;
        for o in from {
            match o {
                Op::Get { d, ic, .. } if *d == b => {
                    name = Some(code.names[*ic as usize]);
                    break;
                }
                _ => {}
            }
        }
        if let Some(a) = name {
            let s = self.heap.atoms.str(a).to_rust();
            let m = format!("(intermediate value).{s} is not a function");
            return self.type_error(&m);
        }
        let f = self.stack[at - 1].clone();
        self.not_callable(&f)
    }

    #[cold]
    fn not_a_constructor<T>(&mut self, code: &Code, _: R, f: &Value) -> Res<T> {
        let s = match self.called_text(code) {
            Some(s) => s,
            None => self.show(f),
        };
        self.type_error(&format!("{s} is not a constructor"))
    }

    fn list_in(&self, v: &Value) -> Vec<Value> {
        match v {
            Value::Obj(o) => {
                let all = self.heap.obj(*o).elems.iter();
                let gap = |v: &Value| match v {
                    Value::Empty => Value::Undefined,
                    v => v.clone(),
                };
                all.map(gap).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Whether no prototype of arrays has numbered properties.
    #[inline]
    /// Whether missing elements are missing in the prototypes too.
    pub fn plain_index(&self) -> bool {
        let a = self.heap.obj(self.heap.protos.0[P::Array as usize]);
        let o = self.heap.obj(self.heap.protos.0[P::Object as usize]);
        a.elems.is_empty() && o.elems.is_empty() && (a.flags | o.flags) & flag::SPARSE == 0
    }

    /// Whether an array inherits from nothing that has numbered properties or
    /// is odd in some other way.
    pub(crate) fn usual_array(&self, o: ObjId) -> bool {
        let last = self.heap.protos.0[P::Array as usize];
        let mut at = o;
        for _ in 0..4 {
            match self.heap.proto_of(at) {
                Some(p) if p == last => return self.plain_index(),
                Some(p) => at = p,
                None => return false,
            }
            let x = self.heap.obj(at);
            if x.flags & (flag::EXOTIC | flag::SPARSE) != 0 || !x.elems.is_empty() {
                return false;
            }
        }
        false
    }

    fn get_slow(&mut self, code: &Code, v: &Value, ic: u32) -> Res<Value> {
        let k = Key::Str(code.names[ic as usize]);
        let start = match v {
            Value::Obj(o) => *o,
            Value::Undefined | Value::Null => return self.get_v(v, k),
            _ => {
                if k == Key::Str(n::LENGTH) {
                    return self.get_v(v, k);
                }
                self.proto_for(v).unwrap_or(self.global)
            }
        };
        let mut at = start;
        loop {
            let x = self.heap.obj(at);
            // Strings are only special in their length and characters.
            let odd = x.flags & flag::EXOTIC != 0 && !matches!(x.kind, Kind::Str(_));
            let sized = x.flags & (flag::ARRAY | flag::EXOTIC) != 0;
            if odd || (sized && k == Key::Str(n::LENGTH)) {
                if let (Kind::Typed(t), true) = (&x.kind, k == Key::Str(n::LENGTH)) {
                    let t = **t;
                    if at == start && self.usual_length(at) {
                        code.jit.seen(ic, code.caches[ic as usize].get());
                        code.caches[ic as usize].set(Cache {
                            shape: self.heap.obj(at).shape,
                            epoch: self.heap.epoch,
                            holder: TYPED,
                            slot: 0,
                        });
                        return Ok(self.typed_len(&t).unwrap_or(0).into());
                    }
                }
                return self.get_from(at, k, v);
            }
            if let Some((slot, attrs)) = self.heap.find(at, k) {
                let found = self.heap.obj(at).slots[slot as usize].clone();
                if let Value::Accessor(a) = &found {
                    return match a.get {
                        Some(f) => self.call(&Value::Obj(f), v, &[]),
                        None => Ok(Value::Undefined),
                    };
                }
                let own = at == start;
                debug_assert!(attrs & ACC == 0);
                if own || !self.heap.has_flag(start, flag::DICT) {
                    code.jit.seen(ic, code.caches[ic as usize].get());
                    code.caches[ic as usize].set(Cache {
                        shape: self.heap.obj(start).shape,
                        epoch: self.heap.epoch,
                        holder: if own { OWN } else { at.0 },
                        slot,
                    });
                }
                return Ok(found);
            }
            match self.heap.proto_of(at) {
                Some(p) => at = p,
                None => return Ok(Value::Undefined),
            }
        }
    }

    /// Whether a typed array has the `length` they all inherit.
    fn usual_length(&mut self, o: ObjId) -> bool {
        let k = Key::Str(n::LENGTH);
        if self.heap.has_flag(o, flag::DICT) || self.heap.find(o, k).is_some() {
            return false;
        }
        let mut at = o;
        while let Some(p) = self.heap.proto_of(at) {
            if self.heap.has_flag(p, flag::EXOTIC) {
                return false;
            }
            if let Some((slot, _)) = self.heap.find(p, k) {
                let v = &self.heap.obj(p).slots[slot as usize];
                return matches!(v, Value::Accessor(a) if a.get == Some(self.intr.typed_length));
            }
            at = p;
        }
        false
    }

    fn set_slow(&mut self, code: &Code, o: &Value, v: Value, ic: u32) -> Res<()> {
        let a = code.names[ic as usize];
        let k = Key::Str(a);
        let Value::Obj(id) = o else {
            return self.set_key(o, k, v, code.strict);
        };
        let id = *id;
        let x = self.heap.obj(id);
        if x.flags & (flag::EXOTIC | flag::ARRAY) == 0 {
            let before = x.shape;
            let plain = x.flags & (flag::DICT | flag::PROTO | flag::FIXED | flag::LAZY) == 0;
            if let Some((slot, attrs)) = self.heap.find(id, k) {
                if attrs & (ACC | W) == W {
                    code.jit.seen(ic, code.caches[ic as usize].get());
                    code.caches[ic as usize].set(Cache {
                        shape: self.heap.obj(id).shape,
                        epoch: 0,
                        holder: OWN,
                        slot,
                    });
                    self.heap.obj_mut(id).slots[slot as usize] = v;
                    return Ok(());
                }
            } else if plain {
                if !self.set_on(id, k, v, o)? {
                    return self.refused(id, k, code.strict);
                }
                let y = self.heap.obj(id);
                let added = y.flags & flag::DICT == 0
                    && self.heap.find(id, k).is_some_and(|(s, a)| {
                        a == WEC && s as usize + 1 == self.heap.obj(id).slots.len()
                    });
                // Only if this one property was all that changed.
                if added && self.heap.follows(before, self.heap.obj(id).shape) {
                    code.jit.seen(ic, code.caches[ic as usize].get());
                    code.caches[ic as usize].set(Cache {
                        shape: before,
                        epoch: self.heap.epoch,
                        holder: ADD,
                        slot: self.heap.obj(id).shape,
                    });
                }
                return Ok(());
            }
        }
        if !self.set_on(id, k, v, o)? {
            return self.refused(id, k, code.strict);
        }
        Ok(())
    }

    fn refused(&mut self, o: ObjId, k: Key, strict: bool) -> Res<()> {
        if strict {
            return self.cant_assign(o, k);
        }
        Ok(())
    }

    /// `o[k] = v` for any `o`.
    pub fn set_key(&mut self, o: &Value, k: Key, v: Value, strict: bool) -> Res<()> {
        let id = match o {
            Value::Obj(id) => *id,
            Value::Undefined | Value::Null => {
                let (o, name) = (self.show(o), self.key_text(k));
                let m = format!("Cannot set properties of {o} (setting '{name}')");
                return self.type_error(&m);
            }
            _ => self.proto_for(o).unwrap_or(self.global),
        };
        if !self.set_on(id, k, v, o)? && strict {
            if o.obj().is_none() {
                let (o, name) = (self.show(o), self.key_text(k));
                let m = format!("Cannot create property '{name}' on value '{o}'");
                return self.type_error(&m);
            }
            return self.cant_assign(id, k);
        }
        Ok(())
    }

    fn get_at(&mut self, o: &Value, k: &Value) -> Res<Value> {
        if let (Value::Str(s), Value::Num(i)) = (o, k) {
            let at = *i as usize;
            if at as f64 == *i && at < s.len() {
                return Ok(self.char_at(s, at));
            }
        }
        if o.is_nullish() {
            let (o, k) = (self.show(o), self.show(k));
            let k = k.trim_matches('"');
            let m = format!("Cannot read properties of {o} (reading '{k}')");
            return self.type_error(&m);
        }
        let k = self.to_key(k)?;
        self.get_v(o, k)
    }

    fn set_at(&mut self, o: &Value, k: &Value, v: Value, strict: bool) -> Res<()> {
        if o.is_nullish() {
            let (o, k) = (self.show(o), self.show(k));
            let k = k.trim_matches('"');
            let m = format!("Cannot set properties of {o} (setting '{k}')");
            return self.type_error(&m);
        }
        let k = self.to_key(k)?;
        self.set_key(o, k, v, strict)
    }

    fn define_slow(&mut self, code: &Code, o: ObjId, v: Value, ic: u32) -> Res<()> {
        let k = Key::Str(code.names[ic as usize]);
        let x = self.heap.obj(o);
        let plain =
            flag::EXOTIC | flag::ARRAY | flag::DICT | flag::FIXED | flag::LAZY | flag::PROTO;
        if x.flags & plain == 0 && self.heap.find(o, k).is_none() {
            let before = self.heap.obj(o).shape;
            self.heap.add(o, k, v, WEC);
            let x = self.heap.obj(o);
            if x.flags & flag::DICT == 0 {
                code.caches[ic as usize].set(Cache {
                    shape: before,
                    epoch: 0,
                    holder: ADD,
                    slot: x.shape,
                });
            }
            return Ok(());
        }
        self.create(o, k, v)
    }

    // ---- global names ----

    fn get_global(&mut self, code: &Code, ic: u32, quiet: bool) -> Res<Value> {
        let a = code.names[ic as usize];
        if let Some(i) = self.lexical_index.get(&a).copied() {
            let v = self.lexical[i as usize].1.clone();
            if v.is_empty() {
                let s = self.heap.atoms.str(a).to_rust();
                let m = format!("Cannot access '{s}' before initialization");
                return self.throw(P::ReferenceError, &m);
            }
            code.caches[ic as usize].set(Cache {
                shape: u32::MAX,
                epoch: 0,
                holder: LEXICAL,
                slot: i,
            });
            return Ok(v);
        }
        let (g, k) = (self.global, Key::Str(a));
        if let Some((slot, attrs)) = self.heap.find(g, k) {
            let v = self.heap.obj(g).slots[slot as usize].clone();
            if attrs & ACC == 0 {
                code.caches[ic as usize].set(Cache {
                    shape: self.heap.obj(g).shape,
                    epoch: self.lexical.len() as u32,
                    holder: OWN,
                    slot,
                });
                return Ok(v);
            }
        } else if !self.has(g, k)? {
            if quiet {
                return Ok(Value::Undefined);
            }
            let s = self.heap.atoms.str(a).to_rust();
            return self.throw(P::ReferenceError, &format!("{s} is not defined"));
        }
        self.get(g, k)
    }

    fn set_global(&mut self, code: &Code, ic: u32, v: Value) -> Res<()> {
        let a = code.names[ic as usize];
        if let Some(i) = self.lexical_index.get(&a).copied() {
            let l = &mut self.lexical[i as usize];
            if l.1.is_empty() {
                let s = self.heap.atoms.str(a).to_rust();
                let m = format!("Cannot access '{s}' before initialization");
                return self.throw(P::ReferenceError, &m);
            }
            if l.2 {
                return self.type_error("Assignment to constant variable.");
            }
            l.1 = v;
            code.caches[ic as usize].set(Cache {
                holder: LEXICAL,
                slot: i,
                ..Cache::NEW
            });
            return Ok(());
        }
        let (g, k) = (self.global, Key::Str(a));
        if let Some((slot, attrs)) = self.heap.find(g, k) {
            if attrs & (ACC | W) == W {
                let x = self.heap.obj_mut(g);
                x.slots[slot as usize] = v;
                code.caches[ic as usize].set(Cache {
                    shape: x.shape,
                    epoch: self.lexical.len() as u32,
                    holder: OWN,
                    slot,
                });
                return Ok(());
            }
        } else if code.strict && !self.has(g, k)? {
            let s = self.heap.atoms.str(a).to_rust();
            return self.throw(P::ReferenceError, &format!("{s} is not defined"));
        }
        if !self.set_on(g, k, v, &Value::Obj(g))? {
            return self.refused(g, k, code.strict);
        }
        Ok(())
    }

    /// Make the names a script or `eval` declares.
    fn declare_globals(&mut self, d: &Declared) -> Res<()> {
        let g = self.global;
        let taken = |vm: &mut Vm, a| {
            let s = vm.heap.atoms.str(a).to_rust();
            vm.syntax_error(&format!("Identifier '{s}' has already been declared"))
        };
        for (a, _) in &d.lexical {
            if self.lexical_index.contains_key(a) {
                return taken(self, *a);
            }
            if let Some(p) = self.get_own(g, Key::Str(*a))? {
                if p.attrs & C == 0 {
                    return taken(self, *a);
                }
            }
        }
        for a in d.vars.iter().chain(&d.functions) {
            if self.lexical_index.contains_key(a) {
                return taken(self, *a);
            }
        }
        for a in &d.functions {
            let old = self.get_own(g, Key::Str(*a))?;
            let ok = match &old {
                None => self.is_extensible(g)?,
                Some(p) => p.attrs & C != 0 || (p.attrs & (W | E | ACC) == W | E),
            };
            if !ok {
                let s = self.heap.atoms.str(*a).to_rust();
                return self.type_error(&format!("Identifier '{s}' has already been declared"));
            }
        }
        let attrs = if d.eval { WEC } else { W | E };
        for a in &d.vars {
            let k = Key::Str(*a);
            if !self.has_own(g, k)? {
                if !self.is_extensible(g)? {
                    let s = self.heap.atoms.str(*a).to_rust();
                    return self.type_error(&format!("Cannot define global variable '{s}'"));
                }
                self.def(g, k, Value::Undefined, attrs);
            }
        }
        for a in &d.functions {
            let k = Key::Str(*a);
            match self.get_own(g, k)? {
                Some(p) if p.attrs & C == 0 => {}
                _ => self.def(g, k, Value::Undefined, attrs),
            }
        }
        for a in &d.hoisted {
            let k = Key::Str(*a);
            let free = !self.lexical_index.contains_key(a) && !self.has_own(g, k)?;
            if free && self.is_extensible(g)? {
                self.def(g, k, Value::Undefined, attrs);
            }
        }
        for (a, fixed) in &d.lexical {
            self.lexical_index.insert(*a, self.lexical.len() as u32);
            self.lexical.push((*a, Value::Empty, *fixed));
        }
        Ok(())
    }

    fn with_has(&mut self, o: &Value, k: Key) -> Res<bool> {
        let Value::Obj(o) = o else { return Ok(false) };
        if !self.has(*o, k)? {
            return Ok(false);
        }
        if let Value::Obj(u) = self.get(*o, sym::UNSCOPABLES)? {
            return Ok(!self.get(u, k)?.truthy());
        }
        Ok(true)
    }

    /// `eval(…)`: if that is the usual function, it sees what is around.
    fn eval_call(&mut self, code: &Rc<Code>, at: usize, args: Vec<Value>, k: u32) -> Res<Value> {
        let f = self.stack[at].clone();
        if f.obj() != Some(self.intr.eval) {
            if !self.callable(&f) {
                return self.not_callable(&f);
            }
            let this = self.stack[at + 1].clone();
            return self.call(&f, &this, &args);
        }
        match (&code.constants[k as usize], args.first()) {
            (Constant::Scope(s), Some(Value::Str(text))) => {
                let (s, text) = (s.clone(), text.clone());
                self.direct_eval(&text, &s)
            }
            _ => Ok(args.into_iter().next().unwrap_or_default()),
        }
    }

    fn direct_eval(&mut self, text: &JsStr, s: &EvalScope) -> Res<Value> {
        let source = self.source_within(text.clone());
        let f = self.frames.last().expect("a frame");
        let (env, func, target) = (EnvId(f.env), f.func, f.target);
        let this = self.stack[f.base as usize].clone();
        let mode = crate::resolve::Mode::Eval {
            own_vars: s.strict,
            direct: true,
        };
        let c = self.compile_text(&source, &s.options, mode, s.chain.clone())?;
        self.run_code(c, func, env, &this, target)
    }

    // ---- private names ----

    fn private_error<T>(&mut self, k: &Value, doing: &str) -> Res<T> {
        let name = match k {
            Value::Sym(s) => self.key_text(Key::Sym(*s)),
            _ => String::new(),
        };
        self.type_error(&format!(
            "Cannot {doing} private member {name} from an object whose class did not declare it"
        ))
    }

    fn get_private(&mut self, o: &Value, k: &Value) -> Res<Value> {
        let (Value::Obj(id), Value::Sym(s)) = (o, k) else {
            return self.private_error(k, "read");
        };
        let Some((slot, _)) = self.heap.find(*id, Key::Sym(*s)) else {
            return self.private_error(k, "read");
        };
        match self.heap.obj(*id).slots[slot as usize].clone() {
            Value::Accessor(a) => match a.get {
                Some(f) => self.call(&Value::Obj(f), o, &[]),
                None => {
                    let name = self.key_text(Key::Sym(*s));
                    self.type_error(&format!("'{name}' was defined without a getter"))
                }
            },
            v => Ok(v),
        }
    }

    fn set_private(&mut self, o: &Value, k: &Value, v: Value) -> Res<()> {
        let (Value::Obj(id), Value::Sym(s)) = (o, k) else {
            return self.private_error(k, "write");
        };
        let Some((slot, attrs)) = self.heap.find(*id, Key::Sym(*s)) else {
            return self.private_error(k, "write");
        };
        let name = |vm: &mut Vm| vm.key_text(Key::Sym(*s));
        if let Value::Accessor(a) = self.heap.obj(*id).slots[slot as usize].clone() {
            return match a.set {
                Some(f) => self.call(&Value::Obj(f), o, &[v]).map(|_| ()),
                None => {
                    let name = name(self);
                    self.type_error(&format!("'{name}' was defined without a setter"))
                }
            };
        }
        if attrs & W == 0 {
            let name = name(self);
            return self.type_error(&format!("Private method '{name}' is not writable"));
        }
        self.heap.obj_mut(*id).slots[slot as usize] = v;
        Ok(())
    }

    fn add_private(&mut self, o: ObjId, k: SymId, v: Value, attrs: u8) -> Res<()> {
        if self.heap.find(o, Key::Sym(k)).is_some() {
            return self.type_error("Cannot initialize private field twice on the same object");
        }
        if self.heap.has_flag(o, flag::FIXED) && !self.is_proxy(o) {
            return self.type_error("Cannot define private field, object is not extensible");
        }
        self.heap.add(o, Key::Sym(k), v, attrs);
        Ok(())
    }

    fn add_private_method(&mut self, o: ObjId, k: SymId, f: ObjId, kind: u8) -> Res<()> {
        if kind == 0 {
            return self.add_private(o, k, Value::Obj(f), 0);
        }
        let mut a = Accessor::default();
        if let Some((slot, _)) = self.heap.find(o, Key::Sym(k)) {
            if let Value::Accessor(old) = &self.heap.obj(o).slots[slot as usize] {
                a = **old;
            }
            let half = if kind == 1 { &mut a.get } else { &mut a.set };
            if half.replace(f).is_some() {
                return self
                    .type_error("Cannot initialize private methods twice on the same object");
            }
            self.heap.obj_mut(o).slots[slot as usize] = Value::Accessor(Rc::new(a));
            return Ok(());
        }
        if kind == 1 {
            a.get = Some(f);
        } else {
            a.set = Some(f);
        }
        self.add_private(o, k, Value::Accessor(Rc::new(a)), ACC)
    }

    // ---- functions and classes ----

    pub fn make_closure(&mut self, p: Rc<Proto>, env: EnvId) -> ObjId {
        use crate::ast::FnKind;
        let kind = match (p.is_gen, p.is_async) {
            (true, true) => P::AsyncGeneratorFunction,
            (true, false) => P::GeneratorFunction,
            (false, true) => P::AsyncFunction,
            _ => P::Function,
        };
        let flags = if kind == P::Function && p.kind == FnKind::Normal {
            flag::CONSTRUCTOR
        } else {
            0
        };
        let proto = self.heap.proto(kind);
        let c = Closure {
            proto: p,
            env,
            home: None,
            fields: None,
            made: Made::UNKNOWN,
        };
        self.heap
            .alloc_function(proto, flags, Kind::Function(Box::new(c)))
    }

    /// Name a function after a computed property name.
    fn name_function(&mut self, f: ObjId, k: &Value, prefix: u8) -> Res<()> {
        let mut s = match k {
            Value::Sym(s) => {
                let private = self.heap.symbols[s.0 as usize].1;
                match &self.heap.symbols[s.0 as usize].0 {
                    Some(d) if private => d.clone(),
                    Some(d) => format!("[{d}]").into(),
                    None => JsStr::empty(),
                }
            }
            k => self.to_str(k)?,
        };
        if prefix > 0 {
            let p = if prefix == 1 { "get " } else { "set " };
            s = JsStr::concat(&p.into(), &s);
        }
        // A class with a static `name` keeps that.
        let own = !self.heap.has_flag(f, flag::LAZY)
            && match self.heap.find(f, Key::Str(n::NAME)) {
                Some((slot, _)) => {
                    !matches!(&self.heap.obj(f).slots[slot as usize], Value::Str(s) if s.is_empty())
                }
                None => false,
            };
        if !own {
            self.def(f, n::NAME, s, C);
        }
        Ok(())
    }

    fn define_method(&mut self, o: ObjId, k: Key, f: ObjId, kind: u8) -> Res<()> {
        let e = kind < 4;
        let mut d = crate::object::Desc {
            enumerable: Some(e),
            configurable: Some(true),
            ..Default::default()
        };
        match kind & 3 {
            0 => {
                d.value = Some(Value::Obj(f));
                d.writable = Some(true);
            }
            1 => d.get = Some(Some(f)),
            _ => d.set = Some(Some(f)),
        }
        self.define_or_throw(o, k, d)
    }

    /// A class's constructor and prototype.
    fn make_class(&mut self, p: Rc<Proto>, parent: Option<Value>) -> Res<(ObjId, ObjId)> {
        let (mut up, mut proto_up) = (
            self.heap.proto(P::Function),
            Some(self.heap.proto(P::Object)),
        );
        match &parent {
            None => {}
            Some(Value::Null) => proto_up = None,
            Some(v) => {
                if !self.is_constructor(v) {
                    let s = self.show(v);
                    let m = format!("Class extends value {s} is not a constructor or null");
                    return self.type_error(&m);
                }
                up = v.obj().expect("a constructor");
                proto_up = match self.get(up, n::PROTOTYPE)? {
                    Value::Obj(p) => Some(p),
                    Value::Null => None,
                    p => {
                        let s = self.show(&p);
                        let m = format!(
                            "Class extends value does not have valid prototype property {s}"
                        );
                        return self.type_error(&m);
                    }
                };
            }
        }
        let proto = self.heap.alloc(proto_up, Kind::Ordinary);
        let env = EnvId(self.frames.last().expect("a frame").env);
        let (length, name) = (p.length, p.name);
        let c = Closure {
            proto: p,
            env,
            home: Some(proto),
            fields: None,
            made: Made::UNKNOWN,
        };
        let shape = self.heap.root_shape(Some(up));
        let flags = flag::CONSTRUCTOR | flag::CLASS | flag::CALLABLE;
        let f = self
            .heap
            .alloc_with(shape, flags, Kind::Function(Box::new(c)));
        self.def(f, n::LENGTH, length, C);
        let name = self.heap.atoms.str(name).clone();
        self.def(f, n::NAME, name, C);
        self.def(f, n::PROTOTYPE, proto, 0);
        self.def(proto, n::CONSTRUCTOR, f, WC);
        Ok((f, proto))
    }

    pub(crate) fn make_arguments(&mut self, old: bool) -> ObjId {
        let f = self.frames.last().expect("a frame");
        let have = (f.argc).min(f.code.params) as usize;
        let from = f.base as usize + 1;
        let mut v = self.stack[from..from + have].to_vec();
        v.extend(f.more.iter().flat_map(|m| m.extra.iter().cloned()));
        let (func, env, code) = (f.func, EnvId(f.env), f.code.clone());
        let len = v.len();
        let mapped = old && code.mapped.iter().take(have).any(Option::is_some);
        let kind = if mapped {
            Kind::Mapped(Box::new(Mapped {
                env,
                slots: code.mapped[..have].to_vec(),
            }))
        } else {
            Kind::Arguments
        };
        let o = self.alloc_as(P::Object, kind);
        self.heap.bytes += len * 16;
        let x = self.heap.obj_mut(o);
        x.elems = v;
        if mapped {
            x.flags |= flag::EXOTIC;
        }
        if let Some((shape, last)) = &self.arguments_shapes[old as usize] {
            let last = if old {
                Value::Obj(ObjId(func))
            } else {
                last.clone()
            };
            let values = Value::Obj(self.intr.array_values);
            let x = self.heap.obj_mut(o);
            x.shape = *shape;
            x.slots = vec![Value::Num(len as f64), values, last];
            return o;
        }
        self.def(o, n::LENGTH, len, WC);
        let values = self.intr.array_values;
        self.def(o, sym::ITERATOR, values, WC);
        if old {
            self.def(o, n::CALLEE, ObjId(func), WC);
        } else {
            let t = Some(self.intr.thrower);
            let a = Value::Accessor(Rc::new(Accessor { get: t, set: t }));
            self.def(o, n::CALLEE, a, ACC);
        }
        let x = self.heap.obj(o);
        if x.flags & flag::DICT == 0 && x.slots.len() == 3 {
            let last = if old {
                Value::Undefined
            } else {
                x.slots[2].clone()
            };
            self.arguments_shapes[old as usize] = Some((x.shape, last));
        }
        o
    }

    fn template_object(&mut self, t: &Template) -> ObjId {
        if let Some(i) = t.object.get() {
            return self.templates[i as usize];
        }
        let raw: Vec<Value> = t.raw.iter().map(|s| Value::Str(s.clone())).collect();
        let cooked = t.cooked.iter();
        let cooked = cooked
            .map(|s| s.clone().map_or(Value::Undefined, Value::Str))
            .collect();
        let raw = self.new_array(raw);
        let o = self.new_array(cooked);
        self.def(o, n::RAW, raw, 0);
        let _ = self.set_integrity(raw, true);
        let _ = self.set_integrity(o, true);
        self.templates.push(o);
        t.object.set(Some(self.templates.len() as u32 - 1));
        o
    }

    /// `{...from}`
    pub fn copy_properties(&mut self, to: ObjId, from: &Value, without: &[Key]) -> Res<()> {
        if from.is_nullish() {
            return Ok(());
        }
        let o = self.to_object(from)?;
        if !self.heap.has_flag(o, flag::EXOTIC) {
            // Plain values can be copied without running any code.
            for (i, a) in self.heap.elem_keys(o) {
                if a & E == 0 || without.contains(&Key::Idx(i)) {
                    continue;
                }
                let v = self.get(o, i)?;
                self.create(to, i, v)?;
            }
            for (k, a) in self.heap.names(o).iter() {
                if a & E == 0 || without.contains(k) || self.heap.is_private(*k) {
                    continue;
                }
                // A getter may have removed it meanwhile.
                let Some((slot, _)) = self.heap.find(o, *k) else {
                    continue;
                };
                let v = match self.heap.obj(o).slots[slot as usize].clone() {
                    v @ Value::Accessor(_) => self.read_prop(
                        crate::object::Prop {
                            value: v,
                            attrs: ACC,
                        },
                        from,
                    )?,
                    v => v,
                };
                match self.heap.find(to, *k) {
                    None => self.heap.add(to, *k, v, WEC),
                    Some(_) => self.create(to, *k, v)?,
                }
            }
            return Ok(());
        }
        for k in self.own_keys(o)? {
            if without.contains(&k) {
                continue;
            }
            if self.get_own(o, k)?.is_some_and(|p| p.attrs & E != 0) {
                let v = self.get(o, k)?;
                self.create(to, k, v)?;
            }
        }
        Ok(())
    }

    // ---- iterators ----

    /// Whether going over this array is certain to give its elements.
    pub fn plain_array(&mut self, o: ObjId) -> bool {
        if !self.heap.has_flag(o, flag::ARRAY) || self.heap.has_flag(o, flag::EXOTIC) {
            return false;
        }
        let p = self.heap.proto(P::Array);
        if self.heap.proto_of(o) != Some(p) {
            return false;
        }
        let k = Key::Sym(sym::ITERATOR);
        if !self.heap.obj(o).slots.is_empty() && self.heap.find(o, k).is_some() {
            return false;
        }
        let is = |vm: &mut Vm, o: ObjId, k: Key, f: ObjId| match vm.heap.find(o, k) {
            Some((slot, _)) => vm.heap.obj(o).slots[slot as usize].obj() == Some(f),
            None => false,
        };
        let i = self.heap.proto(P::ArrayIterator);
        let (values, next) = (self.intr.array_values, self.intr.array_iter_next);
        is(self, p, k, values) && is(self, i, Key::Str(n::NEXT), next)
    }

    /// The iterator of a value and its `next`; a plain array is its own,
    /// with a place in it instead.
    pub fn iterator_of(&mut self, v: &Value) -> Res<(Value, Value)> {
        if let Value::Obj(o) = v {
            if self.plain_array(*o) {
                return Ok((v.clone(), Value::Num(0.0)));
            }
        }
        let f = if v.is_nullish() {
            None
        } else {
            let f = self.get_v(v, sym::ITERATOR)?;
            self.callable(&f).then_some(f)
        };
        let Some(f) = f else {
            let s = self.show(v);
            return self.type_error(&format!("{s} is not iterable"));
        };
        self.iterator_from(v, &f)
    }

    pub fn iterator_from(&mut self, v: &Value, f: &Value) -> Res<(Value, Value)> {
        let i = self.call(f, v, &[])?;
        let Value::Obj(o) = i else {
            return self.type_error("Result of the Symbol.iterator method is not an object");
        };
        let next = self.next_fn(o)?;
        self.keep(&next);
        Ok((i, next))
    }

    /// An iterator's `next`. A number would mean a plain array to us.
    fn next_fn(&mut self, o: ObjId) -> Res<Value> {
        Ok(match self.get(o, n::NEXT)? {
            Value::Num(_) => Value::Bool(false),
            f => f,
        })
    }

    /// The next value, for either kind of iterator [`Vm::iterator_of`] gives.
    pub fn next_of(&mut self, a: &Value, b: &mut Value) -> Res<Option<Value>> {
        if let (Value::Obj(o), Value::Num(i)) = (a, &*b) {
            let i = *i as u32;
            if i >= self.heap.array_len(*o) {
                return Ok(None);
            }
            *b = Value::Num(i as f64 + 1.0);
            return self.get(*o, i).map(Some);
        }
        self.iterator_step(a, b)
    }

    pub fn iterator_step(&mut self, i: &Value, next: &Value) -> Res<Option<Value>> {
        if let (Value::Obj(o), Value::Obj(f)) = (i, next) {
            // Built-in iterators need no object for each answer.
            if let Some(r) = self.quick_step(*o, *f) {
                return r;
            }
        }
        let r = self.call(next, i, &[])?;
        let Value::Obj(o) = r else {
            let s = self.show(&r);
            return self.type_error(&format!("Iterator result {s} is not an object"));
        };
        if self.get(o, n::DONE)?.truthy() {
            return Ok(None);
        }
        let v = self.get(o, n::VALUE)?;
        self.keep(&v);
        Ok(Some(v))
    }

    pub fn close_iterator(&mut self, i: &Value, quiet: bool) -> Res<()> {
        if quiet {
            return match self.close_loud(i, false) {
                Err(Halt::Stop) => Err(Halt::Stop),
                _ => Ok(()),
            };
        }
        self.close_loud(i, true)
    }

    fn close_loud(&mut self, i: &Value, check: bool) -> Res<()> {
        let Some(f) = self.method(i, n::RETURN)? else {
            return Ok(());
        };
        let r = self.call(&f, i, &[])?;
        if check && r.obj().is_none() {
            let s = self.show(&r);
            return self.type_error(&format!("{s} is not an object"));
        }
        Ok(())
    }

    /// Run `f` on everything `v` goes over; an error in it closes the
    /// iterator.
    pub fn iterate(&mut self, v: &Value, mut f: impl FnMut(&mut Vm, Value) -> Res<()>) -> Res<()> {
        let (a, mut b) = self.iterator_of(v)?;
        self.keep(&a);
        self.iterate_record(&a, &mut b, &mut f)
    }

    pub fn iterate_record(
        &mut self,
        a: &Value,
        b: &mut Value,
        f: &mut dyn FnMut(&mut Vm, Value) -> Res<()>,
    ) -> Res<()> {
        while let Some(v) = self.next_of(a, b)? {
            self.tick(1)?;
            if let Err(h) = f(self, v) {
                if !matches!(b, Value::Num(_)) && !matches!(h, Halt::Stop) {
                    self.close_iterator(a, true)?;
                }
                return Err(h);
            }
        }
        Ok(())
    }

    /// Everything `v` goes over, as a list.
    pub fn list_from(&mut self, v: &Value) -> Res<Vec<Value>> {
        let mut out = Vec::new();
        self.iterate(v, |vm, v| {
            vm.keep(&v);
            out.push(v);
            Ok(())
        })?;
        Ok(out)
    }

    fn push_all(&mut self, to: ObjId, v: &Value) -> Res<()> {
        let (a, mut b) = self.iterator_of(v)?;
        if let (Value::Obj(o), Value::Num(_)) = (&a, &b) {
            let x = self.heap.obj(*o);
            if x.flags & flag::SPARSE == 0 && !x.elems.iter().any(Value::is_empty) {
                let all = x.elems.clone();
                self.heap.bytes += all.len() * 16;
                self.heap.obj_mut(to).elems.extend(all);
                return Ok(());
            }
        }
        while let Some(v) = self.next_of(&a, &mut b)? {
            self.heap.obj_mut(to).elems.push(v);
            self.heap.bytes += 16;
            self.tick(1)?;
        }
        Ok(())
    }

    fn async_iterator_of(&mut self, v: &Value) -> Res<(Value, Value)> {
        let f = if v.is_nullish() {
            None
        } else {
            self.method(v, sym::ASYNC_ITERATOR)?
        };
        if let Some(f) = f {
            let i = self.call(&f, v, &[])?;
            let Value::Obj(o) = i else {
                return self
                    .type_error("Result of the Symbol.asyncIterator method is not an object");
            };
            return Ok((i, self.next_fn(o)?));
        }
        let f = if v.is_nullish() {
            None
        } else {
            self.method(v, sym::ITERATOR)?
        };
        let Some(f) = f else {
            let s = self.show(v);
            return self.type_error(&format!("{s} is not async iterable"));
        };
        let (a, b) = self.iterator_from(v, &f)?;
        let kind = Kind::AsyncFromSync(Box::new((a, b)));
        let o = self.alloc_as(P::AsyncFromSyncIterator, kind);
        Ok((Value::Obj(o), self.get(o, n::NEXT)?))
    }

    fn async_close(&mut self, i: &Value) -> Res<Value> {
        match self.method(i, n::RETURN)? {
            Some(f) => self.call(&f, i, &[]),
            None => Ok(Value::Undefined),
        }
    }

    // ---- for-in ----

    fn for_in(&mut self, v: &Value) -> Res<Value> {
        if v.is_nullish() {
            return Ok(Value::Undefined);
        }
        let o = self.to_object(v)?;
        let keys = self.own_keys(o)?;
        // With nothing listed further up, an object's own names are all.
        let mut plain = !self.heap.has_flag(o, flag::EXOTIC);
        let mut at = self.heap.proto_of(o);
        while let (Some(p), true) = (at, plain) {
            plain = !self.heap.has_flag(p, flag::EXOTIC)
                && self.heap.elem_keys(p).is_empty()
                && self.heap.names(p).iter().all(|(_, a)| a & E == 0);
            at = self.heap.proto_of(p);
        }
        let shape = self.heap.obj(o).shape;
        let i = ForIn {
            object: Some(o),
            keys,
            next: 0,
            seen: Default::default(),
            plain: plain.then_some(shape),
        };
        Ok(Value::Obj(self.heap.alloc(None, Kind::ForIn(Box::new(i)))))
    }

    fn for_in_next(&mut self, it: ObjId) -> Res<Option<Value>> {
        loop {
            let Kind::ForIn(i) = &mut self.heap.obj_mut(it).kind else {
                return Ok(None);
            };
            let Some(o) = i.object else { return Ok(None) };
            let plain = i.plain;
            if let Some(k) = i.keys.get(i.next).copied() {
                i.next += 1;
                if matches!(k, Key::Sym(_)) {
                    continue;
                }
                if plain.is_none() && !i.seen.insert(k) {
                    continue;
                }
                let same = plain == Some(self.heap.obj(o).shape);
                let shown = match k {
                    Key::Str(_) if same => self.heap.find(o, k).is_some_and(|(_, a)| a & E != 0),
                    _ => self.get_own(o, k)?.is_some_and(|p| p.attrs & E != 0),
                };
                if shown {
                    return Ok(Some(self.key_value(k)));
                }
                continue;
            }
            if plain.is_some() {
                return Ok(None);
            }
            let up = self.get_proto(o)?;
            let keys = match up {
                Some(p) => self.own_keys(p)?,
                None => Vec::new(),
            };
            if let Kind::ForIn(i) = &mut self.heap.obj_mut(it).kind {
                (i.object, i.keys, i.next) = (up, keys, 0);
            }
            self.tick(1)?;
        }
    }

    // ---- generators and async functions ----

    pub fn coroutine(&mut self, o: ObjId) -> Option<&mut Coroutine> {
        match &mut self.heap.obj_mut(o).kind {
            Kind::Generator(c) => Some(c),
            Kind::AsyncGenerator(g) => Some(&mut g.co),
            _ => None,
        }
    }

    /// Take the running function off the stack, to go on later.
    fn park(&mut self) -> ObjId {
        let mut f = self.frames.pop().expect("a frame");
        f.back = 0;
        let size = f.code.registers as usize;
        let mut registers = Vec::with_capacity(size);
        let base = f.base as usize;
        for v in &mut self.stack[base..base + size] {
            registers.push(std::mem::take(v));
        }
        self.heap.bytes += size * 16;
        let co = match f.co() {
            Some(c) => c,
            None => {
                let c = Coroutine {
                    promise: f.promise(),
                    ..Default::default()
                };
                let c = self.heap.alloc(None, Kind::Generator(Box::new(c)));
                f.more().co = Some(c);
                c
            }
        };
        if let Some(c) = self.coroutine(co) {
            c.frame = Some(Box::new(f));
            c.registers = registers;
            c.running = false;
        }
        co
    }

    /// A generator's parameters are done: make the generator object.
    fn start(&mut self) -> Res<(Frame, Value)> {
        let f = self.frames.last().expect("a frame");
        let (func, flags, ret, back) = (f.func, f.flags, f.ret, f.back);
        let (proto, is_async) = if func == u32::MAX {
            (None, false)
        } else {
            let is_async = matches!(&self.heap.obj(ObjId(func)).kind,
                Kind::Function(c) if c.proto.is_async);
            let usual = if is_async {
                P::AsyncGenerator
            } else {
                P::Generator
            };
            (Some(self.proto_from(ObjId(func), usual)?), is_async)
        };
        let co = Coroutine {
            fresh: true,
            ..Default::default()
        };
        let kind = if is_async {
            Kind::AsyncGenerator(Box::new(AsyncGenerator {
                co,
                ..Default::default()
            }))
        } else {
            Kind::Generator(Box::new(co))
        };
        let o = self.heap.alloc(proto, kind);
        self.frames.last_mut().expect("a frame").more().co = Some(o);
        self.park();
        self.signal = Signal::Done;
        let f = Frame {
            flags,
            ret,
            back,
            ..Default::default()
        };
        Ok((f, Value::Obj(o)))
    }

    /// Go on with a function that stopped: with a value (`how` 0), an error
    /// (1), or by returning (2). `self.signal` says why it stopped again.
    pub fn resume(&mut self, co: ObjId, how: u8, v: Value) -> Res<Value> {
        if self.frames.len() >= self.limits.frames || crate::stack::low() {
            return self.range_error("Maximum call stack size exceeded");
        }
        let now = self.realm;
        let Some(c) = self.coroutine(co) else {
            return Ok(Value::Undefined);
        };
        let realm = c.frame.as_ref().map_or(now, |f| f.code.realm);
        if realm != now && self.has_realm(realm) {
            return self.in_realm(realm, |vm| vm.resume(co, how, v));
        }
        let Some(c) = self.coroutine(co) else {
            return Ok(Value::Undefined);
        };
        let Some(mut f) = c.frame.take() else {
            return Ok(Value::Undefined);
        };
        let registers = std::mem::take(&mut c.registers);
        c.running = true;
        let fresh = std::mem::replace(&mut c.fresh, false);
        let at = self.sp + 1;
        self.reserve(at + WINDOW)?;
        for (i, r) in registers.into_iter().enumerate() {
            self.stack[at + i] = r;
        }
        f.base = at as u32;
        f.flags |= ENTRY;
        f.more().co = Some(co);
        let mut error = None;
        if !fresh {
            match f.code.ops[f.pc as usize - 1] {
                Op::Yield { d, .. } | Op::Await { d, .. } => {
                    match how {
                        1 => error = Some(Halt::Throw(v.clone())),
                        2 => f.flags |= RETURNED,
                        _ => f.flags &= !RETURNED,
                    }
                    self.stack[at + d as usize] = v;
                }
                Op::YieldStar { d, it, .. } => {
                    self.stack[at + d as usize] = v;
                    self.stack[at + it as usize + 2] = Value::Num(how as f64);
                }
                _ => {}
            }
        }
        self.frames.push(*f);
        let old = self.sp;
        let r = self.run_with(error);
        self.sp = old;
        if let Some(c) = self.coroutine(co) {
            c.running = false;
        }
        r
    }

    fn is_async_frame(&self) -> bool {
        let f = self.frames.last().expect("a frame");
        match f.co() {
            Some(c) => matches!(self.heap.obj(c).kind, Kind::AsyncGenerator(_)),
            None => false,
        }
    }

    /// One step of `yield*`. Returns the inner iterator's answer and how it
    /// was asked.
    fn delegate(&mut self, i: &Value, next: &Value, v: Value, how: u8) -> Res<(Value, u8)> {
        let i = &self.unplain(i, next)?;
        match how {
            0 => Ok((
                match next {
                    // A plain array: its iterator exists from now on.
                    Value::Num(_) => {
                        let f = self.get_v(i, n::NEXT)?;
                        self.call(&f, i, &[v])?
                    }
                    f => self.call(f, i, &[v])?,
                },
                0,
            )),
            1 => match self.method(i, n::THROW)? {
                Some(f) => Ok((self.call(&f, i, &[v])?, 1)),
                None => {
                    if self.is_async_frame() {
                        let r = self.async_close(i)?;
                        let _ = r;
                    } else {
                        self.close_iterator(i, false)?;
                    }
                    self.type_error("The iterator does not provide a 'throw' method")
                }
            },
            _ => match self.method(i, n::RETURN)? {
                Some(f) => Ok((self.call(&f, i, &[v])?, 2)),
                None => Ok((v, 3)),
            },
        }
    }

    /// `yield*` needs a real iterator, also for plain arrays.
    fn unplain(&mut self, i: &Value, next: &Value) -> Res<Value> {
        if !matches!(next, Value::Num(_)) {
            return Ok(i.clone());
        }
        let f = self.frames.last().expect("a frame");
        // The registers were filled by `Iter`: put the iterator there.
        let Op::Delegate { it, .. } = f.code.ops[self.pc] else {
            return Ok(i.clone());
        };
        let at = f.base as usize + it as usize;
        let f = Value::Obj(self.intr.array_values);
        let r = self.call(&f, i, &[])?;
        let next = self.get_v(&r, n::NEXT)?;
        self.stack[at] = r.clone();
        self.stack[at + 1] = next;
        Ok(r)
    }

    // ---- `using` ----

    fn using(&mut self, list: ObjId, v: &Value, wait: bool) -> Res<()> {
        let mut f = Value::Undefined;
        let mut kind = wait as u8;
        if !v.is_nullish() {
            if v.obj().is_none() {
                let s = self.show(v);
                return self.type_error(&format!("{s} is not an object"));
            }
            let mut found = None;
            if wait {
                found = self.method(v, sym::ASYNC_DISPOSE)?;
            }
            if found.is_none() {
                found = self.method(v, sym::DISPOSE)?;
                if wait && found.is_some() {
                    kind = 2;
                }
            }
            match found {
                Some(x) => f = x,
                None => return self.type_error("The value is not disposable"),
            }
        } else if !wait {
            return Ok(());
        }
        let l = &mut self.heap.obj_mut(list).elems;
        l.extend([v.clone(), f, Value::Num(kind as f64)]);
        Ok(())
    }

    /// Dispose of the last thing in the list. A promise to wait for, or
    /// undefined; nothing if the list is empty.
    fn dispose_last(&mut self, list: ObjId) -> Res<Option<Value>> {
        let l = &mut self.heap.obj_mut(list).elems;
        let Some(kind) = l.pop() else { return Ok(None) };
        let (f, v) = (l.pop().unwrap_or_default(), l.pop().unwrap_or_default());
        if f.is_undefined() {
            return Ok(Some(Value::Obj(self.settled(Value::Undefined))));
        }
        let r = self.call(&f, &v, &[])?;
        Ok(Some(match kind.num() {
            Some(0.0) => Value::Undefined,
            Some(1.0) => {
                if r.is_undefined() {
                    Value::Obj(self.settled(Value::Undefined))
                } else {
                    r
                }
            }
            // Its own `dispose` was called instead: nothing to wait for but
            // the usual turn.
            _ => Value::Obj(self.settled(Value::Undefined)),
        }))
    }

    /// Errors are kept in the list's `error` property.
    fn suppress(&mut self, list: ObjId, v: Value) {
        let v = match self.suppressed(list) {
            None => v,
            Some(earlier) => self.suppressed_error(v, earlier),
        };
        self.def(list, n::STAR, v, WEC);
    }

    fn suppressed(&mut self, list: ObjId) -> Option<Value> {
        let (slot, _) = self.heap.find(list, Key::Str(n::STAR))?;
        Some(self.heap.obj(list).slots[slot as usize].clone())
    }

    pub fn suppressed_error(&mut self, error: Value, earlier: Value) -> Value {
        let e = self.make_error(
            P::SuppressedError,
            "An error was suppressed during disposal",
        );
        if let Value::Obj(o) = e {
            let k = self.atom("error");
            self.def(o, k, error, WC);
            let k = self.atom("suppressed");
            self.def(o, k, earlier, WC);
        }
        e
    }
}

fn name_of(code: &Code, k: u32) -> crate::string::Atom {
    match &code.constants[k as usize] {
        Constant::Name(a) => *a,
        _ => n::EMPTY,
    }
}

/// Which instructions run how often, one by one and in pairs.
#[cfg(feature = "stats")]
pub mod stats {
    use crate::code::Op;
    use std::cell::RefCell;
    use std::collections::HashMap;

    #[derive(Default)]
    struct All {
        /// What the interpreter ran, by kind.
        ops: HashMap<std::mem::Discriminant<Op>, (Op, u64)>,
        /// What machine code asked the engine to do: how, in which line.
        asked: HashMap<(&'static str, String, u32), u64>,
    }
    thread_local! {
        static ALL: RefCell<All> = Default::default();
        static ON: bool = std::env::var_os("CJS_STATS").is_some();
    }

    pub fn count(op: &Op) {
        if ON.with(|x| *x) {
            ALL.with_borrow_mut(|a| {
                a.ops
                    .entry(std::mem::discriminant(op))
                    .or_insert((*op, 0))
                    .1 += 1;
            });
        }
    }
    pub fn asked(how: &'static str, code: &crate::code::Code, pc: usize) {
        if ON.with(|x| *x) {
            let source = code.source.as_ref();
            let line = source.map_or(0, |s| s.place(code.place(pc)).0);
            let op = format!("{:?}", code.ops[pc]);
            ALL.with_borrow_mut(|a| *a.asked.entry((how, op, line)).or_default() += 1);
        }
    }

    pub fn show() {
        ALL.with_borrow(|a| {
            let mut ops: Vec<_> = a.ops.values().collect();
            ops.sort_by_key(|x| std::cmp::Reverse(x.1));
            eprintln!("interpreted {}", ops.iter().map(|x| x.1).sum::<u64>());
            for (op, n) in ops.iter().take(20) {
                let name = format!("{op:?}");
                eprintln!("{n:10} {}", name.split(' ').next().unwrap_or(""));
            }
            let mut asked: Vec<_> = a.asked.iter().collect();
            asked.sort_by_key(|x| std::cmp::Reverse(x.1));
            eprintln!("asked {}", asked.iter().map(|x| x.1).sum::<u64>());
            for ((how, op, line), n) in asked.iter().take(40) {
                eprintln!("{n:10} {how} {op} line {line}");
            }
        });
    }
}
