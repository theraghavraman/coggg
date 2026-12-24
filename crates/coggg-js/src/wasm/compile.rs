//! Checks the body of a WebAssembly function and translates it, in one pass.
//!
//! WebAssembly computes on a stack. Where each value on it would be is known
//! at every instruction, so it gets a register: its *home*. A value that is a
//! variable or a constant stays where it is until it has to be at home.

use super::code::*;
use super::module::*;
use super::types::*;
use std::rc::Rc;

type Tys = Rc<[Ty]>;

/// Where a value on the stack is.
#[derive(Clone, Copy, Debug)]
enum At {
    Home,
    Local(S),
    Const(u64),
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    ty: Ty,
    home: S,
    at: At,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Block,
    Loop,
    If,
    Else,
    /// The older way to catch exceptions, and its parts.
    Try,
    Catch,
    CatchAll,
    TryTable,
}

struct Ctl {
    kind: Kind,
    params: Rc<[Ty]>,
    results: Rc<[Ty]>,
    /// How many values were below it.
    height: usize,
    /// The register its results begin at.
    base: u32,
    /// The rest of it can't be reached.
    dead: bool,
    born_dead: bool,
    label: usize,
    other: usize,
    set_before: usize,
    /// Where its code begins, for exceptions, and how those are caught.
    from: u32,
    catches: Vec<Handler>,
}

#[derive(Default)]
struct Label {
    at: Option<u32>,
    uses: Vec<u32>,
}

/// The instruction that made the topmost value.
#[derive(Clone, Copy)]
struct Last {
    at: usize,
    end: usize,
    home: S,
}

struct Compiler<'a, 'b> {
    r: &'a mut Reader<'b>,
    m: &'a mut Module,
    types: &'a mut Types,
    /// Only what may be computed before the program runs is allowed.
    constant: bool,
    locals: Vec<(Ty, S)>,
    /// Variables without a value to begin with that have one now.
    set: Vec<bool>,
    set_now: Vec<u32>,
    stack: Vec<Entry>,
    ctl: Vec<Ctl>,
    top: u32,
    most: u32,
    /// How many values on the stack are variables.
    on_locals: usize,
    last: Option<Last>,
    labels: Vec<Label>,
    /// Short jumps don't reach; use long ones.
    long: bool,
    too_far: bool,
    empty: Rc<[Ty]>,
    singles: [Rc<[Ty]>; 5],
}

const NUMBERS: [Ty; 5] = [Ty::I32, Ty::I64, Ty::F32, Ty::F64, Ty::V128];

/// Check and translate a function whose type is `ty`.
pub fn function(r: &mut Reader, m: &mut Module, types: &mut Types, ty: u32) -> Read<Body> {
    let (at, code, pool, handlers) = (r.at, m.code.len(), m.pool.len(), m.handlers.len());
    for long in [false, true] {
        r.at = at;
        m.code.truncate(code);
        m.pool.truncate(pool);
        m.handlers.truncate(handlers);
        let f = types.as_func(ty).expect("a function type").clone();
        let mut c = Compiler::new(r, m, types, false, long);
        let params = slots(&f.params);
        for t in f.params.iter() {
            c.local(*t, true)?;
        }
        let mut n = f.params.len() as u32;
        for _ in 0..c.r.count(50_000, "local declarations")? {
            let many = c.r.u32()?;
            n = n.saturating_add(many);
            if n > 50_000 {
                return c.r.bad("too many locals");
            }
            let t = c.val_type()?;
            for _ in 0..many {
                c.local(t, t.has_default())?;
            }
        }
        let locals = c.top;
        c.body(f.results)?;
        if c.r.more() {
            return c.r.bad("function body size mismatch");
        }
        let (most, far) = (c.most, c.too_far);
        if far && !long {
            continue;
        }
        return Ok(Body {
            entry: code as u32,
            params,
            locals,
            frame: most,
            handlers: (handlers as u32, m.handlers.len() as u32),
        });
    }
    r.bad("function body too large")
}

/// Check a value that is computed before the program runs.
pub fn constant(r: &mut Reader, m: &mut Module, types: &mut Types, ty: Ty) -> Read<Init> {
    let at = r.at;
    // Nearly all of them are a single instruction.
    if let Some((i, t)) = simple(r, m)? {
        if types.is(t, ty) && r.peek() == Some(0x0b) {
            r.at += 1;
            return Ok(i);
        }
    }
    r.at = at;
    let entry = m.code.len() as u32;
    let mut c = Compiler::new(r, m, types, true, true);
    c.body(vec![ty].into())?;
    let frame = c.most;
    m.bodies.push(Body {
        entry,
        frame,
        ..Default::default()
    });
    Ok(Init::Run(m.bodies.len() as u32 - 1))
}

fn simple(r: &mut Reader, m: &mut Module) -> Read<Option<(Init, Ty)>> {
    Ok(Some(match r.byte()? {
        0x41 => (Init::Bits(r.signed(32)? as u32 as u64), Ty::I32),
        0x42 => (Init::Bits(r.signed(64)? as u64), Ty::I64),
        0x23 => {
            let i = r.u32()?;
            match m.globals.get(i as usize) {
                Some((g, _)) if !g.mutable && g.ty != Ty::V128 => (Init::Global(i), g.ty),
                _ => return Ok(None),
            }
        }
        0xd2 => {
            let f = r.u32()?;
            match m.func_types.get(f as usize) {
                Some(t) => {
                    let t = *t;
                    m.declared.insert(f);
                    (Init::Func(f), Ty::never_null(Heap::Type(t)))
                }
                None => return Ok(None),
            }
        }
        0xd0 => {
            let types = &m.types;
            let h = heap_type(r, &|t| types.get(t as usize).copied())?;
            (Init::Bits(0), Ty::nullable(h))
        }
        _ => return Ok(None),
    }))
}

/// What a comparison becomes when it decides where to go on.
fn branch_on(o: Op, sense: bool) -> Option<Op> {
    let t = 0;
    let o = if sense { o } else { invert(o)? };
    Some(match o {
        Op::Eq { a, b, .. } => Op::BrEq { a, b, t },
        Op::Ne { a, b, .. } => Op::BrNe { a, b, t },
        Op::LtU { a, b, .. } => Op::BrLtU { a, b, t },
        Op::LeU { a, b, .. } => Op::BrLeU { a, b, t },
        Op::LtS32 { a, b, .. } => Op::BrLtS32 { a, b, t },
        Op::LeS32 { a, b, .. } => Op::BrLeS32 { a, b, t },
        Op::LtS64 { a, b, .. } => Op::BrLtS64 { a, b, t },
        Op::LeS64 { a, b, .. } => Op::BrLeS64 { a, b, t },
        Op::EqI32 { a, v, .. } => Op::BrEqI32 { a, v, t },
        Op::NeI32 { a, v, .. } => Op::BrNeI32 { a, v, t },
        Op::LtSI32 { a, v, .. } => Op::BrLtSI32 { a, v, t },
        Op::GtSI32 { a, v, .. } => Op::BrGtSI32 { a, v, t },
        Op::LtUI32 { a, v, .. } => Op::BrLtUI32 { a, v, t },
        Op::GtUI32 { a, v, .. } => Op::BrGtUI32 { a, v, t },
        Op::EqI64 { a, v, .. } => Op::BrEqI64 { a, v, t },
        Op::NeI64 { a, v, .. } => Op::BrNeI64 { a, v, t },
        Op::LtSI64 { a, v, .. } => Op::BrLtSI64 { a, v, t },
        Op::GtSI64 { a, v, .. } => Op::BrGtSI64 { a, v, t },
        Op::LtUI64 { a, v, .. } => Op::BrLtUI64 { a, v, t },
        Op::GtUI64 { a, v, .. } => Op::BrGtUI64 { a, v, t },
        _ => return None,
    })
}

/// The comparison with the opposite answer. (Not for fractions: with
/// not-a-number both answers are no.)
fn invert(o: Op) -> Option<Op> {
    // `a < v` is false when `a > v - 1`.
    let less = |v: i16| v.checked_sub(1);
    let more = |v: i16| v.checked_add(1);
    let less_u = |v: i16| if v == 0 { None } else { v.checked_sub(1) };
    let more_u = |v: i16| if v == -1 { None } else { v.checked_add(1) };
    Some(match o {
        Op::Eq { d, a, b } => Op::Ne { d, a, b },
        Op::Ne { d, a, b } => Op::Eq { d, a, b },
        Op::LtU { d, a, b } => Op::LeU { d, a: b, b: a },
        Op::LeU { d, a, b } => Op::LtU { d, a: b, b: a },
        Op::LtS32 { d, a, b } => Op::LeS32 { d, a: b, b: a },
        Op::LeS32 { d, a, b } => Op::LtS32 { d, a: b, b: a },
        Op::LtS64 { d, a, b } => Op::LeS64 { d, a: b, b: a },
        Op::LeS64 { d, a, b } => Op::LtS64 { d, a: b, b: a },
        Op::EqI32 { d, a, v } => Op::NeI32 { d, a, v },
        Op::NeI32 { d, a, v } => Op::EqI32 { d, a, v },
        Op::LtSI32 { d, a, v } => Op::GtSI32 { d, a, v: less(v)? },
        Op::GtSI32 { d, a, v } => Op::LtSI32 { d, a, v: more(v)? },
        Op::LtUI32 { d, a, v } => Op::GtUI32 {
            d,
            a,
            v: less_u(v)?,
        },
        Op::GtUI32 { d, a, v } => Op::LtUI32 {
            d,
            a,
            v: more_u(v)?,
        },
        Op::EqI64 { d, a, v } => Op::NeI64 { d, a, v },
        Op::NeI64 { d, a, v } => Op::EqI64 { d, a, v },
        Op::LtSI64 { d, a, v } => Op::GtSI64 { d, a, v: less(v)? },
        Op::GtSI64 { d, a, v } => Op::LtSI64 { d, a, v: more(v)? },
        Op::LtUI64 { d, a, v } => Op::GtUI64 {
            d,
            a,
            v: less_u(v)?,
        },
        Op::GtUI64 { d, a, v } => Op::LtUI64 {
            d,
            a,
            v: more_u(v)?,
        },
        _ => return None,
    })
}

/// The number `v` as part of an instruction on 32 or 64 bits.
fn small(v: u64, wide: bool) -> Option<i16> {
    let v = if wide { v as i64 } else { v as i32 as i64 };
    i16::try_from(v).ok()
}

/// `a op v` for whole numbers, by the number of the 32-bit instruction.
fn with_small(op: u8, d: S, a: S, v: i16, wide: bool) -> Option<Op> {
    macro_rules! pick {
        ($x:ident, $y:ident, $v:expr) => {{
            let v = $v;
            if wide {
                Op::$y { d, a, v }
            } else {
                Op::$x { d, a, v }
            }
        }};
    }
    let less_u = if v == 0 { None } else { v.checked_sub(1) };
    let more_u = if v == -1 { None } else { v.checked_add(1) };
    let bits = if wide { 63 } else { 31 };
    Some(match op {
        0x46 => pick!(EqI32, EqI64, v),
        0x47 => pick!(NeI32, NeI64, v),
        0x48 => pick!(LtSI32, LtSI64, v),
        0x49 => pick!(LtUI32, LtUI64, v),
        0x4a => pick!(GtSI32, GtSI64, v),
        0x4b => pick!(GtUI32, GtUI64, v),
        0x4c => pick!(LtSI32, LtSI64, v.checked_add(1)?),
        0x4d => pick!(LtUI32, LtUI64, more_u?),
        0x4e => pick!(GtSI32, GtSI64, v.checked_sub(1)?),
        0x4f => pick!(GtUI32, GtUI64, less_u?),
        0x6a => pick!(AddI32, AddI64, v),
        0x6b => pick!(AddI32, AddI64, v.checked_neg()?),
        0x6c => pick!(MulI32, MulI64, v),
        0x71 => pick!(AndI32, AndI64, v),
        0x72 => pick!(OrI32, OrI64, v),
        0x73 => pick!(XorI32, XorI64, v),
        0x74 => pick!(ShlI32, ShlI64, v & bits),
        0x75 => pick!(ShrSI32, ShrSI64, v & bits),
        0x76 => pick!(ShrUI32, ShrUI64, v & bits),
        0x77 => pick!(RotlI32, RotlI64, v & bits),
        0x78 => pick!(RotlI32, RotlI64, (bits + 1 - (v & bits)) & bits),
        _ => return None,
    })
}

