//! Memory: objects, their shapes, and the collector that takes back what
//! nothing can reach any more.
//!
//! Objects live in one list and are known by their number in it, so a
//! mistake in here can give a wrong answer but never touch memory that isn't
//! ours. Objects made alike share a *shape*, which says which property is in
//! which slot; that lets the interpreter remember where it found one.

use crate::bigint::BigInt;
use crate::code::Proto;
use crate::names as n;
use crate::string::{Atom, Atoms, JsStr, QuickMap, QuickSet};
use crate::value::*;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

// Attributes of a property.
pub const W: u8 = 1;
pub const E: u8 = 2;
pub const C: u8 = 4;
/// It has a getter or setter.
pub const ACC: u8 = 8;
pub const WEC: u8 = W | E | C;
pub const WC: u8 = W | C;

/// What is special about an object.
pub const KIND_FUNCTION: u8 = 8;
pub const KIND_BUFFER: u8 = 64;
pub const KIND_TYPED: u8 = 65;

pub mod flag {
    pub const FIXED: u16 = 1; // nothing may be added
    pub const PROTO: u16 = 2; // used as a prototype
    pub const CALLABLE: u16 = 4;
    pub const CONSTRUCTOR: u16 = 8;
    pub const SPARSE: u16 = 16; // numbered properties are in a tree
    pub const LAZY: u16 = 32; // a function without its own properties yet
    pub const ARRAY: u16 = 64;
    pub const EXOTIC: u16 = 128; // property access isn't the usual one
    pub const DICT: u16 = 256; // no shared shape
    pub const FROZEN: u16 = 512; // its elements can't change
    pub const SEALED: u16 = 1024; // its elements can't be removed
    pub const LENGTH_FIXED: u16 = 2048;
    pub const CLASS: u16 = 4096; // a class: can't be called without `new`
    pub const MARK: u16 = 8192;
    pub const FREE: u16 = 16384;
}

/// Shapes of objects that share theirs with no one.
pub const OWN_SHAPE: u32 = 1 << 31;
/// More properties than this go into a table of the object's own.
const MOST_SHARED: u32 = 128;
const NOBODY: u32 = u32::MAX;

struct Shape {
    proto: u32,
    parent: u32,
    key: Key,
    attrs: u8,
    count: u32,
    next: Vec<(Key, u8, u32)>,
    next_map: Option<Box<QuickMap<(Key, u8), u32>>>,
    table: Option<Box<QuickMap<Key, (u32, u8)>>>,
    keys: Option<Rc<Vec<(Key, u8)>>>,
}

/// Properties of an object with a shape of its own.
#[derive(Default, Debug)]
pub struct Dict {
    proto: u32,
    map: QuickMap<Key, u32>,
    /// By slot; `None` where one was removed.
    keys: Vec<Option<(Key, u8)>>,
}

#[derive(Default, Debug)]
pub struct Ext {
    dict: Option<Dict>,
    /// Numbered properties, if they are far apart or special.
    pub sparse: BTreeMap<u32, (Value, u8)>,
    /// An array's length, if its elements are in `sparse`.
    pub length: u32,
}

#[derive(Debug, Default)]
pub struct Obj {
    pub shape: u32,
    pub flags: u16,
    pub slots: Vec<Value>,
    /// Numbered properties from 0 on, with gaps as `Empty`.
    pub elems: Vec<Value>,
    pub kind: Kind,
    pub ext: Option<Box<Ext>>,
}

/// The first byte says which it is; machine code asks for the numbered ones.
#[derive(Debug, Default)]
#[repr(C, u8)]
pub enum Kind {
    #[default]
    Ordinary,
    Array,
    Arguments,
    /// `arguments` that change with the parameters.
    Mapped(Box<Mapped>),
    Function(Box<Closure>) = KIND_FUNCTION,
    Native(Box<Native>),
    Bound(Box<Bound>),
    Error,
    Bool(bool),
    Num(f64),
    Str(JsStr),
    Sym(SymId),
    Big(Rc<BigInt>),
    Date(f64),
    RegExp(Box<RegExp>),
    Map(Box<Table>),
    Set(Box<Table>),
    WeakMap(Box<QuickMap<WeakKey, Value>>),
    WeakSet(Box<QuickSet<WeakKey>>),
    WeakRef(Option<WeakKey>),
    Registry(Box<Registry>),
    ArrayIter(Box<ArrayIter>),
    TableIter(Box<TableIter>),
    StringIter(Box<(JsStr, usize)>),
    RegExpIter(Box<RegExpIter>),
    ForIn(Box<ForIn>),
    Promise(Box<Promise>),
    Generator(Box<Coroutine>),
    AsyncGenerator(Box<AsyncGenerator>),
    Proxy(Box<Proxy>),
    Buffer(Box<Buffer>) = KIND_BUFFER,
    Typed(Box<Typed>) = KIND_TYPED,
    View(Box<Typed>),
    /// A module seen as an object.
    Namespace(u32),
    Helper(Box<Helper>),
    /// An iterator wrapped to have the usual methods.
    Wrapped(Box<(Value, Value)>),
    AsyncFromSync(Box<(Value, Value)>),
    /// Things to dispose of; the flag says `await`.
    Stack(Box<Disposables>),
    /// Something of the host's.
    Host(u32),
    Wasm(Box<crate::wasm::WasmObj>),
}

#[derive(Debug)]
pub struct Mapped {
    pub env: EnvId,
    pub slots: Vec<Option<u32>>,
}

/// A function of the program, with the variables around it.
#[derive(Debug)]
pub struct Closure {
    pub proto: Rc<Proto>,
    pub env: EnvId,
    /// The object it was defined on, for `super`.
    pub home: Option<ObjId>,
    /// For classes: sets the fields of new objects.
    pub fields: Option<ObjId>,
    pub made: Made,
}

/// What is known about the objects `new` makes with a function.
#[derive(Clone, Copy, Debug)]
pub struct Made {
    /// The function's own shape, and where its `prototype` is.
    pub of: u32,
    pub slot: u32,
    pub proto: u32,
    /// The shape the objects begin with, and how many properties they get.
    pub shape: u32,
    pub room: u32,
    /// `instanceof` has nothing to ask but the prototype.
    pub direct: bool,
}

impl Made {
    /// The room of what was only seen by `instanceof`.
    pub const NOT_MADE: u32 = u32::MAX;
    pub const UNKNOWN: Made = Made {
        of: u32::MAX,
        slot: 0,
        proto: 0,
        shape: 0,
        room: 0,
        direct: false,
    };
}

/// Where a built-in function's arguments are: on the stack.
#[derive(Clone, Copy, Debug)]
pub struct Args {
    /// The place of `this`; the function itself is before it.
    pub at: usize,
    pub n: usize,
    /// `new.target`, if it was called with `new`.
    pub target: Option<ObjId>,
}

pub type NativeFn = fn(&mut crate::vm::Vm, Args) -> crate::vm::Res<Value>;

