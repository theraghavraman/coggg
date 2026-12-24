//! Reads a program into its syntax tree and reports everything the language
//! calls an early error. Statements, functions, patterns and modules are here;
//! expressions and classes in `parse_expr.rs`, TypeScript in `parse_ts.rs`.

use crate::ast::*;
use crate::lexer::{is_reserved, LexResult, Lexer, SyntaxError, Token, P, T};
use crate::names as n;
use crate::string::{Atom, Atoms, JsStr, QuickMap, QuickSet};
use std::rc::Rc;

pub type PResult<R> = LexResult<R>;

/// What the text is, and what surrounds it (for `eval`).
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub module: bool,
    pub strict: bool,
    /// TypeScript: types are read and left out.
    pub ts: bool,
    pub allow_super_prop: bool,
    pub allow_super_call: bool,
    pub allow_new_target: bool,
    /// In a class's field, `arguments` may not be used.
    pub no_arguments: bool,
    /// `#names` of the classes around.
    pub privates: Vec<Atom>,
    /// The text may use `await` at its top (a developer's console).
    pub top_await: bool,
    /// Other engines on this thread will run it too, so that all of its
    /// texts need numbers that are the same everywhere.
    pub shared: bool,
}

/// What the function being read allows.
#[derive(Debug, Clone, Default)]
pub(crate) struct FnCtx {
    pub strict: bool,
    pub is_async: bool,
    pub is_gen: bool,
    pub super_prop: bool,
    pub super_call: bool,
    pub new_target: bool,
    pub no_arguments: bool,
    pub static_block: bool,
    pub can_return: bool,
    /// Parameters are being read.
    pub in_params: bool,
    /// It says `"use strict"` itself.
    pub directive: bool,
    pub vars: Vec<Atom>,
    pub var_set: QuickSet<Atom>,
    pub params: QuickSet<Atom>,
    pub hoisted: Vec<Atom>,
    pub labels: Vec<Label>,
    pub loops: u32,
    pub breakable: u32,
    /// It is the body of a namespace (TypeScript).
    pub space: bool,
}

