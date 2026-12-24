//! WebAssembly: `module` reads a module, `compile` checks and translates its
//! functions, `run` runs them, and `api` is what programs see of it.

mod api;
mod code;
mod compile;
mod instance;
mod module;
mod num;
mod run;
mod simd;
mod strings;
mod types;

pub use api::setup;
pub use instance::Found;
pub use module::{Extern, Limits, Module, Provide, TableType, What};
pub use num::Trap;
pub use types::{Heap as HeapType, Ref, Ty, Types};

use crate::heap::Marker;
use crate::value::{ObjId, Value};
use run::Frame;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// References in registers. No number that programs use looks like one, and
/// if one did, an object would only live a little longer: the collector takes
/// whatever looks like an object for one.
pub mod refs {
    use crate::value::ObjId;

    pub const NULL: u64 = 0;
    const OBJECT: u64 = 0xfff5_c09e << 32;
    const I31: u64 = 0xfff5_c031 << 32;

    #[inline(always)]
    pub fn object(o: ObjId) -> u64 {
        OBJECT | o.0 as u64
    }
    #[inline(always)]
    pub fn as_object(v: u64) -> Option<ObjId> {
        (v & (u32::MAX as u64) << 32 == OBJECT).then_some(ObjId(v as u32))
    }
    #[inline(always)]
    pub fn i31(v: u32) -> u64 {
        I31 | (v & 0x7fff_ffff) as u64
    }
    #[inline(always)]
    pub fn as_i31(v: u64) -> Option<u32> {
        (v & (u32::MAX as u64) << 32 == I31).then_some(v as u32)
    }
}

/// What all instances share.
#[derive(Default)]
pub struct Store {
    pub types: Types,
    /// Registers of all functions that are running.
    pub stack: Vec<u64>,
    /// How much of it is used.
    pub top: usize,
    pub frames: Vec<Frame>,
    /// The error of the last trap, which programs can't catch.
    pub trap: Option<ObjId>,
    /// `WebAssembly.JSTag`
    pub js_tag: Option<ObjId>,
    /// `undefined` as a reference.
    pub undefined: Option<ObjId>,
}

impl Store {
    pub fn trace(&self, m: &mut Marker) {
        for v in &self.stack[..self.top.min(self.stack.len())] {
            trace(*v, m);
        }
        m.objs.extend(self.trap);
        m.objs.extend(self.js_tag);
        m.objs.extend(self.undefined);
    }
}

fn trace(v: u64, m: &mut Marker) {
    if let Some(o) = refs::as_object(v) {
        m.maybe.push(o);
    }
}

#[derive(Debug)]
pub enum WasmObj {
    Module(Rc<Module>),
    Instance(Rc<Instance>),
    Memory(Memory),
    Table(RefTable),
    Global(Global),
    /// The type of a function with the values as parameters.
    Tag(u32),
    Exn(Exn),
    Func(Func),
    Struct(u32, Box<[u64]>),
    Array(u32, Items),
    /// A value of JavaScript that isn't an object.
    Outside(Value),
    /// `WebAssembly.Instance`: the instance and its exports.
    Shown(ObjId, ObjId),
    /// A module and what was found for its imports, until it is their turn.
    Ready(Rc<Module>, Vec<Found>),
}