/// `a op b` for whole numbers, by the number of the 32-bit instruction.
fn whole(op: u8, d: S, a: S, b: S, wide: bool) -> Op {
    macro_rules! pick {
        ($x:ident, $y:ident) => {
            if wide {
                Op::$y { d, a, b }
            } else {
                Op::$x { d, a, b }
            }
        };
        (- $x:ident, $y:ident) => {
            if wide {
                Op::$y { d, a: b, b: a }
            } else {
                Op::$x { d, a: b, b: a }
            }
        };
    }
    match op {
        0x46 => Op::Eq { d, a, b },
        0x47 => Op::Ne { d, a, b },
        0x48 => pick!(LtS32, LtS64),
        0x49 => Op::LtU { d, a, b },
        0x4a => pick!(-LtS32, LtS64),
        0x4b => Op::LtU { d, a: b, b: a },
        0x4c => pick!(LeS32, LeS64),
        0x4d => Op::LeU { d, a, b },
        0x4e => pick!(-LeS32, LeS64),
        0x4f => Op::LeU { d, a: b, b: a },
        0x6a => pick!(Add32, Add64),
        0x6b => pick!(Sub32, Sub64),
        0x6c => pick!(Mul32, Mul64),
        0x6d => pick!(DivS32, DivS64),
        0x6e => pick!(DivU32, DivU64),
        0x6f => pick!(RemS32, RemS64),
        0x70 => pick!(RemU32, RemU64),
        0x71 => Op::And { d, a, b },
        0x72 => Op::Or { d, a, b },
        0x73 => Op::Xor { d, a, b },
        0x74 => pick!(Shl32, Shl64),
        0x75 => pick!(ShrS32, ShrS64),
        0x76 => pick!(ShrU32, ShrU64),
        0x77 => pick!(Rotl32, Rotl64),
        _ => pick!(Rotr32, Rotr64),
    }
}

/// `a op b` for fractions, by the number of the 32-bit instruction.
fn fraction(op: u8, d: S, a: S, b: S, wide: bool) -> Op {
    macro_rules! pick {
        ($x:ident, $y:ident, $a:ident, $b:ident) => {
            if wide {
                Op::$y { d, a: $a, b: $b }
            } else {
                Op::$x { d, a: $a, b: $b }
            }
        };
    }
    match op {
        0x5b => pick!(EqF32, EqF64, a, b),
        0x5c => pick!(NeF32, NeF64, a, b),
        0x5d => pick!(LtF32, LtF64, a, b),
        0x5e => pick!(LtF32, LtF64, b, a),
        0x5f => pick!(LeF32, LeF64, a, b),
        0x60 => pick!(LeF32, LeF64, b, a),
        0x92 => pick!(AddF32, AddF64, a, b),
        0x93 => pick!(SubF32, SubF64, a, b),
        0x94 => pick!(MulF32, MulF64, a, b),
        0x95 => pick!(DivF32, DivF64, a, b),
        0x96 => pick!(MinF32, MinF64, a, b),
        0x97 => pick!(MaxF32, MaxF64, a, b),
        _ => pick!(CopysignF32, CopysignF64, a, b),
    }
}

impl<'a, 'b> Compiler<'a, 'b> {
    fn new(
        r: &'a mut Reader<'b>,
        m: &'a mut Module,
        types: &'a mut Types,
        constant: bool,
        long: bool,
    ) -> Self {
        Compiler {
            r,
            m,
            types,
            constant,
            locals: Vec::new(),
            set: Vec::new(),
            set_now: Vec::new(),
            stack: Vec::new(),
            ctl: Vec::new(),
            top: 0,
            most: 0,
            on_locals: 0,
            last: None,
            labels: Vec::new(),
            long,
            too_far: false,
            empty: Rc::new([]),
            singles: NUMBERS.map(|t| vec![t].into()),
        }
    }

    fn local(&mut self, t: Ty, set: bool) -> Read<()> {
        let r = self.top;
        self.top += t.slots();
        if self.top > MOST_REGISTERS {
            return self.r.bad("too many locals");
        }
        self.most = self.most.max(self.top);
        self.locals.push((t, r as S));
        self.set.push(set);
        Ok(())
    }

    fn body(&mut self, results: Rc<[Ty]>) -> Read<()> {
        let none = self.empty.clone();
        self.enter(Kind::Block, none, results);
        while !self.ctl.is_empty() {
            self.instruction()?;
            if self.top + 2 > MOST_REGISTERS {
                return self.r.bad("function too complicated: too many values");
            }
        }
        Ok(())
    }

    // ---- types ----

    fn val_type(&mut self) -> Read<Ty> {
        let types = &self.m.types;
        val_type(self.r, &|t| types.get(t as usize).copied())
    }
    fn heap_type(&mut self) -> Read<Heap> {
        let types = &self.m.types;
        heap_type(self.r, &|t| types.get(t as usize).copied())
    }
    /// The number of a type of the module.
    fn type_index(&mut self) -> Read<u32> {
        let t = self.r.u32()?;
        match self.m.types.get(t as usize) {
            Some(t) => Ok(*t),
            None => self.r.bad(format!("unknown type {t}")),
        }
    }
    fn func_index(&mut self) -> Read<(u32, FuncType)> {
        let t = self.type_index()?;
        match self.types.as_func(t) {
            Some(f) => Ok((t, f.clone())),
            None => self.r.bad("type mismatch: not a function type"),
        }
    }
    fn struct_index(&mut self) -> Read<(u32, Rc<[Field]>)> {
        let t = self.type_index()?;
        match self.types.as_struct(t) {
            Some(f) => Ok((t, f.clone())),
            None => self.r.bad("type mismatch: not a struct type"),
        }
    }
    fn array_index(&mut self) -> Read<(u32, Field)> {
        let t = self.type_index()?;
        match self.types.as_array(t) {
            Some(f) => Ok((t, f)),
            None => self.r.bad("type mismatch: not an array type"),
        }
    }

    fn block_type(&mut self) -> Read<(Tys, Tys)> {
        let none = self.empty.clone();
        match self.r.peek() {
            Some(0x40) => {
                self.r.at += 1;
                Ok((none.clone(), none))
            }
            Some(0x7b..=0x7f) => {
                let b = self.r.byte()?;
                Ok((none, self.singles[(0x7f - b) as usize].clone()))
            }
            Some(0x40..=0x7f) => {
                let t = self.val_type()?;
                Ok((none, vec![t].into()))
            }
            _ => {
                let i = self.r.signed(33)?;
                let t = self.m.types.get(i as usize);
                match t.and_then(|t| self.types.as_func(*t)) {
                    Some(f) => Ok((f.params.clone(), f.results.clone())),
                    None => self.r.bad(format!("unknown type {i}")),
                }
            }
        }
    }

    /// How a heap type is written in an instruction.
    fn heap_code(h: Heap) -> u32 {
        match h {
            Heap::Type(t) => t,
            Heap::Func => PLAIN,
            Heap::NoFunc => PLAIN | 1,
            Heap::Extern => PLAIN | 2,
            Heap::NoExtern => PLAIN | 3,
            Heap::Any => PLAIN | 4,
            Heap::Eq => PLAIN | 5,
            Heap::I31 => PLAIN | 6,
            Heap::Struct => PLAIN | 7,
            Heap::Array => PLAIN | 8,
            Heap::None => PLAIN | 9,
            Heap::Exn => PLAIN | 10,
            Heap::NoExn | Heap::Bottom => PLAIN | 11,
        }
    }

    // ---- the stack ----

    /// Whether code is made: it can be reached.
    fn live(&self) -> bool {
        !self.ctl.last().is_some_and(|c| c.dead || c.born_dead)
    }

    /// Whether the values on the stack are known. In what follows a jump they
    /// can be anything, but not in a block that begins there.
    fn strict(&self) -> bool {
        !self.ctl.last().is_some_and(|c| c.dead)
    }

    /// A new value; the register it goes to.
    fn push(&mut self, ty: Ty) -> S {
        let home = self.top as S;
        self.push_at(ty, At::Home);
        home
    }

    fn push_at(&mut self, ty: Ty, at: At) {
        let home = self.top as S;
        self.top += ty.slots();
        self.most = self.most.max(self.top);
        self.on_locals += matches!(at, At::Local(_)) as usize;
        self.stack.push(Entry { ty, home, at });
    }

    fn pop_any(&mut self) -> Read<Entry> {
        let c = self.ctl.last().expect("a block");
        if self.stack.len() == c.height {
            if c.dead {
                return Ok(Entry {
                    ty: Ty::Bottom,
                    home: self.top as S,
                    at: At::Home,
                });
            }
            return self.r.bad("type mismatch: nothing on the stack");
        }
        let e = self.stack.pop().expect("a value");
        self.on_locals -= matches!(e.at, At::Local(_)) as usize;
        self.top = e.home as u32;
        Ok(e)
    }

    fn pop(&mut self, want: Ty) -> Read<Entry> {
        let e = self.pop_any()?;
        if e.ty != want && !self.types.is(e.ty, want) {
            let (a, b) = (self.types.show(want), self.types.show(e.ty));
            return self.r.bad(format!("type mismatch: expected {a}, got {b}"));
        }
        Ok(e)
    }

    /// Any reference, and what it refers to.
    fn pop_ref(&mut self) -> Read<(Entry, Heap)> {
        let e = self.pop_any()?;
        match e.ty {
            Ty::Ref(r) => Ok((e, r.heap)),
            Ty::Bottom => Ok((e, Heap::Bottom)),
            _ => self.r.bad("type mismatch: expected a reference"),
        }
    }

    fn pop_all(&mut self, want: &[Ty]) -> Read<()> {
        for t in want.iter().rev() {
            self.pop(*t)?;
        }
        Ok(())
    }

    fn push_all(&mut self, all: &[Ty]) {
        for t in all {
            self.push(*t);
        }
    }

    /// Check that the topmost values have these types, and leave them.
    fn expect(&mut self, want: &[Ty]) -> Read<()> {
        let height = self.ctl.last().expect("a block").height;
        let have = self.stack.len() - height;
        for (i, t) in want.iter().rev().enumerate() {
            if i < have {
                let at = self.stack.len() - 1 - i;
                let e = self.stack[at].ty;
                if !self.types.is(e, *t) {
                    let (a, b) = (self.types.show(*t), self.types.show(e));
                    return self.r.bad(format!("type mismatch: expected {a}, got {b}"));
                }
            } else if self.strict() {
                return self.r.bad("type mismatch: nothing on the stack");
            }
        }
        // In code that can't be reached, values appear as they are needed.
        if have < want.len() {
            self.pop_all(&want[want.len() - have..])?;
            self.push_all(want);
        }
        let from = self.stack.len() - want.len();
        for (e, t) in self.stack[from..].iter_mut().zip(want) {
            e.ty = *t;
        }
        Ok(())
    }

