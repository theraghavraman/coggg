//! The standard library.

mod array;
mod bigint_date;
mod console;
mod function;
mod global;
mod iterator;
mod json;
mod map_set;
mod math_number;
mod object;
mod promise;
mod proxy_reflect;
mod regexp;
mod string;
mod symbol_error;
mod typed;

use crate::heap::*;
use crate::names as n;
use crate::value::*;
use crate::vm::*;
use std::rc::Rc;

pub use map_set::group_by;
#[cfg(feature = "jit")]
pub use math_number::{larger, round as math_round};

/// A list of methods: name, `length` and function.
type Methods = &'static [(&'static str, u32, NativeFn)];

impl Vm {
    /// Add a method.
    pub fn add_fn(&mut self, o: ObjId, name: &str, length: u32, f: NativeFn) -> ObjId {
        let a = self.atom(name);
        let x = self.native(a, length, f, Vec::new());
        self.def(o, a, x, WC);
        x
    }

    pub fn add_fns(&mut self, o: ObjId, all: Methods) {
        for (name, length, f) in all {
            self.add_fn(o, name, *length, *f);
        }
    }

    /// A method that was just added.
    fn method_named(&mut self, o: ObjId, k: crate::string::Atom) -> ObjId {
        let slot = self.heap.find(o, Key::Str(k)).map(|f| f.0 as usize);
        slot.and_then(|s| self.heap.obj(o).slots[s].obj())
            .unwrap_or(o)
    }

    /// Add a method whose name is a symbol; `shown` is what it is called.
    pub fn add_sym_fn(&mut self, o: ObjId, s: SymId, shown: &str, length: u32, f: NativeFn) {
        let a = self.atom(shown);
        let x = self.native(a, length, f, Vec::new());
        self.def(o, s, x, WC);
    }

    pub fn add_getter(&mut self, o: ObjId, k: impl Into<Key>, shown: &str, f: NativeFn) {
        self.add_accessor(o, k, shown, f, None);
    }

    pub fn add_accessor(
        &mut self,
        o: ObjId,
        k: impl Into<Key>,
        shown: &str,
        get: NativeFn,
        set: Option<NativeFn>,
    ) {
        let a = self.atom(&format!("get {shown}"));
        let g = self.native(a, 0, get, Vec::new());
        let s = set.map(|f| {
            let a = self.atom(&format!("set {shown}"));
            self.native(a, 1, f, Vec::new())
        });
        let v = Accessor {
            get: Some(g),
            set: s,
        };
        self.def(o, k, Value::Accessor(Rc::new(v)), C | ACC);
    }

    pub fn add_tag(&mut self, o: ObjId, tag: &str) {
        self.def(o, sym::TO_STRING_TAG, tag, C);
    }

    /// A constructor for a built-in kind, on the global object.
    pub fn add_class(&mut self, name: &str, length: u32, f: NativeFn, p: P) -> ObjId {
        let a = self.atom(name);
        let c = self.native(a, length, f, Vec::new());
        self.heap.obj_mut(c).flags |= flag::CONSTRUCTOR;
        let proto = self.heap.proto(p);
        self.def(c, n::PROTOTYPE, proto, 0);
        self.def(proto, n::CONSTRUCTOR, c, WC);
        let g = self.global;
        self.def(g, a, c, WC);
        c
    }

    pub fn needs_new<T>(&mut self, name: &str) -> Res<T> {
        self.type_error(&format!("Constructor {name} requires 'new'"))
    }

    /// A method was called on the wrong kind of object.
    pub fn wrong_this<T>(&mut self, a: Args, method: &str) -> Res<T> {
        let v = self.this(a);
        let v = self.show(&v);
        self.type_error(&format!(
            "Method {method} called on incompatible receiver {v}"
        ))
    }

    /// `{value, done}`
    pub fn iter_result(&mut self, value: Value, done: bool) -> Value {
        let o = self.new_object();
        self.heap.add(o, Key::Str(n::VALUE), value, WEC);
        self.heap.add(o, Key::Str(n::DONE), Value::Bool(done), WEC);
        Value::Obj(o)
    }

    /// A function an argument must be.
    pub fn need_fn(&mut self, v: &Value) -> Res<()> {
        if !self.callable(v) {
            let s = self.show(v);
            return self.type_error(&format!("{s} is not a function"));
        }
        Ok(())
    }

    /// The constructor to use for a result like `o`.
    pub fn species(&mut self, o: ObjId, usual: ObjId) -> Res<ObjId> {
        let c = self.get(o, n::CONSTRUCTOR)?;
        if c.is_undefined() {
            return Ok(usual);
        }
        let Value::Obj(c) = c else {
            return self.type_error("object.constructor is not an object");
        };
        let s = self.get(c, sym::SPECIES)?;
        if s.is_nullish() {
            return Ok(usual);
        }
        if !self.is_constructor(&s) {
            return self.type_error("object.constructor[Symbol.species] is not a constructor");
        }
        Ok(s.obj().unwrap_or(usual))
    }
}

