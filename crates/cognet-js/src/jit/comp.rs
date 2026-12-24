//! Makes machine code from a function's instructions.
//!
//! Every register of the interpreter keeps its place on the engine's stack.
//! On top of that, those that hold numbers in the busy parts of a function
//! get a *home* in the processor. The compiler goes through the function
//! keeping track, for each register, of what kind of value it has and where
//! that is ([`Rs`]). It does so again and again, until what it takes for true
//! at the head of each loop is so on every way there, and only then writes
//! code.
//!
//! It takes the usual case for granted: that what is added are numbers, that
//! an object has the shape it had before. Code looks whether that is so, and
//! if not it *leaves*: what is in homes is put in its place on the stack, and
//! the interpreter goes on at the same instruction. The engine remembers what
//! went wrong (`learn` in `mod.rs`), and the next version of the function is
//! made without that guess.

#[cfg(target_arch = "aarch64")]
use super::a64::*;
use super::asm::*;
use super::flow::{self, Set};
#[cfg(target_arch = "x86_64")]
use super::x64::*;
use super::*;
use crate::code::{Constant, ADD, R};
use crate::heap::P;

/// What kind of value a register has.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ty {
    Any,
    Num,
    /// A number that is whole, fits 32 bits and isn't minus zero.
    Int,
    Bool,
    Obj,
    Undef,
    Null,
    Str,
}

impl Ty {
    fn numeric(self) -> bool {
        matches!(self, Ty::Num | Ty::Int)
    }
    fn tag(self) -> i32 {
        match self {
            Ty::Undef => tag::UNDEFINED,
            Ty::Null => tag::NULL,
            Ty::Bool => tag::BOOL,
            Ty::Num | Ty::Int => tag::NUM,
            Ty::Obj => tag::OBJ,
            Ty::Str => tag::STR,
            Ty::Any => -1,
        }
    }
}

const NO_SHAPE: u32 = u32::MAX;
const NONE: u8 = u8::MAX;
/// The object's elements are where one expects them; and they can be changed.
const PLAIN: u8 = 1;
const OPEN: u8 = 2;

/// What is known about a register.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Rs {
    ty: Ty,
    /// Its value is in its home for numbers with a point,
    hf: bool,
    /// in the one for whole numbers,
    hg: bool,
    /// and in its place on the stack.
    m: bool,
    /// What is on the stack, current or not, isn't counted (a string).
    clean: bool,
    /// What is on the stack is marked as a number.
    tagged: bool,
    /// The home for whole numbers has the address of the object.
    addr: bool,
    plain: u8,
    shape: u32,
}

const ANY: Rs = Rs {
    ty: Ty::Any,
    hf: false,
    hg: false,
    m: true,
    clean: false,
    tagged: false,
    addr: false,
    plain: 0,
    shape: NO_SHAPE,
};

impl Rs {
    /// Of a register nobody wants any more.
    fn idle(self) -> Rs {
        Rs {
            clean: self.clean,
            tagged: self.tagged,
            ..ANY
        }
    }
}

#[derive(Clone, PartialEq)]
struct State {
    regs: Vec<Rs>,
    /// No prototype has changed since the code was made.
    epoch: bool,
}

/// Pieces of code for unusual cases, put after everything else.
enum Stub {
    /// Let go of the counted value at an address, and come back.
    Drop {
        at: Label,
        back: Label,
        b: G,
        off: i32,
    },
    /// Count one more use of what `g` points to.
    Count {
        at: Label,
        back: Label,
        g: G,
    },
    Leave {
        at: Label,
        info: u32,
        dirty: Vec<Dirty>,
    },
    /// Have the engine do the instruction, as [`Comp::light`] does.
    Light {
        at: Label,
        back: Label,
        pc: usize,
        dirty: Vec<Dirty>,
        leave: Label,
    },
    Edge {
        at: Label,
        pc: usize,
        to: usize,
        st: Box<State>,
    },
    /// Look after memory and time.
    Pause {
        at: Label,
        back: Label,
        pc: usize,
        st: Box<State>,
    },
    ToInt {
        at: Label,
        back: Label,
        d: G,
        s: F,
    },
    /// Make room for one more property of the object at `g`.
    Grow {
        at: Label,
        back: Label,
        g: G,
    },
    /// Let go of what the function on top had besides the usual.
    More {
        at: Label,
        back: Label,
    },
    /// Leave if the number is minus zero.
    MinusZero {
        at: Label,
        back: Label,
        f: F,
        leave: Label,
    },
    /// Leave if either is less than 0.
    AnyMinus {
        at: Label,
        back: Label,
        a: G,
        b: G,
        leave: Label,
    },
}

/// A register whose value must be put back on the stack.
struct Dirty {
    r: R,
    /// In which home, and of which kind.
    fp: bool,
    home: u8,
    clean: bool,
    tagged: bool,
}

/// Functions called from machine code that leave the homes alone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Aid {
    Drop,
    Grow,
    More,
    Light,
    Truthy,
    Same,
    ToInt,
    Rest,
    Math(MathFn),
    Known(Known),
}

pub struct Comp<'a> {
    a: Asm,
    vm: &'a Vm,
    code: &'a Code,
    learned: &'a Learned,
    /// What the registers hold right now, to guess from.
    peek: &'a [Value],
    version: usize,
    out: usize,
    st: State,
    /// What is so at the beginning of each stretch of code.
    ins: Vec<Option<State>>,
    /// What each way to a stretch brings along.
    ways: Vec<Vec<(usize, bool, State)>>,
    /// Going a second way from the same instruction.
    side: bool,
    /// Instructions something jumps to.
    leader: Vec<bool>,
    header: Vec<bool>,
    labels: Vec<Label>,
    /// How deep in loops each instruction is.
    depth: Vec<u8>,
    want: Vec<Set>,
    fh: Vec<u8>,
    gh: Vec<u8>,
    weight_f: Vec<u64>,
    weight_g: Vec<u64>,
    stubs: Vec<Stub>,
    pub exits: Vec<Exit>,
    aids: Vec<(Aid, Label)>,
    out_label: Label,
    /// Goes on with a function that was just called.
    go_label: Label,
    now: usize,
    /// What this instruction probably gets.
    expected: Option<Value>,
    /// Nothing gets past this instruction.
    dead: bool,
    dry: bool,
    pub loops: Vec<(u32, u32)>,
    roots: Vec<usize>,
    /// Values the registers might have, going by those the program has now.
    guesses: Vec<Value>,
    /// How many scopes were begun since the function did.
    scopes: Option<u16>,
    env: Option<u32>,
    /// Functions that are called directly, and their code.
    pins: Vec<u32>,
    codes: Vec<Rc<Code>>,
}

/// Too much to be worth it.
const MOST_OPS: usize = 12_000;

fn slot(r: R) -> i32 {
    r as i32 * 16
}