#[derive(Debug)]
pub struct Native {
    pub f: NativeFn,
    pub name: Atom,
    pub length: u32,
    /// What the function was made with.
    pub data: Vec<Value>,
    /// The realm it is of: see [`crate::realm`].
    pub realm: u32,
}

#[derive(Debug)]
pub struct Bound {
    pub target: ObjId,
    pub this: Value,
    pub args: Vec<Value>,
}

#[derive(Debug)]
pub struct RegExp {
    pub source: JsStr,
    pub flags: JsStr,
    pub program: Rc<crate::regexp::Program>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum WeakKey {
    Obj(ObjId),
    Sym(SymId),
}

#[derive(Debug)]
pub struct Registry {
    pub callback: ObjId,
    /// What to watch, what to tell, and a token to stop.
    pub cells: Vec<(WeakKey, Value, Option<WeakKey>)>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Each {
    Keys,
    Values,
    Entries,
}

#[derive(Debug)]
pub struct ArrayIter {
    /// `Undefined` once it is done.
    pub target: Value,
    pub next: usize,
    pub each: Each,
}

#[derive(Debug)]
pub struct TableIter {
    pub table: Option<ObjId>,
    pub at: Cursor,
    pub each: Each,
    pub of_set: bool,
}

#[derive(Debug)]
pub struct RegExpIter {
    pub regexp: Value,
    pub text: JsStr,
    pub global: bool,
    pub full: bool,
    pub done: bool,
}

#[derive(Debug)]
pub struct ForIn {
    pub object: Option<ObjId>,
    pub keys: Vec<Key>,
    pub next: usize,
    /// Names seen on objects before this one in the chain.
    pub seen: QuickSet<Key>,
    /// Nothing can have changed: no need to ask again for each name.
    pub plain: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    Pending,
    Fulfilled,
    Rejected,
}

#[derive(Debug)]
pub struct Promise {
    pub state: State,
    pub value: Value,
    pub reactions: Vec<Reaction>,
    pub handled: bool,
}

/// What happens when a promise is settled.
#[derive(Debug, Clone)]
pub enum Reaction {
    /// `then`: handlers, and what to do with their results.
    Then {
        ok: Value,
        err: Value,
        next: Option<Capability>,
    },
    /// An async function goes on.
    Resume(ObjId),
}

#[derive(Debug, Clone)]
pub struct Capability {
    pub promise: Value,
    pub resolve: Value,
    pub reject: Value,
}

/// A function that has stopped in the middle.
#[derive(Debug, Default)]
pub struct Coroutine {
    pub frame: Option<Box<crate::vm::Frame>>,
    pub registers: Vec<Value>,
    pub running: bool,
    /// It hasn't run at all since `Start`.
    pub fresh: bool,
    /// For async functions: the promise of the result.
    pub promise: Option<ObjId>,
}

#[derive(Debug, Default)]
pub struct AsyncGenerator {
    pub co: Coroutine,
    /// Calls that wait for their turn: how (as in `yield*`), value, promise.
    pub queue: VecDeque<(u8, Value, Capability)>,
    pub done: bool,
    /// Stopped at an `await`.
    pub waiting: bool,
    /// Waiting for the value of a `return`.
    pub draining: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Proxy {
    /// `None` once revoked.
    pub both: Option<(ObjId, ObjId)>,
}

#[derive(Debug, Default)]
pub struct Buffer {
    pub data: Vec<u8>,
    pub detached: bool,
    /// It is a WebAssembly memory's, which alone may detach it.
    pub memory: bool,
    pub max: Option<usize>,
    pub shared: bool,
    pub immutable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Elem {
    I8,
    U8,
    U8C,
    I16,
    U16,
    I32,
    U32,
    F16,
    F32,
    F64,
    I64,
    U64,
}

impl Elem {
    pub const ALL: [Elem; 12] = [
        Elem::I8,
        Elem::U8,
        Elem::U8C,
        Elem::I16,
        Elem::U16,
        Elem::I32,
        Elem::U32,
        Elem::F16,
        Elem::F32,
        Elem::F64,
        Elem::I64,
        Elem::U64,
    ];
    pub fn size(self) -> usize {
        match self {
            Elem::I8 | Elem::U8 | Elem::U8C => 1,
            Elem::I16 | Elem::U16 | Elem::F16 => 2,
            Elem::I32 | Elem::U32 | Elem::F32 => 4,
            _ => 8,
        }
    }
    pub fn is_big(self) -> bool {
        matches!(self, Elem::I64 | Elem::U64)
    }
    pub fn name(self) -> Atom {
        [
            n::C_INT8_ARRAY,
            n::C_UINT8_ARRAY,
            n::C_UINT8_CLAMPED_ARRAY,
            n::C_INT16_ARRAY,
            n::C_UINT16_ARRAY,
            n::C_INT32_ARRAY,
            n::C_UINT32_ARRAY,
            n::C_FLOAT16_ARRAY,
            n::C_FLOAT32_ARRAY,
            n::C_FLOAT64_ARRAY,
            n::C_BIG_INT64_ARRAY,
            n::C_BIG_UINT64_ARRAY,
        ][self as usize]
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Typed {
    pub buffer: ObjId,
    pub elem: Elem,
    pub offset: usize,
    /// `None`: as long as the buffer, which can grow.
    pub length: Option<usize>,
}

/// `Iterator.prototype.map` and the like.
#[derive(Debug)]
pub struct Helper {
    pub what: u8,
    pub iter: Value,
    pub next: Value,
    pub f: Value,
    pub count: f64,
    /// For `flatMap`: what is being gone through.
    pub inner: Option<(Value, Value)>,
    pub more: Vec<Value>,
    pub done: bool,
    pub running: bool,
    pub started: bool,
}

#[derive(Debug, Default)]
pub struct Disposables {
    pub list: Vec<(Value, Value, u8)>,
    pub disposed: bool,
    pub is_async: bool,
}

/// A map or set that keeps the order things were put in.
#[derive(Debug, Default)]
pub struct Table {
    map: QuickMap<TableKey, usize>,
    items: Vec<Item>,
    /// The number the next item gets; they only go up.
    number: u64,
    /// How often gaps were closed: places from before are no good then.
    closed: u32,
}

#[derive(Debug)]
struct Item {
    number: u64,
    /// `None` once removed.
    pair: Option<(Value, Value)>,
}

/// How far someone has gone through a [`Table`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Cursor {
    place: usize,
    number: u64,
    closed: u32,
}

#[derive(Debug, PartialEq, Eq, Hash, Clone)]
enum TableKey {
    Undefined,
    Null,
    Bool(bool),
    Num(u64),
    Str(JsStr),
    Sym(SymId),
    Big(String),
    Obj(ObjId),
}

fn table_key(v: &Value) -> TableKey {
    match v {
        Value::Null => TableKey::Null,
        Value::Bool(b) => TableKey::Bool(*b),
        Value::Num(n) if n.is_nan() => TableKey::Num(f64::NAN.to_bits()),
        Value::Num(n) => TableKey::Num((n + 0.0).to_bits()),
        Value::Str(s) => TableKey::Str(s.clone()),
        Value::Sym(s) => TableKey::Sym(*s),
        Value::Big(b) => TableKey::Big(b.to_radix(16)),
        Value::Obj(o) => TableKey::Obj(*o),
        _ => TableKey::Undefined,
    }
}

impl Table {
    pub fn len(&self) -> usize {
        self.map.len()
    }
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
    pub fn get(&self, k: &Value) -> Option<&Value> {
        let i = *self.map.get(&table_key(k))?;
        self.items[i].pair.as_ref().map(|x| &x.1)
    }
    pub fn has(&self, k: &Value) -> bool {
        self.map.contains_key(&table_key(k))
    }
    pub fn set(&mut self, k: Value, v: Value) {
        let key = table_key(&k);
        if let Some(i) = self.map.get(&key) {
            if let Some(x) = &mut self.items[*i].pair {
                x.1 = v;
            }
            return;
        }
        let k = match k {
            Value::Num(n) => Value::Num(n + 0.0),
            k => k,
        };
        self.map.insert(key, self.items.len());
        self.items.push(Item {
            number: self.number,
            pair: Some((k, v)),
        });
        self.number += 1;
    }
    pub fn remove(&mut self, k: &Value) -> bool {
        let Some(i) = self.map.remove(&table_key(k)) else {
            return false;
        };
        self.items[i].pair = None;
        let gaps = self.items.len() - self.map.len();
        if gaps > 32 && gaps > self.map.len() {
            self.items.retain(|i| i.pair.is_some());
            for (i, x) in self.items.iter().enumerate() {
                if let Some((k, _)) = &x.pair {
                    self.map.insert(table_key(k), i);
                }
            }
            self.closed += 1;
        }
        true
    }
    pub fn clear(&mut self) {
        self.map.clear();
        self.items.clear();
        self.closed += 1;
    }
    pub fn pairs(&self) -> impl Iterator<Item = &(Value, Value)> {
        self.items.iter().filter_map(|i| i.pair.as_ref())
    }
    /// The next item, also of ones added on the way.
    pub fn step(&self, c: &mut Cursor) -> Option<(Value, Value)> {
        if c.closed != self.closed {
            c.place = self.items.partition_point(|i| i.number < c.number);
            c.closed = self.closed;
        }
        while let Some(i) = self.items.get(c.place) {
            c.place += 1;
            c.number = i.number + 1;
            if let Some(p) = &i.pair {
                return Some(p.clone());
            }
        }
        None
    }
}

/// Variables that inner functions use.
#[derive(Debug, Default)]
pub struct Env {
    pub parent: u32,
    pub vals: Vec<Value>,
    mark: bool,
    free: bool,
}

/// The objects built-in prototypes are, by number.
#[derive(Debug, Clone, Copy)]
pub struct Protos(pub [ObjId; PROTOS]);

macro_rules! protos {
    ($($id:ident)*) => {
        /// Prototypes of built-in kinds of objects.
        #[allow(clippy::upper_case_acronyms)]
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum P { $($id),* }
        pub const PROTOS: usize = [$(P::$id),*].len();
    };
}
protos! {
    Object Function Array String Number Boolean Symbol BigInt Date RegExp
    Error EvalError RangeError ReferenceError SyntaxError TypeError URIError AggregateError
    SuppressedError
    Iterator ArrayIterator StringIterator MapIterator SetIterator RegExpStringIterator
    AsyncIterator AsyncFromSyncIterator IteratorHelper WrapForValidIterator
    GeneratorFunction Generator AsyncFunction AsyncGeneratorFunction AsyncGenerator
    Promise Map Set WeakMap WeakSet WeakRef FinalizationRegistry
    ArrayBuffer SharedArrayBuffer DataView TypedArray
    Int8 Uint8 Uint8Clamped Int16 Uint16 Int32 Uint32 Float16 Float32 Float64 BigInt64 BigUint64
    DisposableStack AsyncDisposableStack
    WasmModule WasmInstance WasmMemory WasmTable WasmGlobal WasmTag WasmException
    CompileError LinkError RuntimeError
}

/// What of the heap each realm has of its own.
pub struct HeapWorld {
    pub protos: Protos,
    plain_shape: u32,
    array_shape: u32,
}

impl Default for HeapWorld {
    fn default() -> Self {
        HeapWorld {
            protos: Protos([ObjId(0); PROTOS]),
            plain_shape: u32::MAX,
            array_shape: u32::MAX,
        }
    }
}

pub struct Heap {
    pub objs: Vec<Obj>,
    free: Vec<u32>,
    pub envs: Vec<Env>,
    env_free: Vec<u32>,
    shapes: Vec<Shape>,
    roots: QuickMap<(u32, bool), u32>,
    own_shapes: u32,
    pub atoms: Atoms,
    /// Descriptions of symbols; the flag says `#private`.
    pub symbols: Vec<(Option<JsStr>, bool)>,
    /// Changes when an object used as a prototype does.
    pub epoch: u32,
    pub protos: Protos,
    /// Roughly how much memory objects use, and when to collect next.
    pub bytes: usize,
    pub collect_at: usize,
    every: Option<usize>,
    /// How many objects there are.
    pub live: usize,
    plain_shape: u32,
    array_shape: u32,
    /// Realms with functions that were alive at the last collection.
    pub realms: Vec<bool>,
    /// The prototypes of each realm.
    pub all_protos: Vec<Protos>,
}

impl Default for Heap {
    fn default() -> Self {
        Self::new()
    }
}

/// How many values' room a freed object keeps.
const KEPT_ROOM: usize = 8;
/// How much is allocated before the first collection. Little enough to stay in
/// the memory that is near the processor.
const FIRST_COLLECTION: usize = 8 << 20;

impl Heap {
    pub fn swap_world(&mut self, w: &mut HeapWorld) {
        std::mem::swap(&mut self.protos, &mut w.protos);
        std::mem::swap(&mut self.plain_shape, &mut w.plain_shape);
        std::mem::swap(&mut self.array_shape, &mut w.array_shape);
    }

