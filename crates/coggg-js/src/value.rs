//! Values: what a variable or property can hold.

use crate::bigint::BigInt;
use crate::string::{Atom, JsStr};
use std::fmt;
use std::rc::Rc;

/// The number of an object in the heap.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct ObjId(pub u32);

/// The number of a symbol.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct SymId(pub u32);

/// The number of a function's variables in memory.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct EnvId(pub u32);

pub const NO_ENV: EnvId = EnvId(u32::MAX);

/// Those that are more than a few bits come last: that makes them easy to
/// tell from the others. With a wide tag, whatever a value holds is at the
/// same place, which makes copies quick.
#[derive(Default)]
#[repr(u64)]
pub enum Value {
    #[default]
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    Obj(ObjId),
    Sym(SymId),
    /// Not a value of the language: a variable without one yet, or a gap in
    /// an array.
    Empty,
    /// In a register only: memory for variables.
    Env(EnvId),
    Str(JsStr),
    Big(Rc<BigInt>),
    /// In a property's slot only: its getter and setter.
    Accessor(Rc<Accessor>),
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Accessor {
    pub get: Option<ObjId>,
    pub set: Option<ObjId>,
}

impl Clone for Value {
    /// Numbers and objects first, as most values are.
    #[inline(always)]
    fn clone(&self) -> Value {
        match self {
            Value::Num(n) => Value::Num(*n),
            Value::Obj(o) => Value::Obj(*o),
            v => v.clone_other(),
        }
    }
}

impl Value {
    #[inline]
    fn clone_other(&self) -> Value {
        match self {
            Value::Undefined => Value::Undefined,
            Value::Null => Value::Null,
            Value::Bool(b) => Value::Bool(*b),
            Value::Num(n) => Value::Num(*n),
            Value::Str(s) => Value::Str(s.clone()),
            Value::Sym(s) => Value::Sym(*s),
            Value::Big(b) => Value::Big(b.clone()),
            Value::Obj(o) => Value::Obj(*o),
            Value::Empty => Value::Empty,
            Value::Accessor(a) => Value::Accessor(a.clone()),
            Value::Env(e) => Value::Env(*e),
        }
    }

    pub const NAN: Value = Value::Num(f64::NAN);

    pub fn str(s: &str) -> Value {
        Value::Str(JsStr::from(s))
    }
    pub fn is_undefined(&self) -> bool {
        matches!(self, Value::Undefined)
    }
    pub fn is_nullish(&self) -> bool {
        matches!(self, Value::Undefined | Value::Null)
    }
    pub fn is_empty(&self) -> bool {
        matches!(self, Value::Empty)
    }
    pub fn obj(&self) -> Option<ObjId> {
        match self {
            Value::Obj(o) => Some(*o),
            _ => None,
        }
    }
    pub fn num(&self) -> Option<f64> {
        match self {
            Value::Num(n) => Some(*n),
            _ => None,
        }
    }
    pub fn opt(o: Option<ObjId>) -> Value {
        o.map_or(Value::Null, Value::Obj)
    }

