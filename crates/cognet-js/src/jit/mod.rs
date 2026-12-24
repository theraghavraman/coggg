//! Machine code: functions that run often are turned into instructions of the
//! processor itself.
//!
//! This is the only part of the engine that isn't checked by the compiler of
//! Rust: machine code reads and writes the engine's memory directly. What it
//! relies on, it relies on in these places:
//!
//! * The registers of a function under way are on the engine's stack, and its
//!   [`Frame`] is on the list of frames, just as in the interpreter. So the
//!   interpreter can take over at any instruction, and memory can be collected
//!   as ever. Only numbers are ever kept in the processor's own registers.
//! * Where the parts of a value, an object or a frame lie is not guessed but
//!   looked up ([`layout`]); if something isn't as expected, there is no
//!   machine code.
//! * Nothing is checked twice but everything once: that an object has the
//!   shape it had, that a place is within an array. If not, the code leaves,
//!   and the interpreter does the instruction.
//!
//! Machine code calls back into the engine through the functions at the end
//! of this file. `Vm::run_native` is the only way in.

#[cfg(target_arch = "aarch64")]
mod a64;
mod asm;
mod comp;
mod flow;
mod layout;
mod mem;
#[cfg(target_arch = "x86_64")]
mod x64;

use crate::code::{Cache, Code, Op, LEXICAL, OWN, TYPED};
use crate::heap::*;
use crate::ops::{num_op, Math};
use crate::run::Flow;
use crate::value::*;
use crate::vm::*;
use layout::*;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::rc::{Rc, Weak};

/// Functions called from machine code always take their arguments in the same
/// places, whatever the system's own custom.
macro_rules! native {
    ($($(#[$m:meta])* fn $n:ident($($a:ident: $t:ty),*) $(-> $r:ty)? $b:block)*) => {$(
        $(#[$m])*
        #[cfg(target_arch = "x86_64")]
        unsafe extern "sysv64" fn $n($($a: $t),*) $(-> $r)? $b
        $(#[$m])*
        #[cfg(target_arch = "aarch64")]
        unsafe extern "C" fn $n($($a: $t),*) $(-> $r)? $b
    )*};
}

#[cfg(target_arch = "x86_64")]
type Gate = unsafe extern "sysv64" fn(*mut Vm, *mut Value, *mut Frame, usize) -> usize;
#[cfg(target_arch = "aarch64")]
type Gate = unsafe extern "C" fn(*mut Vm, *mut Value, *mut Frame, usize) -> usize;

/// Where a function that was called comes back to, there is a jump right before
/// for when the result is in its place already.
#[cfg(target_arch = "aarch64")]
const LAND: usize = a64::JUMP;
#[cfg(target_arch = "x86_64")]
const LAND: usize = x64::JUMP;

// Why machine code came back; in the lowest byte.
/// Go on with the function that is on top now.
const RELOAD: u32 = 2;
/// The function on top was just called.
const CALLED: u32 = 3;
const FAILED: u32 = 4;
const RETURNED: u32 = 5;
const PANIC: u32 = 6;
/// A guess was wrong; which one is in the other bytes.
const LEFT: u32 = 7;
/// The function that Rust called is done; what it gives is in `jit.spare`.
const LANDED: u32 = 8;

// What was found out about an instruction.
/// The result doesn't fit a whole number of 32 bits.
const WIDE: u16 = 1;
/// Let the engine do it.
const LONG: u16 = 2;
/// There are strings (or other simple values) instead of numbers or objects.
const TEXT: u16 = 4;
/// Elements are put at the end.
const APPEND: u16 = 8;
/// Too many different shapes.
const MANY: u16 = 16;
/// Values aren't always of the kind the first ones were.
const GENERAL: u16 = 32;
/// Something was odd once.
const ONCE: u16 = 64;
/// How often this led to new code without anything else to say: 3 bits.
const AGAIN: u16 = 256;
const AGAIN_MASK: u16 = 7 * AGAIN;
/// The kind of element of a typed array, plus 1, from this bit on.
const ELEM_SHIFT: u32 = 12;

fn note(old: &mut u16, h: u16) {
    let kinds = (*old >> ELEM_SHIFT, h >> ELEM_SHIFT);
    // Typed arrays of more than one kind go the long way.
    if kinds.0 != 0 && kinds.1 != 0 && kinds.0 != kinds.1 {
        *old |= LONG;
    } else {
        *old |= h;
    }
}

const MOST_SHAPES: usize = 6;
/// How often a guess may be wrong before the code is made anew.
const PATIENCE: u32 = 12;
/// So many versions of a function are made with the usual patience,
const MANY_VERSIONS: u32 = 12;
/// and no more than this in all.
const MOST_VERSIONS: u32 = 40;
/// How much a function has to run before it gets machine code: a call or a
/// round of a loop counts 1.
const COLD: i32 = if cfg!(feature = "eager") { 6 } else { 600 };
const CALL_HEAT: i32 = 4;

/// Making machine code takes longer for a long function, so it has to be run
/// more often before that pays.
fn cold(code: &Code) -> i32 {
    if cfg!(feature = "eager") {
        return COLD;
    }
    (code.ops.len().min(20_000) as i32 * 2).max(COLD)
}

/// Which guess it was.
#[derive(Clone, Copy, PartialEq, Debug)]
enum What {
    Op,
    /// Another kind of value, or another function.
    Guess,
    Shape,
    Element,
    Global,
    Return,
    Wide,
    /// A register on the way to the head of a loop,
    Head(u32, u8),
    /// or when the interpreter goes over to machine code there.
    Enter(u32, u8),
}

#[derive(Debug)]
struct Exit {
    pc: u32,
    what: What,
    count: Cell<u32>,
}

/// Machine code for a function.
#[derive(Default)]
struct Version {
    piece: Option<mem::Piece>,
    exits: Vec<Exit>,
    /// Where to go in at the head of a loop: instruction and place.
    loops: Vec<(u32, u32)>,
    /// Functions it calls, and their code, which stays with it.
    pins: Vec<u32>,
    _codes: Vec<Rc<Code>>,
}

/// What is known about a function besides its instructions.
#[derive(Default)]
struct Learned {
    hints: Vec<u16>,
    /// The shapes that were seen by a cache before the last one.
    pics: HashMap<u32, Vec<Cache>>,
    /// Registers that aren't whole, or no numbers, at the head of a loop.
    wide: HashSet<(u32, u8)>,
    odd: HashSet<(u32, u8)>,
    /// Loops that are only reached after an error.
    roots: Vec<usize>,
    /// Older ones may still be under way somewhere. Machine code has the
    /// addresses of these.
    #[allow(clippy::vec_box)]
    versions: Vec<Box<Version>>,
}

impl Learned {
    fn wide_head(&self, t: usize, r: usize) -> bool {
        self.wide.contains(&(t as u32, r as u8))
    }
    fn odd_head(&self, t: usize, r: usize) -> bool {
        self.odd.contains(&(t as u32, r as u8))
    }
    fn hints(&mut self, n: usize) -> &mut Vec<u16> {
        if self.hints.is_empty() {
            self.hints.resize(n, 0);
        }
        &mut self.hints
    }
}

/// A function's machine code, and how it came about.
pub struct CodeJit {
    /// Where it begins, 0 if there is none.
    entry: Cell<usize>,
    /// How it may be called from machine code: 0 only by the engine, 1 just
    /// so, 2 if `this` is an object. The realm it is of is above that, as
    /// only functions of that realm may call it like this.
    how: Cell<u8>,
    /// Below 0: worth it.
    heat: Cell<i32>,
    /// A long function was given more time than others.
    waited: Cell<bool>,
    versions: Cell<u32>,
    learned: RefCell<Option<Box<Learned>>>,
}

impl Default for CodeJit {
    fn default() -> Self {
        CodeJit {
            entry: Cell::new(0),
            how: Cell::new(0),
            heat: Cell::new(COLD),
            waited: Cell::new(false),
            versions: Cell::new(0),
            learned: RefCell::default(),
        }
    }
}

impl std::fmt::Debug for CodeJit {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} versions", self.versions.get())
    }
}

impl CodeJit {
    /// Count a round of a loop. `true` if it is time for machine code.
    #[inline(always)]
    pub fn round(&self) -> bool {
        let h = self.heat.get() - 1;
        self.heat.set(h);
        h < 0
    }
    #[inline(always)]
    pub fn called(&self) -> bool {
        let h = self.heat.get() - CALL_HEAT;
        self.heat.set(h);
        h < 0
    }
    /// Functions that this one's machine code relies on while it runs.
    pub fn trace(&self, m: &mut Marker) {
        if let Some(l) = &*self.learned.borrow() {
            let pins = l.versions.iter().flat_map(|v| &v.pins);
            m.objs.extend(pins.map(|p| ObjId(*p)));
        }
    }
    /// A cache is about to forget what it saw.
    pub fn seen(&self, ic: u32, c: Cache) {
        if c.shape == u32::MAX {
            return;
        }
        let mut l = self.learned.borrow_mut();
        let all = l.get_or_insert_default().pics.entry(ic).or_default();
        if all.len() <= MOST_SHAPES && !all.iter().any(|x| x.shape == c.shape) {
            all.push(c);
        }
    }
    pub fn callable(&self, quick: bool, old_this: bool, realm: u32) {
        self.how.set(match (quick && realm < 63, old_this) {
            (false, _) => 0,
            (true, false) => 1 | (realm as u8) << 2,
            (true, true) => 2 | (realm as u8) << 2,
        });
    }
}

/// The engine's side of it.
pub struct Jit {
    on: bool,
    pool: mem::Pool,
    gate: Option<Gate>,
    /// Where machine code goes to come back.
    out: usize,
    /// Where a function goes that Rust called.
    land: usize,
    /// The function that returned last was called from here; see `Vm::exec`.
    pub back: usize,
    _gate: Option<mem::Piece>,
    /// Functions of the engine that machine code knows.
    known: KnownList,
    /// Functions that machine code calls directly, and whose code that is.
    pins: Vec<(u32, Weak<Code>)>,
    // For machine code, which finds these by their place:
    regs: *mut Value,
    frame: *mut Frame,
    last_frame: *mut Frame,
    last_regs: *mut Value,
    go: usize,
    spare: [u64; 2],
    version: *const Version,
    // How it ended.
    halt: Option<Halt>,
    value: Value,
    panic: Option<Box<dyn Any + Send>>,
}

impl Default for Jit {
    fn default() -> Self {
        use std::ptr::{null, null_mut};
        let mut jit = Jit {
            on: false,
            pool: Default::default(),
            gate: None,
            out: 0,
            land: 0,
            back: 0,
            _gate: None,
            known: Vec::new(),
            pins: Vec::new(),
            regs: null_mut(),
            frame: null_mut(),
            last_frame: null_mut(),
            last_regs: null_mut(),
            go: 0,
            spare: [0; 2],
            version: null(),
            halt: None,
            value: Value::Undefined,
            panic: None,
        };
        jit.start();
        jit
    }
}

impl Jit {
    /// Turn it on, if everything it needs is there.
    fn start(&mut self) -> Option<()> {
        if !asm::Asm::supported() || std::env::var_os("COGNET_JS_NO_JIT").is_some() {
            return None;
        }
        layout::known()?;
        let mut a = asm::Asm::default();
        let out = a.gate();
        let land = a.label();
        a.bind(land);
        a.land(jit_spare(), LANDED as u64, out);
        if !a.finish() {
            return None;
        }
        let piece = self.pool.add(&a.buf)?;
        self.out = piece.at(a.place(out));
        self.land = piece.at(a.place(land));
        // SAFETY: `gate` wrote a function that takes these arguments.
        self.gate = Some(unsafe { std::mem::transmute::<usize, Gate>(piece.at(0)) });
        self._gate = Some(piece);
        self.on = true;
        Some(())
    }
    /// Run without machine code from now on.
    pub fn turn_off(&mut self) {
        self.on = false;
    }
    pub fn is_on(&self) -> bool {
        self.on
    }
    /// Objects that code relies on being there.
    pub fn trace(&self, m: &mut Marker) {
        trace_known(&self.known, m);
    }

    /// The built-in functions of another realm.
    pub fn swap_known(&mut self, known: &mut KnownList) {
        std::mem::swap(&mut self.known, known);
    }
}

/// Built-in functions that machine code has a short way for.
pub type KnownList = Vec<(u32, Known)>;

pub fn trace_known(known: &KnownList, m: &mut Marker) {
    m.objs.extend(known.iter().map(|x| ObjId(x.0)));
}

/// What machine code has a short way for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Known {
    Math(MathFn),
    Push,
    Pop,
    CharCodeAt,
    CharAt,
    FromCharCode,
    /// `f.call` and `f.apply`: these go on to another function.
    Call,
    Apply,
    /// `new Array()`
    Array,
}

