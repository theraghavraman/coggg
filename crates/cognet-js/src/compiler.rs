//! Makes instructions from the syntax tree: functions, statements and
//! variables here, expressions in `comp_expr.rs`.

use crate::ast::*;
use crate::code::*;
use crate::lexer::SyntaxError;
use crate::names as n;
use crate::parser::{Hoisted, PResult};
use crate::resolve::{FnInfo, Info, Mode, VarKind};
use crate::string::{Atom, Atoms, JsStr, QuickMap};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

/// What all functions of one program share.
#[derive(Debug)]
pub struct Unit {
    pub info: Info,
    pub hoisted: Hoisted,
    pub source: Rc<Source>,
    pub mode: Mode,
}

/// A function whose code hasn't been made yet.
#[derive(Debug, Clone)]
pub enum Pending {
    Function {
        func: Rc<Func>,
        unit: Rc<Unit>,
        chain: Option<Rc<Chain>>,
        /// An expression, which can use its own name.
        named: bool,
    },
    /// The constructor of a class that has none; the flag says `extends`.
    DefaultCtor(bool),
}

/// A place to jump to that may not be known yet.
pub(crate) type L = u32;

#[derive(Debug, Clone, Copy)]
pub(crate) enum Loc {
    Reg(R),
    Slot(u32),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Local {
    pub kind: VarKind,
    pub loc: Loc,
    pub ready: u32,
}

#[derive(Default)]
struct LocalScope {
    vars: QuickMap<Atom, Local>,
    /// Set if it has variables in memory.
    chain: Option<Rc<Chain>>,
    with: Option<(Atom, Names)>,
    function: bool,
    /// Free registers begin here again after it.
    base: R,
    /// What [`Comp::ground`] was before.
    ground: R,
}

/// Where a name's value is.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Place {
    Reg(R),
    Env { depth: u16, slot: u32 },
    Import(u32),
    Global,
}

pub(crate) struct Found {
    pub place: Place,
    pub kind: VarKind,
    /// It might not have a value yet.
    pub check: bool,
    /// `with` objects to look in first, and whether they are `this` for a
    /// function found in them.
    pub withs: Vec<(Place, bool)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Exit {
    Jump { to: L, keep: usize, envs: usize },
    Return,
}

/// Instructions covered by a handler, with gaps for code that leaves.
struct Region {
    start: At,
    ranges: Vec<(At, At)>,
    target: L,
    error: R,
    env: R,
}

enum Ctx {
    /// A loop, `switch` or labelled statement.
    Target {
        labels: Vec<Atom>,
        plain: bool,
        brk: L,
        cont: Option<L>,
        envs: usize,
    },
    Catch(Region),
    Iter {
        it: R,
        is_async: bool,
        region: Region,
    },
    Finally {
        entry: L,
        state: R,
        value: R,
        exits: Vec<Exit>,
        envs: usize,
        region: Region,
    },
}

pub(crate) struct Comp<'a> {
    pub atoms: &'a mut Atoms,
    pub unit: Rc<Unit>,
    pub code: Code,
    pub info: FnInfo,
    pub is_async: bool,
    pub is_gen: bool,
    pub derived: bool,
    /// An arrow function or direct `eval`: `this` is that of the code around.
    allow: Allow,
    /// Up to which register variables go.
    room: R,
    /// It ran out of registers.
    full: bool,
    borrows_this: bool,
    scopes: Vec<LocalScope>,
    outer: Option<Rc<Chain>>,
    /// The first free register.
    pub next: R,
    labels: Vec<Option<At>>,
    ctxs: Vec<Ctx>,
    /// Labels of the statement being compiled.
    pending_labels: Vec<Atom>,
    /// Where `?.` goes when it finds nothing.
    pub shorts: Vec<L>,
    /// Registers from here on only hold what the expression at hand has
    /// worked out so far: they can be put aside while more is worked out.
    pub ground: R,
    /// The value of the last statement, for scripts and `eval`.
    completion: Option<R>,
    numbers: QuickMap<u64, u32>,
    names: QuickMap<Atom, u32>,
    error: Option<SyntaxError>,
    pos: u32,
}

/// How a pattern's names get their values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum How {
    /// First value of a declared name.
    Init,
    Assign,
}

const MAX_REGISTERS: R = 250;
/// With so many in use, what a deeply nested expression has worked out so
/// far is put aside (see [`Op::Stash`]) before going further in.
pub(crate) const MANY_REGISTERS: R = 200;
/// Most registers for variables; more of them go to memory.
const FOR_VARIABLES: R = 190;
/// The same for a function that needs many registers for other things.
const FOR_FEW: R = 30;

/// Make the code of a function when it is first needed.
pub fn compile(p: &Pending, atoms: &mut Atoms) -> PResult<Code> {
    match p {
        Pending::DefaultCtor(derived) => Ok(default_ctor(*derived, atoms)),
        Pending::Function {
            func,
            unit,
            chain,
            named,
        } => {
            let mut try_with = |room: R| {
                let mut c = Comp::new(atoms, unit.clone(), func, chain.clone());
                c.room = room;
                let r = c.function(func, *named);
                let full = c.full;
                (r.and_then(|_| c.finish()), full)
            };
            match try_with(FOR_VARIABLES) {
                (_, true) => try_with(FOR_FEW).0,
                (r, _) => r,
            }
        }
    }
}

/// Make the code of a script, a module or a text given to `eval`.
pub fn compile_program(
    prog: &Program,
    unit: Rc<Unit>,
    chain: Option<Rc<Chain>>,
    atoms: &mut Atoms,
) -> PResult<Code> {
    let mut try_with = |room: R| {
        let mut c = Comp::new(atoms, unit.clone(), &prog.func, chain.clone());
        c.borrows_this = matches!(unit.mode, Mode::Eval { direct: true, .. });
        c.room = room;
        let r = c.program(prog);
        let full = c.full;
        (r.and_then(|_| c.finish()), full)
    };
    match try_with(FOR_VARIABLES) {
        (_, true) => try_with(FOR_FEW).0,
        (r, _) => r,
    }
}

fn default_ctor(derived: bool, atoms: &mut Atoms) -> Code {
    let source = Source::new(JsStr::empty(), JsStr::empty());
    let unit = Rc::new(Unit {
        info: Info {
            scopes: Vec::new(),
            funcs: vec![FnInfo::default()],
        },
        hoisted: Default::default(),
        source,
        mode: Mode::Script,
    });
    let mut c = Comp::with(atoms, unit, FnInfo::default(), None, true);
    c.next = 1;
    if derived {
        c.code.extra = true;
        let me = c.tmp();
        c.op(Op::Itself { d: me });
        let nt = c.tmp();
        c.op(Op::NewTarget { d: nt });
        let base = c.tmp();
        c.tmp();
        let args = c.tmp();
        c.op(Op::SuperClass { d: base, f: me });
        c.op(Op::RestArgs { d: args, from: 0 });
        c.op(Op::SuperSpread { d: 0, base, nt });
        c.init_fields(me, 0);
        c.op(Op::Ret { s: 0 });
    } else {
        let me = c.tmp();
        c.op(Op::Itself { d: me });
        c.init_fields(me, 0);
        c.op(Op::RetUndef);
    }
    c.finish().unwrap_or_default()
}

impl<'a> Comp<'a> {
    fn new(atoms: &'a mut Atoms, unit: Rc<Unit>, f: &Func, outer: Option<Rc<Chain>>) -> Comp<'a> {
        let info = unit.info.funcs[f.id as usize].clone();
        let mut c = Comp::with(atoms, unit, info, outer, f.strict);
        c.is_async = f.is_async;
        c.is_gen = f.is_gen;
        c.derived = f.kind == FnKind::DerivedCtor;
        c.borrows_this = f.kind == FnKind::Arrow;
        c.allow = f.allow;
        c
    }

    fn with(
        atoms: &'a mut Atoms,
        unit: Rc<Unit>,
        info: FnInfo,
        outer: Option<Rc<Chain>>,
        strict: bool,
    ) -> Comp<'a> {
        Comp {
            atoms,
            unit,
            code: Code {
                strict,
                ..Default::default()
            },
            info,
            is_async: false,
            is_gen: false,
            derived: false,
            borrows_this: false,
            allow: Allow::default(),
            room: FOR_VARIABLES,
            full: false,
            scopes: Vec::new(),
            outer,
            next: 0,
            labels: Vec::new(),
            ctxs: Vec::new(),
            pending_labels: Vec::new(),
            shorts: Vec::new(),
            ground: R::MAX,
            completion: None,
            numbers: Default::default(),
            names: Default::default(),
            error: None,
            pos: u32::MAX,
        }
    }

    // ---- small tools ----

    pub fn op(&mut self, o: Op) {
        self.code.ops.push(o);
    }

    pub fn here(&self) -> At {
        self.code.ops.len() as At
    }

