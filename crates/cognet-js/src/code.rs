//! What the compiler makes and the interpreter runs: instructions that work
//! on numbered registers.

use crate::ast::FnKind;
use crate::compiler::Pending;
use crate::string::{Atom, JsStr, QuickMap};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

/// A register of the running function. With at most 256 of them, looking
/// one up needs no check of its number.
pub type R = u8;
/// A place in the instructions.
pub type At = u32;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    Move {
        d: R,
        s: R,
    },
    /// A constant.
    K {
        d: R,
        k: u32,
    },
    Int {
        d: R,
        v: i32,
    },
    Undef {
        d: R,
    },
    Null {
        d: R,
    },
    Bool {
        d: R,
        v: bool,
    },
    /// Marks a variable that has no value yet.
    Empty {
        d: R,
    },
    /// Registers from `a` up to `b` are undefined.
    Clear {
        a: R,
        b: R,
    },

    // Variables that inner functions use.
    /// New room for variables: `vars` begin undefined, the rest unset.
    PushEnv {
        vars: u16,
        total: u16,
    },
    PopEnv {
        n: u16,
    },
    /// The same variables in new memory, for the next round of a loop.
    CloneEnv,
    SaveEnv {
        d: R,
    },
    RestoreEnv {
        s: R,
    },
    GetEnv {
        d: R,
        depth: u16,
        slot: u32,
    },
    SetEnv {
        s: R,
        depth: u16,
        slot: u32,
    },
    /// The same, but it may be unset; its name is in [`Code::checked`].
    GetEnvChecked {
        d: R,
        depth: u16,
        slot: u32,
    },
    /// An error if the register is unset.
    Check {
        s: R,
        name: u32,
    },
    /// `super()` ran twice.
    CheckUnset {
        s: R,
    },
    ConstError {
        name: u32,
    },

    GetGlobal {
        d: R,
        ic: u32,
    },
    /// The same for `typeof`: no error if there is none.
    TryGlobal {
        d: R,
        ic: u32,
    },
    SetGlobal {
        s: R,
        ic: u32,
    },
    /// The first value of a global `let`, `const` or `class`.
    InitGlobal {
        s: R,
        name: u32,
    },
    /// Declare what a script or `eval` has: a list among the constants.
    Declare {
        k: u32,
    },
    DeleteGlobal {
        d: R,
        name: u32,
    },
    GetImport {
        d: R,
        i: u32,
    },

    // `with`, and variables made by `eval`.
    /// Whether the object in `o` has the name.
    WithHas {
        d: R,
        o: R,
        name: u32,
    },
    WithGet {
        d: R,
        o: R,
        name: u32,
    },
    WithSet {
        o: R,
        s: R,
        name: u32,
    },
    WithDelete {
        d: R,
        o: R,
        name: u32,
    },

    // Properties.
    Get {
        d: R,
        o: R,
        ic: u32,
    },
    Set {
        o: R,
        s: R,
        ic: u32,
    },
    Length {
        d: R,
        o: R,
        ic: u32,
    },
    GetAt {
        d: R,
        o: R,
        k: R,
    },
    SetAt {
        o: R,
        k: R,
        s: R,
    },
    Delete {
        d: R,
        o: R,
        k: R,
    },
    HasPrivate {
        d: R,
        o: R,
        k: R,
    },
    GetPrivate {
        d: R,
        o: R,
        k: R,
    },
    SetPrivate {
        o: R,
        k: R,
        s: R,
    },
    /// A new private field; an error if it is there already.
    AddPrivate {
        o: R,
        k: R,
        s: R,
    },
    /// A private method (0) or half of an accessor (1 get, 2 set).
    AddPrivateMethod {
        o: R,
        k: R,
        f: R,
        kind: u8,
    },
    NewPrivate {
        d: R,
        name: u32,
    },
    /// Where `super.x` looks: the prototype of the object that function `f`
    /// was defined on.
    SuperBase {
        d: R,
        f: R,
    },
    /// `super[k]` with `this` in the register after `o`.
    SuperGet {
        d: R,
        o: R,
        k: R,
    },
    SuperSet {
        o: R,
        k: R,
        s: R,
    },
    /// Make a property name, once.
    ToKey {
        d: R,
        s: R,
    },
    /// Can't take apart `null` or `undefined`.
    NeedObject {
        s: R,
    },

    /// Put `n` registers from `r` on aside, in a list that takes the place
    /// of the first.
    Stash {
        r: R,
        n: R,
    },
    /// Bring them back, and then `d` is what `s` was.
    Unstash {
        r: R,
        n: R,
        s: R,
        d: R,
    },

    // Making things.
    /// `room`: how many properties it will soon have.
    NewObject {
        d: R,
        room: u8,
    },
    NewArray {
        d: R,
        room: u32,
    },
    Push {
        a: R,
        s: R,
    },
    PushHole {
        a: R,
    },
    /// Everything `s` goes over.
    PushAll {
        a: R,
        s: R,
    },
    /// A property of an object literal.
    Define {
        o: R,
        s: R,
        ic: u32,
    },
    DefineAt {
        o: R,
        k: R,
        s: R,
    },
    /// A method (0), getter (1) or setter (2); add 4 for classes, whose
    /// members don't show up in loops.
    Method {
        o: R,
        k: R,
        f: R,
        kind: u8,
    },
    SetProto {
        o: R,
        s: R,
    },
    /// Copy the properties of `s`.
    Spread {
        o: R,
        s: R,
    },
    /// The same without the names in `n` registers from `from` on.
    /// If `n` is 255, `from` holds an array of names instead.
    Rest {
        d: R,
        s: R,
        from: R,
        n: u8,
    },
    Closure {
        d: R,
        k: u32,
    },
    /// The object a method belongs to, for `super`.
    SetHome {
        f: R,
        home: R,
    },
    /// Name a function after a property name; `prefix`: 1 `get`, 2 `set`.
    NameFn {
        f: R,
        k: R,
        prefix: u8,
    },
    /// A class: `d` becomes the constructor, the next register its
    /// prototype. The parent is in `p` if `derived`.
    Class {
        d: R,
        p: R,
        derived: bool,
        k: u32,
    },
    /// The function that sets the fields of new objects.
    SetFields {
        class: R,
        f: R,
    },
    GetFields {
        d: R,
        class: R,
    },
    Regex {
        d: R,
        k: u32,
    },
    /// The object a tag function gets.
    TemplateObject {
        d: R,
        k: u32,
    },
    /// The text of a value, for templates.
    ToText {
        d: R,
        s: R,
    },
    /// Text from `n` registers.
    Text {
        d: R,
        from: R,
        n: u8,
    },
    Args {
        d: R,
        mapped: bool,
    },
    /// Arguments from the `from`th on, as an array.
    RestArgs {
        d: R,
        from: u16,
    },
    /// Drop the first `n` elements of the array.
    ListFrom {
        a: R,
        n: u16,
    },

    // Functions.
    Itself {
        d: R,
    },
    NewTarget {
        d: R,
    },
    ImportMeta {
        d: R,
    },
    /// Call `base` with `this` in the next register and `n` arguments after.
    Call {
        d: R,
        base: R,
        n: u8,
    },
    /// The arguments are in an array.
    CallSpread {
        d: R,
        base: R,
    },
    New {
        d: R,
        base: R,
        n: u8,
    },
    NewSpread {
        d: R,
        base: R,
    },
    /// `super(…)`: as `New`, for the class in register `nt`.
    Super {
        d: R,
        base: R,
        n: u8,
        nt: R,
    },
    SuperSpread {
        d: R,
        base: R,
        nt: R,
    },
    /// The class above the running constructor.
    SuperClass {
        d: R,
        f: R,
    },
    /// `eval(…)`, which sees the variables around.
    Eval {
        d: R,
        base: R,
        n: u8,
        k: u32,
    },
    /// The same with the arguments in a list.
    EvalSpread {
        d: R,
        base: R,
        k: u32,
    },
    /// An error if it has no properties at all.
    NeedBase {
        s: R,
    },
    Import {
        d: R,
        s: R,
        options: R,
    },
    Ret {
        s: R,
    },
    RetUndef,
    /// A derived class's constructor returns an object or `this`.
    RetThis {
        s: R,
        this: R,
    },

    // Arithmetic.
    Add {
        d: R,
        a: R,
        b: R,
    },
    Sub {
        d: R,
        a: R,
        b: R,
    },
    Mul {
        d: R,
        a: R,
        b: R,
    },
    Div {
        d: R,
        a: R,
        b: R,
    },
    Mod {
        d: R,
        a: R,
        b: R,
    },
    Exp {
        d: R,
        a: R,
        b: R,
    },
    BitAnd {
        d: R,
        a: R,
        b: R,
    },
    BitOr {
        d: R,
        a: R,
        b: R,
    },
    BitXor {
        d: R,
        a: R,
        b: R,
    },
    Shl {
        d: R,
        a: R,
        b: R,
    },
    Shr {
        d: R,
        a: R,
        b: R,
    },
    UShr {
        d: R,
        a: R,
        b: R,
    },
    AddI {
        d: R,
        a: R,
        v: i32,
    },
    BitAndI {
        d: R,
        a: R,
        v: i32,
    },
    ShrI {
        d: R,
        a: R,
        v: i32,
    },
    ShlI {
        d: R,
        a: R,
        v: i32,
    },
    UShrI {
        d: R,
        a: R,
        v: i32,
    },
    BitOrI {
        d: R,
        a: R,
        v: i32,
    },
    /// `a + v`, which may join text.
    AddN {
        d: R,
        a: R,
        v: i32,
    },
    MulI {
        d: R,
        a: R,
        v: i32,
    },
    Lt {
        d: R,
        a: R,
        b: R,
    },
    Le {
        d: R,
        a: R,
        b: R,
    },
    Gt {
        d: R,
        a: R,
        b: R,
    },
    Ge {
        d: R,
        a: R,
        b: R,
    },
    Eq {
        d: R,
        a: R,
        b: R,
    },
    Ne {
        d: R,
        a: R,
        b: R,
    },
    SEq {
        d: R,
        a: R,
        b: R,
    },
    SNe {
        d: R,
        a: R,
        b: R,
    },
    InstanceOf {
        d: R,
        a: R,
        b: R,
    },
    In {
        d: R,
        a: R,
        b: R,
    },
    Neg {
        d: R,
        s: R,
    },
    ToNumber {
        d: R,
        s: R,
    },
    ToNumeric {
        d: R,
        s: R,
    },
    BitNot {
        d: R,
        s: R,
    },
    Not {
        d: R,
        s: R,
    },
    TypeOf {
        d: R,
        s: R,
    },
    Inc {
        d: R,
        s: R,
    },
    Dec {
        d: R,
        s: R,
    },
    /// `d = s++`
    PostInc {
        d: R,
        s: R,
    },
    PostDec {
        d: R,
        s: R,
    },

    // Going elsewhere.
    Jump {
        t: At,
    },
    JTrue {
        s: R,
        t: At,
    },
    JFalse {
        s: R,
        t: At,
    },
    JNullish {
        s: R,
        t: At,
    },
    JNotNullish {
        s: R,
        t: At,
    },
    JUndef {
        s: R,
        t: At,
    },
    JNotUndef {
        s: R,
        t: At,
    },
    JNull {
        s: R,
        t: At,
    },
    JNotNull {
        s: R,
        t: At,
    },
    JLt {
        a: R,
        b: R,
        t: At,
    },
    JLe {
        a: R,
        b: R,
        t: At,
    },
    JGt {
        a: R,
        b: R,
        t: At,
    },
    JGe {
        a: R,
        b: R,
        t: At,
    },
    /// The same the other way round (not the opposite test: NaN).
    JNotLt {
        a: R,
        b: R,
        t: At,
    },
    JNotLe {
        a: R,
        b: R,
        t: At,
    },
    JNotGt {
        a: R,
        b: R,
        t: At,
    },
    JNotGe {
        a: R,
        b: R,
        t: At,
    },
    JSEq {
        a: R,
        b: R,
        t: At,
    },
    JSNe {
        a: R,
        b: R,
        t: At,
    },
    JEq {
        a: R,
        b: R,
        t: At,
    },
    JNe {
        a: R,
        b: R,
        t: At,
    },
    /// Compare with a small number.
    JLtI {
        a: R,
        v: i16,
        t: At,
    },
    JNotLtI {
        a: R,
        v: i16,
        t: At,
    },
    JLeI {
        a: R,
        v: i16,
        t: At,
    },
    JNotLeI {
        a: R,
        v: i16,
        t: At,
    },
    JGtI {
        a: R,
        v: i16,
        t: At,
    },
    JNotGtI {
        a: R,
        v: i16,
        t: At,
    },
    JGeI {
        a: R,
        v: i16,
        t: At,
    },
    JNotGeI {
        a: R,
        v: i16,
        t: At,
    },
    JSEqI {
        a: R,
        v: i16,
        t: At,
    },
    JSNeI {
        a: R,
        v: i16,
        t: At,
    },
    JEqI {
        a: R,
        v: i16,
        t: At,
    },
    JNeI {
        a: R,
        v: i16,
        t: At,
    },
    Throw {
        s: R,
    },

    // Going over things. Three registers: the iterator, its `next` method
    // (or, for plain arrays, the place in them), and whether it is done.
    Iter {
        d: R,
        s: R,
    },
    AsyncIter {
        d: R,
        s: R,
    },
    Step {
        it: R,
        d: R,
        t: At,
    },
    /// The next value of an async iterator, still a promise.
    AsyncStep {
        it: R,
        d: R,
    },
    /// Look at what it became; `t` if it is done.
    AsyncStepDone {
        it: R,
        d: R,
        t: At,
    },
    /// Tell it that no more is wanted. `quiet`: another error is on its way.
    Close {
        it: R,
        quiet: bool,
    },
    /// The same for async ones: `d` is a promise to wait for, or undefined.
    AsyncClose {
        it: R,
        d: R,
        quiet: bool,
    },
    CheckObject {
        s: R,
    },
    /// What is left, as an array.
    StepAll {
        it: R,
        d: R,
    },
    ForIn {
        d: R,
        s: R,
    },
    ForInNext {
        it: R,
        d: R,
        t: At,
    },

    // Generators and async functions.
    /// The parameters are done: from here on it runs step by step.
    Start,
    /// Look whether memory must be collected or time is up.
    Safe,
    /// Give `s` away; `d` gets what comes back.
    Yield {
        d: R,
        s: R,
    },
    /// Go on at `t`, unless the generator was told to return.
    JResumed {
        t: At,
    },
    Await {
        d: R,
        s: R,
    },
    /// One step of `yield*`: ask the inner iterator. Registers: iterator,
    /// next, and how: 0 next, 1 throw, 2 return, 3 return without a method.
    Delegate {
        it: R,
        s: R,
        d: R,
    },
    /// Look at the answer: `t` if it is done, then `d` is its value.
    DelegateDone {
        it: R,
        d: R,
        t: At,
    },
    /// Give the inner iterator's answer away as it is. How control comes
    /// back goes to the third register of `it`.
    YieldStar {
        d: R,
        s: R,
        it: R,
    },

    // `using`.
    /// Remember what to dispose of, in the list in `list`.
    Using {
        list: R,
        s: R,
        wait: bool,
    },
    /// Dispose of the last one. `d`: a promise to wait for, if any; jump
    /// when the list is empty.
    Dispose {
        list: R,
        d: R,
        t: At,
    },
    /// An error while disposing: join it with an earlier one.
    Suppress {
        list: R,
        s: R,
    },
    /// Throw the errors collected in the list.
    DisposeEnd {
        list: R,
    },
}