    pub fn new() -> Heap {
        Heap::with_atoms(Atoms::new())
    }

    /// One that knows these names already.
    pub fn with_atoms(atoms: Atoms) -> Heap {
        let symbols = sym::NAMES
            .iter()
            .map(|s| (Some(JsStr::from(format!("Symbol.{s}"))), false))
            .collect();
        Heap {
            objs: Vec::with_capacity(4096),
            free: Vec::new(),
            envs: Vec::with_capacity(256),
            env_free: Vec::new(),
            shapes: Vec::with_capacity(1024),
            roots: Default::default(),
            own_shapes: OWN_SHAPE,
            atoms,
            symbols,
            epoch: 1,
            protos: Protos([ObjId(0); PROTOS]),
            bytes: 0,
            collect_at: FIRST_COLLECTION,
            every: None,
            live: 0,
            plain_shape: u32::MAX,
            array_shape: u32::MAX,
            realms: Vec::new(),
            all_protos: Vec::new(),
        }
    }

    #[inline(always)]
    pub fn obj(&self, id: ObjId) -> &Obj {
        debug_assert!(self.objs[id.0 as usize].flags & flag::FREE == 0);
        &self.objs[id.0 as usize]
    }
    #[inline(always)]
    pub fn obj_mut(&mut self, id: ObjId) -> &mut Obj {
        debug_assert!(self.objs[id.0 as usize].flags & flag::FREE == 0);
        &mut self.objs[id.0 as usize]
    }
    /// Collect after every `bytes` new ones: slow, but it soon finds what was
    /// freed too early.
    pub fn collect_every(&mut self, bytes: usize) {
        self.every = Some(bytes);
        self.collect_at = self.bytes + bytes;
    }
    pub fn proto(&self, p: P) -> ObjId {
        self.protos.0[p as usize]
    }
    /// That of another realm.
    pub fn proto_in(&self, realm: u32, p: P) -> ObjId {
        let all = self.all_protos.get(realm as usize);
        all.map_or(self.proto(p), |x| x.0[p as usize])
    }
    /// The prototypes there are now are those of this realm.
    pub fn note_protos(&mut self, realm: u32) {
        let n = self.all_protos.len().max(realm as usize + 1);
        let new = self.protos;
        self.all_protos.resize(n, new);
        self.all_protos[realm as usize] = new;
    }
    pub fn has_flag(&self, id: ObjId, f: u16) -> bool {
        self.obj(id).flags & f != 0
    }