    /// The next instructions come from this place in the text.
    pub fn place(&mut self, pos: u32) {
        if self.pos != pos {
            self.pos = pos;
            let at = self.here();
            match self.code.places.last_mut() {
                Some(l) if l.0 == at => l.1 = pos,
                _ => self.code.places.push((at, pos)),
            }
        }
    }

    pub fn tmp(&mut self) -> R {
        let r = self.next;
        if r >= MAX_REGISTERS {
            self.full = true;
            self.fail("The function is too large");
            return 0;
        }
        self.next += 1;
        self.code.registers = self.code.registers.max(self.next as u32);
        r
    }

    pub fn fail(&mut self, m: &str) {
        let pos = self.pos;
        self.error.get_or_insert_with(|| SyntaxError {
            message: m.into(),
            pos,
        });
    }

    pub fn deep(&self, pos: u32) -> PResult<()> {
        if crate::stack::low() {
            return Err(SyntaxError {
                message: "The code is nested too deeply".into(),
                pos,
            });
        }
        Ok(())
    }

    pub fn label(&mut self) -> L {
        self.labels.push(None);
        self.labels.len() as L - 1
    }

    pub fn set(&mut self, l: L) {
        self.labels[l as usize] = Some(self.here());
    }

    pub fn jump(&mut self, t: L) {
        self.op(Op::Jump { t });
    }

    pub fn constant(&mut self, c: Constant) -> u32 {
        self.code.constants.push(c);
        self.code.constants.len() as u32 - 1
    }

    /// The constant that holds a name.
    pub fn name(&mut self, a: Atom) -> u32 {
        if let Some(i) = self.names.get(&a) {
            return *i;
        }
        let i = self.constant(Constant::Name(a));
        self.names.insert(a, i);
        i
    }

    pub fn number(&mut self, d: R, v: f64) {
        if v as i32 as f64 == v && !(v == 0.0 && v.is_sign_negative()) {
            self.op(Op::Int { d, v: v as i32 });
            return;
        }
        let k = match self.numbers.get(&v.to_bits()) {
            Some(k) => *k,
            None => {
                let k = self.constant(Constant::Num(v));
                self.numbers.insert(v.to_bits(), k);
                k
            }
        };
        self.op(Op::K { d, k });
    }

    pub fn string(&mut self, d: R, s: &JsStr) {
        let a = self.atoms.intern(s);
        let k = self.name(a);
        self.op(Op::K { d, k });
    }

    /// A new cache for a property name.
    pub fn cache(&mut self, a: Atom) -> u32 {
        self.code.names.push(a);
        self.code.caches.push(Cell::new(Cache::NEW));
        self.code.names.len() as u32 - 1
    }

    fn finish(mut self) -> PResult<Code> {
        if let Some(e) = self.error {
            return Err(e);
        }
        let labels = &self.labels;
        let at = |t: &mut u32| *t = labels[*t as usize].unwrap_or(0);
        for o in &mut self.code.ops {
            if let Some(t) = o.target() {
                at(t);
            }
        }
        for h in &mut self.code.handlers {
            at(&mut h.target);
        }
        self.code.registers = self.code.registers.max(self.code.params + 1);
        self.code.module = self.unit.source.module.get();
        self.code.ops.shrink_to_fit();
        Ok(self.code)
    }

    // ---- scopes and names ----

    fn envs(&self) -> usize {
        self.scopes.iter().filter(|s| s.chain.is_some()).count()
    }

    fn chain(&self) -> Option<Rc<Chain>> {
        let own = self.scopes.iter().rev().find_map(|s| s.chain.clone());
        own.or_else(|| self.outer.clone())
    }

    /// Make room for a scope's variables. `fixed`: registers parameters are
    /// in already. `ready_env`: a module's memory exists before it runs.
    fn enter(&mut self, id: u32, fixed: &[(Atom, R)], ready_env: bool) {
        let unit = self.unit.clone();
        let vars = &unit.info.scopes[id as usize].vars;
        let mut s = LocalScope {
            base: self.next,
            ground: self.ground,
            ..Default::default()
        };
        let mut slots: QuickMap<Atom, (u32, VarKind)> = Default::default();
        let (mut slot, mut defined, mut imports) = (0, 0, 0);
        // Those that find no register go to memory too.
        let given = |a: Atom| fixed.iter().any(|f| f.0 == a);
        let mut left = self.room.saturating_sub(self.next) as usize;
        let mut in_memory: Vec<bool> = Vec::with_capacity(vars.len());
        for v in vars {
            let free = v.captured || (given(v.name) && !v.early);
            in_memory.push(v.captured || (!free && left == 0));
            left = left.saturating_sub(!free as usize);
        }
        for unset in [false, true] {
            let all = vars.iter().zip(&in_memory);
            for (v, there) in all.filter(|v| v.0.kind.unset_first() == unset) {
                if !there {
                    continue;
                }
                let mut at = slot;
                if v.kind == VarKind::Import {
                    // Its place in the module's list of imports.
                    at = imports;
                    imports += 1;
                } else {
                    slot += 1;
                }
                slots.insert(v.name, (at, v.kind));
                let local = Local {
                    kind: v.kind,
                    loc: Loc::Slot(at),
                    ready: v.ready,
                };
                s.vars.insert(v.name, local);
            }
            if !unset {
                defined = slot;
            }
        }
        if !slots.is_empty() {
            if slot > u16::MAX as u32 {
                self.fail("The function has too many variables");
            }
            if !ready_env {
                self.op(Op::PushEnv {
                    vars: defined as u16,
                    total: slot as u16,
                });
            }
            s.chain = Some(Rc::new(Chain {
                parent: self.chain(),
                vars: slots,
                with: None,
                function: false,
                params: false,
            }));
        }
        let first = self.next;
        let mut unset = Vec::new();
        let in_registers = || vars.iter().zip(&in_memory).filter(|v| !v.1).map(|v| v.0);
        for v in in_registers() {
            if v.kind == VarKind::FnName && !v.used {
                continue;
            }
            let given = fixed.iter().rev().find(|f| f.0 == v.name && !v.early);
            let r = match given {
                Some(f) => f.1,
                None => self.tmp(),
            };
            if v.kind == VarKind::This || (v.kind.unset_first() && v.early) {
                unset.push(r);
            }
            let local = Local {
                kind: v.kind,
                loc: Loc::Reg(r),
                ready: v.ready,
            };
            s.vars.insert(v.name, local);
        }
        // Registers hold old values: `var`s begin undefined.
        let plain = |k: VarKind| matches!(k, VarKind::Var | VarKind::Hidden);
        if self.next > first && in_registers().any(|v| plain(v.kind)) {
            self.op(Op::Clear {
                a: first,
                b: self.next,
            });
        }
        for d in unset {
            self.op(Op::Empty { d });
        }
        self.scopes.push(s);
        self.ground = self.next;
    }

    /// Mark the innermost scope as a function's own level. `params`: the
    /// body has another.
    fn mark_function(&mut self, params: bool) {
        let s = self.scopes.last_mut().expect("a scope");
        s.function = true;
        if let Some(c) = s.chain.take() {
            let c = Rc::try_unwrap(c).unwrap_or_else(|c| Chain {
                parent: c.parent.clone(),
                vars: c.vars.clone(),
                with: c.with.clone(),
                function: true,
                params: false,
            });
            s.chain = Some(Rc::new(Chain {
                function: true,
                params,
                ..c
            }));
        }
    }

    fn leave(&mut self) {
        let s = self.scopes.pop().expect("a scope");
        if s.chain.is_some() {
            self.op(Op::PopEnv { n: 1 });
        }
        self.next = s.base;
        self.ground = s.ground;
    }

    pub fn enter_scope(&mut self, id: u32) {
        self.enter(id, &[], false);
    }

    pub fn leave_scope(&mut self) {
        self.leave();
    }

    fn has_names(&self, id: u32) -> bool {
        !self.unit.info.scopes[id as usize].vars.is_empty()
    }

    pub fn find(&self, a: Atom, pos: u32) -> Found {
        self.find_from(a, pos, false)
    }

