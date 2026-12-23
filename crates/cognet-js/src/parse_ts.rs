//! TypeScript: types are read and left out, so that TypeScript files run as
//! they are. Nothing is checked. Enums and namespaces become objects.

use crate::ast::*;
use crate::lexer::{P, T};
use crate::names as n;
use crate::parser::*;
use crate::string::{Atom, JsStr};
use std::rc::Rc;

/// A namespace whose body is being read.
pub(crate) struct Space {
    name: Atom,
    path: Vec<Atom>,
    /// Exported functions: those exist from the start.
    functions: Vec<(Atom, u32)>,
}

impl Parser<'_> {
    fn is_text(&self, s: &str) -> bool {
        !self.tok.odd && matches!(self.tok.t, T::Name(a) if self.atoms.str(a).eq_str(s))
    }

    /// `>`, which may be the first character of `>>` or `>=`.
    fn close_angle(&mut self) -> PResult<()> {
        if self.eat(P::Gt)? {
            return Ok(());
        }
        if let T::P(P::Shr | P::UShr | P::Ge | P::ShrEq | P::UShrEq) = self.tok.t {
            self.lx.pos = self.tok.start as usize + 1;
            self.tok = self.lx.next(self.atoms)?;
            return Ok(());
        }
        self.unexpected()
    }

    /// Skip a bracket and everything up to the one that closes it.
    pub(crate) fn ts_skip_group(&mut self) -> PResult<()> {
        self.deep()?;
        self.bump()?;
        loop {
            match &self.tok.t {
                T::P(P::LBrace | P::LParen | P::LBracket) => self.ts_skip_group()?,
                T::P(P::RBrace | P::RParen | P::RBracket) => {
                    self.bump()?;
                    return Ok(());
                }
                T::Template(..) => self.skip_template()?,
                T::Eof => return self.unexpected(),
                _ => {
                    self.bump()?;
                }
            }
        }
    }

    fn skip_template(&mut self) -> PResult<()> {
        while let T::Template(_, _, last) = self.tok.t {
            self.bump()?;
            if last {
                break;
            }
            self.ts_type()?;
            if !self.is(P::RBrace) {
                return self.unexpected();
            }
            self.lx.pos = self.tok.start as usize + 1;
            self.tok.t = self.lx.template()?;
        }
        Ok(())
    }

    pub(crate) fn ts_type_params(&mut self) -> PResult<()> {
        if !self.eat(P::Lt)? {
            return Ok(());
        }
        while !self.is(P::Gt) {
            while matches!(self.tok.t, T::Name(a) if a != n::EXTENDS) {
                self.bump()?;
            }
            if self.eat_word(n::EXTENDS)? {
                self.ts_type()?;
            }
            if self.eat(P::Assign)? {
                self.ts_type()?;
            }
            if !self.eat(P::Comma)? {
                break;
            }
        }
        self.close_angle()
    }

    pub(crate) fn ts_type_args(&mut self) -> PResult<()> {
        self.want(P::Lt)?;
        loop {
            self.ts_type()?;
            if !self.eat(P::Comma)? {
                break;
            }
        }
        self.close_angle()
    }

    pub(crate) fn ts_return_type(&mut self) -> PResult<()> {
        self.ts_type()
    }

    pub(crate) fn ts_type(&mut self) -> PResult<()> {
        self.deep()?;
        if !self.eat(P::Pipe)? {
            self.eat(P::Amp)?;
        }
        loop {
            self.ts_postfix()?;
            if !self.eat(P::Pipe)? && !self.eat(P::Amp)? {
                break;
            }
        }
        if self.is_word(n::EXTENDS) && !self.tok.nl {
            self.bump()?;
            self.ts_type()?;
            if self.eat(P::Question)? {
                self.ts_type()?;
                self.want(P::Colon)?;
                self.ts_type()?;
            }
        }
        Ok(())
    }

    fn ts_postfix(&mut self) -> PResult<()> {
        self.ts_primary()?;
        while self.is(P::LBracket) && !self.tok.nl {
            self.ts_skip_group()?;
        }
        Ok(())
    }

    fn ts_primary(&mut self) -> PResult<()> {
        match self.tok.t {
            T::P(P::LBrace | P::LBracket) => self.ts_skip_group(),
            T::P(P::LParen) => {
                let function = self.is_function_type()?;
                self.ts_skip_group()?;
                if function {
                    self.want(P::Arrow)?;
                    self.ts_type()?;
                }
                Ok(())
            }
            T::P(P::Lt) => {
                self.ts_type_params()?;
                self.ts_primary()
            }
            T::P(P::Minus) => {
                self.bump()?;
                self.bump()?;
                Ok(())
            }
            T::Str(_) | T::Num(_) | T::Big(_) => {
                self.bump()?;
                Ok(())
            }
            T::Template(..) => self.skip_template(),
            T::Name(n::NEW) => {
                self.bump()?;
                self.ts_primary()
            }
            T::Name(n::TYPEOF) => {
                self.bump()?;
                self.ts_primary()
            }
            T::Name(n::IMPORT) => {
                self.bump()?;
                self.ts_skip_group()?;
                self.ts_name_rest()
            }
            T::Name(a) => {
                let s = self.atoms.str(a).to_rust();
                let first = self.bump()?;
                let prefix = matches!(
                    s.as_str(),
                    "keyof" | "unique" | "readonly" | "infer" | "asserts" | "abstract"
                );
                let more = !self.tok.nl
                    && match self.tok.t {
                        T::Name(b) => {
                            b != n::EXTENDS
                                && !["is", "as", "satisfies"]
                                    .iter()
                                    .any(|w| self.atoms.str(b).eq_str(w))
                        }
                        T::P(P::LBrace | P::LBracket | P::LParen) | T::Str(_) => true,
                        _ => false,
                    };
                if prefix && more && !first.odd {
                    return self.ts_postfix();
                }
                if self.is_text("is") && !self.tok.nl {
                    self.bump()?;
                    return self.ts_type();
                }
                self.ts_name_rest()
            }
            _ => self.unexpected(),
        }
    }

    /// Whether the parameters of a function type begin here, and not a type in
    /// parentheses.
    fn is_function_type(&mut self) -> PResult<bool> {
        let at = self.save();
        self.bump()?;
        let yes = match self.tok.t {
            T::P(P::RParen | P::Ellipsis) => true,
            T::Name(_) | T::P(P::LBrace | P::LBracket) => {
                if let T::Name(_) = self.tok.t {
                    self.bump()?;
                } else {
                    self.ts_skip_group()?;
                }
                match self.tok.t {
                    T::P(P::Colon | P::Comma | P::Question | P::Assign) => true,
                    T::P(P::RParen) => {
                        self.bump()?;
                        self.is(P::Arrow)
                    }
                    _ => false,
                }
            }
            _ => false,
        };
        self.load(at);
        Ok(yes)
    }

    /// `.b.c<T>`
    fn ts_name_rest(&mut self) -> PResult<()> {
        while self.eat(P::Dot)? {
            self.bump()?;
        }
        if self.is(P::Lt) && !self.tok.nl {
            self.ts_type_args()?;
        }
        Ok(())
    }

    /// `x as T`, `x satisfies T`.
    pub(crate) fn ts_as(&mut self) -> PResult<bool> {
        if self.tok.nl || !(self.is_word(n::AS) || self.is_text("satisfies")) {
            return Ok(false);
        }
        self.bump()?;
        if !self.eat_word(n::CONST)? {
            self.ts_type()?;
        }
        Ok(true)
    }

    /// `<T>` between a function and its arguments.
    pub(crate) fn ts_call_types(&mut self) -> bool {
        if !self.is(P::Lt) {
            return false;
        }
        self.attempt(|p| {
            p.ts_type_args()?;
            let ok = match p.tok.t {
                T::P(q) => !matches!(
                    q,
                    P::Lt
                        | P::Gt
                        | P::Plus
                        | P::Minus
                        | P::LBrace
                        | P::LBracket
                        | P::Bang
                        | P::Tilde
                ),
                T::Template(..) | T::Eof => true,
                _ => p.tok.nl,
            };
            if ok {
                Ok(())
            } else {
                p.unexpected()
            }
        })
        .is_some()
    }

    /// An arrow function with types, if one begins here.
    pub(crate) fn ts_arrow(&mut self, pos: u32, is_async: bool) -> PResult<Option<Expr>> {
        let at = self.tok.start;
        if self.not_arrow.contains(&at) {
            return Ok(None);
        }
        let head = self.attempt(|p| {
            p.ts_type_params()?;
            p.want(P::LParen)?;
            let (mut params, mut rest) = (Vec::new(), None);
            while !p.is(P::RParen) {
                if p.eat(P::Ellipsis)? {
                    let r = p.binding_target()?;
                    if p.eat(P::Colon)? {
                        p.ts_type()?;
                    }
                    rest = Some(r);
                    break;
                }
                params.push(p.binding_element()?);
                if !p.is(P::RParen) {
                    p.want(P::Comma)?;
                }
            }
            p.want(P::RParen)?;
            let typed = p.eat(P::Colon)?;
            if typed {
                p.ts_return_type()?;
            }
            if !p.is(P::Arrow) || p.tok.nl {
                return p.unexpected();
            }
            if typed && p.ts_in_yes {
                // `a ? (b) : c => d` is no arrow function `(b): c => d`.
                let e = p.arrow(pos, params, rest, is_async)?;
                if !p.is(P::Colon) {
                    return p.unexpected();
                }
                return Ok(Err(e));
            }
            Ok(Ok((params, rest)))
        });
        match head {
            Some(Ok((params, rest))) => Ok(Some(self.arrow(pos, params, rest, is_async)?)),
            Some(Err(e)) => Ok(Some(e)),
            None => {
                self.not_arrow.insert(at);
                Ok(None)
            }
        }
    }

    /// `private`, `readonly` and so on before a parameter or member. Says
    /// whether there were any, and whether what follows exists only for the
    /// type checker.
    pub(crate) fn ts_modifiers(&mut self) -> PResult<(bool, bool)> {
        let (mut any, mut absent) = (false, false);
        loop {
            let T::Name(a) = self.tok.t else {
                return Ok((any, absent));
            };
            let s = self.atoms.str(a).to_rust();
            let gone = matches!(s.as_str(), "declare" | "abstract");
            let known = matches!(
                s.as_str(),
                "public" | "private" | "protected" | "readonly" | "override"
            );
            if !(gone || known) || !self.modifies()? {
                return Ok((any, absent));
            }
            self.bump()?;
            any |= known && s != "override";
            absent |= gone;
        }
    }

    /// `[key: string]: T` in a class.
    pub(crate) fn ts_index_signature(&mut self) -> PResult<bool> {
        if !self.is(P::LBracket) {
            return Ok(false);
        }
        let found = self.attempt(|p| {
            p.bump()?;
            p.bump()?;
            p.want(P::Colon)?;
            p.ts_type()?;
            p.want(P::RBracket)?;
            p.want(P::Colon)?;
            p.ts_type()?;
            p.semicolon()
        });
        Ok(found.is_some())
    }

    /// Skip a declaration that ends with a line or a semicolon, or with the
    /// brace that closes it.
    fn skip_declaration(&mut self) -> PResult<()> {
        loop {
            match self.tok.t {
                T::P(P::LBrace) => {
                    self.ts_skip_group()?;
                    if !self.is(P::Pipe) && !self.is(P::Amp) {
                        self.eat(P::Semi)?;
                        return Ok(());
                    }
                }
                T::P(P::LParen | P::LBracket) => self.ts_skip_group()?,
                T::P(P::Semi) => {
                    self.bump()?;
                    return Ok(());
                }
                T::P(P::RBrace) | T::Eof => return Ok(()),
                _ => {
                    self.bump()?;
                }
            }
            if self.tok.nl && matches!(self.tok.t, T::Name(_) | T::Eof) {
                return Ok(());
            }
        }
    }

    /// The next name is one of a type.
    fn type_name(&mut self) {
        if let T::Name(a) = self.tok.t {
            self.type_names.insert(a);
        }
    }

    /// After `declare`: what follows is only for the type checker.
    fn ts_declare(&mut self) -> PResult<()> {
        if self.is_text("abstract") || self.is_word(n::ASYNC) {
            self.bump()?;
        }
        let T::Name(a) = self.tok.t else {
            return self.unexpected();
        };
        let word = self.atoms.str(a).to_rust();
        match word.as_str() {
            "function" => {
                self.bump()?;
                self.eat(P::Star)?;
                if !self.is(P::LParen) {
                    self.bump()?;
                }
                self.ts_type_params()?;
                self.ts_skip_group()?;
                if self.eat(P::Colon)? {
                    self.ts_return_type()?;
                }
                self.semicolon()
            }
            "var" | "let" | "const" if self.peek()?.t != T::Name(n::ENUM) => {
                self.bump()?;
                loop {
                    match self.tok.t {
                        T::P(P::LBrace | P::LBracket) => self.ts_skip_group()?,
                        _ => {
                            self.bump()?;
                        }
                    }
                    if self.eat(P::Colon)? {
                        self.ts_type()?;
                    }
                    if self.eat(P::Assign)? {
                        self.assign()?;
                    }
                    if !self.eat(P::Comma)? {
                        return self.semicolon();
                    }
                }
            }
            "class" | "interface" => {
                self.bump()?;
                if !self.is(P::LBrace) && !self.is_word(n::EXTENDS) {
                    self.bump()?;
                }
                self.ts_type_params()?;
                while self.is_word(n::EXTENDS) || self.is_word(n::IMPLEMENTS) || self.is(P::Comma) {
                    self.bump()?;
                    self.ts_type()?;
                }
                self.ts_skip_group()
            }
            "type" => {
                self.bump()?;
                self.bump()?;
                self.ts_type_params()?;
                self.want(P::Assign)?;
                self.ts_type()?;
                self.semicolon()
            }
            _ => self.skip_declaration(),
        }
    }

    pub(crate) fn ts_statement(&mut self, list: bool) -> PResult<Option<Stmt>> {
        let pos = self.tok.start;
        let T::Name(a) = self.tok.t else {
            return Ok(None);
        };
        let word = self.atoms.str(a).to_rust();
        let known = matches!(
            word.as_str(),
            "interface" | "type" | "declare" | "abstract" | "enum" | "namespace" | "module"
        );
        if !known {
            return Ok(None);
        }
        let next = self.peek()?;
        let named = matches!(next.t, T::Name(_)) && !next.nl;
        let empty = Ok(Some(Stmt { pos, s: S::Empty }));
        match word.as_str() {
            "enum" if named => self.ts_enum(pos).map(Some),
            "interface" if named => {
                self.bump()?;
                self.type_name();
                self.bump()?;
                self.ts_type_params()?;
                if self.eat_word(n::EXTENDS)? {
                    self.ts_type()?;
                    while self.eat(P::Comma)? {
                        self.ts_type()?;
                    }
                }
                self.ts_skip_group()?;
                empty
            }
            "type" if named => {
                self.bump()?;
                self.type_name();
                self.bump()?;
                self.ts_type_params()?;
                self.want(P::Assign)?;
                self.ts_type()?;
                self.semicolon()?;
                empty
            }
            "declare" if named => {
                self.bump()?;
                self.ts_declare()?;
                empty
            }
            "abstract" if next.t == T::Name(n::CLASS) => {
                self.bump()?;
                self.statement(list).map(Some)
            }
            "namespace" | "module" if named => {
                self.bump()?;
                self.ts_namespace(pos).map(Some)
            }
            // Only types are in it.
            "module" if matches!(next.t, T::Str(_)) && !next.nl => {
                self.bump()?;
                self.bump()?;
                self.skip_declaration()?;
                empty
            }
            _ => Ok(None),
        }
    }

    /// After `export`.
    pub(crate) fn ts_export(&mut self, pos: u32) -> PResult<Option<Stmt>> {
        let next = self.peek()?;
        let constant = self.is_word(n::CONST) && next.t == T::Name(n::ENUM);
        if constant || self.is_word(n::ENUM) {
            if constant {
                self.bump()?;
            }
            let s = self.ts_enum(pos)?;
            if let S::Decl(_, d) = &s.s {
                if let Pat::Ident(a, _) = d[0].0 {
                    self.add_export(Export::Local { local: a, name: a }, pos)?;
                }
            }
            return Ok(Some(s));
        }
        if self.is_text("abstract") && next.t == T::Name(n::CLASS) {
            self.bump()?;
            return Ok(None);
        }
        let named = matches!(next.t, T::Name(_)) && !next.nl;
        if named && (self.is_text("namespace") || self.is_text("module")) {
            self.bump()?;
            let T::Name(name) = self.tok.t else {
                return self.unexpected();
            };
            let s = self.ts_namespace(pos)?;
            if !matches!(s.s, S::Empty) && !self.exported.contains(&name) {
                self.add_export(Export::Local { local: name, name }, pos)?;
            }
            return Ok(Some(s));
        }
        // `export as namespace Name` is about scripts.
        if self.is_word(n::AS) && named {
            self.skip_declaration()?;
            return Ok(Some(Stmt { pos, s: S::Empty }));
        }
        if self.is(P::Assign) {
            return self.err("'export =' is for CommonJS; use 'export default'", pos);
        }
        if self.is_word(n::IMPORT) {
            self.bump()?;
            self.type_only()?;
            let (name, e) = self.ts_alias()?;
            let s = self.ts_alias_statement(pos, name, e)?;
            self.add_export(Export::Local { local: name, name }, pos)?;
            return Ok(Some(s));
        }
        if self.is_text("type") && matches!(next.t, T::P(P::LBrace | P::Star)) {
            self.bump()?;
            while !matches!(self.tok.t, T::P(P::Semi) | T::Eof) {
                if self.is(P::LBrace) {
                    self.ts_skip_group()?;
                } else {
                    self.bump()?;
                }
                if self.tok.nl && !self.is_word(n::FROM) {
                    break;
                }
            }
            self.eat(P::Semi)?;
            return Ok(Some(Stmt { pos, s: S::Empty }));
        }
        if self.is_text("interface") || self.is_text("type") || self.is_text("declare") {
            return self.ts_statement(true);
        }
        if self.is_word(n::DEFAULT) && next.t != T::P(P::LParen) {
            let at = self.save();
            self.bump()?;
            let empty = Ok(Some(Stmt { pos, s: S::Empty }));
            let then = self.peek()?;
            if self.is_text("interface") && matches!(then.t, T::Name(_)) && !then.nl {
                self.ts_statement(true)?;
                return empty;
            }
            if self.is_text("abstract") && then.t == T::Name(n::CLASS) {
                self.bump()?;
                return self.export_default(pos).map(Some);
            }
            self.load(at);
        }
        Ok(None)
    }

    // ---- namespaces ----

    /// After `namespace`: `A.B { … }` becomes
    /// `(function (A) { … })(A || (A = {}))`.
    fn ts_namespace(&mut self, pos: u32) -> PResult<Stmt> {
        let (name, at) = self.binding_name()?;
        self.ts_space(pos, name, at, false)
    }

    /// `inner`: it is an exported part of the namespace around it.
    fn ts_space(&mut self, pos: u32, name: Atom, at: u32, inner: bool) -> PResult<Stmt> {
        self.deep()?;
        let nothing = Stmt { pos, s: S::Empty };
        let exported = std::mem::take(&mut self.exporting) || inner;
        let mut path = match self.spaces.last() {
            Some(s) if self.f.space => s.path.clone(),
            _ => Vec::new(),
        };
        path.push(name);
        let ctx = FnCtx {
            strict: self.f.strict,
            space: true,
            ..Default::default()
        };
        let outer = std::mem::replace(&mut self.f, ctx);
        let marks = self.take_marks();
        self.push_block(BlockKind::Function);
        // Something in it may have the same name.
        let own = self.hidden("space");
        self.f.params.insert(own);
        self.push_block(BlockKind::Plain);
        self.spaces.push(Space {
            name: own,
            path: path.clone(),
            functions: Vec::new(),
        });
        let start = self.tok.start;
        let mut body = Vec::new();
        if self.eat(P::Dot)? {
            let (n, at) = self.binding_name()?;
            let s = self.ts_space(pos, n, at, true)?;
            if !matches!(s.s, S::Empty) {
                self.space_export(n);
            }
            body.push(s);
        } else {
            self.want(P::LBrace)?;
            while !self.is(P::RBrace) {
                body.push(self.statement(true)?);
            }
        }
        let space = self.spaces.pop().expect("a namespace");
        let end = self.tok.end;
        let set = |(a, pos): &(Atom, u32)| set_member(own, *a, ident(*a, *pos));
        body.splice(0..0, space.functions.iter().map(set));
        let scope = self.pop_block();
        let empty = body.iter().all(|s| matches!(s.s, S::Empty));
        let names = self.space_names.get(&path).cloned().unwrap_or_default();
        let id = self.scope_id();
        let hidden = self.hidden("space");
        let block = Stmt {
            pos,
            s: S::Block(scope, body),
        };
        let with = S::With(
            ident(own, at),
            Box::new(block),
            hidden,
            id,
            Some(names.into()),
        );
        let body_scope = self.pop_function_block();
        let mut f = self.empty_function(start);
        f.end = end;
        f.allow = Allow::default();
        f.params = vec![PatElem {
            pat: Pat::Ident(own, at),
            init: None,
        }];
        f.body = vec![Stmt { pos, s: with }];
        f.vars = std::mem::take(&mut self.f.vars);
        f.hoisted = std::mem::take(&mut self.f.hoisted);
        f.scope = body_scope.id;
        f.body_scope = body_scope;
        self.f = outer;
        self.put_marks(marks);
        // The parts of `A.B.C` share one pair of braces.
        if !inner {
            self.want(P::RBrace)?;
        }
        if empty {
            return Ok(nothing);
        }
        // It may add to a class, function, enum or import of the same name.
        let b = self.blocks.last().expect("a block");
        if !b.known.contains_key(&name) {
            self.declare_var(name, at)?;
        }
        let make = |to: Pat| Expr {
            pos: at,
            e: E::Assign(
                AssignOp::Plain,
                Box::new(to),
                Box::new(Expr {
                    pos: at,
                    e: E::Object(Vec::new()),
                }),
            ),
        };
        let or = |a: Expr, b: Expr| Expr {
            pos: at,
            e: E::Logical(LogOp::Or, Box::new(a), Box::new(b)),
        };
        let object = match self.spaces.last() {
            Some(s) if self.f.space && exported => {
                let part = member(s.name, name, at);
                let e = or(part.clone(), make(Pat::Target(part)));
                Expr {
                    pos: at,
                    e: E::Assign(AssignOp::Plain, Box::new(Pat::Ident(name, at)), Box::new(e)),
                }
            }
            _ => or(ident(name, at), make(Pat::Ident(name, at))),
        };
        let f = Expr {
            pos,
            e: E::Function(Rc::new(f)),
        };
        let e = E::Call(Box::new(f), vec![Item::One(object)], false);
        Ok(Stmt {
            pos,
            s: S::Expr(Expr { pos, e }),
        })
    }

    /// `a` is a property of the namespace whose body this is.
    fn space_export(&mut self, a: Atom) {
        if let Some(s) = self.spaces.last() {
            let all = self.space_names.entry(s.path.clone()).or_default();
            if !all.contains(&a) {
                all.push(a);
            }
        }
    }

    /// `export` in a namespace.
    pub(crate) fn ts_space_export(&mut self, pos: u32) -> PResult<Stmt> {
        self.bump()?;
        let space = self.spaces.last().map_or(n::EMPTY, |s| s.name);
        let next = self.peek()?;
        let constant = self.is_word(n::CONST) && next.t == T::Name(n::ENUM);
        let kind = match self.tok.t {
            _ if constant => None,
            T::Name(n::VAR) => Some(DeclKind::Var),
            T::Name(n::LET) => Some(DeclKind::Let),
            T::Name(n::CONST) => Some(DeclKind::Const),
            _ => None,
        };
        if let Some(kind) = kind {
            self.bump()?;
            self.undeclared = true;
            let d = self.declarations(
                if kind == DeclKind::Const {
                    kind
                } else {
                    DeclKind::Var
                },
                false,
            )?;
            self.semicolon()?;
            let mut all = Vec::new();
            for (p, init) in d {
                let mut names = Vec::new();
                pat_names(&p, &mut names);
                names.iter().for_each(|(a, _)| self.space_export(*a));
                // One without a value keeps what an earlier part gave it.
                let v = init.unwrap_or_else(|| member(space, names[0].0, pos));
                let p = Box::new(to_members(p, space));
                all.push(Expr {
                    pos,
                    e: E::Assign(AssignOp::Plain, p, Box::new(v)),
                });
            }
            let e = E::Seq(all);
            return Ok(Stmt {
                pos,
                s: S::Expr(Expr { pos, e }),
            });
        }
        if self.is_word(n::IMPORT) {
            self.bump()?;
            self.type_only()?;
            let (name, e) = self.ts_alias()?;
            self.space_export(name);
            return Ok(set_member(space, name, e));
        }
        if self.is(P::LBrace) || self.is(P::Star) || self.is_word(n::DEFAULT) {
            return self.unexpected();
        }
        let was = std::mem::replace(&mut self.exporting, true);
        let s = self.statement(true);
        self.exporting = was;
        let s = s?;
        let name = match &s.s {
            S::Function(f, _) => {
                let a = f.name.expect("a name");
                self.space_export(a);
                self.spaces
                    .last_mut()
                    .expect("a namespace")
                    .functions
                    .push((a, pos));
                return Ok(s);
            }
            S::Class(c) => c.name.expect("a name"),
            S::Decl(_, d) => match d[0].0 {
                Pat::Ident(a, _) => a,
                _ => return Ok(s),
            },
            // An inner namespace, which did it itself.
            S::Expr(Expr {
                e: E::Call(_, args, _),
                ..
            }) => {
                if let Some(Item::One(Expr {
                    e: E::Assign(_, p, _),
                    ..
                })) = args.first()
                {
                    if let Pat::Ident(a, _) = **p {
                        self.space_export(a);
                    }
                }
                return Ok(s);
            }
            _ => return Ok(s),
        };
        self.space_export(name);
        let set = set_member(space, name, ident(name, pos));
        // Both, as one statement; its names stay where they are.
        Ok(Stmt {
            pos,
            s: S::Block(self.empty_scope(), vec![s, set]),
        })
    }

    fn empty_scope(&mut self) -> Scope {
        Scope {
            id: self.scope_id(),
            lex: Vec::new(),
        }
    }

    /// `a = B.c;` after `import`.
    pub(crate) fn ts_alias(&mut self) -> PResult<(Atom, Expr)> {
        let pos = self.tok.start;
        let (name, _) = self.binding_name()?;
        self.want(P::Assign)?;
        if self.is_text("require") && self.peek()?.t == T::P(P::LParen) {
            return self.err(
                "'import a = require()' is for CommonJS; use 'import a from'",
                pos,
            );
        }
        let at = self.tok.start;
        let (first, _) = self.binding_name()?;
        let mut e = ident(first, at);
        while self.eat(P::Dot)? {
            let at = self.tok.start;
            let T::Name(a) = self.bump()?.t else {
                return self.unexpected();
            };
            e = Expr {
                pos: at,
                e: E::Member(Box::new(e), a, false),
            };
        }
        self.semicolon()?;
        Ok((name, e))
    }

    pub(crate) fn ts_alias_statement(&mut self, pos: u32, name: Atom, e: Expr) -> PResult<Stmt> {
        self.declare_lex(name, LexKind::Const, self.prev_end)?;
        let scope = self.blocks.last().expect("a block").id;
        Ok(Stmt {
            pos,
            s: S::Alias(name, e, scope),
        })
    }

    /// `enum E { A, B = 5, C = "c" }` becomes an object.
    pub(crate) fn ts_enum(&mut self, pos: u32) -> PResult<Stmt> {
        self.bump()?;
        let (name, at) = self.binding_name()?;
        self.want(P::LBrace)?;
        let mut known: Vec<(Atom, E)> = Vec::new();
        let mut props = Vec::new();
        let mut next = Some(0.0);
        let mut computed = false;
        while !self.is(P::RBrace) {
            let here = self.tok.start;
            let key = match self.bump()?.t {
                T::Name(a) => a,
                T::Str(s) => self.atoms.intern(&s),
                _ => return self.err("Unexpected enum member", here),
            };
            let value = if self.eat(P::Assign)? {
                let e = self.assign()?;
                match fold(&e, name, &known) {
                    Some(v) => v,
                    None => {
                        computed = true;
                        members(e, name, &known).e
                    }
                }
            } else {
                match next {
                    Some(v) => E::Num(v),
                    None => return self.err("Enum member must have initializer.", here),
                }
            };
            next = match value {
                E::Num(v) => Some(v + 1.0),
                _ => None,
            };
            known.push((key, value.clone()));
            let here = |e: E| Expr { pos: here, e };
            props.push(Prop::KeyValue(PropName::Name(key), here(value.clone())));
            if let E::Num(v) = value {
                let s = JsStr::from(crate::conv::number_to_string(v));
                let back = match s.as_index() {
                    Some(i) => PropName::Index(i),
                    None => PropName::Name(self.atoms.intern(&s)),
                };
                let text = E::Str(self.atoms.str(key).clone());
                props.push(Prop::KeyValue(back, here(text)));
            }
            if !self.is(P::RBrace) {
                self.want(P::Comma)?;
            }
        }
        self.bump()?;
        // A second part, or one of a namespace, adds to what is there.
        let b = self.blocks.last().expect("a block");
        let again = self.f.var_set.contains(&name) || b.known.contains_key(&name);
        if !b.known.contains_key(&name) {
            self.declare_var(name, at)?;
        }
        let e = if again || computed {
            let own = || Box::new(ident(name, pos));
            let set = |to: Pat, v: Expr| Expr {
                pos: v.pos,
                e: E::Assign(AssignOp::Plain, Box::new(to), Box::new(v)),
            };
            let object = Expr {
                pos,
                e: E::Object(Vec::new()),
            };
            let old = Expr {
                pos,
                e: E::Logical(LogOp::Or, own(), Box::new(object)),
            };
            let mut all = vec![set(Pat::Ident(name, at), old)];
            for (key, value) in known {
                let text = matches!(value, E::Str(_));
                let e = Expr { pos, e: value };
                let e = set(Pat::Target(member(name, key, pos)), e);
                if text {
                    all.push(e);
                    continue;
                }
                let back = Expr {
                    pos,
                    e: E::Index(own(), Box::new(e), false),
                };
                let key = Expr {
                    pos,
                    e: E::Str(self.atoms.str(key).clone()),
                };
                all.push(set(Pat::Target(back), key));
            }
            all.push(*own());
            E::Seq(all)
        } else {
            E::Object(props)
        };
        let d = vec![(Pat::Ident(name, at), Some(Expr { pos, e }))];
        let s = S::Decl(DeclKind::Var, d);
        Ok(Stmt { pos, s })
    }
}