    // ---- shapes ----

    /// The shape of an object without properties.
    fn root(&mut self, proto: u32, lazy: bool) -> u32 {
        if let Some(s) = self.roots.get(&(proto, lazy)) {
            return *s;
        }
        let s = self.shapes.len() as u32;
        self.shapes.push(Shape {
            proto,
            parent: NOBODY,
            key: Key::Idx(0),
            attrs: 0,
            count: 0,
            next: Vec::new(),
            next_map: None,
            table: None,
            keys: None,
        });
        self.roots.insert((proto, lazy), s);
        s
    }

    fn note_proto(&mut self, proto: Option<ObjId>) -> u32 {
        match proto {
            None => NOBODY,
            Some(p) => {
                let o = self.obj_mut(p);
                if o.flags & flag::PROTO == 0 {
                    o.flags |= flag::PROTO;
                    self.epoch += 1;
                }
                p.0
            }
        }
    }

    /// The shape of `{}`.
    #[inline]
    pub fn plain_shape(&mut self) -> u32 {
        if self.plain_shape == u32::MAX {
            let p = self.proto(P::Object);
            self.plain_shape = self.root_shape(Some(p));
        }
        self.plain_shape
    }

    pub fn root_shape(&mut self, proto: Option<ObjId>) -> u32 {
        let p = self.note_proto(proto);
        self.root(p, false)
    }

    /// The shape with one property more.
    fn with_property(&mut self, from: u32, key: Key, attrs: u8) -> u32 {
        let s = &self.shapes[from as usize];
        if let Some(m) = &s.next_map {
            if let Some(t) = m.get(&(key, attrs)) {
                return *t;
            }
        } else if let Some(t) = s.next.iter().find(|t| t.0 == key && t.1 == attrs) {
            return t.2;
        }
        let id = self.shapes.len() as u32;
        let s = &mut self.shapes[from as usize];
        // The table moves on to the newest shape, which needs it next.
        let mut table = s.table.take();
        if let Some(t) = &mut table {
            t.insert(key, (s.count, attrs));
        }
        if let Some(m) = &mut s.next_map {
            m.insert((key, attrs), id);
        } else if s.next.len() < 8 {
            s.next.push((key, attrs, id));
        } else {
            let mut m: QuickMap<(Key, u8), u32> =
                s.next.drain(..).map(|t| ((t.0, t.1), t.2)).collect();
            m.insert((key, attrs), id);
            s.next_map = Some(Box::new(m));
        }
        let (proto, count) = (s.proto, s.count + 1);
        self.shapes.push(Shape {
            proto,
            parent: from,
            key,
            attrs,
            count,
            next: Vec::new(),
            next_map: None,
            table,
            keys: None,
        });
        id
    }

    /// Whether shape `b` is `a` with one property more.
    pub fn follows(&self, a: u32, b: u32) -> bool {
        b < OWN_SHAPE && self.shapes[b as usize].parent == a
    }

    fn shape_find(&mut self, shape: u32, key: Key) -> Option<(u32, u8)> {
        let s = &self.shapes[shape as usize];
        if let Some(t) = &s.table {
            return t.get(&key).copied();
        }
        if s.count <= 8 {
            let mut s = s;
            while s.count > 0 {
                if s.key == key {
                    return Some((s.count - 1, s.attrs));
                }
                s = &self.shapes[s.parent as usize];
            }
            return None;
        }
        let mut t: QuickMap<Key, (u32, u8)> = Default::default();
        let mut at = shape;
        while self.shapes[at as usize].count > 0 {
            let s = &self.shapes[at as usize];
            t.insert(s.key, (s.count - 1, s.attrs));
            at = s.parent;
        }
        let found = t.get(&key).copied();
        self.shapes[shape as usize].table = Some(Box::new(t));
        found
    }

    fn shape_keys(&mut self, shape: u32) -> Rc<Vec<(Key, u8)>> {
        if let Some(k) = &self.shapes[shape as usize].keys {
            return k.clone();
        }
        let mut v = Vec::new();
        let mut at = shape;
        while self.shapes[at as usize].count > 0 {
            let s = &self.shapes[at as usize];
            v.push((s.key, s.attrs));
            at = s.parent;
        }
        v.reverse();
        let v = Rc::new(v);
        self.shapes[shape as usize].keys = Some(v.clone());
        v
    }

    fn own_shape(&mut self) -> u32 {
        self.own_shapes += 1;
        self.own_shapes
    }

    /// Give an object a shape and table of its own.
    fn make_dict(&mut self, id: ObjId) {
        if self.has_flag(id, flag::DICT) {
            return;
        }
        let shape = self.obj(id).shape;
        let keys = self.shape_keys(shape);
        let d = Dict {
            proto: self.shapes[shape as usize].proto,
            map: keys
                .iter()
                .enumerate()
                .map(|(i, k)| (k.0, i as u32))
                .collect(),
            keys: keys.iter().map(|k| Some(*k)).collect(),
        };
        let own = self.own_shape();
        let o = self.obj_mut(id);
        o.ext.get_or_insert_default().dict = Some(d);
        o.flags |= flag::DICT;
        o.shape = own;
        self.changed(id);
    }

    fn dict(&mut self, id: ObjId) -> &mut Dict {
        let e = self.obj_mut(id).ext.as_mut().expect("a table");
        e.dict.as_mut().expect("a table")
    }

    /// What was remembered about objects behind this one is out of date.
    #[inline]
    fn changed(&mut self, id: ObjId) {
        if self.obj(id).flags & flag::PROTO != 0 {
            self.epoch += 1;
        }
    }

    // ---- making objects ----

    pub fn alloc(&mut self, proto: Option<ObjId>, kind: Kind) -> ObjId {
        let shape = self.root_shape(proto);
        self.alloc_with(shape, 0, kind)
    }