    /// `outer`: only variables of a whole function or program.
    fn find_from(&self, a: Atom, pos: u32, outer: bool) -> Found {
        let mut withs = Vec::new();
        let mut depth = 0u16;
        for s in self.scopes.iter().rev() {
            let place = |l: Loc| match l {
                Loc::Reg(r) => Place::Reg(r),
                Loc::Slot(slot) => Place::Env { depth, slot },
            };
            let fits = |k: VarKind| !outer || matches!(k, VarKind::Var | VarKind::Param);
            if let Some(v) = s.vars.get(&a).filter(|v| fits(v.kind)) {
                let place = match v.kind {
                    VarKind::Import => match v.loc {
                        Loc::Slot(i) => Place::Import(i),
                        Loc::Reg(_) => Place::Global,
                    },
                    _ => place(v.loc),
                };
                return Found {
                    place,
                    kind: v.kind,
                    check: v.kind.unset_first() && pos < v.ready,
                    withs,
                };
            }
            if let Some((w, all)) = &s.with {
                if all.as_ref().is_none_or(|l| l.contains(&a)) {
                    if let Some(w) = s.vars.get(w) {
                        withs.push((place(w.loc), all.is_none()));
                    }
                }
            }
            if let (true, Some(v)) = (s.function, s.vars.get(&n::EVAL_VARS)) {
                withs.push((place(v.loc), false));
            }
            depth += s.chain.is_some() as u16;
        }
        let mut c = self.outer.as_deref();
        while let Some(s) = c {
            if let Some((slot, kind)) = s.vars.get(&a) {
                let place = match kind {
                    VarKind::Import => Place::Import(*slot),
                    _ => Place::Env { depth, slot: *slot },
                };
                return Found {
                    place,
                    kind: *kind,
                    check: kind.unset_first(),
                    withs,
                };
            }
            let at = |a: Atom| s.vars.get(&a).map(|v| Place::Env { depth, slot: v.0 });
            if let Some((w, all)) = &s.with {
                if all.as_ref().is_none_or(|l| l.contains(&a)) {
                    withs.extend(at(*w).map(|p| (p, all.is_none())));
                }
            }
            if let (true, Some(p)) = (s.function, at(n::EVAL_VARS)) {
                withs.push((p, false));
            }
            depth += 1;
            c = s.parent.as_deref();
        }
        Found {
            place: Place::Global,
            kind: VarKind::Var,
            check: false,
            withs,
        }
    }

    /// Fetch what is at a place.
    pub fn fetch(&mut self, p: Place, d: R) {
        match p {
            Place::Reg(s) if s != d => self.op(Op::Move { d, s }),
            Place::Reg(_) => {}
            Place::Env { depth, slot } => self.op(Op::GetEnv { d, depth, slot }),
            Place::Import(i) => self.op(Op::GetImport { d, i }),
            Place::Global => self.op(Op::Undef { d }),
        }
    }

    /// Try `with` objects first; `found` runs for each with the register of
    /// the object that has the name.
    pub fn try_withs(
        &mut self,
        a: Atom,
        withs: &[(Place, bool)],
        end: L,
        mut found: impl FnMut(&mut Self, R, u32, bool),
    ) {
        let name = self.name(a);
        for (p, is_this) in withs {
            let mark = self.next;
            let o = self.tmp();
            let t = self.tmp();
            self.fetch(*p, o);
            self.op(Op::WithHas { d: t, o, name });
            let no = self.label();
            self.op(Op::JFalse { s: t, t: no });
            found(self, o, name, *is_this);
            self.jump(end);
            self.set(no);
            self.next = mark;
        }
    }

    pub fn load(&mut self, a: Atom, pos: u32, d: R) {
        self.load_as(a, pos, d, false);
    }

    /// Without looking in the objects of `with`.
    pub fn load_plain(&mut self, a: Atom, pos: u32, d: R) {
        let mut f = self.find(a, pos);
        f.withs.clear();
        self.load_from(f, a, pos, d, false);
    }

    pub fn store_plain(&mut self, a: Atom, pos: u32, s: R) {
        let mut f = self.find(a, pos);
        f.withs.clear();
        self.store_at(f, a, pos, s, How::Assign);
    }

    /// `quiet`: for `typeof`, an unknown name is no error.
    pub fn load_as(&mut self, a: Atom, pos: u32, d: R, quiet: bool) {
        let f = self.find(a, pos);
        self.load_from(f, a, pos, d, quiet);
    }

    fn load_from(&mut self, f: Found, a: Atom, pos: u32, d: R, quiet: bool) {
        self.place(pos);
        let end = self.label();
        if !f.withs.is_empty() {
            self.try_withs(a, &f.withs, end, |c, o, name, _| {
                c.op(Op::WithGet { d, o, name });
            });
        }
        match f.place {
            Place::Global => {
                if a == n::N_UNDEFINED {
                    self.op(Op::Undef { d });
                } else {
                    let ic = self.cache(a);
                    self.op(if quiet {
                        Op::TryGlobal { d, ic }
                    } else {
                        Op::GetGlobal { d, ic }
                    });
                }
            }
            Place::Env { depth, slot } if f.check => {
                self.code.checked.push((self.here(), a));
                self.op(Op::GetEnvChecked { d, depth, slot });
            }
            p => {
                self.fetch(p, d);
                if f.check {
                    let name = self.name(a);
                    self.op(Op::Check { s: d, name });
                }
            }
        }
        self.set(end);
    }

    pub fn store(&mut self, a: Atom, pos: u32, s: R, how: How) {
        let f = self.find(a, pos);
        self.store_at(f, a, pos, s, how);
    }

    fn store_at(&mut self, mut f: Found, a: Atom, pos: u32, s: R, how: How) {
        self.place(pos);
        let end = self.label();
        if how == How::Init {
            if let Place::Global = f.place {
                let name = self.name(a);
                self.op(Op::InitGlobal { s, name });
                return;
            }
            f.withs.clear();
        }
        if !f.withs.is_empty() {
            self.try_withs(a, &f.withs, end, |c, o, name, _| {
                c.op(Op::WithSet { o, s, name });
            });
        }
        let fixed = matches!(
            f.kind,
            VarKind::Const | VarKind::Import | VarKind::FnName | VarKind::This
        );
        if how == How::Assign && (f.check || fixed) {
            if f.check {
                let mark = self.next;
                let t = self.tmp();
                self.fetch(f.place, t);
                let name = self.name(a);
                self.op(Op::Check { s: t, name });
                self.next = mark;
            }
            if fixed {
                // Old code may assign to a function's own name in vain.
                if f.kind != VarKind::FnName || self.code.strict {
                    let name = self.name(a);
                    self.op(Op::ConstError { name });
                }
                self.set(end);
                return;
            }
        }
        match f.place {
            Place::Reg(d) if d != s => self.op(Op::Move { d, s }),
            Place::Reg(_) | Place::Import(_) => {}
            Place::Env { depth, slot } => self.op(Op::SetEnv { s, depth, slot }),
            Place::Global => {
                let ic = self.cache(a);
                self.op(Op::SetGlobal { s, ic });
            }
        }
        self.set(end);
    }

    /// The register of a variable that can be read right there.
    pub fn register_of(&self, a: Atom, pos: u32) -> Option<R> {
        let f = self.find(a, pos);
        match f.place {
            Place::Reg(r) if !f.check && f.withs.is_empty() => Some(r),
            _ => None,
        }
    }

    /// `this`, in a register.
    pub fn this(&mut self, pos: u32) -> R {
        if !self.derived && !self.borrows_this {
            return 0;
        }
        let d = self.tmp();
        self.load_this(pos, d);
        d
    }

    pub fn load_this(&mut self, pos: u32, d: R) {
        let f = self.find(n::THIS_VAR, 0);
        let own = !self.derived && !self.borrows_this;
        if !own && !matches!(f.place, Place::Global) {
            self.place(pos);
            self.fetch(f.place, d);
            if f.kind == VarKind::This {
                let name = self.name(n::THIS_VAR);
                self.op(Op::Check { s: d, name });
            }
        } else if d != 0 {
            self.op(Op::Move { d, s: 0 });
        }
    }

    /// The running function, or for arrow functions the one around.
    pub fn load_special(&mut self, a: Atom, d: R) {
        let mut f = self.find(a, u32::MAX);
        if !self.borrows_this {
            f.place = Place::Global;
        }
        match (f.place, a) {
            (Place::Global, n::NEW_TARGET_VAR) => self.op(Op::NewTarget { d }),
            (Place::Global, _) => self.op(Op::Itself { d }),
            (p, _) => self.fetch(p, d),
        }
    }

    // ---- functions ----

    pub fn proto(&mut self, f: &Rc<Func>, name: Atom, named: bool) -> Rc<Proto> {
        let length = f.params.iter().take_while(|p| p.init.is_none()).count();
        Rc::new(Proto {
            realm: Default::default(),
            name,
            kind: f.kind,
            is_async: f.is_async,
            is_gen: f.is_gen,
            strict: f.strict,
            length: length as u32,
            start: f.start,
            end: f.end,
            source: self.unit.source.clone(),
            pending: RefCell::new(Some(Pending::Function {
                func: f.clone(),
                unit: self.unit.clone(),
                chain: self.chain(),
                named,
            })),
            code: OnceCell::new(),
        })
    }

    pub fn closure(&mut self, f: &Rc<Func>, name: Atom, named: bool, d: R) {
        let p = self.proto(f, name, named);
        let k = self.constant(Constant::Function(p));
        self.op(Op::Closure { d, k });
    }

