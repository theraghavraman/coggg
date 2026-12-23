//! Runs WebAssembly.

use super::code::*;
use super::module::{Body, Module, PAGE};
use super::num::*;
use super::simd;
use super::*;
use crate::heap::*;
use crate::vm::*;
use std::time::{Duration, Instant};

/// How far a function's registers reach. The stack always has that much, so
/// that no register has to be checked.
pub const WINDOW: usize = 1 << 16;
/// Registers for all functions that are running: 8 MB.
pub const STACK: usize = 1 << 20;
/// Most functions calling one another.
const MOST_FRAMES: usize = 200_000;
/// How many jumps back and calls go by between looks at the clock.
const TURNS: u32 = 4096;

/// A function that waits for the one it called.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pc: u32,
    base: u32,
    body: u32,
}

/// Why the fast loop stopped.
enum Why {
    Done,
    /// Time to look at the clock and at how much memory is used.
    Turn,
    /// The stack is full.
    Deep,
    Trap(Trap),
    /// Call a function object with the arguments at a register.
    Call(u64, S),
    /// An imported function, by its number.
    Import(u32, S),
    Failed(Halt),
    Throw(u32, S),
    ThrowRef(u64),
    /// Anything else, which is the instruction before `pc`.
    Slow,
}

#[inline(always)]
fn window(stack: &mut [u64], base: usize) -> &mut [u64; WINDOW] {
    (&mut stack[base..base + WINDOW])
        .try_into()
        .expect("a whole window")
}

impl Vm {
    /// Run a function of an instance, by its place in `Module::bodies`. Its
    /// arguments are in registers from `base` on, and so are its results
    /// then.
    pub(super) fn wasm_run(&mut self, inst: &Rc<Instance>, body: u32, base: usize) -> Res<()> {
        let b = inst.module.bodies[body as usize];
        if base + b.frame as usize + 1024 > STACK
            || self.wasm.frames.len() >= MOST_FRAMES
            || crate::stack::low()
        {
            return self.range_error("Maximum call stack size exceeded");
        }
        let (top, frames) = (self.wasm.top, self.wasm.frames.len());
        let r = self.wasm_exec(inst, body, base);
        self.wasm.top = top;
        self.wasm.frames.truncate(frames);
        r
    }

