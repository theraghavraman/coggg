//! Making instructions from expressions, patterns and classes.
//!
//! `ex` puts a value in a given register, `any` says where it is (a variable
//! stays where it is), `effect` is for expressions nobody asks the value of.

use crate::ast::*;
use crate::code::*;
use crate::compiler::*;
use crate::names as n;
use crate::parser::PResult;
use crate::string::Atom;
use std::cell::Cell;
use std::rc::Rc;

/// Whether `e` might change a variable while a neighbour is being used.
/// Only a look at the surface: doubt counts as yes.
fn changes(e: &Expr, depth: u32) -> bool {
    if depth == 0 {
        return true;
    }
    let d = depth - 1;
    match &e.e {
        E::Ident(_)
        | E::This
        | E::Num(_)
        | E::Str(_)
        | E::Bool(_)
        | E::Null
        | E::Big(_)
        | E::Function(_)
        | E::Regex(..) => false,
        E::Member(a, ..) | E::Unary(_, a) | E::Paren(a) | E::Private(a, ..) => changes(a, d),
        E::Index(a, b, _) | E::Binary(_, a, b) | E::Logical(_, a, b) => {
            changes(a, d) || changes(b, d)
        }
        E::Call(f, args, _) | E::New(f, args) => {
            changes(f, d)
                || args.iter().any(|a| match a {
                    Item::One(e) | Item::Spread(e) => changes(e, d),
                    Item::Hole => false,
                })
        }
        E::Cond(a, b, c) => changes(a, d) || changes(b, d) || changes(c, d),
        _ => true,
    }
}

fn strip(e: &Expr) -> &Expr {
    match &e.e {
        E::Paren(i) => strip(i),
        _ => e,
    }
}

/// A place an assignment changes.
pub enum Target {
    Var(Atom, u32),
    /// The same where `with` is around: the object that had the name when
    /// it was looked up is in the register, if there was one.
    Held(Atom, u32, R),
    Member(R, Atom),
    /// The object, and the key.
    Index(R, R),
    Private(R, R),
    /// The object to look in (with `this` in the next register), and the key.
    Super(R, R),
    /// Something that can't be assigned to when it runs.
    Wrong,
}

