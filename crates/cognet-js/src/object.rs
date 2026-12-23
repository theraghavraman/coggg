//! What can be done with any object: looking up, changing and listing its
//! properties, with everything special about proxies, arrays, strings and
//! typed arrays.

use crate::heap::*;
use crate::names as n;
use crate::string::{Atom, JsStr, QuickSet};
use crate::value::*;
use crate::vm::{Res, Vm};
use std::rc::Rc;

/// A property as found: its value (or getter and setter) and attributes.
#[derive(Clone, Debug)]
pub struct Prop {
    pub value: Value,
    pub attrs: u8,
}

impl Prop {
    fn new(value: Value, attrs: u8) -> Prop {
        Prop { value, attrs }
    }
    pub fn is_accessor(&self) -> bool {
        self.attrs & ACC != 0
    }
}

/// What `Object.defineProperty` is given: only some of it need be there.
#[derive(Clone, Debug, Default)]
pub struct Desc {
    pub value: Option<Value>,
    pub get: Option<Option<ObjId>>,
    pub set: Option<Option<ObjId>>,
    pub writable: Option<bool>,
    pub enumerable: Option<bool>,
    pub configurable: Option<bool>,
}

impl Desc {
    pub fn data(value: Value, attrs: u8) -> Desc {
        Desc {
            value: Some(value),
            writable: Some(attrs & W != 0),
            enumerable: Some(attrs & E != 0),
            configurable: Some(attrs & C != 0),
            ..Default::default()
        }
    }
    pub fn is_accessor(&self) -> bool {
        self.get.is_some() || self.set.is_some()
    }
    fn is_data(&self) -> bool {
        self.value.is_some() || self.writable.is_some()
    }
}

/// How an index into a typed array comes out.
enum TypedKey {
    Not,
    At(usize),
    Outside,
}

impl Vm {
    pub fn atom(&mut self, s: &str) -> Atom {
        self.heap.atoms.intern_str(s)
    }

    pub fn key_of(&mut self, s: &JsStr) -> Key {
        match s.as_index() {
            Some(i) => Key::Idx(i),
            None => Key::Str(self.heap.atoms.intern(s)),
        }
    }

    pub fn key_str(&mut self, s: &str) -> Key {
        self.key_of(&JsStr::from(s))
    }

    pub fn key_num(&mut self, v: f64) -> Key {
        if v >= 0.0 && v < u32::MAX as f64 && v.fract() == 0.0 {
            return Key::Idx(v as u32);
        }
        let s = JsStr::from(crate::conv::number_to_string(v));
        Key::Str(self.heap.atoms.intern(&s))
    }

    /// The key as a value: a string or symbol.
    pub fn key_value(&self, k: Key) -> Value {
        match k {
            Key::Str(a) => Value::Str(self.heap.atoms.str(a).clone()),
            Key::Sym(s) => Value::Sym(s),
            Key::Idx(i) => Value::Str(JsStr::from(i.to_string())),
        }
    }

    /// The key as people write it, for messages.
    pub fn key_text(&self, k: Key) -> String {
        match k {
            Key::Str(a) => self.heap.atoms.str(a).to_rust(),
            Key::Idx(i) => i.to_string(),
            Key::Sym(s) => match &self.heap.symbols[s.0 as usize] {
                (Some(d), true) => d.to_rust(),
                (d, _) => format!(
                    "Symbol({})",
                    d.as_ref().map(|d| d.to_rust()).unwrap_or_default()
                ),
            },
        }
    }

    fn typed_key(&self, o: ObjId, k: Key) -> TypedKey {
        let Kind::Typed(t) = &self.heap.obj(o).kind else {
            return TypedKey::Not;
        };
        let i = match k {
            Key::Idx(i) => i as usize,
            Key::Sym(_) => return TypedKey::Not,
            Key::Str(a) => {
                let s = self.heap.atoms.str(a);
                let first = s.get(0).unwrap_or(0) as u8;
                if !(first.is_ascii_digit() || matches!(first, b'-' | b'I' | b'N')) {
                    return TypedKey::Not;
                }
                if a == n::N_INFINITY || a == n::N_NAN || a == n::NEG_INFINITY {
                    return TypedKey::Outside;
                }
                let v = crate::conv::string_to_number(s);
                let back = crate::conv::number_to_string(v);
                if s.eq_str(&back) || s.eq_str("-0") {
                    return TypedKey::Outside;
                }
                return TypedKey::Not;
            }
        };
        match self.typed_len(t) {
            Some(len) if i < len => TypedKey::At(i),
            _ => TypedKey::Outside,
        }
    }

    /// How many elements there are now; `None` if the buffer is gone or too
    /// short.
    pub fn typed_len(&self, t: &Typed) -> Option<usize> {
        let Kind::Buffer(b) = &self.heap.obj(t.buffer).kind else {
            return None;
        };
        if b.detached {
            return None;
        }
        let size = b.data.len();
        match t.length {
            Some(n) => (t.offset + n * t.elem.size() <= size).then_some(n),
            None => (t.offset <= size).then(|| (size - t.offset) / t.elem.size()),
        }
    }

    pub fn typed_read(&self, t: &Typed, i: usize) -> Value {
        let Kind::Buffer(b) = &self.heap.obj(t.buffer).kind else {
            return Value::Undefined;
        };
        let at = t.offset + i * t.elem.size();
        match b.data.get(at..at + t.elem.size()) {
            Some(b) => read_elem(b, t.elem),
            None => Value::Undefined,
        }
    }

    /// An element that is a number, read where most programs do it.
    #[inline]
    pub fn typed_fast(&self, t: &Typed, i: usize) -> Option<f64> {
        let Kind::Buffer(b) = &self.heap.obj(t.buffer).kind else {
            return None;
        };
        if b.max.is_some() || t.length.is_some_and(|l| i >= l) {
            return None;
        }
        macro_rules! at {
            ($t:ty) => {{
                const N: usize = std::mem::size_of::<$t>();
                let b = b.data.get(t.offset + i * N..)?.first_chunk::<N>()?;
                <$t>::from_le_bytes(*b) as f64
            }};
        }
        Some(match t.elem {
            Elem::U8 | Elem::U8C => at!(u8),
            Elem::I8 => at!(i8),
            Elem::I16 => at!(i16),
            Elem::U16 => at!(u16),
            Elem::I32 => at!(i32),
            Elem::U32 => at!(u32),
            Elem::F32 => at!(f32),
            Elem::F64 => at!(f64),
            _ => return None,
        })
    }

    /// The same for writing; false if it takes the long way.
    #[inline]
    pub fn typed_store(&mut self, t: &Typed, i: usize, v: f64) -> bool {
        let Kind::Buffer(b) = &mut self.heap.obj_mut(t.buffer).kind else {
            return false;
        };
        if b.max.is_some() || t.length.is_some_and(|l| i >= l) {
            return false;
        }
        macro_rules! at {
            ($v:expr) => {{
                let v = $v.to_le_bytes();
                match b.data.get_mut(t.offset + i * v.len()..) {
                    Some(b) => match b.first_chunk_mut() {
                        Some(b) => *b = v,
                        None => return false,
                    },
                    None => return false,
                }
            }};
        }
        let int = || crate::conv::to_int32(v);
        match t.elem {
            Elem::U8 | Elem::I8 => at!((int() as u8)),
            Elem::I16 | Elem::U16 => at!((int() as u16)),
            Elem::I32 | Elem::U32 => at!(int()),
            Elem::F32 => at!((v as f32)),
            Elem::F64 => at!(v),
            _ => return false,
        }
        true
    }