impl Op {
    /// Where it may go on instead, if it is a jump.
    pub fn target(&mut self) -> Option<&mut At> {
        use Op::*;
        match self {
            Jump { t }
            | JTrue { t, .. }
            | JFalse { t, .. }
            | JNullish { t, .. }
            | JNotNullish { t, .. }
            | JUndef { t, .. }
            | JNotUndef { t, .. }
            | JNull { t, .. }
            | JNotNull { t, .. }
            | JLt { t, .. }
            | JLe { t, .. }
            | JGt { t, .. }
            | JGe { t, .. }
            | JNotLt { t, .. }
            | JNotLe { t, .. }
            | JNotGt { t, .. }
            | JNotGe { t, .. }
            | JSEq { t, .. }
            | JSNe { t, .. }
            | JEq { t, .. }
            | JNe { t, .. }
            | JLtI { t, .. }
            | JNotLtI { t, .. }
            | JLeI { t, .. }
            | JNotLeI { t, .. }
            | JGtI { t, .. }
            | JNotGtI { t, .. }
            | JGeI { t, .. }
            | JNotGeI { t, .. }
            | JSEqI { t, .. }
            | JSNeI { t, .. }
            | JEqI { t, .. }
            | JNeI { t, .. }
            | Step { t, .. }
            | AsyncStepDone { t, .. }
            | ForInNext { t, .. }
            | JResumed { t }
            | DelegateDone { t, .. }
            | Dispose { t, .. } => Some(t),
            _ => None,
        }
    }
}