    /// `===`
    pub fn same(&self, o: &Value) -> bool {
        match (self, o) {
            (Value::Num(a), Value::Num(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Obj(a), Value::Obj(b)) => a == b,
            (Value::Sym(a), Value::Sym(b)) => a == b,
            (Value::Big(a), Value::Big(b)) => a == b,
            _ => false,
        }
    }

    /// `==` where that is the same as `===`; nothing if they have to be
    /// converted first.
    #[inline]
    pub fn same_kind(&self, o: &Value) -> Option<bool> {
        match (self, o) {
            (Value::Num(a), Value::Num(b)) => Some(a == b),
            (Value::Str(a), Value::Str(b)) => Some(a == b),
            (Value::Obj(a), Value::Obj(b)) => Some(a == b),
            (Value::Undefined | Value::Null, Value::Undefined | Value::Null) => Some(true),
            (Value::Undefined | Value::Null, Value::Obj(_) | Value::Str(_) | Value::Num(_))
            | (Value::Obj(_) | Value::Str(_) | Value::Num(_), Value::Undefined | Value::Null) => {
                Some(false)
            }
            (Value::Bool(a), Value::Bool(b)) => Some(a == b),
            _ => None,
        }
    }

    /// `Object.is`
    pub fn same_value(&self, o: &Value) -> bool {
        match (self, o) {
            (Value::Num(a), Value::Num(b)) => {
                a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
            }
            _ => self.same(o),
        }
    }

    /// As `Object.is`, but 0 and -0 are the same.
    pub fn same_value_zero(&self, o: &Value) -> bool {
        match (self, o) {
            (Value::Num(a), Value::Num(b)) => a == b || (a.is_nan() && b.is_nan()),
            _ => self.same(o),
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Value::Bool(b) => *b,
            Value::Num(n) => *n != 0.0 && !n.is_nan(),
            Value::Str(s) => !s.is_empty(),
            Value::Obj(_) | Value::Sym(_) => true,
            Value::Big(b) => !b.is_zero(),
            _ => false,
        }
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Value::Undefined => f.write_str("undefined"),
            Value::Null => f.write_str("null"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Num(n) => f.write_str(&crate::conv::number_to_string(*n)),
            Value::Str(s) => write!(f, "{s:?}"),
            Value::Sym(s) => write!(f, "Symbol#{}", s.0),
            Value::Big(b) => write!(f, "{}n", b.to_radix(10)),
            Value::Obj(o) => write!(f, "object#{}", o.0),
            Value::Empty => f.write_str("(empty)"),
            Value::Accessor(_) => f.write_str("(accessor)"),
            Value::Env(e) => write!(f, "(variables#{})", e.0),
        }
    }
}

impl From<f64> for Value {
    fn from(v: f64) -> Value {
        Value::Num(v)
    }
}
impl From<bool> for Value {
    fn from(v: bool) -> Value {
        Value::Bool(v)
    }
}
impl From<usize> for Value {
    fn from(v: usize) -> Value {
        Value::Num(v as f64)
    }
}
impl From<u32> for Value {
    fn from(v: u32) -> Value {
        Value::Num(v as f64)
    }
}
impl From<i32> for Value {
    fn from(v: i32) -> Value {
        Value::Num(v as f64)
    }
}
impl From<&str> for Value {
    fn from(v: &str) -> Value {
        Value::Str(v.into())
    }
}
impl From<String> for Value {
    fn from(v: String) -> Value {
        Value::Str(v.into())
    }
}
impl From<JsStr> for Value {
    fn from(v: JsStr) -> Value {
        Value::Str(v)
    }
}
impl From<ObjId> for Value {
    fn from(v: ObjId) -> Value {
        Value::Obj(v)
    }
}

/// The name of a property. Whole numbers below 2^32 - 1 are always `Idx`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Key {
    Str(Atom),
    Sym(SymId),
    Idx(u32),
}

impl From<Atom> for Key {
    fn from(a: Atom) -> Key {
        Key::Str(a)
    }
}
impl From<SymId> for Key {
    fn from(a: SymId) -> Key {
        Key::Sym(a)
    }
}
impl From<u32> for Key {
    fn from(a: u32) -> Key {
        Key::Idx(a)
    }
}

/// Symbols the language itself knows, by number.
pub mod sym {
    use super::SymId;
    pub const ITERATOR: SymId = SymId(0);
    pub const ASYNC_ITERATOR: SymId = SymId(1);
    pub const HAS_INSTANCE: SymId = SymId(2);
    pub const TO_PRIMITIVE: SymId = SymId(3);
    pub const TO_STRING_TAG: SymId = SymId(4);
    pub const SPECIES: SymId = SymId(5);
    pub const IS_CONCAT_SPREADABLE: SymId = SymId(6);
    pub const UNSCOPABLES: SymId = SymId(7);
    pub const MATCH: SymId = SymId(8);
    pub const MATCH_ALL: SymId = SymId(9);
    pub const REPLACE: SymId = SymId(10);
    pub const SEARCH: SymId = SymId(11);
    pub const SPLIT: SymId = SymId(12);
    pub const DISPOSE: SymId = SymId(13);
    pub const ASYNC_DISPOSE: SymId = SymId(14);
    /// Their names, in order.
    pub const NAMES: [&str; 15] = [
        "iterator",
        "asyncIterator",
        "hasInstance",
        "toPrimitive",
        "toStringTag",
        "species",
        "isConcatSpreadable",
        "unscopables",
        "match",
        "matchAll",
        "replace",
        "search",
        "split",
        "dispose",
        "asyncDispose",
    ];
}