    // ---- code ----

    fn emit(&mut self, o: Op) {
        if self.live() {
            self.m.code.push(o);
        }
    }

    fn here(&self) -> u32 {
        self.m.code.len() as u32
    }

    /// An instruction that makes a value of type `ty`.
    fn make(&mut self, ty: Ty, o: impl FnOnce(S) -> Op) {
        let d = self.push(ty);
        self.made(d, o(d), None);
    }

    fn made(&mut self, d: S, o: Op, more: Option<Op>) {
        if !self.live() {
            return;
        }
        let at = self.m.code.len();
        self.m.code.push(o);
        self.m.code.extend(more);
        self.last = Some(Last {
            at,
            end: self.m.code.len(),
            home: d,
        });
    }

    /// The instruction that made `e`, if it was the last one.
    fn maker(&self, e: &Entry) -> Option<usize> {
        let l = self.last?;
        let fits = l.end == self.m.code.len() && l.home == e.home && matches!(e.at, At::Home);
        (fits && self.live()).then_some(l.at)
    }

    fn put_const(&mut self, d: S, v: u64) {
        let o = if v <= u32::MAX as u64 {
            Op::Const { d, v: v as u32 }
        } else if v as i64 as i32 as i64 == v as i64 {
            Op::ConstS { d, v: v as i32 }
        } else {
            Op::ConstP {
                d,
                i: self.pooled(v),
            }
        };
        self.emit(o);
    }

    fn pooled(&mut self, v: u64) -> u32 {
        if self.live() {
            self.m.pool.push(v);
        }
        self.m.pool.len().saturating_sub(1) as u32
    }

    /// The register a value is in.
    fn reg(&mut self, e: &Entry) -> S {
        match e.at {
            At::Home => e.home,
            At::Local(r) => r,
            At::Const(v) => {
                self.put_const(e.home, v);
                e.home
            }
        }
    }

    /// Bring a value into a register.
    fn bring(&mut self, e: &Entry, d: S) {
        match e.at {
            At::Const(v) => self.put_const(d, v),
            At::Home if e.home == d => {}
            _ => {
                let s = self.reg(e);
                if e.ty == Ty::V128 {
                    self.emit(Op::MoveV { d, s });
                } else {
                    self.emit(Op::Move { d, s });
                }
            }
        }
    }

    /// Bring the topmost `n` values home; the register of the first.
    fn settle(&mut self, n: usize) -> S {
        let from = self.stack.len().saturating_sub(n);
        for i in from..self.stack.len() {
            let e = self.stack[i];
            self.bring(&e, e.home);
            self.on_locals -= matches!(e.at, At::Local(_)) as usize;
            self.stack[i].at = At::Home;
        }
        self.stack.get(from).map_or(self.top as S, |e| e.home)
    }

    /// Bring everything home that is a variable, or only that variable.
    fn save(&mut self, only: Option<S>) {
        if self.on_locals == 0 {
            return;
        }
        for i in (0..self.stack.len()).rev() {
            let e = self.stack[i];
            if let At::Local(r) = e.at {
                if only.is_none_or(|o| o == r) {
                    self.bring(&e, e.home);
                    self.stack[i].at = At::Home;
                    self.on_locals -= 1;
                }
            }
        }
    }

    // ---- labels ----

    fn label(&mut self) -> usize {
        self.labels.push(Label::default());
        self.labels.len() - 1
    }

    fn bind(&mut self, l: usize) {
        let at = self.here();
        self.labels[l].at = Some(at);
        self.last = None;
        for u in std::mem::take(&mut self.labels[l].uses) {
            self.patch(u, at);
        }
    }

    fn patch(&mut self, u: u32, to: u32) {
        let by = to as i64 - (u as i64 + 1);
        use Op::*;
        match &mut self.m.code[u as usize] {
            Jump { t }
            | BrIf { t, .. }
            | BrIfNot { t, .. }
            | BrCast { t, .. }
            | BrCastFail { t, .. } => *t = by as i32,
            BrEq { t, .. }
            | BrNe { t, .. }
            | BrLtU { t, .. }
            | BrLeU { t, .. }
            | BrLtS32 { t, .. }
            | BrLeS32 { t, .. }
            | BrLtS64 { t, .. }
            | BrLeS64 { t, .. }
            | BrEqI32 { t, .. }
            | BrNeI32 { t, .. }
            | BrLtSI32 { t, .. }
            | BrGtSI32 { t, .. }
            | BrLtUI32 { t, .. }
            | BrGtUI32 { t, .. }
            | BrEqI64 { t, .. }
            | BrNeI64 { t, .. }
            | BrLtSI64 { t, .. }
            | BrGtSI64 { t, .. }
            | BrLtUI64 { t, .. }
            | BrGtUI64 { t, .. } => match i16::try_from(by) {
                Ok(by) => *t = by,
                Err(_) => self.too_far = true,
            },
            o => unreachable!("not a jump: {o:?}"),
        }
    }

    /// A jump to a label, wherever that will be.
    fn go(&mut self, o: Op, l: usize) {
        if !self.live() {
            return;
        }
        let u = self.here();
        self.m.code.push(o);
        match self.labels[l].at {
            Some(at) => self.patch(u, at),
            None => self.labels[l].uses.push(u),
        }
    }

    /// Go to a label if a value is not zero, or if it is.
    fn go_if(&mut self, e: &Entry, sense: bool, l: usize) {
        if !self.live() {
            return;
        }
        if let (Some(at), false) = (self.maker(e), self.long) {
            if let Some(o) = branch_on(self.m.code[at], sense) {
                self.m.code.truncate(at);
                self.last = None;
                return self.go(o, l);
            }
        }
        let c = self.reg(e);
        let t = 0;
        self.go(
            if sense {
                Op::BrIf { c, t }
            } else {
                Op::BrIfNot { c, t }
            },
            l,
        );
    }

    // ---- blocks ----

    /// Begin a block. Its parameters were taken from the stack.
    fn enter(&mut self, kind: Kind, params: Rc<[Ty]>, results: Rc<[Ty]>) {
        let label = self.label();
        let other = self.label();
        let born_dead = !self.live();
        self.ctl.push(Ctl {
            kind,
            height: self.stack.len(),
            base: self.top,
            dead: false,
            born_dead,
            label,
            other,
            set_before: self.set_now.len(),
            from: self.here(),
            catches: Vec::new(),
            params: params.clone(),
            results,
        });
        self.push_all(&params);
    }

    /// The types a block's parameters have, which are brought home.
    fn begin(&mut self, kind: Kind) -> Read<()> {
        let (params, results) = self.block_type()?;
        self.expect(&params)?;
        self.save(None);
        self.settle(params.len());
        self.pop_all(&params)?;
        self.enter(kind, params, results);
        if kind == Kind::Loop {
            let l = self.ctl.last().expect("a block").label;
            self.bind(l);
        }
        Ok(())
    }

    /// The results of a block, at its end: they must be all there is.
    fn finish(&mut self) -> Read<()> {
        let c = self.ctl.last().expect("a block");
        let (results, height) = (c.results.clone(), c.height);
        self.expect(&results)?;
        if self.stack.len() != height + results.len() {
            return self
                .r
                .bad("type mismatch: values remaining on the stack at the end of a block");
        }
        Ok(())
    }

    fn kill(&mut self) {
        let c = self.ctl.last_mut().expect("a block");
        c.dead = true;
        let height = c.height;
        while self.stack.len() > height {
            let e = self.stack.pop().expect("a value");
            self.on_locals -= matches!(e.at, At::Local(_)) as usize;
            self.top = e.home as u32;
        }
    }

    /// Bring the topmost `n` values to where a block's results go.
    fn deliver(&mut self, n: usize, base: u32) {
        let from = self.stack.len() - n;
        let mut d = base;
        // A block's results are never above where the values are now, so in
        // rising order nothing is overwritten that is still needed.
        for i in from..self.stack.len() {
            let e = self.stack[i];
            self.bring(&e, d as S);
            d += e.ty.slots();
        }
    }

    fn delivered(&self, n: usize, base: u32) -> bool {
        let from = self.stack.len() - n;
        let mut d = base;
        self.stack[from..].iter().all(|e| {
            let here = matches!(e.at, At::Home) && e.home as u32 == d;
            d += e.ty.slots();
            here
        })
    }

    fn label_types(&self, i: usize) -> Rc<[Ty]> {
        let c = &self.ctl[i];
        if c.kind == Kind::Loop {
            c.params.clone()
        } else {
            c.results.clone()
        }
    }

    /// Which block a label means.
    fn target(&mut self) -> Read<usize> {
        let l = self.r.u32()? as usize;
        if l >= self.ctl.len() {
            return self.r.bad(format!("unknown label {l}"));
        }
        Ok(self.ctl.len() - 1 - l)
    }

    /// Leave for a block with the topmost `n` values.
    fn leave(&mut self, to: usize, n: usize) {
        if !self.live() {
            return;
        }
        if to == 0 {
            return self.give_back(n);
        }
        let (base, label) = (self.ctl[to].base, self.ctl[to].label);
        self.deliver(n, base);
        self.go(Op::Jump { t: 0 }, label);
    }

    /// Return from the function with the topmost `n` values.
    fn give_back(&mut self, n: usize) {
        if !self.live() {
            return;
        }
        let from = self.stack.len() - n;
        let total: u32 = self.stack[from..].iter().map(|e| e.ty.slots()).sum();
        match total {
            0 => self.emit(Op::Ret {}),
            1 => {
                let e = self.stack[from];
                let s = self.reg(&e);
                self.emit(Op::Ret1 { s });
            }
            _ => {
                // The results may lie over the variables.
                let places: Vec<Entry> = self.stack[from..].to_vec();
                for e in &places {
                    self.bring(e, e.home);
                }
                self.emit(Op::RetMany {
                    s: places[0].home,
                    n: total as S,
                });
            }
        }
    }

    /// Leave for a block if a value says so.
    fn leave_if(&mut self, e: &Entry, sense: bool, to: usize, n: usize) {
        if !self.live() {
            return;
        }
        let (base, label) = (self.ctl[to].base, self.ctl[to].label);
        if to != 0 && self.delivered(n, base) {
            return self.go_if(e, sense, label);
        }
        let on = self.label();
        self.go_if(e, !sense, on);
        self.leave(to, n);
        self.bind(on);
    }

    fn end(&mut self) -> Read<()> {
        self.finish()?;
        let n = self.ctl.last().expect("a block").results.len();
        let c = self.ctl.last().expect("a block");
        let (kind, base) = (c.kind, c.base);
        if kind == Kind::If && !self.types.are(&c.params.clone(), &c.results.clone()) {
            return self
                .r
                .bad("type mismatch: an if without else must keep its values");
        }
        if self.ctl.len() == 1 {
            self.give_back(n);
        } else {
            self.deliver(n, base);
        }
        let to = self.here();
        let c = self.ctl.pop().expect("a block");
        self.close(c, to);
        Ok(())
    }