/// `get [Symbol.species]`
pub fn return_this(vm: &mut Vm, a: Args) -> Res<Value> {
    Ok(vm.this(a))
}

/// Which kind each constructor for errors makes. The last three are moved to
/// `WebAssembly`.
pub const ERRORS: [(P, &str); 11] = [
    (P::Error, "Error"),
    (P::EvalError, "EvalError"),
    (P::RangeError, "RangeError"),
    (P::ReferenceError, "ReferenceError"),
    (P::SyntaxError, "SyntaxError"),
    (P::TypeError, "TypeError"),
    (P::URIError, "URIError"),
    (P::AggregateError, "AggregateError"),
    (P::CompileError, "CompileError"),
    (P::LinkError, "LinkError"),
    (P::RuntimeError, "RuntimeError"),
];

/// Make everything a program can use from the start.
pub fn setup(vm: &mut Vm) {
    vm.in_native = true;
    // The first two prototypes refer to nothing; the rest to them.
    let object = vm.heap.alloc(None, Kind::Ordinary);
    let mut protos = [object; PROTOS];
    let function = function::prototype(vm, object);
    protos[P::Function as usize] = function;
    vm.heap.protos = Protos(protos);
    let make = |vm: &mut Vm, p: P, up: P, kind: Kind| {
        let up = vm.heap.proto(up);
        let o = vm.heap.alloc(Some(up), kind);
        vm.heap.protos.0[p as usize] = o;
        o
    };
    let a = make(vm, P::Array, P::Object, Kind::Array);
    vm.heap.obj_mut(a).flags |= flag::ARRAY;
    let s = make(vm, P::String, P::Object, Kind::Str("".into()));
    vm.heap.obj_mut(s).flags |= flag::EXOTIC;
    make(vm, P::Number, P::Object, Kind::Num(0.0));
    make(vm, P::Boolean, P::Object, Kind::Bool(false));
    use P::*;
    for p in [
        Symbol,
        BigInt,
        Date,
        RegExp,
        Error,
        Iterator,
        AsyncIterator,
        Promise,
        Map,
        Set,
        WeakMap,
        WeakSet,
        WeakRef,
        FinalizationRegistry,
        ArrayBuffer,
        SharedArrayBuffer,
        DataView,
        TypedArray,
        DisposableStack,
        AsyncDisposableStack,
        WasmModule,
        WasmInstance,
        WasmMemory,
        WasmTable,
        WasmGlobal,
        WasmTag,
        WasmException,
    ] {
        make(vm, p, Object, Kind::Ordinary);
    }
    for p in [
        EvalError,
        RangeError,
        ReferenceError,
        SyntaxError,
        TypeError,
        URIError,
        AggregateError,
        SuppressedError,
        CompileError,
        LinkError,
        RuntimeError,
    ] {
        make(vm, p, Error, Kind::Ordinary);
    }
    for p in [
        ArrayIterator,
        StringIterator,
        MapIterator,
        SetIterator,
        RegExpStringIterator,
        IteratorHelper,
        WrapForValidIterator,
        Generator,
    ] {
        make(vm, p, Iterator, Kind::Ordinary);
    }
    for p in [AsyncFromSyncIterator, AsyncGenerator] {
        make(vm, p, AsyncIterator, Kind::Ordinary);
    }
    for p in [GeneratorFunction, AsyncFunction, AsyncGeneratorFunction] {
        make(vm, p, Function, Kind::Ordinary);
    }
    for p in [
        Int8,
        Uint8,
        Uint8Clamped,
        Int16,
        Uint16,
        Int32,
        Uint32,
        Float16,
        Float32,
        Float64,
        BigInt64,
        BigUint64,
    ] {
        make(vm, p, TypedArray, Kind::Ordinary);
    }
    let up = vm.heap.proto(Object);
    vm.global = vm.heap.alloc(Some(up), Kind::Ordinary);

    function::setup(vm);
    object::setup(vm);
    symbol_error::setup(vm);
    iterator::setup(vm);
    array::setup(vm);
    string::setup(vm);
    math_number::setup(vm);
    bigint_date::setup(vm);
    map_set::setup(vm);
    promise::setup(vm);
    regexp::setup(vm);
    json::setup(vm);
    proxy_reflect::setup(vm);
    typed::setup(vm);
    global::setup(vm);
    console::setup(vm);
    crate::wasm::setup(vm);
    vm.heap.note_protos(vm.realm);
    vm.temps.clear();
    vm.in_native = false;
}
