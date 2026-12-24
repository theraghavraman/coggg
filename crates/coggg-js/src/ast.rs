//! The shape of a parsed program.

use crate::string::{Atom, JsStr};
use std::rc::Rc;

pub type Ex = Box<Expr>;

#[derive(Debug, Clone)]
pub struct Expr {
    /// Where it begins in the text.
    pub pos: u32,
    pub e: E,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Exp,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    UShr,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    SEq,
    SNe,
    InstanceOf,
    In,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogOp {
    And,
    Or,
    Nullish,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Plus,
    Not,
    BitNot,
    TypeOf,
    Void,
    Delete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignOp {
    Plain,
    Bin(BinOp),
    Log(LogOp),
}

#[derive(Debug, Clone)]
pub enum Item {
    Hole,
    One(Expr),
    Spread(Expr),
}

/// The text between the parts of a template: as written, and with its
/// escapes read (`None` if one is wrong, which only a tag function may see).
#[derive(Debug, Clone)]
pub struct Quasi {
    pub cooked: Option<JsStr>,
    pub raw: JsStr,
}

#[derive(Debug, Clone)]
pub enum E {
    Ident(Atom),
    This,
    NewTarget,
    ImportMeta,
    Num(f64),
    Str(JsStr),
    Big(JsStr),
    Bool(bool),
    Null,
    Regex(JsStr, JsStr),
    Template(Vec<Quasi>, Vec<Expr>),
    Tagged(Ex, Vec<Quasi>, Vec<Expr>),
    Array(Vec<Item>),
    Object(Vec<Prop>),
    Function(Rc<Func>),
    Class(Rc<Class>),
    Unary(UnOp, Ex),
    Update {
        prefix: bool,
        inc: bool,
        target: Ex,
    },
    Binary(BinOp, Ex, Ex),
    Logical(LogOp, Ex, Ex),
    Assign(AssignOp, Box<Pat>, Ex),
    Cond(Ex, Ex, Ex),
    Seq(Vec<Expr>),
    /// `a.b`; the flag says `a?.b`.
    Member(Ex, Atom, bool),
    Index(Ex, Ex, bool),
    Private(Ex, Atom, bool),
    PrivateIn(Atom, Ex),
    SuperMember(Atom),
    SuperIndex(Ex),
    Call(Ex, Vec<Item>, bool),
    New(Ex, Vec<Item>),
    SuperCall(Vec<Item>),
    Import(Ex, Option<Ex>),
    /// Everything a `?.` inside skips.
    Chain(Ex),
    Paren(Ex),
    Yield(Option<Ex>),
    YieldStar(Ex),
    Await(Ex),
}

#[derive(Debug, Clone)]
pub enum PropName {
    Name(Atom),
    Index(u32),
    Computed(Expr),
    Private(Atom),
}

#[derive(Debug, Clone)]
pub enum Prop {
    KeyValue(PropName, Expr),
    /// `{a}`
    Shorthand(Atom, u32),
    /// `{a = 1}`, only good in a pattern.
    CoverInit(Atom, Expr, u32),
    Method(PropName, Rc<Func>),
    Getter(PropName, Rc<Func>),
    Setter(PropName, Rc<Func>),
    /// `__proto__: value`
    Proto(Expr),
    Spread(Expr),
}

#[derive(Debug, Clone)]
pub enum Pat {
    Ident(Atom, u32),
    /// A property to assign to, or (in old code) a call that throws.
    Target(Expr),
    Array(Vec<Option<PatElem>>, Option<Box<Pat>>, u32),
    Object(Vec<(PropName, PatElem)>, Option<Box<Pat>>, u32),
}

#[derive(Debug, Clone)]
pub struct PatElem {
    pub pat: Pat,
    pub init: Option<Expr>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FnKind {
    Normal,
    Arrow,
    Method,
    Getter,
    Setter,
    /// A class's `constructor`, without and with `extends`.
    Ctor,
    DerivedCtor,
    /// Runs a class's field initialisers, or a `static {}` block.
    Fields,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclKind {
    Var,
    Let,
    Const,
    Using,
    AwaitUsing,
}

/// A name declared with `let`, `const`, `class` or as a function in a block.
#[derive(Debug, Clone)]
pub struct Lex {
    pub name: Atom,
    pub kind: LexKind,
    /// Where the declaration ends: after it, the name has its value.
    pub ready: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LexKind {
    Let,
    Const,
    Class,
    Function,
    Import,
    CatchParam,
}

/// Something that has names of its own. The number is unique in a program.
#[derive(Debug, Clone, Default)]
pub struct Scope {
    pub id: u32,
    pub lex: Vec<Lex>,
}

#[derive(Debug)]
pub struct Func {
    pub id: u32,
    pub name: Option<Atom>,
    pub kind: FnKind,
    pub is_async: bool,
    pub is_gen: bool,
    pub strict: bool,
    /// What an `eval` in it may use.
    pub allow: Allow,
    /// Only plain names as parameters.
    pub simple: bool,
    pub params: Vec<PatElem>,
    pub rest: Option<Pat>,
    pub body: Vec<Stmt>,
    /// Names declared with `var`, and functions at the top of the body.
    pub vars: Vec<Atom>,
    /// Functions in blocks that old code may also use outside the block.
    pub hoisted: Vec<Atom>,
    /// Parameters live here.
    pub scope: u32,
    /// The body's names; the same scope as the parameters if those are
    /// plain enough.
    pub body_scope: Scope,
    /// Holds a function expression's own name.
    pub name_scope: u32,
    pub start: u32,
    pub end: u32,
    /// Where the parameters end.
    pub params_end: u32,
    /// For `Fields`: what to set, in order.
    pub fields: Vec<Field>,
}

/// Things that are only right in some functions, for `eval` to know.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Allow {
    pub super_prop: bool,
    pub super_call: bool,
    pub new_target: bool,
    pub no_arguments: bool,
}

#[derive(Debug, Clone)]
pub struct Field {
    pub key: FieldKey,
    pub value: Option<Expr>,
    pub pos: u32,
}

#[derive(Debug, Clone)]
pub enum FieldKey {
    Name(Atom),
    Index(u32),
    /// Worked out when the class was made; kept in this hidden variable.
    Computed(Atom),
    Private(Atom),
    /// A private method or half of an accessor, from a hidden variable.
    Method(MemberKind, Atom, Atom),
    /// A `static {}` block.
    Block(Rc<Func>),
}

#[derive(Debug)]
pub struct Class {
    pub name: Option<Atom>,
    pub scope: u32,
    pub parent: Option<Expr>,
    pub ctor: Option<Rc<Func>>,
    pub members: Vec<Member>,
    /// Instance fields and static ones, each as one function.
    pub fields: Option<Rc<Func>>,
    pub statics: Option<Rc<Func>>,
    /// `#names`: with whether they are methods or accessors.
    pub privates: Vec<Atom>,
    /// Hidden variables: computed field names and private methods.
    pub hidden: Vec<Atom>,
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberKind {
    Method,
    Getter,
    Setter,
}

#[derive(Debug)]
pub enum Member {
    Method {
        key: PropName,
        kind: MemberKind,
        is_static: bool,
        func: Rc<Func>,
        /// A private method of instances is kept in this hidden variable.
        keep: Option<Atom>,
    },
    /// A field's computed name, to be worked out in its place.
    ComputedKey(Atom, Expr),
}

#[derive(Debug, Clone)]
pub struct Stmt {
    pub pos: u32,
    pub s: S,
}

#[derive(Debug, Clone)]
pub enum ForInit {
    None,
    Decl(DeclKind, Vec<(Pat, Option<Expr>)>),
    Expr(Expr),
}

#[derive(Debug, Clone)]
pub enum ForTarget {
    Decl(DeclKind, Pat),
    Pat(Pat),
}

#[derive(Debug, Clone)]
pub enum S {
    Expr(Expr),
    Decl(DeclKind, Vec<(Pat, Option<Expr>)>),
    /// A function declaration; the flag says its name is also a variable of
    /// the whole function (old rules for blocks).
    Function(Rc<Func>, bool),
    Class(Rc<Class>),
    Return(Option<Expr>),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    For {
        scope: Scope,
        init: ForInit,
        test: Option<Expr>,
        update: Option<Expr>,
        body: Box<Stmt>,
    },
    ForIn {
        scope: Scope,
        target: ForTarget,
        /// Old code may write `for (var a = 1 in b)`.
        init: Option<Expr>,
        object: Expr,
        body: Box<Stmt>,
    },
    ForOf {
        scope: Scope,
        target: ForTarget,
        object: Expr,
        body: Box<Stmt>,
        is_await: bool,
    },
    While(Expr, Box<Stmt>),
    DoWhile(Box<Stmt>, Expr),
    Break(Option<Atom>),
    Continue(Option<Atom>),
    Throw(Expr),
    Try {
        block: (Scope, Vec<Stmt>),
        catch: Option<Box<Catch>>,
        finally: Option<(Scope, Vec<Stmt>)>,
    },
    Switch(Expr, Scope, Vec<(Option<Expr>, Vec<Stmt>)>),
    Label(Atom, Box<Stmt>),
    Block(Scope, Vec<Stmt>),
    /// With a list, only those names are looked for in the object: the
    /// exported ones of a TypeScript namespace.
    With(Expr, Box<Stmt>, Atom, u32, Option<Rc<[Atom]>>),
    /// TypeScript's `import a = B.c`, which is nothing if `a` is only used
    /// as a type. The number is the scope it is in.
    Alias(Atom, Expr, u32),
    Empty,
    /// `export default expression`
    ExportDefault(Expr),
}

#[derive(Debug, Clone)]
pub struct Catch {
    /// The parameter's names.
    pub scope: Scope,
    pub param: Option<Pat>,
    pub body_scope: Scope,
    pub body: Vec<Stmt>,
}

/// What a module takes from another: the name there and the name here.
#[derive(Debug, Clone)]
pub struct Import {
    pub request: usize,
    /// `None` for `import * as x`.
    pub name: Option<Atom>,
    pub local: Atom,
}

#[derive(Debug, Clone)]
pub enum Export {
    /// A name of this module, and what others call it.
    Local { local: Atom, name: Atom },
    /// `export {a as b} from "x"`; without a name, `export * as b from "x"`.
    From {
        request: usize,
        name: Option<Atom>,
        exported: Atom,
    },
    /// `export * from "x"`
    Star { request: usize },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub specifier: JsStr,
    /// `with {type: "json"}`
    pub attributes: Vec<(JsStr, JsStr)>,
    /// It is also imported for what it does.
    pub bare: bool,
}

#[derive(Debug, Default)]
pub struct ModuleInfo {
    pub requests: Vec<Request>,
    pub imports: Vec<Import>,
    pub exports: Vec<Export>,
    pub has_await: bool,
}

/// A whole script, module or text given to `eval`.
#[derive(Debug)]
pub struct Program {
    pub func: Rc<Func>,
    pub module: Option<ModuleInfo>,
    /// How many scopes and functions it has.
    pub scopes: u32,
    pub funcs: u32,
}