impl Known {
    fn arguments(self) -> usize {
        match self {
            Known::Pop => 0,
            Known::Math(_) | Known::Call | Known::Apply | Known::Array => usize::MAX,
            _ => 1,
        }
    }
    /// What kind of value they always give.
    fn gives(self) -> Option<comp::Ty> {
        match self {
            Known::Push | Known::CharCodeAt => Some(comp::Ty::Num),
            Known::CharAt | Known::FromCharCode => Some(comp::Ty::Str),
            _ => None,
        }
    }
}

/// Functions of `Math` that machine code does itself, or calls directly.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MathFn {
    Sqrt,
    Abs,
    Floor,
    Ceil,
    Trunc,
    Round,
    Sin,
    Cos,
    Tan,
    Atan,
    Exp,
    Log,
    Atan2,
    Pow,
    Min,
    Max,
    Imul,
}

impl MathFn {
    const ALL: [(&'static str, MathFn); 17] = [
        ("sqrt", MathFn::Sqrt),
        ("abs", MathFn::Abs),
        ("floor", MathFn::Floor),
        ("ceil", MathFn::Ceil),
        ("trunc", MathFn::Trunc),
        ("round", MathFn::Round),
        ("sin", MathFn::Sin),
        ("cos", MathFn::Cos),
        ("tan", MathFn::Tan),
        ("atan", MathFn::Atan),
        ("exp", MathFn::Exp),
        ("log", MathFn::Log),
        ("atan2", MathFn::Atan2),
        ("pow", MathFn::Pow),
        ("min", MathFn::Min),
        ("max", MathFn::Max),
        ("imul", MathFn::Imul),
    ];
    fn arguments(self) -> usize {
        use MathFn::*;
        match self {
            Atan2 | Pow | Min | Max | Imul => 2,
            _ => 1,
        }
    }
}

impl Vm {
    /// Remember which objects the functions are that machine code knows.
    pub(crate) fn note_known(&mut self) {
        let mut all: Vec<_> = (MathFn::ALL.iter())
            .map(|(name, f)| ("Math", *name, Known::Math(*f)))
            .collect();
        all.extend([
            ("Array.prototype", "push", Known::Push),
            ("Array.prototype", "pop", Known::Pop),
            ("String.prototype", "charCodeAt", Known::CharCodeAt),
            ("String.prototype", "charAt", Known::CharAt),
            ("String", "fromCharCode", Known::FromCharCode),
            ("", "Array", Known::Array),
            ("Function.prototype", "call", Known::Call),
            ("Function.prototype", "apply", Known::Apply),
        ]);
        for (path, name, f) in all {
            let mut at = Some(self.global);
            for k in path.split('.').filter(|p| !p.is_empty()).chain([name]) {
                let k = Key::Str(self.atom(k));
                at = at.and_then(|o| {
                    let (slot, _) = self.heap.find(o, k)?;
                    match self.heap.obj(o).slots[slot as usize] {
                        Value::Obj(id) => Some(id),
                        _ => None,
                    }
                });
            }
            if let Some(id) = at {
                self.jit.known.push((id.0, f));
            }
        }
    }

    /// Memory was collected. Machine code that calls a function which is gone
    /// must not find another one in its place.
    pub(crate) fn unpin(&mut self) {
        let heap = &self.heap;
        self.jit.pins.retain(|(id, code)| {
            let Some(code) = code.upgrade() else {
                return false;
            };
            let gone = heap.objs[*id as usize].flags & flag::FREE != 0;
            if gone {
                code.jit.entry.set(0);
            }
            !gone
        });
    }