    pub fn typed_write(&mut self, t: &Typed, i: usize, v: &Value) {
        let size = t.elem.size();
        let at = t.offset + i * size;
        let bytes = elem_bytes(v, t.elem);
        if let Kind::Buffer(b) = &mut self.heap.obj_mut(t.buffer).kind {
            if let Some(to) = b.data.get_mut(at..at + size) {
                to.copy_from_slice(&bytes[..size]);
            }
        }
    }

    // ---- own properties ----

    /// A property of an object that has nothing special about it.
    fn plain_own(&mut self, o: ObjId, k: Key) -> Option<Prop> {
        match k {
            Key::Idx(i) => self.heap.elem(o, i).map(|(v, a)| Prop::new(v, a)),
            _ => {
                if k == Key::Str(n::LENGTH) && self.heap.has_flag(o, flag::ARRAY) {
                    let w = !self.heap.has_flag(o, flag::LENGTH_FIXED);
                    let len = self.heap.array_len(o);
                    return Some(Prop::new(Value::Num(len as f64), w as u8 * W));
                }
                let (slot, a) = self.heap.find(o, k)?;
                Some(Prop::new(self.heap.obj(o).slots[slot as usize].clone(), a))
            }
        }
    }

    pub fn get_own(&mut self, o: ObjId, k: Key) -> Res<Option<Prop>> {
        if !self.heap.has_flag(o, flag::EXOTIC) {
            return Ok(self.plain_own(o, k));
        }
        match &self.heap.obj(o).kind {
            Kind::Proxy(_) if !self.heap.is_private(k) => return self.proxy_get_own(o, k),
            Kind::Str(s) => {
                let s = s.clone();
                match k {
                    Key::Str(n::LENGTH) => {
                        return Ok(Some(Prop::new(s.len().into(), 0)));
                    }
                    Key::Idx(i) if (i as usize) < s.len() => {
                        let c = self.char_at(&s, i as usize);
                        return Ok(Some(Prop::new(c, E)));
                    }
                    _ => {}
                }
            }
            Kind::Typed(t) => {
                let t = **t;
                match self.typed_key(o, k) {
                    TypedKey::At(i) => {
                        let v = self.typed_read(&t, i);
                        return Ok(Some(Prop::new(v, WEC)));
                    }
                    TypedKey::Outside => return Ok(None),
                    TypedKey::Not => {}
                }
            }
            Kind::Mapped(m) => {
                if let Key::Idx(i) = k {
                    if let Some(Some(slot)) = m.slots.get(i as usize) {
                        let (env, slot) = (m.env, *slot);
                        let mut p = self.plain_own(o, k);
                        if let Some(p) = &mut p {
                            p.value = self.heap.envs[env.0 as usize].vals[slot as usize].clone();
                        }
                        return Ok(p);
                    }
                }
            }
            Kind::Namespace(m) => return self.namespace_get_own(*m, o, k),
            _ => {}
        }
        Ok(self.plain_own(o, k))
    }

    pub fn has_own(&mut self, o: ObjId, k: Key) -> Res<bool> {
        Ok(self.get_own(o, k)?.is_some())
    }

    // ---- looking up ----

    /// `o[k]`
    pub fn get(&mut self, o: ObjId, k: impl Into<Key>) -> Res<Value> {
        self.get_from(o, k.into(), &Value::Obj(o))
    }

    pub fn get_str(&mut self, o: ObjId, k: &str) -> Res<Value> {
        let k = self.key_str(k);
        self.get(o, k)
    }

    pub fn get_from(&mut self, o: ObjId, k: Key, receiver: &Value) -> Res<Value> {
        let mut at = o;
        loop {
            if self.heap.has_flag(at, flag::EXOTIC) {
                match &self.heap.obj(at).kind {
                    Kind::Proxy(_) => return self.proxy_get(at, k, receiver),
                    Kind::Typed(_) => {
                        if let TypedKey::Outside = self.typed_key(at, k) {
                            return Ok(Value::Undefined);
                        }
                    }
                    _ => {}
                }
                if let Some(p) = self.get_own(at, k)? {
                    return self.read_prop(p, receiver);
                }
            } else if let Some(p) = self.plain_own(at, k) {
                return self.read_prop(p, receiver);
            }
            match self.heap.proto_of(at) {
                Some(p) => at = p,
                None => return Ok(Value::Undefined),
            }
        }
    }

    pub fn read_prop(&mut self, p: Prop, receiver: &Value) -> Res<Value> {
        match p.value {
            Value::Accessor(a) => match a.get {
                Some(f) => self.call(&Value::Obj(f), receiver, &[]),
                None => Ok(Value::Undefined),
            },
            v => Ok(v),
        }
    }

    /// `v[k]` for any value.
    pub fn get_v(&mut self, v: &Value, k: impl Into<Key>) -> Res<Value> {
        let k = k.into();
        match v {
            Value::Obj(o) => self.get_from(*o, k, v),
            Value::Str(s) => {
                match k {
                    Key::Str(n::LENGTH) => return Ok(s.len().into()),
                    Key::Idx(i) if (i as usize) < s.len() => {
                        let s = s.clone();
                        return Ok(self.char_at(&s, i as usize));
                    }
                    _ => {}
                }
                let p = self.heap.proto(P::String);
                self.get_from(p, k, v)
            }
            _ => match self.proto_for(v) {
                Some(p) => self.get_from(p, k, v),
                None => {
                    let what = if v.is_undefined() {
                        "undefined"
                    } else {
                        "null"
                    };
                    let name = self.key_text(k);
                    self.type_error(&format!(
                        "Cannot read properties of {what} (reading '{name}')"
                    ))
                }
            },
        }
    }

    /// The prototype simple values find their methods on.
    pub fn proto_for(&self, v: &Value) -> Option<ObjId> {
        let p = match v {
            Value::Obj(o) => return Some(*o),
            Value::Str(_) => P::String,
            Value::Num(_) => P::Number,
            Value::Bool(_) => P::Boolean,
            Value::Sym(_) => P::Symbol,
            Value::Big(_) => P::BigInt,
            _ => return None,
        };
        Some(self.heap.proto(p))
    }

    /// A method, or nothing if it is undefined or null.
    pub fn method(&mut self, v: &Value, k: impl Into<Key>) -> Res<Option<Value>> {
        let k = k.into();
        let f = self.get_v(v, k)?;
        if f.is_nullish() {
            return Ok(None);
        }
        if !self.callable(&f) {
            let (f, name) = (self.show(&f), self.key_text(k));
            return self.type_error(&format!(
                "{f} returned for property '{name}' is not a function"
            ));
        }
        Ok(Some(f))
    }