impl WasmObj {
    pub fn trace(&self, m: &mut Marker) {
        match self {
            WasmObj::Module(_) | WasmObj::Tag(_) => {}
            WasmObj::Instance(i) => i.trace(m),
            WasmObj::Memory(x) => m.objs.push(x.buffer),
            WasmObj::Table(t) => t.elems.iter().for_each(|e| trace(e.r, m)),
            WasmObj::Global(g) => trace(g.bits[0], m),
            WasmObj::Exn(e) => {
                m.objs.push(e.tag);
                e.values.iter().for_each(|v| trace(*v, m));
            }
            WasmObj::Func(f) => {
                m.objs.extend(f.js.get());
                match &f.what {
                    Target::Own(i, _) => m.objs.push(i.me),
                    Target::Js(v) => m.value(v),
                    Target::Builtin(_) => {}
                }
            }
            WasmObj::Struct(_, f) => f.iter().for_each(|v| trace(*v, m)),
            WasmObj::Array(_, Items::B8(v)) => v.iter().for_each(|v| trace(*v, m)),
            WasmObj::Array(..) => {}
            WasmObj::Outside(v) => m.value(v),
            WasmObj::Shown(a, b) => m.objs.extend([*a, *b]),
            WasmObj::Ready(_, all) => all.iter().for_each(|f| match f {
                Found::Object(o) => m.objs.push(*o),
                Found::Js(v) => m.value(v),
            }),
        }
    }

    pub fn weight(&self) -> usize {
        std::mem::size_of::<WasmObj>()
            + match self {
                WasmObj::Table(t) => t.elems.capacity() * std::mem::size_of::<Element>(),
                WasmObj::Struct(_, f) => f.len() * 8,
                WasmObj::Array(_, a) => a.len() * a.size(),
                WasmObj::Module(m) => m.bytes.len() + m.code.len() * 8,
                WasmObj::Outside(Value::Str(s)) => s.len(),
                _ => 0,
            }
    }
}

#[derive(Debug)]
pub struct Instance {
    /// The object it is in.
    pub me: ObjId,
    pub module: Rc<Module>,
    /// Functions as objects: imported ones, and own ones once needed.
    pub funcs: RefCell<Vec<Option<ObjId>>>,
    pub tables: RefCell<Vec<ObjId>>,
    pub memories: RefCell<Vec<ObjId>>,
    pub tags: RefCell<Vec<ObjId>>,
    /// Those of its globals nobody else sees change, and the others.
    pub globals: RefCell<Vec<u64>>,
    pub shared: RefCell<Vec<ObjId>>,
    /// Elements for `table.init`; empty once dropped.
    pub elems: RefCell<Vec<Rc<[u64]>>>,
    pub dropped: RefCell<Vec<bool>>,
    /// The objects of globals that nobody sees change, once there are any.
    pub shown: RefCell<Vec<(u32, ObjId)>>,
}

impl Instance {
    fn trace(&self, m: &mut Marker) {
        m.objs.extend(self.funcs.borrow().iter().flatten());
        for all in [&self.tables, &self.memories, &self.tags, &self.shared] {
            m.objs.extend(all.borrow().iter());
        }
        m.objs.extend(self.shown.borrow().iter().map(|s| s.1));
        self.globals.borrow().iter().for_each(|v| trace(*v, m));
        for e in self.elems.borrow().iter() {
            e.iter().for_each(|v| trace(*v, m));
        }
    }
}

/// Its bytes are those of the `ArrayBuffer` that programs see.
#[derive(Debug)]
pub struct Memory {
    pub buffer: ObjId,
    pub max: Option<u64>,
    pub wide: bool,
    pub shared: bool,
}

/// An element of a table. For a function, what is needed to call it is right
/// here.
#[derive(Clone, Copy, Debug)]
pub struct Element {
    pub r: u64,
    pub sig: u32,
    /// The instance it belongs to, and its place in `Module::bodies`.
    pub inst: u32,
    pub body: u32,
}

impl Element {
    pub const NULL: Element = Element {
        r: refs::NULL,
        sig: u32::MAX,
        inst: u32::MAX,
        body: 0,
    };
}

#[derive(Debug)]
pub struct RefTable {
    pub ty: Ref,
    pub elems: Vec<Element>,
    pub max: Option<u64>,
    pub wide: bool,
}

#[derive(Debug)]
pub struct Global {
    pub ty: Ty,
    pub mutable: bool,
    pub bits: [u64; 2],
}

#[derive(Debug)]
pub struct Exn {
    pub tag: ObjId,
    pub values: Vec<u64>,
}