    fn wasm_exec(&mut self, inst: &Rc<Instance>, first: u32, base: usize) -> Res<()> {
        let module: Rc<Module> = inst.module.clone();
        let ops = &module.code[..];
        let entry = self.wasm.frames.len();
        let me = inst.me.0;
        let memory = inst.memories.borrow().first().copied();
        let mut base = base;
        let mut body = first;
        let b: &Body = &module.bodies[first as usize];
        let mut pc = b.entry as usize;
        self.wasm.stack[base + b.params as usize..base + b.locals as usize].fill(0);
        let mut turns = TURNS;

        // While the loop runs, these belong to it; everything else that
        // wants them gets them back first.
        let mut stack = std::mem::take(&mut self.wasm.stack);
        let mut mem = self.take_memory(memory);
        let mut globals = inst.globals.take();

        macro_rules! give {
            () => {{
                self.wasm.stack = stack;
                self.wasm.top = base + module.bodies[body as usize].frame as usize;
                self.give_memory(memory, mem);
                *inst.globals.borrow_mut() = globals;
            }};
        }
        macro_rules! take {
            () => {{
                stack = std::mem::take(&mut self.wasm.stack);
                mem = self.take_memory(memory);
                globals = inst.globals.take();
            }};
        }

        loop {
            let mut regs = window(&mut stack, base);
            let why = loop {
                let op = ops[pc];
                pc += 1;
                macro_rules! r {
                    ($i:expr) => {
                        regs[$i as usize]
                    };
                }
                macro_rules! put {
                    ($d:expr, $v:expr) => {{
                        let v: u64 = $v;
                        r!($d) = v;
                        continue;
                    }};
                }
                macro_rules! put32 {
                    ($d:expr, $v:expr) => {{
                        let v: u32 = $v;
                        r!($d) = v as u64;
                        continue;
                    }};
                }
                macro_rules! f32 {
                    ($i:expr) => {
                        f32::from_bits(r!($i) as u32)
                    };
                }
                macro_rules! f64 {
                    ($i:expr) => {
                        f64::from_bits(r!($i))
                    };
                }
                macro_rules! put_f32 {
                    ($d:expr, $v:expr) => {{
                        let v: f32 = $v;
                        r!($d) = v.to_bits() as u64;
                        continue;
                    }};
                }
                macro_rules! put_f64 {
                    ($d:expr, $v:expr) => {{
                        let v: f64 = $v;
                        r!($d) = v.to_bits();
                        continue;
                    }};
                }
                macro_rules! wide {
                    ($i:expr) => {
                        (r!($i) as u128) | ((r!($i as usize as u16 + 1) as u128) << 64)
                    };
                }
                macro_rules! put_wide {
                    ($d:expr, $v:expr) => {{
                        let v: u128 = $v;
                        r!($d) = v as u64;
                        r!($d + 1) = (v >> 64) as u64;
                        continue;
                    }};
                }
                macro_rules! go {
                    ($t:expr) => {{
                        let t = $t as isize;
                        pc = pc.wrapping_add_signed(t);
                        if t < 0 {
                            turns -= 1;
                            if turns == 0 {
                                break Why::Turn;
                            }
                        }
                        continue;
                    }};
                }
                macro_rules! go_if {
                    ($c:expr, $t:expr) => {{
                        if $c {
                            go!($t);
                        }
                        continue;
                    }};
                }
                macro_rules! load {
                    ($t:ty, $at:expr, |$x:ident| $e:expr) => {{
                        const N: usize = std::mem::size_of::<$t>();
                        let at = $at;
                        match mem.get(at..at.wrapping_add(N)) {
                            Some(b) => {
                                let $x = <$t>::from_le_bytes(b.try_into().expect("enough bytes"));
                                $e
                            }
                            None => break Why::Trap(Trap::Memory),
                        }
                    }};
                }
                macro_rules! store {
                    ($t:ty, $at:expr, $v:expr) => {{
                        const N: usize = std::mem::size_of::<$t>();
                        let (at, v): (usize, $t) = ($at, $v);
                        match mem.get_mut(at..at.wrapping_add(N)) {
                            Some(b) => {
                                b.copy_from_slice(&v.to_le_bytes());
                                continue;
                            }
                            None => break Why::Trap(Trap::Memory),
                        }
                    }};
                }
                macro_rules! more {
                    () => {{
                        let Op::More { x, v } = ops[pc] else {
                            unreachable!("an instruction without its second half");
                        };
                        pc += 1;
                        (x, v)
                    }};
                }
                macro_rules! enter {
                    ($b:expr, $f:expr) => {{
                        let (at, f): (S, u32) = ($b, $f);
                        let b = &module.bodies[f as usize];
                        let new = base + at as usize;
                        if new + b.frame as usize + 1024 > STACK
                            || self.wasm.frames.len() >= MOST_FRAMES
                        {
                            break Why::Deep;
                        }
                        self.wasm.frames.push(Frame {
                            pc: pc as u32,
                            base: base as u32,
                            body,
                        });
                        (base, body, pc) = (new, f, b.entry as usize);
                        regs = window(&mut stack, base);
                        if b.locals > b.params {
                            regs[b.params as usize..b.locals as usize].fill(0);
                        }
                        turns -= 1;
                        if turns == 0 {
                            break Why::Turn;
                        }
                        continue;
                    }};
                }
                macro_rules! again {
                    ($b:expr, $f:expr) => {{
                        let (at, f): (S, u32) = ($b, $f);
                        let b = &module.bodies[f as usize];
                        if base + b.frame as usize + 1024 > STACK {
                            break Why::Deep;
                        }
                        let from = at as usize;
                        regs.copy_within(from..from + b.params as usize, 0);
                        regs[b.params as usize..b.locals as usize].fill(0);
                        (body, pc) = (f, b.entry as usize);
                        turns -= 1;
                        if turns == 0 {
                            break Why::Turn;
                        }
                        continue;
                    }};
                }
                macro_rules! leave {
                    () => {{
                        if self.wasm.frames.len() == entry {
                            break Why::Done;
                        }
                        let f = self.wasm.frames.pop().expect("a frame");
                        (base, body, pc) = (f.base as usize, f.body, f.pc as usize);
                        regs = window(&mut stack, base);
                        continue;
                    }};
                }
                macro_rules! object {
                    ($s:expr) => {{
                        let v = r!($s);
                        match refs::as_object(v).map(|o| &mut self.heap.objs[o.0 as usize].kind) {
                            Some(Kind::Wasm(w)) => &mut **w,
                            _ => break Why::Trap(Trap::Null),
                        }
                    }};
                }
                match op {
                    Op::Unreachable {} => break Why::Trap(Trap::Unreachable),
                    Op::Move { d, s } => put!(d, r!(s)),
                    Op::MoveV { d, s } => put_wide!(d, wide!(s)),
                    Op::MoveMany { d, s, n } => {
                        regs.copy_within(s as usize..s as usize + n as usize, d as usize);
                        continue;
                    }
                    Op::Const { d, v } => put!(d, v as u64),
                    Op::ConstS { d, v } => put!(d, v as i64 as u64),
                    Op::ConstP { d, i } => put!(d, module.pool[i as usize]),
                    Op::ConstV { d, i } => {
                        let (x, y) = (module.pool[i as usize], module.pool[i as usize + 1]);
                        put_wide!(d, x as u128 | (y as u128) << 64)
                    }
                    Op::Select { d, a, b } => {
                        let (c, _) = more!();
                        put!(d, if r!(c) as u32 != 0 { r!(a) } else { r!(b) })
                    }
                    Op::SelectV { d, a, b } => {
                        let (c, _) = more!();
                        put_wide!(
                            d,
                            if r!(c) as u32 != 0 {
                                wide!(a)
                            } else {
                                wide!(b)
                            }
                        )
                    }

                    Op::Jump { t } => go!(t),
                    Op::BrIf { c, t } => go_if!(r!(c) != 0, t),
                    Op::BrIfNot { c, t } => go_if!(r!(c) == 0, t),
                    Op::BrTable { i, n } => {
                        pc += (r!(i) as u32).min(n) as usize;
                        continue;
                    }

                    Op::Call { base: b, f } => enter!(b, f),
                    Op::CallImport { base: b, f } => break Why::Import(f, b),
                    Op::CallBuiltin { base: b, f } => {
                        let at = b as usize;
                        match strings::run(self, f as u8, &mut regs[at..at + 3]) {
                            Ok(()) => continue,
                            Err(h) => break Why::Failed(h),
                        }
                    }
                    Op::CallIndirect { base: b, i } | Op::TailIndirect { base: b, i } => {
                        let (table, sig) = more!();
                        let t = inst.tables.borrow()[table as usize];
                        let Kind::Wasm(w) = &self.heap.objs[t.0 as usize].kind else {
                            unreachable!("not a table");
                        };
                        let WasmObj::Table(t) = &**w else {
                            unreachable!("not a table");
                        };
                        let Some(e) = t.elems.get(r!(i) as usize) else {
                            break Why::Trap(Trap::Table);
                        };
                        let fits = e.sig == sig
                            || (e.sig != u32::MAX && self.wasm.types.below(e.sig, sig));
                        if !fits {
                            break Why::Trap(if e.r == refs::NULL {
                                Trap::NullCall
                            } else {
                                Trap::Signature
                            });
                        }
                        if e.inst != me {
                            break Why::Call(e.r, b);
                        }
                        let f = e.body;
                        if let Op::TailIndirect { .. } = op {
                            again!(b, f)
                        }
                        enter!(b, f)
                    }
                    Op::CallRef { base: b, r } | Op::TailRef { base: b, r } => {
                        let _ = more!();
                        let v = r!(r);
                        if v == refs::NULL {
                            break Why::Trap(Trap::Null);
                        }
                        let e = self.element(v);
                        if e.inst != me {
                            break Why::Call(v, b);
                        }
                        if let Op::TailRef { .. } = op {
                            again!(b, e.body)
                        }
                        enter!(b, e.body)
                    }
                    Op::TailCall { base: b, f } => again!(b, f),
                    Op::Ret {} => leave!(),
                    Op::Ret1 { s } => {
                        r!(0) = r!(s);
                        leave!()
                    }
                    Op::RetMany { s, n } => {
                        regs.copy_within(s as usize..s as usize + n as usize, 0);
                        leave!()
                    }
                    Op::Throw { base: b, tag } => break Why::Throw(tag, b),
                    Op::ThrowRef { s } => break Why::ThrowRef(r!(s)),

                    Op::And { d, a, b } => put!(d, {
                        let (x, y) = (r!(a), r!(b));
                        x & y
                    }),
                    Op::Or { d, a, b } => put!(d, {
                        let (x, y) = (r!(a), r!(b));
                        x | y
                    }),
                    Op::Xor { d, a, b } => put!(d, {
                        let (x, y) = (r!(a), r!(b));
                        x ^ y
                    }),
                    Op::Eq { d, a, b } => put!(d, {
                        let (x, y) = (r!(a), r!(b));
                        (x == y) as u64
                    }),
                    Op::Ne { d, a, b } => put!(d, {
                        let (x, y) = (r!(a), r!(b));
                        (x != y) as u64
                    }),
                    Op::LtU { d, a, b } => put!(d, {
                        let (x, y) = (r!(a), r!(b));
                        (x < y) as u64
                    }),
                    Op::LeU { d, a, b } => put!(d, {
                        let (x, y) = (r!(a), r!(b));
                        (x <= y) as u64
                    }),
                    Op::Add32 { d, a, b } => put32!(d, {
                        let (x, y) = (r!(a) as u32, r!(b) as u32);
                        x.wrapping_add(y)
                    }),
                    Op::Sub32 { d, a, b } => put32!(d, {
                        let (x, y) = (r!(a) as u32, r!(b) as u32);
                        x.wrapping_sub(y)
                    }),
                    Op::Mul32 { d, a, b } => put32!(d, {
                        let (x, y) = (r!(a) as u32, r!(b) as u32);
                        x.wrapping_mul(y)
                    }),
                    Op::Shl32 { d, a, b } => put32!(d, {
                        let (x, y) = (r!(a) as u32, r!(b) as u32);
                        x.wrapping_shl(y as u32)
                    }),
                    Op::ShrS32 { d, a, b } => put32!(d, {
                        let (x, y) = (r!(a) as u32, r!(b) as u32);
                        (x as i32).wrapping_shr(y as u32) as u32
                    }),
                    Op::ShrU32 { d, a, b } => put32!(d, {
                        let (x, y) = (r!(a) as u32, r!(b) as u32);
                        x.wrapping_shr(y as u32)
                    }),
                    Op::Rotl32 { d, a, b } => put32!(d, {
                        let (x, y) = (r!(a) as u32, r!(b) as u32);
                        x.rotate_left(y as u32 & 31)
                    }),
                    Op::Rotr32 { d, a, b } => put32!(d, {
                        let (x, y) = (r!(a) as u32, r!(b) as u32);
                        x.rotate_right(y as u32 & 31)
                    }),
                    Op::LtS32 { d, a, b } => put32!(d, {
                        let (x, y) = (r!(a) as u32, r!(b) as u32);
                        ((x as i32) < (y as i32)) as u32
                    }),
                    Op::LeS32 { d, a, b } => put32!(d, {
                        let (x, y) = (r!(a) as u32, r!(b) as u32);
                        ((x as i32) <= (y as i32)) as u32
                    }),
                    Op::DivS32 { d, a, b } => {
                        let (x, y) = (r!(a) as i32, r!(b) as i32);
                        if y == 0 {
                            break Why::Trap(Trap::Divide);
                        }
                        match x.checked_div(y) {
                            Some(v) => put32!(d, v as u32),
                            None => break Why::Trap(Trap::Overflow),
                        }
                    }
                    Op::DivU32 { d, a, b } => match (r!(a) as u32).checked_div(r!(b) as u32) {
                        Some(v) => put32!(d, v),
                        None => break Why::Trap(Trap::Divide),
                    },
                    Op::RemS32 { d, a, b } => {
                        let (x, y) = (r!(a) as i32, r!(b) as i32);
                        if y == 0 {
                            break Why::Trap(Trap::Divide);
                        }
                        put32!(d, x.wrapping_rem(y) as u32)
                    }
                    Op::RemU32 { d, a, b } => match (r!(a) as u32).checked_rem(r!(b) as u32) {
                        Some(v) => put32!(d, v),
                        None => break Why::Trap(Trap::Divide),
                    },
                    Op::AddI32 { d, a, v } => put32!(d, {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        x.wrapping_add(v)
                    }),
                    Op::MulI32 { d, a, v } => put32!(d, {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        x.wrapping_mul(v)
                    }),
                    Op::AndI32 { d, a, v } => put32!(d, {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        x & v
                    }),
                    Op::OrI32 { d, a, v } => put32!(d, {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        x | v
                    }),
                    Op::XorI32 { d, a, v } => put32!(d, {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        x ^ v
                    }),
                    Op::ShlI32 { d, a, v } => put32!(d, {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        x.wrapping_shl(v as u32)
                    }),
                    Op::ShrSI32 { d, a, v } => put32!(d, {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        (x as i32).wrapping_shr(v as u32) as u32
                    }),
                    Op::ShrUI32 { d, a, v } => put32!(d, {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        x.wrapping_shr(v as u32)
                    }),
                    Op::RotlI32 { d, a, v } => put32!(d, {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        x.rotate_left(v as u32)
                    }),
                    Op::EqI32 { d, a, v } => put32!(d, {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        (x == v) as u32
                    }),
                    Op::NeI32 { d, a, v } => put32!(d, {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        (x != v) as u32
                    }),
                    Op::LtSI32 { d, a, v } => put32!(d, {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        ((x as i32) < v as i32) as u32
                    }),
                    Op::GtSI32 { d, a, v } => put32!(d, {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        (x as i32 > v as i32) as u32
                    }),
                    Op::LtUI32 { d, a, v } => put32!(d, {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        (x < v) as u32
                    }),
                    Op::GtUI32 { d, a, v } => put32!(d, {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        (x > v) as u32
                    }),
                    Op::BrEqI32 { a, v, t } => {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        go_if!(x == v, t)
                    }
                    Op::BrNeI32 { a, v, t } => {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        go_if!(x != v, t)
                    }
                    Op::BrLtSI32 { a, v, t } => {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        go_if!((x as i32) < v as i32, t)
                    }
                    Op::BrGtSI32 { a, v, t } => {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        go_if!(x as i32 > v as i32, t)
                    }
                    Op::BrLtUI32 { a, v, t } => {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        go_if!(x < v, t)
                    }
                    Op::BrGtUI32 { a, v, t } => {
                        let (x, v) = (r!(a) as u32, v as i32 as u32);
                        go_if!(x > v, t)
                    }
                    Op::BrLtS32 { a, b, t } => go_if!((r!(a) as i32) < r!(b) as i32, t),
                    Op::BrLeS32 { a, b, t } => go_if!((r!(a) as i32) <= r!(b) as i32, t),
                    Op::Add64 { d, a, b } => put!(d, {
                        let (x, y) = (r!(a), r!(b));
                        x.wrapping_add(y)
                    }),
                    Op::Sub64 { d, a, b } => put!(d, {
                        let (x, y) = (r!(a), r!(b));
                        x.wrapping_sub(y)
                    }),
                    Op::Mul64 { d, a, b } => put!(d, {
                        let (x, y) = (r!(a), r!(b));
                        x.wrapping_mul(y)
                    }),
                    Op::Shl64 { d, a, b } => put!(d, {
                        let (x, y) = (r!(a), r!(b));
                        x.wrapping_shl(y as u32)
                    }),
                    Op::ShrS64 { d, a, b } => put!(d, {
                        let (x, y) = (r!(a), r!(b));
                        (x as i64).wrapping_shr(y as u32) as u64
                    }),
                    Op::ShrU64 { d, a, b } => put!(d, {
                        let (x, y) = (r!(a), r!(b));
                        x.wrapping_shr(y as u32)
                    }),
                    Op::Rotl64 { d, a, b } => put!(d, {
                        let (x, y) = (r!(a), r!(b));
                        x.rotate_left(y as u32 & 63)
                    }),
                    Op::Rotr64 { d, a, b } => put!(d, {
                        let (x, y) = (r!(a), r!(b));
                        x.rotate_right(y as u32 & 63)
                    }),
                    Op::LtS64 { d, a, b } => put!(d, {
                        let (x, y) = (r!(a), r!(b));
                        ((x as i64) < (y as i64)) as u64
                    }),
                    Op::LeS64 { d, a, b } => put!(d, {
                        let (x, y) = (r!(a), r!(b));
                        ((x as i64) <= (y as i64)) as u64
                    }),
                    Op::DivS64 { d, a, b } => {
                        let (x, y) = (r!(a) as i64, r!(b) as i64);
                        if y == 0 {
                            break Why::Trap(Trap::Divide);
                        }
                        match x.checked_div(y) {
                            Some(v) => put!(d, v as u64),
                            None => break Why::Trap(Trap::Overflow),
                        }
                    }
                    Op::DivU64 { d, a, b } => match (r!(a) as u64).checked_div(r!(b) as u64) {
                        Some(v) => put!(d, v),
                        None => break Why::Trap(Trap::Divide),
                    },
                    Op::RemS64 { d, a, b } => {
                        let (x, y) = (r!(a) as i64, r!(b) as i64);
                        if y == 0 {
                            break Why::Trap(Trap::Divide);
                        }
                        put!(d, x.wrapping_rem(y) as u64)
                    }
                    Op::RemU64 { d, a, b } => match (r!(a) as u64).checked_rem(r!(b) as u64) {
                        Some(v) => put!(d, v),
                        None => break Why::Trap(Trap::Divide),
                    },
                    Op::AddI64 { d, a, v } => put!(d, {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        x.wrapping_add(v)
                    }),
                    Op::MulI64 { d, a, v } => put!(d, {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        x.wrapping_mul(v)
                    }),
                    Op::AndI64 { d, a, v } => put!(d, {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        x & v
                    }),
                    Op::OrI64 { d, a, v } => put!(d, {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        x | v
                    }),
                    Op::XorI64 { d, a, v } => put!(d, {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        x ^ v
                    }),
                    Op::ShlI64 { d, a, v } => put!(d, {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        x.wrapping_shl(v as u32)
                    }),
                    Op::ShrSI64 { d, a, v } => put!(d, {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        (x as i64).wrapping_shr(v as u32) as u64
                    }),
                    Op::ShrUI64 { d, a, v } => put!(d, {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        x.wrapping_shr(v as u32)
                    }),
                    Op::RotlI64 { d, a, v } => put!(d, {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        x.rotate_left(v as u32)
                    }),
                    Op::EqI64 { d, a, v } => put!(d, {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        (x == v) as u64
                    }),
                    Op::NeI64 { d, a, v } => put!(d, {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        (x != v) as u64
                    }),
                    Op::LtSI64 { d, a, v } => put!(d, {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        ((x as i64) < v as i64) as u64
                    }),
                    Op::GtSI64 { d, a, v } => put!(d, {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        (x as i64 > v as i64) as u64
                    }),
                    Op::LtUI64 { d, a, v } => put!(d, {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        (x < v) as u64
                    }),
                    Op::GtUI64 { d, a, v } => put!(d, {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        (x > v) as u64
                    }),
                    Op::BrEqI64 { a, v, t } => {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        go_if!(x == v, t)
                    }
                    Op::BrNeI64 { a, v, t } => {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        go_if!(x != v, t)
                    }
                    Op::BrLtSI64 { a, v, t } => {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        go_if!((x as i64) < v as i64, t)
                    }
                    Op::BrGtSI64 { a, v, t } => {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        go_if!(x as i64 > v as i64, t)
                    }
                    Op::BrLtUI64 { a, v, t } => {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        go_if!(x < v, t)
                    }
                    Op::BrGtUI64 { a, v, t } => {
                        let (x, v) = (r!(a) as u64, v as i64 as u64);
                        go_if!(x > v, t)
                    }
                    Op::BrLtS64 { a, b, t } => go_if!((r!(a) as i64) < r!(b) as i64, t),
                    Op::BrLeS64 { a, b, t } => go_if!((r!(a) as i64) <= r!(b) as i64, t),
                    Op::BrEq { a, b, t } => go_if!(r!(a) == r!(b), t),
                    Op::BrNe { a, b, t } => go_if!(r!(a) != r!(b), t),
                    Op::BrLtU { a, b, t } => go_if!(r!(a) < r!(b), t),
                    Op::BrLeU { a, b, t } => go_if!(r!(a) <= r!(b), t),
                    Op::AddF32 { d, a, b } => put_f32!(d, {
                        let (x, y) = (f32!(a), f32!(b));
                        x + y
                    }),
                    Op::SubF32 { d, a, b } => put_f32!(d, {
                        let (x, y) = (f32!(a), f32!(b));
                        x - y
                    }),
                    Op::MulF32 { d, a, b } => put_f32!(d, {
                        let (x, y) = (f32!(a), f32!(b));
                        x * y
                    }),
                    Op::DivF32 { d, a, b } => put_f32!(d, {
                        let (x, y) = (f32!(a), f32!(b));
                        x / y
                    }),
                    Op::MinF32 { d, a, b } => put_f32!(d, {
                        let (x, y) = (f32!(a), f32!(b));
                        min32(x, y)
                    }),
                    Op::MaxF32 { d, a, b } => put_f32!(d, {
                        let (x, y) = (f32!(a), f32!(b));
                        max32(x, y)
                    }),
                    Op::CopysignF32 { d, a, b } => put_f32!(d, {
                        let (x, y) = (f32!(a), f32!(b));
                        x.copysign(y)
                    }),
                    Op::EqF32 { d, a, b } => put!(d, (f32!(a) == f32!(b)) as u64),
                    Op::NeF32 { d, a, b } => put!(d, (f32!(a) != f32!(b)) as u64),
                    Op::LtF32 { d, a, b } => put!(d, (f32!(a) < f32!(b)) as u64),
                    Op::LeF32 { d, a, b } => put!(d, (f32!(a) <= f32!(b)) as u64),
                    Op::AbsF32 { d, s } => put_f32!(d, f32!(s).abs()),
                    Op::NegF32 { d, s } => put_f32!(d, -f32!(s)),
                    Op::SqrtF32 { d, s } => put_f32!(d, f32!(s).sqrt()),
                    Op::AddF64 { d, a, b } => put_f64!(d, {
                        let (x, y) = (f64!(a), f64!(b));
                        x + y
                    }),
                    Op::SubF64 { d, a, b } => put_f64!(d, {
                        let (x, y) = (f64!(a), f64!(b));
                        x - y
                    }),
                    Op::MulF64 { d, a, b } => put_f64!(d, {
                        let (x, y) = (f64!(a), f64!(b));
                        x * y
                    }),
                    Op::DivF64 { d, a, b } => put_f64!(d, {
                        let (x, y) = (f64!(a), f64!(b));
                        x / y
                    }),
                    Op::MinF64 { d, a, b } => put_f64!(d, {
                        let (x, y) = (f64!(a), f64!(b));
                        min64(x, y)
                    }),
                    Op::MaxF64 { d, a, b } => put_f64!(d, {
                        let (x, y) = (f64!(a), f64!(b));
                        max64(x, y)
                    }),
                    Op::CopysignF64 { d, a, b } => put_f64!(d, {
                        let (x, y) = (f64!(a), f64!(b));
                        x.copysign(y)
                    }),
                    Op::EqF64 { d, a, b } => put!(d, (f64!(a) == f64!(b)) as u64),
                    Op::NeF64 { d, a, b } => put!(d, (f64!(a) != f64!(b)) as u64),
                    Op::LtF64 { d, a, b } => put!(d, (f64!(a) < f64!(b)) as u64),
                    Op::LeF64 { d, a, b } => put!(d, (f64!(a) <= f64!(b)) as u64),
                    Op::AbsF64 { d, s } => put_f64!(d, f64!(s).abs()),
                    Op::NegF64 { d, s } => put_f64!(d, -f64!(s)),
                    Op::SqrtF64 { d, s } => put_f64!(d, f64!(s).sqrt()),
                    Op::Load8U { d, a, off } => {
                        load!(u8, r!(a) as usize + off as usize, |x| put!(d, x as u64))
                    }
                    Op::Load16U { d, a, off } => {
                        load!(u16, r!(a) as usize + off as usize, |x| put!(d, x as u64))
                    }
                    Op::Load32 { d, a, off } => {
                        load!(u32, r!(a) as usize + off as usize, |x| put!(d, x as u64))
                    }
                    Op::Load64 { d, a, off } => {
                        load!(u64, r!(a) as usize + off as usize, |x| put!(d, x))
                    }
                    Op::Load8S32 { d, a, off } => load!(
                        i8,
                        r!(a) as usize + off as usize,
                        |x| put!(d, x as i32 as u32 as u64)
                    ),
                    Op::Load16S32 { d, a, off } => load!(
                        i16,
                        r!(a) as usize + off as usize,
                        |x| put!(d, x as i32 as u32 as u64)
                    ),
                    Op::Load8S64 { d, a, off } => load!(
                        i8,
                        r!(a) as usize + off as usize,
                        |x| put!(d, x as i64 as u64)
                    ),
                    Op::Load16S64 { d, a, off } => load!(
                        i16,
                        r!(a) as usize + off as usize,
                        |x| put!(d, x as i64 as u64)
                    ),
                    Op::Load32S64 { d, a, off } => load!(
                        i32,
                        r!(a) as usize + off as usize,
                        |x| put!(d, x as i64 as u64)
                    ),
                    Op::Load8UAt { d, a, b } => load!(
                        u8,
                        (r!(a) as u32).wrapping_add(r!(b) as u32) as usize,
                        |x| put!(d, x as u64)
                    ),
                    Op::Load32At { d, a, b } => load!(
                        u32,
                        (r!(a) as u32).wrapping_add(r!(b) as u32) as usize,
                        |x| put!(d, x as u64)
                    ),
                    Op::Load64At { d, a, b } => load!(
                        u64,
                        (r!(a) as u32).wrapping_add(r!(b) as u32) as usize,
                        |x| put!(d, x)
                    ),
                    Op::Store8 { a, s, off } => {
                        store!(u8, r!(a) as usize + off as usize, r!(s) as u8)
                    }
                    Op::Store16 { a, s, off } => {
                        store!(u16, r!(a) as usize + off as usize, r!(s) as u16)
                    }
                    Op::Store32 { a, s, off } => {
                        store!(u32, r!(a) as usize + off as usize, r!(s) as u32)
                    }
                    Op::Store64 { a, s, off } => {
                        store!(u64, r!(a) as usize + off as usize, r!(s) as u64)
                    }
                    Op::Clz32 { d, s } => put!(d, (r!(s) as u32).leading_zeros() as u64),
                    Op::Ctz32 { d, s } => put!(d, (r!(s) as u32).trailing_zeros() as u64),
                    Op::Popcnt { d, s } => put!(d, r!(s).count_ones() as u64),
                    Op::Clz64 { d, s } => put!(d, r!(s).leading_zeros() as u64),
                    Op::Ctz64 { d, s } => put!(d, r!(s).trailing_zeros() as u64),
                    Op::Ext8S32 { d, s } => put32!(d, r!(s) as i8 as i32 as u32),
                    Op::Ext16S32 { d, s } => put32!(d, r!(s) as i16 as i32 as u32),
                    Op::Ext8S64 { d, s } => put!(d, r!(s) as i8 as i64 as u64),
                    Op::Ext16S64 { d, s } => put!(d, r!(s) as i16 as i64 as u64),
                    Op::Ext32S64 { d, s } => put!(d, r!(s) as i32 as i64 as u64),
                    Op::Wrap { d, s } => put!(d, r!(s) as u32 as u64),
                    Op::F64FromS32 { d, s } => put_f64!(d, r!(s) as i32 as f64),
                    Op::F64FromU32 { d, s } => put_f64!(d, r!(s) as u32 as f64),
                    Op::F32FromS32 { d, s } => put_f32!(d, r!(s) as i32 as f32),
                    Op::F32FromU32 { d, s } => put_f32!(d, r!(s) as u32 as f32),
                    Op::F32FromF64 { d, s } => put_f32!(d, quiet32(f64!(s) as f32)),
                    Op::F64FromF32 { d, s } => put_f64!(d, quiet64(f32!(s) as f64)),
                    Op::Conv { op, d, s } => match convert(op, r!(s)) {
                        Ok(v) => put!(d, v),
                        Err(t) => break Why::Trap(t),
                    },

                    Op::LoadV { d, a, off } => {
                        load!(u128, r!(a) as usize + off as usize, |x| put_wide!(d, x))
                    }
                    Op::StoreV { a, s, off } => {
                        store!(u128, r!(a) as usize + off as usize, wide!(s))
                    }
                    Op::MemorySize { d, m: 0 } => put!(d, (mem.len() / PAGE) as u64),

                    Op::GlobalGet { d, i } => put!(d, globals[i as usize]),
                    Op::GlobalSet { s, i } => {
                        globals[i as usize] = r!(s);
                        continue;
                    }
                    // Globals that others see too, such as the stack pointer
                    // of what Emscripten makes: often, so not the slow way.
                    Op::SharedGet { d, i } => {
                        let o = inst.shared.borrow()[i as usize];
                        match self.wasm(o) {
                            Some(WasmObj::Global(g)) if g.ty != Ty::V128 => put!(d, g.bits[0]),
                            _ => break Why::Slow,
                        }
                    }
                    Op::SharedSet { s, i } => {
                        let o = inst.shared.borrow()[i as usize];
                        match self.wasm_mut(o) {
                            Some(WasmObj::Global(g)) if g.ty != Ty::V128 => {
                                g.bits[0] = r!(s);
                                continue;
                            }
                            _ => break Why::Slow,
                        }
                    }
                    Op::GlobalGetV { d, i } => {
                        let (x, y) = (globals[i as usize], globals[i as usize + 1]);
                        put_wide!(d, x as u128 | (y as u128) << 64)
                    }
                    Op::GlobalSetV { s, i } => {
                        globals[i as usize] = r!(s);
                        globals[i as usize + 1] = r!(s + 1);
                        continue;
                    }
                    Op::NotNull { s } => {
                        if r!(s) == refs::NULL {
                            break Why::Trap(Trap::Null);
                        }
                        continue;
                    }
                    Op::I31 { d, s } => put!(d, refs::i31(r!(s) as u32)),
                    Op::I31Get { d, s, signed } => match refs::as_i31(r!(s)) {
                        Some(v) if signed => put32!(d, (((v << 1) as i32) >> 1) as u32),
                        Some(v) => put32!(d, v),
                        None => break Why::Trap(Trap::Null),
                    },
                    Op::StructGet { d, s, i } => {
                        let WasmObj::Struct(_, f) = object!(s) else {
                            break Why::Trap(Trap::Null);
                        };
                        put!(d, f[i as usize])
                    }
                    Op::StructSet { s, v, i } => {
                        let WasmObj::Struct(_, f) = object!(s) else {
                            break Why::Trap(Trap::Null);
                        };
                        f[i as usize] = r!(v);
                        continue;
                    }
                    Op::ArrayLen { d, s } => {
                        let WasmObj::Array(_, a) = object!(s) else {
                            break Why::Trap(Trap::Null);
                        };
                        put!(d, a.len() as u64)
                    }
                    Op::ArrayGet { d, s, i } => {
                        let WasmObj::Array(_, a) = object!(s) else {
                            break Why::Trap(Trap::Null);
                        };
                        match a.get(r!(i) as u32 as usize) {
                            Some(v) => put!(d, v as u64),
                            None => break Why::Trap(Trap::ArrayBounds),
                        }
                    }
                    Op::ArraySet { s, i, v } => {
                        let WasmObj::Array(_, a) = object!(s) else {
                            break Why::Trap(Trap::Null);
                        };
                        if a.set(r!(i) as u32 as usize, r!(v) as u128).is_none() {
                            break Why::Trap(Trap::ArrayBounds);
                        }
                        continue;
                    }
                    Op::BrCast { s, t } | Op::BrCastFail { s, t } => {
                        let Op::More { x, v } = ops[pc] else {
                            unreachable!("a cast without its type");
                        };
                        let yes = self.ref_test(r!(s), x != 0, v);
                        if yes == matches!(op, Op::BrCast { .. }) {
                            go!(t)
                        }
                        pc += 1;
                        continue;
                    }
                    Op::Test { d, s } => {
                        let (x, v) = more!();
                        put!(d, self.ref_test(r!(s), x != 0, v) as u64)
                    }
                    Op::Cast { s } => {
                        let (x, v) = more!();
                        if !self.ref_test(r!(s), x != 0, v) {
                            break Why::Trap(Trap::Cast);
                        }
                        continue;
                    }

                    Op::V1 { op, d, a } => {
                        let v = if op < 21 { r!(a) as u128 } else { wide!(a) };
                        let v = simd::v1(op, v);
                        if matches!(op, 83 | 99 | 100 | 131 | 132 | 163 | 164 | 195 | 196) {
                            put!(d, v as u64)
                        }
                        put_wide!(d, v)
                    }
                    Op::V2 { op, d, a, b } => {
                        let shift = matches!(op, 107..=109 | 139..=141 | 171..=173 | 203..=205);
                        let y = if shift { r!(b) as u128 } else { wide!(b) };
                        put_wide!(d, simd::v2(op, wide!(a), y))
                    }
                    Op::V3 { d, a, b, .. } => {
                        let (c, _) = more!();
                        put_wide!(d, simd::select(wide!(a), wide!(b), wide!(c)))
                    }
                    Op::Relaxed2 { op, d, a, b } => {
                        put_wide!(d, simd::relaxed2(op, wide!(a), wide!(b)))
                    }
                    Op::Relaxed3 { op, d, a, b } => {
                        let (c, _) = more!();
                        put_wide!(d, simd::relaxed3(op, wide!(a), wide!(b), wide!(c)))
                    }
                    Op::VLane { op, d, a, b } => {
                        let (x, _) = more!();
                        let v = simd::lane(op, wide!(a), b as u32, r!(x));
                        if matches!(op, 23 | 26 | 28 | 30 | 32 | 34) {
                            put_wide!(d, v)
                        }
                        put!(d, v as u64)
                    }
                    Op::Shuffle { d, a } => {
                        let (b, i) = more!();
                        let i = i as usize;
                        let lanes = module.pool[i] as u128 | (module.pool[i + 1] as u128) << 64;
                        put_wide!(d, simd::shuffle(wide!(a), wide!(b), lanes))
                    }
                    Op::Bulk { op: 10, a } if ops[pc].is_plain() => {
                        // `memory.copy` within the first memory.
                        let (to, from, n) = (r!(a), r!(a + 1), r!(a + 2));
                        let len = mem.len() as u64;
                        if to.saturating_add(n) > len || from.saturating_add(n) > len {
                            break Why::Trap(Trap::Memory);
                        }
                        pc += 1;
                        turns = turns.saturating_sub((n >> 14) as u32).max(1);
                        mem.copy_within(from as usize..(from + n) as usize, to as usize);
                        continue;
                    }
                    Op::Bulk { op: 11, a } if ops[pc].is_plain() => {
                        let (to, v, n) = (r!(a), r!(a + 1), r!(a + 2));
                        if to.saturating_add(n) > mem.len() as u64 {
                            break Why::Trap(Trap::Memory);
                        }
                        pc += 1;
                        turns = turns.saturating_sub((n >> 14) as u32).max(1);
                        mem[to as usize..(to + n) as usize].fill(v as u8);
                        continue;
                    }
                    _ => break Why::Slow,
                }
            };

            let r: Res<()> = match why {
                Why::Done => {
                    give!();
                    return Ok(());
                }
                Why::Turn => {
                    turns = TURNS;
                    give!();
                    let r = self.wasm_turn();
                    take!();
                    r
                }
                Why::Deep => {
                    give!();
                    let r = self.range_error("Maximum call stack size exceeded");
                    self.wasm.trap = thrown(&r);
                    take!();
                    r
                }
                Why::Trap(t) => {
                    give!();
                    let r = self.wasm_trap(t);
                    take!();
                    r
                }
                Why::Call(f, b) => {
                    give!();
                    let f = refs::as_object(f).expect("a function");
                    let r = self.wasm_invoke(f, base + b as usize);
                    take!();
                    r
                }
                Why::Import(f, b) => {
                    give!();
                    let f = inst.funcs.borrow()[f as usize].expect("an imported function");
                    let r = self.wasm_invoke(f, base + b as usize);
                    take!();
                    r
                }
                Why::Failed(h) => Err(h),
                Why::Throw(tag, b) => {
                    give!();
                    let tag = inst.tags.borrow()[tag as usize];
                    let n = self.tag_slots(tag);
                    let at = base + b as usize;
                    let values = self.wasm.stack[at..at + n].to_vec();
                    let e = self.new_exception(tag, values);
                    take!();
                    Err(Halt::Throw(Value::Obj(e)))
                }
                Why::ThrowRef(v) => match refs::as_object(v) {
                    Some(o) => Err(Halt::Throw(Value::Obj(o))),
                    None => {
                        give!();
                        let r = self.wasm_trap(Trap::Null);
                        take!();
                        r
                    }
                },
                Why::Slow => {
                    give!();
                    let op = ops[pc - 1];
                    let mut more = [(0, 0); 2];
                    for m in &mut more {
                        if let Some(Op::More { x, v }) = ops.get(pc) {
                            *m = (*x, *v);
                            pc += 1;
                        }
                    }
                    let r = self.wasm_slow(inst, op, more, base);
                    take!();
                    r
                }
            };
            let Err(h) = r else { continue };
            // Something was thrown: whoever catches it goes on.
            give!();
            let Halt::Throw(v) = h else { return Err(h) };
            if v.obj().is_some() && v.obj() == self.wasm.trap {
                return Err(Halt::Throw(v));
            }
            let mark = self.temps.len();
            let e = self.as_exception(&v);
            let tag = match self.wasm(e) {
                Some(WasmObj::Exn(x)) => x.tag,
                _ => unreachable!("not an exception"),
            };
            loop {
                let b = &module.bodies[body as usize];
                if let Some(h) = find_handler(&module, inst, b, pc as u32 - 1, tag) {
                    let values = match self.wasm(e) {
                        Some(WasmObj::Exn(x)) if matches!(h.what, Catches::Tag(_)) => {
                            x.values.clone()
                        }
                        _ => Vec::new(),
                    };
                    let at = base + h.values as usize;
                    self.wasm.stack[at..at + values.len()].copy_from_slice(&values);
                    if let Some(x) = h.exn {
                        self.wasm.stack[base + x as usize] = refs::object(e);
                    }
                    pc = h.target as usize;
                    break;
                }
                if self.wasm.frames.len() == entry {
                    let v = self.as_thrown(e);
                    self.temps.truncate(mark);
                    self.keep(&v);
                    return Err(Halt::Throw(v));
                }
                let f = self.wasm.frames.pop().expect("a frame");
                (base, body, pc) = (f.base as usize, f.body, f.pc as usize);
            }
            self.temps.truncate(mark);
            take!();
        }
    }

