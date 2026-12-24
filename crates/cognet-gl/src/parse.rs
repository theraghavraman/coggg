//! From the words of a shader to a tree.

use crate::lex::{show, wrong, Read, Tok, Wrong, T};
use crate::ty::{Struct, Ty};
use std::collections::HashMap;
use std::sync::Arc;

pub type Name = Arc<str>;

#[derive(Debug)]
pub enum E {
    Float(f32),
    Int(i32),
    Uint(u32),
    Bool(bool),
    Var(Name),
    /// A function, a type or a structure.
    Call(Name, Vec<Ex>),
    /// `float[3](…)`
    Array(Ty, Option<Ex>, Vec<Ex>),
    Index(Ex, Ex),
    Field(Ex, Name),
    Length(Ex),
    Un(&'static str, Ex),
    Bin(&'static str, Ex, Ex),
    /// `=` or `+=` and the like, by what is before the `=`.
    Set(&'static str, Ex, Ex),
    /// `++` and `--`: whether before, and what is added.
    Step(bool, i32, Ex),
    If(Ex, Ex, Ex),
    Then(Ex, Ex),
}

#[derive(Debug)]
pub struct Expr {
    pub line: u32,
    pub e: E,
}
pub type Ex = Box<Expr>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Way {
    #[default]
    None,
    Const,
    In,
    Out,
    InOut,
    Uniform,
    Attribute,
    Varying,
}

#[derive(Debug)]
pub struct Decl {
    pub line: u32,
    pub ty: Ty,
    pub name: Name,
    /// `[n]` after the name or the type, from the outside in.
    pub sizes: Vec<Option<Ex>>,
    pub init: Option<Ex>,
    pub way: Way,
}

#[derive(Debug)]
pub enum S {
    Decl(Vec<Decl>),
    Expr(Ex),
    If(Ex, Box<Stmt>, Option<Box<Stmt>>),
    For(Option<Box<Stmt>>, Option<Ex>, Option<Ex>, Box<Stmt>),
    DoWhile(Box<Stmt>, Ex),
    Switch(Ex, Vec<(Vec<Option<Ex>>, Vec<Stmt>)>),
    Return(Option<Ex>),
    Break,
    Continue,
    Discard,
    Block(Vec<Stmt>),
}

#[derive(Debug)]
pub struct Stmt {
    pub line: u32,
    pub s: S,
}

#[derive(Debug)]
pub struct Func {
    pub name: Name,
    pub gives: Ty,
    pub takes: Vec<Decl>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Default, Clone)]
pub struct Layout {
    pub location: Option<u32>,
    pub std140: bool,
    pub row_major: bool,
}

#[derive(Debug)]
pub struct Global {
    pub decl: Decl,
    pub layout: Layout,
    pub flat: bool,
}

/// `uniform Name { … } instance[n];`
#[derive(Debug)]
pub struct Block {
    pub line: u32,
    pub name: Name,
    pub fields: Vec<(Decl, bool)>,
    pub instance: Option<Name>,
    pub sizes: Vec<Option<Ex>>,
}

#[derive(Debug)]
pub enum Top {
    Global(Global),
    Block(Block),
    Func(Arc<Func>),
}

pub struct Tree {
    pub version: u32,
    pub structs: HashMap<Name, Arc<Struct>>,
    pub tops: Vec<Top>,
}

struct Parser {
    t: Vec<Tok>,
    at: usize,
    structs: HashMap<Name, Arc<Struct>>,
    deep: usize,
    /// What blocks are laid out as if they don't say.
    usual: Layout,
}

type Res<X> = Result<X, Wrong>;

const PRECISIONS: [&str; 3] = ["lowp", "mediump", "highp"];

pub fn parse(r: Read) -> Res<Tree> {
    let mut p = Parser {
        t: r.toks,
        at: 0,
        structs: HashMap::new(),
        deep: 0,
        usual: Layout::default(),
    };
    let mut tops = Vec::new();
    while *p.peek() != T::End {
        p.top(&mut tops)?;
    }
    Ok(Tree {
        version: r.version,
        structs: p.structs,
        tops,
    })
}

impl Parser {
    fn peek(&self) -> &T {
        &self.t[self.at].t
    }
    fn after(&self, n: usize) -> &T {
        &self.t[(self.at + n).min(self.t.len() - 1)].t
    }
    fn line(&self) -> u32 {
        self.t[self.at].line
    }
    fn next(&mut self) -> T {
        let t = self.t[self.at].t.clone();
        if self.at + 1 < self.t.len() {
            self.at += 1;
        }
        t
    }
    fn is(&self, s: &str) -> bool {
        matches!(self.peek(), T::Sign(x) if *x == s)
    }
    fn is_word(&self, s: &str) -> bool {
        matches!(self.peek(), T::Name(x) if &**x == s)
    }
    fn eat(&mut self, s: &str) -> bool {
        let yes = self.is(s);
        if yes {
            self.next();
        }
        yes
    }
    fn eat_word(&mut self, s: &str) -> bool {
        let yes = self.is_word(s);
        if yes {
            self.next();
        }
        yes
    }
    fn unexpected<X>(&self) -> Res<X> {
        wrong(
            self.line(),
            format!("'{}' : syntax error", show(self.peek())),
        )
    }
    fn want(&mut self, s: &str) -> Res<()> {
        if self.eat(s) {
            Ok(())
        } else {
            self.unexpected()
        }
    }
    fn name(&mut self) -> Res<Name> {
        match self.peek().clone() {
            T::Name(n) => {
                self.next();
                Ok(n)
            }
            _ => self.unexpected(),
        }
    }

    fn ty_named(&self, n: &str) -> Option<Ty> {
        let own = self.structs.get(n).cloned().map(Ty::Struct);
        own.or_else(|| Ty::named(n))
    }

    /// Whether a type begins here.
    fn at_type(&self) -> bool {
        match self.peek() {
            T::Name(n) => {
                matches!(&**n, "struct" | "const") || PRECISIONS.contains(&&**n) || {
                    // `vec3(…)` is a value.
                    self.ty_named(n).is_some() && matches!(self.after(1), T::Name(_))
                        || self.array_type_here()
                }
            }
            _ => false,
        }
    }

    /// `float[3] a` but not `float[3](…)`.
    fn array_type_here(&self) -> bool {
        let T::Name(n) = self.peek() else {
            return false;
        };
        if self.ty_named(n).is_none() || *self.after(1) != T::Sign("[") {
            return false;
        }
        let mut i = 1;
        while *self.after(i) == T::Sign("[") {
            while !matches!(self.after(i), T::Sign("]") | T::End) {
                i += 1;
            }
            i += 1;
        }
        matches!(self.after(i), T::Name(_))
    }

    fn ty(&mut self) -> Res<(Ty, Vec<Option<Ex>>)> {
        while PRECISIONS.iter().any(|p| self.is_word(p)) {
            self.next();
        }
        let line = self.line();
        let n = self.name()?;
        let ty = if &*n == "struct" {
            let name = if self.is("{") {
                "".into()
            } else {
                self.name()?
            };
            self.want("{")?;
            let mut fields = Vec::new();
            while !self.eat("}") {
                let (ty, sizes) = self.ty()?;
                loop {
                    let d = self.declarator(ty.clone(), &sizes, Way::None)?;
                    let ty = sized(d.ty, d.sizes)?;
                    fields.push((d.name, ty));
                    if !self.eat(",") {
                        break;
                    }
                }
                self.want(";")?;
            }
            let s = Arc::new(Struct {
                name: name.clone(),
                fields,
            });
            self.structs.insert(name, s.clone());
            Ty::Struct(s)
        } else {
            match self.ty_named(&n) {
                Some(t) => t,
                None => return wrong(line, format!("'{n}' : undeclared type")),
            }
        };
        Ok((ty, self.sizes()?))
    }

    fn sizes(&mut self) -> Res<Vec<Option<Ex>>> {
        let mut all = Vec::new();
        while self.eat("[") {
            if self.eat("]") {
                all.push(None);
            } else {
                all.push(Some(self.expr()?));
                self.want("]")?;
            }
        }
        Ok(all)
    }

    /// A name with its sizes and first value.
    fn declarator(&mut self, ty: Ty, outer: &[Option<Ex>], way: Way) -> Res<Decl> {
        let line = self.line();
        let name = self.name()?;
        let mut sizes = self.sizes()?;
        for s in outer {
            sizes.push(match s {
                Some(e) => match whole(e) {
                    Some(n) => Some(Box::new(Expr { line, e: E::Int(n) })),
                    None => return wrong(line, "an array's size must be a number here"),
                },
                None => None,
            });
        }
        let init = if self.eat("=") {
            Some(self.assignment()?)
        } else {
            None
        };
        Ok(Decl {
            line,
            ty,
            name,
            sizes,
            init,
            way,
        })
    }

    fn layout(&mut self, l: &mut Layout) -> Res<()> {
        self.want("(")?;
        loop {
            let n = self.name()?;
            let v = if self.eat("=") {
                match self.next() {
                    T::Int(v) => Some(v as u32),
                    T::Uint(v) => Some(v),
                    _ => return self.unexpected(),
                }
            } else {
                None
            };
            match &*n {
                "location" => l.location = v,
                "std140" => l.std140 = true,
                "row_major" => l.row_major = true,
                "column_major" => l.row_major = false,
                _ => {}
            }
            if !self.eat(",") {
                break;
            }
        }
        self.want(")")
    }

    fn top(&mut self, tops: &mut Vec<Top>) -> Res<()> {
        if self.eat(";") {
            return Ok(());
        }
        let line = self.line();
        if self.eat_word("precision") {
            self.next();
            self.next();
            return self.want(";");
        }
        let (mut way, mut layout, mut flat) = (Way::None, self.usual.clone(), false);
        loop {
            // `layout(std140) uniform;` is for all blocks after it.
            if way == Way::Uniform && self.eat(";") {
                self.usual = layout;
                return Ok(());
            }
            let T::Name(n) = self.peek().clone() else {
                return self.unexpected();
            };
            way = match &*n {
                "layout" => {
                    self.next();
                    self.layout(&mut layout)?;
                    continue;
                }
                "flat" => {
                    flat = true;
                    self.next();
                    continue;
                }
                "invariant" | "centroid" | "smooth" => {
                    self.next();
                    continue;
                }
                "const" => Way::Const,
                "in" => Way::In,
                "out" => Way::Out,
                "uniform" => Way::Uniform,
                "attribute" => Way::Attribute,
                "varying" => Way::Varying,
                _ => break,
            };
            self.next();
        }
        // `invariant gl_Position;`
        if matches!(self.after(1), T::Sign(";" | ","))
            && way == Way::None
            && !self.is_word("struct")
        {
            while !self.eat(";") {
                self.next();
            }
            return Ok(());
        }
        if way == Way::Uniform && *self.after(1) == T::Sign("{") {
            return self.block(tops, layout, line);
        }
        let (ty, sizes) = self.ty()?;
        if self.eat(";") {
            return Ok(());
        }
        if *self.after(1) == T::Sign("(") {
            let name = self.name()?;
            let gives = sized(ty, sizes)?;
            let takes = self.parameters()?;
            if self.eat(";") {
                return Ok(());
            }
            self.want("{")?;
            let body = self.block_rest()?;
            tops.push(Top::Func(Arc::new(Func {
                name,
                gives,
                takes,
                body,
            })));
            return Ok(());
        }
        loop {
            let decl = self.declarator(ty.clone(), &sizes, way)?;
            tops.push(Top::Global(Global {
                decl,
                layout: layout.clone(),
                flat,
            }));
            if !self.eat(",") {
                break;
            }
        }
        self.want(";")
    }

    fn block(&mut self, tops: &mut Vec<Top>, layout: Layout, line: u32) -> Res<()> {
        let name = self.name()?;
        self.want("{")?;
        let mut fields = Vec::new();
        while !self.eat("}") {
            let mut l = layout.clone();
            if self.eat_word("layout") {
                self.layout(&mut l)?;
            }
            let (ty, sizes) = self.ty()?;
            loop {
                let d = self.declarator(ty.clone(), &sizes, Way::Uniform)?;
                fields.push((d, l.row_major));
                if !self.eat(",") {
                    break;
                }
            }
            self.want(";")?;
        }
        let instance = match self.peek() {
            T::Name(_) => Some(self.name()?),
            _ => None,
        };
        let sizes = self.sizes()?;
        self.want(";")?;
        tops.push(Top::Block(Block {
            line,
            name,
            fields,
            instance,
            sizes,
        }));
        Ok(())
    }

    fn parameters(&mut self) -> Res<Vec<Decl>> {
        self.want("(")?;
        let mut all = Vec::new();
        if self.eat(")") {
            return Ok(all);
        }
        if self.is_word("void") && *self.after(1) == T::Sign(")") {
            self.next();
            self.next();
            return Ok(all);
        }
        loop {
            let mut way = Way::In;
            loop {
                if self.eat_word("const") {
                } else if self.eat_word("in") {
                    way = Way::In;
                } else if self.eat_word("out") {
                    way = Way::Out;
                } else if self.eat_word("inout") {
                    way = Way::InOut;
                } else {
                    break;
                }
            }
            let (ty, sizes) = self.ty()?;
            if matches!(self.peek(), T::Name(_)) {
                all.push(self.declarator(ty, &sizes, way)?);
            } else {
                let more = self.sizes()?;
                all.push(Decl {
                    line: self.line(),
                    ty: sized(ty, sizes)?,
                    name: "".into(),
                    sizes: more,
                    init: None,
                    way,
                });
            }
            if !self.eat(",") {
                break;
            }
        }
        self.want(")")?;
        Ok(all)
    }

    fn block_rest(&mut self) -> Res<Vec<Stmt>> {
        let mut all = Vec::new();
        while !self.eat("}") {
            all.push(self.stmt()?);
        }
        Ok(all)
    }

    fn stmt(&mut self) -> Res<Stmt> {
        self.deep += 1;
        if self.deep > 200 {
            return wrong(self.line(), "too many blocks in each other");
        }
        let line = self.line();
        let s = self.stmt_inner();
        self.deep -= 1;
        Ok(Stmt { line, s: s? })
    }

    fn declaration(&mut self) -> Res<S> {
        let way = if self.eat_word("const") {
            Way::Const
        } else {
            Way::None
        };
        let (ty, sizes) = self.ty()?;
        let mut all = Vec::new();
        if self.eat(";") {
            return Ok(S::Decl(all));
        }
        loop {
            all.push(self.declarator(ty.clone(), &sizes, way)?);
            if !self.eat(",") {
                break;
            }
        }
        self.want(";")?;
        Ok(S::Decl(all))
    }

    fn stmt_inner(&mut self) -> Res<S> {
        if self.eat("{") {
            return Ok(S::Block(self.block_rest()?));
        }
        if self.eat(";") {
            return Ok(S::Block(Vec::new()));
        }
        let word = match self.peek() {
            T::Name(n) => n.clone(),
            _ => "".into(),
        };
        match &*word {
            "precision" => {
                self.next();
                self.next();
                self.next();
                self.want(";")?;
                return Ok(S::Block(Vec::new()));
            }
            "if" => {
                self.next();
                self.want("(")?;
                let c = self.expr()?;
                self.want(")")?;
                let a = Box::new(self.stmt()?);
                let b = if self.eat_word("else") {
                    Some(Box::new(self.stmt()?))
                } else {
                    None
                };
                return Ok(S::If(c, a, b));
            }
            "for" => {
                self.next();
                self.want("(")?;
                let line = self.line();
                let first = if self.eat(";") {
                    None
                } else if self.at_type() {
                    let s = self.declaration()?;
                    Some(Box::new(Stmt { line, s }))
                } else {
                    let s = S::Expr(self.expr()?);
                    self.want(";")?;
                    Some(Box::new(Stmt { line, s }))
                };
                let c = if self.is(";") {
                    None
                } else {
                    Some(self.expr()?)
                };
                self.want(";")?;
                let step = if self.is(")") {
                    None
                } else {
                    Some(self.expr()?)
                };
                self.want(")")?;
                return Ok(S::For(first, c, step, Box::new(self.stmt()?)));
            }
            "while" => {
                self.next();
                self.want("(")?;
                let c = self.expr()?;
                self.want(")")?;
                return Ok(S::For(None, Some(c), None, Box::new(self.stmt()?)));
            }
            "do" => {
                self.next();
                let body = Box::new(self.stmt()?);
                if !self.eat_word("while") {
                    return self.unexpected();
                }
                self.want("(")?;
                let c = self.expr()?;
                self.want(")")?;
                self.want(";")?;
                return Ok(S::DoWhile(body, c));
            }
            "switch" => {
                self.next();
                self.want("(")?;
                let v = self.expr()?;
                self.want(")")?;
                self.want("{")?;
                let mut cases: Vec<(Vec<Option<Ex>>, Vec<Stmt>)> = Vec::new();
                while !self.eat("}") {
                    let mut labels = Vec::new();
                    loop {
                        if self.eat_word("case") {
                            labels.push(Some(self.expr()?));
                        } else if self.eat_word("default") {
                            labels.push(None);
                        } else {
                            break;
                        }
                        self.want(":")?;
                    }
                    if labels.is_empty() {
                        let s = self.stmt()?;
                        match cases.last_mut() {
                            Some(c) => c.1.push(s),
                            None => return wrong(s.line, "a statement before the first case"),
                        }
                    } else {
                        cases.push((labels, Vec::new()));
                    }
                }
                return Ok(S::Switch(v, cases));
            }
            "return" => {
                self.next();
                let v = if self.is(";") {
                    None
                } else {
                    Some(self.expr()?)
                };
                self.want(";")?;
                return Ok(S::Return(v));
            }
            "break" | "continue" | "discard" => {
                self.next();
                self.want(";")?;
                return Ok(match &*word {
                    "break" => S::Break,
                    "continue" => S::Continue,
                    _ => S::Discard,
                });
            }
            _ => {}
        }
        if self.at_type() {
            return self.declaration();
        }
        let e = self.expr()?;
        self.want(";")?;
        Ok(S::Expr(e))
    }

    fn expr(&mut self) -> Res<Ex> {
        let mut a = self.assignment()?;
        while self.is(",") {
            let line = self.line();
            self.next();
            let b = self.assignment()?;
            a = Box::new(Expr {
                line,
                e: E::Then(a, b),
            });
        }
        Ok(a)
    }

    fn assignment(&mut self) -> Res<Ex> {
        self.deep += 1;
        if self.deep > 200 {
            return wrong(self.line(), "an expression is too deep");
        }
        let a = self.conditional();
        self.deep -= 1;
        let a = a?;
        let line = self.line();
        let op = match self.peek() {
            T::Sign(s) => match *s {
                "=" => "",
                "+=" => "+",
                "-=" => "-",
                "*=" => "*",
                "/=" => "/",
                "%=" => "%",
                "&=" => "&",
                "|=" => "|",
                "^=" => "^",
                "<<=" => "<<",
                ">>=" => ">>",
                _ => return Ok(a),
            },
            _ => return Ok(a),
        };
        self.next();
        let b = self.assignment()?;
        Ok(Box::new(Expr {
            line,
            e: E::Set(op, a, b),
        }))
    }

    fn conditional(&mut self) -> Res<Ex> {
        let c = self.binary(0)?;
        if !self.is("?") {
            return Ok(c);
        }
        let line = self.line();
        self.next();
        let a = self.assignment()?;
        self.want(":")?;
        let b = self.assignment()?;
        Ok(Box::new(Expr {
            line,
            e: E::If(c, a, b),
        }))
    }

    fn binary(&mut self, least: u8) -> Res<Ex> {
        let mut a = self.unary()?;
        loop {
            let T::Sign(op) = *self.peek() else {
                return Ok(a);
            };
            let rank = match op {
                "||" => 1,
                "^^" => 2,
                "&&" => 3,
                "|" => 4,
                "^" => 5,
                "&" => 6,
                "==" | "!=" => 7,
                "<" | ">" | "<=" | ">=" => 8,
                "<<" | ">>" => 9,
                "+" | "-" => 10,
                "*" | "/" | "%" => 11,
                _ => return Ok(a),
            };
            if rank <= least {
                return Ok(a);
            }
            let line = self.line();
            self.next();
            let b = self.binary(rank)?;
            a = Box::new(Expr {
                line,
                e: E::Bin(op, a, b),
            });
        }
    }

    fn unary(&mut self) -> Res<Ex> {
        let line = self.line();
        let op = match self.peek() {
            T::Sign(s @ ("-" | "+" | "!" | "~")) => *s,
            T::Sign(s @ ("++" | "--")) => {
                let by = if *s == "++" { 1 } else { -1 };
                self.next();
                let e = E::Step(true, by, self.unary()?);
                return Ok(Box::new(Expr { line, e }));
            }
            _ => return self.postfix(),
        };
        self.next();
        self.deep += 1;
        if self.deep > 200 {
            return wrong(line, "an expression is too deep");
        }
        let a = self.unary();
        self.deep -= 1;
        let e = E::Un(op, a?);
        Ok(Box::new(Expr { line, e }))
    }

    fn arguments(&mut self) -> Res<Vec<Ex>> {
        let mut all = Vec::new();
        if self.eat(")") {
            return Ok(all);
        }
        if self.is_word("void") && *self.after(1) == T::Sign(")") {
            self.next();
            self.next();
            return Ok(all);
        }
        loop {
            all.push(self.assignment()?);
            if !self.eat(",") {
                break;
            }
        }
        self.want(")")?;
        Ok(all)
    }

    fn postfix(&mut self) -> Res<Ex> {
        let line = self.line();
        let e = match self.next() {
            T::Float(v) => E::Float(v),
            T::Int(v) => E::Int(v),
            T::Uint(v) => E::Uint(v),
            T::Sign("(") => {
                let e = self.expr()?;
                self.want(")")?;
                e.e
            }
            T::Name(n) => match &*n {
                "true" => E::Bool(true),
                "false" => E::Bool(false),
                _ if self.is("(") => {
                    self.next();
                    E::Call(n, self.arguments()?)
                }
                _ if self.is("[") && self.ty_named(&n).is_some() => {
                    let ty = self.ty_named(&n).unwrap_or(Ty::Void);
                    self.next();
                    let size = if self.is("]") {
                        None
                    } else {
                        Some(self.expr()?)
                    };
                    self.want("]")?;
                    self.want("(")?;
                    E::Array(ty, size, self.arguments()?)
                }
                _ => E::Var(n),
            },
            _ => {
                self.at -= 1;
                return self.unexpected();
            }
        };
        let mut a = Box::new(Expr { line, e });
        loop {
            let line = self.line();
            let e = if self.eat("[") {
                let i = self.expr()?;
                self.want("]")?;
                E::Index(a, i)
            } else if self.eat(".") {
                let n = self.name()?;
                if &*n == "length" && self.eat("(") {
                    self.want(")")?;
                    E::Length(a)
                } else {
                    E::Field(a, n)
                }
            } else if self.eat("++") {
                E::Step(false, 1, a)
            } else if self.eat("--") {
                E::Step(false, -1, a)
            } else {
                return Ok(a);
            };
            a = Box::new(Expr { line, e });
        }
    }
}

/// Numbers that need nothing else to be known.
pub fn whole(e: &Expr) -> Option<i32> {
    Some(match &e.e {
        E::Int(v) => *v,
        E::Uint(v) => *v as i32,
        E::Un("-", a) => whole(a)?.checked_neg()?,
        E::Bin(op, a, b) => {
            let (a, b) = (whole(a)?, whole(b)?);
            match *op {
                "+" => a.checked_add(b)?,
                "-" => a.checked_sub(b)?,
                "*" => a.checked_mul(b)?,
                "/" => a.checked_div(b)?,
                "%" => a.checked_rem(b)?,
                _ => return None,
            }
        }
        _ => return None,
    })
}

/// Most values one array holds.
pub const MOST_VALUES: usize = 1 << 16;

fn sized(ty: Ty, sizes: Vec<Option<Ex>>) -> Res<Ty> {
    let mut ty = ty;
    for s in sizes.into_iter().rev() {
        let line = s.as_ref().map_or(0, |e| e.line);
        let n = s.as_ref().and_then(|e| whole(e)).unwrap_or(0);
        if n <= 0 || ty.size().max(1).saturating_mul(n as usize) > MOST_VALUES {
            return wrong(line, "an array's size must be a number, and not too large");
        }
        ty = Ty::Array(Arc::new(ty), n as usize);
    }
    Ok(ty)
}