impl<'a> Comp<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        vm: &'a Vm,
        code: &'a Code,
        learned: &'a Learned,
        peek: &'a [Value],
        env: Option<u32>,
        version: usize,
        out: usize,
    ) -> Option<Comp<'a>> {
        let n = code.ops.len();
        if n > MOST_OPS || code.registers > 250 {
            return None;
        }
        let mut leader = vec![false; n + 1];
        let mut header = vec![false; n + 1];
        let mut depth = vec![0u8; n + 1];
        let mut roots = vec![0];
        roots.extend(&learned.roots);
        for r in &roots {
            leader[*r] = true;
        }
        for (pc, op) in code.ops.iter().enumerate() {
            if let Some(t) = flow::target(*op) {
                leader[t] = true;
                leader[pc + 1] = true;
                if t <= pc {
                    header[t] = true;
                    for d in &mut depth[t..=pc] {
                        *d = d.saturating_add(1).min(6);
                    }
                }
            } else if flow::ends(*op) {
                leader[pc + 1] = true;
            }
        }
        let regs = code.registers as usize + 3;
        let mut a = Asm::default();
        let labels = (0..=n).map(|_| a.label()).collect();
        let (out_label, go_label) = (a.label(), a.label());
        Some(Comp {
            a,
            vm,
            code,
            learned,
            peek,
            version,
            out,
            st: State {
                regs: vec![ANY; regs],
                epoch: false,
            },
            ins: vec![None; n + 1],
            ways: vec![Vec::new(); n + 1],
            side: false,
            leader,
            header,
            labels,
            depth,
            want: flow::wanted(code),
            fh: vec![NONE; regs],
            gh: vec![NONE; regs],
            weight_f: vec![0; regs],
            weight_g: vec![0; regs],
            stubs: Vec::new(),
            exits: Vec::new(),
            aids: Vec::new(),
            out_label,
            go_label,
            now: 0,
            expected: None,
            dead: false,
            dry: true,
            loops: Vec::new(),
            roots,
            guesses: Vec::new(),
            scopes: None,
            env,
            pins: Vec::new(),
            codes: Vec::new(),
        })
    }

    /// Make the code. What comes back is where the function begins.
    pub fn run(mut self) -> Option<Done> {
        // Once to see which registers need homes, once with them.
        self.settle();
        self.give_homes();
        self.settle();
        self.dry = false;
        self.forget();
        let n = self.code.ops.len();
        #[cfg(feature = "stats")]
        if std::env::var_os("CJS_JIT").is_some_and(|v| v == "2") {
            self.show();
        }
        // The way in fills parameters that weren't given.
        let entry = self.a.label();
        self.a.bind(entry);
        self.enter();
        let mut at = 0;
        let mut starts = Vec::new();
        while at < n {
            let mut end = at + 1;
            while end < n && !self.leader[end] {
                end += 1;
            }
            if self.ins[at].is_some() {
                starts.push((at, end));
            }
            at = end;
        }
        self.fresh();
        for (i, (at, end)) in starts.iter().enumerate() {
            let next = starts.get(i + 1).map(|s| s.0);
            self.a.bind(self.labels[*at]);
            self.stretch(*at, *end, next);
        }
        self.stubs();
        // Ways into the middle, for a loop that runs already.
        let heads: Vec<usize> = (0..n)
            .filter(|t| self.ins[*t].is_some() && (self.header[*t] || self.roots.contains(t)))
            .collect();
        for t in heads {
            self.loops.push((t as u32, self.a.buf.len() as u32));
            self.st = State {
                regs: vec![ANY; self.st.regs.len()],
                epoch: false,
            };
            self.now = t;
            self.convert(t, Why::Enter);
            self.a.jump(self.labels[t]);
            self.stubs();
        }
        self.write_aids();
        self.a.bind(self.go_label);
        self.a.load(Width::W64, S1, VM, jit_go());
        self.a.imm(S0, 1 << 30);
        self.a.jump_to(S1);
        self.a.bind(self.out_label);
        self.a.imm(S1, self.out as u64);
        self.a.jump_to(S1);
        if !self.a.finish() {
            return None;
        }
        Some(Done {
            entry: self.a.place(entry),
            code: self.a.buf,
            exits: self.exits,
            loops: self.loops,
            pins: self.pins,
            codes: self.codes,
        })
    }

    /// What was found out, for work on this compiler.
    #[cfg(feature = "stats")]
    fn show(&self) {
        for (pc, op) in self.code.ops.iter().enumerate() {
            if let Some(s) = &self.ins[pc] {
                eprint!("  --{}", if self.header[pc] { " loop" } else { "" });
                for (r, x) in s.regs.iter().enumerate() {
                    if r < 256 && self.want[pc].has(r as R) {
                        let on = |b, c| if b { c } else { "" };
                        eprint!(
                            " {r}:{:?}{}{}{}{}",
                            x.ty,
                            on(x.hf, "f"),
                            on(x.hg, "g"),
                            on(x.m, "m"),
                            on(x.addr, "a")
                        );
                    }
                }
                eprintln!();
            }
            eprintln!("{pc:4} {op:?} {:x}", self.learned.hints[pc]);
        }
    }

    // ---- finding out ----

    /// Go through the function until nothing new comes out.
    fn settle(&mut self) {
        let n = self.code.ops.len();
        self.ins = vec![None; n + 1];
        self.ways = vec![Vec::new(); n + 1];
        let first = State {
            regs: vec![ANY; self.st.regs.len()],
            epoch: false,
        };
        for r in self.roots.clone() {
            self.ways[r].push((usize::MAX, false, first.clone()));
        }
        for round in 0..24 {
            let mut changed = false;
            let mut at = 0;
            self.fresh();
            while at < n {
                let mut end = at + 1;
                while end < n && !self.leader[end] {
                    end += 1;
                }
                if !self.ways[at].is_empty() {
                    let mut new = self.arrive(at);
                    if let (true, Some(old)) = (round > 5, &self.ins[at]) {
                        new = self.meet(old, &new, at, false);
                    }
                    if self.ins[at].as_ref() != Some(&new) {
                        self.ins[at] = Some(new);
                        changed = true;
                        self.stretch(at, end, None);
                        self.forget();
                    }
                }
                at = end;
            }
            if !changed {
                break;
            }
        }
    }

    // ---- guessing ----

    /// Begin going through the function: what the registers have now.
    fn fresh(&mut self) {
        self.guesses.clear();
        self.guesses.extend_from_slice(self.peek);
        self.guesses
            .resize(self.st.regs.len().max(256), Value::Undefined);
        self.scopes = Some(0);
    }

    /// A value that `r` might have.
    fn guess(&self, r: R) -> Option<&Value> {
        self.guesses
            .get(r as usize)
            .filter(|v| !matches!(v, Value::Undefined | Value::Empty))
    }

    fn guess_object(&self, r: R) -> Option<&Obj> {
        match self.guess(r)? {
            Value::Obj(id) => self.vm.heap.objs.get(id.0 as usize),
            _ => None,
        }
    }

    /// The value that an instruction would get now.
    fn foresee(&self, op: Op) -> Option<Value> {
        let heap = &self.vm.heap;
        let v = match op {
            Op::Move { s, .. } => self.guess(s)?,
            Op::Get { o, ic, .. } => {
                let x = match self.guess(o) {
                    Some(Value::Str(_)) => {
                        heap.objs.get(heap.protos.0[P::String as usize].0 as usize)
                    }
                    _ => self.guess_object(o),
                };
                let seen = self.seen(ic);
                let c = match x {
                    Some(x) => seen.iter().find(|c| c.shape == x.shape),
                    None => seen.iter().find(|c| c.holder != OWN),
                }?;
                let x = if c.holder == OWN {
                    x?
                } else {
                    heap.objs.get(c.holder as usize)?
                };
                x.slots.get(c.slot as usize)?
            }
            Op::GetGlobal { ic, .. } => {
                let c = self.code.caches[ic as usize].get();
                if c.holder == LEXICAL {
                    &self.vm.lexical.get(c.slot as usize)?.1
                } else {
                    let g = heap.obj(self.vm.global);
                    g.slots
                        .get(c.slot as usize)
                        .filter(|_| c.shape == g.shape)?
                }
            }
            Op::GetEnv { depth, slot, .. } | Op::GetEnvChecked { depth, slot, .. } => {
                // Only scopes that were there before the function began.
                let up = depth.checked_sub(self.scopes?)?;
                let mut e = heap.envs.get(self.env? as usize)?;
                for _ in 0..up {
                    e = heap.envs.get(e.parent as usize)?;
                }
                e.vals.get(slot as usize)?
            }
            Op::GetAt { o, k, .. } => {
                let x = self.guess_object(o)?;
                let i = match self.guess(k) {
                    Some(Value::Num(i)) => *i as usize,
                    _ => 0,
                };
                x.elems.get(i).or(x.elems.first())?
            }
            _ => return None,
        };
        Some(v.clone())
    }

    fn note_guess(&mut self, op: Op) {
        match op {
            Op::PushEnv { .. } => self.scopes = self.scopes.map(|n| n + 1),
            Op::PopEnv { n } => self.scopes = self.scopes.and_then(|x| x.checked_sub(n)),
            Op::RestoreEnv { .. } => self.scopes = None,
            _ => {}
        }
        let new = self.expected.take();
        let e = flow::effect(op);
        if new.is_none() && !e.sure {
            return;
        }
        for r in 0..self.guesses.len().min(256) {
            if e.writes.has(r as R) {
                self.guesses[r] = Value::Undefined;
            }
        }
        if let (
            Some(v),
            Op::Move { d, .. }
            | Op::Get { d, .. }
            | Op::GetGlobal { d, .. }
            | Op::GetEnv { d, .. }
            | Op::GetEnvChecked { d, .. }
            | Op::GetAt { d, .. },
        ) = (new, op)
        {
            self.guesses[d as usize] = v;
        }
    }

    /// Drop code that was only made to see what comes out.
    fn forget(&mut self) {
        // The first labels are the instructions', and the two after them.
        self.a.clear(self.labels.len() + 2);
        self.stubs.clear();
        self.exits.clear();
        self.aids.clear();
        self.pins.clear();
        self.codes.clear();
    }

    /// What is so at `t`, from all the ways there.
    fn arrive(&self, t: usize) -> State {
        let mut there: Option<State> = None;
        let mut back: Option<State> = None;
        for (from, _, s) in &self.ways[t] {
            let to = if *from != usize::MAX && *from >= t {
                &mut back
            } else {
                &mut there
            };
            *to = Some(match to {
                Some(x) => self.meet(x, s, t, false),
                None => s.clone(),
            });
        }
        let mut s = match (there, back) {
            (Some(a), Some(b)) => self.meet(&a, &b, t, true),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => unreachable!(),
        };
        for (i, r) in s.regs.iter_mut().enumerate() {
            if i > 255 || !self.want[t].has(i as R) {
                *r = r.idle();
            } else if r.ty != Ty::Any && self.learned.odd_head(t, i) {
                *r = ANY;
            } else if r.ty == Ty::Int && self.learned.wide_head(t, i) {
                r.ty = Ty::Num;
                if r.hg && !r.hf && !r.m {
                    (r.hf, r.m) = (self.fh_of(i), !self.fh_of(i));
                }
                r.hg = false;
            }
        }
        s
    }

    /// What is so on both ways. With `head`, `b` is the way back to the head
    /// of a loop: what is a number there may well have been one before.
    fn meet(&self, a: &State, b: &State, t: usize, head: bool) -> State {
        let mut out = a.clone();
        out.epoch &= b.epoch;
        for (i, (x, y)) in out.regs.iter_mut().zip(&b.regs).enumerate() {
            let (p, q) = (*x, *y);
            let ty = if p.ty == q.ty {
                p.ty
            } else if p.ty.numeric() && q.ty.numeric() {
                if head && q.ty == Ty::Int && !self.learned.wide_head(t, i) {
                    Ty::Int
                } else {
                    Ty::Num
                }
            } else if head && p.ty == Ty::Any && q.ty.numeric() && !self.learned.odd_head(t, i) {
                if self.learned.wide_head(t, i) {
                    Ty::Num
                } else {
                    q.ty
                }
            } else {
                Ty::Any
            };
            let mut r = Rs {
                ty,
                hf: p.hf && q.hf,
                hg: p.hg && q.hg && ty == Ty::Int,
                m: p.m && q.m,
                clean: p.clean && q.clean,
                tagged: p.tagged && q.tagged,
                addr: p.addr && q.addr && ty == Ty::Obj,
                plain: if ty == Ty::Obj { p.plain & q.plain } else { 0 },
                shape: if ty == Ty::Obj && p.shape == q.shape {
                    p.shape
                } else {
                    NO_SHAPE
                },
            };
            // It must be somewhere: best where a loop wants it.
            match ty {
                Ty::Num if !(r.hf || r.m) || (head && self.fh_of(i) && !r.hf) => {
                    (r.hf, r.m) = if self.fh_of(i) {
                        (true, r.m)
                    } else {
                        (false, true)
                    }
                }
                Ty::Int if !(r.hf || r.hg || r.m) || (head && self.gh_of(i) && !r.hg) => {
                    if self.gh_of(i) {
                        r.hg = true;
                    } else if self.fh_of(i) {
                        r.hf = true;
                    } else {
                        r.m = true;
                    }
                }
                Ty::Num | Ty::Int => {}
                _ => (r.hf, r.hg, r.m) = (false, false, true),
            }
            *x = r;
        }
        out
    }

    fn fh_of(&self, r: usize) -> bool {
        self.fh[r] != NONE
    }
    fn gh_of(&self, r: usize) -> bool {
        self.gh[r] != NONE
    }

    fn give_homes(&mut self) {
        let give = |weights: &[u64], homes: &[u8], to: &mut [u8]| {
            let mut all: Vec<usize> = (0..weights.len()).filter(|r| weights[*r] > 0).collect();
            all.sort_by_key(|r| std::cmp::Reverse(weights[*r]));
            for (r, h) in all.iter().zip(homes) {
                to[*r] = *h;
            }
        };
        give(&self.weight_f, F_HOMES, &mut self.fh);
        give(&self.weight_g, G_HOMES, &mut self.gh);
    }

    fn weigh(&mut self, r: R, fp: bool) {
        if self.dry {
            let w = 1u64 << (3 * self.depth[self.now]);
            let to = if fp {
                &mut self.weight_f
            } else {
                &mut self.weight_g
            };
            to[r as usize] += w;
        }
    }

    // ---- stretches and the ways between them ----

    /// Everything from `at` up to `end`, which no one jumps into. `next` is
    /// what comes right after it in the code.
    fn stretch(&mut self, at: usize, end: usize, next: Option<usize>) {
        self.st = self.ins[at].clone().expect("a way here");
        for pc in at..end {
            self.now = pc;
            let op = self.code.ops[pc];
            self.expected = self.foresee(op);
            self.op(pc, op);
            self.note_guess(op);
            if let Op::Jump { t } = op {
                return self.go(t as usize, next);
            }
            if flow::ends(op) || std::mem::take(&mut self.dead) {
                return;
            }
            // Those that nobody wants any more needn't be looked after.
            let e = flow::effect(op);
            for r in 0..self.st.regs.len() {
                let gone = e.reads.has(r as R) || e.writes.has(r as R);
                if gone && !self.want[pc + 1].has(r as R) {
                    self.st.regs[r] = self.st.regs[r].idle();
                }
            }
        }
        self.go(end, next);
    }

    /// Note that one gets from here to `t`, the way things are.
    fn way(&mut self, t: usize) {
        if self.dry {
            let s = self.st.clone();
            let from = self.now;
            let side = self.side;
            match (self.ways[t].iter_mut()).find(|w| w.0 == from && w.1 == side) {
                Some(w) => w.2 = s,
                None => self.ways[t].push((from, side, s)),
            }
        }
    }

    /// Go on at `t`, which is next if it is `next`.
    fn go(&mut self, t: usize, next: Option<usize>) {
        self.way(t);
        if self.dry {
            return;
        }
        if t <= self.now {
            self.pause(t);
        }
        self.convert(t, Why::Edge);
        if next != Some(t) {
            self.a.jump(self.labels[t]);
        }
    }

    /// Where to jump to in order to get to `t`.
    fn edge(&mut self, t: usize) -> Label {
        self.way(t);
        if self.dry {
            return self.a.label();
        }
        let same = t > self.now && {
            let to = self.ins[t].as_ref().expect("a way there");
            to.epoch <= self.st.epoch
                && (to.regs.iter().zip(&self.st.regs).enumerate())
                    .all(|(i, (to, from))| i > 255 || !self.want[t].has(i as R) || fits(from, to))
        };
        if same {
            return self.labels[t];
        }
        let at = self.a.label();
        self.stubs.push(Stub::Edge {
            at,
            pc: self.now,
            to: t,
            st: Box::new(self.st.clone()),
        });
        at
    }

    /// Bring everything to where it is expected at `t`.
    fn convert(&mut self, t: usize, why: Why) {
        let to = self.ins[t].clone().expect("a way there");
        for r in 0..self.st.regs.len().min(256) {
            if !self.want[t].has(r as R) {
                continue;
            }
            let want = to.regs[r];
            let r = r as R;
            if fits(&self.st.regs[r as usize], &want) {
                continue;
            }
            let has = self.st.regs[r as usize];
            match want.ty {
                Ty::Num | Ty::Int => {
                    if !has.ty.numeric() {
                        let l = self.leave_at(t, why.at(t, r));
                        self.guard(r, Ty::Num, l);
                    }
                    if want.ty == Ty::Int && self.st.regs[r as usize].ty != Ty::Int {
                        let l = self.leave_at(t, why.at(t, r));
                        self.exact(r, l);
                    }
                    if want.hg && !self.st.regs[r as usize].hg {
                        self.int(r, S0);
                    }
                    if want.hf && !self.st.regs[r as usize].hf {
                        self.float(r, X0);
                    }
                    if want.m && !self.st.regs[r as usize].m {
                        self.spill(r);
                    }
                }
                _ => {
                    if !has.m {
                        self.spill(r);
                    }
                    if want.ty != Ty::Any && self.st.regs[r as usize].ty != want.ty {
                        let l = self.leave_at(t, why.at(t, r));
                        self.guard(r, want.ty, l);
                    }
                    if want.shape != NO_SHAPE && self.st.regs[r as usize].shape != want.shape {
                        let l = self.leave_at(t, why.at(t, r));
                        let g = self.object_of(r, S2);
                        self.a.cmp_mem_imm(g, OBJ_SHAPE, want.shape as i32);
                        self.a.jump_if(Cond::Ne, l);
                    }
                    if want.addr && !self.st.regs[r as usize].addr {
                        self.object_of(r, S2);
                    }
                    let plain = want.plain & !self.st.regs[r as usize].plain;
                    if plain != 0 {
                        let l = self.leave_at(t, why.at(t, r));
                        let g = self.object_of(r, S2);
                        self.look_plain(g, want.plain & OPEN != 0, l);
                    }
                }
            }
            let has = self.st.regs[r as usize];
            if want.clean && !has.clean && has.m {
                // The value itself must be none that is counted.
                let l = self.leave_at(t, why.at(t, r));
                self.a.cmp_mem_imm(REGS, slot(r), tag::STR);
                self.a.jump_if(Cond::AboveEq, l);
                self.st.regs[r as usize].clean = true;
            } else if want.clean && !has.clean {
                // Nothing may be left that looks as if it were counted.
                self.scrub(r);
                self.a.store_imm(tag::UNDEFINED, REGS, slot(r));
            }
            if want.tagged && !self.st.regs[r as usize].tagged {
                self.a.store_imm(tag::NUM, REGS, slot(r));
            }
        }
        // Those nobody wants can still be expected to be clean.
        for r in 0..self.st.regs.len().min(256) {
            if self.want[t].has(r as R) {
                continue;
            }
            let (want, has) = (to.regs[r], self.st.regs[r]);
            if want.clean && !has.clean {
                self.scrub(r as R);
                self.a.store_imm(tag::UNDEFINED, REGS, slot(r as R));
            }
            if want.tagged && !has.tagged {
                if !has.clean && !want.clean {
                    self.scrub(r as R);
                }
                self.a.store_imm(tag::NUM, REGS, slot(r as R));
            }
        }
        if to.epoch && !self.st.epoch {
            let l = self.leave_at(t, What::Op);
            self.look_epoch(l);
        }
    }

    /// Count the round of a loop, and see now and then whether memory or time
    /// is used up.
    fn pause(&mut self, pc: usize) {
        // What nobody wants there is neither put away nor fetched again.
        for (i, s) in self.st.regs.iter_mut().enumerate() {
            if i > 255 || !self.want[pc].has(i as R) {
                *s = s.idle();
            }
        }
        let (at, back) = (self.a.label(), self.a.label());
        self.a.count32_down(VM, vm_fuel());
        self.a.jump_if(Cond::Eq, at);
        self.a.bind(back);
        self.stubs.push(Stub::Pause {
            at,
            back,
            pc,
            st: Box::new(self.st.clone()),
        });
    }

    // ---- leaving ----

    /// This was never done before, or what is known about it is out of date:
    /// leave, and find out.
    fn unknown(&mut self) {
        let l = self.leave(What::Shape);
        self.a.jump(l);
        self.dead = true;
    }

    fn leave(&mut self, what: What) -> Label {
        self.leave_at(self.now, what)
    }

    /// Where to jump to so that the interpreter goes on at `pc`.
    fn leave_at(&mut self, pc: usize, what: What) -> Label {
        let at = self.a.label();
        if self.dry {
            return at;
        }
        let wanted = |r: &usize| self.want[pc].has(*r as R);
        let all = (0..self.st.regs.len().min(256)).filter(wanted);
        let dirty = all.filter_map(|r| self.dirty(r as R)).collect();
        self.exits.push(Exit {
            pc: pc as u32,
            what,
            count: Default::default(),
        });
        self.stubs.push(Stub::Leave {
            at,
            info: self.exits.len() as u32 - 1,
            dirty,
        });
        at
    }

    /// What it takes to put a value back, if it is only in its home.
    fn dirty(&self, r: R) -> Option<Dirty> {
        let i = r as usize;
        let s = self.st.regs[i];
        (!s.m).then(|| Dirty {
            r,
            fp: s.hf,
            home: if s.hf { self.fh[i] } else { self.gh[i] },
            clean: s.clean,
            tagged: s.tagged,
        })
    }

    /// Put a value from its home back on the stack, whatever else is so.
    fn put_back(&mut self, d: &Dirty) {
        if !d.clean {
            self.drop_at(REGS, slot(d.r));
        }
        if !d.tagged {
            self.a.store_imm(tag::NUM, REGS, slot(d.r));
        }
        if d.fp {
            self.a.fstore(d.home, REGS, slot(d.r) + 8);
        } else {
            self.a.from_int(X1, d.home);
            self.a.fstore(X1, REGS, slot(d.r) + 8);
        }
    }

    fn spill(&mut self, r: R) {
        let Some(d) = self.dirty(r) else {
            return;
        };
        self.put_back(&d);
        let s = &mut self.st.regs[r as usize];
        (s.m, s.clean, s.tagged) = (true, true, true);
    }

    /// Everything still wanted goes to the stack.
    fn spill_all(&mut self, pc: usize) {
        for r in 0..self.st.regs.len().min(256) {
            if self.want[pc].has(r as R) {
                self.spill(r as R);
            }
        }
    }

    fn stubs(&mut self) {
        while !self.stubs.is_empty() {
            for s in std::mem::take(&mut self.stubs) {
                self.stub(s);
            }
        }
    }

    fn stub(&mut self, s: Stub) {
        match s {
            Stub::Drop { at, back, b, off } => {
                self.a.bind(at);
                self.a.add64_imm(S3, b, off);
                self.aid(Aid::Drop);
                self.a.jump(back);
            }
            Stub::Count { at, back, g } => {
                self.a.bind(at);
                self.a.count(g, 0, true);
                self.a.jump(back);
            }
            Stub::Leave { at, info, dirty } => {
                self.a.bind(at);
                for d in &dirty {
                    self.put_back(d);
                }
                self.a.imm(S1, self.version as u64);
                self.a.store(Width::W64, S1, VM, jit_version());
                self.a.imm(S0, (info << 8 | LEFT) as u64);
                self.a.jump(self.out_label);
            }
            Stub::Light {
                at,
                back,
                pc,
                dirty,
                leave,
            } => {
                self.a.bind(at);
                for d in &dirty {
                    self.put_back(d);
                }
                self.a.imm(ARGS[1], pc as u64);
                self.a.mov(ARGS[0], VM);
                self.aid(Aid::Light);
                self.a.cmp32_imm(S0, 0);
                self.a.jump_if(Cond::Ne, leave);
                self.a.jump(back);
            }
            Stub::Edge { at, pc, to, st } => {
                self.a.bind(at);
                self.now = pc;
                self.st = *st;
                if to <= pc {
                    self.pause(to);
                }
                self.convert(to, Why::Edge);
                self.a.jump(self.labels[to]);
            }
            Stub::Pause { at, back, pc, st } => {
                self.a.bind(at);
                self.st = *st.clone();
                self.spill_all(pc);
                self.a.imm(ARGS[1], pc as u64);
                self.a.mov(ARGS[0], VM);
                self.a.call_address(pause_address());
                self.a.cmp32_imm(S0, 0);
                self.a.jump_if(Cond::Ne, self.out_label);
                for r in 0..st.regs.len() {
                    let (was, r) = (st.regs[r], r as R);
                    if was.hf {
                        self.a.fload(self.fh[r as usize], REGS, slot(r) + 8);
                    }
                    if was.hg {
                        self.a.fload(X0, REGS, slot(r) + 8);
                        let l = self.out_label;
                        self.a.to_int32(self.gh[r as usize], X0, l);
                    }
                    if was.addr {
                        self.address(r, self.gh[r as usize]);
                    }
                }
                self.a.jump(back);
            }
            Stub::ToInt { at, back, d, s } => {
                self.a.bind(at);
                self.a.fmov(X0, s);
                self.aid(Aid::ToInt);
                self.a.mov32(d, S0);
                self.a.jump(back);
            }
            Stub::Grow { at, back, g } => {
                self.a.bind(at);
                self.a.mov(S3, g);
                self.aid(Aid::Grow);
                self.a.jump(back);
            }
            Stub::More { at, back } => {
                self.a.bind(at);
                self.a.mov(S3, FRAME);
                self.aid(Aid::More);
                self.a.jump(back);
            }
            Stub::MinusZero { at, back, f, leave } => {
                self.a.bind(at);
                self.a.bits(S0, f);
                self.a.cmp64_zero(S0);
                self.a.jump_if(Cond::Ne, leave);
                self.a.jump(back);
            }
            Stub::AnyMinus {
                at,
                back,
                a,
                b,
                leave,
            } => {
                self.a.bind(at);
                self.a.op32(Alu::Or, S3, a, b);
                self.a.cmp32_imm(S3, 0);
                self.a.jump_if(Cond::Lt, leave);
                self.a.jump(back);
            }
        }
    }

    // ---- functions that help ----

    fn aid(&mut self, w: Aid) {
        let l = match self.aids.iter().find(|x| x.0 == w) {
            Some(x) => x.1,
            None => {
                let l = self.a.label();
                self.aids.push((w, l));
                l
            }
        };
        self.a.call(l);
    }

    /// The functions behind [`Comp::aid`]: they save what the function has
    /// in homes that a call may change.
    fn write_aids(&mut self) {
        let mut gs: Vec<G> = Vec::new();
        for h in G_VOLATILE {
            if self.gh.contains(h) {
                gs.push(*h);
            }
        }
        let used = |f: &&F| self.fh.contains(f) && !F_KEPT.contains(f);
        let fs: Vec<F> = F_HOMES.iter().filter(used).copied().collect();
        for (w, l) in self.aids.clone() {
            self.a.bind(l);
            let (mut gs, mut fs) = (gs.clone(), fs.clone());
            let address = match w {
                Aid::Drop | Aid::Grow | Aid::More => {
                    // The address is in S3, and nothing else may change.
                    if w == Aid::Drop {
                        // Most are used elsewhere too.
                        let last = self.a.label();
                        self.a.load(Width::W64, S4, S3, 8);
                        self.a.count(S4, 0, false);
                        self.a.jump_if(Cond::Eq, last);
                        self.a.ret();
                        self.a.bind(last);
                        self.a.count(S4, 0, true);
                    }
                    gs.extend([S0, S1, S2]);
                    fs.extend([X0, X1]);
                    self.a.save(&gs, &fs);
                    self.a.mov(ARGS[0], S3);
                    let to = match w {
                        Aid::Drop => drop_address(),
                        Aid::Grow => grow_address(),
                        _ => more_address(),
                    };
                    self.a.call_address(to);
                    self.a.unsave(&gs, &fs);
                    continue;
                }
                Aid::ToInt => {
                    gs.extend([S1, S2, S3]);
                    fs.push(X1);
                    to_int_address()
                }
                Aid::Light => light_address(),
                Aid::Truthy => truthy_address(),
                Aid::Same => same_address(),
                Aid::Rest => rest_address(),
                Aid::Math(f) => math_address(f),
                Aid::Known(k) => known_address(k),
            };
            self.a.save(&gs, &fs);
            self.a.call_address(address);
            self.a.unsave(&gs, &fs);
        }
    }

    /// Have the engine do the instruction the way the interpreter does it.
    /// Anything can happen meanwhile.
    fn heavy(&mut self, pc: usize) {
        self.spill_all(pc);
        self.long(pc, long_address(), None);
        self.after(pc);
    }

    /// Call the engine for the instruction. S0 says whether it jumped. If it
    /// calls a function, that comes back to `back`; without one, to the
    /// interpreter.
    fn long(&mut self, pc: usize, address: u64, back: Option<Label>) {
        match back {
            Some(l) => self.a.address(ARGS[2], l),
            None => self.a.imm(ARGS[2], 0),
        }
        self.a.imm(ARGS[1], pc as u64);
        self.a.mov(ARGS[0], VM);
        self.a.call_address(address);
        self.a.cmp32_imm(S0, 1);
        self.a.jump_if(Cond::Above, self.out_label);
        self.refresh();
        if back.is_some() {
            // The loads left the comparison as it was.
            self.a.jump_if(Cond::Eq, self.go_label);
        }
    }

    fn refresh(&mut self) {
        self.a.load(Width::W64, REGS, VM, jit_regs());
        self.a.load(Width::W64, FRAME, VM, jit_frame());
    }

    /// What is still known when anything may have happened during the
    /// instruction.
    fn after(&mut self, pc: usize) {
        let e = flow::effect(self.code.ops[pc]);
        self.st.epoch = false;
        for (i, s) in self.st.regs.iter_mut().enumerate() {
            (s.hf, s.hg, s.addr, s.m) = (false, false, false, true);
            s.shape = NO_SHAPE;
            s.plain &= PLAIN;
            if i > 255 || e.writes.has(i as R) {
                *s = ANY;
            }
        }
    }

    /// Have the engine do something that can't call anything of the
    /// program's or collect memory. It works on the stack; what it reads must
    /// be there.
    fn light(&mut self, pc: usize) {
        self.light_with(pc, Aid::Light);
    }
    fn light_with(&mut self, pc: usize, aid: Aid) {
        let e = flow::effect(self.code.ops[pc]);
        for r in 0..self.st.regs.len().min(256) {
            if e.reads.has(r as R) {
                self.spill(r as R);
            }
        }
        let l = self.leave(What::Op);
        self.a.imm(ARGS[1], pc as u64);
        self.a.mov(ARGS[0], VM);
        self.aid(aid);
        self.a.cmp32_imm(S0, 0);
        self.a.jump_if(Cond::Ne, l);
        for (i, s) in self.st.regs.iter_mut().enumerate() {
            // The list of objects may be somewhere else now.
            s.addr = false;
            if i < 256 && e.writes.has(i as R) {
                *s = ANY;
            }
        }
    }

    // ---- values ----

    fn ty(&self, r: R) -> Ty {
        self.st.regs[r as usize].ty
    }

    fn hint(&self, pc: usize, h: u16) -> bool {
        self.learned.hints[pc] & h != 0
    }

    /// Leave unless the value on the stack is of this kind.
    fn guard(&mut self, r: R, ty: Ty, leave: Label) {
        self.a.cmp_mem_imm(REGS, slot(r), ty.tag());
        self.a.jump_if(Cond::Ne, leave);
        let s = &mut self.st.regs[r as usize];
        s.ty = ty;
        s.clean = ty != Ty::Str;
        s.tagged = ty == Ty::Num;
    }

    /// Let go of a counted value on the stack, if there is one.
    fn scrub(&mut self, r: R) {
        self.drop_at(REGS, slot(r));
        self.st.regs[r as usize].clean = true;
    }

    fn drop_at(&mut self, b: G, off: i32) {
        let (at, back) = (self.a.label(), self.a.label());
        self.a.cmp_mem_imm(b, off, tag::STR);
        self.a.jump_if(Cond::AboveEq, at);
        self.a.bind(back);
        self.stubs.push(Stub::Drop { at, back, b, off });
    }

    /// A number in a register for them: its home, or `x` if it has none.
    /// Leaves if it isn't one.
    fn float(&mut self, r: R, x: F) -> F {
        self.weigh(r, true);
        let i = r as usize;
        if !self.st.regs[i].ty.numeric() {
            let l = self.leave(What::Op);
            self.guard(r, Ty::Num, l);
        }
        let s = self.st.regs[i];
        let home = self.fh[i];
        if s.hf {
            return home;
        }
        let d = if home != NONE { home } else { x };
        if s.hg {
            self.a.from_int(d, self.gh[i]);
        } else {
            self.a.fload(d, REGS, slot(r) + 8);
        }
        self.st.regs[i].hf = home != NONE;
        d
    }

    /// A register that is known to be a whole number.
    fn int(&mut self, r: R, x: G) -> G {
        self.weigh(r, false);
        let i = r as usize;
        let s = self.st.regs[i];
        debug_assert_eq!(s.ty, Ty::Int);
        let home = self.gh[i];
        if s.hg {
            return home;
        }
        let d = if home != NONE { home } else { x };
        let f = if s.hf {
            self.fh[i]
        } else {
            self.a.fload(X1, REGS, slot(r) + 8);
            X1
        };
        let l = self.out_label;
        self.a.to_int32(d, f, l);
        self.st.regs[i].hg = home != NONE;
        d
    }

    /// Find out that a number is a whole one, or leave.
    fn exact(&mut self, r: R, leave: Label) {
        let i = r as usize;
        let home = self.gh[i];
        let d = if home != NONE { home } else { S0 };
        let f = if self.st.regs[i].hf {
            self.fh[i]
        } else {
            self.a.fload(X0, REGS, slot(r) + 8);
            X0
        };
        self.a.to_int_exact(d, f, leave);
        let (at, back) = (self.a.label(), self.a.label());
        self.a.cmp32_imm(d, 0);
        self.a.jump_if(Cond::Eq, at);
        self.a.bind(back);
        self.stubs.push(Stub::MinusZero { at, back, f, leave });
        let s = &mut self.st.regs[i];
        s.ty = Ty::Int;
        s.hg = home != NONE;
    }

    /// A place in an array: a whole number, or it leaves.
    fn place(&mut self, r: R, x: G) -> G {
        let i = r as usize;
        if self.st.regs[i].ty != Ty::Int {
            let f = self.float(r, X0);
            self.weigh(r, false);
            let l = self.leave(What::Op);
            if self.gh[i] != NONE {
                self.exact(r, l);
                return self.gh[i];
            }
            self.a.to_int_exact(x, f, l);
            return x;
        }
        self.int(r, x)
    }

    /// `ToInt32` of a number.
    fn bits32(&mut self, r: R, x: G) -> G {
        if self.st.regs[r as usize].ty == Ty::Int {
            return self.int(r, x);
        }
        let f = self.float(r, X1);
        let (at, back) = (self.a.label(), self.a.label());
        self.a.to_int32(x, f, at);
        self.a.bind(back);
        self.stubs.push(Stub::ToInt {
            at,
            back,
            d: x,
            s: f,
        });
        x
    }

    /// Where a number for `d` is best worked out.
    fn float_for(&mut self, d: R) -> F {
        self.weigh(d, true);
        match self.fh[d as usize] {
            NONE => X0,
            h => h,
        }
    }

    /// `d` is the number in `f` from now on.
    fn have_float(&mut self, d: R, f: F) {
        let i = d as usize;
        let home = self.fh[i];
        let old = self.st.regs[i];
        let mut s = Rs {
            ty: Ty::Num,
            hf: true,
            m: false,
            ..old.idle()
        };
        if home != NONE {
            self.a.fmov(home, f);
        } else {
            if !old.clean {
                self.scrub(d);
            }
            if !old.tagged {
                self.a.store_imm(tag::NUM, REGS, slot(d));
            }
            self.a.fstore(f, REGS, slot(d) + 8);
            (s.hf, s.m, s.clean, s.tagged) = (false, true, true, true);
        }
        self.st.regs[i] = s;
    }

    fn int_for(&mut self, d: R) -> G {
        self.weigh(d, false);
        match self.gh[d as usize] {
            NONE => S0,
            h => h,
        }
    }

    fn have_int(&mut self, d: R, g: G) {
        let i = d as usize;
        let home = self.gh[i];
        if home != NONE {
            if home != g {
                self.a.mov32(home, g);
            }
            self.st.regs[i] = Rs {
                ty: Ty::Int,
                hg: true,
                m: false,
                ..self.st.regs[i].idle()
            };
        } else {
            let f = match self.fh[i] {
                NONE => X0,
                h => h,
            };
            self.a.from_int(f, g);
            self.have_float(d, f);
            self.st.regs[i].ty = Ty::Int;
        }
    }

    /// `d` is on the stack now, as this.
    fn have(&mut self, d: R, ty: Ty) {
        self.st.regs[d as usize] = Rs {
            ty,
            clean: !matches!(ty, Ty::Any | Ty::Str),
            tagged: ty.numeric(),
            ..ANY
        };
    }

    /// `d` is a value with nothing to it but its kind.
    fn have_tag(&mut self, d: R, ty: Ty) {
        if !self.st.regs[d as usize].clean {
            self.scrub(d);
        }
        self.a.store_imm(ty.tag(), REGS, slot(d));
        self.have(d, ty);
    }

    /// `d` is the truth value in `g` (all 64 bits), which isn't S3 or S4.
    fn have_bool(&mut self, d: R, g: G) {
        self.have_tag(d, Ty::Bool);
        self.a.store(Width::W64, g, REGS, slot(d) + 8);
    }

    /// Copy the value at an address to `d`. `b` isn't S0, S1, S3 or S4.
    fn copy_to(&mut self, d: R, b: G, off: i32) {
        self.a.load(Width::W64, S0, b, off);
        self.a.load(Width::W64, S1, b, off + 8);
        self.count_up();
        if !self.st.regs[d as usize].clean {
            self.scrub(d);
        }
        self.a.store(Width::W64, S0, REGS, slot(d));
        self.a.store(Width::W64, S1, REGS, slot(d) + 8);
        self.have(d, Ty::Any);
    }

    /// The value in S0 and S1 is used once more.
    fn count_up(&mut self) {
        let (at, back) = (self.a.label(), self.a.label());
        self.a.cmp32_imm(S0, tag::STR);
        self.a.jump_if(Cond::AboveEq, at);
        self.a.bind(back);
        self.stubs.push(Stub::Count { at, back, g: S1 });
    }

    /// The value at an address goes to `d`, straight to its home if it will
    /// be used as a number. It looks whether it is of the kind it had before.
    fn fetch(&mut self, pc: usize, d: R, b: G, off: i32) {
        let ty = self.probably(pc, d);
        if ty == Ty::Any {
            return self.copy_to(d, b, off);
        }
        let l = self.leave(What::Guess);
        self.a.cmp_mem_imm(b, off, ty.tag());
        self.a.jump_if(Cond::Ne, l);
        if ty == Ty::Num {
            let f = self.float_for(d);
            self.a.fload(f, b, off + 8);
            self.have_float(d, f);
            return;
        }
        self.a.load(Width::W64, S1, b, off + 8);
        if ty == Ty::Str {
            self.a.count(S1, 0, true);
        }
        self.have_tag(d, ty);
        self.a.store(Width::W64, S1, REGS, slot(d) + 8);
    }

    /// The kind of value that `d` is about to get, if there is one to expect.
    fn probably(&self, pc: usize, d: R) -> Ty {
        if self.hint(pc, GENERAL) {
            return Ty::Any;
        }
        match self.expected {
            Some(Value::Num(_)) => Ty::Num,
            Some(Value::Obj(_)) => Ty::Obj,
            Some(Value::Str(_)) => Ty::Str,
            None | Some(Value::Undefined | Value::Empty) if self.used_as_number(pc, d) => Ty::Num,
            _ => Ty::Any,
        }
    }

    /// Whether the next thing done with `d` is to calculate.
    fn used_as_number(&self, pc: usize, d: R) -> bool {
        use Op::*;
        for at in pc + 1..(pc + 24).min(self.code.ops.len()) {
            if self.leader[at] {
                return false;
            }
            let op = self.code.ops[at];
            let e = flow::effect(op);
            if e.reads.has(d) {
                let odd = self.learned.hints[at] & (LONG | TEXT) != 0;
                return !odd
                    && match op {
                        Sub { .. } | Mul { .. } | Div { .. } | Mod { .. } => true,
                        BitAnd { .. } | BitOr { .. } | BitXor { .. } => true,
                        Shl { .. } | Shr { .. } | UShr { .. } => true,
                        BitAndI { .. } | ShrI { .. } | ShlI { .. } | UShrI { .. } => true,
                        BitOrI { .. } | AddI { .. } | MulI { .. } | Neg { .. } => true,
                        Inc { .. } | Dec { .. } | PostInc { .. } | PostDec { .. } => true,
                        Lt { .. } | Le { .. } | Gt { .. } | Ge { .. } => true,
                        JLt { .. } | JLe { .. } | JGt { .. } | JGe { .. } => true,
                        JNotLt { .. } | JNotLe { .. } | JNotGt { .. } | JNotGe { .. } => true,
                        JLtI { .. } | JLeI { .. } | JGtI { .. } | JGeI { .. } => true,
                        JNotLtI { .. } | JNotLeI { .. } | JNotGtI { .. } => true,
                        JNotGeI { .. } => true,
                        Add { a, b, .. } => {
                            let o = if a == d { b } else { a };
                            self.ty(o).numeric() || o == d
                        }
                        _ => false,
                    };
            }
            if !e.sure || e.writes.has(d) || flow::target(op).is_some() {
                return false;
            }
        }
        false
    }

    /// Write the value of `s` to memory that isn't on the stack. `b` isn't
    /// S0, S1, S3 or S4. Lets go of what was there if `old`.
    fn store_to(&mut self, s: R, b: G, off: i32, old: bool) {
        let i = s as usize;
        let ty = self.st.regs[i].ty;
        match ty {
            Ty::Num | Ty::Int => {
                let f = self.float(s, X0);
                if old {
                    self.drop_at(b, off);
                }
                self.a.store_imm(tag::NUM, b, off);
                self.a.fstore(f, b, off + 8);
            }
            Ty::Undef | Ty::Null => {
                if old {
                    self.drop_at(b, off);
                }
                self.a.store_imm(ty.tag(), b, off);
            }
            _ => {
                self.a.load(Width::W64, S1, REGS, slot(s) + 8);
                if ty == Ty::Any {
                    self.a.load(Width::W64, S0, REGS, slot(s));
                    self.count_up();
                } else if ty == Ty::Str {
                    self.a.count(S1, 0, true);
                }
                if old {
                    self.drop_at(b, off);
                }
                if ty == Ty::Any {
                    self.a.store(Width::W64, S0, b, off);
                } else {
                    self.a.store_imm(ty.tag(), b, off);
                }
                self.a.store(Width::W64, S1, b, off + 8);
            }
        }
    }

    // ---- objects ----

    /// The address of the object in `r`. Leaves if it isn't one. The result
    /// is its home, or `x`; uses S3.
    fn object_of(&mut self, r: R, x: G) -> G {
        self.weigh(r, false);
        let i = r as usize;
        if self.st.regs[i].ty != Ty::Obj {
            let l = self.leave(What::Op);
            self.guard(r, Ty::Obj, l);
        }
        let home = self.gh[i];
        if self.st.regs[i].addr {
            return home;
        }
        let d = if home != NONE { home } else { x };
        self.address(r, d);
        self.st.regs[i].addr = home != NONE;
        d
    }

    fn address(&mut self, r: R, d: G) {
        self.a.load(Width::W32, d, REGS, slot(r) + 8);
        self.a.load(Width::W64, S3, VM, vm_objs());
        self.a.object(d, S3, d);
    }

    /// The address of an object whose number is known.
    fn known_object(&mut self, id: u32, d: G) {
        self.a.load(Width::W64, d, VM, vm_objs());
        self.a.add64_imm(d, d, id as i32 * OBJ_SIZE as i32);
    }

    fn look_epoch(&mut self, leave: Label) {
        self.a
            .cmp_mem_imm(VM, vm_epoch(), self.vm.heap.epoch as i32);
        self.a.jump_if(Cond::Ne, leave);
        self.st.epoch = true;
    }

    fn look_plain(&mut self, g: G, write: bool, leave: Label) {
        let odd = if write {
            flag::EXOTIC | flag::FROZEN
        } else {
            flag::EXOTIC
        };
        self.a.load(Width::U16, S0, g, OBJ_FLAGS);
        self.a.test_imm(S0, odd as i32);
        self.a.jump_if(Cond::Ne, leave);
    }

    /// Shapes seen at this place, best guess first.
    fn seen(&self, ic: u32) -> Vec<Cache> {
        let mut all = self.all_seen(ic);
        all.retain(|c| c.holder != TYPED);
        all
    }
    fn all_seen(&self, ic: u32) -> Vec<Cache> {
        let c = self.code.caches[ic as usize].get();
        let mut all: Vec<Cache> = self.learned.pics.get(&ic).cloned().unwrap_or_default();
        if c.shape != u32::MAX && !all.iter().any(|x| x.shape == c.shape) {
            all.insert(0, c);
        }
        let now = self.vm.heap.epoch;
        all.retain(|c| c.holder == OWN || c.epoch == now);
        all.truncate(MOST_SHAPES);
        all
    }

    fn get(&mut self, pc: usize, d: R, o: R, ic: u32) {
        let text = self.is_text(pc, o);
        let seen = self.seen(ic);
        if self.hint(pc, LONG) || !(text || self.maybe(o, Ty::Obj)) {
            // It may have a getter, whose registers are behind all others.
            let base = self.code.registers as R;
            return self.begin(pc, get_address(), d, base, false);
        }
        if self.hint(pc, MANY) {
            // Too many shapes: look it up, which leaves the homes alone.
            if !self.st.regs[o as usize].m {
                return self.heavy(pc);
            }
            return self.light(pc);
        }
        if seen.is_empty() {
            return self.unknown();
        }
        let g = if text {
            if self.ty(o) != Ty::Str {
                let l = self.leave(What::Op);
                self.guard(o, Ty::Str, l);
            }
            self.known_object(self.vm.heap.protos.0[P::String as usize].0, S2);
            S2
        } else {
            self.object_of(o, S2)
        };
        let known = self.st.regs[o as usize].shape;
        if let (false, Some(c)) = (text, seen.iter().find(|c| c.shape == known)) {
            let c = *c;
            self.holder(g, &c);
        } else if let [c] = seen[..] {
            let l = self.leave(What::Shape);
            self.a.cmp_mem_imm(g, OBJ_SHAPE, c.shape as i32);
            self.a.jump_if(Cond::Ne, l);
            if !text {
                self.st.regs[o as usize].shape = c.shape;
            }
            self.holder(g, &c);
        } else {
            let done = self.a.label();
            let epoch = self.st.epoch;
            for (i, c) in seen.iter().enumerate() {
                let next = if i + 1 == seen.len() {
                    self.leave(What::Shape)
                } else {
                    self.a.label()
                };
                self.a.cmp_mem_imm(g, OBJ_SHAPE, c.shape as i32);
                self.a.jump_if(Cond::Ne, next);
                self.holder(g, c);
                if i + 1 < seen.len() {
                    self.a.jump(done);
                    self.a.bind(next);
                    self.st.epoch = epoch;
                }
            }
            self.st.epoch = epoch;
            self.a.bind(done);
        }
        self.fetch(pc, d, S2, 0);
    }

    /// Put the address of the property that `c` tells of in S2. `g` is the
    /// object it was asked of.
    fn holder(&mut self, g: G, c: &Cache) {
        if c.holder == OWN {
            self.a.load(Width::W64, S2, g, obj_slots());
        } else {
            if !self.st.epoch {
                let l = self.leave(What::Shape);
                self.look_epoch(l);
            }
            self.known_object(c.holder, S2);
            self.a.load(Width::W64, S2, S2, obj_slots());
        }
        if c.slot > 0 {
            self.a.add64_imm(S2, S2, c.slot as i32 * 16);
        }
    }

    /// Whether the register may be of this kind, for all that is known.
    fn maybe(&self, r: R, ty: Ty) -> bool {
        let t = self.ty(r);
        t == Ty::Any || t == ty || (ty == Ty::Num && t == Ty::Int)
    }

    fn set(&mut self, pc: usize, o: R, s: R, ic: u32) {
        let seen = self.seen(ic);
        if self.hint(pc, LONG | MANY) || !self.maybe(o, Ty::Obj) {
            // It may have a setter. What that gives goes where nobody looks.
            let base = self.code.registers as R;
            return self.begin(pc, set_address(), base, base, false);
        }
        if seen.is_empty() {
            return self.unknown();
        }
        let g = self.object_of(o, S2);
        let known = self.st.regs[o as usize].shape;
        let one = seen.iter().find(|c| c.shape == known).copied();
        let one = one.or(if seen.len() == 1 { Some(seen[0]) } else { None });
        if let Some(c) = one {
            if known != c.shape {
                let l = self.leave(What::Shape);
                self.a.cmp_mem_imm(g, OBJ_SHAPE, c.shape as i32);
                self.a.jump_if(Cond::Ne, l);
            }
            if c.holder == OWN {
                self.st.regs[o as usize].shape = c.shape;
                self.a.load(Width::W64, S2, g, obj_slots());
                self.store_to(s, S2, c.slot as i32 * 16, true);
            } else {
                self.add_property(g, s, &c, true);
                self.st.regs[o as usize].shape = c.slot;
            }
            return;
        }
        // The value may go to its home on the way, which must be so for all.
        if self.ty(s).numeric() {
            self.float(s, X0);
        }
        let done = self.a.label();
        let mut added = false;
        for (i, c) in seen.iter().enumerate() {
            let next = if i + 1 == seen.len() {
                self.leave(What::Shape)
            } else {
                self.a.label()
            };
            self.a.cmp_mem_imm(g, OBJ_SHAPE, c.shape as i32);
            self.a.jump_if(Cond::Ne, next);
            let epoch = self.st.epoch;
            if c.holder == OWN {
                self.a.load(Width::W64, S2, g, obj_slots());
                self.store_to(s, S2, c.slot as i32 * 16, true);
            } else {
                self.add_property(g, s, c, true);
                added = true;
            }
            self.st.epoch = epoch;
            if i + 1 < seen.len() {
                self.a.jump(done);
                self.a.bind(next);
            }
        }
        self.a.bind(done);
        if added {
            self.forget_shapes();
        }
    }

    /// Any object may have another shape than before.
    fn forget_shapes(&mut self) {
        for s in &mut self.st.regs {
            s.shape = NO_SHAPE;
        }
    }

    /// One more property for the object at `g`.
    fn add_property(&mut self, g: G, s: R, c: &Cache, look: bool) {
        if look {
            let l = self.leave(What::Shape);
            if !self.st.epoch {
                self.look_epoch(l);
            }
            self.a.load(Width::U16, S0, g, OBJ_FLAGS);
            self.a.test_imm(S0, (flag::FIXED | flag::PROTO) as i32);
            self.a.jump_if(Cond::Ne, l);
        }
        // Is there room in its list?
        let (at, back) = (self.a.label(), self.a.label());
        self.a.load(Width::W64, S0, g, obj_slots_len());
        self.a.cmp64_mem(S0, g, obj_slots_cap());
        self.a.jump_if(Cond::Eq, at);
        self.a.bind(back);
        self.stubs.push(Stub::Grow { at, back, g });
        self.a.add64_imm(S1, S0, 1);
        self.a.store(Width::W64, S1, g, obj_slots_len());
        self.a.store32_imm(c.slot as i32, g, OBJ_SHAPE);
        self.a.load(Width::W64, S1, VM, vm_bytes());
        self.a.add64_imm(S1, S1, 16);
        self.a.store(Width::W64, S1, VM, vm_bytes());
        self.a.load(Width::W64, S1, g, obj_slots());
        self.a.index(S2, S1, S0, 4);
        self.store_to(s, S2, 0, false);
        self.forget_shapes();
    }

    /// The address of element `k` of `o` in S2, if it is there.
    /// Where it isn't, on to `other`, or it leaves.
    fn element(&mut self, o: R, k: R, write: bool, other: Option<Label>) {
        // First the place, as it may change what is in S2.
        let i = self.place(k, S1);
        let g = self.object_of(o, S2);
        let need = if write { PLAIN | OPEN } else { PLAIN };
        if self.st.regs[o as usize].plain & need != need {
            let l = self.leave(What::Element);
            self.look_plain(g, write, l);
            self.st.regs[o as usize].plain |= need;
        }
        let l = other.unwrap_or_else(|| self.leave(What::Element));
        self.a.load(Width::W64, S0, g, obj_elems_len());
        // As numbers without a sign, one below 0 is very large.
        self.a.cmp32(i, S0);
        self.a.jump_if(Cond::AboveEq, l);
        self.a.load(Width::W64, S3, g, obj_elems());
        self.a.index(S2, S3, i, 4);
        if other.is_some() || write {
            self.a.cmp_mem_imm(S2, 0, tag::EMPTY);
            self.a.jump_if(Cond::Eq, l);
        }
    }

    /// Where a short way comes to an end: the engine does the instruction,
    /// which reads these registers, without calling anything. After that it
    /// goes on at `back`, as if the short way had done it.
    fn aside(&mut self, at: Label, back: Label, pc: usize, reads: &[R]) {
        let leave = self.leave(What::Op);
        let dirty = reads.iter().filter_map(|r| self.dirty(*r)).collect();
        self.stubs.push(Stub::Light {
            at,
            back,
            pc,
            dirty,
            leave,
        });
    }

    /// The same for typed arrays: the address, without the element's size
    /// taken into account, in S2, and the place in the returned register.
    fn typed_element(&mut self, o: R, k: R, e: Elem) {
        let i = self.place(k, S1);
        let g = self.object_of(o, S2);
        let l = self.leave(What::Element);
        // S4 the array's own data, S3 its buffer's.
        self.a.load(Width::U8, S0, g, OBJ_KIND);
        self.a.cmp32_imm(S0, KIND_TYPED as i32);
        self.a.jump_if(Cond::Ne, l);
        self.a.load(Width::W64, S4, g, OBJ_KIND + 8);
        self.a.load(Width::U8, S0, S4, typed_elem());
        self.a.cmp32_imm(S0, e as i32);
        self.a.jump_if(Cond::Ne, l);
        self.a.cmp_mem_imm(S4, typed_length(), 1);
        self.a.jump_if(Cond::Ne, l);
        self.a.load(Width::W64, S0, S4, typed_length() + 8);
        self.a.cmp32(i, S0);
        self.a.jump_if(Cond::AboveEq, l);
        self.a.load(Width::W32, S2, S4, typed_buffer());
        self.a.load(Width::W64, S3, VM, vm_objs());
        self.a.object(S2, S3, S2);
        self.a.load(Width::W64, S3, S2, OBJ_KIND + 8);
        self.a.cmp_mem_imm(S3, buffer_max(), 0);
        self.a.jump_if(Cond::Ne, l);
        // Where it ends must be within the buffer: S0 is the length.
        let shift = e.size().trailing_zeros() as u8;
        self.a.load(Width::W64, S2, S4, typed_offset());
        if shift > 0 {
            self.a.shl64(S0, shift);
        }
        self.a.add64(S0, S2);
        self.a.cmp64_mem(S0, S3, buffer_len());
        self.a.jump_if(Cond::Above, l);
        self.a.load(Width::W64, S0, S3, buffer_data());
        self.a.add64(S2, S0);
        self.a.index(S2, S2, i, shift);
    }

    fn typed_hint(&self, pc: usize, o: R) -> Option<Elem> {
        let n = self.learned.hints[pc] >> ELEM_SHIFT;
        let e = if n > 0 {
            Elem::ALL[n as usize - 1]
        } else {
            // Perhaps one is there right now.
            let Some(Value::Obj(id)) = self.peek.get(o as usize) else {
                return None;
            };
            match &self.vm.heap.objs.get(id.0 as usize)?.kind {
                Kind::Typed(t) => t.elem,
                _ => return None,
            }
        };
        (!e.is_big() && e != Elem::F16).then_some(e)
    }

    fn get_at(&mut self, pc: usize, d: R, o: R, k: R) {
        let array = self.maybe(o, Ty::Obj) && self.maybe(k, Ty::Num);
        let words = matches!(self.guess(o), Some(Value::Str(_)))
            || matches!(self.guess(k), Some(Value::Str(_)));
        if self.hint(pc, LONG) || !(array || self.hint(pc, TEXT)) {
            return self.heavy(pc);
        }
        if self.hint(pc, TEXT) {
            if !array || words || !self.st.regs[o as usize].m {
                return self.light(pc);
            }
            // Most often there is an element.
            let (other, back) = (self.a.label(), self.a.label());
            if self.ty(o) != Ty::Obj || !self.ty(k).numeric() {
                return self.light(pc);
            }
            self.element(o, k, false, Some(other));
            self.aside(other, back, pc, &[o, k]);
            self.copy_to(d, S2, 0);
            self.a.bind(back);
            return;
        }
        if let Some(e) = self.typed_hint(pc, o) {
            self.typed_element(o, k, e);
            let int = match e {
                Elem::U8 | Elem::U8C => Some(Width::U8),
                Elem::I8 => Some(Width::S8),
                Elem::I16 => Some(Width::S16),
                Elem::U16 => Some(Width::U16),
                Elem::I32 => Some(Width::W32),
                _ => None,
            };
            if let Some(w) = int {
                let g = self.int_for(d);
                self.a.load(w, g, S2, 0);
                self.have_int(d, g);
                return;
            }
            let f = self.float_for(d);
            match e {
                Elem::F32 => self.a.fload32(f, S2, 0),
                Elem::F64 => self.a.fload(f, S2, 0),
                _ => {
                    self.a.load(Width::W32, S0, S2, 0);
                    self.a.from_uint(f, S0);
                }
            }
            self.have_float(d, f);
            return;
        }
        self.element(o, k, false, None);
        if self.probably(pc, d) == Ty::Any {
            let l = self.leave(What::Element);
            self.a.cmp_mem_imm(S2, 0, tag::EMPTY);
            self.a.jump_if(Cond::Eq, l);
        }
        self.fetch(pc, d, S2, 0);
    }

    fn set_at(&mut self, pc: usize, o: R, k: R, s: R) {
        if self.hint(pc, LONG) || !self.maybe(o, Ty::Obj) || !self.maybe(k, Ty::Num) {
            return self.heavy(pc);
        }
        if let Some(e) = self.typed_hint(pc, o) {
            if !self.maybe(s, Ty::Num) {
                return self.heavy(pc);
            }
            match e {
                Elem::F32 | Elem::F64 | Elem::U8C => {
                    let f = self.float(s, X0);
                    // Finding the element uses X0 and X1.
                    let f = if f == X0 {
                        self.a.fstore(X0, VM, jit_spare());
                        None
                    } else {
                        Some(f)
                    };
                    self.typed_element(o, k, e);
                    let f = f.unwrap_or_else(|| {
                        self.a.fload(X0, VM, jit_spare());
                        X0
                    });
                    match e {
                        Elem::F32 => self.a.fstore32(f, S2, 0),
                        Elem::F64 => self.a.fstore(f, S2, 0),
                        _ => {
                            self.a.to_byte(S0, f);
                            self.a.store(Width::U8, S0, S2, 0);
                        }
                    }
                }
                _ => {
                    // Not leaving once the value is there: guard it first.
                    if self.ty(s) != Ty::Int {
                        self.float(s, X0);
                    }
                    self.typed_element(o, k, e);
                    let g = self.bits32(s, S0);
                    let w = match e.size() {
                        1 => Width::U8,
                        2 => Width::U16,
                        _ => Width::W32,
                    };
                    self.a.store(w, g, S2, 0);
                }
            }
            return;
        }
        if self.hint(pc, APPEND) {
            let (other, back) = (self.a.label(), self.a.label());
            self.element(o, k, true, Some(other));
            self.aside(other, back, pc, &[o, k, s]);
            self.store_to(s, S2, 0, true);
            self.a.bind(back);
            return;
        }
        self.element(o, k, true, None);
        self.store_to(s, S2, 0, true);
    }

    // ---- variables in memory ----

    /// The address of a variable that inner functions use, in S2.
    fn variable(&mut self, depth: u16, n: u32) -> i32 {
        self.a.load(Width::W32, S2, FRAME, frame_env());
        self.a.load(Width::W64, S1, VM, vm_envs());
        for _ in 0..depth {
            self.a.index(S2, S1, S2, 5);
            self.a.load(Width::W32, S2, S2, ENV_PARENT);
        }
        self.a.index(S2, S1, S2, 5);
        self.a.load(Width::W64, S2, S2, env_vals());
        n as i32 * 16
    }

    /// The address of a global variable in S2, if it is known where it is.
    fn global(&mut self, ic: u32) -> bool {
        let c = self.code.caches[ic as usize].get();
        if c.holder == LEXICAL {
            if self.vm.lexical[c.slot as usize].1.is_empty() {
                return false;
            }
            self.a.load(Width::W64, S2, VM, vm_lexical());
            self.a
                .add64_imm(S2, S2, c.slot as i32 * LEXICAL_SIZE + LEXICAL_VALUE);
            return true;
        }
        let g = self.vm.heap.obj(self.vm.global);
        if c.shape != g.shape || c.epoch != self.vm.lexical.len() as u32 {
            return false;
        }
        let l = self.leave(What::Global);
        self.known_object(self.vm.global.0, S2);
        self.a.cmp_mem_imm(S2, OBJ_SHAPE, c.shape as i32);
        self.a.jump_if(Cond::Ne, l);
        self.a.cmp_mem_imm(VM, vm_lexical_len(), c.epoch as i32);
        self.a.jump_if(Cond::Ne, l);
        self.a.load(Width::W64, S2, S2, obj_slots());
        if c.slot > 0 {
            self.a.add64_imm(S2, S2, c.slot as i32 * 16);
        }
        true
    }
}