    fn take_memory(&mut self, m: Option<ObjId>) -> Vec<u8> {
        let Some(m) = m else { return Vec::new() };
        let buffer = match self.wasm(m) {
            Some(WasmObj::Memory(m)) => m.buffer,
            _ => return Vec::new(),
        };
        match self.buffer_mut(buffer) {
            Some(b) => std::mem::take(&mut b.data),
            None => Vec::new(),
        }
    }

    fn give_memory(&mut self, m: Option<ObjId>, data: Vec<u8>) {
        let Some(m) = m else { return };
        let buffer = match self.wasm(m) {
            Some(WasmObj::Memory(m)) => m.buffer,
            _ => return,
        };
        if let Some(b) = self.buffer_mut(buffer) {
            b.data = data;
        }
    }

    /// Look at the clock, and collect what isn't used any more.
    fn wasm_turn(&mut self) -> Res<()> {
        if self.heap.bytes > self.heap.collect_at {
            self.collect();
        }
        if let (Some(until), false) = (self.limits.until, self.limits.wasm.is_zero()) {
            // A little more time each time it is up, while there is some.
            const MORE: Duration = Duration::from_millis(500);
            if self.fuel <= TURNS && Instant::now() + MORE / 2 > until {
                let more = MORE.min(self.limits.wasm);
                self.limits.wasm -= more;
                self.limits.until = Some(until + more);
            }
        }
        self.tick(TURNS)
    }