    /// The function on top has run a lot. Where to go on in machine code at
    /// this instruction, which is the first or the head of a loop.
    #[cold]
    #[inline(never)]
    pub(crate) fn hot(&mut self, pc: usize) -> Option<usize> {
        let code = self.frames.top().code.clone();
        let j = &code.jit;
        let never = |j: &CodeJit| {
            j.heat.set(i32::MAX);
            None
        };
        if !self.jit.on {
            return never(j);
        }
        let more = cold(&code) - COLD;
        if more > 0 && !j.waited.replace(true) {
            j.heat.set(more);
            return None;
        }
        for _ in 0..2 {
            if j.entry.get() == 0 && self.compile(&code, pc).is_none() {
                return never(j);
            }
            j.heat.set(0);
            if pc == 0 {
                return Some(j.entry.get());
            }
            let l = j.learned.borrow();
            let v = l.as_ref()?.versions.last()?;
            if let Ok(i) = v.loops.binary_search_by_key(&(pc as u32), |l| l.0) {
                return Some(v.piece.as_ref()?.at(v.loops[i].1 as usize));
            }
            drop(l);
            // It is only reached after an error, so it wasn't looked at.
            let mut l = j.learned.borrow_mut();
            let roots = &mut l.get_or_insert_default().roots;
            if roots.contains(&pc) {
                break;
            }
            roots.push(pc);
            j.entry.set(0);
        }
        never(j)
    }

    fn compile(&mut self, code: &Rc<Code>, pc: usize) -> Option<()> {
        let base = self.frames.top().base as usize;
        let j = &code.jit;
        j.versions.set(j.versions.get() + 1);
        let mut l = j.learned.borrow_mut();
        let l = l.get_or_insert_default();
        l.hints(code.ops.len());
        let mut v = Box::new(Version::default());
        // Only parameters have a value when a function begins.
        let peek = if pc == 0 {
            code.params as usize + 1
        } else {
            code.registers as usize
        };
        let peek = &self.stack[base..base + peek];
        let func = self.frames[self.frames.len() - 1].func;
        let env = match self.heap.objs.get(func as usize).map(|x| &x.kind) {
            Some(Kind::Function(c)) => Some(c.env.0),
            _ => None,
        };
        let id = &*v as *const Version as usize;
        let done = comp::Comp::new(self, code, l, peek, env, id, self.jit.out)?.run()?;
        self.jit
            .pins
            .extend(done.pins.iter().map(|p| (*p, Rc::downgrade(code))));
        let piece = self.jit.pool.add(&done.code)?;
        #[cfg(feature = "stats")]
        if std::env::var_os("CJS_JIT").is_some() {
            let source = code.source.as_ref();
            let line = source.map_or(0, |s| s.place(code.place(0)).0);
            let (n, size) = (j.versions.get(), done.code.len());
            let ops = code.ops.len();
            eprintln!(
                "made: line {line}, version {n}, {ops} -> {size}, epoch {}",
                self.heap.epoch
            );
        }
        #[cfg(feature = "stats")]
        if let Ok(dir) = std::env::var("CJS_ASM") {
            let name = format!("{dir}/{:x}.bin", piece.at(0));
            let _ = std::fs::write(name, &done.code);
        }
        j.entry.set(piece.at(done.entry));
        v.piece = Some(piece);
        v.exits = done.exits;
        v.pins = done.pins;
        v._codes = done.codes;
        v.loops = done.loops;
        v.loops.sort_unstable();
        l.versions.push(v);
        self.heap.bytes += done.code.len();
        Some(())
    }

    /// Go on in machine code. It comes back when the interpreter has to go
    /// on, or when the function that Rust called is done.
    pub(crate) fn run_native(&mut self, mut to: usize) -> Res<Flow> {
        let gate = self.jit.gate.expect("machine code");
        loop {
            self.sync();
            let (regs, frame) = (self.jit.regs, self.jit.frame);
            // SAFETY: `to` is a place in machine code that was made for the
            // function on top, either its beginning, a loop it is at the head
            // of, or where the function it called returns to. `sync` has just
            // seen to it that the pointers are right.
            let how = unsafe { gate(self, regs, frame, to) };
            match how as u8 as u32 {
                RELOAD => {
                    let back = std::mem::take(&mut self.jit.back);
                    if back == 0 {
                        return Ok(Flow::Reload);
                    }
                    to = back - LAND;
                }
                CALLED => {
                    let f = self.frames.top();
                    let (base, argc) = (f.base as usize, f.argc as usize);
                    let params = f.code.params as usize;
                    let registers = f.code.registers as usize;
                    if argc < params {
                        self.stack[base + 1 + argc..=base + params].fill(Value::Undefined);
                    }
                    if self.fuel == 0 || self.heap.bytes > self.heap.collect_at {
                        self.pc = 0;
                        self.sp = base + registers;
                        self.step_slow()?;
                    }
                    let j = &self.frames.top().code.jit;
                    to = j.entry.get();
                    if to == 0 {
                        if !j.called() {
                            return Ok(Flow::Reload);
                        }
                        match self.hot(0) {
                            Some(at) => to = at,
                            None => return Ok(Flow::Reload),
                        }
                    }
                }
                FAILED => return Err(self.jit.halt.take().expect("an error")),
                LANDED => {
                    // SAFETY: machine code has just put the two words of a
                    // value there, which nobody else has.
                    let mut v = unsafe { std::ptr::read(self.jit.spare.as_ptr().cast::<Value>()) };
                    let f = self.frames.top();
                    if f.flags & CONSTRUCT != 0 && !matches!(v, Value::Obj(_)) {
                        v = self.stack[f.base as usize].clone();
                    }
                    f.more = None;
                    self.frames.leave();
                    self.signal = Signal::Done;
                    return Ok(Flow::Return(v));
                }
                RETURNED => return Ok(Flow::Return(std::mem::take(&mut self.jit.value))),
                LEFT => {
                    self.left(how >> 8);
                    return Ok(Flow::Reload);
                }
                _ => match self.jit.panic.take() {
                    Some(p) => resume_unwind(p),
                    None => unreachable!("machine code came back with {how:#x}"),
                },
            }
        }
    }

    /// Where the function that Rust has just entered begins in machine code,
    /// if it has some and is a usual one.
    #[inline]
    pub(crate) fn quick_entry(&mut self) -> Option<usize> {
        let land = self.jit.land;
        let f = self.frames.top();
        let to = f.code.jit.entry.get();
        let usual = f.flags & !CONSTRUCT == ENTRY
            && f.pc == 0
            && (f.more.as_ref()).is_none_or(|m| m.co.is_none() && m.promise.is_none());
        if to == 0 || !usual {
            return None;
        }
        f.back = land;
        Some(to)
    }

    /// The function that machine code called is done, and the caller has its
    /// result: go on there.
    pub(crate) fn run_back(&mut self, back: usize) -> Res<Flow> {
        self.run_native(back - LAND)
    }

    /// Tell machine code where things are now.
    fn sync(&mut self) {
        let most = self.limits.frames;
        self.frames.room(&self.nothing, most);
        let base = self.frames.top().base as usize;
        let n = self.frames.len();
        let (frames, all) = self.frames.raw();
        // SAFETY: the places are within their lists: `n` frames are under way,
        // and a function has a window of registers on the stack.
        unsafe {
            self.jit.frame = frames.add(n - 1);
            self.jit.last_frame = frames.add(all.min(most).max(n) - 1);
            let stack = self.stack.as_mut_ptr();
            self.jit.regs = stack.add(base);
            let room = 2 * WINDOW + 256;
            self.jit.last_regs = stack.add(self.stack.len().saturating_sub(room));
        }
    }