/// What one place in a program remembers about the last object it met.
#[derive(Debug, Clone, Copy)]
pub struct Cache {
    pub shape: u32,
    /// Any change to an object used as a prototype makes this old.
    pub epoch: u32,
    /// The object that has the property; `OWN` for the object itself.
    pub holder: u32,
    pub slot: u32,
}

pub const OWN: u32 = u32::MAX;
/// A global `let` or `const`; `slot` says which.
pub const LEXICAL: u32 = u32::MAX - 2;
/// `length` of a typed array, which is the usual one.
pub const TYPED: u32 = u32::MAX - 3;
/// The property isn't there: adding it leads to the shape in `epoch`'s place.
pub const ADD: u32 = u32::MAX - 1;

impl Cache {
    pub const NEW: Cache = Cache {
        shape: u32::MAX,
        epoch: 0,
        holder: OWN,
        slot: 0,
    };
}

/// Names a script declares: `var`s and functions, then `let`s and `const`s.
#[derive(Debug, Clone, Default)]
pub struct Declared {
    pub vars: Vec<Atom>,
    pub functions: Vec<Atom>,
    /// The flag says `const`.
    pub lexical: Vec<(Atom, bool)>,
    /// Old code's functions in blocks: only if nothing is in the way.
    pub hoisted: Vec<Atom>,
    /// For `eval`: its variables can be deleted.
    pub eval: bool,
}