    fn tag_slots(&self, tag: ObjId) -> usize {
        let sig = match self.wasm(tag) {
            Some(WasmObj::Tag(t)) => *t,
            _ => return 0,
        };
        let t = self.wasm.types.as_func(sig);
        t.map_or(0, |t| types::slots(&t.params) as usize)
    }

    /// The instructions that need more than registers and the first memory.
    fn wasm_slow(
        &mut self,
        inst: &Rc<Instance>,
        op: Op,
        more: [(S, u32); 2],
        base: usize,
    ) -> Res<()> {
        macro_rules! r {
            ($i:expr) => {
                self.wasm.stack[base + $i as usize]
            };
        }
        macro_rules! wide {
            ($i:expr) => {
                (r!($i) as u128) | ((r!($i as usize + 1) as u128) << 64)
            };
        }
        macro_rules! put_wide {
            ($d:expr, $v:expr) => {{
                let v: u128 = $v;
                r!($d) = v as u64;
                r!($d as usize + 1) = (v >> 64) as u64;
            }};
        }
        let [(x, v), (x2, v2)] = more;
        match op {
            Op::Mem { op, d, a } => {
                let off = inst.module.pool[v as usize];
                let size = match op {
                    0x2c | 0x2d | 0x30 | 0x31 | 0x3a | 0x3c => 1,
                    0x2e | 0x2f | 0x32 | 0x33 | 0x3b | 0x3d => 2,
                    0x29 | 0x2b | 0x37 | 0x39 => 8,
                    _ => 4,
                };
                let at = r!(a).checked_add(off);
                if op >= 0x36 {
                    let bytes = r!(d).to_le_bytes();
                    self.memory_part(inst, x, at, size)?
                        .copy_from_slice(&bytes[..size]);
                    return Ok(());
                }
                let mut b = [0; 8];
                b[..size].copy_from_slice(self.memory_part(inst, x, at, size)?);
                let v = u64::from_le_bytes(b);
                r!(d) = match op {
                    0x2c => v as i8 as i32 as u32 as u64,
                    0x2e => v as i16 as i32 as u32 as u64,
                    0x30 => v as i8 as i64 as u64,
                    0x32 => v as i16 as i64 as u64,
                    0x34 => v as i32 as i64 as u64,
                    _ => v,
                };
            }
            Op::MemV { op, d, a } => {
                let off = inst.module.pool[v as usize];
                let size = simd::size(op);
                let at = r!(a).checked_add(off);
                let old = wide!(x2);
                if op == 11 || (88..=91).contains(&op) {
                    let bytes = simd::stored(op, old, v2).to_le_bytes();
                    self.memory_part(inst, x, at, size)?
                        .copy_from_slice(&bytes[..size]);
                    return Ok(());
                }
                let mut b = [0; 16];
                b[..size].copy_from_slice(self.memory_part(inst, x, at, size)?);
                put_wide!(d, simd::loaded(op, u128::from_le_bytes(b), old, v2));
            }
            Op::Atomic { op, a } => {
                let off = inst.module.pool[v as usize];
                let at = r!(a).checked_add(off);
                let (p, q) = (r!(a + 1), r!(a + 2));
                r!(a) = self.wasm_atomic(inst, op, x, at, p, q)?;
            }
            Op::MemorySize { d, m } => {
                let m = inst.memories.borrow()[m as usize];
                r!(d) = (self.memory_len(m) / PAGE) as u64;
            }
            Op::MemoryGrow { a, m } => {
                let m = inst.memories.borrow()[m as usize];
                let wide = matches!(self.wasm(m), Some(WasmObj::Memory(m)) if m.wide);
                let mark = self.temps.len();
                let old = self.grow_memory(m, r!(a))?;
                self.temps.truncate(mark);
                r!(a) = failed(old, wide);
            }
            Op::SharedGet { d, i } => {
                let o = inst.shared.borrow()[i as usize];
                if let Some(WasmObj::Global(g)) = self.wasm(o) {
                    let (ty, bits) = (g.ty, g.bits);
                    r!(d) = bits[0];
                    if ty == Ty::V128 {
                        r!(d + 1) = bits[1];
                    }
                }
            }
            Op::SharedSet { s, i } => {
                let o = inst.shared.borrow()[i as usize];
                let bits = [r!(s), r!(s + 1)];
                if let Some(WasmObj::Global(g)) = self.wasm_mut(o) {
                    g.bits = bits;
                }
            }
            Op::AnyGlobal { d, i } => {
                let bits = self.global_of(inst, i);
                r!(d) = bits[0];
                if inst.module.globals[i as usize].0.ty == Ty::V128 {
                    r!(d + 1) = bits[1];
                }
            }
            Op::TableGet { d, i, t } => {
                let t = inst.tables.borrow()[t as usize];
                match self.wasm_table(t).elems.get(r!(i) as usize) {
                    Some(e) => r!(d) = e.r,
                    None => return self.wasm_trap(Trap::Table),
                }
            }
            Op::TableSet { i, s, t } => {
                let t = inst.tables.borrow()[t as usize];
                let e = self.element(r!(s));
                let i = r!(i) as usize;
                match self.wasm_table_mut(t).elems.get_mut(i) {
                    Some(x) => *x = e,
                    None => return self.wasm_trap(Trap::Table),
                }
            }
            Op::RefFunc { d, f } => {
                let mark = self.temps.len();
                let o = self.func_object(inst, f);
                self.temps.truncate(mark);
                r!(d) = refs::object(o);
            }
            Op::Bulk { op, a } => return self.wasm_bulk(inst, op, a, x as u32, v, base),
            Op::StructNew { a, ty } => {
                let known = &self.wasm.types.all[ty as usize];
                let n = known.size as usize;
                let at = base + a as usize;
                let mut f: Box<[u64]> = self.wasm.stack[at..at + n].into();
                if let types::Comp::Struct(all) = &known.def.comp {
                    for (t, p) in all.iter().zip(&known.places) {
                        match t.ty {
                            types::Storage::I8 => f[*p as usize] &= 0xff,
                            types::Storage::I16 => f[*p as usize] &= 0xffff,
                            _ => {}
                        }
                    }
                }
                r!(a) = self.new_wasm(WasmObj::Struct(ty, f))?;
            }
            Op::StructNewDefault { d, ty } => {
                let n = self.wasm.types.all[ty as usize].size as usize;
                r!(d) = self.new_wasm(WasmObj::Struct(ty, vec![0; n].into()))?;
            }
            Op::StructGetV { d, s, i } => {
                let v = match refs::as_object(r!(s)).and_then(|o| self.wasm(o)) {
                    Some(WasmObj::Struct(_, f)) => [f[i as usize], f[i as usize + 1]],
                    _ => return self.wasm_trap(Trap::Null),
                };
                r!(d) = v[0];
                r!(d + 1) = v[1];
            }
            Op::StructSetV { s, v, i } => {
                let bits = [r!(v), r!(v + 1)];
                match refs::as_object(r!(s)).and_then(|o| self.wasm_mut(o)) {
                    Some(WasmObj::Struct(_, f)) => {
                        f[i as usize..i as usize + 2].copy_from_slice(&bits)
                    }
                    _ => return self.wasm_trap(Trap::Null),
                }
            }
            Op::ArrayGetV { d, s, i } => {
                let k = r!(i) as u32 as usize;
                let v = match refs::as_object(r!(s)).and_then(|o| self.wasm(o)) {
                    Some(WasmObj::Array(_, a)) => a.get(k),
                    _ => return self.wasm_trap(Trap::Null),
                };
                match v {
                    Some(v) => put_wide!(d, v),
                    None => return self.wasm_trap(Trap::ArrayBounds),
                }
            }
            Op::ArraySetV { s, i, v } => {
                let (k, v) = (r!(i) as u32 as usize, wide!(v));
                let done = match refs::as_object(r!(s)).and_then(|o| self.wasm_mut(o)) {
                    Some(WasmObj::Array(_, a)) => a.set(k, v),
                    _ => return self.wasm_trap(Trap::Null),
                };
                if done.is_none() {
                    return self.wasm_trap(Trap::ArrayBounds);
                }
            }
            Op::Array { op, a } => return self.wasm_array(inst, op, a, v, v2, base),
            op => unreachable!("{op:?}"),
        }
        Ok(())
    }