    /// A guess was wrong. The interpreter goes on; and if it happens again and
    /// again, there will be new code without that guess.
    fn left(&mut self, i: usize) {
        // SAFETY: the code that was left belongs to the function on top, whose
        // versions stay for as long as it does.
        let v = unsafe { &*self.jit.version };
        let e = &v.exits[i];
        let (pc, what) = (e.pc as usize, e.what);
        let f = self.frames.top();
        f.pc = e.pc;
        if what == What::Return {
            return;
        }
        let base = f.base as usize;
        let code = f.code.clone();
        let j = &code.jit;
        let n = e.count.get() + 1;
        e.count.set(n);
        let late = j.versions.get() > MANY_VERSIONS;
        if n < PATIENCE && !(late && n > 2) || j.versions.get() >= MOST_VERSIONS {
            return;
        }
        let r = |r: u8| &self.stack[base + r as usize];
        let mut l = j.learned.borrow_mut();
        let l = l.get_or_insert_default();
        let num = |v: &Value| matches!(v, Value::Num(_));
        match what {
            What::Head(t, x) | What::Enter(t, x) => {
                let at = (t, x);
                if !num(r(x)) || !l.wide.insert(at) {
                    l.odd.insert(at);
                }
            }
            _ => {
                let h = match what {
                    What::Wide => WIDE,
                    What::Guess => GENERAL,
                    What::Shape => self.shape_hint(&code, pc, base, l),
                    What::Op | What::Element => self.op_hint(code.ops[pc], base),
                    _ => LONG,
                };
                let old = &mut l.hints(code.ops.len())[pc];
                // If that didn't help, nothing will. Late ones give up at once.
                if h == 0 && *old & AGAIN_MASK != AGAIN_MASK {
                    *old += AGAIN;
                } else if *old & h == h || late {
                    note(old, LONG);
                } else {
                    note(old, h);
                }
            }
        }
        #[cfg(feature = "stats")]
        if std::env::var_os("CJS_JIT").is_some() {
            let (line, _) = code
                .source
                .as_ref()
                .map_or((0, 0), |s| s.place(code.place(pc)));
            eprintln!("left: {:?} {what:?} at {pc} (line {line})", code.ops[pc]);
        }
        // Until there is new code, the interpreter runs it for a while.
        j.entry.set(0);
        let found = what == What::Shape;
        let cold = cold(&code);
        j.heat.set(if found { cold / 2 } else { cold / 10 });
    }

    fn shape_hint(&self, code: &Code, pc: usize, base: usize, l: &mut Learned) -> u16 {
        let (o, ic) = match code.ops[pc] {
            Op::Get { o, ic, .. }
            | Op::Set { o, ic, .. }
            | Op::Define { o, ic, .. }
            | Op::Length { o, ic, .. } => (o, ic),
            Op::GetGlobal { ic, .. } | Op::SetGlobal { ic, .. } => {
                let c = code.caches[ic as usize].get();
                let g = self.heap.obj(self.global);
                let fine = c.holder == LEXICAL
                    || c.shape == g.shape && c.epoch == self.lexical.len() as u32;
                return if fine { 0 } else { LONG };
            }
            _ => return LONG,
        };
        let c = code.caches[ic as usize].get();
        let all = l.pics.entry(ic).or_default();
        // It was done a few times by now. If there is still nothing to go
        // by, there never will be.
        if c.shape == u32::MAX || (c.holder != OWN && c.epoch != self.heap.epoch) {
            return LONG;
        }
        if !all.iter().any(|x| x.shape == c.shape) {
            all.push(c);
        }
        let now = self.heap.epoch;
        all.retain(|c| c.holder == OWN || c.epoch == now);
        if let Value::Obj(id) = self.stack[base + o as usize] {
            let shape = self.heap.obj(id).shape;
            // It was known, and yet it left: the property isn't usual.
            if all.iter().filter(|c| c.shape == shape).count() > 0 && c.shape != shape {
                return 0;
            }
        }
        if all.len() > MOST_SHAPES {
            MANY
        } else {
            0
        }
    }

    /// What there is instead of what one expects.
    fn op_hint(&self, op: Op, base: usize) -> u16 {
        use Op::*;
        let r = |r: u8| &self.stack[base + r as usize];
        let text = |v: &Value| matches!(v, Value::Str(_));
        let simple = |v: &Value| {
            matches!(
                v,
                Value::Num(_) | Value::Str(_) | Value::Undefined | Value::Null | Value::Bool(_)
            )
        };
        let pair = |a, b| {
            if simple(r(a)) && simple(r(b)) {
                TEXT
            } else {
                LONG
            }
        };
        let one = |a| if simple(r(a)) { TEXT } else { LONG };
        match op {
            Add { a, b, .. }
            | Sub { a, b, .. }
            | Mul { a, b, .. }
            | Div { a, b, .. }
            | Mod { a, b, .. }
            | BitAnd { a, b, .. }
            | BitOr { a, b, .. }
            | BitXor { a, b, .. }
            | Shl { a, b, .. }
            | Shr { a, b, .. }
            | UShr { a, b, .. }
            | Lt { a, b, .. }
            | Le { a, b, .. }
            | Gt { a, b, .. }
            | Ge { a, b, .. } => pair(a, b),
            AddI { a, .. }
            | AddN { a, .. }
            | MulI { a, .. }
            | BitAndI { a, .. }
            | BitOrI { a, .. }
            | ShlI { a, .. }
            | ShrI { a, .. }
            | UShrI { a, .. } => one(a),
            Get { o, .. } | Length { o, .. } if text(r(o)) => TEXT,
            // No list: the cache knows by now where else a length can be.
            Length { o, .. } if matches!(r(o), Value::Obj(_)) => 0,
            GetAt { o, k, .. } => match (r(o), r(k)) {
                (Value::Str(_), Value::Num(_)) => TEXT,
                (Value::Obj(o), Value::Num(_)) => match &self.heap.obj(*o).kind {
                    Kind::Typed(t) => (t.elem as u16 + 1) << ELEM_SHIFT,
                    _ if self.heap.has_flag(*o, flag::EXOTIC) => LONG,
                    _ => TEXT,
                },
                (Value::Obj(_), Value::Str(_)) => TEXT,
                _ => LONG,
            },
            SetAt { o, k, .. } => match (r(o), r(k)) {
                (Value::Obj(o), Value::Num(_)) => match &self.heap.obj(*o).kind {
                    Kind::Typed(t) => (t.elem as u16 + 1) << ELEM_SHIFT,
                    Kind::Array => APPEND,
                    _ => LONG,
                },
                _ => LONG,
            },
            _ => LONG,
        }
    }

    /// The interpreter had no short way for this instruction. If that is
    /// because of what it works on, it is good to know before there is
    /// machine code.
    pub(crate) fn odd(&mut self, pc: usize) {
        use Op::*;
        let f = self.frames.top();
        let base = f.base as usize;
        let op = f.code.ops[pc];
        match op {
            Add { .. }
            | Sub { .. }
            | Mul { .. }
            | Div { .. }
            | Mod { .. }
            | AddI { .. }
            | AddN { .. }
            | MulI { .. }
            | BitAnd { .. }
            | BitOr { .. }
            | BitXor { .. }
            | BitAndI { .. }
            | BitOrI { .. }
            | Shl { .. }
            | Shr { .. }
            | UShr { .. }
            | ShlI { .. }
            | ShrI { .. }
            | UShrI { .. }
            | Lt { .. }
            | Le { .. }
            | Gt { .. }
            | Ge { .. }
            | GetAt { .. }
            | SetAt { .. } => {}
            _ => return,
        }
        let code = f.code.clone();
        if !self.jit.on || code.jit.versions.get() > 0 {
            return;
        }
        let h = self.op_hint(op, base);
        let mut l = code.jit.learned.borrow_mut();
        let old = &mut l.get_or_insert_default().hints(code.ops.len())[pc];
        // Once is not enough to go the long way for good.
        note(
            old,
            if h == LONG && *old & ONCE == 0 {
                ONCE
            } else {
                h
            },
        );
    }
}

// ---- called from machine code ----

/// Run something that may go wrong in any way. Machine code can't have errors
/// of Rust go through it.
unsafe fn careful(vm: *mut Vm, f: impl FnOnce(&mut Vm) -> u32) -> u32 {
    let vm = &mut *vm;
    match catch_unwind(AssertUnwindSafe(|| f(vm))) {
        Ok(r) => r,
        Err(p) => {
            vm.jit.panic = Some(p);
            PANIC
        }
    }
}

impl Vm {
    /// `f.call(this, …)` or `f.apply(this, […])`, with `f` where `this` usually
    /// is: put everything where it is for calling `f` itself. `None`, with
    /// nothing changed, if that isn't a function of the program's.
    fn pass_on(&mut self, at: usize, n: usize, list: bool) -> Option<(ObjId, usize)> {
        let Value::Obj(f) = self.stack[at] else {
            return None;
        };
        let x = self.heap.obj(f);
        if !matches!(x.kind, Kind::Function(_)) || x.flags & flag::CLASS != 0 {
            return None;
        }
        if n == 0 {
            self.stack[at] = Value::Undefined;
            return Some((f, 0));
        }
        if !list {
            self.stack[at..=at + n].rotate_left(1);
            return Some((f, n - 1));
        }
        let argc = match &self.stack[at + 2] {
            _ if n == 1 => 0,
            Value::Undefined | Value::Null => 0,
            Value::Obj(o) => {
                let x = self.heap.obj(*o);
                // An array, or `arguments` nobody has changed.
                let fine = match x.kind {
                    Kind::Array => self.simple(*o),
                    Kind::Arguments => {
                        let shapes = &self.arguments_shapes;
                        let usual =
                            |s: &Option<(u32, Value)>| s.as_ref().is_some_and(|s| s.0 == x.shape);
                        x.flags & (flag::SPARSE | flag::EXOTIC) == 0
                            && shapes.iter().any(usual)
                            && matches!(x.slots.first(), Some(Value::Num(n)) if *n == x.elems.len() as f64)
                    }
                    _ => false,
                };
                let room = at + x.elems.len() + 2 * WINDOW < self.stack.len();
                if !fine || !room || x.elems.iter().any(|v| v.is_empty()) {
                    return None;
                }
                let n = x.elems.len();
                self.stack[at] = self.stack[at + 1].clone();
                self.stack[at + 1..=at + n].clone_from_slice(&x.elems);
                return Some((f, n));
            }
            _ => return None,
        };
        self.stack[at] = self.stack[at + 1].clone();
        Some((f, argc))
    }