    pub fn has(&mut self, o: ObjId, k: impl Into<Key>) -> Res<bool> {
        let k = k.into();
        let mut at = o;
        loop {
            if let Kind::Proxy(_) = self.heap.obj(at).kind {
                return self.proxy_has(at, k);
            }
            if let Kind::Namespace(m) = self.heap.obj(at).kind {
                if self.namespace_has(m, k) {
                    return Ok(true);
                }
            }
            if self.has_own(at, k)? {
                return Ok(true);
            }
            if let TypedKey::Outside = self.typed_key(at, k) {
                return Ok(false);
            }
            match self.heap.proto_of(at) {
                Some(p) => at = p,
                None => return Ok(false),
            }
        }
    }

    // ---- changing ----

    /// `o[k] = v`, with an error if that isn't possible.
    pub fn put(&mut self, o: ObjId, k: impl Into<Key>, v: Value) -> Res<()> {
        let k = k.into();
        if !self.set_on(o, k, v, &Value::Obj(o))? {
            return self.cant_assign(o, k);
        }
        Ok(())
    }

    pub fn cant_assign<T>(&mut self, o: ObjId, k: Key) -> Res<T> {
        let name = self.key_text(k);
        let object = self.show(&Value::Obj(o));
        let there = self.get_own(o, k)?;
        let full = !self.is_extensible(o)?;
        let m = match there {
            Some(p) if p.is_accessor() => {
                format!("Cannot set property {name} of {object} which has only a getter")
            }
            None if full => format!("Cannot add property {name}, object is not extensible"),
            _ => format!("Cannot assign to read only property '{name}' of object '{object}'"),
        };
        self.type_error(&m)
    }

    /// `[[Set]]`. False if it can't be done.
    pub fn set_on(&mut self, o: ObjId, k: Key, v: Value, receiver: &Value) -> Res<bool> {
        let own = matches!(receiver, Value::Obj(r) if *r == o);
        let mut at = o;
        loop {
            if self.heap.has_flag(at, flag::EXOTIC) {
                match &self.heap.obj(at).kind {
                    Kind::Proxy(_) if !self.heap.is_private(k) => {
                        return self.proxy_set(at, k, v, receiver)
                    }
                    Kind::Typed(t) => {
                        let t = **t;
                        let key = self.typed_key(at, k);
                        if !matches!(key, TypedKey::Not) {
                            let same = matches!(receiver, Value::Obj(r) if *r == at);
                            if same {
                                self.typed_set(&t, k, v)?;
                                return Ok(true);
                            }
                            if let TypedKey::Outside = key {
                                return Ok(true);
                            }
                        }
                    }
                    Kind::Namespace(_) => return Ok(false),
                    Kind::Wasm(_) => return self.type_error("WebAssembly objects are opaque"),
                    _ => {}
                }
            }
            let p = self.get_own(at, k)?;
            if let Some(p) = p {
                if let Value::Accessor(a) = &p.value {
                    let Some(f) = a.set else { return Ok(false) };
                    self.call(&Value::Obj(f), receiver, &[v])?;
                    return Ok(true);
                }
                if p.attrs & W == 0 {
                    return Ok(false);
                }
                if at == o && own {
                    return self.overwrite(o, k, v);
                }
                break;
            }
            match self.heap.proto_of(at) {
                Some(p) => at = p,
                None => break,
            }
        }
        let Value::Obj(r) = receiver else {
            return Ok(false);
        };
        if !own {
            if let Some(p) = self.get_own(*r, k)? {
                if p.is_accessor() || p.attrs & W == 0 {
                    return Ok(false);
                }
                let d = Desc {
                    value: Some(v),
                    ..Default::default()
                };
                return self.define(*r, k, d);
            }
        }
        if self.heap.has_flag(*r, flag::EXOTIC) {
            return self.define(*r, k, Desc::data(v, WEC));
        }
        if self.heap.has_flag(*r, flag::FIXED) {
            return Ok(false);
        }
        if let (Key::Idx(i), true) = (k, self.heap.has_flag(*r, flag::ARRAY)) {
            let fixed = self.heap.has_flag(*r, flag::LENGTH_FIXED);
            if fixed && i >= self.heap.array_len(*r) {
                return Ok(false);
            }
        }
        self.add_plain(*r, k, v, WEC);
        Ok(true)
    }

    /// Put a value into a writable property that is there.
    fn overwrite(&mut self, o: ObjId, k: Key, v: Value) -> Res<bool> {
        match k {
            Key::Idx(i) => {
                let mapped = match &self.heap.obj(o).kind {
                    Kind::Mapped(m) => m
                        .slots
                        .get(i as usize)
                        .copied()
                        .flatten()
                        .map(|slot| (m.env, slot)),
                    _ => None,
                };
                if let Some((env, slot)) = mapped {
                    self.heap.envs[env.0 as usize].vals[slot as usize] = v.clone();
                }
                let x = self.heap.obj_mut(o);
                if x.flags & flag::SPARSE != 0 {
                    if let Some(e) = x.ext.as_mut().and_then(|e| e.sparse.get_mut(&i)) {
                        e.0 = v;
                    }
                } else if let Some(e) = x.elems.get_mut(i as usize) {
                    *e = v;
                }
            }
            Key::Str(n::LENGTH) if self.heap.has_flag(o, flag::ARRAY) => {
                return self.set_length(o, v);
            }
            _ => {
                if let Some((slot, _)) = self.heap.find(o, k) {
                    self.heap.obj_mut(o).slots[slot as usize] = v;
                }
            }
        }
        Ok(true)
    }

    fn add_plain(&mut self, o: ObjId, k: Key, v: Value, attrs: u8) {
        match k {
            Key::Idx(i) => self.heap.put_elem(o, i, v, attrs),
            _ => self.heap.add(o, k, v, attrs),
        }
    }

    /// `array.length = v`
    fn set_length(&mut self, o: ObjId, v: Value) -> Res<bool> {
        let len = self.to_uint32(&v)?;
        let n = self.to_number(&v)?;
        if len as f64 != n {
            return self.range_error("Invalid array length");
        }
        if self.heap.has_flag(o, flag::LENGTH_FIXED) {
            return Ok(len == self.heap.array_len(o));
        }
        Ok(self.heap.set_array_len(o, len) == len)
    }

    pub fn typed_set(&mut self, t: &Typed, k: Key, v: Value) -> Res<()> {
        let v = if t.elem.is_big() {
            Value::Big(self.to_bigint(&v)?)
        } else {
            Value::Num(self.to_number(&v)?)
        };
        // Converting may have changed the buffer.
        if let (Key::Idx(i), Some(len)) = (k, self.typed_len(t)) {
            if (i as usize) < len {
                self.typed_write(t, i as usize, &v);
            }
        }
        Ok(())
    }