    pub fn uses_home(&self, f: &Func) -> bool {
        self.unit.info.funcs[f.id as usize].home
    }

    /// Run the function that sets a new object's fields, if there is one.
    pub fn init_fields(&mut self, class: R, this: R) {
        let mark = self.next;
        let base = self.tmp();
        let t = self.tmp();
        let none = self.label();
        self.op(Op::GetFields { d: base, class });
        self.op(Op::JUndef { s: base, t: none });
        self.op(Op::Move { d: t, s: this });
        let d = base;
        self.op(Op::Call { d, base, n: 0 });
        self.set(none);
        self.next = mark;
    }

    /// Values a function's hidden variables begin with.
    fn hidden_vars(&mut self) {
        let t = self.next;
        for a in [n::THIS_VAR, n::FN_VAR, n::NEW_TARGET_VAR] {
            let own = self.scopes.last().and_then(|s| s.vars.get(&a)).copied();
            let Some(v) = own.filter(|v| v.kind == VarKind::Hidden) else {
                continue;
            };
            let d = match v.loc {
                Loc::Reg(r) => r,
                Loc::Slot(_) => self.tmp(),
            };
            match a {
                n::THIS_VAR => self.op(Op::Move { d, s: 0 }),
                n::FN_VAR => self.op(Op::Itself { d }),
                _ => self.op(Op::NewTarget { d }),
            }
            if let Loc::Slot(slot) = v.loc {
                self.op(Op::SetEnv {
                    s: d,
                    depth: 0,
                    slot,
                });
            }
            self.next = t;
        }
    }

    fn function(&mut self, f: &Rc<Func>, named: bool) -> PResult<()> {
        let count = f.params.len();
        if count > 60_000 {
            self.fail("Too many parameters");
        }
        // Very many parameters are taken from a list instead.
        let listed = count > 100;
        let count = if listed { 0 } else { count };
        self.code.params = count as u32;
        self.code.extra = self.info.args || f.rest.is_some() || listed;
        self.next = 0;
        (0..=count).for_each(|_| {
            self.tmp();
        });
        self.place(f.start);
        if self.info.this && !f.strict && f.kind != FnKind::Arrow {
            self.code.old_this = true;
        }
        if f.kind == FnKind::Ctor {
            let d = self.tmp();
            self.op(Op::Itself { d });
            self.init_fields(d, 0);
            self.next = d;
        }
        if named && self.has_names(f.name_scope) {
            self.enter(f.name_scope, &[], false);
            let s = self.tmp();
            let a = f.name.expect("a name");
            if let Some(v) = self.scopes.last().and_then(|s| s.vars.get(&a)).copied() {
                match v.loc {
                    Loc::Reg(d) => self.op(Op::Itself { d }),
                    Loc::Slot(slot) => {
                        self.op(Op::Itself { d: s });
                        self.op(Op::SetEnv { s, depth: 0, slot });
                    }
                }
            }
            self.next = s;
        }
        let split = f.scope != f.body_scope.id;
        let mut fixed = Vec::new();
        for (i, p) in f.params.iter().enumerate() {
            if let (Pat::Ident(a, _), false) = (&p.pat, listed) {
                fixed.push((*a, i as R + 1));
            }
        }
        self.enter(f.scope, &fixed, false);
        self.mark_function(split);
        if f.kind != FnKind::Arrow {
            self.hidden_vars();
        }
        let own = |c: &Self, a: Atom| c.scopes.last().and_then(|s| s.vars.get(&a)).copied();
        if self.info.args {
            if self.info.mapped {
                let slot = |a: &(Atom, R)| match own(self, a.0).map(|v| v.loc) {
                    Some(Loc::Slot(s)) => Some(s),
                    _ => None,
                };
                // Of two parameters with one name, the last has it.
                let mut m: Vec<Option<u32>> = fixed.iter().map(slot).collect();
                for i in 0..m.len() {
                    if fixed[i + 1..].iter().any(|f| f.0 == fixed[i].0) {
                        m[i] = None;
                    }
                }
                self.code.mapped = m;
            }
            // Those of old functions know the function; whether they follow
            // the parameters is in the code's `mapped`.
            let mapped = !f.strict && f.simple;
            if let Some(v) = own(self, n::ARGUMENTS) {
                if let Loc::Reg(d) = v.loc {
                    self.op(Op::Args { d, mapped });
                } else {
                    let d = self.tmp();
                    self.op(Op::Args { d, mapped });
                    self.store(n::ARGUMENTS, u32::MAX, d, How::Init);
                    self.next = d;
                }
            }
        }
        let list = self.next;
        if listed {
            let d = self.tmp();
            self.op(Op::RestArgs { d, from: 0 });
            self.tmp();
        }
        for (i, p) in f.params.iter().enumerate() {
            let r = if listed {
                let k = list + 1;
                self.op(Op::Int { d: k, v: i as i32 });
                self.op(Op::GetAt { d: k, o: list, k });
                k
            } else {
                i as R + 1
            };
            if let Some(e) = &p.init {
                let given = self.label();
                self.op(Op::JNotUndef { s: r, t: given });
                let mark = self.next;
                let t = self.tmp();
                self.named(e, single_name(&p.pat), t)?;
                self.op(Op::Move { d: r, s: t });
                self.next = mark;
                self.set(given);
            }
            match &p.pat {
                Pat::Ident(a, _) => {
                    // A later parameter with the same name wins.
                    let last = fixed.iter().rev().find(|f| f.0 == *a);
                    if listed || last.is_some_and(|f| f.1 == r) {
                        self.store(*a, u32::MAX, r, How::Init);
                    }
                }
                p => self.bind(p, r, How::Init)?,
            }
        }
        if let Some(p) = &f.rest {
            let d = self.tmp();
            if listed {
                // Without those that parameters took.
                self.op(Op::Move { d, s: list });
                self.op(Op::ListFrom {
                    a: d,
                    n: f.params.len() as u16,
                });
            } else {
                self.op(Op::RestArgs {
                    d,
                    from: count as u16,
                });
            }
            self.bind(p, d, How::Init)?;
            self.next = d;
        }
        if split {
            let id = f.body_scope.id;
            let unit = self.unit.clone();
            let vars = &unit.info.scopes[id as usize].vars;
            let both: Vec<(Atom, Found)> = vars
                .iter()
                .filter(|v| v.kind == VarKind::Var)
                .filter(|v| own(self, v.name).is_some())
                .map(|v| (v.name, self.find(v.name, u32::MAX)))
                .collect();
            // Variables with a parameter's name begin with its value.
            let mut values = Vec::new();
            for (a, found) in both {
                let t = self.tmp();
                self.fetch(found.place, t);
                values.push((a, t));
            }
            self.enter(id, &[], false);
            self.mark_function(false);
            for (a, t) in values {
                self.store(a, u32::MAX, t, How::Init);
            }
        }
        if self.is_gen {
            self.op(Op::Start);
        }
        if f.kind == FnKind::Fields {
            self.fields(f)?;
        }
        self.hoist(&f.body);
        self.body(&f.body)?;
        self.place(f.end.saturating_sub(1));
        self.end_function();
        Ok(())
    }

    /// The function ends without `return`.
    fn end_function(&mut self) {
        if self.derived {
            let s = self.tmp();
            self.op(Op::Undef { d: s });
            self.ret(s);
        } else {
            self.op(Op::RetUndef);
        }
    }

    fn ret(&mut self, s: R) {
        if self.derived {
            let this = self.tmp();
            let f = self.find(n::THIS_VAR, u32::MAX);
            self.fetch(f.place, this);
            self.op(Op::RetThis { s, this });
        } else {
            self.op(Op::Ret { s });
        }
    }

    fn fields(&mut self, f: &Func) -> PResult<()> {
        for x in &f.fields {
            let mark = self.next;
            self.place(x.pos);
            if let FieldKey::Block(b) = &x.key {
                let base = self.tmp();
                let this = self.tmp();
                self.closure(b, n::EMPTY, false, base);
                self.op(Op::SetHome { f: base, home: 0 });
                self.op(Op::Move { d: this, s: 0 });
                self.op(Op::Call {
                    d: base,
                    base,
                    n: 0,
                });
                self.next = mark;
                continue;
            }
            let k = self.tmp();
            let v = self.tmp();
            match &x.key {
                FieldKey::Computed(a) | FieldKey::Private(a) => self.load(*a, u32::MAX, k),
                FieldKey::Method(kind, a, from) => {
                    self.load(*a, u32::MAX, k);
                    self.load(*from, u32::MAX, v);
                    let kind = *kind as u8;
                    self.op(Op::AddPrivateMethod {
                        o: 0,
                        k,
                        f: v,
                        kind,
                    });
                    self.next = mark;
                    continue;
                }
                FieldKey::Index(i) => self.number(k, *i as f64),
                _ => {}
            }
            let name = match &x.key {
                FieldKey::Name(a) | FieldKey::Private(a) => Some(*a),
                FieldKey::Index(i) => Some(self.atoms.intern_str(&i.to_string())),
                _ => None,
            };
            match &x.value {
                Some(e) => {
                    self.named(e, name, v)?;
                    if name.is_none() && is_anonymous(e) {
                        self.op(Op::NameFn { f: v, k, prefix: 0 });
                    }
                }
                None => self.op(Op::Undef { d: v }),
            }
            self.place(x.pos);
            match &x.key {
                FieldKey::Name(a) => {
                    let ic = self.cache(*a);
                    self.op(Op::Define { o: 0, s: v, ic });
                }
                FieldKey::Private(_) => self.op(Op::AddPrivate { o: 0, k, s: v }),
                _ => self.op(Op::DefineAt { o: 0, k, s: v }),
            }
            self.next = mark;
        }
        Ok(())
    }