    /// Part of a memory, or a trap if there is no such part.
    fn memory_part(&mut self, inst: &Instance, x: S, at: Option<u64>, n: usize) -> Res<&mut [u8]> {
        let m = inst.memories.borrow()[x as usize];
        let len = self.memory_len(m) as u64;
        let at = match at {
            Some(at) if at.checked_add(n as u64).is_some_and(|e| e <= len) => at as usize,
            _ => return self.wasm_trap(Trap::Memory),
        };
        let buffer = match self.wasm(m) {
            Some(WasmObj::Memory(m)) => m.buffer,
            _ => unreachable!("not a memory"),
        };
        match self.buffer_mut(buffer) {
            Some(b) => Ok(&mut b.data[at..at + n]),
            None => unreachable!("a memory without bytes"),
        }
    }

    /// A new object, after a collection if it is time for one. Everything
    /// that is used is in registers.
    fn new_wasm(&mut self, w: WasmObj) -> Res<u64> {
        let mark = self.temps.len();
        let o = self.wasm_object(w);
        if self.heap.bytes > self.heap.collect_at {
            self.collect();
            if self.heap.bytes > self.limits.heap {
                return self.stop("too much memory");
            }
        }
        self.temps.truncate(mark);
        Ok(refs::object(o))
    }

    fn wasm_bulk(
        &mut self,
        inst: &Rc<Instance>,
        op: u8,
        a: S,
        x: u32,
        y: u32,
        base: usize,
    ) -> Res<()> {
        let at = base + a as usize;
        let (p, q, n) = (
            self.wasm.stack[at],
            self.wasm.stack[at + 1],
            self.wasm.stack[at + 2],
        );
        let table = |i: u32| inst.tables.borrow()[i as usize];
        // Long ones count as more work.
        self.tick((n.min(1 << 32) >> 12) as u32)?;
        match op {
            8 => return self.memory_init(inst, x, y, p, q, n),
            9 => inst.dropped.borrow_mut()[y as usize] = true,
            10 => {
                let size = usize::try_from(n).unwrap_or(usize::MAX);
                self.memory_part(inst, y as S, Some(q), size)?;
                self.memory_part(inst, x as S, Some(p), size)?;
                if x == y {
                    let len = self.memory_len(inst.memories.borrow()[x as usize]);
                    let all = self.memory_part(inst, x as S, Some(0), len)?;
                    all.copy_within(q as usize..q as usize + size, p as usize);
                } else {
                    let part = self.memory_part(inst, y as S, Some(q), size)?.to_vec();
                    self.memory_part(inst, x as S, Some(p), size)?
                        .copy_from_slice(&part);
                }
            }
            11 => {
                let size = usize::try_from(n).unwrap_or(usize::MAX);
                self.memory_part(inst, x as S, Some(p), size)?.fill(q as u8);
            }
            12 => return self.table_init(inst, x, y, p, q, n),
            13 => inst.elems.borrow_mut()[y as usize] = Rc::new([]),
            14 => {
                let (to, from) = (table(x), table(y));
                let have = self.wasm_table(from).elems.len() as u64;
                let room = self.wasm_table(to).elems.len() as u64;
                if q.saturating_add(n) > have || p.saturating_add(n) > room {
                    return self.wasm_trap(Trap::Table);
                }
                let (p, q, n) = (p as usize, q as usize, n as usize);
                if to == from {
                    self.wasm_table_mut(to).elems.copy_within(q..q + n, p);
                } else {
                    let part = self.wasm_table(from).elems[q..q + n].to_vec();
                    self.wasm_table_mut(to).elems[p..p + n].copy_from_slice(&part);
                }
            }
            15 => {
                let t = table(x);
                let wide = self.wasm_table(t).wide;
                let old = self.grow_table(t, q, p);
                self.wasm.stack[at] = failed(old, wide);
            }
            16 => self.wasm.stack[at] = self.wasm_table(table(x)).elems.len() as u64,
            _ => {
                let t = table(x);
                let e = self.element(q);
                if p.saturating_add(n) > self.wasm_table(t).elems.len() as u64 {
                    return self.wasm_trap(Trap::Table);
                }
                self.wasm_table_mut(t).elems[p as usize..(p + n) as usize].fill(e);
            }
        }
        Ok(())
    }