    /// A block has ended; its results are at home.
    fn close(&mut self, mut c: Ctl, to: u32) {
        // What was caught has a hidden place.
        let hidden = matches!(c.kind, Kind::Catch | Kind::CatchAll) as usize;
        while self.stack.len() > c.height - hidden {
            let e = self.stack.pop().expect("a value");
            self.on_locals -= matches!(e.at, At::Local(_)) as usize;
        }
        self.top = c.base;
        for i in self.set_now.drain(c.set_before..) {
            self.set[i as usize] = false;
        }
        if !c.born_dead {
            if c.kind == Kind::TryTable && to > c.from {
                for mut h in c.catches.drain(..) {
                    h.to = to;
                    self.m.handlers.push(h);
                }
            }
            if c.kind == Kind::If {
                self.bind(c.other);
            }
            if c.kind != Kind::Loop {
                self.bind(c.label);
            } else {
                self.last = None;
            }
        }
        if !self.ctl.is_empty() {
            self.push_all(&c.results);
        }
    }

    fn otherwise(&mut self) -> Read<()> {
        if self.ctl.last().is_none_or(|c| c.kind != Kind::If) {
            return self.r.bad("else found outside of an if");
        }
        self.finish()?;
        let i = self.ctl.len() - 1;
        self.part(i);
        let c = &mut self.ctl[i];
        c.kind = Kind::Else;
        let (other, params) = (c.other, c.params.clone());
        if !c.born_dead {
            self.bind(other);
        }
        self.push_all(&params);
        Ok(())
    }

    /// One part of a block has ended and another begins.
    fn part(&mut self, i: usize) {
        let n = self.ctl[i].results.len();
        let (base, label) = (self.ctl[i].base, self.ctl[i].label);
        self.deliver(n, base);
        self.go(Op::Jump { t: 0 }, label);
        self.kill();
        self.top = base;
        let c = &mut self.ctl[i];
        c.dead = false;
        let from = c.set_before;
        for i in self.set_now.drain(from..) {
            self.set[i as usize] = false;
        }
    }

    // ---- exceptions ----

    /// A module uses the older instructions for exceptions or the newer ones.
    fn exceptions(&mut self, older: bool) -> Read<()> {
        if *self.m.older_exceptions.get_or_insert(older) != older {
            return self
                .r
                .bad("module uses a mix of legacy and new exception handling instructions");
        }
        Ok(())
    }

    fn tag_types(&mut self) -> Read<(u32, Rc<[Ty]>)> {
        let t = self.r.u32()?;
        match self.m.tags.get(t as usize) {
            Some(x) => Ok((
                t,
                self.types.as_func(*x).expect("a function").params.clone(),
            )),
            None => self.r.bad(format!("unknown tag {t}")),
        }
    }

    fn try_table(&mut self) -> Read<()> {
        let (params, results) = self.block_type()?;
        self.expect(&params)?;
        self.save(None);
        self.settle(params.len());
        self.pop_all(&params)?;
        // What catches comes first; each part passes its values on.
        let over = self.label();
        self.go(Op::Jump { t: 0 }, over);
        let mut catches = Vec::new();
        for _ in 0..self.r.count(10_000, "catch clauses")? {
            let kind = self.r.byte()?;
            let (what, mut types) = match kind {
                0 | 1 => {
                    let (t, p) = self.tag_types()?;
                    (Catches::Tag(t), p.to_vec())
                }
                2 | 3 => (Catches::All, Vec::new()),
                _ => return self.r.bad("malformed catch clause"),
            };
            let place = self.top;
            let mut exn = None;
            if kind & 1 != 0 {
                exn = Some((place + slots(&types)) as S);
                types.push(Ty::never_null(Heap::Exn));
            }
            let to = self.target()?;
            let want = self.label_types(to);
            if !self.types.are(&types, &want) {
                return self.r.bad("type mismatch: a catch clause and its label");
            }
            let target = self.here();
            self.last = None;
            self.push_all(&types);
            self.leave(to, types.len());
            self.pop_all(&types)?;
            catches.push(Handler {
                from: 0,
                to: 0,
                depth: self.ctl.len() as u32,
                what,
                target,
                values: place as S,
                exn,
            });
        }
        if self.live() {
            self.bind(over);
        }
        self.enter(Kind::TryTable, params, results);
        let c = self.ctl.last_mut().expect("a block");
        catches.iter_mut().for_each(|h| h.from = c.from);
        c.catches = catches;
        Ok(())
    }

    /// `catch` and `catch_all` of the older way.
    fn catch(&mut self, all: bool) -> Read<()> {
        let kind = self.ctl.last().expect("a block").kind;
        if !matches!(kind, Kind::Try | Kind::Catch) {
            return self.r.bad("catch found outside of a try");
        }
        self.finish()?;
        let (what, types) = if all {
            (Catches::All, self.empty.clone())
        } else {
            let (t, p) = self.tag_types()?;
            (Catches::Tag(t), p)
        };
        let i = self.ctl.len() - 1;
        let to = self.here();
        self.part(i);
        let target = self.here();
        self.last = None;
        if kind == Kind::Try {
            // A hidden place for the exception itself.
            self.ctl[i].height += 1;
        }
        let c = &mut self.ctl[i];
        let first = kind == Kind::Try;
        if first {
            c.catches.push(Handler {
                from: c.from,
                to,
                depth: 0,
                what: Catches::All,
                target: 0,
                values: 0,
                exn: None,
            });
        }
        let (base, body) = (c.base, c.catches[0]);
        c.kind = if all { Kind::CatchAll } else { Kind::Catch };
        let (dead, height) = (c.born_dead, c.height);
        if self.stack.len() < height {
            self.push(Ty::EXN);
        }
        self.top = base + 1;
        if !dead && body.to > body.from {
            self.m.handlers.push(Handler {
                from: body.from,
                to: body.to,
                depth: i as u32,
                what,
                target,
                values: (base + 1) as S,
                exn: Some(base as S),
            });
        }
        self.push_all(&types);
        Ok(())
    }

    fn delegate(&mut self) -> Read<()> {
        if self.ctl.last().is_none_or(|c| c.kind != Kind::Try) {
            return self.r.bad("delegate found outside of a try");
        }
        self.finish()?;
        let c = self.ctl.last().expect("a block");
        let (n, base) = (c.results.len(), c.base);
        self.deliver(n, base);
        let to = self.here();
        let c = self.ctl.pop().expect("a block");
        let limit = self.target()?;
        if !c.born_dead && to > c.from {
            self.m.handlers.push(Handler {
                from: c.from,
                to,
                depth: self.ctl.len() as u32,
                what: Catches::Delegate(limit as u32),
                target: 0,
                values: 0,
                exn: None,
            });
        }
        self.close(c, to);
        Ok(())
    }

    // ---- instructions ----