    /// Functions declared in a list of statements exist from its start.
    fn hoist(&mut self, body: &[Stmt]) {
        for s in body {
            let mut s = s;
            while let S::Label(_, b) = &s.s {
                s = b;
            }
            let S::Function(f, _) = &s.s else { continue };
            let a = f.name.expect("a name");
            let shown = if a == n::STAR_DEFAULT { n::DEFAULT } else { a };
            let mark = self.next;
            let d = self.tmp();
            self.closure(f, shown, false, d);
            let global = matches!(self.find(a, u32::MAX).place, Place::Global);
            let dynamic = !self.find(a, u32::MAX).withs.is_empty();
            let how = if global || dynamic {
                How::Assign
            } else {
                How::Init
            };
            self.store(a, u32::MAX, d, how);
            self.next = mark;
        }
    }

    fn program(&mut self, prog: &Program) -> PResult<()> {
        let f = &prog.func;
        self.tmp();
        let mode = self.unit.mode;
        let is_module = mode == Mode::Module;
        if self.has_names(f.scope) || is_module {
            self.enter(f.scope, &[], is_module);
            self.mark_function(false);
            self.hidden_vars();
        }
        if !is_module {
            let d = self.tmp();
            self.op(Op::Undef { d });
            self.completion = Some(d);
        }
        let functions = |body: &[Stmt]| -> Vec<Atom> {
            let name = |mut s: &Stmt| {
                while let S::Label(_, b) = &s.s {
                    s = b;
                }
                match &s.s {
                    S::Function(f, _) => f.name,
                    _ => None,
                }
            };
            body.iter().filter_map(name).collect()
        };
        match mode {
            Mode::Module => {}
            Mode::Script
            | Mode::Eval {
                own_vars: false, ..
            } => {
                let functions = functions(&f.body);
                let eval = mode != Mode::Script;
                let kept = |l: &&Lex| !eval && l.kind != LexKind::Function;
                let lexical = f.body_scope.lex.iter().filter(kept);
                let d = Declared {
                    vars: f
                        .vars
                        .iter()
                        .filter(|a| !functions.contains(a))
                        .copied()
                        .collect(),
                    lexical: lexical
                        .map(|l| (l.name, l.kind == LexKind::Const))
                        .collect(),
                    hoisted: f.hoisted.clone(),
                    functions,
                    eval,
                };
                self.declare(d)?;
            }
            Mode::Eval { own_vars: true, .. } => {}
        }
        self.hoist(&f.body);
        if is_module {
            self.op(Op::Start);
        }
        self.body(&f.body)?;
        match self.completion {
            Some(s) => self.op(Op::Ret { s }),
            None => self.op(Op::RetUndef),
        }
        Ok(())
    }

    /// Declare a script's names, or those of an `eval` in a function.
    fn declare(&mut self, d: Declared) -> PResult<()> {
        let mut c = self.outer.clone();
        let names: Vec<Atom> = d.vars.iter().chain(&d.functions).copied().collect();
        while let Some(s) = &c {
            for a in &names {
                if let Some((_, k)) = s.vars.get(a) {
                    let lexical = k.unset_first()
                        || *k == VarKind::Function
                        || (s.params && *a == n::ARGUMENTS);
                    if lexical {
                        let name = self.atoms.str(*a);
                        return Err(SyntaxError {
                            message: format!("Identifier '{name}' has already been declared"),
                            pos: 0,
                        });
                    }
                }
            }
            if s.function && s.vars.contains_key(&n::EVAL_VARS) {
                // Names go into an object the function keeps for them.
                let place = self.find(n::EVAL_VARS, u32::MAX).place;
                let o = self.tmp();
                self.fetch(place, o);
                let there = self.label();
                self.op(Op::JNotUndef { s: o, t: there });
                self.op(Op::NewObject { d: o, room: 0 });
                let v = self.tmp();
                self.op(Op::Null { d: v });
                self.op(Op::SetProto { o, s: v });
                if let Place::Env { depth, slot } = place {
                    self.op(Op::SetEnv { s: o, depth, slot });
                }
                self.set(there);
                let t = self.tmp();
                self.op(Op::Undef { d: v });
                for a in d.vars.iter().chain(&d.functions).chain(&d.hoisted) {
                    if s.vars.contains_key(a) {
                        continue;
                    }
                    let name = self.name(*a);
                    let known = self.label();
                    self.op(Op::WithHas { d: t, o, name });
                    self.op(Op::JTrue { s: t, t: known });
                    let ic = self.cache(*a);
                    self.op(Op::Define { o, s: v, ic });
                    self.set(known);
                }
                return Ok(());
            }
            c = s.parent.clone();
        }
        let k = self.constant(Constant::Declared(Rc::new(d)));
        self.op(Op::Declare { k });
        Ok(())
    }

    // ---- leaving loops, `try` and so on ----

    fn region(&mut self, error: R, env: R) -> Region {
        Region {
            start: self.here(),
            ranges: Vec::new(),
            target: self.label(),
            error,
            env,
        }
    }

    fn end_region(&mut self, mut r: Region) -> L {
        r.ranges.push((r.start, self.here()));
        for (from, to) in r.ranges {
            if from < to {
                self.code.handlers.push(Handler {
                    from,
                    to,
                    target: r.target,
                    error: r.error,
                    env: r.env,
                });
            }
        }
        r.target
    }

    fn close_iter(&mut self, it: R, is_async: bool, quiet: bool) {
        if !is_async {
            self.op(Op::Close { it, quiet });
            return;
        }
        let mark = self.next;
        let (d, env) = (self.tmp(), self.tmp());
        let none = self.label();
        if quiet {
            // Whatever goes wrong here, the earlier error counts.
            self.op(Op::SaveEnv { d: env });
            let r = self.region(d, env);
            self.op(Op::AsyncClose { it, d, quiet });
            self.op(Op::JUndef { s: d, t: none });
            self.op(Op::Await { d, s: d });
            let l = self.end_region(r);
            self.set(l);
        } else {
            self.op(Op::AsyncClose { it, d, quiet });
            self.op(Op::JUndef { s: d, t: none });
            self.op(Op::Await { d, s: d });
            self.op(Op::CheckObject { s: d });
        }
        self.set(none);
        self.next = mark;
    }

    /// Leave everything up to the target of `e`. `value` is what is returned.
    fn exit(&mut self, e: Exit, value: R) {
        let keep = match e {
            Exit::Jump { keep, .. } => keep,
            Exit::Return => 0,
        };
        let mut closed = Vec::new();
        let mut done = false;
        for i in (keep..self.ctxs.len()).rev() {
            let at = self.here();
            let mut close = |r: &mut Region| {
                r.ranges.push((r.start, at));
                closed.push(i);
            };
            match &mut self.ctxs[i] {
                Ctx::Target { .. } => {}
                Ctx::Catch(r) => close(r),
                Ctx::Iter {
                    it,
                    is_async,
                    region,
                } => {
                    close(region);
                    let (it, is_async) = (*it, *is_async);
                    self.close_iter(it, is_async, false);
                }
                Ctx::Finally {
                    entry,
                    state,
                    value: kept,
                    exits,
                    envs,
                    region,
                } => {
                    close(region);
                    let k = match exits.iter().position(|x| *x == e) {
                        Some(k) => k,
                        None => {
                            exits.push(e);
                            exits.len() - 1
                        }
                    };
                    let (entry, state, kept, envs) = (*entry, *state, *kept, *envs);
                    self.pop_envs(envs);
                    if e == Exit::Return && kept != value {
                        self.op(Op::Move { d: kept, s: value });
                    }
                    self.op(Op::Int {
                        d: state,
                        v: k as i32 + 2,
                    });
                    self.jump(entry);
                    done = true;
                    break;
                }
            }
        }
        if !done {
            match e {
                Exit::Jump { to, envs, .. } => {
                    self.pop_envs(envs);
                    self.jump(to);
                }
                Exit::Return => {
                    let mark = self.next;
                    self.ret(value);
                    self.next = mark;
                }
            }
        }
        let at = self.here();
        for i in closed {
            match &mut self.ctxs[i] {
                Ctx::Catch(r) => r.start = at,
                Ctx::Iter { region, .. } | Ctx::Finally { region, .. } => region.start = at,
                Ctx::Target { .. } => {}
            }
        }
    }