    /// Give a new object a property. For the engine's own use: nothing is
    /// checked.
    pub fn def(&mut self, o: ObjId, k: impl Into<Key>, v: impl Into<Value>, attrs: u8) {
        let k = k.into();
        if let Key::Idx(i) = k {
            return self.heap.put_elem(o, i, v.into(), attrs);
        }
        match self.heap.find(o, k) {
            Some((slot, _)) => {
                self.heap.obj_mut(o).slots[slot as usize] = v.into();
                self.heap.set_attrs(o, k, attrs);
            }
            None => self.heap.add(o, k, v.into(), attrs),
        }
    }

    /// `CreateDataProperty`, with an error if that isn't possible.
    pub fn create(&mut self, o: ObjId, k: impl Into<Key>, v: Value) -> Res<()> {
        let k = k.into();
        let x = self.heap.obj(o);
        let odd = flag::EXOTIC | flag::FIXED | flag::LENGTH_FIXED | flag::SPARSE;
        if x.flags & odd == 0 {
            if let Key::Idx(i) = k {
                self.heap.put_elem(o, i, v, WEC);
                return Ok(());
            }
        }
        self.define_or_throw(o, k, Desc::data(v, WEC))
    }

    pub fn define_or_throw(&mut self, o: ObjId, k: Key, d: Desc) -> Res<()> {
        if !self.define(o, k, d)? {
            let name = self.key_text(k);
            if !self.is_extensible(o)? && !self.has_own(o, k)? {
                return self.type_error(&format!(
                    "Cannot define property {name}, object is not extensible"
                ));
            }
            return self.type_error(&format!("Cannot redefine property: {name}"));
        }
        Ok(())
    }

    /// `[[DefineOwnProperty]]`
    pub fn define(&mut self, o: ObjId, k: Key, d: Desc) -> Res<bool> {
        match &self.heap.obj(o).kind {
            Kind::Proxy(_) if !self.heap.is_private(k) => return self.proxy_define(o, k, d),
            Kind::Typed(t) => {
                let t = **t;
                match self.typed_key(o, k) {
                    TypedKey::Not => {}
                    TypedKey::Outside => return Ok(false),
                    TypedKey::At(_) => {
                        if d.configurable == Some(false)
                            || d.enumerable == Some(false)
                            || d.is_accessor()
                            || d.writable == Some(false)
                        {
                            return Ok(false);
                        }
                        if let Some(v) = d.value {
                            self.typed_set(&t, k, v)?;
                        }
                        return Ok(true);
                    }
                }
            }
            Kind::Namespace(_) => {
                let Some(p) = self.get_own(o, k)? else {
                    return Ok(false);
                };
                return Ok(!(d.configurable == Some(true)
                    && !matches!(k, Key::Sym(_)) & (p.attrs & C == 0)
                    || d.configurable == Some(true) && p.attrs & C == 0
                    || d.enumerable.is_some_and(|e| e != (p.attrs & E != 0))
                    || d.is_accessor()
                    || d.writable.is_some_and(|w| w != (p.attrs & W != 0))
                    || d.value.is_some_and(|v| !v.same_value(&p.value))));
            }
            _ => {}
        }
        if self.heap.has_flag(o, flag::ARRAY) {
            match k {
                Key::Str(n::LENGTH) => return self.define_length(o, d),
                Key::Idx(i)
                    if i >= self.heap.array_len(o) && self.heap.has_flag(o, flag::LENGTH_FIXED) =>
                {
                    return Ok(false)
                }
                _ => {}
            }
        }
        let old = self.get_own(o, k)?;
        let fixed = self.heap.has_flag(o, flag::FIXED);
        let Some(attrs) = self.fits(fixed, old.as_ref(), &d) else {
            return Ok(false);
        };
        let v = match (&old, d.is_accessor()) {
            (_, true) => {
                let mut a = match old.as_ref().map(|p| &p.value) {
                    Some(Value::Accessor(a)) => **a,
                    _ => Accessor::default(),
                };
                a.get = d.get.unwrap_or(a.get);
                a.set = d.set.unwrap_or(a.set);
                Value::Accessor(Rc::new(a))
            }
            (Some(p), false) if !d.is_data() || (d.value.is_none() && !p.is_accessor()) => {
                p.value.clone()
            }
            _ => d.value.clone().unwrap_or_default(),
        };
        if let (Kind::Mapped(_), Key::Idx(i)) = (&self.heap.obj(o).kind, k) {
            self.unmap(o, i, &d, attrs);
        }
        match (old, k) {
            (Some(_), Key::Str(_) | Key::Sym(_)) => {
                if let Some((slot, _)) = self.heap.find(o, k) {
                    self.heap.obj_mut(o).slots[slot as usize] = v;
                    self.heap.set_attrs(o, k, attrs);
                }
            }
            _ => self.add_plain(o, k, v, attrs),
        }
        Ok(true)
    }

    /// Changing one of `arguments` changes the parameter; after becoming an
    /// accessor or read only they part ways.
    fn unmap(&mut self, o: ObjId, i: u32, d: &Desc, attrs: u8) {
        let Kind::Mapped(m) = &mut self.heap.obj_mut(o).kind else {
            return;
        };
        let (env, slot) = match m.slots.get_mut(i as usize) {
            Some(s) => {
                let slot = *s;
                if attrs & ACC != 0 || attrs & W == 0 {
                    *s = None;
                }
                (m.env, slot)
            }
            None => return,
        };
        if let (Some(slot), Some(v)) = (slot, &d.value) {
            self.heap.envs[env.0 as usize].vals[slot as usize] = v.clone();
        }
    }

    /// Whether a change to a property is allowed, and its new attributes.
    fn fits(&self, fixed: bool, old: Option<&Prop>, d: &Desc) -> Option<u8> {
        let bit = |v: Option<bool>, b: u8, old: u8| match v {
            Some(true) => b,
            Some(false) => 0,
            None => old & b,
        };
        let Some(p) = old else {
            if fixed {
                return None;
            }
            let a = bit(d.enumerable, E, 0) | bit(d.configurable, C, 0);
            return Some(if d.is_accessor() {
                a | ACC
            } else {
                a | bit(d.writable, W, 0)
            });
        };
        let accessor = p.is_accessor();
        if p.attrs & C == 0 {
            let same_kind = if d.is_accessor() {
                accessor
            } else {
                !d.is_data() || !accessor
            };
            if d.configurable == Some(true)
                || d.enumerable.is_some_and(|e| e != (p.attrs & E != 0))
                || !same_kind
            {
                return None;
            }
            if let Value::Accessor(a) = &p.value {
                if d.get.is_some_and(|g| g != a.get) || d.set.is_some_and(|s| s != a.set) {
                    return None;
                }
            } else if p.attrs & W == 0
                && (d.writable == Some(true)
                    || d.value.as_ref().is_some_and(|v| !v.same_value(&p.value)))
            {
                return None;
            }
        }
        let a = bit(d.enumerable, E, p.attrs) | bit(d.configurable, C, p.attrs);
        Some(if d.is_accessor() || (accessor && !d.is_data()) {
            a | ACC
        } else {
            a | bit(d.writable, W, if accessor { 0 } else { p.attrs })
        })
    }