    fn instruction(&mut self) -> Read<()> {
        let op = self.r.byte()?;
        if self.constant {
            self.may_be_constant(op)?;
        }
        match op {
            0x00 => {
                self.emit(Op::Unreachable {});
                self.kill();
            }
            0x01 => {}
            0x02 => self.begin(Kind::Block)?,
            0x03 => self.begin(Kind::Loop)?,
            0x04 => {
                let c = self.pop(Ty::I32)?;
                // Bringing values home comes between the two; the value must
                // be in a register by then.
                let (params, results) = self.block_type()?;
                self.expect(&params)?;
                let settled = self.on_locals == 0 && {
                    let from = self.stack.len() - params.len();
                    self.stack[from..].iter().all(|e| matches!(e.at, At::Home))
                };
                let c = if settled {
                    c
                } else {
                    // Its home may be needed no more, but it isn't touched.
                    let home = c.home;
                    self.bring(&c, home);
                    self.save(None);
                    self.settle(params.len());
                    Entry { at: At::Home, ..c }
                };
                self.pop_all(&params)?;
                self.enter(Kind::If, params, results);
                let l = self.ctl.last().expect("a block").other;
                self.go_if(&c, false, l);
                self.last = None;
            }
            0x05 => self.otherwise()?,
            0x06 => {
                self.exceptions(true)?;
                self.begin(Kind::Try)?;
            }
            0x07 => self.catch(false)?,
            0x19 => self.catch(true)?,
            0x18 => self.delegate()?,
            0x08 => {
                let (tag, types) = self.tag_types()?;
                self.expect(&types)?;
                let base = self.settle(types.len());
                self.emit(Op::Throw { base, tag });
                self.kill();
            }
            0x09 => {
                let i = self.target()?;
                if !matches!(self.ctl[i].kind, Kind::Catch | Kind::CatchAll) {
                    return self.r.bad("invalid rethrow label");
                }
                let s = self.ctl[i].base as S;
                self.emit(Op::ThrowRef { s });
                self.kill();
            }
            0x0a => {
                self.exceptions(false)?;
                let e = self.pop(Ty::EXN)?;
                let s = self.reg(&e);
                self.emit(Op::ThrowRef { s });
                self.kill();
            }
            0x1f => {
                self.exceptions(false)?;
                self.try_table()?;
            }
            0x0b => self.end()?,
            0x0c => {
                let to = self.target()?;
                let types = self.label_types(to);
                self.expect(&types)?;
                self.leave(to, types.len());
                self.kill();
            }
            0x0d => {
                let to = self.target()?;
                let c = self.pop(Ty::I32)?;
                let types = self.label_types(to);
                self.expect(&types)?;
                self.leave_if(&c, true, to, types.len());
            }
            0x0e => self.br_table()?,
            0x0f => {
                let types = self.label_types(0);
                self.expect(&types)?;
                self.give_back(types.len());
                self.kill();
            }
            0x10 | 0x12 => {
                let f = self.r.u32()?;
                let Some(t) = self.m.func_types.get(f as usize) else {
                    return self.r.bad(format!("unknown function {f}"));
                };
                let t = self.types.as_func(*t).expect("a function").clone();
                self.expect(&t.params)?;
                let base = self.settle(t.params.len());
                let own = f >= self.m.imported_funcs;
                let own_f = f.wrapping_sub(self.m.imported_funcs);
                let o = match (own, op == 0x12) {
                    (true, true) => Op::TailCall { base, f: own_f },
                    (true, false) => Op::Call { base, f: own_f },
                    _ => match self.m.builtins.get(&f) {
                        Some(b) => Op::CallBuiltin { base, f: *b as u32 },
                        None => Op::CallImport { base, f },
                    },
                };
                self.emit(o);
                self.called(t, op == 0x12)?;
            }
            0x11 | 0x13 => {
                let (n, t) = self.func_index()?;
                let table = self.r.u32()?;
                let Some((tt, _)) = self.m.tables.get(table as usize) else {
                    return self.r.bad(format!("unknown table {table}"));
                };
                let tt = *tt;
                if !self.types.is(Ty::Ref(tt.ty), Ty::FUNC) {
                    return self.r.bad("type mismatch: not a table of functions");
                }
                let i = self.pop(if tt.limits.wide { Ty::I64 } else { Ty::I32 })?;
                self.expect(&t.params)?;
                let i = self.reg(&i);
                let base = self.settle(t.params.len());
                self.emit(if op == 0x13 {
                    Op::TailIndirect { base, i }
                } else {
                    Op::CallIndirect { base, i }
                });
                self.emit(Op::More {
                    x: table as S,
                    v: n,
                });
                self.called(t, op == 0x13)?;
            }
            0x14 | 0x15 => {
                let (n, t) = self.func_index()?;
                let f = self.pop(Ty::nullable(Heap::Type(n)))?;
                self.expect(&t.params)?;
                let r = self.reg(&f);
                let base = self.settle(t.params.len());
                self.emit(if op == 0x15 {
                    Op::TailRef { base, r }
                } else {
                    Op::CallRef { base, r }
                });
                self.emit(Op::More { x: 0, v: n });
                self.called(t, op == 0x15)?;
            }
            0x1a => {
                self.pop_any()?;
            }
            0x1b | 0x1c => {
                let t = if op == 0x1c {
                    if self.r.u32()? != 1 {
                        return self.r.bad("invalid result arity");
                    }
                    Some(self.val_type()?)
                } else {
                    None
                };
                let c = self.pop(Ty::I32)?;
                let (b, a) = match t {
                    Some(t) => (self.pop(t)?, self.pop(t)?),
                    None => (self.pop_any()?, self.pop_any()?),
                };
                let t = match t {
                    Some(t) => t,
                    None => {
                        if a.ty.is_ref() || b.ty.is_ref() {
                            return self.r.bad("type mismatch: select needs a type here");
                        }
                        if a.ty != b.ty && a.ty != Ty::Bottom && b.ty != Ty::Bottom {
                            return self.r.bad("type mismatch: select of two types");
                        }
                        if a.ty == Ty::Bottom {
                            b.ty
                        } else {
                            a.ty
                        }
                    }
                };
                let (a, b, c) = (self.reg(&a), self.reg(&b), self.reg(&c));
                let d = self.push(t);
                let o = if t == Ty::V128 {
                    Op::SelectV { d, a, b }
                } else {
                    Op::Select { d, a, b }
                };
                self.made(d, o, Some(Op::More { x: c, v: 0 }));
            }
            0x20 => {
                let (t, r, _) = self.variable(true)?;
                self.push_at(t, At::Local(r));
            }
            0x21 | 0x22 => {
                let (t, r, i) = self.variable(false)?;
                let e = self.pop(t)?;
                if !self.set[i] {
                    self.set[i] = true;
                    self.set_now.push(i as u32);
                }
                if self.live() {
                    let before = self.m.code.len();
                    let maker = self.maker(&e);
                    self.save(Some(r));
                    match (maker, e.at) {
                        (Some(at), _) if self.m.code.len() == before => {
                            // It goes straight into the variable.
                            match self.m.code[at].result() {
                                Some(d) => *d = r,
                                None => self.bring(&e, r),
                            }
                            self.last = None;
                        }
                        (_, At::Local(x)) if x == r => {}
                        _ => self.bring(&e, r),
                    }
                }
                if op == 0x22 {
                    self.push_at(t, At::Local(r));
                }
            }
            0x23 => {
                let i = self.r.u32()?;
                let Some((g, _)) = self.m.globals.get(i as usize) else {
                    return self.r.bad(format!("unknown global {i}"));
                };
                let g = *g;
                if self.constant {
                    if g.mutable {
                        return self.r.bad("constant expression required");
                    }
                    self.make(g.ty, |d| Op::AnyGlobal { d, i });
                } else {
                    let p = self.m.places[i as usize];
                    self.make(g.ty, |d| {
                        if p & SHARED != 0 {
                            Op::SharedGet { d, i: p & !SHARED }
                        } else if g.ty == Ty::V128 {
                            Op::GlobalGetV { d, i: p }
                        } else {
                            Op::GlobalGet { d, i: p }
                        }
                    });
                }
            }
            0x24 => {
                let i = self.r.u32()?;
                let Some((g, _)) = self.m.globals.get(i as usize) else {
                    return self.r.bad(format!("unknown global {i}"));
                };
                let g = *g;
                if !g.mutable {
                    return self.r.bad("global is immutable");
                }
                let e = self.pop(g.ty)?;
                let s = self.reg(&e);
                let p = self.m.places[i as usize];
                self.emit(if p & SHARED != 0 {
                    Op::SharedSet { s, i: p & !SHARED }
                } else if g.ty == Ty::V128 {
                    Op::GlobalSetV { s, i: p }
                } else {
                    Op::GlobalSet { s, i: p }
                });
            }
            0x25 | 0x26 => {
                let t = self.r.u32()?;
                let (tt, at) = self.table(t)?;
                if op == 0x25 {
                    let i = self.pop(at)?;
                    let i = self.reg(&i);
                    self.make(Ty::Ref(tt), |d| Op::TableGet { d, i, t: t as S });
                } else {
                    let s = self.pop(Ty::Ref(tt))?;
                    let i = self.pop(at)?;
                    let (i, s) = (self.reg(&i), self.reg(&s));
                    self.emit(Op::TableSet { i, s, t: t as S });
                }
            }
            0x28..=0x3e => self.memory_op(op)?,
            0x3f | 0x40 => {
                let m = self.r.u32()?;
                let at = self.memory(m)?;
                if op == 0x3f {
                    self.make(at, |d| Op::MemorySize { d, m });
                } else {
                    self.expect(&[at])?;
                    let a = self.settle(1);
                    self.emit(Op::MemoryGrow { a, m });
                    self.last = None;
                }
            }
            0x41 => {
                let v = self.r.signed(32)? as u32 as u64;
                self.push_at(Ty::I32, At::Const(v));
            }
            0x42 => {
                let v = self.r.signed(64)? as u64;
                self.push_at(Ty::I64, At::Const(v));
            }
            0x43 => {
                let b = self.r.bytes(4)?;
                let v = u32::from_le_bytes(b.try_into().expect("four bytes"));
                self.push_at(Ty::F32, At::Const(v as u64));
            }
            0x44 => {
                let b = self.r.bytes(8)?;
                let v = u64::from_le_bytes(b.try_into().expect("eight bytes"));
                self.push_at(Ty::F64, At::Const(v));
            }
            0x45..=0xc4 => self.numeric(op)?,
            0xd0 => {
                let h = self.heap_type()?;
                self.push_at(Ty::nullable(h), At::Const(0));
            }
            0xd1 => {
                let (e, _) = self.pop_ref()?;
                let a = self.reg(&e);
                self.make(Ty::I32, |d| Op::EqI64 { d, a, v: 0 });
            }
            0xd2 => {
                let f = self.r.u32()?;
                let Some(t) = self.m.func_types.get(f as usize) else {
                    return self.r.bad(format!("unknown function {f}"));
                };
                let t = *t;
                if self.constant {
                    self.m.declared.insert(f);
                } else if !self.m.declared.contains(&f) {
                    return self.r.bad(format!("undeclared function reference {f}"));
                }
                self.make(Ty::never_null(Heap::Type(t)), |d| Op::RefFunc { d, f });
            }
            0xd3 => {
                let eq = Ty::nullable(Heap::Eq);
                let (b, a) = (self.pop(eq)?, self.pop(eq)?);
                let (a, b) = (self.reg(&a), self.reg(&b));
                self.make(Ty::I32, |d| Op::Eq { d, a, b });
            }
            0xd4 => {
                let (e, r) = self.pop_ref()?;
                let s = self.reg(&e);
                self.emit(Op::NotNull { s });
                self.back(&e, r);
            }
            0xd5 => {
                let to = self.target()?;
                let (e, r) = self.pop_ref()?;
                let types = self.label_types(to);
                self.expect(&types)?;
                let e = self.hold(&e);
                self.leave_if(&e, false, to, types.len());
                self.back(&e, r);
            }
            0xd6 => {
                let to = self.target()?;
                let (e, r) = self.pop_ref()?;
                self.back(&e, r);
                let types = self.label_types(to);
                self.expect(&types)?;
                if types.is_empty() {
                    return self.r.bad("type mismatch: the label must take a reference");
                }
                let e = *self.stack.last().expect("a value");
                self.leave_if(&e, true, to, types.len());
                self.pop_any()?;
            }
            0xfb => self.gc()?,
            0xfc => self.misc()?,
            0xfd => self.vector()?,
            0xfe => self.atomic()?,
            _ => {
                self.r.at -= 1;
                return self.r.bad(format!("illegal opcode {op:02x}"));
            }
        }
        Ok(())
    }

    fn may_be_constant(&mut self, op: u8) -> Read<()> {
        let ok = match op {
            0x0b | 0x23 | 0x41..=0x44 | 0xd0 | 0xd2 => true,
            0x6a..=0x6c | 0x7c..=0x7e => true,
            0xfb => matches!(self.r.peek(), Some(0 | 1 | 6 | 7 | 8 | 26 | 27 | 28)),
            0xfd => self.r.peek() == Some(12),
            _ => false,
        };
        if !ok {
            return self.r.bad("constant expression required");
        }
        Ok(())
    }

    /// A value that is not a constant any more.
    fn hold(&mut self, e: &Entry) -> Entry {
        if matches!(e.at, At::Const(_)) {
            self.reg(e);
            return Entry { at: At::Home, ..*e };
        }
        *e
    }

    /// Put a reference back that is not null.
    fn back(&mut self, e: &Entry, heap: Heap) {
        let e = self.hold(e);
        self.push_at(Ty::never_null(heap), e.at);
    }

    fn called(&mut self, t: FuncType, tail: bool) -> Read<()> {
        self.last = None;
        if tail {
            let want = self.label_types(0);
            if !self.types.are(&t.results, &want) {
                return self
                    .r
                    .bad("type mismatch: a tail call must return the same");
            }
            // If it had to be called the usual way.
            self.pop_all(&t.params)?;
            self.push_all(&t.results);
            self.give_back(t.results.len());
            self.kill();
        } else {
            self.pop_all(&t.params)?;
            self.push_all(&t.results);
        }
        Ok(())
    }

    fn br_table(&mut self) -> Read<()> {
        let i = self.pop(Ty::I32)?;
        let n = self.r.count(65_520, "br_table targets")?;
        let mut targets = Vec::with_capacity(n as usize + 1);
        for _ in 0..=n {
            targets.push(self.target()?);
        }
        let arity = self.label_types(targets[n as usize]).len();
        for t in &targets {
            let types = self.label_types(*t);
            if types.len() != arity {
                return self.r.bad("type mismatch: labels of br_table differ");
            }
            // In code that can't be reached each label has its own idea.
            let height = self.ctl.last().expect("a block").height;
            let have = self.stack.len() - height;
            for (k, t) in types.iter().rev().enumerate() {
                let e = if k < have {
                    self.stack[self.stack.len() - 1 - k].ty
                } else if self.strict() {
                    return self.r.bad("type mismatch: nothing on the stack");
                } else {
                    Ty::Bottom
                };
                if !self.types.is(e, *t) {
                    return self.r.bad("type mismatch: a value for br_table");
                }
            }
        }
        if self.live() {
            let r = self.reg(&i);
            self.emit(Op::BrTable { i: r, n });
            let first = self.here();
            for _ in &targets {
                self.m.code.push(Op::Jump { t: 0 });
            }
            // Those that must move values first get a place for that.
            let mut stubs: Vec<(usize, u32)> = Vec::new();
            for (k, to) in targets.iter().enumerate() {
                let u = first + k as u32;
                let (base, label) = (self.ctl[*to].base, self.ctl[*to].label);
                if *to != 0 && self.delivered(arity, base) {
                    match self.labels[label].at {
                        Some(at) => self.patch(u, at),
                        None => self.labels[label].uses.push(u),
                    }
                    continue;
                }
                let at = match stubs.iter().find(|s| s.0 == *to) {
                    Some(s) => s.1,
                    None => {
                        let at = self.here();
                        self.leave(*to, arity);
                        stubs.push((*to, at));
                        at
                    }
                };
                self.patch(u, at);
            }
        }
        self.kill();
        Ok(())
    }

    fn variable(&mut self, read: bool) -> Read<(Ty, S, usize)> {
        let i = self.r.u32()? as usize;
        match self.locals.get(i) {
            Some((t, r)) => {
                if read && !self.set[i] {
                    return self.r.bad(format!("uninitialized local {i}"));
                }
                Ok((*t, *r, i))
            }
            None => self.r.bad(format!("unknown local {i}")),
        }
    }