#[derive(Debug, Clone)]
pub enum Constant {
    Num(f64),
    Str(JsStr),
    /// A string that is also a property name.
    Name(Atom),
    Big(Rc<crate::bigint::BigInt>),
    Function(Rc<Proto>),
    Regex(JsStr, JsStr),
    Template(Rc<Template>),
    Declared(Rc<Declared>),
    /// What direct `eval` sees.
    Scope(Rc<EvalScope>),
}

#[derive(Debug)]
pub struct Template {
    pub cooked: Vec<Option<JsStr>>,
    pub raw: Vec<JsStr>,
    /// The object made from it, one for each place in the program.
    pub object: Cell<Option<u32>>,
}

/// The surroundings of a direct `eval`.
#[derive(Debug, Clone)]
pub struct EvalScope {
    pub chain: Option<Rc<Chain>>,
    pub strict: bool,
    pub options: crate::parser::Options,
}

/// Variables in memory that code further in can reach, innermost first.
/// The only names to look for in an object of `with`, if there is a list.
pub type Names = Option<Rc<[Atom]>>;

#[derive(Debug)]
pub struct Chain {
    pub parent: Option<Rc<Chain>>,
    /// Each name's slot and kind.
    pub vars: QuickMap<Atom, (u32, crate::resolve::VarKind)>,
    /// `with` keeps its object in this variable.
    pub with: Option<(Atom, Names)>,
    /// These are parameters, and the body has a level of its own.
    pub params: bool,
    /// The function's own level, where `eval` puts new variables.
    pub function: bool,
}

