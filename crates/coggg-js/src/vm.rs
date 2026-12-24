//! The engine as a whole: its state, calling functions, errors, limits, and
//! running scripts. The loop that runs instructions is in `run.rs`.

use crate::code::*;
use crate::compiler::{self, Unit};
use crate::heap::*;
use crate::names as n;
use crate::parser::{self, Options};
use crate::resolve::{self, Mode};
use crate::string::{Atom, JsStr, QuickMap};
use crate::value::*;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Instant;

/// Why something didn't come to its end.
#[derive(Clone, Debug)]
pub enum Halt {
    /// The program threw this, and may catch it.
    Throw(Value),
    /// The host's limits are reached; nothing of the program runs on.
    Stop,
}

pub type Res<T> = Result<T, Halt>;

/// What a regular expression found last, from where to where: all of it and
/// its first nine groups, and its last group.
#[derive(Debug)]
pub struct LastMatch {
    pub text: JsStr,
    /// `RegExp.input`: the text too, or what a program set it to.
    pub input: JsStr,
    pub parts: [(usize, usize); 10],
    pub last: (usize, usize),
}

impl Default for LastMatch {
    fn default() -> LastMatch {
        LastMatch {
            text: "".into(),
            input: "".into(),
            parts: [(0, 0); 10],
            last: (0, 0),
        }
    }
}

/// A function under way.
#[derive(Debug, Default)]
#[repr(C)]
pub struct Frame {
    pub code: Rc<Code>,
    /// What most functions don't need.
    pub more: Option<Box<More>>,
    /// Where its caller goes on in machine code; 0 if that is interpreted.
    pub back: usize,
    pub pc: u32,
    /// The place on the stack of register 0, which holds `this`.
    pub base: u32,
    pub env: u32,
    pub func: u32,
    pub target: Option<ObjId>,
    pub argc: u32,
    /// The caller's register for the result.
    pub ret: R,
    pub flags: u8,
}

#[derive(Debug, Default)]
pub struct More {
    /// Arguments beyond the parameters, if the function wants them.
    pub extra: Vec<Value>,
    /// The generator or async function this belongs to.
    pub co: Option<ObjId>,
    /// For async functions: the promise of the result.
    pub promise: Option<ObjId>,
}

/// Functions under way, the innermost last. The places of those that are done
/// stay as they are, for the next ones to use.
#[derive(Debug, Default)]
pub struct Frames {
    all: Vec<Frame>,
    len: usize,
}

impl std::ops::Deref for Frames {
    type Target = [Frame];
    fn deref(&self) -> &[Frame] {
        &self.all[..self.len]
    }
}
impl std::ops::DerefMut for Frames {
    fn deref_mut(&mut self) -> &mut [Frame] {
        &mut self.all[..self.len]
    }
}

impl Frames {
    pub fn push(&mut self, f: Frame) {
        *self.one_more() = f;
    }
    pub fn pop(&mut self) -> Option<Frame> {
        self.len = self.len.checked_sub(1)?;
        Some(std::mem::take(&mut self.all[self.len]))
    }
    pub fn truncate(&mut self, n: usize) {
        while self.len > n {
            self.pop();
        }
    }
    /// The running function. There must be one.
    #[inline(always)]
    pub fn top(&mut self) -> &mut Frame {
        &mut self.all[self.len - 1]
    }
    /// Room for one more function, with whatever was in there.
    #[inline(always)]
    pub fn one_more(&mut self) -> &mut Frame {
        if self.len == self.all.len() {
            self.all.push(Frame::default());
        }
        self.len += 1;
        &mut self.all[self.len - 1]
    }
    /// The running function is done; what it has besides the usual fields
    /// must be gone already.
    #[inline(always)]
    pub fn leave(&mut self) {
        self.len -= 1;
    }
    /// Have room for one more, so that machine code needn't ask for it.
    #[cfg(feature = "jit")]
    pub(crate) fn room(&mut self, nothing: &Rc<Code>, most: usize) {
        if self.all.len() <= self.len && self.len < most {
            for _ in 0..32 {
                self.all.push(Frame::blank(nothing));
            }
        }
    }
    /// The places of all functions, and how many there are.
    #[cfg(feature = "jit")]
    pub(crate) fn raw(&mut self) -> (*mut Frame, usize) {
        (self.all.as_mut_ptr(), self.all.len())
    }
    #[cfg(feature = "jit")]
    pub(crate) const LEN_AT: usize = std::mem::offset_of!(Frames, len);
    /// Forget functions that are done.
    pub fn tidy(&mut self) {
        self.all.truncate(self.len);
    }
}

/// Called from Rust: running stops when it returns.
pub const ENTRY: u8 = 1;
/// Called with `new`.
pub const CONSTRUCT: u8 = 2;
/// An async function (not a generator).
pub const ASYNC: u8 = 4;
/// It has waited before, so its caller has the promise already.
pub const WAITED: u8 = 8;
/// A generator was told to return.
pub const RETURNED: u8 = 16;
/// Look what kind of object it makes.
pub const LEARN: u8 = 32;

impl Frame {
    #[cfg(feature = "jit")]
    fn blank(code: &Rc<Code>) -> Frame {
        Frame {
            code: code.clone(),
            more: None,
            back: 0,
            pc: 0,
            base: 0,
            env: 0,
            func: 0,
            target: None,
            argc: 0,
            ret: 0,
            flags: 0,
        }
    }
    pub fn trace(&self, m: &mut Marker) {
        m.envs.push(EnvId(self.env));
        if self.func != u32::MAX {
            m.objs.push(ObjId(self.func));
        }
        m.objs.extend(self.target);
        m.realm(self.code.realm);
        self.code.jit.trace(m);
        if let Some(x) = &self.more {
            m.objs.extend(x.co);
            m.objs.extend(x.promise);
            m.values(&x.extra);
        }
    }
    pub fn more(&mut self) -> &mut More {
        self.more.get_or_insert_default()
    }
    pub fn co(&self) -> Option<ObjId> {
        self.more.as_ref().and_then(|m| m.co)
    }
    pub fn promise(&self) -> Option<ObjId> {
        self.more.as_ref().and_then(|m| m.promise)
    }
}

/// Why running stopped, besides an error.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Signal {
    Done,
    Yield,
    Await,
}