    /// The type of a table's elements, and of places in it.
    fn table(&mut self, t: u32) -> Read<(Ref, Ty)> {
        match self.m.tables.get(t as usize) {
            Some((t, _)) => Ok((t.ty, if t.limits.wide { Ty::I64 } else { Ty::I32 })),
            None => self.r.bad(format!("unknown table {t}")),
        }
    }

    /// The type of addresses in a memory.
    fn memory(&mut self, m: u32) -> Read<Ty> {
        match self.m.memories.get(m as usize) {
            Some(l) => Ok(if l.wide { Ty::I64 } else { Ty::I32 }),
            None => self.r.bad(format!("unknown memory {m}")),
        }
    }

    /// Alignment, which memory, and offset. The type of the address.
    fn memarg(&mut self, most: u32, exact: bool) -> Read<(u32, u64, Ty)> {
        let mut align = self.r.u32()?;
        let mut m = 0;
        if align & 64 != 0 {
            align &= !64;
            m = self.r.u32()?;
        }
        if align > 31 {
            return self.r.bad("malformed memop flags");
        }
        let at = self.memory(m)?;
        let offset = if at == Ty::I64 {
            self.r.u64()?
        } else {
            self.r.u32()? as u64
        };
        if align > most || (exact && align != most) {
            return self.r.bad(if exact {
                "atomic alignment must be natural"
            } else {
                "alignment must not be larger than natural"
            });
        }
        Ok((m, offset, at))
    }

    fn memory_op(&mut self, op: u8) -> Read<()> {
        // The type and the size, as a power of two.
        let (ty, size) = match op {
            0x28 | 0x36 => (Ty::I32, 2),
            0x29 | 0x37 => (Ty::I64, 3),
            0x2a | 0x38 => (Ty::F32, 2),
            0x2b | 0x39 => (Ty::F64, 3),
            0x2c | 0x2d | 0x3a => (Ty::I32, 0),
            0x2e | 0x2f | 0x3b => (Ty::I32, 1),
            0x30 | 0x31 | 0x3c => (Ty::I64, 0),
            0x32 | 0x33 | 0x3d => (Ty::I64, 1),
            _ => (Ty::I64, 2),
        };
        let (m, offset, at) = self.memarg(size, false)?;
        let value = if op >= 0x36 {
            Some(self.pop(ty)?)
        } else {
            None
        };
        let e = self.pop(at)?;
        // The usual: the first memory, and a small offset.
        if let (0, Ty::I32, Ok(off)) = (m, at, u16::try_from(offset)) {
            if let Some(v) = value {
                let (a, s) = (self.reg(&e), self.reg(&v));
                self.emit(match op {
                    0x3a | 0x3c => Op::Store8 { a, s, off },
                    0x3b | 0x3d => Op::Store16 { a, s, off },
                    0x36 | 0x38 | 0x3e => Op::Store32 { a, s, off },
                    _ => Op::Store64 { a, s, off },
                });
                return Ok(());
            }
            // A sum just made for it can be part of it.
            if let (Some(x), 0, 0x28..=0x2b | 0x2d | 0x31 | 0x35) = (self.maker(&e), off, op) {
                if let Op::Add32 { a, b, .. } = self.m.code[x] {
                    self.m.code.truncate(x);
                    self.make(ty, |d| match op {
                        0x2d | 0x31 => Op::Load8UAt { d, a, b },
                        0x29 | 0x2b => Op::Load64At { d, a, b },
                        _ => Op::Load32At { d, a, b },
                    });
                    return Ok(());
                }
            }
            let a = self.reg(&e);
            self.make(ty, |d| match op {
                0x28 | 0x2a | 0x35 => Op::Load32 { d, a, off },
                0x29 | 0x2b => Op::Load64 { d, a, off },
                0x2c => Op::Load8S32 { d, a, off },
                0x2d | 0x31 => Op::Load8U { d, a, off },
                0x2e => Op::Load16S32 { d, a, off },
                0x2f | 0x33 => Op::Load16U { d, a, off },
                0x30 => Op::Load8S64 { d, a, off },
                0x32 => Op::Load16S64 { d, a, off },
                _ => Op::Load32S64 { d, a, off },
            });
            return Ok(());
        }
        let a = self.reg(&e);
        let i = self.pooled(offset);
        let more = Op::More { x: m as S, v: i };
        match value {
            Some(v) => {
                let d = self.reg(&v);
                self.emit(Op::Mem { op, d, a });
                self.emit(more);
            }
            None => {
                let d = self.push(ty);
                self.emit(Op::Mem { op, d, a });
                self.emit(more);
            }
        }
        Ok(())
    }

    fn numeric(&mut self, op: u8) -> Read<()> {
        use Ty::*;
        // Whole numbers: `op` for 32 bits, and whether it is for 64.
        let int = match op {
            0x45..=0x4f | 0x67..=0x78 => Some((op, false)),
            0x50..=0x5a => Some((op - 0x0b, true)),
            0x79..=0x8a => Some((op - 0x12, true)),
            _ => None,
        };
        if let Some((o, wide)) = int {
            let ty = if wide { I64 } else { I32 };
            if o == 0x45 {
                let e = self.pop(ty)?;
                if let (Some(at), false) = (self.maker(&e), wide) {
                    if let Some(x) = invert(self.m.code[at]) {
                        self.m.code[at] = x;
                        let d = self.push(I32);
                        self.last = Some(Last {
                            at,
                            end: self.m.code.len(),
                            home: d,
                        });
                        return Ok(());
                    }
                }
                let a = self.reg(&e);
                self.make(I32, |d| {
                    if wide {
                        Op::EqI64 { d, a, v: 0 }
                    } else {
                        Op::EqI32 { d, a, v: 0 }
                    }
                });
                return Ok(());
            }
            if matches!(o, 0x67..=0x69) {
                let e = self.pop(ty)?;
                let s = self.reg(&e);
                self.make(ty, |d| match (o, wide) {
                    (0x67, false) => Op::Clz32 { d, s },
                    (0x67, true) => Op::Clz64 { d, s },
                    (0x68, false) => Op::Ctz32 { d, s },
                    (0x68, true) => Op::Ctz64 { d, s },
                    _ => Op::Popcnt { d, s },
                });
                return Ok(());
            }
            let (mut b, mut a) = (self.pop(ty)?, self.pop(ty)?);
            let out = if o < 0x50 { I32 } else { ty };
            // A constant should be the second.
            let turns = matches!(o, 0x46 | 0x47 | 0x6a | 0x6c | 0x71 | 0x72 | 0x73);
            if turns && matches!(a.at, At::Const(_)) {
                std::mem::swap(&mut a, &mut b);
            }
            if let At::Const(v) = b.at {
                if let Some(v) = small(v, wide) {
                    let ra = match a.at {
                        At::Const(_) => None,
                        _ => Some(self.reg(&a)),
                    };
                    if let Some(ra) = ra {
                        if with_small(o, 0, ra, v, wide).is_some() {
                            self.make(out, |d| with_small(o, d, ra, v, wide).expect("it fits"));
                            return Ok(());
                        }
                    }
                }
            }
            let (x, y) = (self.reg(&a), self.reg(&b));
            self.make(out, |d| whole(o, d, x, y, wide));
            return Ok(());
        }
        // Fractions with two operands.
        let frac = match op {
            0x5b..=0x60 | 0x92..=0x98 => Some((op, false)),
            0x61..=0x66 => Some((op - 6, true)),
            0xa0..=0xa6 => Some((op - 0x0e, true)),
            _ => None,
        };
        if let Some((o, wide)) = frac {
            let ty = if wide { F64 } else { F32 };
            let (b, a) = (self.pop(ty)?, self.pop(ty)?);
            let (a, b) = (self.reg(&a), self.reg(&b));
            let out = if o < 0x70 { I32 } else { ty };
            self.make(out, |d| fraction(o, d, a, b, wide));
            return Ok(());
        }
        let (from, to) = match op {
            0x8b..=0x91 => (F32, F32),
            0x99..=0x9f => (F64, F64),
            0xa7 => (I64, I32),
            0xa8 | 0xa9 => (F32, I32),
            0xaa | 0xab => (F64, I32),
            0xac | 0xad => (I32, I64),
            0xae | 0xaf => (F32, I64),
            0xb0 | 0xb1 => (F64, I64),
            0xb2 | 0xb3 => (I32, F32),
            0xb4 | 0xb5 => (I64, F32),
            0xb6 => (F64, F32),
            0xb7 | 0xb8 => (I32, F64),
            0xb9 | 0xba => (I64, F64),
            0xbb => (F32, F64),
            0xbc => (F32, I32),
            0xbd => (F64, I64),
            0xbe => (I32, F32),
            0xbf => (I64, F64),
            0xc0 | 0xc1 => (I32, I32),
            _ => (I64, I64),
        };
        let e = self.pop(from)?;
        // Those that change nothing in the register.
        if matches!(op, 0xad | 0xbc..=0xbf) {
            self.push_at(to, e.at);
            return Ok(());
        }
        let s = self.reg(&e);
        self.make(to, |d| match op {
            0x8b => Op::AbsF32 { d, s },
            0x8c => Op::NegF32 { d, s },
            0x91 => Op::SqrtF32 { d, s },
            0x99 => Op::AbsF64 { d, s },
            0x9a => Op::NegF64 { d, s },
            0x9f => Op::SqrtF64 { d, s },
            0xa7 => Op::Wrap { d, s },
            0xac | 0xc4 => Op::Ext32S64 { d, s },
            0xb2 => Op::F32FromS32 { d, s },
            0xb3 => Op::F32FromU32 { d, s },
            0xb6 => Op::F32FromF64 { d, s },
            0xb7 => Op::F64FromS32 { d, s },
            0xb8 => Op::F64FromU32 { d, s },
            0xbb => Op::F64FromF32 { d, s },
            0xc0 => Op::Ext8S32 { d, s },
            0xc1 => Op::Ext16S32 { d, s },
            0xc2 => Op::Ext8S64 { d, s },
            0xc3 => Op::Ext16S64 { d, s },
            _ => Op::Conv { op, d, s },
        });
        Ok(())
    }

