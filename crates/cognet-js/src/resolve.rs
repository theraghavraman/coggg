//! Finds out where every name in a program belongs before code is made: which
//! variables inner functions use (those live in memory of their own, the
//! rest in registers), and what of `this`, `arguments` and `super` each
//! function needs.

use crate::ast::*;
use crate::lexer::SyntaxError;
use crate::names as n;
use crate::parser::{pat_names, PResult};
use crate::string::{Atom, QuickMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarKind {
    Var,
    Param,
    Let,
    Const,
    Class,
    Function,
    Import,
    /// A function expression's own name.
    FnName,
    /// `this` before `super()` has run.
    This,
    /// Made by the compiler, always set before it is used.
    Hidden,
}

impl VarKind {
    /// Using it too early is an error.
    pub fn unset_first(self) -> bool {
        matches!(self, Self::Let | Self::Const | Self::Class | Self::This)
    }
}

#[derive(Debug, Clone)]
pub struct Var {
    pub name: Atom,
    pub kind: VarKind,
    /// An inner function uses it.
    pub captured: bool,
    /// From here on in its own function it has a value.
    pub ready: u32,
    /// Something in its own function may use it before that.
    pub early: bool,
    pub used: bool,
}

#[derive(Debug, Default)]
pub struct ScopeInfo {
    pub vars: Vec<Var>,
    index: QuickMap<Atom, u32>,
}

impl ScopeInfo {
    pub fn find(&self, a: Atom) -> Option<usize> {
        if self.vars.len() > 8 {
            return self.index.get(&a).map(|i| *i as usize);
        }
        self.vars.iter().position(|v| v.name == a)
    }

    fn add(&mut self, name: Atom, kind: VarKind, ready: u32) -> usize {
        if let Some(i) = self.find(name) {
            return i;
        }
        self.vars.push(Var {
            name,
            kind,
            captured: false,
            ready,
            early: false,
            used: false,
        });
        let i = self.vars.len() - 1;
        if self.vars.len() == 9 {
            for (i, v) in self.vars.iter().enumerate() {
                self.index.insert(v.name, i as u32);
            }
        } else if self.vars.len() > 9 {
            self.index.insert(name, i as u32);
        }
        i
    }
}

/// What a function uses, itself or through its arrow functions.
#[derive(Debug, Default, Clone)]
pub struct FnInfo {
    pub this: bool,
    pub args: bool,
    pub new_target: bool,
    pub itself: bool,
    /// `super.x`: it must know the object it was defined on.
    pub home: bool,
    /// It calls `eval` directly, which can see and add variables.
    pub eval: bool,
    /// `arguments` changes with the parameters (old code).
    pub mapped: bool,
}

#[derive(Debug, Default)]
pub struct Info {
    pub scopes: Vec<ScopeInfo>,
    pub funcs: Vec<FnInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Its variables are the global object's.
    Script,
    Module,
    /// Direct or indirect `eval`; the flag says its variables are its own.
    Eval {
        own_vars: bool,
        direct: bool,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum LevelKind {
    Plain,
    With(Atom),
    /// An arrow function: `this` and the like are from further out.
    Arrow,
    /// A function's body, if its parameters have a scope of their own.
    Body,
    /// A function that has its own `this` and `arguments`.
    Function {
        args: bool,
    },
    /// The whole program.
    Program {
        outer_this: bool,
    },
}

struct Level {
    scope: u32,
    /// Which function it belongs to.
    func: u32,
    kind: LevelKind,
}

struct Resolver<'a> {
    info: Info,
    levels: Vec<Level>,
    func: u32,
    strict: bool,
    hoisted: &'a crate::parser::Hoisted,
}

pub fn resolve(p: &Program, hoisted: &crate::parser::Hoisted, mode: Mode) -> PResult<Info> {
    let mut r = Resolver {
        info: Info::default(),
        levels: Vec::new(),
        func: p.func.id,
        strict: p.func.strict,
        hoisted,
    };
    r.info
        .scopes
        .resize_with(p.scopes as usize, Default::default);
    r.info.funcs.resize_with(p.funcs as usize, Default::default);
    let f = &p.func;
    let direct = matches!(mode, Mode::Eval { direct: true, .. });
    r.levels.push(Level {
        scope: f.scope,
        func: f.id,
        kind: LevelKind::Program { outer_this: direct },
    });
    match mode {
        Mode::Script => {}
        Mode::Module => {
            f.vars
                .iter()
                .for_each(|a| r.declare(f.scope, *a, VarKind::Var, 0));
            r.lexical(&f.body_scope);
            // Other modules may use any of them.
            r.info.scopes[f.scope as usize]
                .vars
                .iter_mut()
                .for_each(|v| v.captured = true);
        }
        Mode::Eval { own_vars, .. } => {
            if own_vars {
                f.vars
                    .iter()
                    .for_each(|a| r.declare(f.scope, *a, VarKind::Var, 0));
                f.hoisted
                    .iter()
                    .for_each(|a| r.declare(f.scope, *a, VarKind::Var, 0));
            }
            r.lexical(&f.body_scope);
        }
    }
    r.stmts(&f.body)?;
    // What a module exports is used, whatever it is.
    for e in p.module.iter().flat_map(|m| &m.exports) {
        if let Export::Local { local, .. } = e {
            let s = &mut r.info.scopes[f.body_scope.id as usize];
            if let Some(i) = s.find(*local) {
                s.vars[i].used = true;
            }
        }
    }
    Ok(r.info)
}

fn pat_pos(p: &Pat) -> u32 {
    match p {
        Pat::Ident(_, pos) | Pat::Array(_, _, pos) | Pat::Object(_, _, pos) => *pos,
        Pat::Target(e) => e.pos,
    }
}

impl Resolver<'_> {
    fn declare(&mut self, scope: u32, a: Atom, kind: VarKind, ready: u32) {
        self.info.scopes[scope as usize].add(a, kind, ready);
    }

    fn lexical(&mut self, s: &Scope) {
        for l in &s.lex {
            let kind = match l.kind {
                LexKind::Let => VarKind::Let,
                LexKind::Const => VarKind::Const,
                LexKind::Class => VarKind::Class,
                LexKind::Function => VarKind::Function,
                LexKind::Import => VarKind::Import,
                LexKind::CatchParam => VarKind::Hidden,
            };
            self.declare(s.id, l.name, kind, l.ready);
        }
    }

    fn deep(&self, pos: u32) -> PResult<()> {
        if crate::stack::low() {
            return Err(SyntaxError {
                message: "The code is nested too deeply".into(),
                pos,
            });
        }
        Ok(())
    }

    fn push(&mut self, scope: u32, kind: LevelKind) {
        self.levels.push(Level {
            scope,
            func: self.func,
            kind,
        });
    }

    fn touch(&mut self, scope: u32, func: u32, i: usize, pos: u32) {
        let own = func == self.func;
        let v = &mut self.info.scopes[scope as usize].vars[i];
        v.used = true;
        if !own {
            v.captured = true;
        } else if v.kind.unset_first() && pos < v.ready {
            v.early = true;
        }
    }

    fn name(&mut self, a: Atom, pos: u32) {
        for l in (0..self.levels.len()).rev() {
            let Level { scope, func, kind } = self.levels[l];
            if let Some(i) = self.info.scopes[scope as usize].find(a) {
                return self.touch(scope, func, i, pos);
            }
            match kind {
                LevelKind::With(w) => {
                    let i = self.info.scopes[scope as usize].add(w, VarKind::Hidden, 0);
                    self.touch(scope, func, i, pos);
                }
                LevelKind::Function { args: true } if a == n::ARGUMENTS => {
                    self.info.funcs[func as usize].args = true;
                    let i = self.info.scopes[scope as usize].add(a, VarKind::Var, 0);
                    return self.touch(scope, func, i, pos);
                }
                LevelKind::Function { .. } | LevelKind::Arrow | LevelKind::Body => {
                    // What `eval` declared comes before anything further out.
                    let s = &self.info.scopes[scope as usize];
                    if let Some(i) = s.find(n::EVAL_VARS) {
                        self.touch(scope, func, i, pos);
                    }
                }
                _ => {}
            }
        }
    }

    /// `this` and the like: a hidden variable if an arrow function uses it.
    fn special(&mut self, a: Atom) {
        let found = self.levels.iter().rev().find(|l| {
            use LevelKind::*;
            !matches!(l.kind, Plain | With(_) | Arrow | Body)
        });
        let Some(l) = found else { return };
        if l.kind == (LevelKind::Program { outer_this: true }) {
            return;
        }
        let (scope, func) = (l.scope, l.func);
        let i = &mut self.info.funcs[func as usize];
        match a {
            n::THIS_VAR => i.this = true,
            n::NEW_TARGET_VAR => i.new_target = true,
            _ => i.itself = true,
        }
        if func != self.func {
            let i = self.info.scopes[scope as usize].add(a, VarKind::Hidden, 0);
            self.info.scopes[scope as usize].vars[i].captured = true;
        }
    }

    fn super_property(&mut self) {
        self.special(n::THIS_VAR);
        self.special(n::FN_VAR);
        let level = self.levels.iter().rev().find_map(|l| match l.kind {
            LevelKind::Function { .. } => Some(l.func),
            _ => None,
        });
        if let Some(f) = level {
            self.info.funcs[f as usize].home = true;
        }
    }

    /// `eval(…)`: it can reach every name around.
    fn direct_eval(&mut self) {
        for a in [n::THIS_VAR, n::NEW_TARGET_VAR, n::FN_VAR] {
            self.special(a);
        }
        self.name(n::ARGUMENTS, u32::MAX);
        let mut vars_go_here = !self.strict;
        for l in (0..self.levels.len()).rev() {
            let Level { scope, func, kind } = self.levels[l];
            match kind {
                LevelKind::Function { .. } => {
                    let i = &mut self.info.funcs[func as usize];
                    (i.eval, i.home) = (true, true);
                    for a in [n::THIS_VAR, n::NEW_TARGET_VAR, n::FN_VAR] {
                        self.declare(scope, a, VarKind::Hidden, 0);
                    }
                    if std::mem::take(&mut vars_go_here) {
                        self.declare(scope, n::EVAL_VARS, VarKind::Hidden, 0);
                    }
                }
                LevelKind::Arrow | LevelKind::Body => {
                    if std::mem::take(&mut vars_go_here) {
                        self.declare(scope, n::EVAL_VARS, VarKind::Hidden, 0);
                    }
                }
                LevelKind::With(w) => self.declare(scope, w, VarKind::Hidden, 0),
                LevelKind::Program { outer_this: false } => {
                    self.declare(scope, n::THIS_VAR, VarKind::Hidden, 0);
                }
                _ => {}
            }
            let vars = &mut self.info.scopes[scope as usize].vars;
            vars.iter_mut()
                .for_each(|v| (v.captured, v.used) = (true, true));
        }
        self.info.funcs[self.func as usize].eval = true;
    }

    /// `named`: an expression, whose own name only it can see.
    fn func(&mut self, f: &Func, named: bool) -> PResult<()> {
        self.deep(f.start)?;
        let outer = (self.func, self.strict);
        let depth = self.levels.len();
        self.func = f.id;
        self.strict = f.strict;
        if let (Some(a), true) = (f.name, named) {
            self.declare(f.name_scope, a, VarKind::FnName, 0);
            self.push(f.name_scope, LevelKind::Plain);
        }
        let split = f.scope != f.body_scope.id;
        let all = f.params.iter().map(|p| &p.pat).chain(&f.rest);
        let next = all.clone().skip(1).map(pat_pos).chain([f.params_end]);
        for (p, end) in all.zip(next) {
            let mut names = Vec::new();
            pat_names(p, &mut names);
            for (a, _) in names {
                // One parameter's default may ask for another too early.
                let kind = if split { VarKind::Let } else { VarKind::Param };
                self.declare(f.scope, a, kind, end);
            }
        }
        if f.kind == FnKind::DerivedCtor {
            self.declare(f.scope, n::THIS_VAR, VarKind::This, u32::MAX);
            let i = &mut self.info.funcs[f.id as usize];
            (i.this, i.new_target, i.itself) = (true, true, true);
        }
        let kind = match f.kind {
            FnKind::Arrow => LevelKind::Arrow,
            FnKind::Fields => LevelKind::Function { args: false },
            _ => LevelKind::Function { args: true },
        };
        self.push(f.scope, kind);
        if !split {
            self.body_names(f);
        }
        for p in &f.params {
            self.pat(&p.pat)?;
            self.opt(&p.init)?;
        }
        if let Some(r) = &f.rest {
            self.pat(r)?;
        }
        if split {
            self.body_names(f);
            // `var arguments` begins with the function's arguments.
            if f.vars.contains(&n::ARGUMENTS) || f.hoisted.contains(&n::ARGUMENTS) {
                self.name(n::ARGUMENTS, 0);
            }
            self.push(f.body_scope.id, LevelKind::Body);
        } else if f.kind != FnKind::Arrow
            && (f.vars.contains(&n::ARGUMENTS) || f.hoisted.contains(&n::ARGUMENTS))
        {
            self.info.funcs[f.id as usize].args = f.kind != FnKind::Fields;
        }
        self.stmts(&f.body)?;
        for x in &f.fields {
            self.field(x)?;
        }
        let i = &mut self.info.funcs[f.id as usize];
        if i.args && !f.strict && f.simple && !f.params.is_empty() {
            i.mapped = true;
            // The arguments object reaches the parameters through memory.
            let s = &mut self.info.scopes[f.scope as usize];
            s.vars
                .iter_mut()
                .filter(|v| v.kind == VarKind::Param)
                .for_each(|v| v.captured = true);
        }
        self.levels.truncate(depth);
        (self.func, self.strict) = outer;
        Ok(())
    }

    fn body_names(&mut self, f: &Func) {
        for a in f.vars.iter().chain(&f.hoisted) {
            self.declare(f.body_scope.id, *a, VarKind::Var, 0);
        }
        self.lexical(&f.body_scope);
    }

    fn field(&mut self, x: &Field) -> PResult<()> {
        self.special(n::THIS_VAR);
        match &x.key {
            FieldKey::Computed(a) | FieldKey::Private(a) => self.name(*a, x.pos),
            FieldKey::Method(_, a, v) => {
                self.name(*a, x.pos);
                self.name(*v, x.pos);
            }
            FieldKey::Block(f) => self.func(f, false)?,
            FieldKey::Name(_) | FieldKey::Index(_) => {}
        }
        self.opt(&x.value)
    }

    fn class(&mut self, c: &Class) -> PResult<()> {
        self.deep(c.start)?;
        let strict = std::mem::replace(&mut self.strict, true);
        if let Some(a) = c.name {
            self.declare(c.scope, a, VarKind::Const, c.end);
        }
        for a in c.privates.iter().chain(&c.hidden) {
            self.declare(c.scope, *a, VarKind::Hidden, 0);
        }
        self.push(c.scope, LevelKind::Plain);
        if let Some(p) = &c.parent {
            self.expr(p)?;
        }
        if let Some(f) = &c.ctor {
            self.func(f, false)?;
        }
        for m in &c.members {
            match m {
                Member::Method { key, func, .. } => {
                    self.key(key)?;
                    self.func(func, false)?;
                }
                Member::ComputedKey(_, e) => self.expr(e)?,
            }
        }
        for f in c.fields.iter().chain(&c.statics) {
            self.func(f, false)?;
        }
        self.levels.pop();
        self.strict = strict;
        Ok(())
    }

    fn key(&mut self, k: &PropName) -> PResult<()> {
        match k {
            PropName::Computed(e) => self.expr(e),
            PropName::Private(a) => {
                self.name(*a, 0);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn opt(&mut self, e: &Option<Expr>) -> PResult<()> {
        e.as_ref().map_or(Ok(()), |e| self.expr(e))
    }

    fn stmts(&mut self, all: &[Stmt]) -> PResult<()> {
        all.iter().try_for_each(|s| self.stmt(s))
    }

    fn block(&mut self, scope: &Scope, body: &[Stmt]) -> PResult<()> {
        self.lexical(scope);
        self.push(scope.id, LevelKind::Plain);
        self.stmts(body)?;
        self.levels.pop();
        Ok(())
    }

    fn decls(&mut self, d: &[(Pat, Option<Expr>)]) -> PResult<()> {
        for (p, e) in d {
            self.pat(p)?;
            self.opt(e)?;
        }
        Ok(())
    }

    fn stmt(&mut self, s: &Stmt) -> PResult<()> {
        self.deep(s.pos)?;
        match &s.s {
            S::Expr(e) | S::Throw(e) | S::ExportDefault(e) => self.expr(e)?,
            S::Decl(_, d) => self.decls(d)?,
            S::Function(f, _) => {
                if self.hoisted.contains(&f.id) {
                    // Also a variable of the function around: that one is
                    // set when the block's is made.
                    let a = f.name.expect("a name");
                    self.outer_var(a);
                }
                self.func(f, false)?;
            }
            S::Class(c) => {
                self.class(c)?;
                if let Some(a) = c.name {
                    self.name(a, u32::MAX);
                }
            }
            S::Return(e) => self.opt(e)?,
            S::If(e, a, b) => {
                self.expr(e)?;
                self.stmt(a)?;
                if let Some(b) = b {
                    self.stmt(b)?;
                }
            }
            S::For {
                scope,
                init,
                test,
                update,
                body,
            } => {
                self.lexical(scope);
                self.push(scope.id, LevelKind::Plain);
                match init {
                    ForInit::None => {}
                    ForInit::Decl(_, d) => self.decls(d)?,
                    ForInit::Expr(e) => self.expr(e)?,
                }
                self.opt(test)?;
                self.opt(update)?;
                self.stmt(body)?;
                self.levels.pop();
            }
            S::ForIn {
                scope,
                target,
                init,
                object,
                body,
            } => {
                self.opt(init)?;
                self.for_each(scope, target, object, body)?;
            }
            S::ForOf {
                scope,
                target,
                object,
                body,
                ..
            } => self.for_each(scope, target, object, body)?,
            S::While(e, b) => {
                self.expr(e)?;
                self.stmt(b)?;
            }
            S::DoWhile(b, e) => {
                self.stmt(b)?;
                self.expr(e)?;
            }
            S::Break(_) | S::Continue(_) | S::Empty => {}
            S::Try {
                block,
                catch,
                finally,
            } => {
                self.block(&block.0, &block.1)?;
                if let Some(c) = catch {
                    self.lexical(&c.scope);
                    self.push(c.scope.id, LevelKind::Plain);
                    if let Some(p) = &c.param {
                        self.pat(p)?;
                    }
                    self.block(&c.body_scope, &c.body)?;
                    self.levels.pop();
                }
                if let Some(f) = finally {
                    self.block(&f.0, &f.1)?;
                }
            }
            S::Switch(v, scope, cases) => {
                self.expr(v)?;
                self.lexical(scope);
                self.push(scope.id, LevelKind::Plain);
                for (test, body) in cases {
                    self.opt(test)?;
                    self.stmts(body)?;
                }
                self.levels.pop();
            }
            S::Label(_, b) => self.stmt(b)?,
            S::Block(scope, body) => self.block(scope, body)?,
            S::Alias(_, e, _) => self.expr(e)?,
            S::With(o, body, name, scope, _) => {
                self.expr(o)?;
                self.declare(*scope, *name, VarKind::Hidden, 0);
                self.push(*scope, LevelKind::With(*name));
                self.stmt(body)?;
                self.levels.pop();
            }
        }
        Ok(())
    }

    /// The variable of the whole function that has the same name as a
    /// function in a block.
    fn outer_var(&mut self, a: Atom) {
        for l in (0..self.levels.len()).rev() {
            let Level { scope, func, .. } = self.levels[l];
            if func != self.func {
                return;
            }
            let s = &self.info.scopes[scope as usize];
            if let Some(i) = s.find(a) {
                if matches!(s.vars[i].kind, VarKind::Var | VarKind::Param) {
                    return self.touch(scope, func, i, 0);
                }
            }
        }
    }

    fn for_each(
        &mut self,
        scope: &Scope,
        target: &ForTarget,
        object: &Expr,
        body: &Stmt,
    ) -> PResult<()> {
        self.lexical(scope);
        self.push(scope.id, LevelKind::Plain);
        self.expr(object)?;
        match target {
            ForTarget::Decl(_, p) | ForTarget::Pat(p) => self.pat(p)?,
        }
        self.stmt(body)?;
        self.levels.pop();
        Ok(())
    }

    fn pat(&mut self, p: &Pat) -> PResult<()> {
        self.deep(0)?;
        match p {
            // Declared names are ready once declared, others follow the
            // usual rule; the compiler tells which.
            Pat::Ident(a, pos) => self.name(*a, *pos),
            Pat::Target(e) => self.expr(e)?,
            Pat::Array(items, rest, _) => {
                for e in items.iter().flatten() {
                    self.pat(&e.pat)?;
                    self.opt(&e.init)?;
                }
                if let Some(r) = rest {
                    self.pat(r)?;
                }
            }
            Pat::Object(props, rest, _) => {
                for (k, e) in props {
                    self.key(k)?;
                    self.pat(&e.pat)?;
                    self.opt(&e.init)?;
                }
                if let Some(r) = rest {
                    self.pat(r)?;
                }
            }
        }
        Ok(())
    }

    fn items(&mut self, all: &[Item]) -> PResult<()> {
        all.iter().try_for_each(|i| match i {
            Item::Hole => Ok(()),
            Item::One(e) | Item::Spread(e) => self.expr(e),
        })
    }

    fn expr(&mut self, e: &Expr) -> PResult<()> {
        self.deep(e.pos)?;
        match &e.e {
            E::Ident(a) => self.name(*a, e.pos),
            E::This => self.special(n::THIS_VAR),
            E::NewTarget => self.special(n::NEW_TARGET_VAR),
            E::ImportMeta
            | E::Num(_)
            | E::Str(_)
            | E::Big(_)
            | E::Bool(_)
            | E::Null
            | E::Regex(..) => {}
            E::Template(_, x) | E::Seq(x) => x.iter().try_for_each(|e| self.expr(e))?,
            E::Tagged(t, _, x) => {
                self.expr(t)?;
                x.iter().try_for_each(|e| self.expr(e))?;
            }
            E::Array(items) => self.items(items)?,
            E::Object(props) => {
                for p in props {
                    match p {
                        Prop::KeyValue(k, v) => {
                            self.key(k)?;
                            self.expr(v)?;
                        }
                        Prop::Shorthand(a, pos) => self.name(*a, *pos),
                        Prop::CoverInit(..) => {}
                        Prop::Method(k, f) | Prop::Getter(k, f) | Prop::Setter(k, f) => {
                            self.key(k)?;
                            self.func(f, false)?;
                        }
                        Prop::Proto(e) | Prop::Spread(e) => self.expr(e)?,
                    }
                }
            }
            E::Function(f) => self.func(f, true)?,
            E::Class(c) => self.class(c)?,
            E::Unary(_, a) | E::Chain(a) | E::Paren(a) | E::YieldStar(a) | E::Await(a) => {
                self.expr(a)?
            }
            E::Update { target, .. } => self.expr(target)?,
            E::Binary(_, a, b) | E::Logical(_, a, b) => {
                // Long sums lean to the left: go down without recursion.
                let mut rights = vec![b];
                let mut left = a;
                while let E::Binary(_, a, b) | E::Logical(_, a, b) = &left.e {
                    rights.push(b);
                    left = a;
                }
                self.expr(left)?;
                for r in rights.into_iter().rev() {
                    self.expr(r)?;
                }
            }
            E::Assign(_, p, v) => {
                self.pat(p)?;
                self.expr(v)?;
            }
            E::Cond(a, b, c) => {
                self.expr(a)?;
                self.expr(b)?;
                self.expr(c)?;
            }
            E::Member(a, ..) => self.expr(a)?,
            E::Index(a, b, _) => {
                self.expr(a)?;
                self.expr(b)?;
            }
            E::Private(a, name, _) | E::PrivateIn(name, a) => {
                self.name(*name, e.pos);
                self.expr(a)?;
            }
            E::SuperMember(_) => self.super_property(),
            E::SuperIndex(i) => {
                self.super_property();
                self.expr(i)?;
            }
            E::Call(f, args, optional) => {
                if matches!(f.e, E::Ident(n::EVAL)) && !optional {
                    self.direct_eval();
                }
                self.expr(f)?;
                self.items(args)?;
            }
            E::New(f, args) => {
                self.expr(f)?;
                self.items(args)?;
            }
            E::SuperCall(args) => {
                self.super_property();
                self.special(n::NEW_TARGET_VAR);
                self.items(args)?;
            }
            E::Import(a, b) => {
                self.expr(a)?;
                if let Some(b) = b {
                    self.expr(b)?;
                }
            }
            E::Yield(a) => {
                if let Some(a) = a {
                    self.expr(a)?;
                }
            }
        }
        Ok(())
    }
}