impl Comp<'_> {
    pub fn any(&mut self, e: &Expr) -> PResult<R> {
        match &e.e {
            E::Paren(i) => return self.any(i),
            E::Ident(a) => {
                if let Some(r) = self.register_of(*a, e.pos) {
                    return Ok(r);
                }
            }
            E::This => return Ok(self.this(e.pos)),
            E::Update {
                inc,
                prefix: true,
                target,
            } => {
                // The variable itself is the value.
                if let Some(r) = self.own_register(target) {
                    self.place(e.pos);
                    self.op(if *inc {
                        Op::Inc { d: r, s: r }
                    } else {
                        Op::Dec { d: r, s: r }
                    });
                    return Ok(r);
                }
            }
            _ => {}
        }
        let d = self.tmp();
        self.ex(e, d)?;
        Ok(d)
    }

    /// The first of two operands: kept safe if the second changes variables.
    fn first(&mut self, a: &Expr, b: &Expr) -> PResult<R> {
        let is_variable = matches!(strip(a).e, E::Ident(_) | E::Update { prefix: true, .. });
        if is_variable && changes(b, 4) {
            let d = self.tmp();
            self.ex(a, d)?;
            return Ok(d);
        }
        self.any(a)
    }

    pub fn effect(&mut self, e: &Expr) -> PResult<()> {
        let mark = self.next;
        match &e.e {
            E::Paren(i) => self.effect(i)?,
            E::Assign(op, p, v) => self.assign(*op, p, v, None, e.pos)?,
            E::Update { inc, target, .. } => self.update(*inc, false, target, None, e.pos)?,
            E::Seq(all) => all.iter().try_for_each(|e| self.effect(e))?,
            E::Logical(op, a, b) if *op != LogOp::Nullish => {
                let end = self.label();
                self.jump_if(a, *op == LogOp::Or, end)?;
                self.effect(b)?;
                self.set(end);
            }
            E::Cond(a, b, c) => {
                let (no, end) = (self.label(), self.label());
                self.jump_if(a, false, no)?;
                self.effect(b)?;
                self.jump(end);
                self.set(no);
                self.effect(c)?;
                self.set(end);
            }
            _ => {
                let d = self.tmp();
                self.ex(e, d)?;
            }
        }
        self.next = mark;
        Ok(())
    }

    /// A value that a function without a name takes its name from.
    pub fn named(&mut self, e: &Expr, name: Option<Atom>, d: R) -> PResult<()> {
        if let (Some(a), true) = (name, is_anonymous(e)) {
            match &strip(e).e {
                E::Function(f) => {
                    self.place(e.pos);
                    self.closure(f, a, true, d);
                    return Ok(());
                }
                E::Class(c) => return self.class(c, a, d),
                _ => {}
            }
        }
        self.ex(e, d)
    }

    fn binary(&mut self, op: BinOp, d: R, a: R, b: R) {
        self.op(match op {
            BinOp::Add => Op::Add { d, a, b },
            BinOp::Sub => Op::Sub { d, a, b },
            BinOp::Mul => Op::Mul { d, a, b },
            BinOp::Div => Op::Div { d, a, b },
            BinOp::Mod => Op::Mod { d, a, b },
            BinOp::Exp => Op::Exp { d, a, b },
            BinOp::BitAnd => Op::BitAnd { d, a, b },
            BinOp::BitOr => Op::BitOr { d, a, b },
            BinOp::BitXor => Op::BitXor { d, a, b },
            BinOp::Shl => Op::Shl { d, a, b },
            BinOp::Shr => Op::Shr { d, a, b },
            BinOp::UShr => Op::UShr { d, a, b },
            BinOp::Lt => Op::Lt { d, a, b },
            BinOp::Le => Op::Le { d, a, b },
            BinOp::Gt => Op::Gt { d, a, b },
            BinOp::Ge => Op::Ge { d, a, b },
            BinOp::Eq => Op::Eq { d, a, b },
            BinOp::Ne => Op::Ne { d, a, b },
            BinOp::SEq => Op::SEq { d, a, b },
            BinOp::SNe => Op::SNe { d, a, b },
            BinOp::InstanceOf => Op::InstanceOf { d, a, b },
            BinOp::In => Op::In { d, a, b },
        });
    }

    fn whole(e: &Expr) -> Option<i32> {
        match strip(e).e {
            E::Num(v) if v as i32 as f64 == v && !(v == 0.0 && v.is_sign_negative()) => {
                Some(v as i32)
            }
            _ => None,
        }
    }

    /// `a op b` with a small number that is part of the instruction.
    fn binary_with(&mut self, op: BinOp, d: R, a: R, b: &Expr) -> bool {
        let Some(v) = Self::whole(b) else {
            return false;
        };
        self.op(match op {
            BinOp::Sub if v != i32::MIN && v != 0 => Op::AddI { d, a, v: -v },
            BinOp::BitAnd => Op::BitAndI { d, a, v },
            BinOp::Shr => Op::ShrI { d, a, v: v & 31 },
            BinOp::BitOr if v == 0 => Op::ShrI { d, a, v: 0 },
            BinOp::BitOr => Op::BitOrI { d, a, v },
            BinOp::Shl => Op::ShlI { d, a, v: v & 31 },
            BinOp::UShr => Op::UShrI { d, a, v: v & 31 },
            BinOp::Add => Op::AddN { d, a, v },
            BinOp::Mul => Op::MulI { d, a, v },
            _ => return false,
        });
        true
    }

    /// Work out `e` with the registers of the expression around it put
    /// aside, as there are few left.
    fn put_aside(&mut self, e: &Expr, d: R) -> PResult<()> {
        let (r, next) = (self.ground, self.next);
        let n = next - r;
        self.op(Op::Stash { r, n });
        self.next = r + 1;
        let s = self.tmp();
        self.ex(e, s)?;
        self.op(Op::Unstash { r, n, s, d });
        self.next = next;
        Ok(())
    }

    /// Whether `e` needs registers of its own and can stand alone.
    fn is_apart(&self, e: &Expr) -> bool {
        match e.e {
            E::Ident(_) | E::This | E::Num(_) | E::Str(_) | E::Bool(_) | E::Null => false,
            E::Function(_) | E::Paren(_) => false,
            // A `?.` in one of these can leave the whole chain.
            E::Member(..) | E::Index(..) | E::Private(..) | E::Call(..) => self.shorts.is_empty(),
            _ => true,
        }
    }

    pub fn ex(&mut self, e: &Expr, d: R) -> PResult<()> {
        self.deep(e.pos)?;
        let mark = self.next;
        if mark >= MANY_REGISTERS && mark.saturating_sub(self.ground) >= 16 && self.is_apart(e) {
            return self.put_aside(e, d);
        }
        match &e.e {
            E::Paren(i) => self.ex(i, d)?,
            E::Ident(a) => self.load(*a, e.pos, d),
            E::This => self.load_this(e.pos, d),
            E::NewTarget => self.load_special(n::NEW_TARGET_VAR, d),
            E::ImportMeta => self.op(Op::ImportMeta { d }),
            E::Num(v) => self.number(d, *v),
            E::Str(s) => self.string(d, s),
            E::Big(s) => {
                let v = crate::bigint::BigInt::parse_literal(&s.to_rust());
                let k = self.constant(Constant::Big(Rc::new(v)));
                self.op(Op::K { d, k });
            }
            E::Bool(v) => self.op(Op::Bool { d, v: *v }),
            E::Null => self.op(Op::Null { d }),
            E::Regex(b, f) => {
                let k = self.constant(Constant::Regex(b.clone(), f.clone()));
                self.op(Op::Regex { d, k });
            }
            E::Template(q, x) => self.text(q, x, d)?,
            E::Tagged(..) | E::Call(..) => self.call(e, d)?,
            E::Array(items) => {
                let a = self.tmp();
                self.array(items, a)?;
                self.op(Op::Move { d, s: a });
            }
            E::Object(props) => {
                let o = self.tmp();
                self.object(props, o)?;
                self.op(Op::Move { d, s: o });
            }
            E::Function(f) => {
                self.place(e.pos);
                self.closure(f, f.name.unwrap_or(n::EMPTY), true, d);
            }
            E::Class(c) => self.class(c, c.name.unwrap_or(n::EMPTY), d)?,
            E::Unary(op, v) => self.unary(*op, v, d, e.pos)?,
            E::Update {
                prefix,
                inc,
                target,
            } => self.update(*inc, *prefix, target, Some(d), e.pos)?,
            E::Binary(op, a, b) => {
                // Sums lean to the left: go down without recursion.
                let mut todo = vec![(*op, &**b, e.pos)];
                let mut left = &**a;
                while let E::Binary(op, a, b) = &left.e {
                    todo.push((*op, b, left.pos));
                    left = a;
                }
                let (_, b, _) = todo[todo.len() - 1];
                let mut a = self.first(left, b)?;
                while let Some((op, b, pos)) = todo.pop() {
                    let to = if todo.is_empty() {
                        d
                    } else if a >= mark {
                        a
                    } else {
                        self.tmp()
                    };
                    let keep = self.next;
                    if !self.binary_with(op, to, a, b) {
                        let r = self.any(b)?;
                        self.place(pos);
                        self.binary(op, to, a, r);
                    }
                    self.next = keep;
                    a = to;
                }
            }
            E::Logical(op, a, b) => {
                let end = self.label();
                let t = self.tmp();
                let mut todo = vec![(*op, &**b)];
                let mut left = &**a;
                while let E::Logical(op, a, b) = &left.e {
                    // `(a || b) || c`: the ends are the same.
                    if *op != todo[todo.len() - 1].0 {
                        break;
                    }
                    todo.push((*op, b));
                    left = a;
                }
                self.ex(left, t)?;
                while let Some((op, b)) = todo.pop() {
                    self.op(match op {
                        LogOp::And => Op::JFalse { s: t, t: end },
                        LogOp::Or => Op::JTrue { s: t, t: end },
                        LogOp::Nullish => Op::JNotNullish { s: t, t: end },
                    });
                    self.ex(b, t)?;
                }
                self.set(end);
                self.op(Op::Move { d, s: t });
            }
            E::Assign(op, p, v) => self.assign(*op, p, v, Some(d), e.pos)?,
            E::Cond(a, b, c) => {
                let (no, end) = (self.label(), self.label());
                self.jump_if(a, false, no)?;
                self.next = mark;
                self.ex(b, d)?;
                self.jump(end);
                self.set(no);
                self.ex(c, d)?;
                self.set(end);
            }
            E::Seq(all) => {
                let (last, rest) = all.split_last().expect("something");
                rest.iter().try_for_each(|e| self.effect(e))?;
                self.ex(last, d)?;
            }
            E::Member(o, a, opt) => {
                let o = self.any(o)?;
                self.short(*opt, o);
                self.place(e.pos);
                self.get(d, o, *a);
            }
            E::Index(o, k, opt) => {
                let r = if *opt {
                    self.any(o)?
                } else {
                    self.first(o, k)?
                };
                self.short(*opt, r);
                if let E::Str(s) = &strip(k).e {
                    if s.as_index().is_none() {
                        let a = self.atoms.intern(s);
                        self.place(e.pos);
                        self.get(d, r, a);
                        self.next = mark;
                        return Ok(());
                    }
                }
                let k = self.any(k)?;
                self.place(e.pos);
                self.op(Op::GetAt { d, o: r, k });
            }
            E::Private(o, a, opt) => {
                let o = self.any(o)?;
                self.short(*opt, o);
                let k = self.tmp();
                self.load(*a, e.pos, k);
                self.place(e.pos);
                self.op(Op::GetPrivate { d, o, k });
            }
            E::PrivateIn(a, o) => {
                let o = self.any(o)?;
                let k = self.tmp();
                self.load(*a, e.pos, k);
                self.place(e.pos);
                self.op(Op::HasPrivate { d, o, k });
            }
            E::SuperMember(_) | E::SuperIndex(_) => {
                let Target::Super(o, k) = self.target(e)? else {
                    unreachable!()
                };
                self.place(e.pos);
                self.op(Op::SuperGet { d, o, k });
            }
            E::New(f, args) => {
                let base = self.tmp();
                self.tmp();
                self.ex(f, base)?;
                let n = self.args(args)?;
                self.place(e.pos);
                self.op(match n {
                    Some(n) => Op::New { d, base, n },
                    None => Op::NewSpread { d, base },
                });
            }
            E::SuperCall(args) => self.super_call(args, d, e.pos)?,
            E::Import(a, o) => {
                let s = self.tmp();
                self.ex(a, s)?;
                let options = self.tmp();
                match o {
                    Some(o) => self.ex(o, options)?,
                    None => self.op(Op::Undef { d: options }),
                }
                self.place(e.pos);
                self.op(Op::Import { d, s, options });
            }
            E::Chain(i) => {
                let (none, end) = (self.label(), self.label());
                self.shorts.push(none);
                let t = self.tmp();
                self.ex(i, t)?;
                self.shorts.pop();
                self.op(Op::Move { d, s: t });
                self.jump(end);
                self.set(none);
                self.op(Op::Undef { d });
                self.set(end);
            }
            E::Await(v) => {
                let s = self.any(v)?;
                self.place(e.pos);
                self.op(Op::Await { d, s });
            }
            E::Yield(v) => {
                let s = self.tmp();
                match v {
                    Some(v) => self.ex(v, s)?,
                    None => self.op(Op::Undef { d: s }),
                }
                self.place(e.pos);
                if self.is_async {
                    self.op(Op::Await { d: s, s });
                }
                self.op(Op::Yield { d: s, s });
                self.after_yield(s);
                self.op(Op::Move { d, s });
            }
            E::YieldStar(v) => self.yield_star(v, d, e.pos)?,
        }
        self.next = mark;
        Ok(())
    }

    fn yield_star(&mut self, v: &Expr, d: R, pos: u32) -> PResult<()> {
        let it = self.tmp();
        let (_, how) = (self.tmp(), self.tmp());
        self.ex(v, it)?;
        self.place(pos);
        self.op(if self.is_async {
            Op::AsyncIter { d: it, s: it }
        } else {
            Op::Iter { d: it, s: it }
        });
        let (got, r) = (self.tmp(), self.tmp());
        self.op(Op::Undef { d: got });
        self.op(Op::Int { d: how, v: 0 });
        let (again, done, end) = (self.label(), self.label(), self.label());
        self.set(again);
        self.op(Op::Delegate { it, s: got, d: r });
        if self.is_async {
            self.op(Op::Await { d: r, s: r });
        }
        self.op(Op::DelegateDone { it, d: r, t: done });
        self.op(Op::YieldStar { d: got, s: r, it });
        self.jump(again);
        self.set(done);
        self.op(Op::JLtI {
            a: how,
            v: 2,
            t: end,
        });
        self.return_value(r);
        self.set(end);
        self.op(Op::Move { d, s: r });
        Ok(())
    }

    /// `a?.b`: nothing more happens if `a` is null or undefined.
    fn short(&mut self, optional: bool, r: R) {
        if let (true, Some(t)) = (optional, self.shorts.last().copied()) {
            self.op(Op::JNullish { s: r, t });
        }
    }

    pub fn get(&mut self, d: R, o: R, a: Atom) {
        let ic = self.cache(a);
        self.op(if a == n::LENGTH {
            Op::Length { d, o, ic }
        } else {
            Op::Get { d, o, ic }
        });
    }

    fn text(&mut self, q: &[Quasi], x: &[Expr], d: R) -> PResult<()> {
        let from = self.next;
        for (i, piece) in q.iter().enumerate() {
            if self.next - from > 60 {
                // Join what there is so far.
                let n = self.next - from;
                self.op(Op::Text { d: from, from, n });
                self.next = from + 1;
            }
            let s = piece.cooked.as_ref().expect("checked");
            if !s.is_empty() || (i == 0 && x.is_empty()) {
                let t = self.tmp();
                self.string(t, s);
            }
            if let Some(e) = x.get(i) {
                let t = self.tmp();
                self.ex(e, t)?;
                self.place(e.pos);
                self.op(Op::ToText { d: t, s: t });
            }
        }
        let n = self.next - from;
        self.op(Op::Text { d, from, n });
        Ok(())
    }

    fn array(&mut self, items: &[Item], a: R) -> PResult<()> {
        let room = items.len() as u32;
        self.op(Op::NewArray { d: a, room });
        for i in items {
            let mark = self.next;
            match i {
                Item::Hole => self.op(Op::PushHole { a }),
                Item::One(e) => {
                    let s = self.any(e)?;
                    self.op(Op::Push { a, s });
                }
                Item::Spread(e) => {
                    let s = self.any(e)?;
                    self.place(e.pos);
                    self.op(Op::PushAll { a, s });
                }
            }
            self.next = mark;
        }
        Ok(())
    }

    /// The name of a property, in a register. Says which it is, if known.
    fn key(&mut self, k: &PropName) -> PResult<(R, Option<Atom>)> {
        let r = self.tmp();
        let name = match k {
            PropName::Name(a) => {
                let s = self.atoms.str(*a).clone();
                self.string(r, &s);
                Some(*a)
            }
            PropName::Index(i) => {
                self.number(r, *i as f64);
                Some(self.atoms.intern_str(&i.to_string()))
            }
            PropName::Computed(e) => {
                self.ex(e, r)?;
                self.place(e.pos);
                self.op(Op::ToKey { d: r, s: r });
                None
            }
            PropName::Private(a) => {
                self.load(*a, u32::MAX, r);
                Some(*a)
            }
        };
        Ok((r, name))
    }

    fn method(&mut self, k: R, name: Option<Atom>, f: &Rc<Func>, prefix: u8, home: R) -> R {
        let d = self.tmp();
        let shown = match (name, prefix) {
            (Some(a), 0) => a,
            (Some(a), _) => {
                let p = if prefix == 1 { "get " } else { "set " };
                let s = crate::string::JsStr::concat(&p.into(), self.atoms.str(a));
                self.atoms.intern(&s)
            }
            (None, _) => n::EMPTY,
        };
        self.closure(f, shown, false, d);
        if name.is_none() {
            self.op(Op::NameFn { f: d, k, prefix });
        }
        if self.uses_home(f) {
            self.op(Op::SetHome { f: d, home });
        }
        d
    }

    fn object(&mut self, props: &[Prop], o: R) -> PResult<()> {
        let room = props.len().min(64) as u8;
        self.op(Op::NewObject { d: o, room });
        for p in props {
            let mark = self.next;
            match p {
                Prop::KeyValue(PropName::Name(a), v) => {
                    let s = if is_anonymous(v) {
                        let s = self.tmp();
                        self.named(v, Some(*a), s)?;
                        s
                    } else {
                        self.any(v)?
                    };
                    let ic = self.cache(*a);
                    self.op(Op::Define { o, s, ic });
                }
                Prop::KeyValue(k, v) => {
                    let (k, name) = self.key(k)?;
                    let s = self.tmp();
                    self.named(v, name, s)?;
                    if name.is_none() && is_anonymous(v) {
                        self.op(Op::NameFn { f: s, k, prefix: 0 });
                    }
                    self.op(Op::DefineAt { o, k, s });
                }
                Prop::Shorthand(a, pos) => {
                    let s = match self.register_of(*a, *pos) {
                        Some(r) => r,
                        None => {
                            let t = self.tmp();
                            self.load(*a, *pos, t);
                            t
                        }
                    };
                    let ic = self.cache(*a);
                    self.op(Op::Define { o, s, ic });
                }
                Prop::Method(k, f) | Prop::Getter(k, f) | Prop::Setter(k, f) => {
                    let kind = match p {
                        Prop::Getter(..) => 1,
                        Prop::Setter(..) => 2,
                        _ => 0,
                    };
                    let (k, name) = self.key(k)?;
                    let f = self.method(k, name, f, kind, o);
                    self.op(Op::Method { o, k, f, kind });
                }
                Prop::Proto(v) => {
                    let s = self.any(v)?;
                    self.op(Op::SetProto { o, s });
                }
                Prop::Spread(v) => {
                    let s = self.any(v)?;
                    self.place(v.pos);
                    self.op(Op::Spread { o, s });
                }
                Prop::CoverInit(_, _, pos) => {
                    self.place(*pos);
                    self.fail("Invalid shorthand property initializer");
                }
            }
            self.next = mark;
        }
        Ok(())
    }

    fn unary(&mut self, op: UnOp, v: &Expr, d: R, pos: u32) -> PResult<()> {
        match op {
            UnOp::TypeOf => {
                let s = match &strip(v).e {
                    E::Ident(a) => {
                        let t = self.tmp();
                        self.load_as(*a, v.pos, t, true);
                        t
                    }
                    _ => self.any(v)?,
                };
                self.op(Op::TypeOf { d, s });
            }
            UnOp::Void => {
                self.effect(v)?;
                self.op(Op::Undef { d });
            }
            UnOp::Delete => self.delete(strip(v), d, pos)?,
            UnOp::Neg => {
                if let E::Num(x) = v.e {
                    self.number(d, -x);
                    return Ok(());
                }
                let s = self.any(v)?;
                self.place(pos);
                self.op(Op::Neg { d, s });
            }
            _ => {
                let s = self.any(v)?;
                self.place(pos);
                self.op(match op {
                    UnOp::Plus => Op::ToNumber { d, s },
                    UnOp::BitNot => Op::BitNot { d, s },
                    _ => Op::Not { d, s },
                });
            }
        }
        Ok(())
    }

    fn delete(&mut self, v: &Expr, d: R, pos: u32) -> PResult<()> {
        match &v.e {
            E::Ident(a) => {
                let f = self.find(*a, u32::MAX);
                let end = self.label();
                self.try_withs(*a, &f.withs, end, |c, o, name, _| {
                    c.op(Op::WithDelete { d, o, name });
                });
                match f.place {
                    Place::Global => {
                        let name = self.name(*a);
                        self.op(Op::DeleteGlobal { d, name });
                    }
                    _ => self.op(Op::Bool { d, v: false }),
                }
                self.set(end);
            }
            E::Member(..) | E::Index(..) => {
                let (o, k) = match &v.e {
                    E::Member(o, a, opt) => {
                        let o = self.any(o)?;
                        self.short(*opt, o);
                        let k = self.tmp();
                        let s = self.atoms.str(*a).clone();
                        self.string(k, &s);
                        (o, k)
                    }
                    E::Index(o, k, opt) => {
                        let o = self.first(o, k)?;
                        self.short(*opt, o);
                        (o, self.any(k)?)
                    }
                    _ => unreachable!(),
                };
                self.place(pos);
                self.op(Op::Delete { d, o, k });
            }
            E::SuperMember(_) | E::SuperIndex(_) => {
                if let E::SuperIndex(k) = &v.e {
                    self.this(pos);
                    self.any(k)?;
                } else {
                    self.this(pos);
                }
                // There is no deleting through `super`.
                let name = self.name(n::SUPER);
                self.op(Op::DeleteGlobal { d, name });
            }
            E::Chain(i) => {
                let (none, end) = (self.label(), self.label());
                self.shorts.push(none);
                self.delete(strip(i), d, pos)?;
                self.shorts.pop();
                self.jump(end);
                self.set(none);
                self.op(Op::Bool { d, v: true });
                self.set(end);
            }
            _ => {
                self.effect(v)?;
                self.op(Op::Bool { d, v: true });
            }
        }
        Ok(())
    }

    // ---- calls ----

    /// Arguments into the next registers: how many, or `None` if they are in
    /// one array.
    fn args(&mut self, args: &[Item]) -> PResult<Option<u8>> {
        if args.len() > 60 || args.iter().any(|a| matches!(a, Item::Spread(_))) {
            let a = self.tmp();
            self.array(args, a)?;
            return Ok(None);
        }
        for a in args {
            if let Item::One(e) = a {
                let t = self.tmp();
                self.ex(e, t)?;
            }
        }
        Ok(Some(args.len() as u8))
    }

    /// The function to call into `base` and its `this` into the next one.
    fn callee(&mut self, f: &Expr, base: R) -> PResult<()> {
        let this = base + 1;
        match &f.e {
            E::Paren(i) => match &i.e {
                E::Chain(c) => {
                    let (none, end) = (self.label(), self.label());
                    self.shorts.push(none);
                    self.callee(c, base)?;
                    self.shorts.pop();
                    self.jump(end);
                    self.set(none);
                    self.op(Op::Undef { d: base });
                    self.op(Op::Undef { d: this });
                    self.set(end);
                }
                E::Member(..) | E::Index(..) | E::Private(..) | E::Paren(_) => {
                    self.callee(i, base)?
                }
                _ => {
                    self.ex(i, base)?;
                    self.op(Op::Undef { d: this });
                }
            },
            E::Member(o, a, opt) => {
                self.ex(o, this)?;
                self.short(*opt, this);
                self.place(f.pos);
                self.get(base, this, *a);
            }
            E::Index(o, k, opt) => {
                self.ex(o, this)?;
                self.short(*opt, this);
                let k = self.any(k)?;
                self.place(f.pos);
                self.op(Op::GetAt {
                    d: base,
                    o: this,
                    k,
                });
            }
            E::Private(o, a, opt) => {
                self.ex(o, this)?;
                self.short(*opt, this);
                let k = self.tmp();
                self.load(*a, f.pos, k);
                self.op(Op::GetPrivate {
                    d: base,
                    o: this,
                    k,
                });
            }
            E::SuperMember(_) | E::SuperIndex(_) => {
                self.ex(f, base)?;
                self.load_this(f.pos, this);
            }
            E::Ident(a) => {
                let found = self.find(*a, f.pos);
                if found.withs.is_empty() {
                    self.load(*a, f.pos, base);
                    self.op(Op::Undef { d: this });
                } else {
                    // A function from a `with` object is its method.
                    let end = self.label();
                    self.try_withs(*a, &found.withs, end, |c, o, name, is_this| {
                        c.op(Op::WithGet { d: base, o, name });
                        c.op(if is_this {
                            Op::Move { d: this, s: o }
                        } else {
                            Op::Undef { d: this }
                        });
                    });
                    self.load_plain(*a, f.pos, base);
                    self.op(Op::Undef { d: this });
                    self.set(end);
                }
            }
            _ => {
                self.ex(f, base)?;
                self.op(Op::Undef { d: this });
            }
        }
        self.next = base + 2;
        Ok(())
    }

    fn call(&mut self, e: &Expr, d: R) -> PResult<()> {
        let base = self.tmp();
        self.tmp();
        match &e.e {
            E::Tagged(f, q, x) => {
                self.callee(f, base)?;
                let t = self.tmp();
                let template = Template {
                    cooked: q.iter().map(|q| q.cooked.clone()).collect(),
                    raw: q.iter().map(|q| q.raw.clone()).collect(),
                    object: Cell::new(None),
                };
                let k = self.constant(Constant::Template(Rc::new(template)));
                self.op(Op::TemplateObject { d: t, k });
                for e in x {
                    let t = self.tmp();
                    self.ex(e, t)?;
                }
                self.place(e.pos);
                if x.len() > 200 {
                    self.fail("Too many values in a template");
                }
                let n = x.len() as u8 + 1;
                self.op(Op::Call { d, base, n });
            }
            E::Call(f, args, opt) => {
                self.callee(f, base)?;
                self.short(*opt, base);
                let n = self.args(args)?;
                self.place(e.pos);
                let eval = matches!(f.e, E::Ident(n::EVAL)) && !opt;
                let k = if eval { self.eval_scope() } else { 0 };
                self.op(match n {
                    Some(n) if eval => Op::Eval { d, base, n, k },
                    None if eval => Op::EvalSpread { d, base, k },
                    Some(n) => Op::Call { d, base, n },
                    None => Op::CallSpread { d, base },
                });
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    fn super_call(&mut self, args: &[Item], d: R, pos: u32) -> PResult<()> {
        let nt = self.tmp();
        self.load_special(n::NEW_TARGET_VAR, nt);
        let me = self.tmp();
        self.load_special(n::FN_VAR, me);
        let base = self.tmp();
        let this = self.tmp();
        self.op(Op::SuperClass { d: base, f: me });
        let n = self.args(args)?;
        self.place(pos);
        self.op(match n {
            Some(n) => Op::Super {
                d: base,
                base,
                n,
                nt,
            },
            None => Op::SuperSpread { d: base, base, nt },
        });
        let f = self.find(n::THIS_VAR, u32::MAX);
        self.fetch(f.place, this);
        self.op(Op::CheckUnset { s: this });
        match f.place {
            Place::Reg(d) => self.op(Op::Move { d, s: base }),
            Place::Env { depth, slot } => self.op(Op::SetEnv {
                s: base,
                depth,
                slot,
            }),
            _ => {}
        }
        self.next = this;
        self.init_fields(me, base);
        self.op(Op::Move { d, s: base });
        Ok(())
    }

    // ---- conditions ----

    /// Go to `t` if `e` is true (or false, if not `sense`).
    pub fn jump_if(&mut self, e: &Expr, sense: bool, t: L) -> PResult<()> {
        self.deep(e.pos)?;
        let mark = self.next;
        match &e.e {
            E::Paren(i) => self.jump_if(i, sense, t)?,
            E::Bool(v) => {
                if *v == sense {
                    self.jump(t);
                }
            }
            E::Unary(UnOp::Not, i) => self.jump_if(i, !sense, t)?,
            E::Logical(op, a, b) if *op != LogOp::Nullish => {
                if (*op == LogOp::Or) == sense {
                    // Either alone is enough.
                    self.jump_if(a, sense, t)?;
                    self.jump_if(b, sense, t)?;
                } else {
                    let no = self.label();
                    self.jump_if(a, !sense, no)?;
                    self.jump_if(b, sense, t)?;
                    self.set(no);
                }
            }
            E::Binary(op, x, y) => {
                use BinOp::*;
                if !matches!(op, Lt | Le | Gt | Ge | Eq | Ne | SEq | SNe) {
                    let s = self.any(e)?;
                    self.jump_value(s, sense, t);
                    self.next = mark;
                    return Ok(());
                }
                let a = self.first(x, y)?;
                if let Some(v) = small(y) {
                    let o = match (op, sense) {
                        (Lt, true) => Some(Op::JLtI { a, v, t }),
                        (Lt, false) => Some(Op::JNotLtI { a, v, t }),
                        (SEq, true) | (SNe, false) => Some(Op::JSEqI { a, v, t }),
                        (SNe, true) | (SEq, false) => Some(Op::JSNeI { a, v, t }),
                        (Le, true) => Some(Op::JLeI { a, v, t }),
                        (Le, false) => Some(Op::JNotLeI { a, v, t }),
                        (Gt, true) => Some(Op::JGtI { a, v, t }),
                        (Gt, false) => Some(Op::JNotGtI { a, v, t }),
                        (Ge, true) => Some(Op::JGeI { a, v, t }),
                        (Ge, false) => Some(Op::JNotGeI { a, v, t }),
                        (Eq, true) | (Ne, false) => Some(Op::JEqI { a, v, t }),
                        (Ne, true) | (Eq, false) => Some(Op::JNeI { a, v, t }),
                        _ => None,
                    };
                    if let Some(o) = o {
                        self.place(e.pos);
                        self.op(o);
                        self.next = mark;
                        return Ok(());
                    }
                }
                let is_null = matches!(strip(y).e, E::Null);
                let is_undefined = matches!(strip(y).e, E::Ident(n::N_UNDEFINED))
                    && matches!(self.find(n::N_UNDEFINED, 0).place, Place::Global);
                if is_null || is_undefined {
                    let s = a;
                    let o = match (op, sense) {
                        (Eq, true) | (Ne, false) => Some(Op::JNullish { s, t }),
                        (Ne, true) | (Eq, false) => Some(Op::JNotNullish { s, t }),
                        (SEq, true) | (SNe, false) if is_null => Some(Op::JNull { s, t }),
                        (SNe, true) | (SEq, false) if is_null => Some(Op::JNotNull { s, t }),
                        (SEq, true) | (SNe, false) => Some(Op::JUndef { s, t }),
                        (SNe, true) | (SEq, false) => Some(Op::JNotUndef { s, t }),
                        _ => None,
                    };
                    if let Some(o) = o {
                        self.op(o);
                        self.next = mark;
                        return Ok(());
                    }
                }
                let b = self.any(y)?;
                self.place(e.pos);
                self.op(match (op, sense) {
                    (Lt, true) => Op::JLt { a, b, t },
                    (Le, true) => Op::JLe { a, b, t },
                    (Gt, true) => Op::JGt { a, b, t },
                    (Ge, true) => Op::JGe { a, b, t },
                    (Lt, false) => Op::JNotLt { a, b, t },
                    (Le, false) => Op::JNotLe { a, b, t },
                    (Gt, false) => Op::JNotGt { a, b, t },
                    (Ge, false) => Op::JNotGe { a, b, t },
                    (Eq, true) | (Ne, false) => Op::JEq { a, b, t },
                    (Ne, true) | (Eq, false) => Op::JNe { a, b, t },
                    (SEq, true) | (SNe, false) => Op::JSEq { a, b, t },
                    _ => Op::JSNe { a, b, t },
                });
            }
            _ => {
                let s = self.any(e)?;
                self.jump_value(s, sense, t);
            }
        }
        self.next = mark;
        Ok(())
    }

    fn jump_value(&mut self, s: R, sense: bool, t: L) {
        self.op(if sense {
            Op::JTrue { s, t }
        } else {
            Op::JFalse { s, t }
        });
    }

    // ---- assignments ----

    fn target(&mut self, e: &Expr) -> PResult<Target> {
        Ok(match &e.e {
            E::Paren(i) => self.target(i)?,
            E::Ident(a) => self.name_target(*a, e.pos),
            E::Member(o, a, _) => Target::Member(self.kept(o)?, *a),
            E::Index(o, k, _) => {
                let o = self.kept(o)?;
                let r = self.tmp();
                self.ex(k, r)?;
                Target::Index(o, r)
            }
            E::Private(o, a, _) => {
                let o = self.kept(o)?;
                let k = self.tmp();
                self.load(*a, e.pos, k);
                Target::Private(o, k)
            }
            E::SuperMember(_) | E::SuperIndex(_) => {
                let o = self.tmp();
                let this = self.tmp();
                let k = self.tmp();
                self.load_this(e.pos, this);
                match &e.e {
                    E::SuperIndex(i) => self.ex(i, k)?,
                    E::SuperMember(a) => {
                        let s = self.atoms.str(*a).clone();
                        self.string(k, &s);
                    }
                    _ => {}
                }
                self.load_special(n::FN_VAR, o);
                self.op(Op::SuperBase { d: o, f: o });
                Target::Super(o, k)
            }
            _ => {
                self.effect(e)?;
                self.place(e.pos);
                let name = self.name(n::EMPTY);
                self.op(Op::ConstError { name });
                Target::Wrong
            }
        })
    }

    pub fn name_target(&mut self, a: Atom, pos: u32) -> Target {
        let f = self.find(a, pos);
        if f.withs.is_empty() {
            return Target::Var(a, pos);
        }
        let held = self.tmp();
        self.op(Op::Undef { d: held });
        let end = self.label();
        self.try_withs(a, &f.withs, end, |c, o, _, _| {
            c.op(Op::Move { d: held, s: o });
        });
        self.set(end);
        Target::Held(a, pos, held)
    }

    /// Run one of two pieces of code: for a name found in an object, or not.
    fn held(
        &mut self,
        a: Atom,
        h: R,
        found: impl FnOnce(&mut Self, u32),
        not: impl FnOnce(&mut Self),
    ) {
        let (no, end) = (self.label(), self.label());
        self.op(Op::JUndef { s: h, t: no });
        let name = self.name(a);
        found(self, name);
        self.jump(end);
        self.set(no);
        not(self);
        self.set(end);
    }

    /// Before a changed property is read, its object is looked at.
    fn check_base(&mut self, t: &Target, pos: u32) {
        if let Target::Index(o, _) = *t {
            self.place(pos);
            self.op(Op::NeedBase { s: o });
        }
    }

    /// A value that stays what it is while more is worked out.
    pub fn kept(&mut self, e: &Expr) -> PResult<R> {
        if let E::This = strip(e).e {
            return self.any(e);
        }
        let d = self.tmp();
        self.ex(e, d)?;
        Ok(d)
    }

    fn read(&mut self, t: &Target, d: R, pos: u32) {
        self.place(pos);
        match *t {
            Target::Var(a, p) => self.load(a, p, d),
            Target::Held(a, p, h) => self.held(
                a,
                h,
                |c, name| c.op(Op::WithGet { d, o: h, name }),
                |c| c.load_plain(a, p, d),
            ),
            Target::Member(o, a) => self.get(d, o, a),
            Target::Index(o, k) => {
                self.op(Op::ToKey { d: k, s: k });
                self.op(Op::GetAt { d, o, k });
            }
            Target::Private(o, k) => self.op(Op::GetPrivate { d, o, k }),
            Target::Super(o, k) => {
                self.op(Op::ToKey { d: k, s: k });
                self.op(Op::SuperGet { d, o, k });
            }
            // The error came already.
            Target::Wrong => {}
        }
    }

    pub fn write(&mut self, t: &Target, s: R, pos: u32) {
        self.place(pos);
        match *t {
            Target::Var(a, p) => self.store(a, p, s, How::Assign),
            Target::Held(a, p, h) => self.held(
                a,
                h,
                |c, name| c.op(Op::WithSet { o: h, s, name }),
                |c| c.store_plain(a, p, s),
            ),
            Target::Member(o, a) => {
                let ic = self.cache(a);
                self.op(Op::Set { o, s, ic });
            }
            Target::Index(o, k) => self.op(Op::SetAt { o, k, s }),
            Target::Private(o, k) => self.op(Op::SetPrivate { o, k, s }),
            Target::Super(o, k) => self.op(Op::SuperSet { o, k, s }),
            // The error came already.
            Target::Wrong => {}
        }
    }

    /// `want`: the register the value should also go to.
    fn assign(
        &mut self,
        op: AssignOp,
        p: &Pat,
        v: &Expr,
        want: Option<R>,
        pos: u32,
    ) -> PResult<()> {
        let t = match p {
            Pat::Array(..) | Pat::Object(..) => {
                let r = self.kept(v)?;
                self.bind(p, r, How::Assign)?;
                if let Some(d) = want {
                    self.op(Op::Move { d, s: r });
                }
                return Ok(());
            }
            Pat::Ident(a, p) => self.name_target(*a, *p),
            Pat::Target(e) => {
                // `o.x = v` reads better from where they are.
                if let (E::Member(o, a, _), AssignOp::Plain) = (&e.e, op) {
                    let o = self.first(o, v)?;
                    let s = self.any(v)?;
                    self.place(e.pos);
                    let ic = self.cache(*a);
                    self.op(Op::Set { o, s, ic });
                    if let Some(d) = want {
                        self.op(Op::Move { d, s });
                    }
                    return Ok(());
                }
                if let (E::Index(o, k, _), AssignOp::Plain) = (&e.e, op) {
                    let both = changes(k, 3) || changes(v, 3);
                    let o = if both { self.kept(o)? } else { self.any(o)? };
                    let k = self.first(k, v)?;
                    let s = self.any(v)?;
                    self.place(e.pos);
                    self.op(Op::SetAt { o, k, s });
                    if let Some(d) = want {
                        self.op(Op::Move { d, s });
                    }
                    return Ok(());
                }
                self.target(e)?
            }
        };
        let own = match t {
            Target::Var(a, p) => {
                let fixed = matches!(
                    self.find(a, p).kind,
                    crate::resolve::VarKind::Const | crate::resolve::VarKind::FnName
                );
                self.register_of(a, p).filter(|_| !fixed)
            }
            _ => None,
        };
        let name = match t {
            Target::Var(a, _) | Target::Held(a, ..) => {
                // Not for `(f) = function() {}`.
                matches!(p, Pat::Ident(..)).then_some(a)
            }
            _ => None,
        };
        if op != AssignOp::Plain {
            self.check_base(&t, pos);
        }
        match op {
            AssignOp::Plain => {
                if let (Some(r), true) = (own, writes_late(v)) {
                    self.named(v, name, r)?;
                    if let Some(d) = want {
                        self.op(Op::Move { d, s: r });
                    }
                    return Ok(());
                }
                let r = self.tmp();
                self.named(v, name, r)?;
                self.write(&t, r, pos);
                if let Some(d) = want {
                    self.op(Op::Move { d, s: r });
                }
            }
            AssignOp::Bin(op) => {
                if let Some(r) = own {
                    if !changes(v, 4) {
                        if !self.binary_with(op, r, r, v) {
                            let b = self.any(v)?;
                            self.place(pos);
                            self.binary(op, r, r, b);
                        }
                        if let Some(d) = want {
                            self.op(Op::Move { d, s: r });
                        }
                        return Ok(());
                    }
                }
                let r = self.tmp();
                self.read(&t, r, pos);
                if !self.binary_with(op, r, r, v) {
                    let b = self.any(v)?;
                    self.place(pos);
                    self.binary(op, r, r, b);
                }
                self.write(&t, r, pos);
                if let Some(d) = want {
                    self.op(Op::Move { d, s: r });
                }
            }
            AssignOp::Log(op) => {
                let r = self.tmp();
                self.read(&t, r, pos);
                let end = self.label();
                self.op(match op {
                    LogOp::And => Op::JFalse { s: r, t: end },
                    LogOp::Or => Op::JTrue { s: r, t: end },
                    LogOp::Nullish => Op::JNotNullish { s: r, t: end },
                });
                self.named(v, name, r)?;
                self.write(&t, r, pos);
                self.set(end);
                if let Some(d) = want {
                    self.op(Op::Move { d, s: r });
                }
            }
        }
        Ok(())
    }

    /// The register of a variable that may be changed right there.
    fn own_register(&self, e: &Expr) -> Option<R> {
        use crate::resolve::VarKind::*;
        let E::Ident(a) = strip(e).e else { return None };
        if matches!(self.find(a, e.pos).kind, Const | FnName) {
            return None;
        }
        self.register_of(a, strip(e).pos)
    }

    fn update(
        &mut self,
        inc: bool,
        prefix: bool,
        target: &Expr,
        want: Option<R>,
        pos: u32,
    ) -> PResult<()> {
        let step = |d: R, s: R| {
            if inc {
                Op::Inc { d, s }
            } else {
                Op::Dec { d, s }
            }
        };
        let t = self.target(target)?;
        self.check_base(&t, pos);
        if let Target::Var(a, p) = t {
            let kind = self.find(a, p).kind;
            let fixed = matches!(
                kind,
                crate::resolve::VarKind::Const | crate::resolve::VarKind::FnName
            );
            if let (Some(r), false) = (self.register_of(a, p), fixed) {
                self.place(pos);
                match want {
                    None => self.op(step(r, r)),
                    Some(d) if prefix => {
                        self.op(step(r, r));
                        self.op(Op::Move { d, s: r });
                    }
                    Some(d) => {
                        // `x = x++` must end with the old value.
                        let old = if d == r { self.tmp() } else { d };
                        self.op(if inc {
                            Op::PostInc { d: old, s: r }
                        } else {
                            Op::PostDec { d: old, s: r }
                        });
                        if old != d {
                            self.op(Op::Move { d, s: old });
                        }
                    }
                }
                return Ok(());
            }
        }
        let r = self.tmp();
        self.read(&t, r, pos);
        let new = self.tmp();
        if !prefix && want.is_some() {
            self.op(Op::ToNumeric { d: r, s: r });
        }
        self.op(step(new, r));
        self.write(&t, new, pos);
        if let Some(d) = want {
            self.op(Op::Move {
                d,
                s: if prefix { new } else { r },
            });
        }
        Ok(())
    }

    // ---- patterns ----

    fn element(&mut self, e: &PatElem, v: R, t: Option<Target>, how: How) -> PResult<()> {
        if let Some(i) = &e.init {
            let given = self.label();
            self.op(Op::JNotUndef { s: v, t: given });
            self.named(i, single_name(&e.pat), v)?;
            self.set(given);
        }
        match t {
            Some(t) => {
                let pos = match &e.pat {
                    Pat::Target(e) => e.pos,
                    _ => 0,
                };
                self.write(&t, v, pos);
                Ok(())
            }
            None => self.bind(&e.pat, v, how),
        }
    }

    /// What a pattern assigns to is worked out before the value is fetched.
    fn early_target(&mut self, p: &Pat, how: How) -> PResult<Option<Target>> {
        match p {
            Pat::Target(e) => Ok(Some(self.target(e)?)),
            Pat::Ident(a, pos) if how != How::Init => match self.name_target(*a, *pos) {
                Target::Var(..) => Ok(None),
                t => Ok(Some(t)),
            },
            _ => Ok(None),
        }
    }

    /// Give a pattern its value, which is in register `v`.
    pub fn bind(&mut self, p: &Pat, v: R, how: How) -> PResult<()> {
        self.deep(0)?;
        let mark = self.next;
        match p {
            Pat::Ident(a, pos) => {
                let at = if how == How::Init { u32::MAX } else { *pos };
                self.store(*a, at, v, how);
            }
            Pat::Target(e) => {
                let t = self.target(e)?;
                self.write(&t, v, e.pos);
            }
            Pat::Array(items, rest, pos) => {
                self.place(*pos);
                // It takes three registers.
                let [it, ..] = [self.tmp(), self.tmp(), self.tmp()];
                self.op(Op::Iter { d: it, s: v });
                self.with_iterator(it, false, |c| {
                    for e in items {
                        let mark = c.next;
                        let target = match e {
                            Some(e) => c.early_target(&e.pat, how)?,
                            None => None,
                        };
                        let r = c.tmp();
                        let (none, end) = (c.label(), c.label());
                        c.op(Op::Step { it, d: r, t: none });
                        c.jump(end);
                        c.set(none);
                        c.op(Op::Undef { d: r });
                        c.set(end);
                        if let Some(e) = e {
                            c.element(e, r, target, how)?;
                        }
                        c.next = mark;
                    }
                    if let Some(p) = rest {
                        let target = c.early_target(p, how)?;
                        let r = c.tmp();
                        c.op(Op::StepAll { it, d: r });
                        match target {
                            Some(t) => c.write(&t, r, *pos),
                            None => c.bind(p, r, how)?,
                        }
                    }
                    Ok(())
                })?;
                self.close_plain(it);
            }
            Pat::Object(props, rest, pos) => {
                self.place(*pos);
                self.op(Op::NeedObject { s: v });
                let from = self.next;
                let many = props.len() > 40;
                if rest.is_some() && many {
                    self.tmp();
                    self.op(Op::NewArray { d: from, room: 0 });
                } else if rest.is_some() {
                    // The names taken so far, side by side.
                    props.iter().for_each(|_| {
                        self.tmp();
                    });
                }
                for (i, (k, e)) in props.iter().enumerate() {
                    let mark = self.next;
                    if let (PropName::Name(a), None) = (k, rest) {
                        let target = self.early_target(&e.pat, how)?;
                        // A plain variable can take the value right away.
                        let r = self.tmp();
                        self.place(*pos);
                        self.get(r, v, *a);
                        self.element(e, r, target, how)?;
                        self.next = mark;
                        continue;
                    }
                    let (key, _) = self.key(k)?;
                    if rest.is_some() {
                        if many {
                            self.op(Op::Push { a: from, s: key });
                        } else {
                            let d = from + i as R;
                            self.op(Op::Move { d, s: key });
                        }
                    }
                    let target = self.early_target(&e.pat, how)?;
                    let r = self.tmp();
                    self.place(*pos);
                    self.op(Op::GetAt { d: r, o: v, k: key });
                    self.element(e, r, target, how)?;
                    self.next = mark;
                }
                if let Some(p) = rest {
                    let target = self.early_target(p, how)?;
                    let d = self.tmp();
                    let n = if many { 255 } else { props.len() as u8 };
                    self.op(Op::Rest { d, s: v, from, n });
                    match target {
                        Some(t) => self.write(&t, d, *pos),
                        None => self.bind(p, d, how)?,
                    }
                }
            }
        }
        self.next = mark;
        Ok(())
    }

    fn close_plain(&mut self, it: R) {
        self.op(Op::Close { it, quiet: false });
    }

    // ---- classes ----

    pub fn class(&mut self, c: &Rc<Class>, name: Atom, d: R) -> PResult<()> {
        let mark = self.next;
        let strict = std::mem::replace(&mut self.code.strict, true);
        // Made here, so that it survives the class's own scope.
        let class = self.tmp();
        let proto = self.tmp();
        let scoped = !self.unit.info.scopes[c.scope as usize].vars.is_empty();
        if scoped {
            self.enter_scope(c.scope);
        }
        let hidden = |c: &mut Self, a: Atom, s: R| c.store(a, u32::MAX, s, How::Init);
        for a in &c.privates {
            let t = self.tmp();
            let name = self.name(*a);
            self.op(Op::NewPrivate { d: t, name });
            hidden(self, *a, t);
            self.next = t;
        }
        let p = self.tmp();
        if let Some(e) = &c.parent {
            self.ex(e, p)?;
        }
        self.place(c.start);
        let derived = c.parent.is_some();
        let ctor = match &c.ctor {
            Some(f) => self.class_proto(f, name, c),
            None => {
                let kind = if derived {
                    FnKind::DerivedCtor
                } else {
                    FnKind::Ctor
                };
                Rc::new(Proto {
                    realm: Default::default(),
                    name,
                    kind,
                    is_async: false,
                    is_gen: false,
                    strict: true,
                    length: 0,
                    start: c.start,
                    end: c.end,
                    source: self.unit.source.clone(),
                    pending: std::cell::RefCell::new(Some(Pending::DefaultCtor(derived))),
                    code: Default::default(),
                })
            }
        };
        let k = self.constant(Constant::Function(ctor));
        self.op(Op::Class {
            d: class,
            p,
            derived,
            k,
        });
        for m in &c.members {
            let mark = self.next;
            match m {
                Member::ComputedKey(a, e) => {
                    let t = self.tmp();
                    self.ex(e, t)?;
                    self.place(e.pos);
                    self.op(Op::ToKey { d: t, s: t });
                    hidden(self, *a, t);
                }
                Member::Method {
                    key,
                    kind,
                    is_static,
                    func,
                    keep,
                } => {
                    let o = if *is_static { class } else { proto };
                    let kind = *kind as u8;
                    let (k, name) = self.key(key)?;
                    let f = self.method(k, name, func, kind, o);
                    if let Some(a) = keep {
                        hidden(self, *a, f);
                    } else if let PropName::Private(_) = key {
                        self.op(Op::AddPrivateMethod { o, k, f, kind });
                    } else {
                        let kind = kind + 4;
                        self.op(Op::Method { o, k, f, kind });
                    }
                }
            }
            self.next = mark;
        }
        if let Some(f) = &c.fields {
            let t = self.tmp();
            self.closure(f, n::CLASS_FIELDS, false, t);
            self.op(Op::SetHome { f: t, home: proto });
            self.op(Op::SetFields { class, f: t });
            self.next = t;
        }
        if let Some(a) = c.name {
            if scoped {
                hidden(self, a, class);
            }
        }
        if let Some(f) = &c.statics {
            let base = self.tmp();
            let this = self.tmp();
            self.closure(f, n::STATIC_INIT, false, base);
            self.op(Op::SetHome {
                f: base,
                home: class,
            });
            self.op(Op::Move { d: this, s: class });
            self.op(Op::Call {
                d: base,
                base,
                n: 0,
            });
        }
        if scoped {
            self.leave_scope();
        }
        self.code.strict = strict;
        self.op(Op::Move { d, s: class });
        self.next = mark;
        Ok(())
    }

    /// A class's constructor shows the text of the whole class.
    fn class_proto(&mut self, f: &Rc<Func>, name: Atom, c: &Class) -> Rc<Proto> {
        let p = self.proto(f, name, false);
        let mut p = Rc::try_unwrap(p).expect("only here");
        (p.start, p.end) = (c.start, c.end);
        Rc::new(p)
    }
}