    /// Begin a call the way machine code does, with `new` if there is a
    /// `target`. `false`, with nothing changed, if there is more to do.
    fn begin(&mut self, f: ObjId, at: usize, argc: usize, d: u8, target: Option<ObjId>) -> bool {
        let x = &self.heap.objs[f.0 as usize];
        let Kind::Function(c) = &x.kind else {
            return false;
        };
        let Some(code) = c.proto.code.get() else {
            return false;
        };
        let fine = code.plain
            && code.realm == self.realm
            && (target.is_some() || x.flags & flag::CLASS == 0)
            && (!code.old_this || matches!(self.stack[at], Value::Obj(_)))
            && at + argc + 2 * WINDOW < self.stack.len()
            && self.frames.len() < self.limits.frames;
        if !fine {
            return false;
        }
        let params = code.params as usize;
        let mut more = None;
        if argc < params {
            self.stack[at + 1 + argc..=at + params].fill(Value::Undefined);
        } else if code.extra && argc > params {
            more = Some(Box::new(More {
                extra: self.stack[at + 1 + params..=at + argc].to_vec(),
                ..Default::default()
            }));
        }
        let next = self.frames.one_more();
        if !Rc::ptr_eq(&next.code, code) {
            next.code = code.clone();
        }
        next.pc = 0;
        next.base = at as u32;
        next.env = c.env.0;
        next.func = f.0;
        next.target = target;
        next.argc = argc as u32;
        next.ret = d;
        next.flags = target.map_or(0, |_| CONSTRUCT);
        next.more = more;
        true
    }

    /// Call a getter or setter, whose arguments are in place already.
    fn accessor(&mut self, f: ObjId, at: usize, n: usize, d: u8, pc: usize, back: usize) -> u32 {
        let base = self.frames.top().base as usize;
        self.frames.top().pc = pc as u32 + 1;
        self.sp = at + 1 + n;
        if let Kind::Native(x) = &self.heap.obj(f).kind {
            let x = (x.f, x.realm);
            self.stack[at - 1] = Value::Obj(f);
            let args = Args {
                at,
                n,
                target: None,
            };
            let r = self.call_native(x, args).and_then(|v| {
                self.stack[base + d as usize] = v;
                self.sp = base + self.frames.top().code.registers as usize;
                self.step()?;
                Ok(Flow::Next)
            });
            return self.done(r, false, 0, 0);
        }
        let frames = self.frames.len();
        if !self.begin(f, at, n, d, None) {
            return self.long(pc, back);
        }
        let r = self.step().map(|_| Flow::Reload);
        self.done(r, false, frames, back)
    }

    /// A property's value, or its getter. Nothing if it isn't as simple as
    /// that.
    fn getter(&mut self, v: &Value, k: Key) -> Result<Value, Option<ObjId>> {
        let start = match v {
            Value::Undefined | Value::Null => return Err(None),
            v => self.proto_for(v).ok_or(None)?,
        };
        if !matches!(v, Value::Obj(_)) && k == Key::Str(crate::names::LENGTH) {
            return Err(None);
        }
        match self.look_up(start, k) {
            Some(v) => Ok(v),
            None => Err(self.accessor_of(start, k).and_then(|a| a.get)),
        }
    }
    fn setter(&mut self, o: ObjId, k: Key) -> Option<ObjId> {
        self.accessor_of(o, k)?.set
    }
    /// The accessor that a property is, wherever it is inherited from.
    fn accessor_of(&mut self, start: ObjId, k: Key) -> Option<Accessor> {
        let mut at = start;
        loop {
            let x = self.heap.obj(at);
            if x.flags & (flag::EXOTIC | flag::LAZY) != 0 {
                return None;
            }
            if let Some((slot, _)) = self.heap.find(at, k) {
                return match &self.heap.obj(at).slots[slot as usize] {
                    Value::Accessor(a) => Some(**a),
                    _ => None,
                };
            }
            at = self.heap.proto_of(at)?;
        }
    }

    /// Short ways for some of the engine's own functions.
    #[inline(always)]
    fn known_call(&mut self, k: Known, pc: usize) -> Option<()> {
        #[cfg(feature = "stats")]
        crate::stats::asked("known", &self.frames.top().code, pc);
        let f = self.frames.top();
        let base = f.base as usize;
        let Op::Call { d, base: b, n } = f.code.ops[pc] else {
            return None;
        };
        // The arguments are after `this`.
        let at = base + b as usize + 1;
        let this = &self.stack[at];
        let index = |s: &crate::string::JsStr, v: &Value| match v {
            Value::Num(i) if (*i as usize) as f64 == *i && (*i as usize) < s.len() => {
                Some(*i as usize)
            }
            _ => None,
        };
        let v = match (k, this) {
            (Known::Push, Value::Obj(o)) if n == 1 => {
                let odd = flag::ARRAY
                    | flag::EXOTIC
                    | flag::SPARSE
                    | flag::FROZEN
                    | flag::FIXED
                    | flag::LENGTH_FIXED
                    | flag::PROTO;
                let x = self.heap.obj(*o);
                if x.flags & odd != flag::ARRAY || !self.simple(*o) {
                    return None;
                }
                let (o, v) = (*o, self.stack[at + 1].clone());
                let x = &mut self.heap.obj_mut(o).elems;
                x.push(v);
                let n = x.len();
                self.heap.bytes += 16;
                Value::Num(n as f64)
            }
            (Known::Pop, Value::Obj(o)) => {
                let o = *o;
                let odd = flag::ARRAY
                    | flag::EXOTIC
                    | flag::SPARSE
                    | flag::FROZEN
                    | flag::SEALED
                    | flag::FIXED
                    | flag::LENGTH_FIXED
                    | flag::PROTO;
                let x = self.heap.obj(o);
                if x.flags & odd != flag::ARRAY || !self.simple(o) {
                    return None;
                }
                match x.elems.last() {
                    Some(Value::Empty) => return None,
                    None => Value::Undefined,
                    _ => self.heap.obj_mut(o).elems.pop()?,
                }
            }
            (Known::CharCodeAt, Value::Str(s)) => {
                Value::Num(s.at(index(s, &self.stack[at + 1])?) as f64)
            }
            (Known::CharAt, Value::Str(s)) => {
                let i = index(s, &self.stack[at + 1])?;
                let s = s.clone();
                self.char_at(&s, i)
            }
            (Known::FromCharCode, _) => {
                let Value::Num(c) = self.stack[at + 1] else {
                    return None;
                };
                if !(0.0..256.0).contains(&c) {
                    return None;
                }
                Value::Str(self.char_str(c as u8))
            }
            _ => return None,
        };
        self.stack[base + d as usize] = v;
        Some(())
    }