    fn define_length(&mut self, o: ObjId, d: Desc) -> Res<bool> {
        let mut ok = true;
        let mut new = None;
        if let Some(v) = &d.value {
            let len = self.to_uint32(v)?;
            if len as f64 != self.to_number(v)? {
                return self.range_error("Invalid array length");
            }
            new = Some(len);
        }
        let fixed = self.heap.has_flag(o, flag::LENGTH_FIXED);
        if d.configurable == Some(true)
            || d.enumerable == Some(true)
            || d.is_accessor()
            || (fixed && d.writable == Some(true))
        {
            return Ok(false);
        }
        if let Some(len) = new {
            if fixed {
                if len != self.heap.array_len(o) {
                    return Ok(false);
                }
            } else {
                ok = self.heap.set_array_len(o, len) == len;
            }
        }
        if d.writable == Some(false) {
            self.heap.obj_mut(o).flags |= flag::LENGTH_FIXED;
        }
        Ok(ok)
    }

    /// `[[Delete]]`
    pub fn delete(&mut self, o: ObjId, k: Key) -> Res<bool> {
        if let Kind::Proxy(_) = self.heap.obj(o).kind {
            return self.proxy_delete(o, k);
        }
        if let TypedKey::Outside = self.typed_key(o, k) {
            return Ok(true);
        }
        if let Kind::Namespace(m) = self.heap.obj(o).kind {
            if self.namespace_has(m, k) {
                return Ok(false);
            }
        }
        if self.is_opaque(o) {
            return self.type_error("WebAssembly objects are opaque");
        }
        let Some(p) = self.get_own(o, k)? else {
            return Ok(true);
        };
        if p.attrs & C == 0 || matches!(self.typed_key(o, k), TypedKey::At(_)) {
            return Ok(false);
        }
        match k {
            Key::Idx(i) => {
                if let Kind::Mapped(m) = &mut self.heap.obj_mut(o).kind {
                    if let Some(s) = m.slots.get_mut(i as usize) {
                        *s = None;
                    }
                }
                self.heap.remove_elem(o, i);
            }
            _ => self.heap.remove(o, k),
        }
        Ok(true)
    }

    pub fn delete_or_throw(&mut self, o: ObjId, k: Key) -> Res<()> {
        if !self.delete(o, k)? {
            let (name, object) = (self.key_text(k), self.show(&Value::Obj(o)));
            return self.type_error(&format!("Cannot delete property '{name}' of {object}"));
        }
        Ok(())
    }

    // ---- the whole object ----

    /// Every own key: numbers in order, then strings, then symbols.
    pub fn own_keys(&mut self, o: ObjId) -> Res<Vec<Key>> {
        let mut out: Vec<Key> = Vec::new();
        match &self.heap.obj(o).kind {
            Kind::Proxy(_) => return self.proxy_own_keys(o),
            Kind::Str(s) => out.extend((0..s.len() as u32).map(Key::Idx)),
            Kind::Typed(t) => {
                let len = self.typed_len(t).unwrap_or(0);
                out.extend((0..len as u32).map(Key::Idx));
            }
            Kind::Namespace(m) => return self.namespace_keys(*m, o),
            _ => {}
        }
        out.extend(self.heap.elem_keys(o).iter().map(|k| Key::Idx(k.0)));
        if self.heap.has_flag(o, flag::ARRAY) || matches!(self.heap.obj(o).kind, Kind::Str(_)) {
            out.push(Key::Str(n::LENGTH));
        }
        let names = self.heap.names(o);
        out.extend(
            names
                .iter()
                .map(|k| k.0)
                .filter(|k| matches!(k, Key::Str(_))),
        );
        let syms = names.iter().map(|k| k.0);
        out.extend(syms.filter(|k| matches!(k, Key::Sym(_)) && !self.heap.is_private(*k)));
        Ok(out)
    }

    /// Own keys that are strings and show up in loops, with their values if
    /// asked for: `Object.keys`, `values` and `entries`.
    pub fn listed(&mut self, o: ObjId, each: Each) -> Res<Vec<Value>> {
        let mut out = Vec::new();
        let simple = !self.heap.has_flag(o, flag::EXOTIC);
        if simple && each == Each::Keys {
            // No code of the program can run in between.
            for (i, a) in self.heap.elem_keys(o) {
                if a & E != 0 {
                    out.push(self.key_value(Key::Idx(i)));
                }
            }
            for (k, a) in self.heap.names(o).iter() {
                if let (Key::Str(s), true) = (k, a & E != 0) {
                    out.push(Value::Str(self.heap.atoms.str(*s).clone()));
                }
            }
            return Ok(out);
        }
        for k in self.own_keys(o)? {
            if let Key::Sym(_) = k {
                continue;
            }
            let Some(p) = self.get_own(o, k)? else {
                continue;
            };
            if p.attrs & E == 0 {
                continue;
            }
            if each == Each::Keys {
                out.push(self.key_value(k));
                continue;
            }
            let v = if self.is_proxy(o) {
                self.get(o, k)?
            } else {
                self.read_prop(p, &Value::Obj(o))?
            };
            self.keep(&v);
            out.push(if each == Each::Values {
                v
            } else {
                let k = self.key_value(k);
                Value::Obj(self.new_array(vec![k, v]))
            });
        }
        Ok(out)
    }

    /// A struct or array of WebAssembly's, which has no properties and never
    /// will.
    fn is_opaque(&self, o: ObjId) -> bool {
        let x = self.heap.obj(o);
        x.flags & flag::EXOTIC != 0 && matches!(x.kind, Kind::Wasm(_))
    }

    pub fn is_proxy(&self, o: ObjId) -> bool {
        matches!(self.heap.obj(o).kind, Kind::Proxy(_))
    }

    pub fn get_proto(&mut self, o: ObjId) -> Res<Option<ObjId>> {
        if self.is_proxy(o) {
            return self.proxy_get_proto(o);
        }
        Ok(self.heap.proto_of(o))
    }

    /// False if it isn't allowed.
    pub fn set_proto(&mut self, o: ObjId, proto: Option<ObjId>) -> Res<bool> {
        if self.is_proxy(o) {
            return self.proxy_set_proto(o, proto);
        }
        if self.heap.proto_of(o) == proto {
            return Ok(true);
        }
        let fixed = matches!(self.heap.obj(o).kind, Kind::Namespace(_));
        if self.heap.has_flag(o, flag::FIXED) || fixed || o == self.heap.proto(P::Object) {
            return Ok(false);
        }
        let mut at = proto;
        while let Some(p) = at {
            if p == o {
                return Ok(false);
            }
            if self.is_proxy(p) {
                break;
            }
            at = self.heap.proto_of(p);
        }
        self.heap.set_proto(o, proto);
        Ok(true)
    }

    pub fn is_extensible(&mut self, o: ObjId) -> Res<bool> {
        if self.is_proxy(o) {
            return self.proxy_is_extensible(o);
        }
        Ok(!self.heap.has_flag(o, flag::FIXED))
    }