impl FnCtx {
    pub fn allow(&self) -> Allow {
        Allow {
            super_prop: self.super_prop,
            super_call: self.super_call,
            new_target: self.new_target,
            no_arguments: self.no_arguments,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Label {
    name: Atom,
    is_loop: bool,
    start: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum BlockKind {
    Function,
    Plain,
    /// `catch (e)`: `var e` inside is allowed.
    SimpleCatch,
}

pub(crate) struct Block {
    pub id: u32,
    pub kind: BlockKind,
    pub lex: Vec<Lex>,
    pub known: QuickMap<Atom, LexKind>,
    /// Names declared with `var` in here or further in.
    vars: QuickSet<Atom>,
    /// Plain functions, which old code may declare twice in a block.
    plain: QuickSet<Atom>,
    /// Functions that old code may also use outside the block: name, number,
    /// and whether they are from this very block.
    hoist: Vec<(Atom, u32, bool)>,
}

#[derive(Default)]
pub(crate) struct ClassCtx {
    /// Declared `#names`: bits for getter, setter, static, field.
    pub declared: QuickMap<Atom, u8>,
    pub used: Vec<(Atom, u32)>,
}

pub struct Parser<'a> {
    pub(crate) lx: Lexer<'a>,
    pub(crate) atoms: &'a mut Atoms,
    pub(crate) tok: Token,
    pub(crate) prev_end: u32,
    pub(crate) f: FnCtx,
    pub(crate) blocks: Vec<Block>,
    pub(crate) classes: Vec<ClassCtx>,
    pub(crate) outer_privates: Vec<Atom>,
    next_scope: u32,
    next_func: u32,
    next_hidden: u32,
    pub(crate) module: Option<ModuleInfo>,
    pub(crate) exported: QuickSet<Atom>,
    hoisted_fns: Hoisted,
    pub(crate) ts: bool,
    shared: bool,
    /// Where an `{a = 1}` was read that must turn out to be a pattern.
    pub(crate) cover: Option<u32>,
    pub(crate) await_pos: Option<u32>,
    pub(crate) yield_pos: Option<u32>,
    pub(crate) no_in: bool,
    /// Places that turned out not to begin an arrow function (TypeScript).
    pub(crate) not_arrow: QuickSet<u32>,
    /// Between the `?` and the `:` of a condition.
    pub(crate) ts_in_yes: bool,
    export_checks: Vec<(Atom, u32)>,
    /// The function being declared is a plain one of old code.
    plain_function: bool,
    /// TypeScript's namespaces around, innermost last.
    pub(crate) spaces: Vec<crate::parse_ts::Space>,
    /// What earlier parts of a namespace exported, by its path.
    pub(crate) space_names: QuickMap<Vec<Atom>, Vec<Atom>>,
    /// The names of the next declaration belong to the namespace's object.
    pub(crate) undeclared: bool,
    /// The declaration being read comes after a namespace's `export`.
    pub(crate) exporting: bool,
    /// Names of types that were declared.
    pub(crate) type_names: QuickSet<Atom>,
}

/// What a function's reading sets aside while an inner one is read.
pub(crate) type Marks = (Option<u32>, Option<u32>, Option<u32>);

/// Most links in one chain such as `a + b + …` or `a.b.c…`.
pub(crate) const MAX_CHAIN: usize = 20_000;

/// The numbers of functions in blocks that are also variables outside.
pub type Hoisted = QuickSet<u32>;

pub fn parse_program(src: &[u16], atoms: &mut Atoms, o: &Options) -> PResult<(Program, Hoisted)> {
    let mut p = Parser::new(src, atoms, o)?;
    let prog = p.program(o)?;
    Ok((prog, p.hoisted_fns))
}

/// `new Function(…)`: a program that is one function expression.
pub fn parse_function(
    src: &[u16],
    atoms: &mut Atoms,
    is_async: bool,
) -> PResult<(Program, Hoisted)> {
    let mut p = Parser::new(src, atoms, &Options::default())?;
    p.push_block(BlockKind::Function);
    let pos = p.tok.start;
    if is_async {
        p.bump()?;
    }
    let f = p.function(pos, is_async, false)?;
    if p.tok.t != T::Eof {
        return p.unexpected();
    }
    let e = Expr {
        pos,
        e: E::Function(f),
    };
    let body = vec![Stmt { pos, s: S::Expr(e) }];
    let end = p.prev_end;
    let func = Rc::new(p.finish_program(body, end));
    let prog = Program {
        func,
        module: None,
        scopes: p.next_scope,
        funcs: p.next_func,
    };
    Ok((prog, p.hoisted_fns))
}

/// Tokens that go on with an expression that began with a string.
fn goes_on(t: &T) -> bool {
    match t {
        T::P(p) => !matches!(
            p,
            P::LBrace
                | P::RBrace
                | P::RParen
                | P::RBracket
                | P::Semi
                | P::Bang
                | P::Tilde
                | P::At
                | P::PlusPlus
                | P::MinusMinus
                | P::Ellipsis
                | P::Colon
        ),
        T::Template(..) => true,
        T::Name(a) => *a == n::IN || *a == n::INSTANCEOF,
        _ => false,
    }
}

impl<'a> Parser<'a> {
    pub(crate) fn share(&mut self, s: &JsStr) {
        if self.shared {
            self.atoms.intern(s);
        }
    }

    fn new(src: &'a [u16], atoms: &'a mut Atoms, o: &Options) -> PResult<Parser<'a>> {
        let mut lx = Lexer::new(src, !o.module);
        let tok = lx.next(atoms)?;
        Ok(Parser {
            lx,
            atoms,
            tok,
            prev_end: 0,
            f: FnCtx {
                strict: o.strict || o.module,
                is_async: o.module || o.top_await,
                super_prop: o.allow_super_prop,
                super_call: o.allow_super_call,
                new_target: o.allow_new_target,
                no_arguments: o.no_arguments,
                ..Default::default()
            },
            blocks: Vec::new(),
            classes: Vec::new(),
            outer_privates: o.privates.clone(),
            next_scope: 0,
            next_func: 0,
            next_hidden: 0,
            module: o.module.then(ModuleInfo::default),
            exported: Default::default(),
            hoisted_fns: Default::default(),
            ts: o.ts,
            shared: o.shared,
            cover: None,
            await_pos: None,
            yield_pos: None,
            no_in: false,
            not_arrow: Default::default(),
            ts_in_yes: false,
            export_checks: Vec::new(),
            plain_function: false,
            spaces: Vec::new(),
            space_names: Default::default(),
            undeclared: false,
            exporting: false,
            type_names: Default::default(),
        })
    }

    // ---- tokens ----

    pub(crate) fn err<R>(&self, message: impl Into<String>, pos: u32) -> PResult<R> {
        Err(SyntaxError {
            message: message.into(),
            pos,
        })
    }

    pub(crate) fn unexpected<R>(&self) -> PResult<R> {
        self.unexpected_token(&self.tok)
    }

    pub(crate) fn unexpected_token<R>(&self, t: &Token) -> PResult<R> {
        let text = || {
            let u = &self.lx.src[t.start as usize..t.end as usize];
            String::from_utf16_lossy(&u[..u.len().min(40)])
        };
        let m = match &t.t {
            T::Eof => "Unexpected end of input".into(),
            T::Name(a) if *a <= n::LAST_RESERVED => format!("Unexpected token '{}'", text()),
            T::Name(a) if self.f.strict && *a <= n::LAST_STRICT => {
                "Unexpected strict mode reserved word".into()
            }
            T::Name(_) => format!("Unexpected identifier '{}'", text()),
            T::Num(_) | T::Big(_) => "Unexpected number".into(),
            T::Str(_) => "Unexpected string".into(),
            T::Template(..) => "Unexpected template string".into(),
            _ => format!("Unexpected token '{}'", text()),
        };
        self.err(m, t.start)
    }

    pub(crate) fn bump(&mut self) -> PResult<Token> {
        let next = self.lx.next(self.atoms)?;
        self.prev_end = self.tok.end;
        Ok(std::mem::replace(&mut self.tok, next))
    }

    pub(crate) fn is(&self, p: P) -> bool {
        self.tok.t == T::P(p)
    }

    pub(crate) fn eat(&mut self, p: P) -> PResult<bool> {
        if self.is(p) {
            self.bump()?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn want(&mut self, p: P) -> PResult<()> {
        if self.eat(p)? {
            Ok(())
        } else {
            self.unexpected()
        }
    }

    /// The word `a`, written without escapes.
    pub(crate) fn is_word(&self, a: Atom) -> bool {
        self.tok.t == T::Name(a) && !self.tok.odd
    }

    pub(crate) fn eat_word(&mut self, a: Atom) -> PResult<bool> {
        if self.is_word(a) {
            self.bump()?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn want_word(&mut self, a: Atom) -> PResult<()> {
        if self.eat_word(a)? {
            Ok(())
        } else {
            self.unexpected()
        }
    }

    pub(crate) fn semicolon(&mut self) -> PResult<()> {
        if self.eat(P::Semi)? || self.is(P::RBrace) || self.tok.t == T::Eof || self.tok.nl {
            return Ok(());
        }
        self.unexpected()
    }

    /// The token after this one.
    pub(crate) fn peek(&mut self) -> PResult<Token> {
        let at = self.lx.pos;
        let t = self.lx.next(self.atoms);
        self.lx.pos = at;
        t
    }

    pub(crate) fn save(&self) -> (usize, Token, u32) {
        (self.lx.pos, self.tok.clone(), self.prev_end)
    }

    pub(crate) fn load(&mut self, s: (usize, Token, u32)) {
        self.lx.pos = s.0;
        self.tok = s.1;
        self.prev_end = s.2;
    }

    pub(crate) fn take_marks(&mut self) -> Marks {
        (
            self.cover.take(),
            self.await_pos.take(),
            self.yield_pos.take(),
        )
    }

    pub(crate) fn put_marks(&mut self, m: Marks) {
        (self.cover, self.await_pos, self.yield_pos) = m;
    }

    /// Try to read something; if it isn't that, go back to where we were.
    pub(crate) fn attempt<R>(&mut self, f: impl FnOnce(&mut Self) -> PResult<R>) -> Option<R> {
        let at = self.save();
        let (blocks, classes) = (self.blocks.len(), self.classes.len());
        let ctx = self.f.clone();
        let marks = (self.cover, self.await_pos, self.yield_pos);
        let no_in = self.no_in;
        let used = self.classes.last().map_or(0, |c| c.used.len());
        match f(self) {
            Ok(r) => Some(r),
            Err(_) => {
                self.load(at);
                self.blocks.truncate(blocks);
                self.classes.truncate(classes);
                if let Some(c) = self.classes.last_mut() {
                    c.used.truncate(used);
                }
                self.f = ctx;
                self.put_marks(marks);
                self.no_in = no_in;
                None
            }
        }
    }

    pub(crate) fn deep(&self) -> PResult<()> {
        if crate::stack::low() {
            return self.err("The code is nested too deeply", self.tok.start);
        }
        Ok(())
    }

    // ---- names and scopes ----

    pub(crate) fn scope_id(&mut self) -> u32 {
        self.next_scope += 1;
        self.next_scope - 1
    }

    pub(crate) fn func_id(&mut self) -> u32 {
        self.next_func += 1;
        self.next_func - 1
    }

    /// A variable no program can name.
    pub(crate) fn hidden(&mut self, what: &str) -> Atom {
        self.next_hidden += 1;
        let s = format!("%{what}{}", self.next_hidden);
        self.atoms.intern_str(&s)
    }

    pub(crate) fn push_block(&mut self, kind: BlockKind) {
        let id = self.scope_id();
        self.blocks.push(Block {
            id,
            kind,
            lex: Vec::new(),
            known: Default::default(),
            vars: Default::default(),
            plain: Default::default(),
            hoist: Vec::new(),
        });
    }

    /// Leave a block that isn't a function's.
    pub(crate) fn pop_block(&mut self) -> Scope {
        let b = self.blocks.pop().expect("a block");
        let up = self.blocks.last_mut().expect("a block around");
        for (name, id, own) in b.hoist {
            if own || b.kind == BlockKind::SimpleCatch || !b.known.contains_key(&name) {
                up.hoist.push((name, id, false));
            }
        }
        Scope {
            id: b.id,
            lex: b.lex,
        }
    }

    /// Leave a function's block: see which inner functions become variables.
    pub(crate) fn pop_function_block(&mut self) -> Scope {
        let b = self.blocks.pop().expect("a block");
        for (name, id, _) in b.hoist {
            if b.known.contains_key(&name) || self.f.params.contains(&name) {
                continue;
            }
            self.hoisted_fns.insert(id);
            if !self.f.hoisted.contains(&name) {
                self.f.hoisted.push(name);
            }
        }
        Scope {
            id: b.id,
            lex: b.lex,
        }
    }

    pub(crate) fn redeclared<R>(&self, a: Atom, pos: u32) -> PResult<R> {
        let name = self.atoms.str(a);
        self.err(
            format!("Identifier '{name}' has already been declared"),
            pos,
        )
    }

    pub(crate) fn declare_lex(&mut self, name: Atom, kind: LexKind, pos: u32) -> PResult<()> {
        let again = kind == LexKind::Function && self.plain_function;
        self.plain_function = false;
        let b = self.blocks.last_mut().expect("a block");
        let twice = match b.known.get(&name) {
            Some(LexKind::Function) if again && b.plain.contains(&name) => return Ok(()),
            Some(_) => true,
            None => {
                b.vars.contains(&name)
                    || (b.kind == BlockKind::Function && self.f.params.contains(&name))
            }
        };
        if twice {
            return self.redeclared(name, pos);
        }
        if again {
            b.plain.insert(name);
        }
        b.known.insert(name, kind);
        b.lex.push(Lex {
            name,
            kind,
            ready: pos,
        });
        Ok(())
    }

    /// The names declared since `from` have their values from here on.
    pub(crate) fn ready(&mut self, from: usize) {
        let end = self.prev_end;
        for l in &mut self.blocks.last_mut().expect("a block").lex[from..] {
            l.ready = end;
        }
    }

    pub(crate) fn lex_count(&self) -> usize {
        self.blocks.last().map_or(0, |b| b.lex.len())
    }

    pub(crate) fn declare_var(&mut self, name: Atom, pos: u32) -> PResult<()> {
        for b in self.blocks.iter_mut().rev() {
            let clash = match b.known.get(&name) {
                None => false,
                Some(LexKind::CatchParam) if b.kind == BlockKind::SimpleCatch => false,
                Some(_) => true,
            };
            if clash {
                return self.redeclared(name, pos);
            }
            b.vars.insert(name);
            if b.kind == BlockKind::Function {
                break;
            }
        }
        if self.f.var_set.insert(name) {
            self.f.vars.push(name);
        }
        Ok(())
    }

    fn declare_pat(&mut self, p: &Pat, kind: Option<LexKind>) -> PResult<()> {
        let mut names = Vec::new();
        pat_names(p, &mut names);
        for (a, pos) in names {
            match kind {
                None => self.declare_var(a, pos)?,
                Some(k) => {
                    if a == n::LET && k != LexKind::CatchParam {
                        return self.err("let is disallowed as a lexically bound name", pos);
                    }
                    self.declare_lex(a, k, pos)?
                }
            }
        }
        Ok(())
    }

    /// Whether `a` may name something here.
    pub(crate) fn check_name(&self, a: Atom, pos: u32, binding: bool) -> PResult<()> {
        if is_reserved(a, self.f.strict) {
            let s = self.atoms.str(a);
            return self.err(
                if a <= n::LAST_RESERVED {
                    format!("Unexpected token '{s}'")
                } else {
                    "Unexpected strict mode reserved word".into()
                },
                pos,
            );
        }
        if a == n::YIELD && self.f.is_gen {
            return self.err("Unexpected identifier 'yield'", pos);
        }
        if a == n::AWAIT && (self.f.is_async || self.f.static_block || self.module.is_some()) {
            return self.err("Unexpected reserved word", pos);
        }
        if a == n::ARGUMENTS && self.f.no_arguments {
            return self.err(
                "'arguments' is not allowed in class field initializer or static initialization block",
                pos,
            );
        }
        if binding && self.f.strict && (a == n::EVAL || a == n::ARGUMENTS) {
            return self.err("Unexpected eval or arguments in strict mode", pos);
        }
        Ok(())
    }

    /// A name being declared.
    pub(crate) fn binding_name(&mut self) -> PResult<(Atom, u32)> {
        let pos = self.tok.start;
        let T::Name(a) = self.tok.t else {
            return self.unexpected();
        };
        self.check_name(a, pos, true)?;
        self.bump()?;
        Ok((a, pos))
    }

    // ---- programs ----

    fn program(&mut self, o: &Options) -> PResult<Program> {
        self.push_block(BlockKind::Function);
        let body = self.directives_and_body(T::Eof)?;
        let end = self.tok.start;
        for (a, pos) in std::mem::take(&mut self.export_checks) {
            let b = self.blocks.last().expect("a block");
            if !b.known.contains_key(&a) && !b.vars.contains(&a) {
                if self.ts {
                    // The name of a type.
                    let all = &mut self.module.as_mut().expect("a module").exports;
                    all.retain(|e| !matches!(e, Export::Local { local, .. } if *local == a));
                    continue;
                }
                let name = self.atoms.str(a);
                return self.err(format!("Export '{name}' is not defined in module"), pos);
            }
        }
        let mut func = self.finish_program(body, end);
        func.is_async = o.top_await && !o.module;
        Ok(Program {
            func: Rc::new(func),
            module: self.module.take(),
            scopes: self.next_scope,
            funcs: self.next_func,
        })
    }

    fn finish_program(&mut self, body: Vec<Stmt>, end: u32) -> Func {
        let scope = self.pop_function_block();
        let mut f = self.empty_function(0);
        f.body = body;
        f.vars = std::mem::take(&mut self.f.vars);
        f.hoisted = std::mem::take(&mut self.f.hoisted);
        f.scope = scope.id;
        f.body_scope = scope;
        f.end = end;
        f
    }

    /// Statements up to `end`, the first of which may be `"use strict"`.
    fn directives_and_body(&mut self, end: T) -> PResult<Vec<Stmt>> {
        let mut out = Vec::new();
        let mut old_octal = None;
        while let T::Str(_) = &self.tok.t {
            let at = self.tok.clone();
            let next = self.peek()?;
            let ends = matches!(next.t, T::P(P::Semi | P::RBrace) | T::Eof);
            if !ends && !(next.nl && !goes_on(&next.t)) {
                break;
            }
            if at.odd {
                old_octal.get_or_insert(at.start);
            }
            let raw = &self.lx.src[at.start as usize + 1..at.end as usize - 1];
            if raw.len() == 10 && self.atoms.str(n::USE_STRICT).units() == raw {
                self.f.strict = true;
                self.f.directive = true;
            }
            out.push(self.statement(true)?);
        }
        if let (true, Some(pos)) = (self.f.strict, old_octal) {
            return self.err(
                "Octal escape sequences are not allowed in strict mode.",
                pos,
            );
        }
        while self.tok.t != end {
            out.push(self.statement(true)?);
        }
        Ok(out)
    }

    // ---- statements ----

    fn mk(&self, pos: u32, s: S) -> Stmt {
        Stmt { pos, s }
    }

    /// `list`: a declaration may stand here.
    pub(crate) fn statement(&mut self, list: bool) -> PResult<Stmt> {
        self.deep()?;
        let pos = self.tok.start;
        let T::Name(word) = self.tok.t else {
            return match self.tok.t {
                T::P(P::LBrace) => {
                    let (scope, body) = self.block()?;
                    Ok(self.mk(pos, S::Block(scope, body)))
                }
                T::P(P::Semi) => {
                    self.bump()?;
                    Ok(self.mk(pos, S::Empty))
                }
                _ => self.expression_statement(),
            };
        };
        if self.tok.odd {
            return self.name_statement(pos, word, list);
        }
        if self.ts {
            if let Some(s) = self.ts_statement(list)? {
                return Ok(s);
            }
        }
        let s = match word {
            n::VAR => {
                self.bump()?;
                let d = self.declarations(DeclKind::Var, false)?;
                self.semicolon()?;
                S::Decl(DeclKind::Var, d)
            }
            n::CONST => {
                if !list {
                    return self.lexical_here(pos);
                }
                self.bump()?;
                if self.ts && self.is_word(n::ENUM) {
                    return self.ts_enum(pos);
                }
                let d = self.declarations(DeclKind::Const, false)?;
                self.semicolon()?;
                S::Decl(DeclKind::Const, d)
            }
            n::LET if self.let_begins(list)? => {
                if !list {
                    return self.lexical_here(pos);
                }
                self.bump()?;
                let d = self.declarations(DeclKind::Let, false)?;
                self.semicolon()?;
                S::Decl(DeclKind::Let, d)
            }
            n::FUNCTION => {
                if !list {
                    return self.err(
                        "Functions can only be declared at top level or inside a block.",
                        pos,
                    );
                }
                return self.function_statement(pos, false);
            }
            n::ASYNC => {
                let next = self.peek()?;
                if next.t == T::Name(n::FUNCTION) && !next.nl && !next.odd {
                    if !list {
                        return self.err("Async functions can only be declared at the top level or inside a block.", pos);
                    }
                    self.bump()?;
                    return self.function_statement(pos, true);
                }
                return self.name_statement(pos, word, list);
            }
            n::CLASS => {
                if !list {
                    return self.unexpected();
                }
                let from = self.lex_count();
                let c = self.class(true)?;
                self.declare_lex(c.name.expect("a name"), LexKind::Class, pos)?;
                self.ready(from);
                S::Class(c)
            }
            n::IF => {
                self.bump()?;
                let test = self.in_parens()?;
                let yes = self.branch()?;
                let no = if self.eat_word(n::ELSE)? {
                    Some(Box::new(self.branch()?))
                } else {
                    None
                };
                S::If(test, Box::new(yes), no)
            }
            n::FOR => return self.for_statement(pos),
            n::WHILE => {
                self.bump()?;
                let test = self.in_parens()?;
                S::While(test, Box::new(self.loop_body()?))
            }
            n::DO => {
                self.bump()?;
                let body = self.loop_body()?;
                self.want_word(n::WHILE)?;
                let test = self.in_parens()?;
                self.eat(P::Semi)?;
                S::DoWhile(Box::new(body), test)
            }
            n::BREAK | n::CONTINUE => {
                self.bump()?;
                let label = self.jump_label(word == n::CONTINUE)?;
                self.semicolon()?;
                if word == n::BREAK {
                    if label.is_none() && self.f.breakable == 0 {
                        return self.err("Illegal break statement", pos);
                    }
                    S::Break(label)
                } else {
                    if self.f.loops == 0 {
                        return self.err(
                            "Illegal continue statement: no surrounding iteration statement",
                            pos,
                        );
                    }
                    S::Continue(label)
                }
            }
            n::RETURN => {
                if !self.f.can_return {
                    return self.err("Illegal return statement", pos);
                }
                self.bump()?;
                let none = matches!(self.tok.t, T::P(P::Semi | P::RBrace) | T::Eof) || self.tok.nl;
                let v = if none { None } else { Some(self.expression()?) };
                self.semicolon()?;
                S::Return(v)
            }
            n::THROW => {
                self.bump()?;
                if self.tok.nl {
                    return self.err("Illegal newline after throw", self.tok.start);
                }
                let v = self.expression()?;
                self.semicolon()?;
                S::Throw(v)
            }
            n::TRY => self.try_statement()?,
            n::SWITCH => self.switch_statement()?,
            n::WITH => {
                if self.f.strict {
                    return self.err("Strict mode code may not include a with statement", pos);
                }
                self.bump()?;
                let o = self.in_parens()?;
                let id = self.scope_id();
                let name = self.hidden("with");
                let body = self.statement(false)?;
                self.no_labelled_function(&body)?;
                S::With(o, Box::new(body), name, id, None)
            }
            n::DEBUGGER => {
                self.bump()?;
                self.semicolon()?;
                S::Empty
            }
            n::IMPORT => {
                let next = self.peek()?;
                if matches!(next.t, T::P(P::LParen | P::Dot)) {
                    return self.expression_statement();
                }
                if self.f.space {
                    return self.import_statement(pos);
                }
                if self.module.is_none() {
                    return self.err("Cannot use import statement outside a module", pos);
                }
                self.top_level_only(list)?;
                return self.import_statement(pos);
            }
            n::EXPORT if self.f.space => return self.ts_space_export(pos),
            n::EXPORT => {
                if self.module.is_none() {
                    return self.unexpected();
                }
                self.top_level_only(list)?;
                return self.export_statement(pos);
            }
            _ => return self.name_statement(pos, word, list),
        };
        Ok(self.mk(pos, s))
    }

    fn in_parens(&mut self) -> PResult<Expr> {
        self.want(P::LParen)?;
        let e = self.expression()?;
        self.want(P::RParen)?;
        Ok(e)
    }

    /// A statement that begins with a name: a label, `using`, or an
    /// expression.
    fn name_statement(&mut self, pos: u32, word: Atom, list: bool) -> PResult<Stmt> {
        if let Some(kind) = self.using_begins()? {
            if !list {
                return self.lexical_here(pos);
            }
            if self.module.is_none() && self.blocks.len() == 1 && !self.f.can_return {
                return self.err(
                    "using declarations are not allowed at the top level of scripts",
                    pos,
                );
            }
            if kind == DeclKind::AwaitUsing {
                self.note_await(pos);
                self.bump()?;
            }
            self.bump()?;
            let d = self.declarations(kind, false)?;
            self.semicolon()?;
            return Ok(self.mk(pos, S::Decl(kind, d)));
        }
        if !is_reserved(word, self.f.strict) && self.peek()?.t == T::P(P::Colon) {
            if word != n::ARGUMENTS {
                self.check_name(word, pos, false)?;
            }
            return self.labelled(pos, word, list);
        }
        self.expression_statement()
    }

    fn try_statement(&mut self) -> PResult<S> {
        self.bump()?;
        let block = self.block()?;
        let mut catch = None;
        if self.eat_word(n::CATCH)? {
            let mut param = None;
            let mut kind = BlockKind::Plain;
            if self.eat(P::LParen)? {
                let p = self.binding_target()?;
                if matches!(p, Pat::Ident(..)) {
                    kind = BlockKind::SimpleCatch;
                }
                if self.ts && self.eat(P::Colon)? {
                    self.ts_type()?;
                }
                self.want(P::RParen)?;
                param = Some(p);
            }
            self.push_block(kind);
            if let Some(p) = &param {
                self.declare_pat(p, Some(LexKind::CatchParam))?;
            }
            let (body_scope, body) = self.block()?;
            let scope = self.pop_block();
            let own = |a: Atom| scope.lex.iter().any(|l| l.name == a);
            if let Some(l) = body_scope.lex.iter().find(|l| own(l.name)) {
                return self.redeclared(l.name, l.ready);
            }
            catch = Some(Box::new(Catch {
                scope,
                param,
                body_scope,
                body,
            }));
        }
        let finally = if self.eat_word(n::FINALLY)? {
            Some(self.block()?)
        } else {
            None
        };
        if catch.is_none() && finally.is_none() {
            return self.err("Missing catch or finally after try", self.tok.start);
        }
        Ok(S::Try {
            block,
            catch,
            finally,
        })
    }

    fn switch_statement(&mut self) -> PResult<S> {
        self.bump()?;
        let v = self.in_parens()?;
        self.want(P::LBrace)?;
        self.push_block(BlockKind::Plain);
        self.f.breakable += 1;
        let mut cases: Vec<(Option<Expr>, Vec<Stmt>)> = Vec::new();
        while !self.is(P::RBrace) {
            let at = self.tok.start;
            let test = if self.eat_word(n::CASE)? {
                Some(self.expression()?)
            } else {
                self.want_word(n::DEFAULT)?;
                if cases.iter().any(|c| c.0.is_none()) {
                    return self.err("More than one default clause in switch statement", at);
                }
                None
            };
            self.want(P::Colon)?;
            let mut body = Vec::new();
            while !self.is(P::RBrace) && !self.is_word(n::CASE) && !self.is_word(n::DEFAULT) {
                let s = self.statement(true)?;
                if matches!(s.s, S::Decl(DeclKind::Using | DeclKind::AwaitUsing, _)) {
                    return self.err("using declarations are not allowed in a case clause", s.pos);
                }
                body.push(s);
            }
            cases.push((test, body));
        }
        self.f.breakable -= 1;
        let mut scope = self.pop_block();
        self.bump()?;
        // A case can be skipped, so a name may be unset wherever it is used.
        for l in &mut scope.lex {
            l.ready = u32::MAX;
        }
        Ok(S::Switch(v, scope, cases))
    }

    fn jump_label(&mut self, is_continue: bool) -> PResult<Option<Atom>> {
        let T::Name(a) = self.tok.t else {
            return Ok(None);
        };
        if self.tok.nl || is_reserved(a, self.f.strict) {
            return Ok(None);
        }
        let name = self.atoms.str(a);
        match self.f.labels.iter().rev().find(|l| l.name == a) {
            None => return self.err(format!("Undefined label '{name}'"), self.tok.start),
            Some(l) if is_continue && !l.is_loop => {
                let m = format!(
                    "Illegal continue statement: '{name}' does not denote an iteration statement"
                );
                return self.err(m, self.tok.start);
            }
            _ => {}
        }
        self.bump()?;
        Ok(Some(a))
    }

    /// Whether `using x = …` or `await using x = …` begins here.
    fn using_begins(&mut self) -> PResult<Option<DeclKind>> {
        let using = |p: &Self, t: &Token| matches!(t.t, T::Name(a) if !t.odd && p.atoms.str(a).eq_str("using"));
        let binds = |t: &Token| matches!(t.t, T::Name(a) if !t.nl && a > n::LAST_RESERVED);
        if using(self, &self.tok) {
            let next = self.peek()?;
            return Ok(binds(&next).then_some(DeclKind::Using));
        }
        if self.is_word(n::AWAIT) && self.f.is_async {
            let next = self.peek()?;
            if !using(self, &next) || next.nl {
                return Ok(None);
            }
            let at = self.save();
            self.bump()?;
            let yes = binds(&self.peek()?);
            self.load(at);
            return Ok(yes.then_some(DeclKind::AwaitUsing));
        }
        Ok(None)
    }

    fn lexical_here<R>(&self, pos: u32) -> PResult<R> {
        self.err(
            "Lexical declaration cannot appear in a single-statement context",
            pos,
        )
    }

    fn top_level_only(&self, list: bool) -> PResult<()> {
        if !list || self.blocks.len() > 1 || self.f.can_return {
            return self.unexpected();
        }
        Ok(())
    }

    /// Whether `let` here begins a declaration.
    fn let_begins(&mut self, list: bool) -> PResult<bool> {
        let next = self.peek()?;
        Ok(match next.t {
            T::P(P::LBracket) => true,
            T::P(P::LBrace) => list || !next.nl,
            T::Name(a) => (list || !next.nl) && (a > n::LAST_RESERVED || next.odd),
            _ => false,
        })
    }

    fn expression_statement(&mut self) -> PResult<Stmt> {
        let pos = self.tok.start;
        let e = self.expression()?;
        self.semicolon()?;
        Ok(self.mk(pos, S::Expr(e)))
    }

    fn labelled(&mut self, pos: u32, name: Atom, list: bool) -> PResult<Stmt> {
        if self.f.labels.iter().any(|l| l.name == name) {
            let s = self.atoms.str(name);
            return self.err(format!("Label '{s}' has already been declared"), pos);
        }
        self.bump()?;
        self.bump()?;
        let at = self.tok.start;
        let is_loop = self.is_word(n::FOR) || self.is_word(n::WHILE) || self.is_word(n::DO);
        // Labels right before this one name the same statement.
        for l in self.f.labels.iter_mut().rev() {
            if l.start != pos {
                break;
            }
            l.start = at;
            l.is_loop = is_loop;
        }
        self.f.labels.push(Label {
            name,
            is_loop,
            start: at,
        });
        let body = if self.is_word(n::FUNCTION) {
            if self.f.strict || !list {
                return self.err(
                    "Functions can only be declared at top level or inside a block.",
                    at,
                );
            }
            let s = self.function_statement(at, false)?;
            self.no_generator(&s)?;
            s
        } else {
            let next = self.peek()?.t;
            match self.tok.t {
                T::Name(a) if a > n::LAST_RESERVED && next == T::P(P::Colon) => {
                    self.name_statement(at, a, list)?
                }
                _ => self.statement(false)?,
            }
        };
        self.f.labels.pop();
        Ok(self.mk(pos, S::Label(name, Box::new(body))))
    }

    fn no_generator(&self, s: &Stmt) -> PResult<()> {
        if matches!(&s.s, S::Function(f, _) if f.is_gen) {
            return self.err(
                "Generators can only be declared at the top level or inside a block.",
                s.pos,
            );
        }
        Ok(())
    }

    /// What follows `if (…)` or `else`.
    fn branch(&mut self) -> PResult<Stmt> {
        if self.is_word(n::FUNCTION) && !self.f.strict {
            let pos = self.tok.start;
            self.push_block(BlockKind::Plain);
            let f = self.function_statement(pos, false)?;
            self.no_generator(&f)?;
            let scope = self.pop_block();
            return Ok(self.mk(pos, S::Block(scope, vec![f])));
        }
        let s = self.statement(false)?;
        self.no_labelled_function(&s)?;
        Ok(s)
    }

    fn no_labelled_function(&self, s: &Stmt) -> PResult<()> {
        let mut s = s;
        while let S::Label(_, b) = &s.s {
            if matches!(b.s, S::Function(..)) {
                return self.err(
                    "Functions can only be declared at top level or inside a block.",
                    b.pos,
                );
            }
            s = b;
        }
        Ok(())
    }

    fn loop_body(&mut self) -> PResult<Stmt> {
        self.f.loops += 1;
        self.f.breakable += 1;
        let s = self.statement(false)?;
        self.no_labelled_function(&s)?;
        self.f.loops -= 1;
        self.f.breakable -= 1;
        Ok(s)
    }

    pub(crate) fn block(&mut self) -> PResult<(Scope, Vec<Stmt>)> {
        self.want(P::LBrace)?;
        self.push_block(BlockKind::Plain);
        let mut out = Vec::new();
        while !self.is(P::RBrace) {
            out.push(self.statement(true)?);
        }
        let scope = self.pop_block();
        self.bump()?;
        Ok((scope, out))
    }

    fn function_statement(&mut self, pos: u32, is_async: bool) -> PResult<Stmt> {
        let f = self.function(pos, is_async, true)?;
        if f.end == u32::MAX {
            // Only a TypeScript signature.
            return Ok(self.mk(pos, S::Empty));
        }
        let name = f.name.expect("a name");
        let top = self.blocks.last().expect("a block").kind == BlockKind::Function;
        if top && (self.module.is_none() || self.f.can_return) {
            // At the top of a function it is like a `var`.
            self.declare_var(name, pos)?;
        } else {
            self.plain_function = !self.f.strict && !f.is_async && !f.is_gen;
            let plain = self.plain_function;
            self.declare_lex(name, LexKind::Function, pos)?;
            if plain {
                let b = self.blocks.last_mut().expect("a block");
                b.hoist.push((name, f.id, true));
            }
        }
        Ok(self.mk(pos, S::Function(f, false)))
    }

    /// After `var`, `let` or `const`. `head`: in a `for (…)`.
    pub(crate) fn declarations(
        &mut self,
        kind: DeclKind,
        head: bool,
    ) -> PResult<Vec<(Pat, Option<Expr>)>> {
        let lex = match kind {
            DeclKind::Var => None,
            DeclKind::Let => Some(LexKind::Let),
            _ => Some(LexKind::Const),
        };
        let mut out = Vec::new();
        let undeclared = std::mem::take(&mut self.undeclared);
        loop {
            let pos = self.tok.start;
            let p = self.binding_target()?;
            let simple = matches!(p, Pat::Ident(..));
            if !simple && matches!(kind, DeclKind::Using | DeclKind::AwaitUsing) {
                return self.err("Unexpected token", pos);
            }
            if self.ts {
                if !self.tok.nl {
                    self.eat(P::Bang)?;
                }
                if self.eat(P::Colon)? {
                    self.ts_type()?;
                }
            }
            let from = self.lex_count();
            if !undeclared {
                self.declare_pat(&p, lex)?;
            }
            let init = if self.eat(P::Assign)? {
                Some(self.assign()?)
            } else {
                None
            };
            if lex.is_some() {
                self.ready(from);
            }
            let in_head = head && (self.is_word(n::IN) || self.is_word(n::OF));
            if init.is_none() && !in_head {
                if !simple {
                    return self.err(
                        "Missing initializer in destructuring declaration",
                        self.tok.start,
                    );
                }
                if !matches!(kind, DeclKind::Var | DeclKind::Let) {
                    return self.err("Missing initializer in const declaration", self.tok.start);
                }
            }
            out.push((p, init));
            if !self.eat(P::Comma)? {
                return Ok(out);
            }
        }
    }

    /// Which kind of declaration a `for (` is followed by.
    fn for_declaration(&mut self) -> PResult<Option<DeclKind>> {
        if let Some(kind) = self.using_begins()? {
            if kind == DeclKind::Using && self.peek()?.t == T::Name(n::OF) {
                // `for (using of = …;;)` declares `of`; `for (using of x)`
                // goes over x.
                let at = self.save();
                self.bump()?;
                self.bump()?;
                let yes = matches!(self.tok.t, T::P(P::Assign | P::Semi | P::Colon));
                self.load(at);
                return Ok(yes.then_some(kind));
            }
            return Ok(Some(kind));
        }
        if self.is_word(n::LET) {
            return Ok(self.let_begins(true)?.then_some(DeclKind::Let));
        }
        Ok(if self.is_word(n::VAR) {
            Some(DeclKind::Var)
        } else if self.is_word(n::CONST) {
            Some(DeclKind::Const)
        } else {
            None
        })
    }

    fn for_statement(&mut self, pos: u32) -> PResult<Stmt> {
        self.bump()?;
        let is_await = self.is_word(n::AWAIT);
        if is_await {
            if !self.f.is_async {
                return self.unexpected();
            }
            self.note_await(self.tok.start);
            self.bump()?;
        }
        self.want(P::LParen)?;
        self.push_block(BlockKind::Plain);
        let mut init = ForInit::None;
        let mut target = None;
        let start = self.tok.start;
        let decl = self.for_declaration()?;
        if self.is(P::Semi) {
            // No beginning.
        } else if let Some(kind) = decl {
            if kind == DeclKind::AwaitUsing {
                self.note_await(start);
                self.bump()?;
            }
            self.bump()?;
            let old = std::mem::replace(&mut self.no_in, true);
            let mut d = self.declarations(kind, true)?;
            self.no_in = old;
            let of = self.is_word(n::OF);
            if (of || self.is_word(n::IN)) && d.len() == 1 {
                let (p, first) = d.pop().expect("one");
                let old_style =
                    !of && !self.f.strict && kind == DeclKind::Var && matches!(p, Pat::Ident(..));
                if first.is_some() && !old_style {
                    return self.err(
                        "for-in loop variable declaration may not have an initializer.",
                        start,
                    );
                }
                if !of && matches!(kind, DeclKind::Using | DeclKind::AwaitUsing) {
                    return self.unexpected();
                }
                target = Some((ForTarget::Decl(kind, p), first));
            } else {
                init = ForInit::Decl(kind, d);
            }
        } else {
            let starts_let = self.is_word(n::LET);
            let starts_async = self.is_word(n::ASYNC) && self.peek()?.t == T::Name(n::OF);
            let old = std::mem::replace(&mut self.no_in, true);
            let outer = self.cover.take();
            let e = self.expression_cover()?;
            self.no_in = old;
            let of = self.is_word(n::OF);
            if of || self.is_word(n::IN) {
                if of && (starts_let || (starts_async && !is_await)) {
                    return self.err(
                        "The left-hand side of a for-of loop may not be 'async' or 'let'.",
                        start,
                    );
                }
                self.cover = None;
                let call = matches!(e.e, E::Call(..)) && !self.f.strict;
                let p = if call {
                    Pat::Target(e)
                } else {
                    self.to_pattern(e, "Invalid left-hand side in for-loop")?
                };
                target = Some((ForTarget::Pat(p), None));
            } else {
                self.no_cover()?;
                init = ForInit::Expr(e);
            }
            self.cover = outer;
        }
        if let Some((target, first)) = target {
            let of = self.is_word(n::OF);
            if is_await && !of {
                return self.unexpected();
            }
            self.bump()?;
            let object = if of {
                self.assign()?
            } else {
                self.expression()?
            };
            self.want(P::RParen)?;
            // The loop's names have no values while the object is worked out.
            self.ready(0);
            let body = Box::new(self.loop_body()?);
            let scope = self.pop_block();
            let s = if of {
                S::ForOf {
                    scope,
                    target,
                    object,
                    body,
                    is_await,
                }
            } else {
                S::ForIn {
                    scope,
                    target,
                    init: first,
                    object,
                    body,
                }
            };
            return Ok(self.mk(pos, s));
        }
        if is_await {
            return self.unexpected();
        }
        self.want(P::Semi)?;
        let test = if self.is(P::Semi) {
            None
        } else {
            Some(self.expression()?)
        };
        self.want(P::Semi)?;
        let update = if self.is(P::RParen) {
            None
        } else {
            Some(self.expression()?)
        };
        self.want(P::RParen)?;
        let body = Box::new(self.loop_body()?);
        let scope = self.pop_block();
        let s = S::For {
            scope,
            init,
            test,
            update,
            body,
        };
        Ok(self.mk(pos, s))
    }

    // ---- modules ----

    /// A name in an import or export list. Says whether it was in quotes.
    fn string_or_name(&mut self) -> PResult<(Atom, u32, bool)> {
        let t = self.bump()?;
        match t.t {
            T::Name(a) => Ok((a, t.start, false)),
            T::Str(s) => {
                if char::decode_utf16(s.units()).any(|r| r.is_err()) {
                    return self.err(
                        "Invalid module export name: contains unpaired surrogate character",
                        t.start,
                    );
                }
                Ok((self.atoms.intern(&s), t.start, true))
            }
            _ => self.unexpected_token(&t),
        }
    }

    fn from_clause(&mut self) -> PResult<usize> {
        let t = self.bump()?;
        let T::Str(specifier) = t.t else {
            return self.unexpected_token(&t);
        };
        let mut attributes: Vec<(JsStr, JsStr)> = Vec::new();
        if self.eat_word(n::WITH)? {
            self.want(P::LBrace)?;
            while !self.eat(P::RBrace)? {
                let (k, pos, _) = self.string_or_name()?;
                let k = self.atoms.str(k).clone();
                self.want(P::Colon)?;
                let v = self.bump()?;
                let T::Str(v) = v.t else {
                    return self.unexpected_token(&v);
                };
                if attributes.iter().any(|a| a.0 == k) {
                    return self.err("Import attributes has a duplicate key", pos);
                }
                attributes.push((k, v));
                if !self.is(P::RBrace) {
                    self.want(P::Comma)?;
                }
            }
        }
        attributes.sort();
        let r = Request {
            specifier,
            attributes,
            bare: false,
        };
        let m = self.module.as_mut().expect("a module");
        let same = |x: &Request| x.specifier == r.specifier && x.attributes == r.attributes;
        if let Some(i) = m.requests.iter().position(same) {
            return Ok(i);
        }
        m.requests.push(r);
        Ok(m.requests.len() - 1)
    }

    /// TypeScript's `type` before a name in an import or export list.
    pub(crate) fn type_only(&mut self) -> PResult<bool> {
        if !self.ts || !matches!(self.tok.t, T::Name(a) if self.atoms.str(a).eq_str("type")) {
            return Ok(false);
        }
        let next = self.peek()?;
        let named = match next.t {
            T::P(P::LBrace | P::Star) => true,
            T::Name(a) => a != n::FROM && a != n::AS,
            T::Str(_) => true,
            _ => false,
        };
        if named {
            self.bump()?;
        }
        Ok(named)
    }

    fn import_statement(&mut self, pos: u32) -> PResult<Stmt> {
        self.bump()?;
        if let T::Str(_) = self.tok.t {
            let r = self.from_clause()?;
            self.module.as_mut().expect("a module").requests[r].bare = true;
            self.semicolon()?;
            return Ok(self.mk(pos, S::Empty));
        }
        let mut names: Vec<(Option<Atom>, Atom, u32)> = Vec::new();
        let types = self.type_only()?;
        if self.ts && matches!(self.tok.t, T::Name(_)) && self.peek()?.t == T::P(P::Assign) {
            let (name, e) = self.ts_alias()?;
            if types {
                return Ok(self.mk(pos, S::Empty));
            }
            return self.ts_alias_statement(pos, name, e);
        }
        let mut more = true;
        if let T::Name(_) = self.tok.t {
            let (a, p) = self.binding_name()?;
            names.push((Some(n::DEFAULT), a, p));
            more = self.eat(P::Comma)?;
        }
        if more && self.eat(P::Star)? {
            self.want_word(n::AS)?;
            let (a, p) = self.binding_name()?;
            names.push((None, a, p));
        } else if more {
            self.want(P::LBrace)?;
            while !self.eat(P::RBrace)? {
                let skip = self.type_only()?;
                let (a, mut p, quoted) = self.string_or_name()?;
                let mut local = a;
                if self.eat_word(n::AS)? {
                    (local, p) = self.binding_name()?;
                } else if quoted {
                    return self.unexpected();
                } else {
                    self.check_name(a, p, true)?;
                }
                if !skip {
                    names.push((Some(a), local, p));
                }
                if !self.is(P::RBrace) {
                    self.want(P::Comma)?;
                }
            }
        }
        self.want_word(n::FROM)?;
        if types {
            self.bump()?;
            if self.eat_word(n::WITH)? || (!self.tok.nl && self.eat_word(n::ASSERT)?) {
                self.ts_skip_group()?;
            }
            self.semicolon()?;
            return Ok(self.mk(pos, S::Empty));
        }
        let request = self.from_clause()?;
        self.semicolon()?;
        for (name, local, p) in names {
            self.declare_lex(local, LexKind::Import, p)?;
            if let Some(l) = self.blocks.last_mut().and_then(|b| b.lex.last_mut()) {
                l.ready = 0;
            }
            let m = self.module.as_mut().expect("a module");
            m.imports.push(Import {
                request,
                name,
                local,
            });
        }
        Ok(self.mk(pos, S::Empty))
    }

    pub(crate) fn add_export(&mut self, e: Export, pos: u32) -> PResult<()> {
        let name = match &e {
            Export::Local { name, .. } => Some(*name),
            Export::From { exported, .. } => Some(*exported),
            Export::Star { .. } => None,
        };
        if let Some(a) = name {
            if !self.exported.insert(a) {
                let s = self.atoms.str(a);
                return self.err(format!("Duplicate export of '{s}'"), pos);
            }
        }
        self.module.as_mut().expect("a module").exports.push(e);
        Ok(())
    }

    fn export_statement(&mut self, pos: u32) -> PResult<Stmt> {
        self.bump()?;
        if self.ts {
            if let Some(s) = self.ts_export(pos)? {
                return Ok(s);
            }
        }
        let nothing = Stmt { pos, s: S::Empty };
        if self.eat(P::Star)? {
            let name = if self.eat_word(n::AS)? {
                Some(self.string_or_name()?.0)
            } else {
                None
            };
            self.want_word(n::FROM)?;
            let request = self.from_clause()?;
            self.semicolon()?;
            let e = match name {
                Some(exported) => Export::From {
                    request,
                    name: None,
                    exported,
                },
                None => Export::Star { request },
            };
            self.add_export(e, pos)?;
            return Ok(nothing);
        }
        if self.eat(P::LBrace)? {
            let mut names = Vec::new();
            while !self.eat(P::RBrace)? {
                let skip = self.type_only()?;
                let (a, p, quoted) = self.string_or_name()?;
                let to = if self.eat_word(n::AS)? {
                    self.string_or_name()?.0
                } else {
                    a
                };
                if !skip {
                    names.push((a, to, p, quoted));
                }
                if !self.is(P::RBrace) {
                    self.want(P::Comma)?;
                }
            }
            if self.eat_word(n::FROM)? {
                let request = self.from_clause()?;
                for (a, exported, p, _) in names {
                    let e = Export::From {
                        request,
                        name: Some(a),
                        exported,
                    };
                    self.add_export(e, p)?;
                }
            } else {
                for (local, name, p, quoted) in names {
                    if quoted {
                        return self.unexpected();
                    }
                    self.check_name(local, p, false)?;
                    self.export_checks.push((local, p));
                    self.add_export(Export::Local { local, name }, p)?;
                }
            }
            self.semicolon()?;
            return Ok(nothing);
        }
        if self.eat_word(n::DEFAULT)? {
            return self.export_default(pos);
        }
        let ok = match self.tok.t {
            T::Name(n::VAR | n::CONST | n::LET | n::FUNCTION | n::CLASS) => true,
            T::Name(n::ASYNC) => self.peek()?.t == T::Name(n::FUNCTION),
            _ => false,
        };
        if !ok {
            return self.unexpected();
        }
        let s = self.statement(true)?;
        let mut names = Vec::new();
        match &s.s {
            S::Decl(_, d) => d.iter().for_each(|(p, _)| pat_names(p, &mut names)),
            S::Function(f, _) => names.push((f.name.expect("a name"), pos)),
            S::Class(c) => names.push((c.name.expect("a name"), pos)),
            _ => {}
        }
        for (a, p) in names {
            self.add_export(Export::Local { local: a, name: a }, p)?;
        }
        Ok(s)
    }

    pub(crate) fn export_default(&mut self, pos: u32) -> PResult<Stmt> {
        let at = self.tok.start;
        let is_async = self.is_word(n::ASYNC) && {
            let t = self.peek()?;
            t.t == T::Name(n::FUNCTION) && !t.nl
        };
        let mut out = S::Empty;
        let mut local = n::STAR_DEFAULT;
        if is_async || self.is_word(n::FUNCTION) {
            if is_async {
                self.bump()?;
            }
            self.bump()?;
            let is_gen = self.eat(P::Star)?;
            let name = match self.tok.t {
                T::Name(_) => self.binding_name()?,
                _ => (n::STAR_DEFAULT, at),
            };
            let f = self.function_rest(at, Some(name), FnKind::Normal, is_async, is_gen)?;
            if f.end != u32::MAX {
                local = name.0;
                self.declare_lex(local, LexKind::Function, at)?;
                out = S::Function(f, false);
            }
        } else if self.is_word(n::CLASS) {
            let c = self.class_named(Some(n::STAR_DEFAULT))?;
            local = c.name.expect("a name");
            self.declare_lex(local, LexKind::Class, self.prev_end)?;
            out = S::Class(c);
        } else {
            let e = self.assign()?;
            self.semicolon()?;
            if let E::Ident(a) = e.e {
                let b = self.blocks.last().expect("a block");
                let value = b.known.contains_key(&a) || b.vars.contains(&a);
                if self.type_names.contains(&a) && !value {
                    return Ok(self.mk(pos, S::Empty));
                }
            }
            self.declare_lex(local, LexKind::Let, self.prev_end)?;
            out = S::ExportDefault(e);
        }
        if !matches!(out, S::Empty) {
            let e = Export::Local {
                local,
                name: n::DEFAULT,
            };
            self.add_export(e, pos)?;
        }
        Ok(self.mk(pos, out))
    }

    // ---- functions ----

    /// At `function` (after `async`).
    pub(crate) fn function(
        &mut self,
        start: u32,
        is_async: bool,
        statement: bool,
    ) -> PResult<Rc<Func>> {
        self.bump()?;
        let is_gen = self.eat(P::Star)?;
        let name = match self.tok.t {
            T::Name(_) if statement => Some(self.binding_name()?),
            T::Name(_) => {
                // An expression's name follows the function's own rules.
                let old = (self.f.is_async, self.f.is_gen, self.f.static_block);
                (self.f.is_async, self.f.is_gen, self.f.static_block) = (is_async, is_gen, false);
                let name = self.binding_name()?;
                (self.f.is_async, self.f.is_gen, self.f.static_block) = old;
                Some(name)
            }
            _ if statement => return self.unexpected(),
            _ => None,
        };
        self.function_rest(start, name, FnKind::Normal, is_async, is_gen)
    }

    /// Parameters and body.
    pub(crate) fn function_rest(
        &mut self,
        start: u32,
        name: Option<(Atom, u32)>,
        kind: FnKind,
        is_async: bool,
        is_gen: bool,
    ) -> PResult<Rc<Func>> {
        let ctx = FnCtx {
            strict: self.f.strict,
            is_async,
            is_gen,
            super_prop: kind != FnKind::Normal,
            super_call: kind == FnKind::DerivedCtor,
            new_target: true,
            can_return: true,
            in_params: true,
            ..Default::default()
        };
        let outer = std::mem::replace(&mut self.f, ctx);
        let marks = self.take_marks();
        let no_in = std::mem::replace(&mut self.no_in, false);
        if self.ts {
            self.ts_type_params()?;
        }
        self.want(P::LParen)?;
        self.push_block(BlockKind::Function);
        let (mut params, mut rest) = (Vec::new(), None);
        let mut props = Vec::new();
        while !self.is(P::RParen) {
            if self.ts && self.eat_word(n::THIS)? {
                if self.eat(P::Colon)? {
                    self.ts_type()?;
                }
                if !self.is(P::RParen) {
                    self.want(P::Comma)?;
                }
                continue;
            }
            if self.eat(P::Ellipsis)? {
                let p = self.binding_target()?;
                if self.ts && self.eat(P::Colon)? {
                    self.ts_type()?;
                }
                rest = Some(p);
                if !self.is(P::RParen) {
                    return self.err(
                        "Rest parameter must be last formal parameter",
                        self.tok.start,
                    );
                }
                break;
            }
            let own = self.ts && self.ts_modifiers()?.0;
            let p = self.binding_element()?;
            if own {
                pat_names(&p.pat, &mut props);
            }
            params.push(p);
            if !self.is(P::RParen) {
                self.want(P::Comma)?;
            }
        }
        self.bump()?;
        match kind {
            FnKind::Getter if !params.is_empty() || rest.is_some() => {
                return self.err("Getter must not have any formal parameters.", start)
            }
            FnKind::Setter if params.len() != 1 || rest.is_some() => {
                return self.err("Setter must have exactly one formal parameter.", start)
            }
            _ => {}
        }
        if self.ts && self.eat(P::Colon)? {
            self.ts_return_type()?;
        }
        self.f.in_params = false;
        let f = if self.ts && !self.is(P::LBrace) {
            // A signature without a body.
            self.semicolon()?;
            self.blocks.pop();
            self.empty_function(start)
        } else {
            let mut f = self.body(start, name, kind, params, rest, false)?;
            f.body
                .splice(0..0, props.iter().map(|(a, pos)| this_set(*a, *pos)));
            f
        };
        self.f = outer;
        self.put_marks(marks);
        self.no_in = no_in;
        Ok(Rc::new(f))
    }

    /// A function with nothing in it; an `end` of `u32::MAX` marks one that
    /// isn't there at all.
    pub(crate) fn empty_function(&mut self, start: u32) -> Func {
        Func {
            id: self.func_id(),
            name: None,
            kind: FnKind::Normal,
            is_async: false,
            is_gen: false,
            strict: self.f.strict,
            allow: self.f.allow(),
            simple: true,
            params: Vec::new(),
            rest: None,
            body: Vec::new(),
            vars: Vec::new(),
            hoisted: Vec::new(),
            scope: self.scope_id(),
            body_scope: Scope::default(),
            name_scope: self.scope_id(),
            start,
            end: u32::MAX,
            params_end: start,
            fields: Vec::new(),
        }
    }

    /// The body, in the context and block the parameters belong to.
    pub(crate) fn body(
        &mut self,
        start: u32,
        name: Option<(Atom, u32)>,
        kind: FnKind,
        params: Vec<PatElem>,
        rest: Option<Pat>,
        expression: bool,
    ) -> PResult<Func> {
        let plain_name = |p: &PatElem| p.init.is_none() && matches!(p.pat, Pat::Ident(..));
        let simple = rest.is_none() && params.iter().all(plain_name);
        let mut names = Vec::new();
        params.iter().for_each(|p| pat_names(&p.pat, &mut names));
        rest.iter().for_each(|r| pat_names(r, &mut names));
        self.f.params.extend(names.iter().map(|x| x.0));
        let was_strict = self.f.strict;
        let params_end = self.prev_end;
        let (body, end) = if expression {
            let pos = self.tok.start;
            let e = self.assign()?;
            (vec![self.mk(pos, S::Return(Some(e)))], self.prev_end)
        } else {
            self.want(P::LBrace)?;
            let b = self.directives_and_body(T::P(P::RBrace))?;
            (b, self.tok.end)
        };
        if self.f.directive && !simple {
            return self.err(
                "Illegal 'use strict' directive in function with non-simple parameter list",
                start,
            );
        }
        if self.f.strict && !was_strict {
            for (a, pos) in name.iter().chain(&names) {
                self.check_name(*a, *pos, true)?;
            }
        }
        if self.f.strict || !simple || kind != FnKind::Normal {
            let mut seen = QuickSet::default();
            for (a, pos) in &names {
                if !seen.insert(*a) {
                    return self.err("Duplicate parameter name not allowed in this context", *pos);
                }
            }
        }
        let body_scope = self.pop_function_block();
        let runs = params.iter().any(|p| p.init.is_some() || has_expr(&p.pat))
            || rest.as_ref().is_some_and(has_expr);
        // With expressions among the parameters, the body has names of its
        // own.
        let scope = if runs { self.scope_id() } else { body_scope.id };
        let f = Func {
            id: self.func_id(),
            name: name.map(|n| n.0),
            kind,
            is_async: self.f.is_async,
            is_gen: self.f.is_gen,
            strict: self.f.strict,
            allow: self.f.allow(),
            simple,
            params,
            rest,
            body,
            vars: std::mem::take(&mut self.f.vars),
            hoisted: std::mem::take(&mut self.f.hoisted),
            scope,
            body_scope,
            name_scope: self.scope_id(),
            start,
            end,
            params_end,
            fields: Vec::new(),
        };
        if !expression {
            self.f.strict = was_strict;
            self.bump()?;
        }
        Ok(f)
    }

    /// After the parameters of an arrow function, at `=>`.
    pub(crate) fn arrow(
        &mut self,
        start: u32,
        params: Vec<PatElem>,
        rest: Option<Pat>,
        is_async: bool,
    ) -> PResult<Expr> {
        if self.tok.nl {
            return self.unexpected();
        }
        let ctx = FnCtx {
            strict: self.f.strict,
            is_async,
            super_prop: self.f.super_prop,
            super_call: self.f.super_call,
            new_target: self.f.new_target,
            no_arguments: self.f.no_arguments,
            can_return: true,
            ..Default::default()
        };
        let mut names = Vec::new();
        params.iter().for_each(|p| pat_names(&p.pat, &mut names));
        rest.iter().for_each(|r| pat_names(r, &mut names));
        // Its parameters follow the rules of what is around, and its own.
        for (a, pos) in &names {
            self.check_name(*a, *pos, true)?;
        }
        let outer = std::mem::replace(&mut self.f, ctx);
        for (a, pos) in &names {
            self.check_name(*a, *pos, true)?;
        }
        self.push_block(BlockKind::Function);
        self.want(P::Arrow)?;
        let marks = self.take_marks();
        let expression = !self.is(P::LBrace);
        let no_in = self.no_in;
        self.no_in &= expression;
        let f = self.body(start, None, FnKind::Arrow, params, rest, expression)?;
        self.no_in = no_in;
        self.put_marks(marks);
        if let Some((_, p)) = names.iter().find(|x| x.0 == n::AWAIT) {
            self.await_pos.get_or_insert(*p);
        }
        self.f = outer;
        Ok(Expr {
            pos: start,
            e: E::Function(Rc::new(f)),
        })
    }

    // ---- patterns ----

    pub(crate) fn binding_element(&mut self) -> PResult<PatElem> {
        let pat = self.binding_target()?;
        if self.ts {
            self.eat(P::Question)?;
            if self.eat(P::Colon)? {
                self.ts_type()?;
            }
        }
        let init = self.binding_default()?;
        Ok(PatElem { pat, init })
    }

    fn binding_default(&mut self) -> PResult<Option<Expr>> {
        if !self.eat(P::Assign)? {
            return Ok(None);
        }
        let old = std::mem::replace(&mut self.no_in, false);
        let e = self.assign()?;
        self.no_in = old;
        Ok(Some(e))
    }

    fn inner_element(&mut self) -> PResult<PatElem> {
        let pat = self.binding_target()?;
        let init = self.binding_default()?;
        Ok(PatElem { pat, init })
    }

    pub(crate) fn binding_target(&mut self) -> PResult<Pat> {
        self.deep()?;
        let pos = self.tok.start;
        if self.eat(P::LBracket)? {
            let mut items = Vec::new();
            let mut rest = None;
            while !self.is(P::RBracket) {
                if self.eat(P::Comma)? {
                    items.push(None);
                    continue;
                }
                if self.eat(P::Ellipsis)? {
                    rest = Some(Box::new(self.binding_target()?));
                    break;
                }
                items.push(Some(self.inner_element()?));
                if !self.is(P::RBracket) {
                    self.want(P::Comma)?;
                }
            }
            self.want(P::RBracket)?;
            return Ok(Pat::Array(items, rest, pos));
        }
        if self.eat(P::LBrace)? {
            let mut props = Vec::new();
            let mut rest = None;
            while !self.is(P::RBrace) {
                if self.eat(P::Ellipsis)? {
                    let (a, p) = self.binding_name()?;
                    rest = Some(Box::new(Pat::Ident(a, p)));
                    break;
                }
                let at = self.tok.clone();
                let key = self.prop_name()?;
                if matches!(key, PropName::Private(_)) {
                    return self.unexpected_token(&at);
                }
                if self.eat(P::Colon)? {
                    let v = self.inner_element()?;
                    props.push((key, v));
                } else {
                    let T::Name(a) = at.t else {
                        return self.unexpected();
                    };
                    self.check_name(a, at.start, true)?;
                    let init = self.binding_default()?;
                    let pat = Pat::Ident(a, at.start);
                    props.push((key, PatElem { pat, init }));
                }
                if !self.is(P::RBrace) {
                    self.want(P::Comma)?;
                }
            }
            self.want(P::RBrace)?;
            return Ok(Pat::Object(props, rest, pos));
        }
        let (a, p) = self.binding_name()?;
        Ok(Pat::Ident(a, p))
    }

    /// Whether something may be assigned to `e`, and as what.
    pub(crate) fn to_pattern(&self, e: Expr, message: &str) -> PResult<Pat> {
        self.deep()?;
        let pos = e.pos;
        match e.e {
            E::Ident(a) => {
                self.check_name(a, pos, true)?;
                Ok(Pat::Ident(a, pos))
            }
            E::Member(_, _, false)
            | E::Index(_, _, false)
            | E::Private(_, _, false)
            | E::SuperMember(_)
            | E::SuperIndex(_) => Ok(Pat::Target(e)),
            // `(f) = …`: like `f = …`, but gives no name.
            E::Paren(ref i) if matches!(i.e, E::Ident(_)) => {
                self.to_pattern((**i).clone(), message)?;
                Ok(Pat::Target(e))
            }
            E::Paren(inner) => match inner.e {
                E::Object(_) | E::Array(_) | E::Assign(..) => self.err(message, pos),
                _ => self.to_pattern(*inner, message),
            },
            E::Array(items) => {
                let mut out = Vec::new();
                let mut rest = None;
                let count = items.len();
                for (i, it) in items.into_iter().enumerate() {
                    match it {
                        Item::Hole => out.push(None),
                        Item::One(e) => out.push(Some(self.to_element(e, message)?)),
                        Item::Spread(e) => {
                            if i + 1 != count {
                                return self.err("Rest element must be last element", e.pos);
                            }
                            rest = Some(Box::new(self.to_rest(e, message)?));
                        }
                    }
                }
                Ok(Pat::Array(out, rest, pos))
            }
            E::Object(props) => {
                let mut out = Vec::new();
                let mut rest = None;
                let count = props.len();
                for (i, p) in props.into_iter().enumerate() {
                    let short = |a: Atom, pos: u32| {
                        self.to_pattern(
                            Expr {
                                pos,
                                e: E::Ident(a),
                            },
                            message,
                        )
                    };
                    match p {
                        Prop::KeyValue(k, v) => out.push((k, self.to_element(v, message)?)),
                        Prop::Proto(v) => {
                            out.push((PropName::Name(n::PROTO), self.to_element(v, message)?))
                        }
                        Prop::Shorthand(a, pos) => {
                            let pat = short(a, pos)?;
                            out.push((PropName::Name(a), PatElem { pat, init: None }));
                        }
                        Prop::CoverInit(a, init, pos) => {
                            let pat = short(a, pos)?;
                            let init = Some(init);
                            out.push((PropName::Name(a), PatElem { pat, init }));
                        }
                        Prop::Spread(e) => {
                            let at = e.pos;
                            if i + 1 != count {
                                return self.err("Rest element must be last element", at);
                            }
                            let p = self.to_rest(e, message)?;
                            if matches!(p, Pat::Array(..) | Pat::Object(..)) {
                                return self.err("`...` must be followed by an assignable reference in assignment contexts", at);
                            }
                            rest = Some(Box::new(p));
                        }
                        _ => return self.err("Invalid destructuring assignment target", pos),
                    }
                }
                Ok(Pat::Object(out, rest, pos))
            }
            _ => self.err(message, pos),
        }
    }

    fn to_rest(&self, e: Expr, message: &str) -> PResult<Pat> {
        self.to_pattern(e, message)
    }

    pub(crate) fn to_element(&self, e: Expr, message: &str) -> PResult<PatElem> {
        if let E::Assign(AssignOp::Plain, p, v) = e.e {
            return Ok(PatElem {
                pat: *p,
                init: Some(*v),
            });
        }
        let message = if message == ARROW_PARAMS {
            message
        } else {
            "Invalid destructuring assignment target"
        };
        Ok(PatElem {
            pat: self.to_pattern(e, message)?,
            init: None,
        })
    }

    /// An arrow function's parameter must be a name or a pattern of names.
    pub(crate) fn to_param(&self, e: Expr) -> PResult<PatElem> {
        let paren = matches!(e.e, E::Paren(_));
        let pos = e.pos;
        let p = self.to_element(e, ARROW_PARAMS)?;
        if paren || !only_names(&p.pat) {
            return self.err(ARROW_PARAMS, pos);
        }
        Ok(p)
    }
}

pub(crate) const ARROW_PARAMS: &str = "Malformed arrow function parameter list";

/// `this.a = a`, for TypeScript's `constructor(private a)`.
fn this_set(a: Atom, pos: u32) -> Stmt {
    let mk = |e: E| Expr { pos, e };
    let target = mk(E::Member(Box::new(mk(E::This)), a, false));
    let e = E::Assign(
        AssignOp::Plain,
        Box::new(Pat::Target(target)),
        Box::new(mk(E::Ident(a))),
    );
    Stmt {
        pos,
        s: S::Expr(mk(e)),
    }
}

/// Every name a pattern declares.
pub fn pat_names(p: &Pat, out: &mut Vec<(Atom, u32)>) {
    match p {
        Pat::Ident(a, pos) => out.push((*a, *pos)),
        Pat::Target(_) => {}
        Pat::Array(items, rest, _) => {
            items.iter().flatten().for_each(|e| pat_names(&e.pat, out));
            rest.iter().for_each(|r| pat_names(r, out));
        }
        Pat::Object(props, rest, _) => {
            props.iter().for_each(|(_, e)| pat_names(&e.pat, out));
            rest.iter().for_each(|r| pat_names(r, out));
        }
    }
}

fn only_names(p: &Pat) -> bool {
    match p {
        Pat::Ident(..) => true,
        Pat::Target(_) => false,
        Pat::Array(items, rest, _) => {
            items.iter().flatten().all(|e| only_names(&e.pat))
                && rest.as_ref().is_none_or(|r| only_names(r))
        }
        Pat::Object(props, rest, _) => {
            props.iter().all(|(_, e)| only_names(&e.pat))
                && rest.as_ref().is_none_or(|r| only_names(r))
        }
    }
}

/// Whether a pattern runs code: defaults or computed names.
fn has_expr(p: &Pat) -> bool {
    let elem = |e: &PatElem| e.init.is_some() || has_expr(&e.pat);
    match p {
        Pat::Ident(..) => false,
        Pat::Target(_) => true,
        Pat::Array(items, rest, _) => {
            items.iter().flatten().any(elem) || rest.as_ref().is_some_and(|r| has_expr(r))
        }
        Pat::Object(props, rest, _) => {
            props
                .iter()
                .any(|(k, e)| matches!(k, PropName::Computed(_)) || elem(e))
                || rest.as_ref().is_some_and(|r| has_expr(r))
        }
    }
}