    fn pop_envs(&mut self, to: usize) {
        let n = self.envs() - to;
        if n > 0 {
            self.op(Op::PopEnv { n: n as u16 });
        }
    }

    /// After a `yield`: the generator may have been told to return.
    pub fn after_yield(&mut self, d: R) {
        let on = self.label();
        self.op(Op::JResumed { t: on });
        if self.is_async {
            self.op(Op::Await { d, s: d });
        }
        self.exit(Exit::Return, d);
        self.set(on);
    }

    pub fn return_value(&mut self, d: R) {
        self.exit(Exit::Return, d);
    }

    /// Run `body`, and `last` whatever happens in it.
    fn protected(
        &mut self,
        body: impl FnOnce(&mut Self) -> PResult<()>,
        last: impl FnOnce(&mut Self, R, R) -> PResult<()>,
    ) -> PResult<()> {
        let mark = self.next;
        let (state, value, env) = (self.tmp(), self.tmp(), self.tmp());
        self.op(Op::SaveEnv { d: env });
        let entry = self.label();
        let region = self.region(value, env);
        self.ctxs.push(Ctx::Finally {
            entry,
            state,
            value,
            exits: Vec::new(),
            envs: self.envs(),
            region,
        });
        let ground = std::mem::replace(&mut self.ground, self.next);
        body(self)?;
        self.ground = ground;
        let Some(Ctx::Finally { exits, region, .. }) = self.ctxs.pop() else {
            unreachable!()
        };
        let handler = self.end_region(region);
        self.op(Op::Int { d: state, v: 0 });
        self.jump(entry);
        self.set(handler);
        self.op(Op::RestoreEnv { s: env });
        self.op(Op::Int { d: state, v: 1 });
        self.set(entry);
        last(self, state, value)?;
        let normal = self.label();
        self.op(Op::JSEqI {
            a: state,
            v: 0,
            t: normal,
        });
        for (k, e) in exits.into_iter().enumerate() {
            let no = self.label();
            self.op(Op::JSNeI {
                a: state,
                v: k as i16 + 2,
                t: no,
            });
            self.exit(e, value);
            self.set(no);
        }
        self.op(Op::Throw { s: value });
        self.set(normal);
        self.next = mark;
        Ok(())
    }

    /// Run `body`, and close the iterator if it is left early.
    pub fn with_iterator(
        &mut self,
        it: R,
        is_async: bool,
        body: impl FnOnce(&mut Self) -> PResult<()>,
    ) -> PResult<()> {
        let mark = self.next;
        let (error, env) = (self.tmp(), self.tmp());
        self.op(Op::SaveEnv { d: env });
        let region = self.region(error, env);
        self.ctxs.push(Ctx::Iter {
            it,
            is_async,
            region,
        });
        let ground = std::mem::replace(&mut self.ground, self.next);
        body(self)?;
        self.ground = ground;
        let Some(Ctx::Iter { region, .. }) = self.ctxs.pop() else {
            unreachable!()
        };
        let handler = self.end_region(region);
        let over = self.label();
        self.jump(over);
        self.set(handler);
        self.op(Op::RestoreEnv { s: env });
        self.close_iter(it, is_async, true);
        self.op(Op::Throw { s: error });
        self.set(over);
        self.next = mark;
        Ok(())
    }

    // ---- statements ----

    /// Statements that may contain `using`.
    fn body(&mut self, all: &[Stmt]) -> PResult<()> {
        let kind = |s: &Stmt| match &s.s {
            S::Decl(k @ (DeclKind::Using | DeclKind::AwaitUsing), _) => Some(*k),
            _ => None,
        };
        let Some(_) = all.iter().find_map(kind) else {
            return all.iter().try_for_each(|s| self.stmt(s));
        };
        let wait = all.iter().any(|s| kind(s) == Some(DeclKind::AwaitUsing));
        self.disposing(wait, |c, list| {
            for s in all {
                if let S::Decl(k @ (DeclKind::Using | DeclKind::AwaitUsing), d) = &s.s {
                    for (p, e) in d {
                        let v = c.tmp();
                        let e = e.as_ref().expect("a value");
                        c.named(e, single_name(p), v)?;
                        c.place(s.pos);
                        let wait = *k == DeclKind::AwaitUsing;
                        c.op(Op::Using { list, s: v, wait });
                        c.bind(p, v, How::Init)?;
                        c.next = v;
                    }
                } else {
                    c.stmt(s)?;
                }
            }
            Ok(())
        })
    }

    fn disposing(
        &mut self,
        wait: bool,
        body: impl FnOnce(&mut Self, R) -> PResult<()>,
    ) -> PResult<()> {
        let mark = self.next;
        let list = self.tmp();
        self.op(Op::NewArray { d: list, room: 0 });
        self.protected(
            |c| body(c, list),
            |c, state, value| {
                let fine = c.label();
                c.op(Op::JSNeI {
                    a: state,
                    v: 1,
                    t: fine,
                });
                c.op(Op::Suppress { list, s: value });
                c.op(Op::Int { d: state, v: 0 });
                c.set(fine);
                let (d, error, env) = (c.tmp(), c.tmp(), c.tmp());
                let (again, end) = (c.label(), c.label());
                c.op(Op::SaveEnv { d: env });
                c.set(again);
                let r = c.region(error, env);
                c.op(Op::Dispose { list, d, t: end });
                if wait {
                    let no = c.label();
                    c.op(Op::JUndef { s: d, t: no });
                    c.op(Op::Await { d, s: d });
                    c.set(no);
                }
                c.jump(again);
                let h = c.end_region(r);
                c.set(h);
                c.op(Op::RestoreEnv { s: env });
                c.op(Op::Suppress { list, s: error });
                c.jump(again);
                c.set(end);
                c.op(Op::DisposeEnd { list });
                Ok(())
            },
        )?;
        self.next = mark;
        Ok(())
    }

    fn block(&mut self, scope: &Scope, body: &[Stmt]) -> PResult<()> {
        let names = self.has_names(scope.id);
        if names {
            self.enter(scope.id, &[], false);
            self.hoist(body);
        }
        self.body(body)?;
        if names {
            self.leave();
        }
        Ok(())
    }

    /// A statement with a value of its own begins with `undefined`.
    fn reset_completion(&mut self) {
        if let Some(d) = self.completion {
            self.op(Op::Undef { d });
        }
    }