    pub fn prevent_extensions(&mut self, o: ObjId) -> Res<bool> {
        if self.is_proxy(o) {
            return self.proxy_prevent_extensions(o);
        }
        if self.is_opaque(o) {
            return Ok(false);
        }
        if let Kind::Typed(t) = &self.heap.obj(o).kind {
            let growing = match &self.heap.obj(t.buffer).kind {
                Kind::Buffer(b) => b.max.is_some() && !b.shared,
                _ => false,
            };
            if t.length.is_none() || growing {
                return Ok(false);
            }
        }
        self.heap.wake(o);
        self.heap.obj_mut(o).flags |= flag::FIXED;
        Ok(true)
    }

    /// `Object.freeze` and `Object.seal`.
    pub fn set_integrity(&mut self, o: ObjId, freeze: bool) -> Res<bool> {
        if !self.prevent_extensions(o)? {
            return Ok(false);
        }
        let x = self.heap.obj(o);
        if x.flags & flag::EXOTIC == 0 {
            let f = if freeze { flag::FROZEN } else { flag::SEALED };
            let x = self.heap.obj_mut(o);
            if x.flags & flag::SPARSE == 0 {
                x.flags |= f;
            } else if let Some(e) = &mut x.ext {
                for (_, a) in e.sparse.values_mut() {
                    *a &= if freeze && *a & ACC == 0 {
                        !(W | C)
                    } else {
                        !C
                    };
                }
            }
            if freeze && x.flags & flag::ARRAY != 0 {
                x.flags |= flag::LENGTH_FIXED;
            }
            for (k, a) in self.heap.names(o).iter() {
                if self.heap.is_private(*k) {
                    continue;
                }
                let new = if freeze && a & ACC == 0 {
                    a & !(W | C)
                } else {
                    a & !C
                };
                self.heap.set_attrs(o, *k, new);
            }
            return Ok(true);
        }
        for k in self.own_keys(o)? {
            let mut d = Desc {
                configurable: Some(false),
                ..Default::default()
            };
            if freeze {
                match self.get_own(o, k)? {
                    None => continue,
                    Some(p) if !p.is_accessor() => d.writable = Some(false),
                    _ => {}
                }
            }
            self.define_or_throw(o, k, d)?;
        }
        Ok(true)
    }