    fn wasm_array(
        &mut self,
        inst: &Rc<Instance>,
        op: u8,
        a: S,
        ty: u32,
        k: u32,
        base: usize,
    ) -> Res<()> {
        let at = base + a as usize;
        let s = |vm: &Vm, i: usize| vm.wasm.stack[at + i];
        let field = self.wasm.types.as_array(ty).expect("an array type").ty;
        let size = field.bytes();
        let slots = field.unpacked().slots() as usize;
        let value = |vm: &Vm, i: usize| {
            s(vm, i) as u128
                | if slots == 2 {
                    (s(vm, i + 1) as u128) << 64
                } else {
                    0
                }
        };
        let count = |vm: &mut Vm, n: u64| -> Res<usize> {
            let n = n as u32 as usize;
            if n.saturating_mul(size) > 1 << 30 {
                return vm.wasm_trap(Trap::ArraySize);
            }
            vm.tick((n >> 12) as u32)?;
            vm.room_for(n * size)?;
            Ok(n)
        };
        match op {
            6 => {
                let v = value(self, 0);
                let n = count(self, s(self, slots))?;
                let items = Items::new(size, n, v);
                self.wasm.stack[at] = self.new_wasm(WasmObj::Array(ty, items))?;
            }
            7 => {
                let n = count(self, s(self, 0))?;
                let items = Items::new(size, n, 0);
                self.wasm.stack[at] = self.new_wasm(WasmObj::Array(ty, items))?;
            }
            8 => {
                let n = k as usize;
                let mut items = Items::new(size, n, 0);
                for i in 0..n {
                    items.set(i, value(self, i * slots));
                }
                self.wasm.stack[at] = self.new_wasm(WasmObj::Array(ty, items))?;
            }
            9 | 10 => {
                let from = s(self, 0) as u32 as usize;
                let n = count(self, s(self, 1))?;
                let mut items = Items::new(size, n, 0);
                self.load_items(inst, op == 9, k, from, n, size, |bytes| {
                    items.load(0, bytes)
                })?;
                if op == 10 {
                    let e = inst.elems.borrow()[k as usize].clone();
                    match e.get(from..from + n) {
                        Some(e) => items = Items::B8(e.to_vec()),
                        None => return self.wasm_trap(Trap::Elements),
                    }
                }
                self.wasm.stack[at] = self.new_wasm(WasmObj::Array(ty, items))?;
            }
            16 => {
                let (i, v) = (s(self, 1) as u32 as usize, value(self, 2));
                let n = s(self, 2 + slots) as u32 as usize;
                self.tick((n >> 12) as u32)?;
                let done = match self.array_at(s(self, 0)) {
                    Some(a) => a.fill(i, n, v),
                    None => return self.wasm_trap(Trap::Null),
                };
                if done.is_none() {
                    return self.wasm_trap(Trap::ArrayBounds);
                }
            }
            17 => {
                let (to, from) = (s(self, 0), s(self, 2));
                let (i, j) = (s(self, 1) as u32 as usize, s(self, 3) as u32 as usize);
                let n = s(self, 4) as u32 as usize;
                self.tick((n >> 12) as u32)?;
                if to == refs::NULL || from == refs::NULL {
                    return self.wasm_trap(Trap::Null);
                }
                let done = if to == from {
                    self.array_at(to).and_then(|a| a.copy_within(i, j, n))
                } else {
                    let empty = Items::B1(Vec::new());
                    let taken = self
                        .array_at(from)
                        .map(|a| std::mem::replace(a, empty))
                        .expect("an array");
                    let done = self.array_at(to).and_then(|a| a.copy(i, &taken, j, n));
                    *self.array_at(from).expect("an array") = taken;
                    done
                };
                if done.is_none() {
                    return self.wasm_trap(Trap::ArrayBounds);
                }
            }
            _ => {
                let to = s(self, 0);
                let i = s(self, 1) as u32 as usize;
                let from = s(self, 2) as u32 as usize;
                let n = s(self, 3) as u32 as usize;
                self.tick((n >> 12) as u32)?;
                let len = match self.array_at(to) {
                    Some(a) => a.len(),
                    None => return self.wasm_trap(Trap::Null),
                };
                if i + n > len {
                    return self.wasm_trap(Trap::ArrayBounds);
                }
                if op == 18 {
                    let mut bytes = Vec::new();
                    self.load_items(inst, true, k, from, n, size, |b| bytes = b.to_vec())?;
                    if let Some(a) = self.array_at(to) {
                        a.load(i, &bytes);
                    }
                } else {
                    let e = inst.elems.borrow()[k as usize].clone();
                    let Some(e) = e.get(from..from + n) else {
                        return self.wasm_trap(Trap::Elements);
                    };
                    if let Some(Items::B8(a)) = self.array_at(to) {
                        a[i..i + n].copy_from_slice(e);
                    }
                }
            }
        }
        Ok(())
    }