    /// Those after 0xfc: conversions that don't fail, and whole ranges.
    fn misc(&mut self) -> Read<()> {
        let op = self.r.u32()?;
        if op <= 7 {
            let from = if op & 2 == 0 { Ty::F32 } else { Ty::F64 };
            let to = if op < 4 { Ty::I32 } else { Ty::I64 };
            let e = self.pop(from)?;
            let s = self.reg(&e);
            self.make(to, |d| Op::Conv {
                op: 0xe0 + op as u8,
                d,
                s,
            });
            return Ok(());
        }
        let i32s = Ty::I32;
        // The operands' types, the result, and the two numbers.
        let (want, out, x, y) = match op {
            8 => {
                let d = self.data_index()?;
                let m = self.r.u32()?;
                let at = self.memory(m)?;
                (vec![at, i32s, i32s], None, m, d)
            }
            9 => {
                let d = self.data_index()?;
                (vec![], None, 0, d)
            }
            10 => {
                let (a, b) = (self.r.u32()?, self.r.u32()?);
                let (x, y) = (self.memory(a)?, self.memory(b)?);
                let n = if x == Ty::I64 && y == Ty::I64 {
                    x
                } else {
                    i32s
                };
                (vec![x, y, n], None, a, b)
            }
            11 => {
                let m = self.r.u32()?;
                let at = self.memory(m)?;
                (vec![at, i32s, at], None, m, 0)
            }
            12 => {
                let e = self.elem_index()?;
                let t = self.r.u32()?;
                let (tt, at) = self.table(t)?;
                if !self.types.is_ref(self.m.elems[e as usize].ty, tt) {
                    return self.r.bad("type mismatch: elements and table");
                }
                (vec![at, i32s, i32s], None, t, e)
            }
            13 => {
                let e = self.elem_index()?;
                (vec![], None, 0, e)
            }
            14 => {
                let (a, b) = (self.r.u32()?, self.r.u32()?);
                let ((ta, x), (tb, y)) = (self.table(a)?, self.table(b)?);
                if !self.types.is_ref(tb, ta) {
                    return self.r.bad("type mismatch: elements of two tables");
                }
                let n = if x == Ty::I64 && y == Ty::I64 {
                    x
                } else {
                    i32s
                };
                (vec![x, y, n], None, a, b)
            }
            15 => {
                let t = self.r.u32()?;
                let (tt, at) = self.table(t)?;
                (vec![Ty::Ref(tt), at], Some(at), t, 0)
            }
            16 => {
                let t = self.r.u32()?;
                let (_, at) = self.table(t)?;
                (vec![], Some(at), t, 0)
            }
            17 => {
                let t = self.r.u32()?;
                let (tt, at) = self.table(t)?;
                (vec![at, Ty::Ref(tt), at], None, t, 0)
            }
            _ => return self.r.bad(format!("illegal opcode fc {op:02x}")),
        };
        self.expect(&want)?;
        let a = self.settle(want.len());
        self.pop_all(&want)?;
        self.emit(Op::Bulk { op: op as u8, a });
        self.emit(Op::More { x: x as S, v: y });
        self.last = None;
        if let Some(t) = out {
            self.push(t);
        }
        Ok(())
    }

    fn data_index(&mut self) -> Read<u32> {
        let d = self.r.u32()?;
        match self.m.data_count {
            Some(n) if d < n => Ok(d),
            Some(_) => self.r.bad(format!("unknown data segment {d}")),
            None => self.r.bad("data count section required"),
        }
    }

    fn elem_index(&mut self) -> Read<u32> {
        let e = self.r.u32()?;
        if e as usize >= self.m.elems.len() {
            return self.r.bad(format!("unknown elem segment {e}"));
        }
        Ok(e)
    }

    // ---- objects ----

    fn gc(&mut self) -> Read<()> {
        let op = self.r.u32()?;
        let null = |t| Ty::nullable(Heap::Type(t));
        let some = |t| Ty::never_null(Heap::Type(t));
        match op {
            0 | 1 => {
                let (t, fields) = self.struct_index()?;
                if op == 1 {
                    if !fields.iter().all(|f| f.ty.unpacked().has_default()) {
                        return self.r.bad("type mismatch: a field has no default value");
                    }
                    let d = self.push(some(t));
                    self.emit(Op::StructNewDefault { d, ty: t });
                    return Ok(());
                }
                let want: Vec<Ty> = fields.iter().map(|f| f.ty.unpacked()).collect();
                self.expect(&want)?;
                let a = self.settle(want.len());
                self.pop_all(&want)?;
                self.emit(Op::StructNew { a, ty: t });
                self.push(some(t));
            }
            2..=5 => {
                let (t, fields) = self.struct_index()?;
                let i = self.r.u32()? as usize;
                let Some(f) = fields.get(i).copied() else {
                    return self.r.bad(format!("unknown field {i}"));
                };
                let ty = f.ty.unpacked();
                let i = self.types.all[t as usize].places[i] as u16;
                if op == 5 {
                    if !f.mutable {
                        return self.r.bad("field is immutable");
                    }
                    let v = self.pop(ty)?;
                    let e = self.pop(null(t))?;
                    let s = self.reg(&e);
                    let v = self.packed(&v, f.ty);
                    self.emit(if ty == Ty::V128 {
                        Op::StructSetV { s, v, i }
                    } else {
                        Op::StructSet { s, v, i }
                    });
                    return Ok(());
                }
                if f.ty.packed() != (op != 2) {
                    return self
                        .r
                        .bad("type mismatch: packed fields are read with a sign or none");
                }
                let e = self.pop(null(t))?;
                let s = self.reg(&e);
                self.make(ty, |d| {
                    if ty == Ty::V128 {
                        Op::StructGetV { d, s, i }
                    } else {
                        Op::StructGet { d, s, i }
                    }
                });
                self.signed(f.ty, op == 3);
            }
            6 | 7 => {
                let (t, f) = self.array_index()?;
                let ty = f.ty.unpacked();
                if op == 7 && !ty.has_default() {
                    return self
                        .r
                        .bad("type mismatch: the elements have no default value");
                }
                let want = if op == 6 {
                    vec![ty, Ty::I32]
                } else {
                    vec![Ty::I32]
                };
                self.array_op(op, &want, Some(some(t)), [t, 0, 0])?;
            }
            8 => {
                let (t, f) = self.array_index()?;
                let n = self.r.u32()?;
                if n > 10_000 {
                    return self.r.bad("too many elements for array.new_fixed");
                }
                let want = vec![f.ty.unpacked(); n as usize];
                self.array_op(op, &want, Some(some(t)), [t, n, 0])?;
            }
            9 | 10 => {
                let (t, f) = self.array_index()?;
                let i = if op == 9 {
                    if f.ty.unpacked().is_ref() {
                        return self.r.bad("array type is not numeric or vector");
                    }
                    self.data_index()?
                } else {
                    let e = self.elem_index()?;
                    let have = Ty::Ref(self.m.elems[e as usize].ty);
                    if !matches!(f.ty, Storage::Val(t) if self.types.is(have, t)) {
                        return self.r.bad("type mismatch: elements and array");
                    }
                    e
                };
                self.array_op(op, &[Ty::I32, Ty::I32], Some(some(t)), [t, i, 0])?;
            }
            11..=13 => {
                let (t, f) = self.array_index()?;
                if f.ty.packed() != (op != 11) {
                    return self
                        .r
                        .bad("type mismatch: packed elements are read with a sign or none");
                }
                let i = self.pop(Ty::I32)?;
                let e = self.pop(null(t))?;
                let (s, i) = (self.reg(&e), self.reg(&i));
                let ty = f.ty.unpacked();
                self.make(ty, |d| {
                    if ty == Ty::V128 {
                        Op::ArrayGetV { d, s, i }
                    } else {
                        Op::ArrayGet { d, s, i }
                    }
                });
                self.signed(f.ty, op == 12);
            }
            14 => {
                let (t, f) = self.array_index()?;
                if !f.mutable {
                    return self.r.bad("array is immutable");
                }
                let ty = f.ty.unpacked();
                let (v, i) = (self.pop(ty)?, self.pop(Ty::I32)?);
                let e = self.pop(null(t))?;
                let (s, i, v) = (self.reg(&e), self.reg(&i), self.reg(&v));
                self.emit(if ty == Ty::V128 {
                    Op::ArraySetV { s, i, v }
                } else {
                    Op::ArraySet { s, i, v }
                });
            }
            15 => {
                let e = self.pop(Ty::nullable(Heap::Array))?;
                let s = self.reg(&e);
                self.make(Ty::I32, |d| Op::ArrayLen { d, s });
            }
            16 => {
                let (t, f) = self.array_index()?;
                if !f.mutable {
                    return self.r.bad("array is immutable");
                }
                let want = [null(t), Ty::I32, f.ty.unpacked(), Ty::I32];
                self.array_op(op, &want, None, [t, 0, 0])?;
            }
            17 => {
                let (a, f) = self.array_index()?;
                let (b, g) = self.array_index()?;
                if !f.mutable {
                    return self.r.bad("array is immutable");
                }
                let same = match (g.ty, f.ty) {
                    (Storage::Val(x), Storage::Val(y)) => self.types.is(x, y),
                    (x, y) => x == y,
                };
                if !same {
                    return self.r.bad("array types do not match");
                }
                let i = Ty::I32;
                self.array_op(op, &[null(a), i, null(b), i, i], None, [a, b, 0])?;
            }
            18 | 19 => {
                let (t, f) = self.array_index()?;
                if !f.mutable {
                    return self.r.bad("array is immutable");
                }
                let n = if op == 18 {
                    if f.ty.unpacked().is_ref() {
                        return self.r.bad("array type is not numeric or vector");
                    }
                    self.data_index()?
                } else {
                    let e = self.elem_index()?;
                    let have = Ty::Ref(self.m.elems[e as usize].ty);
                    if !matches!(f.ty, Storage::Val(t) if self.types.is(have, t)) {
                        return self.r.bad("type mismatch: elements and array");
                    }
                    e
                };
                let i = Ty::I32;
                self.array_op(op, &[null(t), i, i, i], None, [t, n, 0])?;
            }
            20..=23 => {
                let to = Ref {
                    null: op & 1 != 0,
                    heap: self.heap_type()?,
                };
                let e = self.pop(Ty::nullable(self.types.top(to.heap)))?;
                let more = Op::More {
                    x: to.null as S,
                    v: Self::heap_code(to.heap),
                };
                let s = self.reg(&e);
                if op < 22 {
                    let d = self.push(Ty::I32);
                    self.made(d, Op::Test { d, s }, Some(more));
                } else {
                    let e = self.hold(&e);
                    self.emit(Op::Cast { s });
                    self.emit(more);
                    self.push_at(Ty::Ref(to), e.at);
                }
            }
            24 | 25 => {
                let flags = self.r.byte()?;
                if flags > 3 {
                    return self.r.bad("malformed cast flags");
                }
                let to = self.target()?;
                let from = Ref {
                    null: flags & 1 != 0,
                    heap: self.heap_type()?,
                };
                let into = Ref {
                    null: flags & 2 != 0,
                    heap: self.heap_type()?,
                };
                if !self.types.is_ref(into, from) {
                    return self.r.bad("type mismatch: a cast to something else");
                }
                // What it is if the cast fails.
                let rest = Ref {
                    null: from.null && !into.null,
                    heap: from.heap,
                };
                let (goes, stays) = if op == 24 { (into, rest) } else { (rest, into) };
                let e = self.pop(Ty::Ref(from))?;
                let e = self.hold(&e);
                self.push_at(Ty::Ref(goes), e.at);
                let types = self.label_types(to);
                let Some(last) = types.last() else {
                    return self.r.bad("type mismatch: the label must take a reference");
                };
                if !self.types.is(Ty::Ref(goes), *last) {
                    return self.r.bad("type mismatch: the label takes something else");
                }
                self.expect(&types)?;
                if self.live() {
                    let on = self.label();
                    let s = self.reg(&e);
                    let t = 0;
                    // Go on here in the other case.
                    let o = if op == 24 {
                        Op::BrCastFail { s, t }
                    } else {
                        Op::BrCast { s, t }
                    };
                    let u = self.here();
                    self.m.code.push(o);
                    self.emit(Op::More {
                        x: into.null as S,
                        v: Self::heap_code(into.heap),
                    });
                    self.labels[on].uses.push(u);
                    self.last = None;
                    self.leave(to, types.len());
                    self.bind(on);
                }
                self.pop_any()?;
                self.push_at(Ty::Ref(stays), e.at);
            }
            26 | 27 => {
                let (from, to) = if op == 26 {
                    (Heap::Extern, Heap::Any)
                } else {
                    (Heap::Any, Heap::Extern)
                };
                let e = self.pop(Ty::nullable(from))?;
                let null = match e.ty {
                    Ty::Ref(r) => r.null,
                    _ => false,
                };
                self.push_at(Ty::Ref(Ref { null, heap: to }), e.at);
            }
            28 => {
                let e = self.pop(Ty::I32)?;
                let s = self.reg(&e);
                self.make(Ty::never_null(Heap::I31), |d| Op::I31 { d, s });
            }
            29 | 30 => {
                let e = self.pop(Ty::nullable(Heap::I31))?;
                let s = self.reg(&e);
                self.make(Ty::I32, |d| Op::I31Get {
                    d,
                    s,
                    signed: op == 29,
                });
            }
            _ => return self.r.bad(format!("illegal opcode fb {op:02x}")),
        }
        Ok(())
    }