    fn stmt(&mut self, s: &Stmt) -> PResult<()> {
        self.deep(s.pos)?;
        let mark = self.next;
        self.ground = mark;
        let labels = match &s.s {
            S::Label(..) => Vec::new(),
            _ => std::mem::take(&mut self.pending_labels),
        };
        self.place(s.pos);
        match &s.s {
            S::Empty => {}
            S::Function(f, _) => {
                if self.unit.hoisted.contains(&f.id) {
                    // Old code: from here on it is also the function's.
                    let a = f.name.expect("a name");
                    let t = self.tmp();
                    self.load(a, u32::MAX, t);
                    let f = self.find_from(a, u32::MAX, true);
                    self.store_at(f, a, s.pos, t, How::Assign);
                }
            }
            S::Expr(e) => match self.completion {
                Some(d) => {
                    let t = self.tmp();
                    self.ex(e, t)?;
                    self.op(Op::Move { d, s: t });
                }
                None => self.effect(e)?,
            },
            S::Decl(kind, d) => self.declaration(*kind, d)?,
            S::Class(c) => {
                let d = self.tmp();
                let a = c.name.expect("a name");
                let shown = if a == n::STAR_DEFAULT { n::DEFAULT } else { a };
                self.class(c, shown, d)?;
                self.store(a, u32::MAX, d, How::Init);
            }
            S::ExportDefault(e) => {
                let d = self.tmp();
                self.named(e, Some(n::DEFAULT), d)?;
                self.store(n::STAR_DEFAULT, u32::MAX, d, How::Init);
            }
            S::Return(e) => {
                let v = match e {
                    Some(e) if self.ctxs.is_empty() => self.any(e)?,
                    Some(e) => self.kept(e)?,
                    None => {
                        let v = self.tmp();
                        self.op(Op::Undef { d: v });
                        v
                    }
                };
                if self.is_async && self.is_gen && e.is_some() {
                    self.op(Op::Await { d: v, s: v });
                }
                self.place(s.pos);
                self.exit(Exit::Return, v);
            }
            S::If(test, yes, no) => {
                self.reset_completion();
                let other = self.label();
                self.jump_if(test, false, other)?;
                self.next = mark;
                self.stmt(yes)?;
                if let Some(no) = no {
                    let end = self.label();
                    self.jump(end);
                    self.set(other);
                    self.stmt(no)?;
                    self.set(end);
                } else {
                    self.set(other);
                }
            }
            S::For { .. } | S::ForIn { .. } | S::ForOf { .. } | S::While(..) | S::DoWhile(..) => {
                self.reset_completion();
                self.a_loop(s, labels)?;
            }
            S::Break(l) => self.jump_out(*l, false),
            S::Continue(l) => self.jump_out(*l, true),
            S::Throw(e) => {
                let v = self.any(e)?;
                self.place(s.pos);
                self.op(Op::Throw { s: v });
            }
            S::Try {
                block,
                catch,
                finally,
            } => {
                self.reset_completion();
                match finally {
                    None => self.try_catch(block, catch.as_deref())?,
                    Some(f) => {
                        let kept = self.completion.map(|c| (c, self.tmp()));
                        self.protected(
                            |c| c.try_catch(block, catch.as_deref()),
                            |c, _, _| {
                                if let Some((s, d)) = kept {
                                    c.op(Op::Move { d, s });
                                    c.op(Op::Undef { d: s });
                                }
                                c.block(&f.0, &f.1)?;
                                if let Some((d, s)) = kept {
                                    c.op(Op::Move { d, s });
                                }
                                Ok(())
                            },
                        )?;
                    }
                }
            }
            S::Switch(v, scope, cases) => {
                self.reset_completion();
                self.switch(v, scope, cases, labels)?;
            }
            S::Label(a, b) => {
                self.pending_labels.push(*a);
                if matches!(
                    b.s,
                    S::Label(..)
                        | S::For { .. }
                        | S::ForIn { .. }
                        | S::ForOf { .. }
                        | S::While(..)
                        | S::DoWhile(..)
                        | S::Switch(..)
                ) {
                    self.stmt(b)?;
                } else {
                    let labels = std::mem::take(&mut self.pending_labels);
                    let brk = self.label();
                    self.ctxs.push(Ctx::Target {
                        labels,
                        plain: false,
                        brk,
                        cont: None,
                        envs: self.envs(),
                    });
                    self.stmt(b)?;
                    self.ctxs.pop();
                    self.set(brk);
                }
                self.pending_labels.clear();
            }
            S::Block(scope, body) => self.block(scope, body)?,
            S::Alias(a, e, scope) => {
                let found = self.find(*a, u32::MAX);
                let all = &self.unit.info.scopes[*scope as usize];
                if all.find(*a).is_some_and(|i| all.vars[i].used) {
                    let d = self.tmp();
                    self.ex(e, d)?;
                    self.store_at(found, *a, s.pos, d, How::Init);
                }
            }
            S::With(o, body, name, scope, names) => {
                self.reset_completion();
                let t = self.tmp();
                self.ex(o, t)?;
                self.op(Op::NeedObject { s: t });
                self.enter(*scope, &[], false);
                self.store(*name, u32::MAX, t, How::Init);
                let s = self.scopes.last_mut().expect("a scope");
                s.with = Some((*name, names.clone()));
                if let Some(c) = s.chain.take() {
                    s.chain = Some(Rc::new(Chain {
                        parent: c.parent.clone(),
                        vars: c.vars.clone(),
                        with: Some((*name, names.clone())),
                        function: false,
                        params: false,
                    }));
                }
                self.stmt(body)?;
                self.leave();
            }
        }
        self.next = mark;
        Ok(())
    }

    fn declaration(&mut self, kind: DeclKind, d: &[(Pat, Option<Expr>)]) -> PResult<()> {
        let how = if kind == DeclKind::Var {
            How::Assign
        } else {
            How::Init
        };
        for (p, e) in d {
            let mark = self.next;
            match (p, e) {
                (Pat::Ident(a, pos), Some(e)) => {
                    // The name may be used in its own value, too early.
                    let at = if how == How::Init { u32::MAX } else { *pos };
                    let r = self.register_of(*a, at);
                    match r {
                        Some(r) if writes_late(e) => self.named(e, Some(*a), r)?,
                        _ if how == How::Assign => {
                            let t = self.name_target(*a, at);
                            let v = self.tmp();
                            self.named(e, Some(*a), v)?;
                            self.write(&t, v, at);
                        }
                        _ => {
                            let v = self.tmp();
                            self.named(e, Some(*a), v)?;
                            self.store(*a, at, v, how);
                        }
                    }
                }
                (Pat::Ident(a, _), None) => {
                    if kind == DeclKind::Let {
                        let v = self.tmp();
                        self.op(Op::Undef { d: v });
                        self.store(*a, u32::MAX, v, how);
                    }
                }
                (p, Some(e)) => {
                    let v = self.kept(e)?;
                    self.bind(p, v, how)?;
                }
                (_, None) => {}
            }
            self.next = mark;
        }
        Ok(())
    }