    fn is_shared(&self, inst: &Instance, x: S) -> bool {
        let m = inst.memories.borrow()[x as usize];
        matches!(self.wasm(m), Some(WasmObj::Memory(m)) if m.shared)
    }

    fn array_at(&mut self, r: u64) -> Option<&mut Items> {
        match self.wasm_mut(refs::as_object(r)?)? {
            WasmObj::Array(_, a) => Some(a),
            _ => None,
        }
    }

    /// Give `f` the bytes of `n` elements in a data segment.
    #[allow(clippy::too_many_arguments)]
    fn load_items(
        &mut self,
        inst: &Instance,
        data: bool,
        k: u32,
        from: usize,
        n: usize,
        size: usize,
        f: impl FnOnce(&[u8]),
    ) -> Res<()> {
        if !data {
            return Ok(());
        }
        let m = &inst.module;
        let d = &m.datas[k as usize];
        let len = if inst.dropped.borrow()[k as usize] {
            0
        } else {
            d.len
        };
        if from + n * size > len {
            return self.wasm_trap(Trap::Data);
        }
        f(&m.bytes[d.from + from..d.from + from + n * size]);
        Ok(())
    }

    /// Instructions for shared memory. There is only one thread, so nothing
    /// comes in between anyway.
    fn wasm_atomic(
        &mut self,
        inst: &Instance,
        op: u8,
        x: S,
        at: Option<u64>,
        p: u64,
        q: u64,
    ) -> Res<u64> {
        let size: usize = match op {
            0 | 1 => 4,
            2 => 8,
            _ => [4, 8, 1, 2, 1, 2, 4][(op as usize - 0x10) % 7],
        };
        let part = self.memory_part(inst, x, at, size)?;
        let mut b = [0; 8];
        b[..size].copy_from_slice(part);
        let old = u64::from_le_bytes(b);
        if at.unwrap_or(0) % size as u64 != 0 {
            return self.wasm_trap(Trap::Unaligned);
        }
        let mask = if size == 8 { !0 } else { (1 << (size * 8)) - 1 };
        let new = match op {
            0 => return Ok(0),
            // Nobody else could wake it, so it can only not begin to wait.
            1 | 2 if !self.is_shared(inst, x) => return self.wasm_trap(Trap::NotShared),
            1 | 2 if old != p => return Ok(1),
            1 | 2 if q == 0 => return Ok(2),
            1 | 2 => return self.wasm_trap(Trap::NotShared),
            0x10..=0x16 => return Ok(old),
            0x17..=0x1d => p,
            0x1e..=0x24 => old.wrapping_add(p),
            0x25..=0x2b => old.wrapping_sub(p),
            0x2c..=0x32 => old & p,
            0x33..=0x39 => old | p,
            0x3a..=0x40 => old ^ p,
            0x41..=0x47 => p,
            _ if old == p & mask => q,
            _ => old,
        } & mask;
        self.memory_part(inst, x, at, size)?
            .copy_from_slice(&new.to_le_bytes()[..size]);
        // A store gives nothing back; its register is the address.
        Ok(old)
    }
}

impl Op {
    /// The second half of an instruction that is about the first memory.
    #[inline(always)]
    fn is_plain(&self) -> bool {
        matches!(self, Op::More { x: 0, v: 0 })
    }
}

/// What growing gives: the old size, or -1.
fn failed(old: Option<u64>, wide: bool) -> u64 {
    match old {
        Some(n) => n,
        None if wide => u64::MAX,
        None => u32::MAX as u64,
    }
}

fn thrown<T>(r: &Res<T>) -> Option<ObjId> {
    match r {
        Err(Halt::Throw(v)) => v.obj(),
        _ => None,
    }
}

/// What catches an exception thrown by the instruction at `pc`.
fn find_handler(m: &Module, inst: &Instance, b: &Body, pc: u32, tag: ObjId) -> Option<Handler> {
    let mut depth = u32::MAX;
    for h in &m.handlers[b.handlers.0 as usize..b.handlers.1 as usize] {
        if pc < h.from || pc >= h.to || h.depth > depth {
            continue;
        }
        match h.what {
            Catches::Delegate(d) => depth = d,
            Catches::Tag(t) if inst.tags.borrow()[t as usize] != tag => {}
            _ => return Some(*h),
        }
    }
    None
}