/// Work to do once the running program is finished.
#[derive(Debug)]
pub enum Job {
    React(Reaction, State, Value),
    /// A promise resolved with something that has a `then`.
    Thenable(ObjId, Value, Value),
    Call(Value, Vec<Value>),
}

macro_rules! intrinsics {
    ($($id:ident)*) => {
        /// Built-in functions the engine itself has to know.
        #[derive(Clone, Copy, Debug)]
        pub struct Intrinsics { $(pub $id: ObjId),* }
        impl Intrinsics {
            pub(crate) fn none() -> Self {
                Intrinsics { $($id: ObjId(0)),* }
            }
            pub(crate) fn all(&self) -> [ObjId; [$(stringify!($id)),*].len()] {
                [$(self.$id),*]
            }
        }
    };
}
intrinsics! {
    array_values array_iter_next map_iter_next set_iter_next string_iter_next generator_next
    has_instance promise promise_then eval thrower regexp_exec regexp array iterator
    map_set set_add typed_length
}

/// Limits a host can set. Past them a program is stopped for good, except
/// for recursion, which is an error it can catch.
#[derive(Clone)]
pub struct Limits {
    pub until: Option<Instant>,
    /// Set by another thread when the program is no longer wanted.
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// How much longer than that WebAssembly may go on: a whole program in
    /// another language can need a while to begin.
    pub wasm: std::time::Duration,
    /// Most memory for objects, in bytes, roughly.
    pub heap: usize,
    /// Memory the whole program uses, if the host counts it, and the most
    /// that is allowed.
    pub memory: Option<(fn() -> usize, usize)>,
    /// Most functions calling one another.
    pub frames: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            until: None,
            cancel: None,
            wasm: Default::default(),
            heap: 3 << 30,
            memory: None,
            frames: 10_000,
        }
    }
}

/// What the host does for scripts.
pub trait Host {
    /// The module `specifier` means in `referrer`.
    fn load_module(
        &mut self,
        vm: &mut Vm,
        referrer: &str,
        specifier: &str,
        kind: &str,
    ) -> ModuleAnswer;
    /// A module was read from the address by other means.
    fn module_known(&mut self, _url: &str, _id: u32) {}
    /// What an address means in a file at `from`.
    fn resolve(&mut self, from: &str, address: &str) -> String {
        join_path(from, address)
    }
    /// Minutes local time is ahead of UTC at a time in milliseconds, which
    /// is itself local if `local`.
    fn offset_minutes(&mut self, ms: f64, local: bool) -> f64 {
        crate::date::system_offset(ms, local)
    }
    /// Text of `console.log` and the like.
    fn print(&mut self, level: &str, text: &str) {
        if level == "error" || level == "warn" {
            eprintln!("{text}");
        } else {
            println!("{text}");
        }
    }
    fn now(&mut self) -> f64 {
        use std::time::{SystemTime, UNIX_EPOCH};
        let t = SystemTime::now().duration_since(UNIX_EPOCH);
        t.map_or(0.0, |t| (t.as_micros() as f64 / 1000.0).floor())
    }
}

pub enum ModuleAnswer {
    Ready(u32),
    /// It is on its way: `Vm::retry_imports` asks again.
    Later,
    Failed(String),
    /// It is there, but not right: this is its error.
    Threw(Value),
}

/// Sources whose address begins like this don't show in errors' stacks.
pub const HIDDEN: &str = "internal:";

struct NoHost;
impl Host for NoHost {
    fn load_module(&mut self, _: &mut Vm, _: &str, s: &str, _: &str) -> ModuleAnswer {
        ModuleAnswer::Failed(format!("Cannot find module '{s}'"))
    }
}

/// A script that has been read: see [`Vm::read_script`].
pub struct ReadScript {
    program: crate::ast::Program,
    unit: Rc<Unit>,
}

pub struct Vm {
    pub heap: Heap,
    pub stack: Vec<Value>,
    /// The first free place on the stack.
    pub sp: usize,
    pub frames: Frames,
    /// Stands where there is no code.
    pub nothing: Rc<Code>,
    /// The instruction being run, for error places.
    pub pc: usize,
    pub global: ObjId,
    /// Global `let`, `const` and `class`: the value and whether it is fixed.
    pub lexical: Vec<(Atom, Value, bool)>,
    pub lexical_index: QuickMap<Atom, u32>,
    pub intr: Intrinsics,
    pub jobs: VecDeque<Job>,
    pub limits: Limits,
    /// Set once a limit was reached.
    pub stopped: Option<&'static str>,
    pub(crate) fuel: u32,
    /// The text searched last and what was found in it: `RegExp.$1`.
    pub last_match: LastMatch,
    /// Values the engine's own code is working with, and where those of the
    /// running loop begin.
    pub temps: Vec<Value>,
    pub temps_from: usize,
    pub in_native: bool,
    pub signal: Signal,
    /// How a generator goes on, for the instruction it stopped at.
    pub resumed: u8,
    pub modules: Vec<crate::modules::Module>,
    pub waiting_imports: Vec<crate::modules::Waiting>,
    /// `Symbol.for`
    pub symbol_registry: QuickMap<JsStr, SymId>,
    pub templates: Vec<ObjId>,
    /// The shape of an `arguments` object, and its last property if that is
    /// always the same: for strict functions and for old ones.
    pub arguments_shapes: [Option<(u32, Value)>; 2],
    /// Values the host keeps.
    kept: Vec<Option<Value>>,
    /// Rejected promises nobody has looked after.
    pub unhandled: Vec<ObjId>,
    pub chars: [Option<JsStr>; 256],
    pub host: Option<Box<dyn Host>>,
    pub random: u64,
    regexes: QuickMap<(JsStr, JsStr), Rc<crate::regexp::Program>>,
    pub collections: u32,
    /// The constructors of typed arrays, by kind of element.
    pub typed_classes: Vec<ObjId>,
    /// When regular expressions were last seen to have their usual methods.
    pub regexp_epoch: u32,
    /// Arrays that `join` is at work on.
    pub joining: Vec<ObjId>,
    /// Built-in functions that are written in JavaScript.
    pub internal: QuickMap<&'static str, Value>,
    pub wasm: crate::wasm::Store,
    /// Machine code for what runs often.
    pub jit: crate::jit::Jit,
    /// Only for the command line; browsers have their own.
    pub timers: crate::cli::Timers,
    /// The realm that runs, and what the others have: see [`crate::realm`].
    pub realm: u32,
    pub(crate) realm_let_go: bool,
    /// How deep the last call into another realm was, and where from.
    pub(crate) abroad: (usize, u32),
    pub(crate) worlds: crate::realm::Worlds,
}