    pub fn alloc_with(&mut self, shape: u32, flags: u16, kind: Kind) -> ObjId {
        self.bytes += std::mem::size_of::<Obj>() + 32;
        self.live += 1;
        match self.free.pop() {
            Some(i) => {
                // It may have kept some room for its properties.
                let o = &mut self.objs[i as usize];
                o.shape = shape;
                o.flags = flags;
                o.kind = kind;
                ObjId(i)
            }
            None => {
                self.objs.push(Obj {
                    shape,
                    flags,
                    slots: Vec::new(),
                    elems: Vec::new(),
                    kind,
                    ext: None,
                });
                ObjId(self.objs.len() as u32 - 1)
            }
        }
    }

    pub fn alloc_array(&mut self, elems: Vec<Value>) -> ObjId {
        if self.array_shape == u32::MAX {
            let p = self.proto(P::Array);
            self.array_shape = self.root_shape(Some(p));
        }
        let shape = self.array_shape;
        self.bytes += elems.capacity() * 16;
        let id = self.alloc_with(shape, flag::ARRAY, Kind::Array);
        self.obj_mut(id).elems = elems;
        id
    }

    pub fn alloc_function(&mut self, proto: ObjId, flags: u16, kind: Kind) -> ObjId {
        let p = self.note_proto(Some(proto));
        let shape = self.root(p, true);
        self.bytes += 64;
        self.alloc_with(shape, flags | flag::CALLABLE | flag::LAZY, kind)
    }

    /// A scope with `vars` undefined variables, and then ones that may not be
    /// used yet.
    pub fn alloc_scope(&mut self, parent: EnvId, vars: usize, total: usize) -> EnvId {
        self.bytes += std::mem::size_of::<Env>() + total * 16;
        let i = match self.env_free.pop() {
            Some(i) => i as usize,
            None => {
                self.envs.push(Env::default());
                self.envs.len() - 1
            }
        };
        let e = &mut self.envs[i];
        e.parent = parent.0;
        e.free = false;
        e.vals.reserve_exact(total);
        e.vals.resize(vars, Value::Undefined);
        e.vals.resize(total, Value::Empty);
        EnvId(i as u32)
    }

    pub fn alloc_env(&mut self, parent: EnvId, vals: Vec<Value>) -> EnvId {
        self.bytes += std::mem::size_of::<Env>() + vals.capacity() * 16;
        let e = Env {
            parent: parent.0,
            vals,
            mark: false,
            free: false,
        };
        match self.env_free.pop() {
            Some(i) => {
                self.envs[i as usize] = e;
                EnvId(i)
            }
            None => {
                self.envs.push(e);
                EnvId(self.envs.len() as u32 - 1)
            }
        }
    }

    pub fn new_symbol(&mut self, description: Option<JsStr>, private: bool) -> SymId {
        self.symbols.push((description, private));
        self.bytes += 32;
        SymId(self.symbols.len() as u32 - 1)
    }

    pub fn is_private(&self, k: Key) -> bool {
        matches!(k, Key::Sym(s) if self.symbols[s.0 as usize].1)
    }

    // ---- a function's own properties, made when somebody looks ----

    fn is_lazy_key(k: Key) -> bool {
        matches!(k, Key::Str(n::LENGTH | n::NAME | n::PROTOTYPE))
    }

    pub fn wake(&mut self, id: ObjId) {
        let o = self.obj_mut(id);
        if o.flags & flag::LAZY == 0 {
            return;
        }
        o.flags &= !flag::LAZY;
        let mut realm = 0;
        let (length, name, proto) = match &o.kind {
            Kind::Function(c) => {
                let p = &c.proto;
                realm = p.realm.get();
                let proto = match p.kind {
                    _ if p.is_gen && p.is_async => Some(P::AsyncGenerator),
                    _ if p.is_gen => Some(P::Generator),
                    crate::ast::FnKind::Normal if !p.is_async => Some(P::Object),
                    _ => None,
                };
                (p.length, p.name, proto.map(|k| (k, p.is_gen)))
            }
            Kind::Native(f) => (f.length, f.name, None),
            _ => (0, n::EMPTY, None),
        };
        let old = o.shape;
        let parent = self.shapes[old as usize].proto;
        let shape = self.root(parent, false);
        self.obj_mut(id).shape = shape;
        let name = Value::Str(self.atoms.str(name).clone());
        self.add(id, Key::Str(n::LENGTH), Value::Num(length as f64), C);
        self.add(id, Key::Str(n::NAME), name, C);
        if let Some((k, is_gen)) = proto {
            let p = self.alloc(Some(self.proto_in(realm, k)), Kind::Ordinary);
            if !is_gen {
                self.add(p, Key::Str(n::CONSTRUCTOR), Value::Obj(id), WC);
            }
            self.add(id, Key::Str(n::PROTOTYPE), Value::Obj(p), W);
        }
    }

    // ---- named properties ----

    /// The slot and attributes of a property with a name (not a number).
    pub fn find(&mut self, id: ObjId, key: Key) -> Option<(u32, u8)> {
        let o = self.obj(id);
        if o.flags & (flag::LAZY | flag::DICT) == 0 {
            let s = o.shape;
            return self.shape_find(s, key);
        }
        if o.flags & flag::LAZY != 0 {
            if !Self::is_lazy_key(key) {
                return None;
            }
            self.wake(id);
            return self.find(id, key);
        }
        let d = o.ext.as_ref()?.dict.as_ref()?;
        let i = *d.map.get(&key)?;
        Some((i, d.keys[i as usize]?.1))
    }

    /// Add a property that isn't there.
    pub fn add(&mut self, id: ObjId, key: Key, v: Value, attrs: u8) {
        if self.has_flag(id, flag::LAZY) {
            self.wake(id);
        }
        self.bytes += 16;
        let o = self.obj(id);
        if o.flags & flag::DICT != 0 {
            let d = self.dict(id);
            d.map.insert(key, d.keys.len() as u32);
            d.keys.push(Some((key, attrs)));
            self.obj_mut(id).slots.push(v);
            self.bytes += 32;
        } else if self.shapes[o.shape as usize].count >= MOST_SHARED {
            self.make_dict(id);
            return self.add(id, key, v, attrs);
        } else {
            let from = o.shape;
            let shape = self.with_property(from, key, attrs);
            let o = self.obj_mut(id);
            o.shape = shape;
            o.slots.push(v);
        }
        self.changed(id);
    }

    /// Change the attributes of a property that is there.
    pub fn set_attrs(&mut self, id: ObjId, key: Key, attrs: u8) {
        let Some((slot, old)) = self.find(id, key) else {
            return;
        };
        if old == attrs {
            return;
        }
        if self.has_flag(id, flag::DICT) {
            let own = self.own_shape();
            self.dict(id).keys[slot as usize] = Some((key, attrs));
            self.obj_mut(id).shape = own;
        } else {
            let shape = self.obj(id).shape;
            let keys = self.shape_keys(shape);
            let mut s = self.root(self.shapes[shape as usize].proto, false);
            for (k, a) in keys.iter() {
                s = self.with_property(s, *k, if *k == key { attrs } else { *a });
            }
            self.obj_mut(id).shape = s;
        }
        self.changed(id);
    }