fn ident(a: Atom, pos: u32) -> Expr {
    Expr {
        pos,
        e: E::Ident(a),
    }
}

/// `o.a`
fn member(o: Atom, a: Atom, pos: u32) -> Expr {
    Expr {
        pos,
        e: E::Member(Box::new(ident(o, pos)), a, false),
    }
}

/// `o.a = v;`
fn set_member(o: Atom, a: Atom, v: Expr) -> Stmt {
    let pos = v.pos;
    let to = Box::new(Pat::Target(member(o, a, pos)));
    let e = E::Assign(AssignOp::Plain, to, Box::new(v));
    Stmt {
        pos,
        s: S::Expr(Expr { pos, e }),
    }
}

/// A pattern whose names are properties of `o`.
fn to_members(p: Pat, o: Atom) -> Pat {
    let elem = |e: PatElem| PatElem {
        pat: to_members(e.pat, o),
        init: e.init,
    };
    let rest = |r: Option<Box<Pat>>| r.map(|r| Box::new(to_members(*r, o)));
    match p {
        Pat::Ident(a, pos) => Pat::Target(member(o, a, pos)),
        Pat::Target(e) => Pat::Target(e),
        Pat::Array(all, r, pos) => {
            Pat::Array(all.into_iter().map(|e| e.map(elem)).collect(), rest(r), pos)
        }
        Pat::Object(all, r, pos) => Pat::Object(
            all.into_iter().map(|(k, e)| (k, elem(e))).collect(),
            rest(r),
            pos,
        ),
    }
}