    fn jump_out(&mut self, label: Option<Atom>, is_continue: bool) {
        let found = self
            .ctxs
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, c)| match c {
                Ctx::Target {
                    labels,
                    plain,
                    brk,
                    cont,
                    envs,
                } => {
                    let fits = match label {
                        Some(l) => labels.contains(&l),
                        None if is_continue => cont.is_some(),
                        None => *plain,
                    };
                    let to = if is_continue { (*cont)? } else { *brk };
                    fits.then_some(Exit::Jump {
                        to,
                        keep: i,
                        envs: *envs,
                    })
                }
                _ => None,
            });
        if let Some(e) = found {
            self.exit(e, 0);
        }
    }

    fn try_catch(&mut self, block: &(Scope, Vec<Stmt>), catch: Option<&Catch>) -> PResult<()> {
        let Some(c) = catch else {
            return self.block(&block.0, &block.1);
        };
        let mark = self.next;
        let (error, env) = (self.tmp(), self.tmp());
        self.op(Op::SaveEnv { d: env });
        let r = self.region(error, env);
        self.ctxs.push(Ctx::Catch(r));
        self.block(&block.0, &block.1)?;
        let Some(Ctx::Catch(r)) = self.ctxs.pop() else {
            unreachable!()
        };
        let handler = self.end_region(r);
        let end = self.label();
        self.jump(end);
        self.set(handler);
        self.op(Op::RestoreEnv { s: env });
        self.reset_completion();
        let names = self.has_names(c.scope.id);
        if names {
            self.enter(c.scope.id, &[], false);
        }
        if let Some(p) = &c.param {
            self.bind(p, error, How::Init)?;
        }
        self.block(&c.body_scope, &c.body)?;
        if names {
            self.leave();
        }
        self.set(end);
        self.next = mark;
        Ok(())
    }

    fn switch(
        &mut self,
        v: &Expr,
        scope: &Scope,
        cases: &[(Option<Expr>, Vec<Stmt>)],
        labels: Vec<Atom>,
    ) -> PResult<()> {
        let what = self.tmp();
        self.ex(v, what)?;
        let brk = self.label();
        self.ctxs.push(Ctx::Target {
            labels,
            plain: true,
            brk,
            cont: None,
            envs: self.envs(),
        });
        let names = self.has_names(scope.id);
        if names {
            self.enter(scope.id, &[], false);
            cases.iter().for_each(|c| self.hoist(&c.1));
        }
        let places: Vec<L> = cases.iter().map(|_| self.label()).collect();
        for ((test, _), l) in cases.iter().zip(&places) {
            let Some(e) = test else { continue };
            let mark = self.next;
            match small(e) {
                Some(v) => self.op(Op::JSEqI { a: what, v, t: *l }),
                None => {
                    let b = self.any(e)?;
                    self.op(Op::JSEq { a: what, b, t: *l });
                }
            }
            self.next = mark;
        }
        let none = self.label();
        let default = cases.iter().position(|c| c.0.is_none());
        self.jump(default.map_or(none, |i| places[i]));
        for ((_, body), l) in cases.iter().zip(&places) {
            self.set(*l);
            body.iter().try_for_each(|s| self.stmt(s))?;
        }
        self.set(none);
        if names {
            self.leave();
        }
        self.ctxs.pop();
        self.set(brk);
        Ok(())
    }

    fn loop_ctx(&mut self, labels: Vec<Atom>) -> (L, L) {
        let (brk, cont) = (self.label(), self.label());
        self.ctxs.push(Ctx::Target {
            labels,
            plain: true,
            brk,
            cont: Some(cont),
            envs: self.envs(),
        });
        (brk, cont)
    }

    fn a_loop(&mut self, s: &Stmt, labels: Vec<Atom>) -> PResult<()> {
        match &s.s {
            S::While(test, body) => {
                let (brk, cont) = self.loop_ctx(labels);
                let top = self.label();
                self.jump_if(test, false, brk)?;
                self.set(top);
                self.stmt(body)?;
                self.set(cont);
                self.jump_if(test, true, top)?;
                self.ctxs.pop();
                self.set(brk);
            }
            S::DoWhile(body, test) => {
                let (brk, cont) = self.loop_ctx(labels);
                let top = self.label();
                self.set(top);
                self.stmt(body)?;
                self.set(cont);
                self.jump_if(test, true, top)?;
                self.ctxs.pop();
                self.set(brk);
            }
            S::For {
                scope,
                init,
                test,
                update,
                body,
            } => {
                let names = self.has_names(scope.id);
                if names {
                    self.enter(scope.id, &[], false);
                }
                let own_env = names && self.scopes.last().is_some_and(|s| s.chain.is_some());
                let mut using = None;
                match init {
                    ForInit::None => {}
                    ForInit::Decl(k @ (DeclKind::Using | DeclKind::AwaitUsing), d) => {
                        using = Some((*k == DeclKind::AwaitUsing, d));
                    }
                    ForInit::Decl(k, d) => self.declaration(*k, d)?,
                    ForInit::Expr(e) => self.effect(e)?,
                }
                let run = |c: &mut Self| -> PResult<()> {
                    if own_env {
                        c.op(Op::CloneEnv);
                    }
                    let (brk, cont) = c.loop_ctx(labels);
                    let top = c.label();
                    if let Some(t) = test {
                        c.jump_if(t, false, brk)?;
                    }
                    c.set(top);
                    c.stmt(body)?;
                    c.set(cont);
                    if own_env {
                        c.op(Op::CloneEnv);
                    }
                    if let Some(u) = update {
                        let mark = c.next;
                        c.effect(u)?;
                        c.next = mark;
                    }
                    match test {
                        Some(t) => c.jump_if(t, true, top)?,
                        None => c.jump(top),
                    }
                    c.ctxs.pop();
                    c.set(brk);
                    Ok(())
                };
                match using {
                    None => run(self)?,
                    Some((wait, d)) => self.disposing(wait, |c, list| {
                        for (p, e) in d {
                            let v = c.tmp();
                            c.named(e.as_ref().expect("a value"), single_name(p), v)?;
                            c.op(Op::Using { list, s: v, wait });
                            c.bind(p, v, How::Init)?;
                            c.next = v;
                        }
                        run(c)
                    })?,
                }
                if names {
                    self.leave();
                }
            }
            S::ForIn {
                scope,
                target,
                init,
                object,
                body,
            } => {
                if let (Some(e), ForTarget::Decl(_, p)) = (init, target) {
                    let v = self.tmp();
                    self.named(e, single_name(p), v)?;
                    self.bind(p, v, How::Assign)?;
                }
                let it = self.tmp();
                self.head(scope, object, it)?;
                self.place(object.pos);
                self.op(Op::ForIn { d: it, s: it });
                let (brk, cont) = self.loop_ctx(labels);
                let v = self.tmp();
                self.set(cont);
                self.op(Op::ForInNext { it, d: v, t: brk });
                self.round(scope, target, v, body)?;
                self.jump(cont);
                self.ctxs.pop();
                self.set(brk);
            }
            S::ForOf {
                scope,
                target,
                object,
                body,
                is_await,
            } => {
                // It takes three registers.
                let [it, ..] = [self.tmp(), self.tmp(), self.tmp()];
                self.head(scope, object, it)?;
                self.place(object.pos);
                self.op(if *is_await {
                    Op::AsyncIter { d: it, s: it }
                } else {
                    Op::Iter { d: it, s: it }
                });
                let (brk, cont) = self.loop_ctx(labels);
                let end = self.label();
                let v = self.tmp();
                self.with_iterator(it, *is_await, |c| {
                    // `continue` stays in the loop, so the iterator is kept.
                    let n = c.ctxs.len();
                    if let Ctx::Iter { .. } = c.ctxs[n - 1] {
                        c.ctxs.swap(n - 1, n - 2);
                    }
                    c.set(cont);
                    c.place(object.pos);
                    if *is_await {
                        c.op(Op::AsyncStep { it, d: v });
                        c.op(Op::Await { d: v, s: v });
                        c.op(Op::AsyncStepDone { it, d: v, t: end });
                    } else {
                        c.op(Op::Step { it, d: v, t: end });
                    }
                    c.round(scope, target, v, body)?;
                    c.jump(cont);
                    c.set(end);
                    let n = c.ctxs.len();
                    c.ctxs.swap(n - 1, n - 2);
                    Ok(())
                })?;
                let over = self.label();
                self.jump(over);
                self.ctxs.pop();
                // `break` closes the iterator on its way out.
                self.set(brk);
                self.close_iter(it, *is_await, false);
                self.set(over);
            }
            _ => {}
        }
        Ok(())
    }

    /// What a loop goes over, worked out where the loop's own names exist
    /// but have no values.
    fn head(&mut self, scope: &Scope, object: &Expr, d: R) -> PResult<()> {
        let unit = self.unit.clone();
        let vars = &unit.info.scopes[scope.id as usize].vars;
        let early = vars.iter().any(|v| v.early || v.captured);
        if early {
            self.enter(scope.id, &[], false);
        }
        self.ex(object, d)?;
        if early {
            self.leave();
        }
        Ok(())
    }

    /// One round of `for (target of …)`.
    fn round(&mut self, scope: &Scope, target: &ForTarget, v: R, body: &Stmt) -> PResult<()> {
        let mark = self.next;
        let names = self.has_names(scope.id);
        if names {
            self.enter(scope.id, &[], false);
        }
        match target {
            ForTarget::Decl(k @ (DeclKind::Using | DeclKind::AwaitUsing), p) => {
                let wait = *k == DeclKind::AwaitUsing;
                self.disposing(wait, |c, list| {
                    c.op(Op::Using { list, s: v, wait });
                    c.bind(p, v, How::Init)?;
                    c.stmt(body)
                })?;
            }
            _ => {
                match target {
                    ForTarget::Decl(DeclKind::Var, p) | ForTarget::Pat(p) => {
                        self.bind(p, v, How::Assign)?
                    }
                    ForTarget::Decl(_, p) => self.bind(p, v, How::Init)?,
                }
                self.stmt(body)?;
            }
        }
        if names {
            self.leave();
        }
        self.next = mark;
        Ok(())
    }

    /// Whether the text is that of a direct `eval` inside a function, and
    /// what the parser needs to know for another one in here.
    pub fn eval_scope(&mut self) -> u32 {
        let mut privates = Vec::new();
        for s in &self.scopes {
            privates.extend(s.vars.keys().copied());
        }
        let mut c = self.outer.clone();
        while let Some(s) = c {
            privates.extend(s.vars.keys().copied());
            c = s.parent.clone();
        }
        privates.retain(|a| self.atoms.str(*a).get(0) == Some(b'#' as u16));
        let options = crate::parser::Options {
            strict: self.code.strict,
            allow_new_target: self.allow.new_target,
            allow_super_prop: self.allow.super_prop,
            allow_super_call: self.allow.super_call,
            no_arguments: self.allow.no_arguments,
            privates,
            ..Default::default()
        };
        let scope = EvalScope {
            chain: self.chain(),
            strict: self.code.strict,
            options,
        };
        self.constant(Constant::Scope(Rc::new(scope)))
    }
}

/// The name a pattern gives to a function without one.
pub(crate) fn single_name(p: &Pat) -> Option<Atom> {
    match p {
        Pat::Ident(a, _) => Some(*a),
        _ => None,
    }
}

/// A function or class that takes its name from where it is put.
pub(crate) fn is_anonymous(e: &Expr) -> bool {
    match &e.e {
        E::Paren(i) => is_anonymous(i),
        E::Function(f) => f.name.is_none(),
        E::Class(c) => c.name.is_none(),
        _ => false,
    }
}

/// A small whole number.
pub(crate) fn small(e: &Expr) -> Option<i16> {
    let v = match &e.e {
        E::Num(v) => *v,
        E::Unary(UnOp::Neg, i) => match i.e {
            E::Num(v) if v != 0.0 => -v,
            _ => return None,
        },
        E::Paren(i) => return small(i),
        _ => return None,
    };
    (v as i16 as f64 == v && !(v == 0.0 && v.is_sign_negative())).then_some(v as i16)
}

/// Whether the code for `e` touches its target only at the very end, so that
/// a variable `e` itself uses can be the target.
pub(crate) fn writes_late(e: &Expr) -> bool {
    match &e.e {
        E::Num(_)
        | E::Str(_)
        | E::Bool(_)
        | E::Null
        | E::Big(_)
        | E::Regex(..)
        | E::Binary(..)
        | E::Member(..)
        | E::Index(..)
        | E::Call(..)
        | E::New(..)
        | E::Unary(..)
        | E::Function(_)
        | E::Template(..) => true,
        E::Paren(i) => writes_late(i),
        E::Cond(_, a, b) => writes_late(a) && writes_late(b),
        _ => false,
    }
}