    pub fn remove(&mut self, id: ObjId, key: Key) {
        let Some((slot, _)) = self.find(id, key) else {
            return;
        };
        let o = self.obj(id);
        if o.flags & flag::DICT == 0 {
            let s = &self.shapes[o.shape as usize];
            if s.count == slot + 1 {
                // The newest goes: back to the shape before it.
                let parent = s.parent;
                let o = self.obj_mut(id);
                o.shape = parent;
                o.slots.pop();
                self.changed(id);
                return;
            }
            self.make_dict(id);
        }
        let own = self.own_shape();
        let d = self.dict(id);
        d.map.remove(&key);
        d.keys[slot as usize] = None;
        let gaps = d.keys.len() - d.map.len();
        if gaps > 32 && gaps > d.map.len() {
            // Close up the gaps.
            let keep: Vec<bool> = d.keys.iter().map(Option::is_some).collect();
            d.keys.retain(Option::is_some);
            d.map = (0..d.keys.len() as u32)
                .filter_map(|i| Some((d.keys[i as usize]?.0, i)))
                .collect();
            let mut k = keep.iter();
            self.obj_mut(id)
                .slots
                .retain(|_| *k.next().unwrap_or(&false));
        } else {
            self.obj_mut(id).slots[slot as usize] = Value::Undefined;
        }
        self.obj_mut(id).shape = own;
        self.changed(id);
    }

    /// Names (not numbers) in the order they were added.
    pub fn names(&mut self, id: ObjId) -> Rc<Vec<(Key, u8)>> {
        self.wake(id);
        if self.has_flag(id, flag::DICT) {
            let v = self.dict(id).keys.iter().flatten().copied().collect();
            return Rc::new(v);
        }
        let s = self.obj(id).shape;
        self.shape_keys(s)
    }

    pub fn proto_of(&self, id: ObjId) -> Option<ObjId> {
        let o = self.obj(id);
        let p = if o.flags & flag::DICT != 0 {
            o.ext.as_ref()?.dict.as_ref()?.proto
        } else {
            self.shapes[o.shape as usize].proto
        };
        (p != NOBODY).then_some(ObjId(p))
    }

    pub fn set_proto(&mut self, id: ObjId, proto: Option<ObjId>) {
        self.wake(id);
        let p = self.note_proto(proto);
        if self.has_flag(id, flag::DICT) {
            let own = self.own_shape();
            self.dict(id).proto = p;
            self.obj_mut(id).shape = own;
        } else {
            let shape = self.obj(id).shape;
            let keys = self.shape_keys(shape);
            let mut s = self.root(p, false);
            for (k, a) in keys.iter() {
                s = self.with_property(s, *k, *a);
            }
            self.obj_mut(id).shape = s;
        }
        self.changed(id);
    }

    // ---- numbered properties ----

    fn elem_attrs(flags: u16) -> u8 {
        if flags & flag::FROZEN != 0 {
            E
        } else if flags & flag::SEALED != 0 {
            W | E
        } else {
            WEC
        }
    }

    pub fn elem(&self, id: ObjId, i: u32) -> Option<(Value, u8)> {
        let o = self.obj(id);
        if o.flags & flag::SPARSE != 0 {
            return o.ext.as_ref()?.sparse.get(&i).cloned();
        }
        match o.elems.get(i as usize) {
            None | Some(Value::Empty) => None,
            Some(v) => Some((v.clone(), Self::elem_attrs(o.flags))),
        }
    }

    pub fn has_elem(&self, id: ObjId, i: u32) -> bool {
        let o = self.obj(id);
        if o.flags & flag::SPARSE != 0 {
            return o.ext.as_ref().is_some_and(|e| e.sparse.contains_key(&i));
        }
        !matches!(o.elems.get(i as usize), None | Some(Value::Empty))
    }

    /// Move numbered properties into a tree.
    pub fn make_sparse(&mut self, id: ObjId) {
        let o = self.obj_mut(id);
        if o.flags & flag::SPARSE != 0 {
            return;
        }
        let attrs = Self::elem_attrs(o.flags);
        o.flags |= flag::SPARSE;
        o.flags &= !(flag::FROZEN | flag::SEALED);
        let elems = std::mem::take(&mut o.elems);
        let e = o.ext.get_or_insert_default();
        e.length = elems.len() as u32;
        let n = elems.len();
        for (i, v) in elems.into_iter().enumerate() {
            if !v.is_empty() {
                e.sparse.insert(i as u32, (v, attrs));
            }
        }
        self.bytes += n * 48;
    }

    /// Back to a plain list once most places are filled.
    fn make_dense(&mut self, id: ObjId) {
        let o = self.obj_mut(id);
        let Some(e) = &mut o.ext else { return };
        if o.flags & (flag::LENGTH_FIXED | flag::FIXED) != 0
            || e.sparse.values().any(|v| v.1 != WEC)
        {
            return;
        }
        let mut v = Vec::new();
        let len = if o.flags & flag::ARRAY != 0 {
            e.length as usize
        } else {
            e.sparse.last_key_value().map_or(0, |l| *l.0 as usize + 1)
        };
        v.resize(len, Value::Empty);
        for (i, x) in std::mem::take(&mut e.sparse) {
            v[i as usize] = x.0;
        }
        o.elems = v;
        o.flags &= !flag::SPARSE;
        self.bytes += len * 16;
    }

    /// Put a value at a place, with attributes. Doesn't ask whether it may.
    pub fn put_elem(&mut self, id: ObjId, i: u32, v: Value, attrs: u8) {
        let o = self.obj_mut(id);
        if o.flags & flag::SPARSE == 0 {
            let len = o.elems.len();
            let at = i as usize;
            // Gaps are fine unless they are large: some fill their arrays
            // from the end.
            let near = at <= len + 1024 || at < len + len / 4;
            if attrs == Self::elem_attrs(o.flags) && near {
                if at < len {
                    o.elems[at] = v;
                } else {
                    let before = o.elems.capacity();
                    while o.elems.len() < at {
                        o.elems.push(Value::Empty);
                    }
                    o.elems.push(v);
                    let more = (o.elems.capacity() - before) * 16;
                    self.bytes += more;
                }
                self.changed(id);
                return;
            }
            self.make_sparse(id);
        }
        let o = self.obj_mut(id);
        let e = o.ext.get_or_insert_default();
        e.length = e.length.max(i.saturating_add(1));
        let new = e.sparse.insert(i, (v, attrs)).is_none();
        let (there, len) = (e.sparse.len(), e.length as usize);
        if new {
            self.bytes += 48;
            if there.is_power_of_two() && there >= 32 && there > len / 4 {
                self.make_dense(id);
            }
        }
        self.changed(id);
    }