    /// Call a function from Rust whose arguments are on the stack, if it has
    /// machine code.
    #[inline]
    pub(crate) fn call_quick(&mut self, f: ObjId, at: usize, argc: usize) -> Option<Res<Value>> {
        let Kind::Function(c) = &self.heap.obj(f).kind else {
            return None;
        };
        let code = c.proto.code.get()?;
        let to = code.jit.entry.get();
        if to == 0
            || code.realm != self.realm
            || crate::stack::low()
            || !self.begin(f, at, argc, 0, None)
        {
            return None;
        }
        let top = self.frames.top();
        top.flags = ENTRY;
        top.back = self.jit.land;
        Some(self.run_from(to))
    }

    /// An instruction is done, one way or another. 0: go on after it. 1: it
    /// jumped, or a function has to run whose code is at `jit.go`.
    fn done(&mut self, r: Res<Flow>, jumped: bool, frames: usize, back: usize) -> u32 {
        match r {
            Ok(Flow::Next) => {
                self.sync();
                jumped as u32
            }
            Ok(Flow::Reload) => {
                if self.frames.len() != frames + 1 || self.frames.top().flags & ENTRY != 0 {
                    return RELOAD;
                }
                let f = self.frames.top();
                let more = f.more.as_ref();
                let usual = f.flags & !CONSTRUCT == 0
                    && more.is_none_or(|m| m.co.is_none() && m.promise.is_none());
                f.back = if usual { back } else { 0 };
                let to = f.code.jit.entry.get();
                if to == 0 || back == 0 {
                    return CALLED;
                }
                self.jit.go = to;
                self.sync();
                1
            }
            Ok(Flow::Return(v)) => {
                self.jit.value = v;
                RETURNED
            }
            Err(h) => {
                self.jit.halt = Some(h);
                FAILED
            }
        }
    }

    fn long(&mut self, pc: usize, back: usize) -> u32 {
        let f = self.frames.top();
        let (base, op) = (f.base as usize, f.code.ops[pc]);
        let frames = self.frames.len();
        #[cfg(feature = "stats")]
        crate::stats::asked("long", &self.frames.top().code, pc);
        self.pc = pc;
        let mut at = pc + 1;
        let r = self.exec_slow(op, base, &mut at);
        self.done(r, at != pc + 1, frames, back)
    }

    /// Things that run nothing of the program's and need no more memory
    /// collected. `None` if it is more than that; then nothing has happened.
    fn light(&mut self, pc: usize) -> Option<()> {
        use Op::*;
        let f = self.frames.top();
        let (base, env) = (f.base as usize, f.env);
        let code = &*f.code as *const Code;
        // SAFETY: the function is under way, so its code stays.
        let code = unsafe { &*code };
        macro_rules! r {
            ($x:expr) => {
                self.stack[base + $x as usize]
            };
        }
        let op = code.ops[pc];
        #[cfg(feature = "stats")]
        crate::stats::asked("light", code, pc);
        match op {
            NewObject { d, room } => {
                let shape = self.heap.plain_shape();
                let o = self.heap.alloc_with(shape, 0, Kind::Ordinary);
                if room > 0 {
                    let slots = &mut self.heap.objs[o.0 as usize].slots;
                    slots.reserve_exact(room as usize);
                }
                r!(d) = Value::Obj(o);
            }
            NewArray { d, room } => {
                let v = Vec::with_capacity(room as usize);
                r!(d) = Value::Obj(self.heap.alloc_array(v));
            }
            Push { a, s } => {
                if let Value::Obj(o) = r!(a) {
                    let v = r!(s).clone();
                    self.heap.obj_mut(o).elems.push(v);
                }
            }
            Closure { d, k } => {
                let crate::code::Constant::Function(p) = &code.constants[k as usize] else {
                    return None;
                };
                r!(d) = Value::Obj(self.make_closure(p.clone(), EnvId(env)));
            }
            Args { d, mapped } => {
                r!(d) = Value::Obj(self.make_arguments(mapped));
            }
            PushEnv { vars, total } => {
                let env = self
                    .heap
                    .alloc_scope(EnvId(env), vars as usize, total as usize);
                self.frames.top().env = env.0;
            }
            PopEnv { n } => {
                let mut env = env;
                for _ in 0..n {
                    env = self.heap.envs[env as usize].parent;
                }
                self.frames.top().env = env;
            }
            CloneEnv => {
                let e = &self.heap.envs[env as usize];
                let (parent, vals) = (EnvId(e.parent), e.vals.clone());
                self.frames.top().env = self.heap.alloc_env(parent, vals).0;
            }
            SaveEnv { d } => r!(d) = Value::Env(EnvId(env)),
            RestoreEnv { s } => {
                if let Value::Env(e) = r!(s) {
                    self.frames.top().env = e.0;
                }
            }
            GetFields { d, class } => {
                let Value::Obj(c) = r!(class) else {
                    return None;
                };
                let Kind::Function(x) = &self.heap.obj(c).kind else {
                    return None;
                };
                r!(d) = x.fields.map_or(Value::Undefined, Value::Obj);
            }
            TypeOf { d, s } => {
                let a = self.type_of(&r!(s));
                r!(d) = Value::Str(self.heap.atoms.str(a).clone());
            }
            ToKey { d, s } => {
                let v @ (Value::Str(_) | Value::Num(_) | Value::Sym(_)) = &r!(s) else {
                    return None;
                };
                r!(d) = v.clone();
            }
            Text { d, from, n } => {
                let mut all = crate::string::JsStr::empty();
                for i in 0..n {
                    let v = r!(from + i).clone();
                    let v = self.simple_text(&v)?;
                    all = if i == 0 {
                        v
                    } else {
                        self.concat(&all, &v).ok()?
                    };
                }
                r!(d) = Value::Str(all);
            }
            ToText { d, s } => {
                let v = r!(s).clone();
                r!(d) = Value::Str(self.simple_text(&v)?);
            }
            InstanceOf { d, a, b } => {
                let Value::Obj(class) = r!(b) else {
                    return None;
                };
                let o = match r!(a) {
                    Value::Obj(o) => Some(o),
                    _ => None,
                };
                r!(d) = Value::Bool(self.quick_instance(o, class)?);
            }
            Get { d, o, ic } => {
                let start = match &r!(o) {
                    Value::Obj(o) => *o,
                    Value::Str(_) => self.heap.protos.0[P::String as usize],
                    _ => return None,
                };
                r!(d) = self.look_up(start, Key::Str(code.names[ic as usize]))?;
            }
            GetAt { d, o, k } => match (&r!(o), &r!(k)) {
                (Value::Str(s), Value::Num(i)) => {
                    let at = *i as usize;
                    if at as f64 != *i || at >= s.len() {
                        return None;
                    }
                    let s = s.clone();
                    r!(d) = self.char_at(&s, at);
                }
                (Value::Obj(o), Value::Num(i)) => {
                    let at = *i as u32;
                    let x = self.heap.obj(*o);
                    if at as f64 != *i || x.flags & (flag::EXOTIC | flag::SPARSE) != 0 {
                        return None;
                    }
                    let v = match x.elems.get(at as usize) {
                        Some(v) if !v.is_empty() => v.clone(),
                        // Not there; nor in what it inherits from?
                        _ if x.flags & flag::ARRAY != 0 && self.usual_array(*o) => Value::Undefined,
                        _ => return None,
                    };
                    r!(d) = v;
                }
                (Value::Obj(o), Value::Str(s)) => {
                    let (o, s) = (*o, s.clone());
                    let k = self.key_of(&s);
                    if !matches!(k, Key::Str(_)) {
                        return None;
                    }
                    r!(d) = self.look_up(o, k)?;
                }
                _ => return None,
            },
            SetAt { o, k, s } => {
                let (Value::Obj(id), Value::Num(i)) = (&r!(o), &r!(k)) else {
                    return None;
                };
                let (id, at) = (*id, *i as u32 as usize);
                let there = |v: &Value| !v.is_empty();
                let there = self.heap.obj(id).elems.get(at).is_some_and(there);
                let fine = at as f64 == *i && (there || self.usual_array(id));
                let v = r!(s).clone();
                let x = self.heap.obj_mut(id);
                if !fine || x.flags & (flag::SPARSE | flag::EXOTIC | flag::FROZEN) != 0 {
                    return None;
                }
                if let Some(old) = x.elems.get_mut(at) {
                    if old.is_empty() && x.flags & (flag::FIXED | flag::PROTO) != 0 {
                        return None;
                    }
                    *old = v;
                } else {
                    let odd = flag::ARRAY | flag::FIXED | flag::LENGTH_FIXED | flag::PROTO;
                    if x.flags & odd != flag::ARRAY || at > u32::MAX as usize - 1 {
                        return None;
                    }
                    if at == x.elems.len() {
                        x.elems.push(v);
                        self.heap.bytes += 16;
                    } else {
                        self.heap.put_elem(id, at as u32, v, WEC);
                    }
                }
            }
            Add { d, a, b } => {
                let (a, b) = (r!(a).clone(), r!(b).clone());
                r!(d) = self.add_simple(&a, &b)?;
            }
            AddN { d, a, v } => {
                let a = r!(a).clone();
                r!(d) = self.add_simple(&a, &Value::Num(v as f64))?;
            }
            Sub { d, a, b } => r!(d) = simple_math(Math::Sub, &r!(a), &r!(b))?,
            Mul { d, a, b } => r!(d) = simple_math(Math::Mul, &r!(a), &r!(b))?,
            Div { d, a, b } => r!(d) = simple_math(Math::Div, &r!(a), &r!(b))?,
            Mod { d, a, b } => r!(d) = simple_math(Math::Mod, &r!(a), &r!(b))?,
            BitAnd { d, a, b } => r!(d) = simple_math(Math::And, &r!(a), &r!(b))?,
            BitOr { d, a, b } => r!(d) = simple_math(Math::Or, &r!(a), &r!(b))?,
            BitXor { d, a, b } => r!(d) = simple_math(Math::Xor, &r!(a), &r!(b))?,
            Shl { d, a, b } => r!(d) = simple_math(Math::Shl, &r!(a), &r!(b))?,
            Shr { d, a, b } => r!(d) = simple_math(Math::Shr, &r!(a), &r!(b))?,
            UShr { d, a, b } => r!(d) = simple_math(Math::UShr, &r!(a), &r!(b))?,
            // `x - 1` rather than `x + 1`, which might be about text.
            AddI { d, a, v } => {
                r!(d) = Value::Num(simple_number(&r!(a))? + v as f64);
            }
            MulI { d, a, v } => {
                r!(d) = Value::Num(simple_number(&r!(a))? * v as f64);
            }
            BitAndI { d, a, v } => {
                r!(d) = simple_math(Math::And, &r!(a), &Value::Num(v as f64))?;
            }
            BitOrI { d, a, v } => {
                r!(d) = simple_math(Math::Or, &r!(a), &Value::Num(v as f64))?;
            }
            ShlI { d, a, v } => r!(d) = simple_math(Math::Shl, &r!(a), &Value::Num(v as f64))?,
            ShrI { d, a, v } => r!(d) = simple_math(Math::Shr, &r!(a), &Value::Num(v as f64))?,
            UShrI { d, a, v } => {
                r!(d) = simple_math(Math::UShr, &r!(a), &Value::Num(v as f64))?;
            }
            Lt { d, a, b } => {
                let o = simple_order(&r!(a), &r!(b))?;
                r!(d) = Value::Bool(o.is_some_and(|o| o.is_lt()));
            }
            Le { d, a, b } => {
                let o = simple_order(&r!(a), &r!(b))?;
                r!(d) = Value::Bool(o.is_some_and(|o| o.is_le()));
            }
            Gt { d, a, b } => {
                let o = simple_order(&r!(a), &r!(b))?;
                r!(d) = Value::Bool(o.is_some_and(|o| o.is_gt()));
            }
            Ge { d, a, b } => {
                let o = simple_order(&r!(a), &r!(b))?;
                r!(d) = Value::Bool(o.is_some_and(|o| o.is_ge()));
            }
            _ => return None,
        }
        Some(())
    }