/// Where an error in a stretch of code goes on.
#[derive(Debug, Clone, Copy)]
pub struct Handler {
    pub from: At,
    pub to: At,
    pub target: At,
    /// Where the error is put.
    pub error: R,
    /// The register that has the variables' memory to go back to.
    pub env: R,
}

/// The text of a program, for error places and `toString`.
#[derive(Debug)]
pub struct Source {
    pub text: JsStr,
    pub url: JsStr,
    /// Where each line begins, worked out when first needed.
    pub lines: OnceCell<Vec<u32>>,
    /// Which module it is, or belongs to.
    pub module: Cell<Option<u32>>,
    /// For text made by a program: the address of that program.
    pub from: OnceCell<JsStr>,
}

impl Source {
    pub fn new(text: JsStr, url: JsStr) -> Rc<Source> {
        Rc::new(Source {
            text,
            url,
            lines: OnceCell::new(),
            module: Cell::new(None),
            from: OnceCell::new(),
        })
    }

    /// Line and column, both from 1.
    pub fn place(&self, pos: u32) -> (u32, u32) {
        let lines = self.lines.get_or_init(|| {
            let mut v = vec![0];
            for i in 0..self.text.len() {
                let c = self.text.at(i) as u32;
                let pair = c == 13 && self.text.get(i + 1) == Some(10);
                if crate::lexer::is_line_end(c) && !pair {
                    v.push(i as u32 + 1);
                }
            }
            v
        });
        let l = lines.partition_point(|s| *s <= pos);
        (l as u32, pos - lines[l - 1] + 1)
    }
}