    /// Cut a value to the size of a field; its register.
    fn packed(&mut self, v: &Entry, ty: Storage) -> S {
        let by = match ty {
            Storage::I8 => 24,
            Storage::I16 => 16,
            _ => return self.reg(v),
        };
        let (a, d) = (self.reg(v), v.home);
        self.emit(Op::ShlI32 { d, a, v: by });
        self.emit(Op::ShrUI32 { d, a: d, v: by });
        self.last = None;
        d
    }

    /// Give what was just read from a packed field its sign.
    fn signed(&mut self, ty: Storage, signed: bool) {
        if !signed {
            return;
        }
        let d = self.stack.last().expect("a value").home;
        self.emit(match ty {
            Storage::I8 => Op::Ext8S32 { d, s: d },
            _ => Op::Ext16S32 { d, s: d },
        });
        self.last = None;
    }

    fn array_op(&mut self, op: u32, want: &[Ty], out: Option<Ty>, n: [u32; 3]) -> Read<()> {
        self.expect(want)?;
        let a = self.settle(want.len());
        self.pop_all(want)?;
        self.emit(Op::Array { op: op as u8, a });
        self.emit(Op::More {
            x: n[2] as S,
            v: n[0],
        });
        self.emit(Op::More { x: 0, v: n[1] });
        self.last = None;
        if let Some(t) = out {
            self.push(t);
        }
        Ok(())
    }

    // ---- vectors ----

    fn vector(&mut self) -> Read<()> {
        use Ty::*;
        let op = self.r.u32()?;
        match op {
            // Reading and writing memory.
            0..=11 | 84..=93 => {
                let size = match op {
                    0 | 11 => 4,
                    1..=6 | 10 | 87 | 91 | 93 => 3,
                    7 | 84 | 88 => 0,
                    8 | 85 | 89 => 1,
                    _ => 2,
                };
                let (m, offset, at) = self.memarg(size, false)?;
                let lanes = matches!(op, 84..=91);
                let lane = if lanes {
                    let l = self.r.byte()?;
                    if l as u32 >= 16 >> size {
                        return self.r.bad("invalid lane index");
                    }
                    l
                } else {
                    0
                };
                let value = if op == 11 || lanes {
                    Some(self.pop(V128)?)
                } else {
                    None
                };
                let e = self.pop(at)?;
                if let (0, I32, Ok(off), 0 | 11) = (m, at, u16::try_from(offset), op) {
                    match value {
                        Some(v) => {
                            let (a, s) = (self.reg(&e), self.reg(&v));
                            self.emit(Op::StoreV { a, s, off });
                        }
                        None => {
                            let a = self.reg(&e);
                            self.make(V128, |d| Op::LoadV { d, a, off });
                        }
                    }
                    return Ok(());
                }
                let a = self.reg(&e);
                let i = self.pooled(offset);
                let from = value.map(|v| self.reg(&v));
                // What is written comes from `d`; lanes are put into a copy.
                let stores = op == 11 || (88..=91).contains(&op);
                let d = if stores {
                    from.expect("a value")
                } else {
                    self.push(V128)
                };
                self.emit(Op::MemV { op: op as u8, d, a });
                self.emit(Op::More { x: m as S, v: i });
                self.emit(Op::More {
                    x: from.unwrap_or(0),
                    v: lane as u32,
                });
                self.last = None;
            }
            12 => {
                let b = self.r.bytes(16)?;
                let v = u128::from_le_bytes(b.try_into().expect("sixteen bytes"));
                let i = self.pooled(v as u64);
                self.pooled((v >> 64) as u64);
                self.make(V128, |d| Op::ConstV { d, i });
            }
            13 => {
                let lanes = self.r.bytes(16)?;
                if lanes.iter().any(|l| *l >= 32) {
                    return self.r.bad("invalid lane index");
                }
                let v = u128::from_le_bytes(lanes.try_into().expect("sixteen bytes"));
                let (b, a) = (self.pop(V128)?, self.pop(V128)?);
                let (a, b) = (self.reg(&a), self.reg(&b));
                let i = self.pooled(v as u64);
                self.pooled((v >> 64) as u64);
                let d = self.push(V128);
                self.made(d, Op::Shuffle { d, a }, Some(Op::More { x: b, v: i }));
            }
            // From one number.
            15..=20 => {
                let t = [I32, I32, I32, I64, F32, F64][op as usize - 15];
                let e = self.pop(t)?;
                let a = self.reg(&e);
                self.make(V128, |d| Op::V1 { op: op as u8, d, a });
            }
            // One lane, read or replaced.
            21..=34 => {
                let (lanes, t) = match op {
                    21..=23 => (16, I32),
                    24..=26 => (8, I32),
                    27 | 28 => (4, I32),
                    29 | 30 => (2, I64),
                    31 | 32 => (4, F32),
                    _ => (2, F64),
                };
                let lane = self.r.byte()?;
                if lane >= lanes {
                    return self.r.bad("invalid lane index");
                }
                if matches!(op, 23 | 26 | 28 | 30 | 32 | 34) {
                    let (v, e) = (self.pop(t)?, self.pop(V128)?);
                    let (v, a) = (self.reg(&v), self.reg(&e));
                    let d = self.push(V128);
                    let more = Op::More { x: v, v: 0 };
                    let b = lane as S;
                    self.made(
                        d,
                        Op::VLane {
                            op: op as u8,
                            d,
                            a,
                            b,
                        },
                        Some(more),
                    );
                } else {
                    let e = self.pop(V128)?;
                    let a = self.reg(&e);
                    let d = self.push(t);
                    let more = Op::More { x: 0, v: 0 };
                    let b = lane as S;
                    self.made(
                        d,
                        Op::VLane {
                            op: op as u8,
                            d,
                            a,
                            b,
                        },
                        Some(more),
                    );
                }
            }
            // To a number: is any, are all, a bit of each.
            83 | 99 | 100 | 131 | 132 | 163 | 164 | 195 | 196 => {
                let e = self.pop(V128)?;
                let a = self.reg(&e);
                self.make(I32, |d| Op::V1 { op: op as u8, d, a });
            }
            // Shifts by a number.
            107..=109 | 139..=141 | 171..=173 | 203..=205 => {
                let (n, e) = (self.pop(I32)?, self.pop(V128)?);
                let (b, a) = (self.reg(&n), self.reg(&e));
                self.make(V128, |d| Op::V2 {
                    op: op as u8,
                    d,
                    a,
                    b,
                });
            }
            82 => {
                let (c, b, a) = (self.pop(V128)?, self.pop(V128)?, self.pop(V128)?);
                let (a, b, c) = (self.reg(&a), self.reg(&b), self.reg(&c));
                let d = self.push(V128);
                let more = Op::More { x: c, v: 0 };
                self.made(
                    d,
                    Op::V3 {
                        op: op as u8,
                        d,
                        a,
                        b,
                    },
                    Some(more),
                );
            }
            // On one vector.
            77
            | 94
            | 95
            | 96
            | 97
            | 98
            | 103..=106
            | 116
            | 117
            | 122
            | 124..=129
            | 135..=138
            | 148
            | 160
            | 161
            | 167..=170
            | 192
            | 193
            | 199..=202
            | 224
            | 225
            | 227
            | 236
            | 237
            | 239
            | 248..=255 => {
                let e = self.pop(V128)?;
                let a = self.reg(&e);
                self.make(V128, |d| Op::V1 { op: op as u8, d, a });
            }
            // On two.
            14
            | 35..=81
            | 101
            | 102
            | 110..=115
            | 118..=121
            | 123
            | 130
            | 133
            | 134
            | 142..=147
            | 149..=153
            | 155..=159
            | 174
            | 177
            | 181..=186
            | 188..=191
            | 206
            | 209
            | 213..=223
            | 228..=235
            | 240..=247 => {
                let (b, a) = (self.pop(V128)?, self.pop(V128)?);
                let (a, b) = (self.reg(&a), self.reg(&b));
                self.make(V128, |d| Op::V2 {
                    op: op as u8,
                    d,
                    a,
                    b,
                });
            }
            // The relaxed ones.
            0x101..=0x104 => {
                let e = self.pop(V128)?;
                let a = self.reg(&e);
                // As the exact ones that they stand for.
                let op = [248, 249, 252, 253][op as usize - 0x101];
                self.make(V128, |d| Op::V1 { op, d, a });
            }
            0x100 | 0x10d..=0x112 => {
                let (b, a) = (self.pop(V128)?, self.pop(V128)?);
                let (a, b) = (self.reg(&a), self.reg(&b));
                let op = op as u8;
                self.make(V128, |d| Op::Relaxed2 { op, d, a, b });
            }
            0x105..=0x10c | 0x113 => {
                let (c, b, a) = (self.pop(V128)?, self.pop(V128)?, self.pop(V128)?);
                let (a, b, c) = (self.reg(&a), self.reg(&b), self.reg(&c));
                let d = self.push(V128);
                let op = op as u8;
                let more = Op::More { x: c, v: 0 };
                self.made(d, Op::Relaxed3 { op, d, a, b }, Some(more));
            }
            _ => return self.r.bad(format!("illegal opcode fd {op:02x}")),
        }
        Ok(())
    }

    // ---- shared memory ----

    fn atomic(&mut self) -> Read<()> {
        let op = self.r.u32()?;
        if op == 3 {
            if self.r.byte()? != 0 {
                return self.r.bad("zero byte expected");
            }
            return Ok(());
        }
        let (i32s, i64s) = (Ty::I32, Ty::I64);
        let (size, ty) = match op {
            0 | 1 => (2, i32s),
            2 => (3, i64s),
            0x10..=0x4e => {
                let k = (op - 0x10) % 7;
                [
                    (2, i32s),
                    (3, i64s),
                    (0, i32s),
                    (1, i32s),
                    (0, i64s),
                    (1, i64s),
                    (2, i64s),
                ][k as usize]
            }
            _ => return self.r.bad(format!("illegal opcode fe {op:02x}")),
        };
        let (m, offset, at) = self.memarg(size, true)?;
        let (want, out) = match op {
            0 => (vec![at, i32s], Some(i32s)),
            1 | 2 => (vec![at, ty, i64s], Some(i32s)),
            0x10..=0x16 => (vec![at], Some(ty)),
            0x17..=0x1d => (vec![at, ty], None),
            0x1e..=0x47 => (vec![at, ty], Some(ty)),
            _ => (vec![at, ty, ty], Some(ty)),
        };
        self.expect(&want)?;
        let a = self.settle(want.len());
        self.pop_all(&want)?;
        let i = self.pooled(offset);
        self.emit(Op::Atomic { op: op as u8, a });
        self.emit(Op::More { x: m as S, v: i });
        self.last = None;
        if let Some(t) = out {
            self.push(t);
        }
        Ok(())
    }
}