    /// A property that is just a value, wherever it is inherited from.
    fn look_up(&mut self, start: ObjId, k: Key) -> Option<Value> {
        let mut at = start;
        loop {
            let x = self.heap.obj(at);
            let odd = x.flags & flag::EXOTIC != 0 && !matches!(x.kind, Kind::Str(_));
            let sized = x.flags & (flag::ARRAY | flag::EXOTIC) != 0;
            if odd || x.flags & flag::LAZY != 0 || (sized && k == Key::Str(crate::names::LENGTH)) {
                return None;
            }
            if let Some((slot, _)) = self.heap.find(at, k) {
                let v = &self.heap.obj(at).slots[slot as usize];
                return (!matches!(v, Value::Accessor(_))).then(|| v.clone());
            }
            match self.heap.proto_of(at) {
                Some(p) => at = p,
                None => return Some(Value::Undefined),
            }
        }
    }

    fn add_simple(&mut self, a: &Value, b: &Value) -> Option<Value> {
        if matches!(a, Value::Str(_)) || matches!(b, Value::Str(_)) {
            let (a, b) = (self.simple_text(a)?, self.simple_text(b)?);
            return self.concat(&a, &b).ok().map(Value::Str);
        }
        Some(Value::Num(simple_number(a)? + simple_number(b)?))
    }
    fn simple_text(&mut self, v: &Value) -> Option<crate::string::JsStr> {
        match v {
            Value::Str(s) => Some(s.clone()),
            Value::Num(_) | Value::Undefined | Value::Null | Value::Bool(_) => self.to_str(v).ok(),
            _ => None,
        }
    }
}

fn simple_math(op: Math, a: &Value, b: &Value) -> Option<Value> {
    Some(Value::Num(num_op(op, simple_number(a)?, simple_number(b)?)))
}

fn simple_number(v: &Value) -> Option<f64> {
    Some(match v {
        Value::Num(x) => *x,
        Value::Undefined => f64::NAN,
        Value::Null => 0.0,
        Value::Bool(b) => *b as u8 as f64,
        Value::Str(s) => crate::conv::string_to_number(s),
        _ => return None,
    })
}

fn simple_order(a: &Value, b: &Value) -> Option<Option<std::cmp::Ordering>> {
    if let (Value::Str(a), Value::Str(b)) = (a, b) {
        return Some(Some(a.cmp(b)));
    }
    Some(simple_number(a)?.partial_cmp(&simple_number(b)?))
}

native! {
    /// Do an instruction the way the interpreter does.
    fn long(vm: *mut Vm, pc: usize, back: usize) -> u32 {
        careful(vm, |vm| vm.long(pc, back))
    }

    /// A call, for which machine code has no short way.
    fn call(vm: *mut Vm, pc: usize, back: usize) -> u32 {
        careful(vm, |vm| {
            let f = vm.frames.top();
            let base = f.base as usize;
            if let Op::Call { d, base: b, n } = f.code.ops[pc] {
                let at = base + b as usize + 1;
                if let Value::Obj(id) = vm.stack[at - 1] {
                    if let Kind::Native(x) = &vm.heap.objs[id.0 as usize].kind {
                        let x = (x.f, x.realm);
                        let known = vm.jit.known.iter().find(|k| k.0 == id.0);
                        let known = known.map(|k| k.1);
                        if let Some(Known::Call | Known::Apply) = known {
                            let list = known == Some(Known::Apply);
                            if let Some((f, argc)) = vm.pass_on(at, n as usize, list) {
                                vm.frames.top().pc = pc as u32 + 1;
                                vm.pc = pc;
                                vm.sp = at + 1 + argc;
                                let frames = vm.frames.len();
                                let mut r = Ok(());
                                if !vm.begin(f, at, argc, d, None) {
                                    r = vm.enter(f, at, argc, None, d, 0);
                                }
                                let r = r.and_then(|_| vm.step()).map(|_| Flow::Reload);
                                return vm.done(r, false, frames, back);
                            }
                        }
                        let argc = n as usize;
                        #[cfg(feature = "stats")]
                        crate::stats::asked("native", &vm.frames.top().code, pc);
                        let f = vm.frames.top();
                        f.pc = pc as u32 + 1;
                        vm.pc = pc;
                        vm.sp = at + 1 + argc;
                        let args = Args { at, n: argc, target: None };
                        let r = vm.call_native(x, args).and_then(|v| {
                            vm.stack[base + d as usize] = v;
                            vm.sp = base + vm.frames.top().code.registers as usize;
                            vm.step()?;
                            Ok(Flow::Next)
                        });
                        return vm.done(r, false, 0, 0);
                    }
                }
            }
            vm.long(pc, back)
        })
    }

    /// Read a property that has no short way. If it has a getter, that is
    /// called.
    fn get(vm: *mut Vm, pc: usize, back: usize) -> u32 {
        careful(vm, |vm| {
            let f = vm.frames.top();
            let (base, code) = (f.base as usize, &f.code);
            let Op::Get { d, o, ic } = code.ops[pc] else {
                return vm.long(pc, back);
            };
            let k = Key::Str(code.names[ic as usize]);
            let at = base + code.registers as usize + 1;
            let this = vm.stack[base + o as usize].clone();
            match vm.getter(&this, k) {
                Ok(v) => {
                    vm.stack[base + d as usize] = v;
                    vm.done(Ok(Flow::Next), false, 0, 0)
                }
                Err(Some(f)) => {
                    vm.stack[at] = this;
                    vm.pc = pc;
                    vm.accessor(f, at, 0, d, pc, back)
                }
                Err(None) => vm.long(pc, back),
            }
        })
    }

    /// The same for writing one.
    fn set(vm: *mut Vm, pc: usize, back: usize) -> u32 {
        careful(vm, |vm| {
            let f = vm.frames.top();
            let (base, code) = (f.base as usize, &f.code);
            let Op::Set { o, s, ic } = code.ops[pc] else {
                return vm.long(pc, back);
            };
            let k = Key::Str(code.names[ic as usize]);
            let registers = code.registers as u8;
            let at = base + registers as usize + 1;
            let Value::Obj(id) = vm.stack[base + o as usize] else {
                return vm.long(pc, back);
            };
            match vm.setter(id, k) {
                Some(f) => {
                    vm.stack[at] = Value::Obj(id);
                    vm.stack[at + 1] = vm.stack[base + s as usize].clone();
                    vm.pc = pc;
                    vm.accessor(f, at, 1, registers, pc, back)
                }
                None => vm.long(pc, back),
            }
        })
    }

    /// `new`: usually a function that has made objects before.
    fn new(vm: *mut Vm, pc: usize, back: usize) -> u32 {
        careful(vm, |vm| {
            let f = vm.frames.top();
            let base = f.base as usize;
            let Op::New { d, base: b, n } = f.code.ops[pc] else {
                return vm.long(pc, back);
            };
            let at = base + b as usize + 1;
            let Value::Obj(id) = vm.stack[at - 1] else {
                return vm.long(pc, back);
            };
            let x = &vm.heap.objs[id.0 as usize];
            let Kind::Function(c) = &x.kind else {
                let known = vm.jit.known.iter().find(|k| k.0 == id.0);
                if n == 0 && known.is_some_and(|k| k.1 == Known::Array) {
                    let a = vm.heap.alloc_array(Vec::new());
                    vm.stack[base + d as usize] = Value::Obj(a);
                    let r = vm.step().map(|_| Flow::Next);
                    return vm.done(r, false, 0, 0);
                }
                return vm.long(pc, back);
            };
            let m = c.made;
            let known = m.of == x.shape
                && m.room != Made::NOT_MADE
                && matches!(x.slots[m.slot as usize], Value::Obj(p) if p.0 == m.proto);
            if !known {
                return vm.long(pc, back);
            }
            #[cfg(feature = "stats")]
            crate::stats::asked("new", &vm.frames.top().code, pc);
            let o = vm.heap.alloc_with(m.shape, 0, Kind::Ordinary);
            if m.room > 0 {
                vm.heap.objs[o.0 as usize].slots.reserve_exact(m.room as usize);
            }
            vm.stack[at] = Value::Obj(o);
            let frames = vm.frames.len();
            vm.frames.top().pc = pc as u32 + 1;
            if !vm.begin(id, at, n as usize, d, Some(id)) {
                return vm.long(pc, back);
            }
            let r = vm.step().map(|_| Flow::Reload);
            vm.done(r, false, frames, back)
        })
    }

    /// Memory or time may be used up. The function goes on at `pc`.
    fn pause(vm: *mut Vm, pc: usize) -> u32 {
        careful(vm, |vm| {
            let f = vm.frames.top();
            f.pc = pc as u32;
            let top = f.base as usize + f.code.registers as usize;
            vm.pc = pc;
            vm.sp = top;
            let r = vm.step_slow().map(|_| Flow::Next);
            vm.done(r, false, 0, 0)
        })
    }

    /// 0 if it could be done.
    fn light(vm: *mut Vm, pc: usize) -> u32 {
        (*vm).light(pc).is_none() as u32
    }

    /// More room for an object's properties.
    fn grow(o: *mut Obj) {
        (*o).slots.reserve(4);
    }

    /// What a function that is done had besides the usual.
    fn drop_more(f: *mut Frame) {
        (*f).more = None;
    }

    /// Nobody uses what is there any more.
    fn drop_value(v: *mut Value) {
        std::ptr::drop_in_place(v);
        std::ptr::write(v, Value::Undefined);
    }

    fn truthy(v: *const Value) -> u32 {
        (*v).truthy() as u32
    }

    fn same(a: *const Value, b: *const Value) -> u32 {
        (*a).same(&*b) as u32
    }

    fn to_int(v: f64) -> i32 {
        crate::conv::to_int32(v)
    }

    fn rest(a: f64, b: f64) -> f64 {
        crate::ops::modulo(a, b)
    }
}

macro_rules! math {
    ($($n:ident $k:ident |$($a:ident),*| $e:expr;)*) => {
        native! {$(
            fn $n($($a: f64),*) -> f64 { $e }
        )*}
        fn math_address(f: MathFn) -> u64 {
            match f {
                $(MathFn::$k => $n as *const () as u64,)*
            }
        }
    };
}
math! {
    m_sqrt Sqrt |x| x.sqrt();
    m_abs Abs |x| x.abs();
    m_floor Floor |x| x.floor();
    m_ceil Ceil |x| x.ceil();
    m_trunc Trunc |x| x.trunc();
    m_round Round |x| crate::builtins::math_round(x);
    m_sin Sin |x| x.sin();
    m_cos Cos |x| x.cos();
    m_tan Tan |x| x.tan();
    m_atan Atan |x| x.atan();
    m_exp Exp |x| x.exp();
    m_log Log |x| x.ln();
    m_atan2 Atan2 |x, y| x.atan2(y);
    m_pow Pow |x, y| crate::ops::power(x, y);
    m_min Min |x, y| crate::builtins::larger(x, y, false);
    m_max Max |x, y| crate::builtins::larger(x, y, true);
    m_imul Imul |x, y| {
        crate::conv::to_int32(x).wrapping_mul(crate::conv::to_int32(y)) as f64
    };
}

macro_rules! known {
    ($($n:ident $k:ident)*) => {
        native! {$(
            fn $n(vm: *mut Vm, pc: usize) -> u32 {
                (*vm).known_call(Known::$k, pc).is_none() as u32
            }
        )*}
        fn known_address(k: Known) -> u64 {
            match k {
                $(Known::$k => $n as *const () as u64,)*
                _ => unreachable!("not one that is called this way"),
            }
        }
    };
}
known! {
    k_push Push
    k_pop Pop
    k_char_code_at CharCodeAt
    k_char_at CharAt
    k_from_char_code FromCharCode
}

macro_rules! addresses {
    ($($a:ident $f:ident)*) => {$(
        fn $a() -> u64 {
            $f as *const () as u64
        }
    )*};
}
addresses! {
    long_address long
    call_address call
    get_address get
    set_address set
    new_address new
    pause_address pause
    light_address light
    drop_address drop_value
    grow_address grow
    more_address drop_more
    truthy_address truthy
    same_address same
    to_int_address to_int
    rest_address rest
}