/// A function as written, before it is a value. Its code is made when it is
/// first called.
#[derive(Debug)]
pub struct Proto {
    pub name: Atom,
    pub kind: FnKind,
    pub is_async: bool,
    pub is_gen: bool,
    pub strict: bool,
    /// `length`: parameters before the first with a default.
    pub length: u32,
    pub start: u32,
    pub end: u32,
    pub source: Rc<Source>,
    pub pending: RefCell<Option<Pending>>,
    pub code: OnceCell<Rc<Code>>,
    /// The realm it is of: see [`crate::realm`].
    pub realm: Cell<u32>,
}

impl Proto {
    /// A function without anything in it.
    #[cfg(feature = "jit")]
    pub(crate) fn empty() -> Proto {
        let nothing = JsStr::from("");
        Proto {
            name: crate::names::LENGTH,
            kind: FnKind::Normal,
            is_async: false,
            is_gen: false,
            strict: true,
            length: 0,
            start: 0,
            end: 0,
            source: Source::new(nothing.clone(), nothing),
            pending: RefCell::default(),
            code: OnceCell::new(),
            realm: Cell::new(0),
        }
    }
}

/// A function's instructions and what belongs to them.
#[derive(Debug, Default)]
pub struct Code {
    pub ops: Vec<Op>,
    pub constants: Vec<Constant>,
    /// Property names used with a cache, and the caches.
    pub names: Vec<Atom>,
    pub caches: Vec<Cell<Cache>>,
    pub handlers: Vec<Handler>,
    /// Names of variables that may be unset, by instruction.
    pub checked: Vec<(At, Atom)>,
    /// Which part of the text an instruction comes from.
    pub places: Vec<(At, u32)>,
    pub registers: u32,
    pub params: u32,
    pub strict: bool,
    /// Arguments beyond the parameters are needed.
    pub extra: bool,
    /// Old code that uses `this`: it must be an object.
    pub old_this: bool,
    /// Nothing special has to be done to call it, except perhaps to keep the
    /// arguments beyond the parameters.
    pub plain: bool,
    /// And not even that.
    pub quick: bool,
    /// The module it belongs to.
    pub module: Option<u32>,
    pub realm: u32,
    pub source: Option<Rc<Source>>,
    /// Which slot of its memory each parameter has, for `arguments`.
    pub mapped: Vec<Option<u32>>,
    /// Its machine code, if it runs often.
    pub jit: crate::jit::CodeJit,
}

impl Code {
    /// It and the functions in it are of this realm.
    pub fn settle(&mut self, realm: u32) {
        self.realm = realm;
        for c in &self.constants {
            if let Constant::Function(p) = c {
                p.realm.set(realm);
            }
        }
    }

    pub fn place(&self, pc: usize) -> u32 {
        let i = self.places.partition_point(|p| p.0 as usize <= pc);
        i.checked_sub(1).map_or(0, |i| self.places[i].1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_enough() {
        assert_eq!(std::mem::size_of::<Op>(), 8);
        assert_eq!(std::mem::size_of::<Cache>(), 16);
        assert_eq!(std::mem::size_of::<crate::value::Value>(), 16);
        assert!(std::mem::size_of::<crate::vm::Frame>() <= 56);
    }
}