/// An enum's members can use one another by name alone.
fn members(e: Expr, own: Atom, known: &[(Atom, E)]) -> Expr {
    let pos = e.pos;
    let go = |e: Ex| Box::new(members(*e, own, known));
    let item = |i: Item| match i {
        Item::One(e) => Item::One(members(e, own, known)),
        i => i,
    };
    let e = match e.e {
        E::Ident(a) if known.iter().any(|k| k.0 == a) => {
            E::Member(Box::new(ident(own, pos)), a, false)
        }
        E::Paren(e) => E::Paren(go(e)),
        E::Unary(o, e) => E::Unary(o, go(e)),
        E::Binary(o, a, b) => E::Binary(o, go(a), go(b)),
        E::Logical(o, a, b) => E::Logical(o, go(a), go(b)),
        E::Cond(a, b, c) => E::Cond(go(a), go(b), go(c)),
        E::Member(o, a, q) => E::Member(go(o), a, q),
        E::Index(o, i, q) => E::Index(go(o), go(i), q),
        E::Call(f, args, q) => E::Call(go(f), args.into_iter().map(item).collect(), q),
        E::Template(q, all) => {
            let all = all.into_iter().map(|e| members(e, own, known));
            E::Template(q, all.collect())
        }
        e => e,
    };
    Expr { pos, e }
}