    pub fn remove_elem(&mut self, id: ObjId, i: u32) {
        let o = self.obj_mut(id);
        if o.flags & flag::SPARSE != 0 {
            if let Some(e) = &mut o.ext {
                e.sparse.remove(&i);
            }
        } else if let Some(v) = o.elems.get_mut(i as usize) {
            *v = Value::Empty;
            if o.flags & flag::ARRAY == 0 {
                while matches!(o.elems.last(), Some(Value::Empty)) {
                    o.elems.pop();
                }
            }
        }
        self.changed(id);
    }

    /// Which numbers there are, in order.
    pub fn elem_keys(&self, id: ObjId) -> Vec<(u32, u8)> {
        let o = self.obj(id);
        if o.flags & flag::SPARSE != 0 {
            let e = o.ext.as_ref();
            return e.map_or_else(Vec::new, |e| {
                e.sparse.iter().map(|(i, v)| (*i, v.1)).collect()
            });
        }
        let a = Self::elem_attrs(o.flags);
        let all = o.elems.iter().enumerate();
        all.filter(|(_, v)| !v.is_empty())
            .map(|(i, _)| (i as u32, a))
            .collect()
    }

    pub fn array_len(&self, id: ObjId) -> u32 {
        let o = self.obj(id);
        if o.flags & flag::SPARSE != 0 {
            return o.ext.as_ref().map_or(0, |e| e.length);
        }
        o.elems.len() as u32
    }

    /// Change an array's length. Says how long it is then: elements that
    /// can't be removed stop it.
    pub fn set_array_len(&mut self, id: ObjId, len: u32) -> u32 {
        let old = self.array_len(id);
        let o = self.obj(id);
        let far = len as usize > o.elems.len() * 2 + (1 << 22);
        let stuck = o.flags & (flag::FROZEN | flag::SEALED) != 0 && len < old;
        if o.flags & flag::SPARSE == 0 && (far || stuck) {
            self.make_sparse(id);
        }
        let o = self.obj_mut(id);
        if o.flags & flag::SPARSE == 0 {
            let before = o.elems.capacity();
            o.elems.resize(len as usize, Value::Empty);
            if (len as usize) < before / 4 {
                o.elems.shrink_to_fit();
            }
            let more = o.elems.capacity().saturating_sub(before) * 16;
            self.bytes += more;
            return len;
        }
        let e = o.ext.get_or_insert_default();
        while let Some((i, (_, attrs))) = e.sparse.last_key_value() {
            if *i < len {
                break;
            }
            if attrs & C == 0 {
                e.length = i + 1;
                return i + 1;
            }
            e.sparse.pop_last();
        }
        e.length = len;
        len
    }

    // ---- collecting ----

    /// Take back everything that can't be reached from `roots`. Returns
    /// callbacks of `FinalizationRegistry` that are due.
    /// `roots` is asked for what is needed in any case, and then for what
    /// functions of another realm need that turn out to be alive.
    pub fn collect(
        &mut self,
        roots: &mut dyn FnMut(Option<u32>, &mut Marker),
    ) -> Vec<(ObjId, Value)> {
        let mut m = Marker {
            realms: Vec::new(),
            known: Vec::new(),
            objs: Vec::new(),
            envs: Vec::new(),
            maybe: Vec::new(),
        };
        roots(None, &mut m);
        m.objs.extend(self.protos.0);
        let mut weak = Vec::new();
        loop {
            self.trace(&mut m, &mut weak);
            // Values in weak maps live as long as their keys do.
            for w in &weak {
                let Kind::WeakMap(t) = &self.obj(*w).kind else {
                    continue;
                };
                for (k, v) in t.iter() {
                    let alive = match k {
                        WeakKey::Obj(o) => self.has_flag(*o, flag::MARK),
                        WeakKey::Sym(_) => true,
                    };
                    if alive {
                        m.value(v);
                    }
                }
            }
            let new = |o: &ObjId| !self.has_flag(*o, flag::MARK);
            m.objs.retain(new);
            m.envs.retain(|e| !self.envs[e.0 as usize].mark);
            for r in std::mem::take(&mut m.realms) {
                roots(Some(r), &mut m);
            }
            if m.objs.is_empty() && m.envs.is_empty() {
                break;
            }
        }
        let due = self.clear_weak(&mut m, roots);
        self.sweep();
        self.realms = m.known;
        due
    }

    fn trace(&mut self, m: &mut Marker, weak: &mut Vec<ObjId>) {
        loop {
            if let Some(e) = m.envs.pop() {
                if e == NO_ENV {
                    continue;
                }
                let env = &mut self.envs[e.0 as usize];
                if !std::mem::replace(&mut env.mark, true) {
                    m.envs.push(EnvId(env.parent));
                    env.vals.iter().for_each(|v| m.value(v));
                }
                continue;
            }
            if let Some(id) = m.maybe.pop() {
                let o = self.objs.get(id.0 as usize);
                if o.is_some_and(|o| o.flags & flag::FREE == 0) {
                    m.objs.push(id);
                }
                continue;
            }
            let Some(id) = m.objs.pop() else { return };
            let o = &mut self.objs[id.0 as usize];
            if o.flags & flag::MARK != 0 {
                continue;
            }
            o.flags |= flag::MARK;
            o.slots.iter().for_each(|v| m.value(v));
            o.elems.iter().for_each(|v| m.value(v));
            let mut proto = NOBODY;
            if let Some(e) = &o.ext {
                e.sparse.values().for_each(|v| m.value(&v.0));
                if let Some(d) = &e.dict {
                    proto = d.proto;
                }
            }
            if o.flags & flag::DICT == 0 {
                proto = self.shapes[o.shape as usize].proto;
            }
            if proto != NOBODY {
                m.objs.push(ObjId(proto));
            }
            if matches!(o.kind, Kind::WeakMap(_)) {
                weak.push(id);
            }
            o.kind.trace(m);
        }
    }

    fn clear_weak(
        &mut self,
        m: &mut Marker,
        roots: &mut dyn FnMut(Option<u32>, &mut Marker),
    ) -> Vec<(ObjId, Value)> {
        let mut due = Vec::new();
        for i in 0..self.objs.len() {
            let f = self.objs[i].flags;
            if f & flag::MARK == 0 {
                continue;
            }
            let kind = &self.objs[i].kind;
            if !matches!(
                kind,
                Kind::WeakMap(_)
                    | Kind::WeakSet(_)
                    | Kind::WeakRef(_)
                    | Kind::Registry(_)
                    | Kind::Map(_)
                    | Kind::Set(_)
            ) {
                continue;
            }
            let mut kind = std::mem::take(&mut self.objs[i].kind);
            let alive = |k: &WeakKey| match k {
                WeakKey::Obj(o) => self.has_flag(*o, flag::MARK) || o.0 as usize == i,
                WeakKey::Sym(_) => true,
            };
            match &mut kind {
                Kind::WeakMap(t) => t.retain(|k, _| alive(k)),
                Kind::WeakSet(t) => t.retain(alive),
                Kind::WeakRef(t) => *t = t.filter(alive),
                Kind::Registry(r) => {
                    let callback = r.callback;
                    r.cells.retain(|c| {
                        let keep = alive(&c.0);
                        if !keep {
                            due.push((callback, c.1.clone()));
                        }
                        keep
                    });
                }
                _ => {}
            }
            self.objs[i].kind = kind;
        }
        // What is told to a callback must survive until then.
        due.iter().for_each(|d: &(ObjId, Value)| m.value(&d.1));
        loop {
            self.trace(m, &mut Vec::new());
            let new = std::mem::take(&mut m.realms);
            if new.is_empty() {
                return due;
            }
            new.into_iter().for_each(|r| roots(Some(r), m));
        }
    }