#[derive(Debug)]
pub struct Func {
    pub sig: u32,
    pub what: Target,
    /// The function JavaScript sees.
    pub js: Cell<Option<ObjId>>,
}

#[derive(Clone, Debug)]
pub enum Target {
    /// By its number in the module.
    Own(Rc<Instance>, u32),
    Js(Value),
    /// One that the engine provides.
    Builtin(u8),
}

/// The elements of an array, by their size.
#[derive(Debug)]
pub enum Items {
    B1(Vec<u8>),
    B2(Vec<u16>),
    B4(Vec<u32>),
    B8(Vec<u64>),
    B16(Vec<u128>),
}

macro_rules! each {
    ($i:expr, $v:ident => $e:expr) => {
        match $i {
            Items::B1($v) => $e,
            Items::B2($v) => $e,
            Items::B4($v) => $e,
            Items::B8($v) => $e,
            Items::B16($v) => $e,
        }
    };
}

impl Items {
    pub fn new(size: usize, len: usize, with: u128) -> Items {
        match size {
            1 => Items::B1(vec![with as u8; len]),
            2 => Items::B2(vec![with as u16; len]),
            4 => Items::B4(vec![with as u32; len]),
            8 => Items::B8(vec![with as u64; len]),
            _ => Items::B16(vec![with; len]),
        }
    }
    pub fn len(&self) -> usize {
        each!(self, v => v.len())
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn size(&self) -> usize {
        match self {
            Items::B1(_) => 1,
            Items::B2(_) => 2,
            Items::B4(_) => 4,
            Items::B8(_) => 8,
            Items::B16(_) => 16,
        }
    }
    #[inline]
    pub fn get(&self, i: usize) -> Option<u128> {
        #[allow(clippy::unnecessary_cast)]
        {
            each!(self, v => v.get(i).map(|v| *v as u128))
        }
    }
    #[inline]
    pub fn set(&mut self, i: usize, x: u128) -> Option<()> {
        each!(self, v => v.get_mut(i).map(|v| *v = x as _))
    }
    pub fn fill(&mut self, at: usize, n: usize, x: u128) -> Option<()> {
        each!(self, v => {
            v.get_mut(at..at.checked_add(n)?)?.fill(x as _);
        });
        Some(())
    }
    /// Copy from another array of the same kind.
    pub fn copy(&mut self, at: usize, from: &Items, i: usize, n: usize) -> Option<()> {
        macro_rules! pairs {
            ($($k:ident)*) => {
                match (self, from) {
                    $((Items::$k(a), Items::$k(b)) => {
                        let part = b.get(i..i.checked_add(n)?)?;
                        a.get_mut(at..at.checked_add(n)?)?.copy_from_slice(part);
                    })*
                    _ => return None,
                }
            };
        }
        pairs!(B1 B2 B4 B8 B16);
        Some(())
    }
    pub fn copy_within(&mut self, at: usize, i: usize, n: usize) -> Option<()> {
        each!(self, v => {
            let len = v.len();
            if i.checked_add(n)? > len || at.checked_add(n)? > len {
                return None;
            }
            v.copy_within(i..i + n, at);
        });
        Some(())
    }
    /// Set elements from bytes, which are exactly enough.
    pub fn load(&mut self, at: usize, bytes: &[u8]) {
        macro_rules! chunks {
            ($v:expr, $t:ty, $n:literal) => {
                for (d, s) in $v[at..].iter_mut().zip(bytes.chunks_exact($n)) {
                    *d = <$t>::from_le_bytes(s.try_into().expect("whole chunks"));
                }
            };
        }
        match self {
            Items::B1(v) => v[at..at + bytes.len()].copy_from_slice(bytes),
            Items::B2(v) => chunks!(v, u16, 2),
            Items::B4(v) => chunks!(v, u32, 4),
            Items::B8(v) => chunks!(v, u64, 8),
            Items::B16(v) => chunks!(v, u128, 16),
        }
    }
}