/// The value of an enum member that is known when it is read.
fn fold(e: &Expr, own: Atom, known: &[(Atom, E)]) -> Option<E> {
    let member = |a: Atom| known.iter().find(|k| k.0 == a).map(|k| k.1.clone());
    let num = |e: &Expr| match fold(e, own, known) {
        Some(E::Num(v)) => Some(v),
        _ => None,
    };
    match &e.e {
        E::Num(v) => Some(E::Num(*v)),
        E::Str(s) => Some(E::Str(s.clone())),
        E::Paren(i) => fold(i, own, known),
        E::Ident(a) => member(*a),
        E::Member(o, a, _) if matches!(o.e, E::Ident(x) if x == own) => member(*a),
        E::Unary(op, v) => {
            let v = num(v)?;
            Some(E::Num(match op {
                UnOp::Neg => -v,
                UnOp::Plus => v,
                UnOp::BitNot => !(v as i32) as f64,
                _ => return None,
            }))
        }
        E::Binary(op, a, b) => {
            if let (BinOp::Add, Some(E::Str(x)), Some(E::Str(y))) =
                (op, fold(a, own, known), fold(b, own, known))
            {
                return Some(E::Str(JsStr::concat(&x, &y)));
            }
            let (a, b) = (num(a)?, num(b)?);
            let (x, y) = (a as i32, b as i32);
            Some(E::Num(match op {
                BinOp::Add => a + b,
                BinOp::Sub => a - b,
                BinOp::Mul => a * b,
                BinOp::Div => a / b,
                BinOp::Mod => a % b,
                BinOp::BitAnd => (x & y) as f64,
                BinOp::BitOr => (x | y) as f64,
                BinOp::BitXor => (x ^ y) as f64,
                BinOp::Shl => x.wrapping_shl(y as u32) as f64,
                BinOp::Shr => x.wrapping_shr(y as u32) as f64,
                BinOp::UShr => (x as u32).wrapping_shr(y as u32) as f64,
                _ => return None,
            }))
        }
        _ => None,
    }
}