    /// Free every object and scope that wasn't marked.
    fn sweep(&mut self) {
        let mut bytes = 0;
        let mut proto_gone = false;
        let size = std::mem::size_of::<Obj>() + 32;
        for i in 0..self.objs.len() {
            let o = &mut self.objs[i];
            if o.flags & flag::MARK != 0 {
                o.flags &= !flag::MARK;
                bytes += size + (o.slots.capacity() + o.elems.capacity()) * 16 + o.kind.weight();
                if let Some(e) = &o.ext {
                    bytes += e.sparse.len() * 48;
                    bytes += e.dict.as_ref().map_or(0, |d| d.keys.len() * 48);
                }
            } else if o.flags & flag::FREE == 0 {
                proto_gone |= o.flags & flag::PROTO != 0;
                o.flags = flag::FREE;
                o.shape = 0;
                // A little room is kept for the next object.
                if o.slots.capacity() <= KEPT_ROOM {
                    o.slots.clear();
                } else {
                    o.slots = Vec::new();
                }
                o.elems = Vec::new();
                o.kind = Kind::Ordinary;
                o.ext = None;
                self.free.push(i as u32);
                self.live -= 1;
            }
        }
        for i in 0..self.envs.len() {
            let e = &mut self.envs[i];
            if e.mark {
                e.mark = false;
                bytes += std::mem::size_of::<Env>() + e.vals.capacity() * 16;
            } else if !e.free {
                e.free = true;
                if e.vals.capacity() <= KEPT_ROOM {
                    e.vals.clear();
                } else {
                    e.vals = Vec::new();
                }
                self.env_free.push(i as u32);
            }
        }
        if proto_gone {
            self.epoch += 1;
        }
        self.bytes = bytes;
        self.collect_at = match self.every {
            Some(n) => bytes + n,
            None => (bytes * 2).max(FIRST_COLLECTION),
        };
    }
}

/// Collects what is still to be looked at.
pub struct Marker {
    pub objs: Vec<ObjId>,
    pub envs: Vec<EnvId>,
    /// What looks like an object in WebAssembly's registers.
    pub maybe: Vec<ObjId>,
    /// Realms whose functions were found: those not looked at yet, and all.
    realms: Vec<u32>,
    known: Vec<bool>,
}

impl Marker {
    /// A function of this realm is alive.
    #[inline]
    pub fn realm(&mut self, r: u32) {
        let r = r as usize;
        if self.known.get(r) != Some(&true) {
            self.known.resize(self.known.len().max(r + 1), false);
            self.known[r] = true;
            self.realms.push(r as u32);
        }
    }
    #[inline]
    pub fn value(&mut self, v: &Value) {
        match v {
            Value::Obj(o) => self.objs.push(*o),
            Value::Accessor(a) => {
                self.objs.extend(a.get);
                self.objs.extend(a.set);
            }
            Value::Env(e) => self.envs.push(*e),
            _ => {}
        }
    }
    pub fn values(&mut self, v: &[Value]) {
        v.iter().for_each(|v| self.value(v));
    }
    fn capability(&mut self, c: &Capability) {
        self.value(&c.promise);
        self.value(&c.resolve);
        self.value(&c.reject);
    }
    fn coroutine(&mut self, c: &Coroutine) {
        self.values(&c.registers);
        self.objs.extend(c.promise);
        if let Some(f) = &c.frame {
            f.trace(self);
        }
    }
    pub fn reaction(&mut self, r: &Reaction) {
        match r {
            Reaction::Then { ok, err, next } => {
                self.value(ok);
                self.value(err);
                next.iter().for_each(|c| self.capability(c));
            }
            Reaction::Resume(o) => self.objs.push(*o),
        }
    }
}

impl Kind {
    fn trace(&self, m: &mut Marker) {
        match self {
            Kind::Mapped(x) => m.envs.push(x.env),
            Kind::Function(c) => {
                m.realm(c.proto.realm.get());
                m.envs.push(c.env);
                m.objs.extend(c.home);
                m.objs.extend(c.fields);
            }
            Kind::Native(f) => {
                m.realm(f.realm);
                m.values(&f.data)
            }
            Kind::Bound(b) => {
                m.objs.push(b.target);
                m.value(&b.this);
                m.values(&b.args);
            }
            Kind::Map(t) | Kind::Set(t) => {
                for (k, v) in t.pairs() {
                    m.value(k);
                    m.value(v);
                }
            }
            Kind::Registry(r) => {
                m.objs.push(r.callback);
                r.cells.iter().for_each(|c| m.value(&c.1));
            }
            Kind::ArrayIter(i) => m.value(&i.target),
            Kind::TableIter(i) => m.objs.extend(i.table),
            Kind::RegExpIter(i) => m.value(&i.regexp),
            Kind::ForIn(i) => m.objs.extend(i.object),
            Kind::Promise(p) => {
                m.value(&p.value);
                p.reactions.iter().for_each(|r| m.reaction(r));
            }
            Kind::Generator(c) => m.coroutine(c),
            Kind::AsyncGenerator(g) => {
                m.coroutine(&g.co);
                for (_, v, c) in &g.queue {
                    m.value(v);
                    m.capability(c);
                }
            }
            Kind::Proxy(p) => {
                if let Some((a, b)) = p.both {
                    m.objs.extend([a, b]);
                }
            }
            Kind::Typed(t) | Kind::View(t) => m.objs.push(t.buffer),
            Kind::Helper(h) => {
                m.values(&[h.iter.clone(), h.next.clone(), h.f.clone()]);
                m.values(&h.more);
                if let Some((a, b)) = &h.inner {
                    m.value(a);
                    m.value(b);
                }
            }
            Kind::Wrapped(x) | Kind::AsyncFromSync(x) => {
                m.value(&x.0);
                m.value(&x.1);
            }
            Kind::Stack(s) => {
                for (a, b, _) in &s.list {
                    m.value(a);
                    m.value(b);
                }
            }
            Kind::Wasm(w) => w.trace(m),
            _ => {}
        }
    }

    /// Memory besides the object itself.
    fn weight(&self) -> usize {
        match self {
            Kind::Map(t) | Kind::Set(t) => t.items.capacity() * 72,
            Kind::WeakMap(t) => t.capacity() * 32,
            Kind::Buffer(b) => b.data.capacity(),
            Kind::Function(_) | Kind::Native(_) => 64,
            Kind::Generator(c) => c.registers.capacity() * 16 + 200,
            Kind::Ordinary | Kind::Array => 0,
            Kind::Wasm(w) => w.weight(),
            _ => 64,
        }
    }
}