    pub fn test_integrity(&mut self, o: ObjId, frozen: bool) -> Res<bool> {
        if self.is_extensible(o)? {
            return Ok(false);
        }
        for k in self.own_keys(o)? {
            if let Some(p) = self.get_own(o, k)? {
                if p.attrs & C != 0 || (frozen && p.attrs & W != 0) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    // ---- descriptors as objects ----

    pub fn to_desc(&mut self, v: &Value) -> Res<Desc> {
        let Value::Obj(o) = v else {
            let s = self.show(v);
            return self.type_error(&format!("Property description must be an object: {s}"));
        };
        let o = *o;
        let mut d = Desc::default();
        let field = |vm: &mut Vm, a: Atom| -> Res<Option<Value>> {
            if vm.has(o, a)? {
                return Ok(Some(vm.get(o, a)?));
            }
            Ok(None)
        };
        d.enumerable = field(self, n::ENUMERABLE)?.map(|v| v.truthy());
        d.configurable = field(self, n::CONFIGURABLE)?.map(|v| v.truthy());
        d.value = field(self, n::VALUE)?;
        if let Some(v) = &d.value {
            self.keep(v);
        }
        d.writable = field(self, n::WRITABLE)?.map(|v| v.truthy());
        for a in [n::GET, n::SET] {
            let Some(f) = field(self, a)? else { continue };
            self.keep(&f);
            let f = match f {
                Value::Undefined => None,
                Value::Obj(f) if self.heap.has_flag(f, flag::CALLABLE) => Some(f),
                f => {
                    let (f, what) = (self.show(&f), if a == n::GET { "Getter" } else { "Setter" });
                    return self.type_error(&format!("{what} must be a function: {f}"));
                }
            };
            if a == n::GET {
                d.get = Some(f);
            } else {
                d.set = Some(f);
            }
        }
        if d.is_accessor() && d.is_data() {
            return self.type_error("Invalid property descriptor. Cannot both specify accessors and a value or writable attribute");
        }
        Ok(d)
    }

    pub fn from_prop(&mut self, p: &Prop) -> Value {
        let o = self.new_object();
        match &p.value {
            Value::Accessor(a) => {
                let f = |x: Option<ObjId>| x.map_or(Value::Undefined, Value::Obj);
                self.def(o, n::GET, f(a.get), WEC);
                self.def(o, n::SET, f(a.set), WEC);
            }
            v => {
                self.def(o, n::VALUE, v.clone(), WEC);
                self.def(o, n::WRITABLE, p.attrs & W != 0, WEC);
            }
        }
        self.def(o, n::ENUMERABLE, p.attrs & E != 0, WEC);
        self.def(o, n::CONFIGURABLE, p.attrs & C != 0, WEC);
        Value::Obj(o)
    }

    fn from_desc(&mut self, d: &Desc) -> Value {
        let o = self.new_object();
        let f = |x: Option<ObjId>| x.map_or(Value::Undefined, Value::Obj);
        if let Some(v) = &d.value {
            self.def(o, n::VALUE, v.clone(), WEC);
        }
        if let Some(v) = d.writable {
            self.def(o, n::WRITABLE, v, WEC);
        }
        if let Some(g) = d.get {
            self.def(o, n::GET, f(g), WEC);
        }
        if let Some(s) = d.set {
            self.def(o, n::SET, f(s), WEC);
        }
        if let Some(v) = d.enumerable {
            self.def(o, n::ENUMERABLE, v, WEC);
        }
        if let Some(v) = d.configurable {
            self.def(o, n::CONFIGURABLE, v, WEC);
        }
        Value::Obj(o)
    }

    // ---- proxies ----

    /// The proxy's target, its handler, and the trap if there is one.
    fn trap(&mut self, o: ObjId, name: Atom) -> Res<(ObjId, Value, Option<Value>)> {
        if crate::stack::low() {
            return self.range_error("Maximum call stack size exceeded");
        }
        let Kind::Proxy(p) = &self.heap.obj(o).kind else {
            unreachable!()
        };
        let Some((target, handler)) = p.both else {
            let what = self.heap.atoms.str(name).to_rust();
            return self.type_error(&format!(
                "Cannot perform '{what}' on a proxy that has been revoked"
            ));
        };
        let h = Value::Obj(handler);
        let f = self.method(&h, name)?;
        Ok((target, h, f))
    }

    fn broken<T>(&mut self, trap: &str, k: Key, why: &str) -> Res<T> {
        let name = self.key_text(k);
        self.type_error(&format!(
            "'{trap}' on proxy: trap {why} for property '{name}'"
        ))
    }

    fn proxy_get_own(&mut self, o: ObjId, k: Key) -> Res<Option<Prop>> {
        let (t, h, f) = self.trap(o, n::GET_OWN_PROPERTY_DESCRIPTOR)?;
        let Some(f) = f else {
            return self.get_own(t, k);
        };
        let key = self.key_value(k);
        let r = self.call(&f, &h, &[Value::Obj(t), key])?;
        let there = self.get_own(t, k)?;
        let trap = "getOwnPropertyDescriptor";
        match &r {
            Value::Undefined => {
                if let Some(p) = there {
                    if p.attrs & C == 0 || !self.is_extensible(t)? {
                        return self.broken(trap, k, "returned undefined");
                    }
                }
                Ok(None)
            }
            Value::Obj(_) => {
                let open = self.is_extensible(t)?;
                let d = self.to_desc(&r)?;
                let full = Desc {
                    enumerable: Some(d.enumerable == Some(true)),
                    configurable: Some(d.configurable == Some(true)),
                    writable: if d.is_accessor() {
                        None
                    } else {
                        Some(d.writable == Some(true))
                    },
                    value: if d.is_accessor() {
                        None
                    } else {
                        Some(d.value.clone().unwrap_or_default())
                    },
                    get: d.is_accessor().then(|| d.get.flatten()),
                    set: d.is_accessor().then(|| d.set.flatten()),
                };
                let Some(attrs) = self.fits(!open, there.as_ref(), &full) else {
                    return self.broken(trap, k, "returned a descriptor that is incompatible");
                };
                if attrs & C == 0 {
                    let bad = match &there {
                        None => true,
                        Some(p) => {
                            p.attrs & C != 0 || (full.writable == Some(false) && p.attrs & W != 0)
                        }
                    };
                    if bad {
                        return self.broken(trap, k, "reported non-configurability");
                    }
                }
                let value = if full.is_accessor() {
                    Value::Accessor(Rc::new(Accessor {
                        get: full.get.flatten(),
                        set: full.set.flatten(),
                    }))
                } else {
                    full.value.unwrap_or_default()
                };
                Ok(Some(Prop::new(value, attrs)))
            }
            _ => self.broken(trap, k, "returned neither object nor undefined"),
        }
    }

    fn proxy_get(&mut self, o: ObjId, k: Key, receiver: &Value) -> Res<Value> {
        if self.heap.is_private(k) {
            return Ok(self
                .plain_own(o, k)
                .map(|p| p.value)
                .unwrap_or(Value::Undefined));
        }
        let (t, h, f) = self.trap(o, n::GET)?;
        let Some(f) = f else {
            return self.get_from(t, k, receiver);
        };
        let key = self.key_value(k);
        let r = self.call(&f, &h, &[Value::Obj(t), key, receiver.clone()])?;
        if let Some(p) = self.get_own(t, k)? {
            if p.attrs & C == 0 {
                let bad = match &p.value {
                    Value::Accessor(a) => a.get.is_none() && !r.is_undefined(),
                    v => p.attrs & W == 0 && !v.same_value(&r),
                };
                if bad {
                    return self.broken("get", k, "returned a different value");
                }
            }
        }
        Ok(r)
    }

    fn proxy_has(&mut self, o: ObjId, k: Key) -> Res<bool> {
        let (t, h, f) = self.trap(o, n::HAS)?;
        let Some(f) = f else {
            return self.has(t, k);
        };
        let key = self.key_value(k);
        let r = self.call(&f, &h, &[Value::Obj(t), key])?.truthy();
        if !r {
            if let Some(p) = self.get_own(t, k)? {
                if p.attrs & C == 0 || !self.is_extensible(t)? {
                    return self.broken("has", k, "returned falsish");
                }
            }
        }
        Ok(r)
    }

    fn proxy_set(&mut self, o: ObjId, k: Key, v: Value, receiver: &Value) -> Res<bool> {
        let (t, h, f) = self.trap(o, n::SET)?;
        let Some(f) = f else {
            return self.set_on(t, k, v, receiver);
        };
        let key = self.key_value(k);
        let args = [Value::Obj(t), key, v.clone(), receiver.clone()];
        if !self.call(&f, &h, &args)?.truthy() {
            return Ok(false);
        }
        if let Some(p) = self.get_own(t, k)? {
            if p.attrs & C == 0 {
                let bad = match &p.value {
                    Value::Accessor(a) => a.set.is_none(),
                    x => p.attrs & W == 0 && !x.same_value(&v),
                };
                if bad {
                    return self.broken("set", k, "returned truish");
                }
            }
        }
        Ok(true)
    }

    fn proxy_delete(&mut self, o: ObjId, k: Key) -> Res<bool> {
        let (t, h, f) = self.trap(o, n::DELETE_PROPERTY)?;
        let Some(f) = f else {
            return self.delete(t, k);
        };
        let key = self.key_value(k);
        if !self.call(&f, &h, &[Value::Obj(t), key])?.truthy() {
            return Ok(false);
        }
        if let Some(p) = self.get_own(t, k)? {
            if p.attrs & C == 0 || !self.is_extensible(t)? {
                return self.broken("deleteProperty", k, "returned truish");
            }
        }
        Ok(true)
    }

    fn proxy_define(&mut self, o: ObjId, k: Key, d: Desc) -> Res<bool> {
        let (t, h, f) = self.trap(o, n::DEFINE_PROPERTY)?;
        let Some(f) = f else {
            return self.define(t, k, d);
        };
        let key = self.key_value(k);
        let desc = self.from_desc(&d);
        if !self.call(&f, &h, &[Value::Obj(t), key, desc])?.truthy() {
            return Ok(false);
        }
        let there = self.get_own(t, k)?;
        let open = self.is_extensible(t)?;
        let fixed = d.configurable == Some(false);
        let bad = match &there {
            None => !open || fixed,
            Some(p) => {
                self.fits(!open, Some(p), &d).is_none()
                    || (fixed && p.attrs & C != 0)
                    || (!p.is_accessor() && p.attrs & (C | W) == W && d.writable == Some(false))
            }
        };
        if bad {
            return self.broken("defineProperty", k, "returned truish");
        }
        Ok(true)
    }

    fn proxy_own_keys(&mut self, o: ObjId) -> Res<Vec<Key>> {
        let (t, h, f) = self.trap(o, n::OWN_KEYS)?;
        let Some(f) = f else {
            return self.own_keys(t);
        };
        let r = self.call(&f, &h, &[Value::Obj(t)])?;
        let Value::Obj(r) = r else {
            return self.type_error("CreateListFromArrayLike called on non-object");
        };
        let len = self.length_of(r)?;
        let mut keys = Vec::new();
        let mut seen: QuickSet<Key> = Default::default();
        for i in 0..len {
            let i = self.key_num(i as f64);
            let v = self.get(r, i)?;
            let k = match &v {
                Value::Str(s) => self.key_of(s),
                Value::Sym(s) => Key::Sym(*s),
                _ => {
                    let v = self.show(&v);
                    return self.type_error(&format!("{v} is not a valid property name"));
                }
            };
            if !seen.insert(k) {
                return self.broken("ownKeys", k, "returned duplicate entries");
            }
            keys.push(k);
        }
        let open = self.is_extensible(t)?;
        let mut left = seen;
        for k in self.own_keys(t)? {
            let fixed = self.get_own(t, k)?.is_some_and(|p| p.attrs & C == 0);
            if !left.remove(&k) && (fixed || !open) {
                return self.broken("ownKeys", k, "result did not include");
            }
        }
        if !open && !left.is_empty() {
            return self.type_error(
                "'ownKeys' on proxy: trap returned extra keys but proxy target is non-extensible",
            );
        }
        Ok(keys)
    }

    fn proxy_get_proto(&mut self, o: ObjId) -> Res<Option<ObjId>> {
        let (t, h, f) = self.trap(o, n::GET_PROTOTYPE_OF)?;
        let Some(f) = f else {
            return self.get_proto(t);
        };
        let p = match self.call(&f, &h, &[Value::Obj(t)])? {
            Value::Obj(p) => Some(p),
            Value::Null => None,
            _ => {
                return self
                    .type_error("'getPrototypeOf' on proxy: trap returned neither object nor null")
            }
        };
        if !self.is_extensible(t)? && self.get_proto(t)? != p {
            return self.type_error("'getPrototypeOf' on proxy: proxy target is non-extensible but the trap did not return its actual prototype");
        }
        Ok(p)
    }

    fn proxy_set_proto(&mut self, o: ObjId, p: Option<ObjId>) -> Res<bool> {
        let (t, h, f) = self.trap(o, n::SET_PROTOTYPE_OF)?;
        let Some(f) = f else {
            return self.set_proto(t, p);
        };
        if !self.call(&f, &h, &[Value::Obj(t), Value::opt(p)])?.truthy() {
            return Ok(false);
        }
        if !self.is_extensible(t)? && self.get_proto(t)? != p {
            return self.type_error(
                "'setPrototypeOf' on proxy: trap returned truish for a non-extensible target",
            );
        }
        Ok(true)
    }

    fn proxy_is_extensible(&mut self, o: ObjId) -> Res<bool> {
        let (t, h, f) = self.trap(o, n::IS_EXTENSIBLE)?;
        let Some(f) = f else {
            return self.is_extensible(t);
        };
        let r = self.call(&f, &h, &[Value::Obj(t)])?.truthy();
        if r != self.is_extensible(t)? {
            return self.type_error("'isExtensible' on proxy: trap result does not reflect extensibility of proxy target");
        }
        Ok(r)
    }

    fn proxy_prevent_extensions(&mut self, o: ObjId) -> Res<bool> {
        let (t, h, f) = self.trap(o, n::PREVENT_EXTENSIONS)?;
        let Some(f) = f else {
            return self.prevent_extensions(t);
        };
        let r = self.call(&f, &h, &[Value::Obj(t)])?.truthy();
        if r && self.is_extensible(t)? {
            return self.type_error(
                "'preventExtensions' on proxy: trap returned truish but the proxy target is extensible",
            );
        }
        Ok(r)
    }

    pub fn proxy_call(
        &mut self,
        o: ObjId,
        this: &Value,
        args: Vec<Value>,
        target: Option<ObjId>,
    ) -> Res<Value> {
        let name = if target.is_some() {
            n::CONSTRUCT
        } else {
            n::APPLY
        };
        let (t, h, f) = self.trap(o, name)?;
        let Some(f) = f else {
            return match target {
                None => self.call(&Value::Obj(t), this, &args),
                Some(nt) => self.construct(t, &args, nt),
            };
        };
        let list = Value::Obj(self.new_array(args));
        self.keep(&list);
        match target {
            None => self.call(&f, &h, &[Value::Obj(t), this.clone(), list]),
            Some(nt) => {
                let r = self.call(&f, &h, &[Value::Obj(t), list, Value::Obj(nt)])?;
                if r.obj().is_none() {
                    return self.type_error("proxy [[Construct]] must return an object");
                }
                Ok(r)
            }
        }
    }
}

pub fn read_elem(b: &[u8], e: Elem) -> Value {
    let four = |b: &[u8]| [b[0], b[1], b[2], b[3]];
    let eight = |b: &[u8]| [b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]];
    Value::Num(match e {
        Elem::I8 => b[0] as i8 as f64,
        Elem::U8 | Elem::U8C => b[0] as f64,
        Elem::I16 => i16::from_le_bytes([b[0], b[1]]) as f64,
        Elem::U16 => u16::from_le_bytes([b[0], b[1]]) as f64,
        Elem::I32 => i32::from_le_bytes(four(b)) as f64,
        Elem::U32 => u32::from_le_bytes(four(b)) as f64,
        Elem::F16 => half_to_f64(u16::from_le_bytes([b[0], b[1]])),
        Elem::F32 => f32::from_le_bytes(four(b)) as f64,
        Elem::F64 => f64::from_le_bytes(eight(b)),
        Elem::I64 => {
            let v = i64::from_le_bytes(eight(b));
            return Value::Big(Rc::new(crate::bigint::BigInt::from_i64(v)));
        }
        Elem::U64 => {
            let v = u64::from_le_bytes(eight(b));
            return Value::Big(Rc::new(crate::bigint::BigInt::from_u64(v)));
        }
    })
}

/// The bytes a value (already a number or big integer) is stored as.
pub fn elem_bytes(v: &Value, e: Elem) -> [u8; 8] {
    let mut out = [0; 8];
    let n = match v {
        Value::Num(n) => *n,
        Value::Big(b) => {
            out = b.to_u64().to_le_bytes();
            return out;
        }
        _ => 0.0,
    };
    let i = crate::conv::to_int32(n);
    let mut put = |b: &[u8]| out[..b.len()].copy_from_slice(b);
    match e {
        Elem::I8 | Elem::U8 => put(&[i as u8]),
        Elem::U8C => put(&[n.clamp(0.0, 255.0).round_ties_even() as u8]),
        Elem::I16 | Elem::U16 => put(&(i as u16).to_le_bytes()),
        Elem::I32 | Elem::U32 => put(&i.to_le_bytes()),
        Elem::F16 => put(&f64_to_half(n).to_le_bytes()),
        Elem::F32 => put(&(n as f32).to_le_bytes()),
        _ => put(&n.to_le_bytes()),
    }
    out
}

pub fn half_to_f64(h: u16) -> f64 {
    let sign = if h >> 15 == 1 { -1.0 } else { 1.0 };
    let e = (h >> 10 & 31) as i32;
    let m = (h & 1023) as f64;
    sign * match e {
        0 => m * 2f64.powi(-24),
        31 if m == 0.0 => f64::INFINITY,
        31 => f64::NAN,
        _ => (1024.0 + m) * 2f64.powi(e - 25),
    }
}

/// The nearest half-precision number, halves to even.
pub fn f64_to_half(v: f64) -> u16 {
    let sign = ((v.to_bits() >> 48) & 0x8000) as u16;
    let a = v.abs();
    if a.is_nan() {
        return 0x7E00;
    }
    if a >= 65520.0 {
        return sign | 0x7C00;
    }
    if a < 2f64.powi(-14) {
        // Too small for a full set of digits.
        return sign | (a * 2f64.powi(24)).round_ties_even() as u16;
    }
    let e = (a.to_bits() >> 52) as i32 - 1023;
    let m = (a * 2f64.powi(10 - e)).round_ties_even() as u32;
    // Rounding up to the next power carries into the exponent by itself.
    sign | ((((e + 15) as u32) << 10) + (m - 1024)) as u16
}
