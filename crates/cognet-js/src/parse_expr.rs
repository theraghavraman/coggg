//! Reading expressions, objects and classes.

use crate::ast::*;
use crate::lexer::{Token, P, T};
use crate::names as n;
use crate::parser::*;
use crate::string::{Atom, JsStr};
use std::rc::Rc;

type Quasis = (Vec<Quasi>, Vec<Expr>);

/// What a class's body is collected into.
#[derive(Default)]
struct Parts {
    derived: bool,
    ctor: Option<Rc<Func>>,
    members: Vec<Member>,
    /// Private methods, which come before the fields.
    methods: Vec<Field>,
    fields: Vec<Field>,
    statics: Vec<Field>,
    hidden: Vec<Atom>,
}

impl Parser<'_> {
    pub fn expression(&mut self) -> PResult<Expr> {
        let old = std::mem::replace(&mut self.no_in, false);
        let outer = self.cover.take();
        let e = self.expression_cover()?;
        self.no_in = old;
        self.no_cover()?;
        self.cover = outer;
        Ok(e)
    }

    /// `{a = 1}` was read where it can't become a pattern any more.
    pub(crate) fn no_cover(&mut self) -> PResult<()> {
        match self.cover {
            Some(p) => self.err("Invalid shorthand property initializer", p),
            None => Ok(()),
        }
    }

    pub(crate) fn expression_cover(&mut self) -> PResult<Expr> {
        let e = self.assign_cover()?;
        if !self.is(P::Comma) {
            return Ok(e);
        }
        let pos = e.pos;
        let mut all = vec![e];
        while self.eat(P::Comma)? {
            all.push(self.assign_cover()?);
        }
        let e = E::Seq(all);
        Ok(Expr { pos, e })
    }

    pub(crate) fn assign(&mut self) -> PResult<Expr> {
        let outer = self.cover.take();
        let e = self.assign_cover()?;
        self.no_cover()?;
        self.cover = outer;
        Ok(e)
    }

    /// An expression that may still turn out to be a pattern: then
    /// `self.cover` says where it would be wrong as an expression.
    pub(crate) fn assign_cover(&mut self) -> PResult<Expr> {
        self.deep()?;
        let pos = self.tok.start;
        if self.is_word(n::YIELD) && self.f.is_gen {
            return self.yield_expression();
        }
        if self.ts && (self.is(P::LParen) || self.is(P::Lt)) {
            if let Some(e) = self.ts_arrow(pos, false)? {
                return Ok(e);
            }
        }
        let outer = self.cover.take();
        let left = self.conditional()?;
        let op = match self.tok.t {
            T::P(p) => match p {
                P::Assign => AssignOp::Plain,
                P::PlusEq => AssignOp::Bin(BinOp::Add),
                P::MinusEq => AssignOp::Bin(BinOp::Sub),
                P::StarEq => AssignOp::Bin(BinOp::Mul),
                P::SlashEq => AssignOp::Bin(BinOp::Div),
                P::PercentEq => AssignOp::Bin(BinOp::Mod),
                P::StarStarEq => AssignOp::Bin(BinOp::Exp),
                P::ShlEq => AssignOp::Bin(BinOp::Shl),
                P::ShrEq => AssignOp::Bin(BinOp::Shr),
                P::UShrEq => AssignOp::Bin(BinOp::UShr),
                P::AmpEq => AssignOp::Bin(BinOp::BitAnd),
                P::PipeEq => AssignOp::Bin(BinOp::BitOr),
                P::CaretEq => AssignOp::Bin(BinOp::BitXor),
                P::AndAndEq => AssignOp::Log(LogOp::And),
                P::OrOrEq => AssignOp::Log(LogOp::Or),
                P::QQEq => AssignOp::Log(LogOp::Nullish),
                _ => {
                    self.cover = outer.or(self.cover);
                    return Ok(left);
                }
            },
            _ => {
                self.cover = outer.or(self.cover);
                return Ok(left);
            }
        };
        if is_arrow(&left) {
            return self.unexpected();
        }
        let whole = matches!(left.e, E::Object(_) | E::Array(_));
        let pat = if op == AssignOp::Plain && whole {
            self.cover = None;
            self.to_pattern(left, "Invalid destructuring assignment target")?
        } else {
            self.no_cover()?;
            // Old code may "assign" to a call, which throws when it runs.
            let call = matches!(left.e, E::Call(..)) && !self.f.strict;
            if call && !matches!(op, AssignOp::Log(_)) {
                Pat::Target(left)
            } else if whole {
                return self.err("Invalid left-hand side in assignment", pos);
            } else {
                self.to_pattern(left, "Invalid left-hand side in assignment")?
            }
        };
        self.bump()?;
        let right = self.assign()?;
        self.cover = outer;
        let e = E::Assign(op, Box::new(pat), Box::new(right));
        Ok(Expr { pos, e })
    }

    fn yield_expression(&mut self) -> PResult<Expr> {
        let pos = self.tok.start;
        if self.f.in_params {
            return self.err("Yield expression not allowed in formal parameter", pos);
        }
        self.yield_pos.get_or_insert(pos);
        self.bump()?;
        let none = self.tok.nl
            || matches!(
                self.tok.t,
                T::P(P::RParen | P::RBracket | P::RBrace | P::Comma | P::Semi | P::Colon)
                    | T::Eof
                    | T::Name(n::IN | n::OF)
            );
        let e = if none {
            E::Yield(None)
        } else if self.eat(P::Star)? {
            E::YieldStar(Box::new(self.assign()?))
        } else {
            E::Yield(Some(Box::new(self.assign()?)))
        };
        Ok(Expr { pos, e })
    }

    fn conditional(&mut self) -> PResult<Expr> {
        let test = self.binary(0)?;
        if !self.is(P::Question) || is_arrow(&test) {
            return Ok(test);
        }
        self.no_cover()?;
        self.bump()?;
        let old = std::mem::replace(&mut self.no_in, false);
        let in_yes = std::mem::replace(&mut self.ts_in_yes, true);
        let yes = self.assign()?;
        self.ts_in_yes = in_yes;
        self.no_in = old;
        self.want(P::Colon)?;
        let no = self.assign()?;
        let pos = test.pos;
        let e = E::Cond(Box::new(test), Box::new(yes), Box::new(no));
        Ok(Expr { pos, e })
    }

    fn binary_op(&self) -> Option<(u8, Result<BinOp, LogOp>)> {
        use BinOp::*;
        Some(match self.tok.t {
            T::P(p) => match p {
                P::QQ => (1, Err(LogOp::Nullish)),
                P::OrOr => (2, Err(LogOp::Or)),
                P::AndAnd => (3, Err(LogOp::And)),
                P::Pipe => (4, Ok(BitOr)),
                P::Caret => (5, Ok(BitXor)),
                P::Amp => (6, Ok(BitAnd)),
                P::EqEq => (7, Ok(Eq)),
                P::NotEq => (7, Ok(Ne)),
                P::EqEqEq => (7, Ok(SEq)),
                P::NotEqEq => (7, Ok(SNe)),
                P::Lt => (8, Ok(Lt)),
                P::Gt => (8, Ok(Gt)),
                P::Le => (8, Ok(Le)),
                P::Ge => (8, Ok(Ge)),
                P::Shl => (9, Ok(Shl)),
                P::Shr => (9, Ok(Shr)),
                P::UShr => (9, Ok(UShr)),
                P::Plus => (10, Ok(Add)),
                P::Minus => (10, Ok(Sub)),
                P::Star => (11, Ok(Mul)),
                P::Slash => (11, Ok(Div)),
                P::Percent => (11, Ok(Mod)),
                P::StarStar => (12, Ok(Exp)),
                _ => return None,
            },
            T::Name(n::INSTANCEOF) if !self.tok.odd => (8, Ok(InstanceOf)),
            T::Name(n::IN) if !self.no_in && !self.tok.odd => (8, Ok(In)),
            _ => return None,
        })
    }

    /// Operators that bind tighter than `min`.
    fn binary(&mut self, min: u8) -> PResult<Expr> {
        let pos = self.tok.start;
        let mut left = if let T::Private(a) = self.tok.t {
            // `#x in object`
            self.bump()?;
            if !self.is_word(n::IN) || self.no_in || min >= 8 {
                return self.unexpected();
            }
            self.use_private(a, pos)?;
            self.bump()?;
            let right = self.binary(8)?;
            if is_arrow(&right) {
                return self.err(ARROW_PARAMS, right.pos);
            }
            let e = E::PrivateIn(a, Box::new(right));
            Expr { pos, e }
        } else {
            self.unary()?
        };
        if is_arrow(&left) {
            return Ok(left);
        }
        let mut length = 0;
        loop {
            if self.ts && min < 8 && self.ts_as()? {
                continue;
            }
            let Some((prec, op)) = self.binary_op() else {
                return Ok(left);
            };
            if prec <= min {
                return Ok(left);
            }
            length += 1;
            if length > MAX_CHAIN {
                return self.err("The expression is too long", self.tok.start);
            }
            self.no_cover()?;
            let at = self.tok.start;
            self.bump()?;
            // `**` groups to the right.
            let right = self.binary(if prec == 12 { 11 } else { prec })?;
            self.no_cover()?;
            if is_arrow(&right) {
                return self.err("Malformed arrow function parameter list", right.pos);
            }
            let (l, r) = (Box::new(left), Box::new(right));
            let e = match op {
                Ok(op) => E::Binary(op, l, r),
                Err(op) => {
                    let mixed = |e: &Expr| match &e.e {
                        E::Logical(LogOp::Nullish, ..) => op != LogOp::Nullish,
                        E::Logical(..) => op == LogOp::Nullish,
                        _ => false,
                    };
                    if mixed(&l) || mixed(&r) {
                        return self.err("Unexpected token '??'", at);
                    }
                    E::Logical(op, l, r)
                }
            };
            left = Expr { pos, e };
        }
    }

    pub(crate) fn note_await(&mut self, pos: u32) {
        self.await_pos.get_or_insert(pos);
        if !self.f.can_return {
            if let Some(m) = &mut self.module {
                m.has_await = true;
            }
        }
    }

    fn unary(&mut self) -> PResult<Expr> {
        self.deep()?;
        let pos = self.tok.start;
        let op = match self.tok.t {
            T::P(P::Bang) => UnOp::Not,
            T::P(P::Tilde) => UnOp::BitNot,
            T::P(P::Plus) => UnOp::Plus,
            T::P(P::Minus) => UnOp::Neg,
            T::P(P::PlusPlus | P::MinusMinus) => {
                let inc = self.is(P::PlusPlus);
                self.bump()?;
                let target = self.unary()?;
                self.no_cover()?;
                return self.update(pos, target, inc, true);
            }
            T::P(P::Lt) if self.ts => {
                // `<Type>value`
                self.bump()?;
                self.ts_type()?;
                self.want(P::Gt)?;
                return self.unary();
            }
            _ if self.tok.odd => return self.postfix(),
            T::Name(n::TYPEOF) => UnOp::TypeOf,
            T::Name(n::VOID) => UnOp::Void,
            T::Name(n::DELETE) => UnOp::Delete,
            T::Name(n::AWAIT) if self.f.is_async => {
                if self.f.in_params {
                    return self.err(
                        "Illegal await-expression in formal parameters of async function",
                        pos,
                    );
                }
                self.note_await(pos);
                self.bump()?;
                let v = self.unary()?;
                self.no_cover()?;
                let e = E::Await(Box::new(v));
                return self.no_power(Expr { pos, e });
            }
            _ => return self.postfix(),
        };
        self.bump()?;
        let v = self.unary()?;
        self.no_cover()?;
        if is_arrow(&v) {
            return self.err(ARROW_PARAMS, v.pos);
        }
        if op == UnOp::Delete {
            let mut target = &v;
            while let E::Paren(i) = &target.e {
                target = i;
            }
            if self.f.strict && matches!(target.e, E::Ident(_)) {
                return self.err("Delete of an unqualified identifier in strict mode.", pos);
            }
            if deletes_private(target) {
                return self.err("Private fields can not be deleted", pos);
            }
        }
        let e = E::Unary(op, Box::new(v));
        self.no_power(Expr { pos, e })
    }

    /// `-a ** b` must be written with parentheses.
    fn no_power(&self, e: Expr) -> PResult<Expr> {
        if self.is(P::StarStar) {
            return self.err("Unary operator used immediately before exponentiation expression. Parenthesis must be used to disambiguate operator precedence", e.pos);
        }
        Ok(e)
    }

    fn update(&mut self, pos: u32, target: Expr, inc: bool, prefix: bool) -> PResult<Expr> {
        let mut t = &target;
        while let E::Paren(i) = &t.e {
            t = i;
        }
        match &t.e {
            E::Ident(a) => self.check_name(*a, t.pos, true)?,
            E::Member(_, _, false)
            | E::Index(_, _, false)
            | E::Private(_, _, false)
            | E::SuperMember(_)
            | E::SuperIndex(_) => {}
            E::Call(..) if !self.f.strict => {}
            _ => {
                let side = if prefix { "prefix" } else { "postfix" };
                let m = format!("Invalid left-hand side expression in {side} operation");
                return self.err(m, t.pos);
            }
        }
        let target = Box::new(target);
        let e = E::Update {
            prefix,
            inc,
            target,
        };
        Ok(Expr { pos, e })
    }

    fn postfix(&mut self) -> PResult<Expr> {
        let pos = self.tok.start;
        let e = self.left_hand_side()?;
        if !self.tok.nl && !is_arrow(&e) && (self.is(P::PlusPlus) || self.is(P::MinusMinus)) {
            self.no_cover()?;
            let inc = self.is(P::PlusPlus);
            let e = self.update(pos, e, inc, false)?;
            self.bump()?;
            return Ok(e);
        }
        Ok(e)
    }

    pub(crate) fn left_hand_side(&mut self) -> PResult<Expr> {
        let pos = self.tok.start;
        let first = self.tok.clone();
        let mut e = if self.is_word(n::NEW) {
            self.new_expression()?
        } else if self.is_word(n::SUPER) {
            self.super_expression()?
        } else if self.is_word(n::IMPORT) {
            self.import_expression()?
        } else {
            self.primary()?
        };
        if is_arrow(&e) {
            return Ok(e);
        }
        let mut chain = false;
        let mut length = 0;
        loop {
            length += 1;
            if length > MAX_CHAIN {
                return self.err("The expression is too long", self.tok.start);
            }
            if let T::P(P::Dot | P::QDot | P::LBracket | P::LParen) | T::Template(..) = self.tok.t {
                self.no_cover()?;
            }
            let k = match &self.tok.t {
                T::P(P::Dot) => {
                    self.bump()?;
                    self.member_name(e, false)?
                }
                T::P(P::QDot) => {
                    chain = true;
                    self.bump()?;
                    self.optional_link(e)?
                }
                T::P(P::LBracket) => E::Index(Box::new(e), Box::new(self.in_brackets()?), false),
                T::P(P::LParen) => {
                    let plain = matches!(e.e, E::Ident(n::ASYNC)) && !first.odd && length == 1;
                    if plain && !self.tok.nl {
                        let (e, done) = self.async_call(e, pos)?;
                        if done {
                            return Ok(e);
                        }
                        e.e
                    } else {
                        E::Call(Box::new(e), self.arguments()?, false)
                    }
                }
                T::Template(..) => {
                    if chain {
                        return self
                            .err("Invalid tagged template on optional chain", self.tok.start);
                    }
                    let (quasis, exprs) = self.template(true)?;
                    E::Tagged(Box::new(e), quasis, exprs)
                }
                T::P(P::Bang) if self.ts && !self.tok.nl => {
                    self.bump()?;
                    continue;
                }
                T::P(P::Lt | P::Shl) if self.ts => {
                    if self.ts_call_types() {
                        continue;
                    }
                    break;
                }
                _ => break,
            };
            e = Expr { pos, e: k };
        }
        if chain {
            let k = E::Chain(Box::new(e));
            e = Expr { pos, e: k };
        }
        Ok(e)
    }

    fn in_brackets(&mut self) -> PResult<Expr> {
        self.want(P::LBracket)?;
        let e = self.expression()?;
        self.want(P::RBracket)?;
        Ok(e)
    }

    /// What follows `?.`.
    fn optional_link(&mut self, e: Expr) -> PResult<E> {
        match self.tok.t {
            T::P(P::LParen) => Ok(E::Call(Box::new(e), self.arguments()?, true)),
            T::P(P::LBracket) => Ok(E::Index(Box::new(e), Box::new(self.in_brackets()?), true)),
            T::P(P::Lt) if self.ts => {
                self.ts_type_args()?;
                Ok(E::Call(Box::new(e), self.arguments()?, true))
            }
            T::Template(..) => {
                self.err("Invalid tagged template on optional chain", self.tok.start)
            }
            _ => self.member_name(e, true),
        }
    }

    /// After the name `async`, at `(`: a call or an arrow function. Says
    /// whether it was the latter.
    fn async_call(&mut self, callee: Expr, pos: u32) -> PResult<(Expr, bool)> {
        if self.ts {
            if let Some(a) = self.ts_arrow(pos, true)? {
                return Ok((a, true));
            }
        }
        let marks = self.take_marks();
        let (args, trailing) = self.arguments_cover()?;
        if self.is(P::Arrow) && !self.tok.nl {
            if let Some(p) = self.await_pos.or(self.yield_pos) {
                return self.err(
                    "Yield or await expression not allowed in formal parameter",
                    p,
                );
            }
            let (mut params, mut rest) = (Vec::new(), None);
            let count = args.len();
            for (i, a) in args.into_iter().enumerate() {
                match a {
                    Item::One(e) => params.push(self.to_param(e)?),
                    Item::Spread(e) if i + 1 == count && !trailing => {
                        let p = self.to_param(e)?;
                        if p.init.is_some() {
                            return self.err(ARROW_PARAMS, pos);
                        }
                        rest = Some(p.pat);
                    }
                    _ => return self.err(ARROW_PARAMS, pos),
                }
            }
            self.put_marks(marks);
            return Ok((self.arrow(pos, params, rest, true)?, true));
        }
        self.no_cover()?;
        self.join_marks(marks);
        let e = E::Call(Box::new(callee), args, false);
        Ok((Expr { pos, e }, false))
    }

    /// Back to the marks of before, keeping where `await` and `yield` were.
    fn join_marks(&mut self, m: Marks) {
        self.cover = m.0;
        self.await_pos = m.1.or(self.await_pos);
        self.yield_pos = m.2.or(self.yield_pos);
    }

    fn member_name(&mut self, e: Expr, optional: bool) -> PResult<E> {
        let pos = self.tok.start;
        match self.tok.t {
            T::Name(a) => {
                self.bump()?;
                Ok(E::Member(Box::new(e), a, optional))
            }
            T::Private(a) => {
                self.use_private(a, pos)?;
                self.bump()?;
                Ok(E::Private(Box::new(e), a, optional))
            }
            _ => self.unexpected(),
        }
    }

    pub(crate) fn use_private(&mut self, a: Atom, pos: u32) -> PResult<()> {
        if let Some(c) = self.classes.last_mut() {
            c.used.push((a, pos));
            return Ok(());
        }
        if self.outer_privates.contains(&a) {
            return Ok(());
        }
        let name = self.atoms.str(a);
        let m = format!("Private field '{name}' must be declared in an enclosing class");
        self.err(m, pos)
    }

    pub(crate) fn arguments(&mut self) -> PResult<Vec<Item>> {
        let outer = self.cover.take();
        let (a, _) = self.arguments_cover()?;
        self.no_cover()?;
        self.cover = outer;
        Ok(a)
    }

    /// The arguments, and whether a comma ends them.
    fn arguments_cover(&mut self) -> PResult<(Vec<Item>, bool)> {
        self.want(P::LParen)?;
        let old = std::mem::replace(&mut self.no_in, false);
        let mut out = Vec::new();
        let mut trailing = false;
        while !self.is(P::RParen) {
            let spread = self.eat(P::Ellipsis)?;
            let e = self.assign_cover()?;
            out.push(if spread {
                Item::Spread(e)
            } else {
                Item::One(e)
            });
            trailing = self.eat(P::Comma)?;
            if !trailing && !self.is(P::RParen) {
                return self.err("missing ) after argument list", self.tok.start);
            }
        }
        self.bump()?;
        self.no_in = old;
        Ok((out, trailing))
    }

    fn new_expression(&mut self) -> PResult<Expr> {
        self.deep()?;
        let pos = self.tok.start;
        self.bump()?;
        if self.eat(P::Dot)? {
            if !self.is_word(n::TARGET) {
                return self.unexpected();
            }
            if !self.f.new_target {
                return self.err("new.target expression is not allowed here", pos);
            }
            self.bump()?;
            let e = E::NewTarget;
            return Ok(Expr { pos, e });
        }
        let at = self.tok.start;
        let mut e = if self.is_word(n::NEW) {
            self.new_expression()?
        } else if self.is_word(n::SUPER) {
            self.super_expression()?
        } else if self.is_word(n::IMPORT) {
            let e = self.import_expression()?;
            if matches!(e.e, E::Import(..)) {
                return self.err("Cannot use new with import", at);
            }
            e
        } else {
            self.primary()?
        };
        self.no_cover()?;
        if is_arrow(&e) {
            return self.unexpected();
        }
        loop {
            let k = match self.tok.t {
                T::P(P::Dot) => {
                    self.bump()?;
                    self.member_name(e, false)?
                }
                T::P(P::LBracket) => E::Index(Box::new(e), Box::new(self.in_brackets()?), false),
                T::Template(..) => {
                    let (q, x) = self.template(true)?;
                    E::Tagged(Box::new(e), q, x)
                }
                T::P(P::QDot) => {
                    return self.err("Invalid optional chain from new expression", self.tok.start)
                }
                T::P(P::Lt) if self.ts => {
                    if self.ts_call_types() {
                        continue;
                    }
                    break;
                }
                _ => break,
            };
            e = Expr { pos: at, e: k };
        }
        let args = if self.is(P::LParen) {
            self.arguments()?
        } else {
            Vec::new()
        };
        let e = E::New(Box::new(e), args);
        Ok(Expr { pos, e })
    }

    fn super_expression(&mut self) -> PResult<Expr> {
        let pos = self.tok.start;
        self.bump()?;
        let allowed = match self.tok.t {
            T::P(P::LParen) => self.f.super_call,
            T::P(P::Dot | P::LBracket) => self.f.super_prop,
            _ => false,
        };
        if !allowed {
            return self.err("'super' keyword unexpected here", pos);
        }
        let e = match self.tok.t {
            T::P(P::LParen) => E::SuperCall(self.arguments()?),
            T::P(P::LBracket) => E::SuperIndex(Box::new(self.in_brackets()?)),
            _ => {
                self.bump()?;
                let T::Name(a) = self.tok.t else {
                    return self.unexpected();
                };
                self.bump()?;
                E::SuperMember(a)
            }
        };
        Ok(Expr { pos, e })
    }

    fn import_expression(&mut self) -> PResult<Expr> {
        let pos = self.tok.start;
        self.bump()?;
        if self.eat(P::Dot)? {
            if self.module.is_none() {
                return self.err("Cannot use 'import.meta' outside a module", pos);
            }
            self.want_word(n::META)?;
            let e = E::ImportMeta;
            return Ok(Expr { pos, e });
        }
        self.want(P::LParen)?;
        let old = std::mem::replace(&mut self.no_in, false);
        let what = Box::new(self.assign()?);
        let mut options = None;
        if self.eat(P::Comma)? && !self.is(P::RParen) {
            options = Some(Box::new(self.assign()?));
            self.eat(P::Comma)?;
        }
        self.no_in = old;
        self.want(P::RParen)?;
        let e = E::Import(what, options);
        Ok(Expr { pos, e })
    }

    fn template(&mut self, tagged: bool) -> PResult<Quasis> {
        let mut quasis = Vec::new();
        let mut exprs = Vec::new();
        loop {
            let T::Template(cooked, raw, last) = self.tok.t.clone() else {
                return self.unexpected();
            };
            if cooked.is_none() && !tagged {
                return self.err("Invalid escape sequence in template", self.tok.start);
            }
            cooked.iter().chain([&raw]).for_each(|s| self.share(s));
            quasis.push(Quasi { cooked, raw });
            self.bump()?;
            if last {
                return Ok((quasis, exprs));
            }
            exprs.push(self.expression()?);
            if !self.is(P::RBrace) {
                return self.unexpected();
            }
            // Read on from after the brace as text.
            let start = self.tok.start;
            self.lx.pos = start as usize + 1;
            let t = self.lx.template()?;
            self.tok = Token {
                t,
                start,
                end: self.lx.pos as u32,
                nl: false,
                odd: false,
            };
        }
    }

    fn primary(&mut self) -> PResult<Expr> {
        let pos = self.tok.start;
        let mk = |e: E| Ok(Expr { pos, e });
        let old_number = self.tok.odd && self.f.strict;
        match self.tok.t.clone() {
            T::Name(a) if self.tok.odd => {
                if a <= n::LAST_RESERVED {
                    return self.err("Keyword must not contain escaped characters", pos);
                }
                self.identifier(a, pos)
            }
            T::Name(a) => match a {
                n::THIS => {
                    self.bump()?;
                    mk(E::This)
                }
                n::NULL => {
                    self.bump()?;
                    mk(E::Null)
                }
                n::TRUE | n::FALSE => {
                    self.bump()?;
                    mk(E::Bool(a == n::TRUE))
                }
                n::FUNCTION => mk(E::Function(self.function(pos, false, false)?)),
                n::CLASS => mk(E::Class(self.class(false)?)),
                n::ASYNC => self.async_primary(pos),
                _ => self.identifier(a, pos),
            },
            T::Num(v) => {
                if old_number {
                    return self.err("Decimals with leading zeros or octal literals are not allowed in strict mode.", pos);
                }
                self.bump()?;
                mk(E::Num(v))
            }
            T::Str(s) => {
                if old_number {
                    return self.err(
                        "Octal escape sequences are not allowed in strict mode.",
                        pos,
                    );
                }
                self.bump()?;
                self.share(&s);
                mk(E::Str(s))
            }
            T::Big(s) => {
                self.bump()?;
                mk(E::Big(s))
            }
            T::Template(..) => {
                let (q, x) = self.template(false)?;
                mk(E::Template(q, x))
            }
            T::P(P::Slash | P::SlashEq) => {
                let T::Regex(body, flags) = self.lx.regex(pos as usize)? else {
                    unreachable!()
                };
                if let Err(e) = crate::regexp::check(&body, &flags) {
                    let m = format!("Invalid regular expression: /{body}/{flags}: {e}");
                    return self.err(m, pos);
                }
                self.tok.end = self.lx.pos as u32;
                self.bump()?;
                self.share(&body);
                self.share(&flags);
                mk(E::Regex(body, flags))
            }
            T::P(P::LParen) => self.parenthesised(),
            T::P(P::LBracket) => self.array(),
            T::P(P::LBrace) => self.object(),
            _ => self.unexpected(),
        }
    }

    fn async_primary(&mut self, pos: u32) -> PResult<Expr> {
        let next = self.peek()?;
        if !next.nl {
            if next.t == T::Name(n::FUNCTION) && !next.odd {
                self.bump()?;
                let e = E::Function(self.function(pos, true, false)?);
                return Ok(Expr { pos, e });
            }
            if let T::Name(p) = next.t {
                // `async x => …`
                let at = self.save();
                self.bump()?;
                let start = self.tok.start;
                self.bump()?;
                if self.is(P::Arrow) && !self.tok.nl {
                    let pat = Pat::Ident(p, start);
                    return self.arrow(pos, vec![PatElem { pat, init: None }], None, true);
                }
                self.load(at);
            }
            if self.ts && next.t == T::P(P::Lt) {
                // `async <T>(x: T) => …`
                let at = self.save();
                self.bump()?;
                if let Some(e) = self.ts_arrow(pos, true)? {
                    return Ok(e);
                }
                self.load(at);
            }
        }
        self.identifier(n::ASYNC, pos)
    }

    fn identifier(&mut self, a: Atom, pos: u32) -> PResult<Expr> {
        if a == n::AWAIT && !self.f.is_async {
            let t = self.peek()?;
            let goes_on = match t.t {
                T::Name(a) => a > n::LAST_RESERVED || a == n::NEW || a == n::THIS,
                T::Str(_) | T::Num(_) => true,
                _ => false,
            };
            if goes_on && !t.nl {
                return self.err(
                    "await is only valid in async functions and the top level bodies of modules",
                    pos,
                );
            }
        }
        self.bump()?;
        if self.is(P::Arrow) && !self.tok.nl {
            let pat = Pat::Ident(a, pos);
            return self.arrow(pos, vec![PatElem { pat, init: None }], None, false);
        }
        self.check_name(a, pos, false)?;
        if a == n::AWAIT {
            self.await_pos.get_or_insert(pos);
        }
        let e = E::Ident(a);
        Ok(Expr { pos, e })
    }

    fn array(&mut self) -> PResult<Expr> {
        let pos = self.tok.start;
        self.bump()?;
        let old = std::mem::replace(&mut self.no_in, false);
        let mut items = Vec::new();
        while !self.is(P::RBracket) {
            if self.eat(P::Comma)? {
                items.push(Item::Hole);
                continue;
            }
            let spread = self.eat(P::Ellipsis)?;
            let e = self.assign_cover()?;
            items.push(if spread {
                Item::Spread(e)
            } else {
                Item::One(e)
            });
            if !self.is(P::RBracket) {
                self.want(P::Comma)?;
                if spread && self.is(P::RBracket) {
                    // `[...a,]` is no pattern: remember that with a spread
                    // that adds nothing to an array.
                    let e = E::Array(Vec::new());
                    items.push(Item::Spread(Expr { pos, e }));
                }
            }
        }
        self.no_in = old;
        self.bump()?;
        let e = E::Array(items);
        Ok(Expr { pos, e })
    }

    fn parenthesised(&mut self) -> PResult<Expr> {
        let pos = self.tok.start;
        self.bump()?;
        let old = std::mem::replace(&mut self.no_in, false);
        let marks = self.take_marks();
        let mut items = Vec::new();
        let mut rest = None;
        let mut trailing = None;
        while !self.is(P::RParen) {
            if self.eat(P::Ellipsis)? {
                rest = Some(self.binding_target()?);
                if !self.is(P::RParen) {
                    return self.err(
                        "Rest parameter must be last formal parameter",
                        self.tok.start,
                    );
                }
                break;
            }
            items.push(self.assign_cover()?);
            if !self.is(P::RParen) {
                let at = self.tok.start;
                self.want(P::Comma)?;
                if self.is(P::RParen) {
                    trailing = Some(at);
                }
            }
        }
        self.bump()?;
        self.no_in = old;
        if self.is(P::Arrow) && !self.tok.nl {
            if let Some(p) = self.yield_pos {
                return self.err("Yield expression not allowed in formal parameter", p);
            }
            if let (Some(p), true) = (self.await_pos, self.f.is_async) {
                return self.err(
                    "Illegal await-expression in formal parameters of async function",
                    p,
                );
            }
            let mut params = Vec::new();
            for e in items {
                params.push(self.to_param(e)?);
            }
            self.put_marks(marks);
            return self.arrow(pos, params, rest, false);
        }
        if items.is_empty() || rest.is_some() {
            return self.unexpected();
        }
        if let Some(at) = trailing {
            return self.err("Unexpected token ')'", at);
        }
        self.no_cover()?;
        self.join_marks(marks);
        let inner = if items.len() == 1 {
            items.pop().expect("one")
        } else {
            let pos = items[0].pos;
            let e = E::Seq(items);
            Expr { pos, e }
        };
        let e = E::Paren(Box::new(inner));
        Ok(Expr { pos, e })
    }

    // ---- objects and classes ----

    pub(crate) fn prop_name(&mut self) -> PResult<PropName> {
        let t = self.bump()?;
        let old = t.odd && self.f.strict;
        Ok(match t.t {
            T::Name(a) => PropName::Name(a),
            T::Str(s) => {
                if old {
                    return self.err(
                        "Octal escape sequences are not allowed in strict mode.",
                        t.start,
                    );
                }
                self.text_name(&s)
            }
            T::Num(v) => {
                if old {
                    return self.err("Octal literals are not allowed in strict mode.", t.start);
                }
                self.text_name(&crate::conv::number_to_string(v).into())
            }
            T::Big(s) => {
                let v = crate::bigint::BigInt::parse_literal(&s.to_rust());
                self.text_name(&v.to_radix(10).into())
            }
            T::P(P::LBracket) => {
                let no_in = std::mem::replace(&mut self.no_in, false);
                let e = self.assign()?;
                self.no_in = no_in;
                self.want(P::RBracket)?;
                PropName::Computed(e)
            }
            T::Private(a) => PropName::Private(a),
            _ => return self.unexpected_token(&t),
        })
    }

    fn text_name(&mut self, s: &JsStr) -> PropName {
        match s.as_index() {
            Some(i) => PropName::Index(i),
            None => PropName::Name(self.atoms.intern(s)),
        }
    }

    /// Whether a word such as `get` here is followed by a name (and so isn't
    /// the name itself).
    pub(crate) fn modifies(&mut self) -> PResult<bool> {
        let t = self.peek()?;
        Ok(match t.t {
            T::P(p) => matches!(p, P::LBracket | P::Star | P::LBrace),
            T::Eof => false,
            _ => true,
        })
    }

    fn object(&mut self) -> PResult<Expr> {
        self.deep()?;
        let pos = self.tok.start;
        self.bump()?;
        let old = std::mem::replace(&mut self.no_in, false);
        let mut props = Vec::new();
        let mut proto = false;
        while !self.is(P::RBrace) {
            let p = self.object_member(&mut proto)?;
            let spread = matches!(p, Prop::Spread(_));
            props.push(p);
            if !self.is(P::RBrace) {
                self.want(P::Comma)?;
                if spread && self.is(P::RBrace) {
                    // `{...a,}` is no pattern: remember that with a spread
                    // that adds nothing to an object.
                    let e = E::Object(Vec::new());
                    props.push(Prop::Spread(Expr { pos, e }));
                }
            }
        }
        self.no_in = old;
        self.bump()?;
        let e = E::Object(props);
        Ok(Expr { pos, e })
    }

    fn object_member(&mut self, proto: &mut bool) -> PResult<Prop> {
        let at = self.tok.start;
        if self.eat(P::Ellipsis)? {
            return Ok(Prop::Spread(self.assign_cover()?));
        }
        let is_async = self.is_word(n::ASYNC) && self.modifies()? && !self.peek()?.nl;
        if is_async {
            self.bump()?;
        }
        let is_gen = self.eat(P::Star)?;
        let mut acc = None;
        if !is_async && !is_gen && self.modifies()? && self.peek()?.t != T::P(P::Star) {
            if self.is_word(n::GET) {
                acc = Some(FnKind::Getter);
            } else if self.is_word(n::SET) {
                acc = Some(FnKind::Setter);
            }
            if acc.is_some() {
                self.bump()?;
            }
        }
        let first = self.tok.clone();
        let key = self.prop_name()?;
        if matches!(key, PropName::Private(_)) {
            return self.unexpected_token(&first);
        }
        if let Some(kind) = acc {
            let f = self.function_rest(at, None, kind, false, false)?;
            return Ok(if kind == FnKind::Getter {
                Prop::Getter(key, f)
            } else {
                Prop::Setter(key, f)
            });
        }
        if is_async || is_gen || self.is(P::LParen) || (self.ts && self.is(P::Lt)) {
            let f = self.function_rest(at, None, FnKind::Method, is_async, is_gen)?;
            return Ok(Prop::Method(key, f));
        }
        if self.eat(P::Colon)? {
            let v = self.assign_cover()?;
            if !matches!(key, PropName::Name(n::PROTO)) {
                return Ok(Prop::KeyValue(key, v));
            }
            if *proto {
                // Good in a pattern only.
                self.cover.get_or_insert(at);
            }
            *proto = true;
            return Ok(Prop::Proto(v));
        }
        let T::Name(a) = first.t else {
            return self.unexpected();
        };
        if a <= n::LAST_RESERVED {
            return self.unexpected_token(&first);
        }
        self.check_name(a, first.start, false)?;
        if a == n::AWAIT {
            self.await_pos.get_or_insert(first.start);
        }
        if self.is(P::Assign) {
            self.cover.get_or_insert(self.tok.start);
            self.bump()?;
            let v = self.assign()?;
            return Ok(Prop::CoverInit(a, v, first.start));
        }
        Ok(Prop::Shorthand(a, first.start))
    }

    pub(crate) fn class(&mut self, statement: bool) -> PResult<Rc<Class>> {
        let t = self.peek()?;
        let named =
            matches!(t.t, T::Name(a) if a != n::EXTENDS && !(self.ts && a == n::IMPLEMENTS));
        if statement && !named {
            self.bump()?;
            return self.unexpected();
        }
        self.class_named(None)
    }

    pub(crate) fn class_named(&mut self, instead: Option<Atom>) -> PResult<Rc<Class>> {
        let start = self.tok.start;
        self.bump()?;
        let was_strict = std::mem::replace(&mut self.f.strict, true);
        let mut name = instead;
        if let T::Name(a) = self.tok.t {
            if a != n::EXTENDS && !(self.ts && a == n::IMPLEMENTS) {
                name = Some(self.binding_name()?.0);
            }
        }
        if self.ts {
            self.ts_type_params()?;
        }
        let scope = self.scope_id();
        let parent = if self.eat_word(n::EXTENDS)? {
            let e = self.left_hand_side()?;
            self.no_cover()?;
            if is_arrow(&e) {
                return self.unexpected();
            }
            if self.ts && self.is(P::Lt) {
                self.ts_type_args()?;
            }
            Some(e)
        } else {
            None
        };
        if self.ts && self.eat_word(n::IMPLEMENTS)? {
            self.ts_type()?;
            while self.eat(P::Comma)? {
                self.ts_type()?;
            }
        }
        self.want(P::LBrace)?;
        self.classes.push(ClassCtx::default());
        let mut parts = Parts {
            derived: parent.is_some(),
            ..Default::default()
        };
        while !self.is(P::RBrace) {
            if !self.eat(P::Semi)? {
                self.class_member(&mut parts)?;
            }
        }
        let end = self.tok.end;
        let ctx = self.classes.pop().expect("a class");
        for (a, pos) in ctx.used {
            if !ctx.declared.contains_key(&a) {
                self.use_private(a, pos)?;
            }
        }
        self.f.strict = was_strict;
        self.bump()?;
        let mut privates: Vec<Atom> = ctx.declared.keys().copied().collect();
        privates.sort();
        parts.methods.append(&mut parts.fields);
        let fields = self.fields_function(parts.methods, start, end);
        let statics = self.fields_function(parts.statics, start, end);
        Ok(Rc::new(Class {
            name,
            scope,
            parent,
            ctor: parts.ctor,
            members: parts.members,
            fields,
            statics,
            privates,
            hidden: parts.hidden,
            start,
            end,
        }))
    }

    /// Setting a class's fields is a function of its own.
    fn fields_function(&mut self, fields: Vec<Field>, start: u32, end: u32) -> Option<Rc<Func>> {
        if fields.is_empty() {
            return None;
        }
        let mut f = self.empty_function(start);
        f.kind = FnKind::Fields;
        f.strict = true;
        f.allow = Allow {
            super_prop: true,
            super_call: false,
            new_target: true,
            no_arguments: true,
        };
        f.end = end;
        f.body_scope.id = f.scope;
        f.fields = fields;
        Some(Rc::new(f))
    }

    /// Read something of a class that runs in a function of its own.
    fn in_field<R>(&mut self, block: bool, f: impl FnOnce(&mut Self) -> PResult<R>) -> PResult<R> {
        let ctx = FnCtx {
            strict: true,
            super_prop: true,
            new_target: true,
            no_arguments: true,
            static_block: block,
            ..Default::default()
        };
        let outer = std::mem::replace(&mut self.f, ctx);
        let marks = self.take_marks();
        let no_in = std::mem::replace(&mut self.no_in, false);
        self.push_block(BlockKind::Function);
        let depth = self.blocks.len();
        let r = f(self)?;
        self.blocks.truncate(depth - 1);
        self.no_in = no_in;
        self.put_marks(marks);
        self.f = outer;
        Ok(r)
    }

    fn class_member(&mut self, c: &mut Parts) -> PResult<()> {
        let mut start = self.tok.start;
        // TypeScript's `declare` and `abstract`: nothing at run time.
        let mut absent = false;
        if self.ts {
            absent = self.ts_modifiers()?.1;
            if self.ts_index_signature()? {
                return Ok(());
            }
        }
        let mut is_static = false;
        if self.is_word(n::STATIC) && self.modifies()? {
            self.bump()?;
            is_static = true;
            if self.is(P::LBrace) {
                let module = self.module.take();
                let f = self.in_field(true, |p| {
                    p.body(start, None, FnKind::Fields, Vec::new(), None, false)
                })?;
                self.module = module;
                c.statics.push(Field {
                    key: FieldKey::Block(Rc::new(f)),
                    value: None,
                    pos: start,
                });
                return Ok(());
            }
            start = self.tok.start;
            if self.ts {
                absent |= self.ts_modifiers()?.1;
                if self.ts_index_signature()? {
                    return Ok(());
                }
            }
        }
        let is_async = self.is_word(n::ASYNC) && self.modifies()? && !self.peek()?.nl;
        if is_async {
            self.bump()?;
        }
        let is_gen = self.eat(P::Star)?;
        let mut acc = None;
        if !is_async && !is_gen && (self.is_word(n::GET) || self.is_word(n::SET)) {
            // `get` before `*` is a field on a line of its own.
            if self.modifies()? && self.peek()?.t != T::P(P::Star) {
                acc = Some(if self.is_word(n::GET) {
                    MemberKind::Getter
                } else {
                    MemberKind::Setter
                });
                self.bump()?;
            }
        }
        let first = self.tok.clone();
        let at = first.start;
        let key = self.prop_name()?;
        let named = |a: Atom| matches!(&key, PropName::Name(x) if *x == a);
        if self.ts && !self.eat(P::Question)? {
            self.eat(P::Bang)?;
        }
        let method = self.is(P::LParen) || (self.ts && self.is(P::Lt));
        if is_async || is_gen || acc.is_some() || method {
            if !method {
                return self.unexpected();
            }
            let special = is_async || is_gen || acc.is_some();
            if named(n::CONSTRUCTOR) && !is_static {
                if special {
                    return self.err(
                        "Class constructor may not be an accessor, generator, or async",
                        at,
                    );
                }
                let kind = if c.derived {
                    FnKind::DerivedCtor
                } else {
                    FnKind::Ctor
                };
                let f = self.function_rest(start, None, kind, false, false)?;
                if f.end != u32::MAX && c.ctor.replace(f).is_some() {
                    return self.err("A class may only have one constructor", at);
                }
                return Ok(());
            }
            if is_static && named(n::PROTOTYPE) {
                return self.err(
                    "Classes may not have a static property named 'prototype'",
                    at,
                );
            }
            let kind = acc.unwrap_or(MemberKind::Method);
            let (k, half) = match kind {
                MemberKind::Method => (FnKind::Method, 3),
                MemberKind::Getter => (FnKind::Getter, 1),
                MemberKind::Setter => (FnKind::Setter, 2),
            };
            let func = self.function_rest(start, None, k, is_async, is_gen)?;
            if func.end == u32::MAX {
                return Ok(());
            }
            let mut keep = None;
            if let PropName::Private(a) = key {
                self.declare_private(a, half | (is_static as u8) << 2, at)?;
                if !is_static {
                    // Every new object gets it, before its fields.
                    let v = self.hidden("method");
                    c.hidden.push(v);
                    keep = Some(v);
                    c.methods.push(Field {
                        key: FieldKey::Method(kind, a, v),
                        value: None,
                        pos: at,
                    });
                }
            }
            c.members.push(Member::Method {
                key,
                kind,
                is_static,
                func,
                keep,
            });
            return Ok(());
        }
        if named(n::CONSTRUCTOR) || (is_static && named(n::PROTOTYPE)) {
            return self.err("Classes may not have a field named 'constructor' or a static field named 'prototype'", at);
        }
        if self.ts && self.eat(P::Colon)? {
            self.ts_type()?;
        }
        let key = match key {
            PropName::Name(a) => FieldKey::Name(a),
            PropName::Index(i) => FieldKey::Index(i),
            PropName::Private(a) => {
                self.declare_private(a, 3 | 8, at)?;
                FieldKey::Private(a)
            }
            PropName::Computed(e) => {
                let a = self.hidden("key");
                if !absent {
                    c.hidden.push(a);
                    c.members.push(Member::ComputedKey(a, e));
                }
                FieldKey::Computed(a)
            }
        };
        let value = if self.eat(P::Assign)? {
            Some(self.in_field(false, |p| p.assign())?)
        } else {
            None
        };
        self.semicolon()?;
        if !absent {
            let list = if is_static {
                &mut c.statics
            } else {
                &mut c.fields
            };
            list.push(Field {
                key,
                value,
                pos: at,
            });
        }
        Ok(())
    }

    fn declare_private(&mut self, a: Atom, half: u8, pos: u32) -> PResult<()> {
        if a == n::HASH_CONSTRUCTOR {
            return self.err(
                "Classes may not have a private field named '#constructor'",
                pos,
            );
        }
        let c = self.classes.last_mut().expect("a class");
        let old = c.declared.get(&a).copied();
        let ok = match old {
            None => true,
            // The other half of an accessor, both static or both not.
            Some(o) => (o | half) & 3 == 3 && o & half & 3 == 0 && o & 12 == half & 12,
        };
        if !ok {
            return self.redeclared(a, pos);
        }
        c.declared.insert(a, old.unwrap_or(0) | half);
        Ok(())
    }
}

/// An arrow function ends an expression: nothing may follow it without
/// parentheses.
pub(crate) fn is_arrow(e: &Expr) -> bool {
    matches!(&e.e, E::Function(f) if f.kind == FnKind::Arrow)
}

fn deletes_private(e: &Expr) -> bool {
    match &e.e {
        E::Private(..) => true,
        E::Chain(i) | E::Paren(i) => deletes_private(i),
        _ => false,
    }
}