// ---- the instructions ----

/// The second operand of a calculation.
#[derive(Clone, Copy)]
enum By {
    R(R),
    V(i32),
}

impl Comp<'_> {
    /// Where a function begins: S0 says how many arguments there are.
    /// Parameters without one are undefined.
    fn enter(&mut self) {
        let done = self.a.label();
        for p in (1..=self.code.params as i32).rev() {
            self.a.cmp32_imm(S0, p);
            self.a.jump_if(Cond::AboveEq, done);
            let r = p as R;
            self.drop_at(REGS, slot(r));
            self.a.store_imm(tag::UNDEFINED, REGS, slot(r));
        }
        self.a.bind(done);
        self.a.jump(self.labels[0]);
    }

    fn op(&mut self, pc: usize, op: Op) {
        use Op::*;
        match op {
            Move { d, s } => self.copy(d, s),
            K { d, k } => self.constant(pc, d, k),
            Int { d, v } => {
                let g = self.int_for(d);
                if self.gh[d as usize] == NONE && self.fh[d as usize] != NONE {
                    let f = self.fh[d as usize];
                    self.a.fimm(f, v as f64);
                    self.have_float(d, f);
                    self.st.regs[d as usize].ty = Ty::Int;
                } else {
                    self.a.imm(g, v as u32 as u64);
                    self.have_int(d, g);
                }
            }
            Undef { d } => self.have_tag(d, Ty::Undef),
            Null { d } => self.have_tag(d, Ty::Null),
            Bool { d, v } => {
                self.have_tag(d, Ty::Bool);
                self.a.store_imm(v as i32, REGS, slot(d) + 8);
            }
            Clear { a, b } => {
                for r in a..b {
                    self.have_tag(r, Ty::Undef);
                }
            }

            GetEnv { d, depth, slot } => {
                let off = self.variable(depth, slot);
                self.fetch(pc, d, S2, off);
            }
            GetEnvChecked { d, depth, slot } => {
                let off = self.variable(depth, slot);
                if !self.used_as_number(pc, d) {
                    let l = self.leave(What::Op);
                    self.a.cmp_mem_imm(S2, off, tag::EMPTY);
                    self.a.jump_if(Cond::Eq, l);
                }
                self.fetch(pc, d, S2, off);
            }
            SetEnv { s, depth, slot } => {
                let off = self.variable(depth, slot);
                self.store_to(s, S2, off, true);
            }
            Check { s, .. } => {
                if self.ty(s) == Ty::Any {
                    let l = self.leave(What::Op);
                    self.a.cmp_mem_imm(REGS, slot(s), tag::EMPTY);
                    self.a.jump_if(Cond::Eq, l);
                }
            }
            GetGlobal { d, ic } => {
                if self.hint(pc, LONG) {
                    self.heavy(pc);
                } else if self.global(ic) {
                    self.fetch(pc, d, S2, 0);
                } else {
                    self.unknown();
                }
            }
            SetGlobal { s, ic } => {
                if self.hint(pc, LONG) {
                    self.heavy(pc);
                } else if self.global(ic) {
                    self.store_to(s, S2, 0, true);
                } else {
                    self.unknown();
                }
            }

            Get { d, o, ic } => self.get(pc, d, o, ic),
            Set { o, s, ic } => self.set(pc, o, s, ic),
            Length { d, o, ic } => self.length(pc, d, o, ic),
            GetAt { d, o, k } => self.get_at(pc, d, o, k),
            SetAt { o, k, s } => self.set_at(pc, o, k, s),

            NewObject { d, .. } | NewArray { d, .. } | Closure { d, .. } => {
                self.light(pc);
                self.have(d, Ty::Obj);
                if matches!(op, NewArray { .. }) {
                    self.st.regs[d as usize].plain = PLAIN | OPEN;
                }
            }
            Push { .. } | PushEnv { .. } | PopEnv { .. } | CloneEnv | SaveEnv { .. } => {
                self.light(pc)
            }
            RestoreEnv { .. } | GetFields { .. } => self.light(pc),
            Args { d, .. } => {
                self.light(pc);
                self.have(d, Ty::Obj);
            }
            TypeOf { d, .. } => {
                self.light(pc);
                self.have(d, Ty::Str);
            }
            InstanceOf { d, .. } if !self.hint(pc, LONG) => {
                self.light(pc);
                self.have(d, Ty::Bool);
            }
            Empty { d } => {
                if !self.st.regs[d as usize].clean {
                    self.scrub(d);
                }
                self.a.store_imm(tag::EMPTY, REGS, slot(d));
                self.have(d, Ty::Any);
                self.st.regs[d as usize].clean = true;
            }
            CheckObject { s } if self.ty(s) == Ty::Obj => {}
            NeedObject { s } | NeedBase { s } => match self.ty(s) {
                Ty::Any => {
                    let l = self.leave(What::Op);
                    self.a.cmp_mem_imm(REGS, slot(s), tag::BOOL);
                    self.a.jump_if(Cond::Below, l);
                }
                Ty::Undef | Ty::Null => self.heavy(pc),
                _ => {}
            },
            ToKey { d, s } if !self.hint(pc, LONG) => {
                let number = matches!(self.guess(s), Some(Value::Num(_)) | None);
                if self.maybe(s, Ty::Num) && number && !self.hint(pc, GENERAL) {
                    if !self.ty(s).numeric() {
                        let l = self.leave(What::Guess);
                        self.guard(s, Ty::Num, l);
                    }
                    self.copy(d, s);
                } else {
                    self.light(pc);
                }
            }
            Text { d, .. } | ToText { d, .. } if !self.hint(pc, LONG) => {
                self.light(pc);
                self.have(d, Ty::Str);
            }
            Define { o, s, ic } => {
                let c = self.code.caches[ic as usize].get();
                if self.hint(pc, LONG) {
                    return self.heavy(pc);
                }
                if c.holder != ADD || c.shape == u32::MAX {
                    return self.unknown();
                }
                let g = self.object_of(o, S2);
                if self.st.regs[o as usize].shape != c.shape {
                    let l = self.leave(What::Shape);
                    self.a.cmp_mem_imm(g, OBJ_SHAPE, c.shape as i32);
                    self.a.jump_if(Cond::Ne, l);
                }
                self.add_property(g, s, &c, false);
                self.st.regs[o as usize].shape = c.slot;
            }
            Itself { d } => {
                self.a.load(Width::W32, S0, FRAME, frame_func());
                let l = self.leave(What::Op);
                self.a.cmp32_imm(S0, -1);
                self.a.jump_if(Cond::Eq, l);
                self.have_tag(d, Ty::Obj);
                self.a.store(Width::W64, S0, REGS, slot(d) + 8);
            }

            Call { d, base, n } => self.call(pc, d, base, n),
            New { d, base, .. } => self.begin(pc, new_address(), d, base, true),
            Super { d, base, .. } => self.begin(pc, long_address(), d, base, true),
            Ret { s } => self.ret(Some(s)),
            RetUndef => self.ret(None),

            Add { d, a, b } => self.math(pc, Alu::Add, d, a, By::R(b)),
            Sub { d, a, b } => self.math(pc, Alu::Sub, d, a, By::R(b)),
            Mul { d, a, b } => self.math(pc, Alu::Mul, d, a, By::R(b)),
            AddI { d, a, v } | AddN { d, a, v } => self.math(pc, Alu::Add, d, a, By::V(v)),
            MulI { d, a, v } => self.math(pc, Alu::Mul, d, a, By::V(v)),
            Inc { d, s } => self.math(pc, Alu::Add, d, s, By::V(1)),
            Dec { d, s } => self.math(pc, Alu::Sub, d, s, By::V(1)),
            PostInc { d, s } | PostDec { d, s } => {
                if self.hint(pc, LONG) || !self.maybe(s, Ty::Num) {
                    return self.heavy(pc);
                }
                if !self.ty(s).numeric() {
                    let l = self.leave(What::Op);
                    self.guard(s, Ty::Num, l);
                }
                if d == s {
                    return;
                }
                // The new value first: that may leave.
                let up = matches!(op, PostInc { .. });
                let v = if up { 1 } else { -1 };
                if self.ty(s) == Ty::Int && !self.hint(pc, WIDE) {
                    let g = self.int(s, S1);
                    let l = self.leave(What::Wide);
                    self.a.op32_imm_checked(Alu::Add, S2, g, v, l);
                    self.have_int(d, g);
                    self.have_int(s, S2);
                } else {
                    let f = self.float(s, X1);
                    let to = self.float_for(d);
                    self.a.fmov(to, f);
                    self.have_float(d, to);
                    let f = self.float(s, X1);
                    self.a.fimm(X0, v as f64);
                    let to = self.fh[s as usize];
                    let to = if to == NONE { X0 } else { to };
                    if to == X0 {
                        self.a.fop(Fop::Add, X0, X0, f);
                    } else {
                        self.a.fop(Fop::Add, to, f, X0);
                    }
                    self.have_float(s, to);
                }
            }
            Neg { d, s } => {
                if self.hint(pc, LONG) || !self.maybe(s, Ty::Num) {
                    return self.heavy(pc);
                }
                let f = self.float(s, X1);
                let to = self.float_for(d);
                let to = if to == X0 { X1 } else { to };
                self.a.fneg(to, f);
                self.have_float(d, to);
            }
            ToNumeric { d, s } | ToNumber { d, s } => {
                if self.hint(pc, LONG) || !self.maybe(s, Ty::Num) {
                    return self.heavy(pc);
                }
                if !self.ty(s).numeric() {
                    let l = self.leave(What::Op);
                    self.guard(s, Ty::Num, l);
                }
                self.copy(d, s);
            }
            Div { d, a, b } => {
                if self.long_way(pc, a, By::R(b)) {
                    return;
                }
                let (x, y) = (self.float(a, X0), self.float(b, X1));
                self.fmath(Fop::Div, d, x, y);
            }
            Mod { d, a, b } => self.rest(pc, d, a, b),

            BitAnd { d, a, b } => self.bits(pc, Alu::And, d, a, By::R(b)),
            BitOr { d, a, b } => self.bits(pc, Alu::Or, d, a, By::R(b)),
            BitXor { d, a, b } => self.bits(pc, Alu::Xor, d, a, By::R(b)),
            BitAndI { d, a, v } => self.bits(pc, Alu::And, d, a, By::V(v)),
            BitOrI { d, a, v } => self.bits(pc, Alu::Or, d, a, By::V(v)),
            BitNot { d, s } => self.bits(pc, Alu::Xor, d, s, By::V(-1)),
            Shl { d, a, b } => self.shift(pc, Sh::Left, d, a, By::R(b)),
            Shr { d, a, b } => self.shift(pc, Sh::Signed, d, a, By::R(b)),
            UShr { d, a, b } => self.shift(pc, Sh::Right, d, a, By::R(b)),
            ShlI { d, a, v } => self.shift(pc, Sh::Left, d, a, By::V(v)),
            ShrI { d, a, v } => self.shift(pc, Sh::Signed, d, a, By::V(v)),
            UShrI { d, a, v } => self.shift(pc, Sh::Right, d, a, By::V(v)),

            Lt { d, a, b } => self.compare(pc, Rel::Lt, d, a, b),
            Le { d, a, b } => self.compare(pc, Rel::Le, d, a, b),
            Gt { d, a, b } => self.compare(pc, Rel::Gt, d, a, b),
            Ge { d, a, b } => self.compare(pc, Rel::Ge, d, a, b),
            SEq { d, a, b } | SNe { d, a, b } => {
                let (yes, done) = (self.a.label(), self.a.label());
                self.same(a, b, yes);
                let not = matches!(op, SNe { .. });
                self.a.imm(S0, not as u64);
                self.a.jump(done);
                self.a.bind(yes);
                self.a.imm(S0, !not as u64);
                self.a.bind(done);
                self.have_bool(d, S0);
            }
            Not { d, s } => {
                let (yes, done) = (self.a.label(), self.a.label());
                self.truthy(s, yes);
                self.a.imm(S0, 1);
                self.a.jump(done);
                self.a.bind(yes);
                self.a.imm(S0, 0);
                self.a.bind(done);
                self.have_bool(d, S0);
            }

            Jump { .. } => {}
            JTrue { s, t } => {
                let l = self.edge(t as usize);
                self.truthy(s, l);
            }
            JFalse { s, t } => {
                let l = self.edge(t as usize);
                let yes = self.a.label();
                self.truthy(s, yes);
                self.a.jump(l);
                self.a.bind(yes);
            }
            JNullish { s, t } => self.tagged(s, &[Ty::Undef, Ty::Null], Cond::Below, 2, t),
            JNotNullish { s, t } => self.not_tagged(s, &[Ty::Undef, Ty::Null], Cond::AboveEq, 2, t),
            JUndef { s, t } => self.tagged(s, &[Ty::Undef], Cond::Eq, tag::UNDEFINED, t),
            JNotUndef { s, t } => self.not_tagged(s, &[Ty::Undef], Cond::Ne, tag::UNDEFINED, t),
            JNull { s, t } => self.tagged(s, &[Ty::Null], Cond::Eq, tag::NULL, t),
            JNotNull { s, t } => self.not_tagged(s, &[Ty::Null], Cond::Ne, tag::NULL, t),
            JLt { a, b, t } => self.branch(pc, Rel::Lt, a, By::R(b), t),
            JLe { a, b, t } => self.branch(pc, Rel::Le, a, By::R(b), t),
            JGt { a, b, t } => self.branch(pc, Rel::Gt, a, By::R(b), t),
            JGe { a, b, t } => self.branch(pc, Rel::Ge, a, By::R(b), t),
            JNotLt { a, b, t } => self.branch(pc, Rel::NotLt, a, By::R(b), t),
            JNotLe { a, b, t } => self.branch(pc, Rel::NotLe, a, By::R(b), t),
            JNotGt { a, b, t } => self.branch(pc, Rel::NotGt, a, By::R(b), t),
            JNotGe { a, b, t } => self.branch(pc, Rel::NotGe, a, By::R(b), t),
            JLtI { a, v, t } => self.branch(pc, Rel::Lt, a, By::V(v as i32), t),
            JLeI { a, v, t } => self.branch(pc, Rel::Le, a, By::V(v as i32), t),
            JGtI { a, v, t } => self.branch(pc, Rel::Gt, a, By::V(v as i32), t),
            JGeI { a, v, t } => self.branch(pc, Rel::Ge, a, By::V(v as i32), t),
            JNotLtI { a, v, t } => self.branch(pc, Rel::NotLt, a, By::V(v as i32), t),
            JNotLeI { a, v, t } => self.branch(pc, Rel::NotLe, a, By::V(v as i32), t),
            JNotGtI { a, v, t } => self.branch(pc, Rel::NotGt, a, By::V(v as i32), t),
            JNotGeI { a, v, t } => self.branch(pc, Rel::NotGe, a, By::V(v as i32), t),
            JEqI { a, v, t } => self.branch(pc, Rel::Eq, a, By::V(v as i32), t),
            JNeI { a, v, t } => self.branch(pc, Rel::Ne, a, By::V(v as i32), t),
            JSEqI { a, v, t } => {
                if self.ty(a) == Ty::Any {
                    let (l, no) = (self.edge(t as usize), self.a.label());
                    self.is_small(a, v, l, no);
                    self.a.bind(no);
                } else if self.ty(a).numeric() {
                    self.branch(pc, Rel::Eq, a, By::V(v as i32), t);
                }
            }
            JSNeI { a, v, t } => {
                if self.ty(a) == Ty::Any {
                    let (l, yes) = (self.edge(t as usize), self.a.label());
                    self.is_small(a, v, yes, l);
                    self.a.bind(yes);
                } else if self.ty(a).numeric() {
                    self.branch(pc, Rel::Ne, a, By::V(v as i32), t);
                } else {
                    let l = self.edge(t as usize);
                    self.a.jump(l);
                }
            }
            JSEq { a, b, t } => {
                let l = self.edge(t as usize);
                self.same(a, b, l);
            }
            JSNe { a, b, t } => {
                let (l, yes) = (self.edge(t as usize), self.a.label());
                self.same(a, b, yes);
                self.a.jump(l);
                self.a.bind(yes);
            }
            JEq { a, b, t } | JNe { a, b, t } => {
                let not = matches!(op, JNe { .. });
                if self.ty(a).numeric() && self.ty(b).numeric() {
                    let r = if not { Rel::Ne } else { Rel::Eq };
                    self.branch(pc, r, a, By::R(b), t);
                } else if self.hint(pc, LONG) {
                    self.heavy_jump(pc, t);
                } else {
                    let (l, end) = (self.edge(t as usize), self.a.label());
                    if not {
                        self.equal(a, b, end);
                        self.a.jump(l);
                    } else {
                        self.equal(a, b, l);
                    }
                    self.a.bind(end);
                }
            }
            Eq { d, a, b } | Ne { d, a, b } if !self.hint(pc, LONG) => {
                let not = matches!(op, Ne { .. });
                let (yes, done) = (self.a.label(), self.a.label());
                self.equal(a, b, yes);
                self.a.imm(S0, not as u64);
                self.a.jump(done);
                self.a.bind(yes);
                self.a.imm(S0, !not as u64);
                self.a.bind(done);
                self.have_bool(d, S0);
            }
            Step { it, d, t, .. } => self.step(pc, it, d, t),
            _ => match flow::target(op) {
                Some(t) => self.heavy_jump(pc, t as crate::code::At),
                None => self.heavy(pc),
            },
        }
    }

    fn heavy_jump(&mut self, pc: usize, t: crate::code::At) {
        self.heavy(pc);
        let l = self.edge(t as usize);
        self.a.cmp32_imm(S0, 1);
        self.a.jump_if(Cond::Eq, l);
    }

    /// The next value of an iterator, which most often goes through an array.
    fn step(&mut self, pc: usize, it: R, d: R, t: crate::code::At) {
        let slow = self.a.label();
        if self.maybe(it, Ty::Obj) && self.maybe(it + 1, Ty::Num) && !self.hint(pc, LONG) {
            let before = self.st.clone();
            for (r, ty) in [(it, Ty::Obj), (it + 1, Ty::Num), (it + 2, Ty::Bool)] {
                if self.ty(r) == Ty::Any {
                    self.a.cmp_mem_imm(REGS, slot(r), ty.tag());
                    self.a.jump_if(Cond::Ne, slow);
                    let s = &mut self.st.regs[r as usize];
                    (s.ty, s.clean) = (ty, true);
                }
            }
            self.a.load(Width::U8, S0, REGS, slot(it + 2) + 8);
            self.a.cmp32_imm(S0, 0);
            self.a.jump_if(Cond::Ne, slow);
            let f = self.number_in(it + 1, X0);
            self.a.to_int32(S1, f, slow);
            self.address(it, S2);
            self.a.load(Width::W64, S0, S2, obj_elems_len());
            self.a.cmp32(S1, S0);
            self.a.jump_if(Cond::AboveEq, slow);
            self.a.load(Width::W64, S3, S2, obj_elems());
            self.a.index(S2, S3, S1, 4);
            self.a.cmp_mem_imm(S2, 0, tag::EMPTY);
            self.a.jump_if(Cond::Eq, slow);
            self.a.op32_imm(Alu::Add, S1, S1, 1);
            self.spill(it + 1);
            self.a.from_int(X0, S1);
            self.a.fstore(X0, REGS, slot(it + 1) + 8);
            self.have(it + 1, Ty::Int);
            self.copy_to(d, S2, 0);
            self.side = true;
            self.go(pc + 1, None);
            self.side = false;
            self.st = before;
            self.a.bind(slow);
        }
        self.heavy_jump(pc, t);
    }

    /// `d = s`
    fn copy(&mut self, d: R, s: R) {
        if d == s {
            return;
        }
        let from = self.st.regs[s as usize];
        match from.ty {
            Ty::Num => {
                let f = self.float(s, X0);
                self.have_float(d, f);
            }
            Ty::Int => {
                if from.hg || self.gh[d as usize] != NONE {
                    let g = self.int(s, S0);
                    self.have_int(d, g);
                } else {
                    let f = self.float(s, X0);
                    self.have_float(d, f);
                    self.st.regs[d as usize].ty = Ty::Int;
                }
            }
            Ty::Undef | Ty::Null => self.have_tag(d, from.ty),
            Ty::Bool | Ty::Obj | Ty::Str => {
                self.a.load(Width::W64, S1, REGS, slot(s) + 8);
                if from.ty == Ty::Str {
                    self.a.count(S1, 0, true);
                }
                self.have_tag(d, from.ty);
                self.a.store(Width::W64, S1, REGS, slot(d) + 8);
                let to = &mut self.st.regs[d as usize];
                (to.shape, to.plain) = (from.shape, from.plain);
                if from.addr && self.gh[d as usize] != NONE {
                    self.a.mov(self.gh[d as usize], self.gh[s as usize]);
                    self.st.regs[d as usize].addr = true;
                }
            }
            Ty::Any => self.copy_to(d, REGS, slot(s)),
        }
    }

    fn constant(&mut self, pc: usize, d: R, k: u32) {
        let s = match &self.code.constants[k as usize] {
            Constant::Num(v) => {
                let v = *v;
                let whole = v as i32 as f64 == v && (v != 0.0 || v.is_sign_positive());
                if whole && self.gh[d as usize] != NONE {
                    let g = self.int_for(d);
                    self.a.imm(g, v as i32 as u32 as u64);
                    self.have_int(d, g);
                } else {
                    let f = self.float_for(d);
                    self.a.fimm(f, v);
                    self.have_float(d, f);
                    if whole {
                        self.st.regs[d as usize].ty = Ty::Int;
                    }
                }
                return;
            }
            Constant::Name(a) => self.vm.heap.atoms.str(*a),
            Constant::Str(s) => s,
            _ => return self.heavy(pc),
        };
        // The text belongs to the code or the list of names, so it stays.
        self.a.imm(S1, text_address(s));
        self.a.count(S1, 0, true);
        self.have_tag(d, Ty::Str);
        self.a.store(Width::W64, S1, REGS, slot(d) + 8);
    }

    /// Whether it is probably a string that something is asked of.
    fn is_text(&self, pc: usize, o: R) -> bool {
        self.hint(pc, TEXT)
            || self.ty(o) == Ty::Str
            || (self.ty(o) == Ty::Any && matches!(self.guess(o), Some(Value::Str(_))))
    }

    fn length(&mut self, pc: usize, d: R, o: R, ic: u32) {
        if self.hint(pc, LONG) {
            return self.heavy(pc);
        }
        if self.is_text(pc, o) && self.maybe(o, Ty::Str) {
            if self.ty(o) != Ty::Str {
                let l = self.leave(What::Op);
                self.guard(o, Ty::Str, l);
            }
            self.a.load(Width::W64, S1, REGS, slot(o) + 8);
            self.a.load(Width::W32, S0, S1, text_length());
        } else if self.maybe(o, Ty::Obj) && !self.all_seen(ic).is_empty() {
            let mut typed = self.all_seen(ic);
            typed.retain(|c| c.holder == TYPED);
            if typed.is_empty() {
                return self.get(pc, d, o, ic);
            }
            self.typed_length(o, &typed);
        } else if self.maybe(o, Ty::Obj) {
            let g = self.object_of(o, S2);
            let l = self.leave(What::Op);
            self.a.load(Width::U16, S0, g, OBJ_FLAGS);
            self.a
                .op32_imm(Alu::And, S0, S0, (flag::ARRAY | flag::SPARSE) as i32);
            self.a.cmp32_imm(S0, flag::ARRAY as i32);
            self.a.jump_if(Cond::Ne, l);
            self.a.load(Width::W32, S0, g, obj_elems_len());
        } else {
            return self.heavy(pc);
        }
        // More than two thousand million don't fit in here.
        let l = self.leave(What::Op);
        self.a.cmp32_imm(S0, 0);
        self.a.jump_if(Cond::Lt, l);
        self.weigh(d, false);
        self.have_int(d, S0);
    }

    /// How long a typed array of one of these shapes is, in S0.
    fn typed_length(&mut self, o: R, shapes: &[Cache]) {
        let g = self.object_of(o, S2);
        let l = self.leave(What::Shape);
        let fine = self.a.label();
        for c in &shapes[1..] {
            self.a.cmp_mem_imm(g, OBJ_SHAPE, c.shape as i32);
            self.a.jump_if(Cond::Eq, fine);
        }
        self.a.cmp_mem_imm(g, OBJ_SHAPE, shapes[0].shape as i32);
        self.a.jump_if(Cond::Ne, l);
        self.a.bind(fine);
        if !self.st.epoch {
            self.look_epoch(l);
        }
        let l = self.leave(What::Op);
        self.a.load(Width::W64, S4, g, OBJ_KIND + 8);
        self.a.cmp_mem_imm(S4, typed_length(), 1);
        self.a.jump_if(Cond::Ne, l);
        self.a.load(Width::W64, S0, S4, typed_length() + 8);
        // Its memory must be one that can't shrink, and still be there.
        self.a.load(Width::W32, S2, S4, typed_buffer());
        self.a.load(Width::W64, S3, VM, vm_objs());
        self.a.object(S2, S3, S2);
        self.a.load(Width::W64, S3, S2, OBJ_KIND + 8);
        self.a.cmp_mem_imm(S3, buffer_max(), 0);
        self.a.jump_if(Cond::Ne, l);
        self.a.load(Width::U8, S3, S3, buffer_gone());
        self.a.cmp32_imm(S3, 0);
        self.a.jump_if(Cond::Ne, l);
    }

    // ---- calculating ----

    /// Whether these can't be numbers, or weren't before. Then it is done.
    fn long_way(&mut self, pc: usize, a: R, b: By) -> bool {
        let b = match b {
            By::R(b) => self.maybe(b, Ty::Num),
            By::V(_) => true,
        };
        if self.hint(pc, TEXT) && !self.hint(pc, LONG) {
            self.light(pc);
            return true;
        }
        if self.hint(pc, LONG) || !self.maybe(a, Ty::Num) || !b {
            self.heavy(pc);
            return true;
        }
        false
    }

    fn math(&mut self, pc: usize, op: Alu, d: R, a: R, b: By) {
        if self.long_way(pc, a, b) {
            return;
        }
        let whole = |c: &Self, r: R| c.ty(r) == Ty::Int;
        let ints = whole(self, a)
            && match b {
                By::R(b) => whole(self, b),
                By::V(_) => true,
            };
        if ints && !self.hint(pc, WIDE) {
            self.weigh(d, false);
            let x = self.int(a, S1);
            let l = self.leave(What::Wide);
            match b {
                By::R(b) => {
                    let y = self.int(b, S2);
                    self.a.op32_checked(op, S0, x, y, l);
                    if op == Alu::Mul {
                        // 0 from something below 0 would be minus zero.
                        let (at, back) = (self.a.label(), self.a.label());
                        self.a.cmp32_imm(S0, 0);
                        self.a.jump_if(Cond::Eq, at);
                        self.a.bind(back);
                        self.stubs.push(Stub::AnyMinus {
                            at,
                            back,
                            a: x,
                            b: y,
                            leave: l,
                        });
                    }
                }
                By::V(v) => {
                    self.a.op32_imm_checked(op, S0, x, v, l);
                    if op == Alu::Mul && v <= 0 {
                        self.a.cmp32_imm(S0, 0);
                        self.a.jump_if(Cond::Eq, l);
                    }
                }
            }
            self.have_int(d, S0);
            return;
        }
        let f = match op {
            Alu::Add => Fop::Add,
            Alu::Sub => Fop::Sub,
            _ => Fop::Mul,
        };
        let x = self.float(a, X0);
        let y = match b {
            By::R(b) => self.float(b, X1),
            By::V(v) => {
                self.a.fimm(X1, v as f64);
                X1
            }
        };
        self.fmath(f, d, x, y);
    }

    fn fmath(&mut self, op: Fop, d: R, x: F, y: F) {
        let to = self.float_for(d);
        // The second one must not be overwritten before it is used.
        let to = if to == y && to != x && matches!(op, Fop::Sub | Fop::Div) {
            X0
        } else {
            to
        };
        self.a.fop(op, to, x, y);
        self.have_float(d, to);
    }

    fn rest(&mut self, pc: usize, d: R, a: R, b: R) {
        if self.long_way(pc, a, By::R(b)) {
            return;
        }
        if self.ty(a) == Ty::Int && self.ty(b) == Ty::Int && !self.hint(pc, WIDE) {
            self.weigh(d, false);
            let x = self.int(a, S1);
            let y = self.int(b, S3);
            let l = self.leave(What::Wide);
            // Below 0 the rest can be minus zero.
            self.a.cmp32_imm(x, 0);
            self.a.jump_if(Cond::Lt, l);
            self.a.cmp32_imm(y, 0);
            self.a.jump_if(Cond::Le, l);
            self.a.rest32(S0, x, y);
            self.have_int(d, S0);
            return;
        }
        let x = self.float(a, X0);
        let y = self.float(b, X1);
        self.a.fmov(X0, x);
        self.a.fmov(X1, y);
        self.aid(Aid::Rest);
        self.weigh(d, true);
        self.have_float(d, X0);
    }

    fn bits(&mut self, pc: usize, op: Alu, d: R, a: R, b: By) {
        if self.long_way(pc, a, b) {
            return;
        }
        // Both must be numbers before anything is changed.
        if let By::R(b) = b {
            for r in [a, b] {
                if !self.ty(r).numeric() {
                    let l = self.leave(What::Op);
                    self.guard(r, Ty::Num, l);
                }
            }
        }
        let x = self.bits32(a, S1);
        match b {
            By::R(b) => {
                let y = self.bits32(b, S0);
                let to = self.int_for(d);
                self.a.op32(op, to, x, y);
                self.have_int(d, to);
            }
            By::V(v) => {
                let to = self.int_for(d);
                self.a.op32_imm(op, to, x, v);
                self.have_int(d, to);
            }
        }
    }

    fn shift(&mut self, pc: usize, op: Sh, d: R, a: R, b: By) {
        if self.long_way(pc, a, b) {
            return;
        }
        let large = match b {
            By::R(b) => {
                for r in [a, b] {
                    if !self.ty(r).numeric() {
                        let l = self.leave(What::Op);
                        self.guard(r, Ty::Num, l);
                    }
                }
                let x = self.bits32(a, S2);
                let y = self.bits32(b, S3);
                self.a.shift32(op, S0, x, y);
                true
            }
            By::V(v) => {
                let x = self.bits32(a, S1);
                self.a.shift32_imm(op, S0, x, v as u8 & 31);
                v & 31 == 0
            }
        };
        if op == Sh::Right && large {
            // Without a sign it can be more than 31 bits.
            if self.hint(pc, WIDE) {
                let f = self.float_for(d);
                self.a.from_uint(f, S0);
                self.have_float(d, f);
                return;
            }
            let l = self.leave(What::Wide);
            self.a.cmp32_imm(S0, 0);
            self.a.jump_if(Cond::Lt, l);
        }
        self.weigh(d, false);
        self.have_int(d, S0);
    }

    // ---- comparing ----

    fn ints(&self, a: R, b: By) -> bool {
        self.ty(a) == Ty::Int
            && match b {
                By::R(b) => self.ty(b) == Ty::Int,
                By::V(_) => true,
            }
    }

    fn compare(&mut self, pc: usize, r: Rel, d: R, a: R, b: R) {
        if self.long_way(pc, a, By::R(b)) {
            return;
        }
        if self.ints(a, By::R(b)) {
            let (x, y) = (self.int(a, S1), self.int(b, S2));
            self.a.cmp32(x, y);
            self.a.set_if(S0, r.cond());
        } else {
            let (x, y) = (self.float(a, X0), self.float(b, X1));
            self.a.fset(r, S0, x, y);
        }
        self.have_bool(d, S0);
    }

    fn branch(&mut self, pc: usize, r: Rel, a: R, b: By, t: crate::code::At) {
        let odd = match b {
            By::R(b) => !self.maybe(b, Ty::Num),
            By::V(_) => false,
        };
        if self.hint(pc, LONG) || !self.maybe(a, Ty::Num) || odd {
            return self.heavy_jump(pc, t);
        }
        if self.ints(a, b) {
            let x = self.int(a, S1);
            match b {
                By::R(b) => {
                    let y = self.int(b, S2);
                    let l = self.edge(t as usize);
                    self.a.cmp32(x, y);
                    self.a.jump_if(r.cond(), l);
                }
                By::V(v) => {
                    let l = self.edge(t as usize);
                    self.a.cmp32_imm(x, v);
                    self.a.jump_if(r.cond(), l);
                }
            }
            return;
        }
        let x = self.float(a, X0);
        let y = match b {
            By::R(b) => self.float(b, X1),
            By::V(v) => {
                self.a.fimm(X1, v as f64);
                X1
            }
        };
        let l = self.edge(t as usize);
        self.a.fjump(r, x, y, l);
    }

    /// On to `yes` if the value is this very number, else to `no`.
    fn is_small(&mut self, a: R, v: i16, yes: Label, no: Label) {
        self.a.cmp_mem_imm(REGS, slot(a), tag::NUM);
        self.a.jump_if(Cond::Ne, no);
        self.a.fload(X0, REGS, slot(a) + 8);
        self.a.fimm(X1, v as f64);
        self.a.fjump(Rel::Eq, X0, X1, yes);
        self.a.jump(no);
    }

    /// Jump if the value is of one of these kinds, which `c` with `v` says.
    fn tagged(&mut self, s: R, tys: &[Ty], c: Cond, v: i32, t: crate::code::At) {
        let ty = self.ty(s);
        if ty == Ty::Any {
            let l = self.edge(t as usize);
            self.a.cmp_mem_imm(REGS, slot(s), v);
            self.a.jump_if(c, l);
        } else if tys.contains(&ty) {
            let l = self.edge(t as usize);
            self.a.jump(l);
        }
    }

    fn not_tagged(&mut self, s: R, tys: &[Ty], c: Cond, v: i32, t: crate::code::At) {
        let ty = self.ty(s);
        if ty == Ty::Any {
            let l = self.edge(t as usize);
            self.a.cmp_mem_imm(REGS, slot(s), v);
            self.a.jump_if(c, l);
        } else if !tys.contains(&ty) {
            let l = self.edge(t as usize);
            self.a.jump(l);
        }
    }

    /// On to `yes` if the value counts as true. Changes nothing that is
    /// known.
    fn truthy(&mut self, s: R, yes: Label) {
        match self.ty(s) {
            Ty::Undef | Ty::Null => {}
            Ty::Obj => self.a.jump(yes),
            Ty::Bool => {
                self.a.load(Width::U8, S0, REGS, slot(s) + 8);
                self.a.cmp32_imm(S0, 0);
                self.a.jump_if(Cond::Ne, yes);
            }
            Ty::Int if self.st.regs[s as usize].hg => {
                self.a.cmp32_imm(self.gh[s as usize], 0);
                self.a.jump_if(Cond::Ne, yes);
            }
            Ty::Int | Ty::Num => {
                let f = if self.st.regs[s as usize].hf {
                    self.fh[s as usize]
                } else {
                    self.a.fload(X0, REGS, slot(s) + 8);
                    X0
                };
                self.a.fimm(X1, 0.0);
                // Less or more than 0; NaN is neither.
                self.a.fjump(Rel::Lt, f, X1, yes);
                self.a.fjump(Rel::Gt, f, X1, yes);
            }
            Ty::Any | Ty::Str => {
                let (no, other) = (self.a.label(), self.a.label());
                self.a.load(Width::W32, S0, REGS, slot(s));
                self.a.cmp32_imm(S0, tag::OBJ);
                self.a.jump_if(Cond::Eq, yes);
                self.a.cmp32_imm(S0, tag::BOOL);
                self.a.jump_if(Cond::Below, no);
                self.a.jump_if(Cond::Ne, other);
                self.a.load(Width::U8, S0, REGS, slot(s) + 8);
                self.a.cmp32_imm(S0, 0);
                self.a.jump_if(Cond::Ne, yes);
                self.a.jump(no);
                self.a.bind(other);
                self.a.add64_imm(ARGS[0], REGS, slot(s));
                self.aid(Aid::Truthy);
                self.a.cmp32_imm(S0, 0);
                self.a.jump_if(Cond::Ne, yes);
                self.a.bind(no);
            }
        }
    }

    /// `a === b`: on to `yes` if so. Changes nothing that is known.
    fn same(&mut self, a: R, b: R, yes: Label) {
        let (x, y) = (self.ty(a), self.ty(b));
        if x.numeric() && y.numeric() {
            if self.st.regs[a as usize].hg && self.st.regs[b as usize].hg {
                self.a.cmp32(self.gh[a as usize], self.gh[b as usize]);
                self.a.jump_if(Cond::Eq, yes);
                return;
            }
            let f = self.number_in(a, X0);
            let g = self.number_in(b, X1);
            self.a.fjump(Rel::Eq, f, g, yes);
            return;
        }
        if x != Ty::Any && y != Ty::Any && x != y {
            return;
        }
        if x == y && matches!(x, Ty::Undef | Ty::Null) {
            self.a.jump(yes);
            return;
        }
        let no = self.a.label();
        // Kinds first, unless both are known.
        if x == Ty::Any && y == Ty::Any {
            self.a.load(Width::W32, S0, REGS, slot(a));
            self.a.load(Width::W32, S1, REGS, slot(b));
            self.a.cmp32(S0, S1);
            self.a.jump_if(Cond::Ne, no);
        } else if x == Ty::Any || y == Ty::Any {
            let (any, ty) = if x == Ty::Any { (a, y) } else { (b, x) };
            self.a.cmp_mem_imm(REGS, slot(any), ty.tag());
            self.a.jump_if(Cond::Ne, no);
        }
        let ty = if x == Ty::Any { y } else { x };
        match ty {
            Ty::Undef | Ty::Null => self.a.jump(yes),
            Ty::Obj => {
                self.a.load(Width::W32, S0, REGS, slot(a) + 8);
                self.a.load(Width::W32, S1, REGS, slot(b) + 8);
                self.a.cmp32(S0, S1);
                self.a.jump_if(Cond::Eq, yes);
            }
            Ty::Bool => {
                self.a.load(Width::U8, S0, REGS, slot(a) + 8);
                self.a.load(Width::U8, S1, REGS, slot(b) + 8);
                self.a.cmp32(S0, S1);
                self.a.jump_if(Cond::Eq, yes);
            }
            Ty::Num | Ty::Int => {
                let f = self.number_in(a, X0);
                let g = self.number_in(b, X1);
                self.a.fjump(Rel::Eq, f, g, yes);
            }
            Ty::Any | Ty::Str => {
                // Objects are the most frequent, and quickly done.
                if ty == Ty::Any {
                    let other = self.a.label();
                    self.a.cmp32_imm(S0, tag::OBJ);
                    self.a.jump_if(Cond::Ne, other);
                    self.a.load(Width::W32, S0, REGS, slot(a) + 8);
                    self.a.load(Width::W32, S1, REGS, slot(b) + 8);
                    self.a.cmp32(S0, S1);
                    self.a.jump_if(Cond::Eq, yes);
                    self.a.jump(no);
                    self.a.bind(other);
                }
                self.a.add64_imm(ARGS[1], REGS, slot(b));
                self.a.add64_imm(ARGS[0], REGS, slot(a));
                self.aid(Aid::Same);
                self.a.cmp32_imm(S0, 0);
                self.a.jump_if(Cond::Ne, yes);
            }
        }
        self.a.bind(no);
    }

    /// `a == b`: on to `yes` if so. Leaves if something would have to be
    /// converted. Changes nothing that is known.
    fn equal(&mut self, a: R, b: R, yes: Label) {
        let (x, y) = (self.ty(a), self.ty(b));
        if x != Ty::Any && x.tag() == y.tag() {
            return self.same(a, b, yes);
        }
        let l = self.leave(What::Op);
        let (same, none, no) = (self.a.label(), self.a.label(), self.a.label());
        for (r, ty, g) in [(a, x, S0), (b, y, S1)] {
            if ty == Ty::Any {
                self.a.load(Width::W32, g, REGS, slot(r));
            } else {
                self.a.imm(g, ty.tag() as u64);
            }
        }
        self.a.cmp32(S0, S1);
        self.a.jump_if(Cond::Eq, same);
        // `undefined` and `null` are equal to each other and nothing else.
        self.a.cmp32_imm(S0, tag::BOOL);
        self.a.jump_if(Cond::Below, none);
        self.a.cmp32_imm(S1, tag::BOOL);
        self.a.jump_if(Cond::AboveEq, l);
        self.a.jump(no);
        self.a.bind(none);
        self.a.cmp32_imm(S1, tag::BOOL);
        self.a.jump_if(Cond::Below, yes);
        self.a.jump(no);
        self.a.bind(same);
        self.same(a, b, yes);
        self.a.bind(no);
    }

    /// A number wherever it is, without noting anything.
    fn number_in(&mut self, r: R, x: F) -> F {
        let s = self.st.regs[r as usize];
        if s.hf {
            return self.fh[r as usize];
        }
        if s.hg {
            self.a.from_int(x, self.gh[r as usize]);
        } else {
            self.a.fload(x, REGS, slot(r) + 8);
        }
        x
    }

    // ---- functions ----

    fn call(&mut self, pc: usize, d: R, base: R, n: u8) {
        let known = match self.guess(base) {
            Some(Value::Obj(id)) => Some(*id),
            _ => None,
        };
        if let (Some(id), false) = (known, self.hint(pc, LONG)) {
            match self.vm.jit.known.iter().find(|m| m.0 == id.0).map(|m| m.1) {
                Some(Known::Math(f)) if n as usize == f.arguments() => {
                    if (0..n).all(|i| self.maybe(base + 2 + i, Ty::Num)) {
                        return self.call_math(f, id.0, d, base);
                    }
                }
                Some(k) if k.arguments() == n as usize => {
                    self.is_function(base, id.0);
                    self.light_with(pc, Aid::Known(k));
                    if let Some(ty) = k.gives() {
                        self.have(d, ty);
                    }
                    return;
                }
                _ => {}
            }
        }
        self.spill_all(pc);
        let (long, back) = (self.a.label(), self.a.label());
        let b = base;
        let direct = known
            .filter(|_| !self.hint(pc, GENERAL))
            .and_then(|id| self.direct(id));
        // S3: its code. 1: may be called as it is, 2: with an object as
        // `this`.
        let sure = if let Some((id, env, code)) = direct {
            self.is_function(b, id);
            let how = code.jit.how.get();
            self.a.imm(S3, Rc::as_ptr(&code) as u64 - COUNTED as u64);
            self.codes.push(code);
            self.pins.push(id);
            Some((how, id, env))
        } else {
            if self.ty(b) != Ty::Obj {
                self.a.cmp_mem_imm(REGS, slot(b), tag::OBJ);
                self.a.jump_if(Cond::Ne, long);
            }
            self.address(b, S2);
            // A function of the program's, and not a class.
            self.a.load(Width::U8, S0, S2, OBJ_KIND);
            self.a.cmp32_imm(S0, KIND_FUNCTION as i32);
            self.a.jump_if(Cond::Ne, long);
            self.a.load(Width::U16, S0, S2, OBJ_FLAGS);
            self.a.test_imm(S0, flag::CLASS as i32);
            self.a.jump_if(Cond::Ne, long);
            self.a.load(Width::W64, S2, S2, OBJ_KIND + 8);
            self.a.load(Width::W64, S3, S2, closure_proto());
            self.a.load(Width::W64, S3, S3, proto_code());
            self.a.cmp64_zero(S3);
            self.a.jump_if(Cond::Eq, long);
            None
        };
        let how = sure.map_or(0, |s| s.0 & 3);
        let realm = (self.vm.realm as i32) << 2;
        let this_known = self.ty(b + 1) == Ty::Obj;
        if how == 0 {
            let fine = self.a.label();
            self.a.load(Width::U8, S0, S3, code_how());
            self.a.cmp32_imm(S0, realm | 1);
            self.a.jump_if(Cond::Eq, fine);
            self.a.cmp32_imm(S0, realm | 2);
            self.a.jump_if(Cond::Ne, long);
            if !this_known {
                self.a.cmp_mem_imm(REGS, slot(b + 1), tag::OBJ);
                self.a.jump_if(Cond::Ne, long);
            }
            self.a.bind(fine);
        } else if how == 2 && !this_known {
            self.a.cmp_mem_imm(REGS, slot(b + 1), tag::OBJ);
            self.a.jump_if(Cond::Ne, long);
        }
        // Room for one more, here and on the stack?
        self.a.cmp64_mem(FRAME, VM, jit_last_frame());
        self.a.jump_if(Cond::AboveEq, long);
        self.a.add64_imm(S0, REGS, slot(b + 1));
        self.a.cmp64_mem(S0, VM, jit_last_regs());
        self.a.jump_if(Cond::AboveEq, long);
        // The place still has the code of whoever used it before. That is
        // counted, and might be the last of its kind.
        let same = self.a.label();
        self.a.cmp64_mem(S3, FRAME, FRAME_SIZE + frame_code());
        self.a.jump_if(Cond::Eq, same);
        self.a
            .load(Width::W64, S0, FRAME, FRAME_SIZE + frame_code());
        self.a.cmp_mem_imm(S0, 0, 1);
        self.a.jump_if(Cond::Eq, long);
        self.a.count(S0, 0, false);
        self.a.count(S3, 0, true);
        self.a
            .store(Width::W64, S3, FRAME, FRAME_SIZE + frame_code());
        self.a.bind(same);
        self.a.store32_imm(pc as i32 + 1, FRAME, frame_pc());
        self.a.load(Width::W32, S0, FRAME, frame_base());
        self.a.op32_imm(Alu::Add, S0, S0, b as i32 + 1);
        self.a
            .store(Width::W32, S0, FRAME, FRAME_SIZE + frame_base());
        if let Some((_, id, env)) = sure {
            self.a
                .store32_imm(env as i32, FRAME, FRAME_SIZE + frame_env());
            self.a
                .store32_imm(id as i32, FRAME, FRAME_SIZE + frame_func());
        } else {
            self.a.load(Width::W32, S0, S2, closure_env());
            self.a
                .store(Width::W32, S0, FRAME, FRAME_SIZE + frame_env());
            self.a.load(Width::W32, S0, REGS, slot(b) + 8);
            self.a
                .store(Width::W32, S0, FRAME, FRAME_SIZE + frame_func());
        }
        self.a.store_imm(0, FRAME, FRAME_SIZE + frame_target());
        self.a.store32_imm(0, FRAME, FRAME_SIZE + frame_pc());
        self.a
            .store32_imm(n as i32, FRAME, FRAME_SIZE + frame_argc());
        self.a
            .store32_imm(d as i32, FRAME, FRAME_SIZE + frame_ret());
        self.a.address(S0, back);
        self.a
            .store(Width::W64, S0, FRAME, FRAME_SIZE + frame_back());
        self.a.count(VM, vm_frames_len(), true);
        self.a.add64_imm(FRAME, FRAME, FRAME_SIZE);
        self.a.add64_imm(REGS, REGS, slot(b + 1));
        let slow = self.a.label();
        self.a.count32_down(VM, vm_fuel());
        self.a.jump_if(Cond::Eq, slow);
        self.a.load(Width::W64, S1, S3, code_entry());
        self.a.cmp64_zero(S1);
        self.a.jump_if(Cond::Eq, slow);
        self.a.imm(S0, n as u64);
        self.a.jump_to(S1);
        // Let the engine look after memory, or run what has no code yet.
        self.a.bind(slow);
        self.a.imm(S0, CALLED as u64);
        self.a.jump(self.out_label);
        self.a.bind(long);
        self.long(pc, call_address(), Some(back));
        self.called(pc, d, base, false, back);
    }

    /// Have the engine do something that may turn out to be a call.
    fn begin(&mut self, pc: usize, address: u64, d: R, base: R, new: bool) {
        self.spill_all(pc);
        let back = self.a.label();
        self.long(pc, address, Some(back));
        self.called(pc, d, base, new, back);
    }

    /// Leave unless the register has this very object.
    fn is_function(&mut self, r: R, id: u32) {
        let l = self.leave(What::Guess);
        if self.ty(r) != Ty::Obj {
            self.a.cmp_mem_imm(REGS, slot(r), tag::OBJ);
            self.a.jump_if(Cond::Ne, l);
        }
        self.a.cmp_mem_imm(REGS, slot(r) + 8, id as i32);
        self.a.jump_if(Cond::Ne, l);
    }

    /// A function that can be called without looking at it again: it is known
    /// and stays.
    fn direct(&self, id: ObjId) -> Option<(u32, u32, Rc<Code>)> {
        let x = self.vm.heap.objs.get(id.0 as usize)?;
        let Kind::Function(c) = &x.kind else {
            return None;
        };
        let code = c.proto.code.get()?;
        let fine =
            x.flags & flag::CLASS == 0 && code.jit.how.get() != 0 && code.realm == self.vm.realm;
        fine.then(|| (id.0, c.env.0, code.clone()))
    }

    /// Where a function that was called comes back to, with what it gives in
    /// S0 and S1. Coming from the engine, everything is in place already; that
    /// enters `LAND` before the label, which is the jump here.
    fn called(&mut self, pc: usize, d: R, base: R, new: bool, back: Label) {
        let done = self.a.label();
        self.a.jump(done);
        self.a.bind(back);
        if new {
            // Unless it gives another object, it is the one it was given.
            let other = self.a.label();
            self.a.cmp32_imm(S0, tag::OBJ);
            self.a.jump_if(Cond::Eq, other);
            // What it gives instead may be counted.
            self.a.store(Width::W64, S0, VM, jit_spare());
            self.a.store(Width::W64, S1, VM, jit_spare() + 8);
            self.drop_at(VM, jit_spare());
            self.a.load(Width::W64, S0, REGS, 0);
            self.a.load(Width::W64, S1, REGS, 8);
            self.a.bind(other);
        }
        let (at, less) = (self.a.label(), self.a.label());
        self.a.load(Width::W64, S2, FRAME, frame_more());
        self.a.cmp64_zero(S2);
        self.a.jump_if(Cond::Ne, at);
        self.a.bind(less);
        self.stubs.push(Stub::More { at, back: less });
        self.a.count(VM, vm_frames_len(), false);
        self.a.add64_imm(FRAME, FRAME, -FRAME_SIZE);
        self.a.add64_imm(REGS, REGS, -slot(base + 1));
        if !self.st.regs[d as usize].clean {
            self.scrub(d);
        }
        self.a.store(Width::W64, S0, REGS, slot(d));
        self.a.store(Width::W64, S1, REGS, slot(d) + 8);
        self.a.bind(done);
        self.after(pc);
    }

    fn ret(&mut self, s: Option<R>) {
        // Unless machine code called, the interpreter does it.
        let l = self.leave(What::Return);
        self.a.load(Width::W64, S2, FRAME, frame_back());
        self.a.cmp64_zero(S2);
        self.a.jump_if(Cond::Eq, l);
        match s {
            Some(s) if self.ty(s).numeric() => {
                let f = self.number_in(s, X0);
                self.a.bits(S1, f);
                self.a.imm(S0, tag::NUM as u64);
            }
            Some(s) => {
                self.a.load(Width::W64, S0, REGS, slot(s));
                self.a.load(Width::W64, S1, REGS, slot(s) + 8);
                if !self.st.regs[s as usize].clean {
                    // It moves rather than being copied.
                    self.a.store_imm(tag::UNDEFINED, REGS, slot(s));
                }
            }
            None => self.a.imm(S0, tag::UNDEFINED as u64),
        }
        self.a.jump_to(S2);
    }

    fn call_math(&mut self, m: MathFn, id: u32, d: R, base: R) {
        self.is_function(base, id);
        let x = self.float(base + 2, X0);
        match m {
            MathFn::Sqrt | MathFn::Abs => {
                let to = self.float_for(d);
                let to = if to == X0 { X1 } else { to };
                if m == MathFn::Sqrt {
                    self.a.fsqrt(to, x);
                } else {
                    self.a.fmov(X1, x);
                    self.a.fabs(to, X1);
                }
                self.have_float(d, to);
            }
            MathFn::Floor | MathFn::Ceil | MathFn::Trunc => {
                let to = self.float_for(d);
                let r = match m {
                    MathFn::Floor => Round::Down,
                    MathFn::Ceil => Round::Up,
                    _ => Round::Zero,
                };
                self.a.fround(r, to, x);
                self.have_float(d, to);
            }
            _ => {
                if m.arguments() == 2 {
                    let y = self.float(base + 3, X1);
                    self.a.fmov(X1, y);
                }
                self.a.fmov(X0, x);
                self.aid(Aid::Math(m));
                self.weigh(d, true);
                self.have_float(d, X0);
            }
        }
    }
}

/// Whether what is so (`has`) is enough where `want` is expected.
fn fits(has: &Rs, want: &Rs) -> bool {
    let ty = has.ty == want.ty || want.ty == Ty::Any || (want.ty == Ty::Num && has.ty == Ty::Int);
    ty && has.hf >= want.hf
        && has.hg >= want.hg
        && has.m >= want.m
        && has.clean >= want.clean
        && has.tagged >= want.tagged
        && has.addr >= want.addr
        && has.plain & want.plain == want.plain
        && (want.shape == NO_SHAPE || want.shape == has.shape)
}

/// Why things are brought in order.
#[derive(Clone, Copy)]
enum Why {
    Edge,
    Enter,
}

impl Why {
    fn at(self, t: usize, r: R) -> What {
        match self {
            Why::Edge => What::Head(t as u32, r),
            Why::Enter => What::Enter(t as u32, r),
        }
    }
}

pub struct Done {
    pub code: Vec<u8>,
    pub entry: usize,
    pub exits: Vec<Exit>,
    pub loops: Vec<(u32, u32)>,
    pub pins: Vec<u32>,
    pub codes: Vec<Rc<Code>>,
}