/// A value the host holds on to; give it back with [`Vm::release`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Handle(u32);

const FUEL: u32 = 4000;
const STACK_LIMIT: usize = 8_000_000;
/// A function sees this many places on the stack from its first register on.
pub const WINDOW: usize = 256;

impl Default for Vm {
    fn default() -> Self {
        Self::new()
    }
}

impl Vm {
    pub fn new() -> Vm {
        Vm::with_atoms(crate::string::Atoms::new())
    }

    /// One that can run what another has read (see [`Vm::read_script`]):
    /// `atoms` are the names the other knew after that.
    pub fn with_atoms(atoms: crate::string::Atoms) -> Vm {
        let nobody = ObjId(0);
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |t| t.as_nanos() as u64);
        let mut vm = Vm {
            heap: Heap::with_atoms(atoms),
            stack: vec![Value::Undefined; 4096],
            sp: 0,
            frames: Frames::default(),
            nothing: Rc::default(),
            pc: 0,
            global: nobody,
            lexical: Vec::new(),
            lexical_index: Default::default(),
            intr: Intrinsics::none(),
            jobs: VecDeque::new(),
            limits: Limits::default(),
            stopped: None,
            fuel: FUEL,
            last_match: LastMatch::default(),
            temps: Vec::new(),
            temps_from: 0,
            in_native: false,
            signal: Signal::Done,
            resumed: 0,
            modules: Vec::new(),
            waiting_imports: Vec::new(),
            symbol_registry: Default::default(),
            templates: Vec::new(),
            arguments_shapes: [None, None],
            kept: Vec::new(),
            unhandled: Vec::new(),
            chars: [const { None }; 256],
            host: Some(Box::new(NoHost)),
            random: seed | 1,
            regexes: Default::default(),
            collections: 0,
            typed_classes: Vec::new(),
            regexp_epoch: 0,
            joining: Vec::new(),
            internal: Default::default(),
            wasm: Default::default(),
            jit: Default::default(),
            timers: Default::default(),
            realm: 0,
            realm_let_go: false,
            abroad: (0, 0),
            worlds: Default::default(),
        };
        crate::builtins::setup(&mut vm);
        vm.note_known();
        vm
    }

    pub fn set_host(&mut self, h: Box<dyn Host>) {
        self.host = Some(h);
    }

    /// Ask the host something. It may use the engine meanwhile.
    pub fn with_host<T>(&mut self, f: impl FnOnce(&mut dyn Host, &mut Vm) -> T) -> T {
        let mut h = self.host.take().unwrap_or_else(|| Box::new(NoHost));
        let r = f(&mut *h, self);
        self.host = Some(h);
        r
    }

    // ---- making things ----

    /// A new object. It is safe from the collector until the running
    /// built-in function is done, or until the next look between
    /// instructions if there is none.
    pub fn alloc(&mut self, proto: Option<ObjId>, kind: Kind) -> ObjId {
        let o = self.heap.alloc(proto, kind);
        self.guard(o);
        o
    }

    #[inline]
    pub fn guard(&mut self, o: ObjId) {
        self.temps.push(Value::Obj(o));
    }

    /// Keep a value safe until the running built-in function is done.
    #[inline]
    pub fn keep(&mut self, v: &Value) {
        if let Value::Obj(_) = v {
            self.temps.push(v.clone());
        }
    }

    pub fn alloc_as(&mut self, p: P, kind: Kind) -> ObjId {
        let proto = self.heap.proto(p);
        self.alloc(Some(proto), kind)
    }

    pub fn new_object(&mut self) -> ObjId {
        self.alloc_as(P::Object, Kind::Ordinary)
    }

    pub fn new_array(&mut self, v: Vec<Value>) -> ObjId {
        let o = self.heap.alloc_array(v);
        self.guard(o);
        o
    }

    /// A function written in Rust. `data` is what it can look up again with
    /// [`Vm::data`].
    pub fn native(&mut self, name: Atom, length: u32, f: NativeFn, data: Vec<Value>) -> ObjId {
        let kind = Kind::Native(Box::new(Native {
            f,
            name,
            length,
            data,
            realm: self.realm,
        }));
        let proto = self.heap.proto(P::Function);
        let o = self.heap.alloc_function(proto, 0, kind);
        self.guard(o);
        o
    }

    pub fn data(&self, a: Args, i: usize) -> Value {
        match &self.heap.obj(self.callee(a)).kind {
            Kind::Native(f) => f.data.get(i).cloned().unwrap_or_default(),
            _ => Value::Undefined,
        }
    }

    pub fn set_data(&mut self, a: Args, i: usize, v: Value) {
        let f = self.callee(a);
        if let Kind::Native(f) = &mut self.heap.obj_mut(f).kind {
            if let Some(d) = f.data.get_mut(i) {
                *d = v;
            }
        }
    }

    pub fn callee(&self, a: Args) -> ObjId {
        self.stack[a.at - 1].obj().unwrap_or(self.global)
    }

    pub fn arg(&self, a: Args, i: usize) -> Value {
        if i < a.n {
            self.stack[a.at + 1 + i].clone()
        } else {
            Value::Undefined
        }
    }

    pub fn args_from(&self, a: Args, i: usize) -> Vec<Value> {
        if i >= a.n {
            return Vec::new();
        }
        self.stack[a.at + 1 + i..a.at + 1 + a.n].to_vec()
    }

    pub fn this(&self, a: Args) -> Value {
        self.stack[a.at].clone()
    }

    // ---- errors ----

    pub fn make_error(&mut self, kind: P, message: &str) -> Value {
        let o = self.alloc_as(kind, Kind::Error);
        self.def(o, n::MESSAGE, message, WC);
        self.add_stack(o);
        Value::Obj(o)
    }

    pub fn throw<T>(&mut self, kind: P, message: &str) -> Res<T> {
        Err(Halt::Throw(self.make_error(kind, message)))
    }
    pub fn type_error<T>(&mut self, m: &str) -> Res<T> {
        self.throw(P::TypeError, m)
    }
    pub fn range_error<T>(&mut self, m: &str) -> Res<T> {
        self.throw(P::RangeError, m)
    }
    pub fn syntax_error<T>(&mut self, m: &str) -> Res<T> {
        self.throw(P::SyntaxError, m)
    }

    /// Text a program made itself: it stands for that program when it asks
    /// for modules.
    pub fn source_within(&mut self, text: JsStr) -> Rc<Source> {
        let s = Source::new(text, JsStr::empty());
        let from = self
            .frames
            .iter()
            .rev()
            .find_map(|f| f.code.source.as_ref());
        if let Some(f) = from {
            s.module.set(f.module.get());
            let _ = s.from.set(f.from.get().unwrap_or(&f.url).clone());
        }
        s
    }

    /// Where the program is: one line for each function under way.
    pub fn trace(&mut self) -> String {
        let mut out = String::new();
        let top = self.frames.len();
        let mut left = 10;
        for i in (0..top).rev() {
            if left == 0 {
                break;
            }
            let f = &self.frames[i];
            let pc = if i + 1 == top {
                self.pc
            } else {
                f.pc.saturating_sub(1) as usize
            };
            let pos = f.code.place(pc);
            let Some(source) = f.code.source.clone() else {
                continue;
            };
            // What a host is made of is none of a page's business.
            if source.url.to_rust().starts_with(HIDDEN) {
                continue;
            }
            left -= 1;
            let func = f.func;
            let name = if func == u32::MAX {
                String::new()
            } else {
                self.function_name(ObjId(func))
            };
            let (line, col) = source.place(pos);
            let url = source.url.to_rust();
            let url = if url.is_empty() {
                "<anonymous>".into()
            } else {
                url
            };
            if name.is_empty() {
                out.push_str(&format!("\n    at {url}:{line}:{col}"));
            } else {
                out.push_str(&format!("\n    at {name} ({url}:{line}:{col})"));
            }
        }
        out
    }

    /// Give an error its `stack`.
    pub fn add_stack(&mut self, o: ObjId) {
        let head = self.error_text(&Value::Obj(o));
        let text = head + &self.trace();
        self.def(o, n::STACK, text, WC);
    }

    /// `TypeError: message`, without running any code of the program.
    pub fn error_text(&mut self, v: &Value) -> String {
        let Value::Obj(o) = v else {
            return self.show_plain(v);
        };
        if !matches!(self.heap.obj(*o).kind, Kind::Error) && !self.looks_like_error(*o) {
            return self.show(v);
        }
        let mut field = |a: Atom| -> String {
            let mut at = Some(*o);
            while let Some(x) = at {
                if self.is_proxy(x) {
                    break;
                }
                if let Some((slot, attrs)) = self.heap.find(x, Key::Str(a)) {
                    if attrs & ACC == 0 {
                        if let Value::Str(s) = &self.heap.obj(x).slots[slot as usize] {
                            return s.to_rust();
                        }
                    }
                    return String::new();
                }
                at = self.heap.proto_of(x);
            }
            String::new()
        };
        let (name, message) = (field(n::NAME), field(n::MESSAGE));
        match (name.is_empty(), message.is_empty()) {
            (_, true) => name,
            (true, _) => message,
            _ => format!("{name}: {message}"),
        }
    }

    fn looks_like_error(&mut self, o: ObjId) -> bool {
        !self.is_proxy(o) && self.heap.find(o, Key::Str(n::MESSAGE)).is_some()
    }

    fn show_plain(&mut self, v: &Value) -> String {
        match v {
            Value::Str(s) => s.to_rust(),
            _ => self.show(v),
        }
    }

    pub fn throw_syntax<T>(
        &mut self,
        e: &crate::lexer::SyntaxError,
        source: &Rc<Source>,
    ) -> Res<T> {
        let v = self.make_error(P::SyntaxError, &e.message);
        if let Value::Obj(o) = v {
            let (line, col) = source.place(e.pos);
            let url = source.url.to_rust();
            let url = if url.is_empty() {
                "<anonymous>".into()
            } else {
                url
            };
            let text = format!("SyntaxError: {}\n    at ({url}:{line}:{col})", e.message);
            let text = text + &self.trace();
            self.def(o, n::STACK, text, WC);
        }
        Err(Halt::Throw(v))
    }

    // ---- limits and memory ----

    /// Count some work. Built-in functions with loops call this, so that
    /// they can be stopped too.
    #[inline]
    pub fn tick(&mut self, cost: u32) -> Res<()> {
        if self.fuel > cost {
            self.fuel -= cost;
            return Ok(());
        }
        self.fuel = FUEL;
        self.check()
    }

    /// The same between instructions, where memory can be collected too.
    #[inline(always)]
    pub fn step(&mut self) -> Res<()> {
        self.fuel = self.fuel.saturating_sub(1);
        if self.fuel == 0 || self.heap.bytes > self.heap.collect_at {
            return self.step_slow();
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn step_slow(&mut self) -> Res<()> {
        self.fuel = FUEL;
        self.temps.truncate(self.temps_from);
        if self.heap.bytes > self.heap.collect_at {
            self.collect();
            if self.heap.bytes > self.limits.heap {
                return self.stop("too much memory");
            }
        }
        self.check()
    }

    pub fn stop<T>(&mut self, why: &'static str) -> Res<T> {
        self.stopped.get_or_insert(why);
        Err(Halt::Stop)
    }

    fn check(&mut self) -> Res<()> {
        if self.stopped.is_some() {
            return Err(Halt::Stop);
        }
        if self.limits.until.is_some_and(|t| Instant::now() >= t) {
            return self.stop("too much time");
        }
        if let Some(c) = &self.limits.cancel {
            if c.load(std::sync::atomic::Ordering::Relaxed) {
                return self.stop("not wanted any more");
            }
        }
        if let Some((used, most)) = self.limits.memory {
            if used() > most {
                if !self.in_native {
                    self.collect();
                }
                if used() > most {
                    return self.stop("too much memory");
                }
            }
        }
        if self.heap.bytes > self.limits.heap {
            return self.stop("too much memory");
        }
        Ok(())
    }

    /// Ask before making something large.
    pub fn room_for(&mut self, bytes: usize) -> Res<()> {
        let used = match self.limits.memory {
            Some((used, most)) => used().saturating_add(bytes) > most,
            None => self.heap.bytes.saturating_add(bytes) > self.limits.heap,
        };
        if used {
            return self.stop("too much memory");
        }
        self.heap.bytes += bytes;
        Ok(())
    }

    pub fn hold(&mut self, v: Value) -> Handle {
        self.kept.push(Some(v));
        Handle(self.kept.len() as u32 - 1)
    }

    pub fn held(&self, h: Handle) -> Value {
        self.kept[h.0 as usize].clone().unwrap_or_default()
    }

    pub fn release(&mut self, h: Handle) {
        self.kept[h.0 as usize] = None;
    }

    pub fn collect(&mut self) {
        self.collections += 1;
        self.frames.tidy();
        let mut top = self.sp;
        if let Some(f) = self.frames.last() {
            top = top.max(f.base as usize + f.code.registers as usize);
        }
        // Whatever is above is left over from calls that are done.
        for v in &mut self.stack[top..] {
            if !matches!(v, Value::Undefined) {
                *v = Value::Undefined;
            }
        }
        let Vm {
            heap,
            stack,
            temps,
            frames,
            lexical,
            kept,
            intr,
            global,
            templates,
            unhandled,
            jobs,
            modules,
            waiting_imports,
            wasm,
            internal,
            typed_classes,
            jit,
            worlds,
            ..
        } = self;
        let due = heap.collect(&mut |which, m| {
            worlds.trace(which, m);
            if which.is_some() {
                return;
            }
            m.values(&stack[..top]);
            m.values(temps);
            frames.iter().for_each(|f| f.trace(m));
            lexical.iter().for_each(|l| m.value(&l.1));
            kept.iter().flatten().for_each(|v| m.value(v));
            m.objs.push(*global);
            m.objs.extend(intr.all());
            m.objs.extend(templates.iter());
            m.objs.extend(typed_classes.iter());
            m.objs.extend(unhandled.iter());
            jit.trace(m);
            for j in jobs.iter() {
                match j {
                    Job::React(r, _, v) => {
                        m.reaction(r);
                        m.value(v);
                    }
                    Job::Thenable(p, a, b) => {
                        m.objs.push(*p);
                        m.value(a);
                        m.value(b);
                    }
                    Job::Call(f, a) => {
                        m.value(f);
                        m.values(a);
                    }
                }
            }
            modules.iter().for_each(|x| x.trace(m));
            waiting_imports.iter().for_each(|x| x.trace(m));
            wasm.trace(m);
            internal.values().for_each(|v| m.value(v));
        });
        let used = &self.heap.realms;
        self.worlds.forget(&|r| used.get(r as usize) == Some(&true));
        self.unpin();
        for (f, v) in due {
            self.jobs.push_back(Job::Call(Value::Obj(f), vec![v]));
        }
    }

    // ---- calling ----

    /// Call a function from Rust.
    pub fn call(&mut self, f: &Value, this: &Value, args: &[Value]) -> Res<Value> {
        let at = self.place_args(f, this, args)?;
        let r = self.call_placed(at, args.len());
        if let Ok(v) | Err(Halt::Throw(v)) = &r {
            self.keep(v);
        }
        r
    }

    /// Put a function, `this` and arguments on top of the stack. Returns the
    /// place of `this`.
    fn place_args(&mut self, f: &Value, this: &Value, args: &[Value]) -> Res<usize> {
        let at = self.sp + 1;
        self.reserve(at + args.len() + 8)?;
        self.stack[at - 1] = f.clone();
        self.stack[at] = this.clone();
        for (i, a) in args.iter().enumerate() {
            self.stack[at + 1 + i] = a.clone();
        }
        Ok(at)
    }

    pub fn reserve(&mut self, top: usize) -> Res<()> {
        if top > self.stack.len() {
            if top > STACK_LIMIT {
                return self.range_error("Maximum call stack size exceeded");
            }
            let size = (top + 1024)
                .max(self.stack.len() * 2)
                .min(STACK_LIMIT + 1024);
            self.stack.resize(size, Value::Undefined);
        }
        Ok(())
    }

    fn call_placed(&mut self, at: usize, argc: usize) -> Res<Value> {
        let f = self.stack[at - 1].clone();
        let Value::Obj(id) = f else {
            return self.not_callable(&f);
        };
        let old = self.sp;
        self.sp = at + 1 + argc;
        let r = match &self.heap.obj(id).kind {
            Kind::Function(c) if self.is_abroad(c) => {
                let realm = c.proto.realm.get();
                self.in_realm(realm, |vm| vm.call_placed(at, argc))
            }
            Kind::Function(_) => match self.call_quick(id, at, argc) {
                Some(r) => r,
                None => self
                    .enter(id, at, argc, None, 0, ENTRY)
                    .and_then(|_| self.run()),
            },
            Kind::Native(f) => {
                let f = (f.f, f.realm);
                self.call_native(
                    f,
                    Args {
                        at,
                        n: argc,
                        target: None,
                    },
                )
            }
            Kind::Bound(_) | Kind::Proxy(_) if self.heap.has_flag(id, flag::CALLABLE) => {
                self.call_odd(id, at, argc)
            }
            _ => self.not_callable(&f),
        };
        self.sp = old;
        r
    }

    /// Whether a function is of another realm than the one that runs.
    #[inline]
    fn is_abroad(&self, c: &Closure) -> bool {
        let r = c.proto.realm.get();
        r != self.realm && self.has_realm(r)
    }

    /// Call a bound function or a proxy.
    pub fn call_odd(&mut self, id: ObjId, at: usize, argc: usize) -> Res<Value> {
        let args = self.stack[at + 1..at + 1 + argc].to_vec();
        if let Kind::Bound(b) = &self.heap.obj(id).kind {
            let (t, this) = (Value::Obj(b.target), b.this.clone());
            let mut all = b.args.clone();
            all.extend(args);
            return self.call(&t, &this, &all);
        }
        let this = self.stack[at].clone();
        self.proxy_call(id, &this, args, None)
    }

    pub fn not_callable<T>(&mut self, f: &Value) -> Res<T> {
        let s = self.show(f);
        self.type_error(&format!("{s} is not a function"))
    }

    /// Call a built-in function of a realm.
    pub fn call_native(&mut self, (f, realm): (NativeFn, u32), a: Args) -> Res<Value> {
        if crate::stack::low() {
            return self.range_error("Maximum call stack size exceeded");
        }
        if realm != self.realm && self.has_realm(realm) {
            return self.in_realm(realm, |vm| vm.call_native((f, realm), a));
        }
        let was = std::mem::replace(&mut self.in_native, true);
        let mark = self.temps.len();
        let r = f(self, a);
        self.temps.truncate(mark);
        self.in_native = was;
        r
    }

    /// The code of a function, made now if this is its first call.
    pub fn code_of(&mut self, p: &Rc<Proto>) -> Res<Rc<Code>> {
        if let Some(c) = p.code.get() {
            return Ok(c.clone());
        }
        let pending = p.pending.borrow().clone();
        let made = match &pending {
            Some(x) => compiler::compile(x, &mut self.heap.atoms),
            None => Ok(Code::default()),
        };
        match made {
            Ok(mut c) => {
                c.source = Some(p.source.clone());
                c.settle(p.realm.get());
                c.plain = p.is_gen || !p.is_async;
                c.quick = c.plain && !c.extra;
                c.jit.callable(c.quick, c.old_this, c.realm);
                self.heap.bytes += c.ops.len() * 16;
                #[cfg(feature = "stats")]
                if std::env::var("CJS_CODE").is_ok() {
                    let name = self.heap.atoms.str(p.name).to_rust();
                    eprintln!("-- {name} ({} registers)", c.registers);
                    c.ops
                        .iter()
                        .enumerate()
                        .for_each(|(i, o)| eprintln!("{i:4} {o:?}"));
                }
                let c = Rc::new(c);
                let _ = p.code.set(c.clone());
                *p.pending.borrow_mut() = None;
                Ok(c)
            }
            Err(e) => self.throw_syntax(&e, &p.source.clone()),
        }
    }

    /// Begin a call of a function of the program. The arguments are on the
    /// stack after `this`, which is at `at`.
    pub fn enter(
        &mut self,
        id: ObjId,
        at: usize,
        argc: usize,
        target: Option<ObjId>,
        ret: R,
        flags: u8,
    ) -> Res<()> {
        let Kind::Function(c) = &self.heap.obj(id).kind else {
            unreachable!()
        };
        let (proto, env) = (c.proto.clone(), c.env);
        let realm = proto.realm.get();
        if realm != self.realm && self.has_realm(realm) {
            return self.enter_abroad(realm, id, at, argc, target, ret, flags);
        }
        if target.is_none() && self.heap.has_flag(id, flag::CLASS) {
            let name = self.function_name(id);
            return self.type_error(&format!(
                "Class constructor {name} cannot be invoked without 'new'"
            ));
        }
        let code = match proto.code.get() {
            Some(c) => c.clone(),
            None => self.code_of(&proto)?,
        };
        let mut flags = flags;
        let mut promise = None;
        if proto.is_async && !proto.is_gen {
            flags |= ASYNC;
            promise = Some(self.new_promise());
        }
        self.enter_code(code, id.0, env, at, argc, target, ret, flags, promise)
    }

    /// Call a function of another realm, to its end. What called it finds the
    /// result where it would be, and goes on.
    #[allow(clippy::too_many_arguments)]
    fn enter_abroad(
        &mut self,
        realm: u32,
        id: ObjId,
        at: usize,
        argc: usize,
        target: Option<ObjId>,
        ret: R,
        flags: u8,
    ) -> Res<()> {
        debug_assert!(flags & ENTRY == 0);
        let pc = self.pc;
        self.sp = at + 1 + argc;
        let v = self.construct_abroad(realm, |vm| {
            vm.enter(id, at, argc, target, 0, flags & CONSTRUCT | ENTRY)?;
            vm.run()
        })?;
        self.pc = pc;
        let f = self.frames.last().expect("a frame");
        let base = f.base as usize;
        self.sp = base + f.code.registers as usize;
        self.stack[base + ret as usize] = v;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn enter_code(
        &mut self,
        code: Rc<Code>,
        func: u32,
        env: EnvId,
        at: usize,
        argc: usize,
        target: Option<ObjId>,
        ret: R,
        flags: u8,
        promise: Option<ObjId>,
    ) -> Res<()> {
        if self.frames.len() >= self.limits.frames || crate::stack::low() {
            return self.range_error("Maximum call stack size exceeded");
        }
        let params = code.params as usize;
        self.reserve(at + argc.max(WINDOW) + 1)?;
        if code.old_this {
            match &self.stack[at] {
                Value::Obj(_) => {}
                Value::Undefined | Value::Null => self.stack[at] = Value::Obj(self.global),
                v => {
                    let v = v.clone();
                    self.stack[at] = Value::Obj(self.to_object(&v)?);
                }
            }
        }
        let mut extra = Vec::new();
        if argc < params {
            self.stack[at + 1 + argc..at + 1 + params].fill(Value::Undefined);
        } else if code.extra && argc > params {
            extra = self.stack[at + 1 + params..at + 1 + argc].to_vec();
        }
        let more = (promise.is_some() || !extra.is_empty()).then(|| {
            Box::new(More {
                extra,
                co: None,
                promise,
            })
        });
        self.frames.push(Frame {
            code,
            pc: 0,
            base: at as u32,
            env: env.0,
            func,
            target,
            argc: argc as u32,
            ret,
            flags,
            more,
            back: 0,
        });
        Ok(())
    }

    /// `new f(…args)`, with `target` as `new.target`.
    pub fn construct(&mut self, f: ObjId, args: &[Value], target: ObjId) -> Res<Value> {
        let at = self.place_args(&Value::Obj(f), &Value::Undefined, args)?;
        let old = self.sp;
        self.sp = at + 1 + args.len();
        let r = self.construct_placed(f, at, args.len(), target);
        self.sp = old;
        if let Ok(v) | Err(Halt::Throw(v)) = &r {
            self.keep(v);
        }
        r
    }

    pub fn construct_placed(
        &mut self,
        f: ObjId,
        at: usize,
        argc: usize,
        target: ObjId,
    ) -> Res<Value> {
        if !self.heap.has_flag(f, flag::CONSTRUCTOR) {
            let s = self.show(&Value::Obj(f));
            return self.type_error(&format!("{s} is not a constructor"));
        }
        match &self.heap.obj(f).kind {
            Kind::Function(c) if self.is_abroad(c) => {
                let realm = c.proto.realm.get();
                self.construct_abroad(realm, |vm| vm.construct_placed(f, at, argc, target))
            }
            Kind::Function(_) => {
                self.make_this(f, at, target)?;
                self.enter(f, at, argc, Some(target), 0, ENTRY | CONSTRUCT)?;
                self.run()
            }
            Kind::Native(x) => {
                let x = (x.f, x.realm);
                self.call_native(
                    x,
                    Args {
                        at,
                        n: argc,
                        target: Some(target),
                    },
                )
            }
            Kind::Bound(b) => {
                let t = b.target;
                let mut all = b.args.clone();
                all.extend_from_slice(&self.stack[at + 1..at + 1 + argc]);
                let nt = if target == f { t } else { target };
                self.construct(t, &all, nt)
            }
            _ => {
                let args = self.stack[at + 1..at + 1 + argc].to_vec();
                self.proxy_call(f, &Value::Undefined, args, Some(target))
            }
        }
    }

    /// The object `new` begins with, unless `super()` makes it.
    pub fn make_this(&mut self, f: ObjId, at: usize, target: ObjId) -> Res<()> {
        let derived = matches!(&self.heap.obj(f).kind,
            Kind::Function(c) if c.proto.kind == crate::ast::FnKind::DerivedCtor);
        self.stack[at] = if derived {
            Value::Empty
        } else {
            let p = self.proto_from(target, P::Object)?;
            let shape = self.heap.root_shape(Some(p));
            Value::Obj(self.heap.alloc_with(shape, 0, Kind::Ordinary))
        };
        Ok(())
    }

    /// A constructor is done for the first time: remember what its objects
    /// are like, so that others can be made quickly.
    pub fn learn(&mut self, f: ObjId, made: Option<ObjId>) {
        let Some((slot, a)) = self.heap.find(f, Key::Str(n::PROTOTYPE)) else {
            return;
        };
        let x = self.heap.obj(f);
        let (of, proto) = (x.shape, x.slots[slot as usize].obj());
        let (Some(p), 0) = (proto, a & ACC) else {
            return;
        };
        let shape = self.heap.root_shape(Some(p));
        let room = match made {
            Some(o) => self.heap.obj(o).slots.len() as u32,
            None => Made::NOT_MADE,
        };
        // The usual `Symbol.hasInstance` is one that nobody can change.
        let direct = self.heap.proto_of(f) == Some(self.heap.proto(P::Function))
            && !self.heap.has_flag(f, flag::DICT)
            && self.heap.find(f, Key::Sym(sym::HAS_INSTANCE)).is_none();
        if let Kind::Function(c) = &mut self.heap.obj_mut(f).kind {
            c.made = Made {
                of,
                slot,
                proto: p.0,
                shape,
                room,
                direct,
            };
        }
    }

    /// The prototype for what `target` constructs.
    pub fn proto_from(&mut self, target: ObjId, usual: P) -> Res<ObjId> {
        if let Value::Obj(p) = self.get(target, n::PROTOTYPE)? {
            return Ok(p);
        }
        // The usual one belongs to the function's world, which a proxy that
        // was revoked can't tell any more.
        let mut at = target;
        loop {
            at = match &self.heap.obj(at).kind {
                Kind::Bound(b) => b.target,
                Kind::Proxy(p) => match p.both {
                    Some((t, _)) => t,
                    None => return self.type_error("Cannot use a proxy that has been revoked"),
                },
                _ => {
                    let realm = self.realm_of(at);
                    return Ok(self.heap.proto_in(realm, usual));
                }
            };
        }
    }

    /// For built-in constructors: the prototype `new.target` asks for.
    pub fn new_proto(&mut self, a: Args, usual: P) -> Res<ObjId> {
        match a.target {
            Some(t) if t != self.callee(a) => self.proto_from(t, usual),
            _ => Ok(self.heap.proto(usual)),
        }
    }

    // ---- running text ----

    /// Run a script. Returns the value of its last statement.
    pub fn run_script(&mut self, text: &str, url: &str) -> Res<Value> {
        let source = Source::new(text.into(), url.into());
        let options = Options {
            ts: is_typescript(url),
            ..Default::default()
        };
        let code = self.compile_text(&source, &options, Mode::Script, None)?;
        let global = Value::Obj(self.global);
        self.run_code(code, u32::MAX, NO_ENV, &global, None)
    }

    /// A built-in function written in JavaScript: `text` is a function that
    /// makes it from `args`.
    pub fn internal_fn(&mut self, name: &'static str, text: &str, args: &[Value]) -> Res<Value> {
        let source = Source::new(text.into(), JsStr::empty());
        let code = self.compile_text(&source, &Options::default(), Mode::Script, None)?;
        let make = self.run_code(code, u32::MAX, NO_ENV, &Value::Undefined, None)?;
        let f = self.call(&make, &Value::Undefined, args)?;
        self.internal.insert(name, f.clone());
        Ok(f)
    }

    /// Read a script to run it later, perhaps in several realms.
    pub fn read_script(&mut self, text: &str, url: &str) -> Res<ReadScript> {
        let source = Source::new(text.into(), url.into());
        let units = source.text.units();
        let atoms = &mut self.heap.atoms;
        let options = Options {
            shared: true,
            ..Default::default()
        };
        let made = parser::parse_program(&units, atoms, &options).and_then(|(p, h)| {
            let info = resolve::resolve(&p, &h, Mode::Script)?;
            let unit = Rc::new(Unit {
                info,
                hoisted: h,
                source: source.clone(),
                mode: Mode::Script,
            });
            Ok(ReadScript { program: p, unit })
        });
        match made {
            Ok(r) => Ok(r),
            Err(e) => self.throw_syntax(&e, &source),
        }
    }

    /// Run a script that was read before.
    pub fn run_read(&mut self, r: &ReadScript) -> Res<Value> {
        let atoms = &mut self.heap.atoms;
        let source = r.unit.source.clone();
        match compiler::compile_program(&r.program, r.unit.clone(), None, atoms) {
            Ok(mut c) => {
                c.source = Some(source);
                c.settle(self.realm);
                let global = Value::Obj(self.global);
                self.run_code(Rc::new(c), u32::MAX, NO_ENV, &global, None)
            }
            Err(e) => self.throw_syntax(&e, &source),
        }
    }

    /// Whether a script is right, without running it.
    pub fn check_script(&mut self, text: &str, url: &str) -> Res<()> {
        let source = Source::new(text.into(), url.into());
        let options = Options {
            ts: is_typescript(url),
            ..Default::default()
        };
        self.compile_text(&source, &options, Mode::Script, None)
            .map(|_| ())
    }

    pub fn compile_text(
        &mut self,
        source: &Rc<Source>,
        options: &Options,
        mode: Mode,
        chain: Option<Rc<Chain>>,
    ) -> Res<Rc<Code>> {
        let units = source.text.units();
        let atoms = &mut self.heap.atoms;
        let made = parser::parse_program(&units, atoms, options).and_then(|(p, hoisted)| {
            let mode = match mode {
                Mode::Eval { direct, .. } => Mode::Eval {
                    own_vars: p.func.strict,
                    direct,
                },
                m => m,
            };
            let info = resolve::resolve(&p, &hoisted, mode)?;
            let unit = Rc::new(Unit {
                info,
                hoisted,
                source: source.clone(),
                mode,
            });
            compiler::compile_program(&p, unit, chain, atoms)
        });
        match made {
            Ok(mut c) => {
                c.source = Some(source.clone());
                c.settle(self.realm);
                Ok(Rc::new(c))
            }
            Err(e) => self.throw_syntax(&e, source),
        }
    }

    /// Run a program's code to its end.
    pub fn run_code(
        &mut self,
        code: Rc<Code>,
        func: u32,
        env: EnvId,
        this: &Value,
        target: Option<ObjId>,
    ) -> Res<Value> {
        if code.realm != self.realm && self.has_realm(code.realm) {
            return self.in_realm(code.realm, |vm| vm.run_code(code, func, env, this, target));
        }
        let at = self.place_args(&Value::Undefined, this, &[])?;
        let old = self.sp;
        self.sp = at + 1;
        let r = self
            .enter_code(code, func, env, at, 0, target, 0, ENTRY, None)
            .and_then(|_| self.run());
        self.sp = old;
        if let Ok(v) = &r {
            self.keep(v);
        }
        r
    }

    /// Run everything promises and the like have left to do.
    pub fn run_jobs(&mut self) -> Res<()> {
        let mark = self.temps.len();
        while let Some(j) = self.jobs.pop_front() {
            self.temps.truncate(mark);
            let r = self.run_job(j);
            match r {
                Err(Halt::Stop) => return Err(Halt::Stop),
                Err(Halt::Throw(v)) => {
                    let text = self.error_text(&v);
                    self.with_host(|h, _| h.print("error", &format!("Uncaught {text}")));
                }
                Ok(()) => {}
            }
        }
        Ok(())
    }

    pub fn has_jobs(&self) -> bool {
        !self.jobs.is_empty()
    }

    /// Rejected promises that nothing has caught, once the jobs are done.
    pub fn take_unhandled(&mut self) -> Vec<Value> {
        let all = self.take_unhandled_promises();
        all.into_iter().map(|p| p.1).collect()
    }

    /// The same with the promises themselves.
    pub fn take_unhandled_promises(&mut self) -> Vec<(ObjId, Value)> {
        let all = std::mem::take(&mut self.unhandled);
        all.into_iter()
            .filter_map(|p| match &self.heap.obj(p).kind {
                Kind::Promise(x) if !x.handled => Some((p, x.value.clone())),
                _ => None,
            })
            .collect()
    }

    // ---- regular expressions ----

    pub fn regex_program(
        &mut self,
        source: &JsStr,
        flags: &JsStr,
    ) -> Res<Rc<crate::regexp::Program>> {
        let key = (source.clone(), flags.clone());
        if let Some(p) = self.regexes.get(&key) {
            return Ok(p.clone());
        }
        match crate::regexp::compile(source, flags) {
            Ok(p) => {
                let p = Rc::new(p);
                if self.regexes.len() > 500 {
                    self.regexes.clear();
                }
                self.regexes.insert(key, p.clone());
                Ok(p)
            }
            Err(e) => {
                let m = if e == "Invalid flags" {
                    format!("Invalid flags supplied to RegExp constructor '{flags}'")
                } else {
                    format!("Invalid regular expression: /{source}/{flags}: {e}")
                };
                self.syntax_error(&m)
            }
        }
    }

    /// Look for a match; a search that takes forever can be stopped.
    pub fn regex_match(
        &mut self,
        p: &crate::regexp::Program,
        text: &JsStr,
        from: usize,
    ) -> Res<Option<crate::regexp::Captures>> {
        let mut halted = false;
        let r = p.exec(text, from, &mut || {
            halted = self.tick(FUEL).is_err();
            !halted
        });
        match r {
            Ok(Some(found)) => {
                let part = |i: usize| found.get(i).copied().flatten().unwrap_or((0, 0));
                self.last_match = LastMatch {
                    text: text.clone(),
                    input: text.clone(),
                    parts: std::array::from_fn(part),
                    last: if found.len() > 1 {
                        part(found.len() - 1)
                    } else {
                        (0, 0)
                    },
                };
                Ok(Some(found))
            }
            Ok(None) => Ok(None),
            Err(_) if halted => Err(Halt::Stop),
            Err(_) => self.stop("a regular expression needs too much memory"),
        }
    }
}

/// `./b.js` or `../b.js`, seen from the file `from`.
pub fn join_path(from: &str, address: &str) -> String {
    if !address.starts_with("./") && !address.starts_with("../") {
        return address.to_string();
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for p in address.split('/') {
        match p {
            "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

pub fn is_typescript(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or("");
    path.ends_with(".ts") || path.ends_with(".mts")
}
