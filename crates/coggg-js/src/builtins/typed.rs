//! `ArrayBuffer`, typed arrays, `DataView` and `Atomics`.

use super::array::{place, Builder};
use super::*;
use crate::object::{elem_bytes, read_elem};
use crate::string::JsStr;

/// The prototype and constructor name of each kind of element.
pub const KINDS: [(Elem, P); 12] = [
    (Elem::I8, P::Int8),
    (Elem::U8, P::Uint8),
    (Elem::U8C, P::Uint8Clamped),
    (Elem::I16, P::Int16),
    (Elem::U16, P::Uint16),
    (Elem::I32, P::Int32),
    (Elem::U32, P::Uint32),
    (Elem::F16, P::Float16),
    (Elem::F32, P::Float32),
    (Elem::F64, P::Float64),
    (Elem::I64, P::BigInt64),
    (Elem::U64, P::BigUint64),
];

const MOST: usize = 1 << 33;

pub fn setup(vm: &mut Vm) {
    buffer_class::<false>(vm, "ArrayBuffer", P::ArrayBuffer);
    buffer_class::<true>(vm, "SharedArrayBuffer", P::SharedArrayBuffer);
    let proto = vm.heap.proto(P::TypedArray);
    let a = vm.atom("TypedArray");
    let base = vm.native(
        a,
        0,
        |vm, _| vm.type_error("Abstract class TypedArray not directly constructable"),
        Vec::new(),
    );
    vm.heap.obj_mut(base).flags |= flag::CONSTRUCTOR;
    vm.def(base, n::PROTOTYPE, proto, 0);
    vm.def(proto, n::CONSTRUCTOR, base, WC);
    vm.add_getter(base, sym::SPECIES, "[Symbol.species]", return_this);
    vm.add_fns(base, &[("from", 1, from), ("of", 0, of)]);
    vm.add_getter(proto, n::BUFFER, "buffer", |vm, a| {
        Ok(Value::Obj(this_typed(vm, a, "buffer")?.1.buffer))
    });
    vm.add_getter(proto, n::BYTE_LENGTH, "byteLength", |vm, a| {
        let t = this_typed(vm, a, "byteLength")?.1;
        Ok((vm.typed_len(&t).unwrap_or(0) * t.elem.size()).into())
    });
    vm.add_getter(proto, n::BYTE_OFFSET, "byteOffset", |vm, a| {
        let t = this_typed(vm, a, "byteOffset")?.1;
        Ok(vm.typed_len(&t).map_or(0, |_| t.offset).into())
    });
    vm.add_getter(proto, n::LENGTH, "length", |vm, a| {
        let t = this_typed(vm, a, "length")?.1;
        Ok(vm.typed_len(&t).unwrap_or(0).into())
    });
    let a = vm.heap.find(proto, Key::Str(n::LENGTH));
    if let Some(Value::Accessor(a)) = a.map(|a| &vm.heap.obj(proto).slots[a.0 as usize]) {
        vm.intr.typed_length = a.get.unwrap_or(vm.intr.typed_length);
    }
    vm.add_getter(
        proto,
        sym::TO_STRING_TAG,
        "[Symbol.toStringTag]",
        |vm, a| {
            Ok(match vm.this(a) {
                Value::Obj(o) => match &vm.heap.obj(o).kind {
                    Kind::Typed(t) => Value::Str(vm.heap.atoms.str(t.elem.name()).clone()),
                    _ => Value::Undefined,
                },
                _ => Value::Undefined,
            })
        },
    );
    vm.add_fns(
        proto,
        &[
            ("at", 1, at),
            ("copyWithin", 2, copy_within),
            ("entries", 0, |vm, a| iterator(vm, a, Each::Entries)),
            ("every", 1, every),
            ("fill", 1, fill),
            ("filter", 1, filter),
            ("find", 1, |vm, a| search(vm, a, false, false)),
            ("findIndex", 1, |vm, a| search(vm, a, false, true)),
            ("findLast", 1, |vm, a| search(vm, a, true, false)),
            ("findLastIndex", 1, |vm, a| search(vm, a, true, true)),
            ("forEach", 1, for_each),
            ("includes", 1, includes),
            ("indexOf", 1, index_of),
            ("join", 1, join),
            ("keys", 0, |vm, a| iterator(vm, a, Each::Keys)),
            ("lastIndexOf", 1, last_index_of),
            ("map", 1, map),
            ("reduce", 1, |vm, a| fold(vm, a, false)),
            ("reduceRight", 1, |vm, a| fold(vm, a, true)),
            ("reverse", 0, reverse),
            ("set", 1, set),
            ("slice", 2, slice),
            ("some", 1, some),
            ("sort", 1, sort),
            ("subarray", 2, subarray),
            ("toLocaleString", 0, to_locale_string),
            ("toReversed", 0, to_reversed),
            ("toSorted", 1, to_sorted),
            ("with", 2, with),
        ],
    );
    let v = vm.add_fn(proto, "values", 0, |vm, a| iterator(vm, a, Each::Values));
    vm.def(proto, sym::ITERATOR, v, WC);
    let arrays = vm.heap.proto(P::Array);
    let s = vm.method_named(arrays, n::TO_STRING);
    vm.def(proto, n::TO_STRING, s, WC);

    for (i, (e, p)) in KINDS.into_iter().enumerate() {
        let name = vm.heap.atoms.str(e.name()).to_rust();
        let c = vm.add_class(&name, 3, constructor, p);
        if let Kind::Native(f) = &mut vm.heap.obj_mut(c).kind {
            f.data = vec![i.into()];
        }
        vm.heap.wake(c);
        vm.heap.set_proto(c, Some(base));
        vm.typed_classes.push(c);
        let k = vm.atom("BYTES_PER_ELEMENT");
        vm.def(c, k, e.size(), 0);
        let p = vm.heap.proto(p);
        vm.def(p, k, e.size(), 0);
        if e == Elem::U8 {
            vm.add_fns(
                c,
                &[("fromBase64", 1, from_base64), ("fromHex", 1, from_hex)],
            );
            vm.add_fns(
                p,
                &[
                    ("setFromBase64", 1, set_base64),
                    ("setFromHex", 1, set_hex),
                    ("toBase64", 0, to_base64),
                    ("toHex", 0, to_hex),
                ],
            );
        }
    }
    view_class(vm);
    atomics(vm);
}

// ---- buffers ----

impl Vm {
    pub fn buffer(&self, o: ObjId) -> Option<&Buffer> {
        match &self.heap.obj(o).kind {
            Kind::Buffer(b) => Some(b),
            _ => None,
        }
    }
    pub fn buffer_mut(&mut self, o: ObjId) -> Option<&mut Buffer> {
        match &mut self.heap.obj_mut(o).kind {
            Kind::Buffer(b) => Some(b),
            _ => None,
        }
    }

    pub fn new_buffer(&mut self, data: Vec<u8>) -> ObjId {
        self.heap.bytes += data.len();
        let b = Buffer {
            data,
            ..Default::default()
        };
        self.alloc_as(P::ArrayBuffer, Kind::Buffer(Box::new(b)))
    }

    fn zeros(&mut self, size: usize) -> Res<Vec<u8>> {
        if size > MOST {
            return self.range_error("Array buffer allocation failed");
        }
        self.room_for(size)?;
        Ok(vec![0; size])
    }

    fn typed(&self, v: &Value) -> Option<Typed> {
        match v {
            Value::Obj(o) => match &self.heap.obj(*o).kind {
                Kind::Typed(t) => Some(**t),
                _ => None,
            },
            _ => None,
        }
    }

    /// A `Uint8Array` with these bytes.
    pub fn bytes_value(&mut self, b: &[u8]) -> Res<Value> {
        let o = self.new_typed(Elem::U8, b.len())?;
        if let Some(t) = self.typed(&Value::Obj(o)) {
            self.typed_put_bytes(&t, 0, b);
        }
        Ok(Value::Obj(o))
    }

    pub fn new_typed(&mut self, elem: Elem, len: usize) -> Res<ObjId> {
        let Some(size) = len.checked_mul(elem.size()).filter(|s| *s <= MOST) else {
            return self.range_error(&format!("Invalid typed array length: {len}"));
        };
        let data = self.zeros(size)?;
        self.heap.bytes = self.heap.bytes.saturating_sub(size);
        let buffer = self.new_buffer(data);
        let t = Typed {
            buffer,
            elem,
            offset: 0,
            length: Some(len),
        };
        Ok(self.typed_object(t))
    }

    pub fn typed_object(&mut self, t: Typed) -> ObjId {
        let o = self.alloc_as(KINDS[t.elem as usize].1, Kind::Typed(Box::new(t)));
        self.heap.obj_mut(o).flags |= flag::EXOTIC;
        o
    }

    /// A value as the elements of this kind take it.
    fn elem_value(&mut self, e: Elem, v: &Value) -> Res<Value> {
        Ok(if e.is_big() {
            Value::Big(self.to_bigint(v)?)
        } else {
            Value::Num(self.to_number(v)?)
        })
    }

    /// The bytes a typed array covers now.
    pub fn typed_bytes(&self, t: &Typed) -> &[u8] {
        let len = self.typed_len(t).unwrap_or(0) * t.elem.size();
        match self.buffer(t.buffer) {
            Some(b) => &b.data[t.offset.min(b.data.len())..][..len],
            None => &[],
        }
    }

    /// A copy of the bytes of a buffer or a view on one.
    pub fn source_bytes(&self, v: &Value) -> Option<Vec<u8>> {
        let o = v.obj()?;
        match &self.heap.obj(o).kind {
            Kind::Buffer(b) => Some(b.data.clone()),
            Kind::Typed(t) => Some(self.typed_bytes(t).to_vec()),
            Kind::View(t) => {
                let b = self.buffer(t.buffer)?;
                let from = t.offset.min(b.data.len());
                let to = t
                    .length
                    .map_or(b.data.len(), |n| (from + n).min(b.data.len()));
                Some(b.data[from..to].to_vec())
            }
            _ => None,
        }
    }

    fn typed_put_bytes(&mut self, t: &Typed, at: usize, bytes: &[u8]) {
        let from = t.offset + at;
        if let Some(b) = self.buffer_mut(t.buffer) {
            if let Some(to) = b.data.get_mut(from..from + bytes.len()) {
                to.copy_from_slice(bytes);
            }
        }
    }
}

/// `S` says whether it is shared.
fn buffer_class<const S: bool>(vm: &mut Vm, name: &str, p: P) {
    let c = vm.add_class(name, 1, new_buffer::<S>, p);
    vm.add_getter(c, sym::SPECIES, "[Symbol.species]", return_this);
    let p = vm.heap.proto(p);
    vm.add_getter(p, n::BYTE_LENGTH, "byteLength", |vm, a| {
        let o = this_buffer::<S>(vm, a, "byteLength")?;
        Ok(vm.buffer(o).map_or(0, |b| b.data.len()).into())
    });
    vm.add_getter(p, n::MAX_BYTE_LENGTH, "maxByteLength", |vm, a| {
        let o = this_buffer::<S>(vm, a, "maxByteLength")?;
        Ok(vm
            .buffer(o)
            .map_or(0, |b| {
                if b.detached {
                    0
                } else {
                    b.max.unwrap_or(b.data.len())
                }
            })
            .into())
    });
    let k = vm.atom(if S { "growable" } else { "resizable" });
    vm.add_getter(p, k, if S { "growable" } else { "resizable" }, |vm, a| {
        let o = this_buffer::<S>(vm, a, "resizable")?;
        Ok(vm.buffer(o).is_some_and(|b| b.max.is_some()).into())
    });
    vm.add_fn(p, "slice", 2, slice_buffer::<S>);
    vm.add_fn(p, if S { "grow" } else { "resize" }, 1, resize::<S>);
    vm.add_tag(p, name);
    if S {
        return;
    }
    vm.add_fn(c, "isView", 1, |vm, a| {
        let v = vm.arg(a, 0);
        let is = v
            .obj()
            .is_some_and(|o| matches!(vm.heap.obj(o).kind, Kind::Typed(_) | Kind::View(_)));
        Ok(is.into())
    });
    let k = vm.atom("detached");
    vm.add_getter(p, k, "detached", |vm, a| {
        let o = this_buffer::<false>(vm, a, "detached")?;
        Ok(vm.buffer(o).is_some_and(|b| b.detached).into())
    });
    vm.add_fns(
        p,
        &[
            ("transfer", 0, |vm, a| transfer(vm, a, false)),
            ("transferToFixedLength", 0, |vm, a| transfer(vm, a, true)),
        ],
    );
}

fn new_buffer<const S: bool>(vm: &mut Vm, a: Args) -> Res<Value> {
    let (p, name) = if S {
        (P::SharedArrayBuffer, "SharedArrayBuffer")
    } else {
        (P::ArrayBuffer, "ArrayBuffer")
    };
    if a.target.is_none() {
        return vm.needs_new(name);
    }
    let v = vm.arg(a, 0);
    let size = match vm.to_index(&v) {
        Err(Halt::Throw(e)) if matches!(v, Value::Num(_)) => {
            let _ = e;
            return vm.range_error("Array buffer allocation failed");
        }
        r => r?,
    };
    let mut max = None;
    if let Value::Obj(o) = vm.arg(a, 1) {
        let m = vm.get(o, n::MAX_BYTE_LENGTH)?;
        if !m.is_undefined() {
            max = Some(vm.to_index(&m)?);
        }
    }
    if max.is_some_and(|m| size > m) {
        return vm.range_error("Invalid array buffer max length");
    }
    let p = vm.new_proto(a, p)?;
    if let Some(m) = max {
        if m > MOST {
            return vm.range_error("Array buffer allocation failed");
        }
    }
    let data = vm.zeros(size)?;
    let b = Buffer {
        data,
        max,
        shared: S,
        ..Default::default()
    };
    Ok(Value::Obj(vm.alloc(Some(p), Kind::Buffer(Box::new(b)))))
}

fn this_buffer<const S: bool>(vm: &mut Vm, a: Args, name: &str) -> Res<ObjId> {
    match vm.this(a) {
        Value::Obj(o) if vm.buffer(o).is_some_and(|b| b.shared == S) => Ok(o),
        _ => {
            let what = if S {
                "SharedArrayBuffer"
            } else {
                "ArrayBuffer"
            };
            vm.wrong_this(a, &format!("{what}.prototype.{name}"))
        }
    }
}

fn detached<T>(vm: &mut Vm) -> Res<T> {
    vm.type_error("Cannot perform the operation on a detached ArrayBuffer")
}

fn slice_buffer<const S: bool>(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_buffer::<S>(vm, a, "slice")?;
    if vm.buffer(o).is_some_and(|b| b.detached) {
        return detached(vm);
    }
    let len = vm.buffer(o).map_or(0, |b| b.data.len()) as f64;
    let (x, y) = (vm.arg(a, 0), vm.arg(a, 1));
    let from = place(vm, &x, len, 0.0)?;
    let to = place(vm, &y, len, len)?;
    let size = (to - from).max(0.0) as usize;
    let name = if S {
        "SharedArrayBuffer"
    } else {
        "ArrayBuffer"
    };
    let k = vm.atom(name);
    let g = vm.global;
    let usual = vm.method_named(g, k);
    let c = vm.species(o, usual)?;
    let new = vm.construct(c, &[size.into()], c)?;
    let ok = matches!(new, Value::Obj(x) if vm.buffer(x).is_some_and(|b| b.shared == S));
    let Value::Obj(new) = new else {
        return vm.type_error("The species constructor did not return an ArrayBuffer");
    };
    if !ok || new == o {
        return vm.type_error("The species constructor did not return a new ArrayBuffer");
    }
    let state = |vm: &Vm, o: ObjId| {
        vm.buffer(o)
            .map_or((true, 0), |b| (b.detached, b.data.len()))
    };
    if state(vm, new).0 || state(vm, o).0 {
        return detached(vm);
    }
    if state(vm, new).1 < size {
        return vm.type_error("The species constructor returned a too small ArrayBuffer");
    }
    let from = from as usize;
    let end = (from + size).min(state(vm, o).1);
    if from < end {
        let part = vm
            .buffer(o)
            .map(|b| b.data[from..end].to_vec())
            .unwrap_or_default();
        if let Some(b) = vm.buffer_mut(new) {
            b.data[..part.len()].copy_from_slice(&part);
        }
    }
    Ok(Value::Obj(new))
}

fn resize<const S: bool>(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_buffer::<S>(vm, a, "resize")?;
    let Some(max) = vm.buffer(o).and_then(|b| b.max) else {
        return vm.wrong_this(a, "ArrayBuffer.prototype.resize");
    };
    let v = vm.arg(a, 0);
    let size = vm.to_index(&v)?;
    let Some(b) = vm.buffer(o) else {
        return Ok(Value::Undefined);
    };
    if b.detached {
        return detached(vm);
    }
    let now = b.data.len();
    // A WebAssembly memory only grows, by whole pages.
    let memory = b.memory && (size < now || size % 65536 != 0);
    if size > max || (S && size < now) || memory {
        return vm.range_error("Invalid array buffer length");
    }
    if size > now {
        vm.room_for(size - now)?;
    }
    if let Some(b) = vm.buffer_mut(o) {
        b.data.resize(size, 0);
    }
    Ok(Value::Undefined)
}

fn transfer(vm: &mut Vm, a: Args, fixed: bool) -> Res<Value> {
    let o = this_buffer::<false>(vm, a, "transfer")?;
    let v = vm.arg(a, 0);
    let size = if v.is_undefined() {
        vm.buffer(o).map_or(0, |b| b.data.len())
    } else {
        vm.to_index(&v)?
    };
    let Some(b) = vm.buffer(o) else {
        return Ok(Value::Undefined);
    };
    if b.detached {
        return detached(vm);
    }
    if b.memory {
        return vm.type_error(
            "Cannot perform ArrayBuffer.prototype.transfer on a WebAssembly.Memory's buffer",
        );
    }
    let (now, max) = (b.data.len(), if fixed { None } else { b.max });
    if size > max.unwrap_or(MOST) {
        return vm.range_error("Invalid array buffer length");
    }
    vm.room_for(size.saturating_sub(now))?;
    let mut data = vm.detach(o);
    data.resize(size, 0);
    let b = Buffer {
        data,
        max,
        ..Default::default()
    };
    Ok(Value::Obj(
        vm.alloc_as(P::ArrayBuffer, Kind::Buffer(Box::new(b))),
    ))
}

impl Vm {
    /// Take a buffer's memory away from it.
    pub fn detach(&mut self, o: ObjId) -> Vec<u8> {
        match self.buffer_mut(o) {
            Some(b) => {
                b.detached = true;
                b.max = b.max.map(|_| 0);
                std::mem::take(&mut b.data)
            }
            None => Vec::new(),
        }
    }
}

// ---- making typed arrays ----

fn this_typed(vm: &mut Vm, a: Args, name: &str) -> Res<(ObjId, Typed)> {
    let v = vm.this(a);
    match (vm.typed(&v), v) {
        (Some(t), Value::Obj(o)) => Ok((o, t)),
        _ => vm.wrong_this(a, &format!("%TypedArray%.prototype.{name}")),
    }
}

/// The same, and its buffer must be there.
fn valid(vm: &mut Vm, a: Args, name: &str) -> Res<(ObjId, Typed, usize)> {
    let (o, t) = this_typed(vm, a, name)?;
    match vm.typed_len(&t) {
        Some(len) => Ok((o, t, len)),
        None => detached(vm),
    }
}

fn check(vm: &mut Vm, v: &Value) -> Res<(ObjId, Typed, usize)> {
    let (Some(t), Value::Obj(o)) = (vm.typed(v), v) else {
        let v = vm.show(v);
        return vm.type_error(&format!("{v} is not a typed array"));
    };
    match vm.typed_len(&t) {
        Some(len) => Ok((*o, t, len)),
        None => detached(vm),
    }
}

fn constructor(vm: &mut Vm, a: Args) -> Res<Value> {
    let which = vm.data(a, 0).num().unwrap_or(0.0) as usize;
    let (elem, kind) = KINDS[which];
    if a.target.is_none() {
        let name = vm.heap.atoms.str(elem.name()).to_rust();
        return vm.needs_new(&name);
    }
    let v = vm.arg(a, 0);
    let Value::Obj(o) = v else {
        let len = vm.to_index(&v)?;
        let p = vm.new_proto(a, kind)?;
        let t = vm.new_typed(elem, len)?;
        vm.heap.set_proto(t, Some(p));
        return Ok(Value::Obj(t));
    };
    let p = vm.new_proto(a, kind)?;
    let set_proto = |vm: &mut Vm, t: ObjId| {
        if vm.heap.proto_of(t) != Some(p) {
            vm.heap.set_proto(t, Some(p));
        }
        Ok(Value::Obj(t))
    };
    if vm.buffer(o).is_some() {
        let (x, y) = (vm.arg(a, 1), vm.arg(a, 2));
        let offset = vm.to_index(&x)?;
        let size = elem.size();
        if offset % size != 0 {
            let name = vm.heap.atoms.str(elem.name()).to_rust();
            return vm.range_error(&format!(
                "start offset of {name} should be a multiple of {size}"
            ));
        }
        let len = if y.is_undefined() {
            None
        } else {
            Some(vm.to_index(&y)?)
        };
        let Some(b) = vm.buffer(o) else {
            unreachable!()
        };
        if b.detached {
            return detached(vm);
        }
        let all = b.data.len();
        let length = match len {
            None if b.max.is_some() => {
                if offset > all {
                    return vm.range_error("Start offset is outside the bounds of the buffer");
                }
                None
            }
            None => {
                if all % size != 0 {
                    let name = vm.heap.atoms.str(elem.name()).to_rust();
                    return vm.range_error(&format!(
                        "byte length of {name} should be a multiple of {size}"
                    ));
                }
                if offset > all {
                    return vm.range_error("Start offset is outside the bounds of the buffer");
                }
                Some((all - offset) / size)
            }
            Some(l) => {
                let end = l.checked_mul(size).and_then(|s| s.checked_add(offset));
                if end.is_none_or(|e| e > all) {
                    return vm.range_error(&format!("Invalid typed array length: {l}"));
                }
                Some(l)
            }
        };
        let t = vm.typed_object(Typed {
            buffer: o,
            elem,
            offset,
            length,
        });
        return set_proto(vm, t);
    }
    if let Some(from) = vm.typed(&v) {
        let Some(len) = vm.typed_len(&from) else {
            return detached(vm);
        };
        if from.elem.is_big() != elem.is_big() {
            return vm.type_error("Cannot mix BigInt and other types, use explicit conversions");
        }
        let t = vm.new_typed(elem, len)?;
        let to = vm.typed(&Value::Obj(t)).unwrap_or(from);
        copy_elems(vm, &from, 0, &to, 0, len);
        return set_proto(vm, t);
    }
    let f = vm.method(&v, sym::ITERATOR)?;
    let values = match f {
        Some(f) => {
            let mut all = Vec::new();
            if vm.plain_array(o) && vm.dense(o) {
                all = vm.heap.obj(o).elems.clone();
            } else {
                let (i, next) = vm.iterator_from(&v, &f)?;
                while let Some(v) = vm.iterator_step(&i, &next)? {
                    vm.tick(1)?;
                    all.push(v);
                }
            }
            all.iter().for_each(|v| vm.keep(v));
            Some(all)
        }
        None => None,
    };
    let len = match &values {
        Some(v) => v.len(),
        None => vm.length_of(o)?,
    };
    let t = vm.new_typed(elem, len)?;
    let to = vm.typed(&Value::Obj(t)).expect("a typed array");
    match values {
        Some(all) => {
            for (i, v) in all.into_iter().enumerate() {
                let v = vm.elem_value(elem, &v)?;
                vm.typed_write(&to, i, &v);
            }
        }
        None => {
            for i in 0..len {
                vm.tick(1)?;
                let k = vm.key_num(i as f64);
                let v = vm.get(o, k)?;
                let v = vm.elem_value(elem, &v)?;
                vm.typed_write(&to, i, &v);
            }
        }
    }
    set_proto(vm, t)
}

/// Copy elements between arrays, converting them if need be. They may share
/// their buffer.
fn copy_elems(vm: &mut Vm, from: &Typed, i: usize, to: &Typed, j: usize, count: usize) {
    let size = from.elem.size();
    let all = vm.typed_bytes(from);
    let part = all[(i * size).min(all.len())..((i + count) * size).min(all.len())].to_vec();
    if from.elem == to.elem || (size == 1 && to.elem != Elem::U8C && to.elem.size() == 1) {
        vm.typed_put_bytes(to, j * to.elem.size(), &part);
        return;
    }
    let mut out = Vec::with_capacity(count * to.elem.size());
    for b in part.chunks_exact(size) {
        let v = read_elem(b, from.elem);
        out.extend_from_slice(&elem_bytes(&v, to.elem)[..to.elem.size()]);
    }
    vm.typed_put_bytes(to, j * to.elem.size(), &out);
}

/// `new C(…)`, which must give a typed array with room enough.
fn made(vm: &mut Vm, c: ObjId, args: &[Value]) -> Res<(ObjId, Typed)> {
    let v = vm.construct(c, args, c)?;
    let (o, t, len) = check(vm, &v)?;
    if let [Value::Num(l)] = args {
        if (len as f64) < *l {
            return vm
                .type_error("Derived TypedArray constructor created an array which was too small");
        }
    }
    Ok((o, t))
}

fn species(vm: &mut Vm, o: ObjId, t: &Typed, args: &[Value]) -> Res<(ObjId, Typed)> {
    let usual = vm.typed_classes[t.elem as usize];
    let c = vm.species(o, usual)?;
    if c == usual {
        if let [Value::Num(l)] = args {
            let o = vm.new_typed(t.elem, *l as usize)?;
            let t = vm.typed(&Value::Obj(o)).expect("a typed array");
            return Ok((o, t));
        }
    }
    let new = made(vm, c, args)?;
    if new.1.elem.is_big() != t.elem.is_big() {
        return vm.type_error("Content types of source and target typed arrays are different");
    }
    Ok(new)
}

fn of(vm: &mut Vm, a: Args) -> Res<Value> {
    let c = vm.this(a);
    if !vm.is_constructor(&c) {
        let c = vm.show(&c);
        return vm.type_error(&format!("{c} is not a constructor"));
    }
    let (o, _) = made(vm, c.obj().unwrap_or(vm.global), &[a.n.into()])?;
    for i in 0..a.n {
        let v = vm.arg(a, i);
        vm.put(o, i as u32, v)?;
    }
    Ok(Value::Obj(o))
}

fn from(vm: &mut Vm, a: Args) -> Res<Value> {
    let c = vm.this(a);
    if !vm.is_constructor(&c) {
        let c = vm.show(&c);
        return vm.type_error(&format!("{c} is not a constructor"));
    }
    let c = c.obj().unwrap_or(vm.global);
    let (v, f, this) = (vm.arg(a, 0), vm.arg(a, 1), vm.arg(a, 2));
    if !f.is_undefined() {
        vm.need_fn(&f)?;
    }
    if v.is_nullish() {
        let v = vm.show(&v);
        return vm.type_error(&format!("{v} is not iterable"));
    }
    let mut list = None;
    if let Some(g) = vm.method(&v, sym::ITERATOR)? {
        let (i, next) = vm.iterator_from(&v, &g)?;
        let mut all = Vec::new();
        while let Some(v) = vm.iterator_step(&i, &next)? {
            vm.tick(1)?;
            all.push(v);
        }
        list = Some(all);
    }
    let like = vm.to_object(&v)?;
    let len = match &list {
        Some(l) => l.len(),
        None => vm.length_of(like)?,
    };
    let (o, _) = made(vm, c, &[len.into()])?;
    for i in 0..len {
        vm.tick(1)?;
        let k = vm.key_num(i as f64);
        let mut v = match &list {
            Some(l) => l[i].clone(),
            None => vm.get(like, k)?,
        };
        if !f.is_undefined() {
            v = vm.call(&f, &this, &[v, i.into()])?;
        }
        vm.put(o, k, v)?;
    }
    Ok(Value::Obj(o))
}

// ---- methods ----

fn at(vm: &mut Vm, a: Args) -> Res<Value> {
    let (_, t, len) = valid(vm, a, "at")?;
    let v = vm.arg(a, 0);
    let mut i = vm.to_integer(&v)?;
    if i < 0.0 {
        i += len as f64;
    }
    if i < 0.0 || i >= len as f64 {
        return Ok(Value::Undefined);
    }
    Ok(read(vm, &t, i as usize))
}

/// An element, or `undefined` if the buffer has become too short.
fn read(vm: &Vm, t: &Typed, i: usize) -> Value {
    match vm.typed_len(t) {
        Some(len) if i < len => vm.typed_read(t, i),
        _ => Value::Undefined,
    }
}

fn iterator(vm: &mut Vm, a: Args, each: Each) -> Res<Value> {
    let (o, ..) = valid(vm, a, "values")?;
    Ok(vm.array_iterator(Value::Obj(o), each))
}

fn copy_within(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, t, len) = valid(vm, a, "copyWithin")?;
    let l = len as f64;
    let (x, y, z) = (vm.arg(a, 0), vm.arg(a, 1), vm.arg(a, 2));
    let to = place(vm, &x, l, 0.0)?;
    let from = place(vm, &y, l, 0.0)?;
    let end = place(vm, &z, l, l)?;
    let count = (end - from).min(l - to);
    if count > 0.0 {
        let Some(now) = vm.typed_len(&t) else {
            return detached(vm);
        };
        let (from, to) = (from as usize, to as usize);
        let count = (count as usize)
            .min(now.saturating_sub(from))
            .min(now.saturating_sub(to));
        let size = t.elem.size();
        let part = vm.typed_bytes(&t).get(from * size..(from + count) * size);
        let part = part.map(<[u8]>::to_vec).unwrap_or_default();
        vm.typed_put_bytes(&t, to * size, &part);
    }
    Ok(Value::Obj(o))
}

fn each(
    vm: &mut Vm,
    a: Args,
    name: &str,
    back: bool,
    mut go: impl FnMut(&mut Vm, Value, usize, Value) -> Res<Option<Value>>,
) -> Res<Option<Value>> {
    let (o, t, len) = valid(vm, a, name)?;
    let (f, this) = (vm.arg(a, 0), vm.arg(a, 1));
    vm.need_fn(&f)?;
    let mark = vm.temps.len();
    for n in 0..len {
        vm.tick(1)?;
        let i = if back { len - 1 - n } else { n };
        let v = read(vm, &t, i);
        let r = vm.call(&f, &this, &[v.clone(), i.into(), Value::Obj(o)])?;
        if let Some(r) = go(vm, v, i, r)? {
            return Ok(Some(r));
        }
        vm.temps.truncate(mark);
    }
    Ok(None)
}

fn every(vm: &mut Vm, a: Args) -> Res<Value> {
    let r = each(vm, a, "every", false, |_, _, _, r| {
        Ok((!r.truthy()).then_some(false.into()))
    })?;
    Ok(r.unwrap_or(true.into()))
}
fn some(vm: &mut Vm, a: Args) -> Res<Value> {
    let r = each(vm, a, "some", false, |_, _, _, r| {
        Ok(r.truthy().then_some(true.into()))
    })?;
    Ok(r.unwrap_or(false.into()))
}
fn for_each(vm: &mut Vm, a: Args) -> Res<Value> {
    each(vm, a, "forEach", false, |_, _, _, _| Ok(None))?;
    Ok(Value::Undefined)
}
fn search(vm: &mut Vm, a: Args, back: bool, place: bool) -> Res<Value> {
    let r = each(vm, a, "find", back, |_, v, i, r| {
        Ok(r.truthy().then(|| if place { i.into() } else { v }))
    })?;
    Ok(r.unwrap_or(if place { (-1).into() } else { Value::Undefined }))
}

fn filter(vm: &mut Vm, a: Args) -> Res<Value> {
    let mut kept = Vec::new();
    each(vm, a, "filter", false, |_, v, _, r| {
        if r.truthy() {
            kept.push(v);
        }
        Ok(None)
    })?;
    let (o, t) = this_typed(vm, a, "filter")?;
    let (new, to) = species(vm, o, &t, &[kept.len().into()])?;
    for (i, v) in kept.into_iter().enumerate() {
        vm.typed_set(&to, Key::Idx(i as u32), v)?;
    }
    Ok(Value::Obj(new))
}

fn map(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, t, len) = valid(vm, a, "map")?;
    let f = vm.arg(a, 0);
    vm.need_fn(&f)?;
    let (new, to) = species(vm, o, &t, &[len.into()])?;
    let this = vm.arg(a, 1);
    let mark = vm.temps.len();
    for i in 0..len {
        vm.tick(1)?;
        let v = read(vm, &t, i);
        let r = vm.call(&f, &this, &[v, i.into(), Value::Obj(o)])?;
        vm.typed_set(&to, Key::Idx(i as u32), r)?;
        vm.temps.truncate(mark);
    }
    Ok(Value::Obj(new))
}

fn fill(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, t, len) = valid(vm, a, "fill")?;
    let v = vm.arg(a, 0);
    let v = vm.elem_value(t.elem, &v)?;
    let l = len as f64;
    let (x, y) = (vm.arg(a, 1), vm.arg(a, 2));
    let from = place(vm, &x, l, 0.0)? as usize;
    let to = place(vm, &y, l, l)? as usize;
    let Some(now) = vm.typed_len(&t) else {
        return detached(vm);
    };
    let to = to.min(now);
    if from < to {
        let size = t.elem.size();
        let one = elem_bytes(&v, t.elem);
        let all = one[..size].repeat(to - from);
        vm.typed_put_bytes(&t, from * size, &all);
    }
    Ok(Value::Obj(o))
}

fn includes(vm: &mut Vm, a: Args) -> Res<Value> {
    let (_, t, len) = valid(vm, a, "includes")?;
    if len == 0 {
        return Ok(false.into());
    }
    let (x, y) = (vm.arg(a, 0), vm.arg(a, 1));
    let from = place(vm, &y, len as f64, 0.0)? as usize;
    vm.tick(len as u32 / 8)?;
    let r = (from..len).any(|i| read(vm, &t, i).same_value_zero(&x));
    Ok(r.into())
}

fn index_of(vm: &mut Vm, a: Args) -> Res<Value> {
    let (_, t, len) = valid(vm, a, "indexOf")?;
    if len == 0 {
        return Ok((-1).into());
    }
    let (x, y) = (vm.arg(a, 0), vm.arg(a, 1));
    let from = place(vm, &y, len as f64, 0.0)? as usize;
    vm.tick(len as u32 / 8)?;
    let len = len.min(vm.typed_len(&t).unwrap_or(0));
    let r = (from..len).find(|i| read(vm, &t, *i).same(&x));
    Ok(r.map_or((-1).into(), Value::from))
}

fn last_index_of(vm: &mut Vm, a: Args) -> Res<Value> {
    let (_, t, len) = valid(vm, a, "lastIndexOf")?;
    if len == 0 {
        return Ok((-1).into());
    }
    let x = vm.arg(a, 0);
    let mut end = len as f64 - 1.0;
    if a.n > 1 {
        let y = vm.arg(a, 1);
        let y = vm.to_integer(&y)?;
        end = if y < 0.0 { len as f64 + y } else { y.min(end) };
    }
    if end < 0.0 {
        return Ok((-1).into());
    }
    vm.tick(len as u32 / 8)?;
    let now = vm.typed_len(&t).unwrap_or(0);
    let r = (0..(end as usize + 1).min(now))
        .rev()
        .find(|i| read(vm, &t, *i).same(&x));
    Ok(r.map_or((-1).into(), Value::from))
}

fn join(vm: &mut Vm, a: Args) -> Res<Value> {
    let (_, t, len) = valid(vm, a, "join")?;
    let s = vm.arg(a, 0);
    let sep = if s.is_undefined() {
        ",".into()
    } else {
        vm.to_str(&s)?
    };
    let mut out = Builder::default();
    for i in 0..len {
        vm.tick(1)?;
        if i > 0 {
            out.push(&sep);
        }
        let v = read(vm, &t, i);
        if !v.is_undefined() {
            out.push(&vm.to_str(&v)?);
        }
    }
    Ok(Value::Str(out.finish()))
}

fn to_locale_string(vm: &mut Vm, a: Args) -> Res<Value> {
    let (_, t, len) = valid(vm, a, "toLocaleString")?;
    let mut out = Builder::default();
    for i in 0..len {
        vm.tick(1)?;
        if i > 0 {
            out.push_str(",");
        }
        let v = read(vm, &t, i);
        if !v.is_nullish() {
            let f = vm.get_v(&v, n::TO_LOCALE_STRING)?;
            let r = vm.call(&f, &v, &[])?;
            out.push(&vm.to_str(&r)?);
        }
    }
    Ok(Value::Str(out.finish()))
}

fn fold(vm: &mut Vm, a: Args, back: bool) -> Res<Value> {
    let (o, t, len) = valid(vm, a, "reduce")?;
    let f = vm.arg(a, 0);
    vm.need_fn(&f)?;
    let mut sum = (a.n > 1).then(|| vm.arg(a, 1));
    for n in 0..len {
        vm.tick(1)?;
        let i = if back { len - 1 - n } else { n };
        let v = read(vm, &t, i);
        sum = Some(match sum {
            None => v,
            Some(s) => vm.call(&f, &Value::Undefined, &[s, v, i.into(), Value::Obj(o)])?,
        });
    }
    match sum {
        Some(v) => Ok(v),
        None => vm.type_error("Reduce of empty array with no initial value"),
    }
}

fn reversed(vm: &Vm, t: &Typed) -> Vec<u8> {
    let all = vm.typed_bytes(t);
    all.rchunks_exact(t.elem.size())
        .flatten()
        .copied()
        .collect()
}

fn reverse(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, t, _) = valid(vm, a, "reverse")?;
    let all = reversed(vm, &t);
    vm.typed_put_bytes(&t, 0, &all);
    Ok(Value::Obj(o))
}

fn to_reversed(vm: &mut Vm, a: Args) -> Res<Value> {
    let (_, t, len) = valid(vm, a, "toReversed")?;
    let o = vm.new_typed(t.elem, len)?;
    let to = vm.typed(&Value::Obj(o)).unwrap_or(t);
    let all = reversed(vm, &t);
    vm.typed_put_bytes(&to, 0, &all);
    Ok(Value::Obj(o))
}

fn set(vm: &mut Vm, a: Args) -> Res<Value> {
    let (_, t) = this_typed(vm, a, "set")?;
    let (v, y) = (vm.arg(a, 0), vm.arg(a, 1));
    let at = vm.to_integer(&y)?;
    if at < 0.0 {
        return vm.range_error("offset is out of bounds");
    }
    let Some(len) = vm.typed_len(&t) else {
        return detached(vm);
    };
    if let Some(from) = vm.typed(&v) {
        let Some(count) = vm.typed_len(&from) else {
            return detached(vm);
        };
        if from.elem.is_big() != t.elem.is_big() {
            return vm.type_error("Cannot mix BigInt and other types, use explicit conversions");
        }
        if count as f64 + at > len as f64 {
            return vm.range_error("offset is out of bounds");
        }
        vm.tick(count as u32 / 16)?;
        copy_elems(vm, &from, 0, &t, at as usize, count);
        return Ok(Value::Undefined);
    }
    let o = vm.to_object(&v)?;
    let count = vm.length_of(o)?;
    if count as f64 + at > len as f64 {
        return vm.range_error("offset is out of bounds");
    }
    for i in 0..count {
        vm.tick(1)?;
        let k = vm.key_num(i as f64);
        let v = vm.get(o, k)?;
        vm.typed_set(&t, Key::Idx((at as usize + i) as u32), v)?;
    }
    Ok(Value::Undefined)
}

fn slice(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, t, len) = valid(vm, a, "slice")?;
    let l = len as f64;
    let (x, y) = (vm.arg(a, 0), vm.arg(a, 1));
    let from = place(vm, &x, l, 0.0)?;
    let to = place(vm, &y, l, l)?;
    let count = (to - from).max(0.0);
    let (new, u) = species(vm, o, &t, &[Value::Num(count)])?;
    if count > 0.0 {
        let Some(now) = vm.typed_len(&t) else {
            return detached(vm);
        };
        let from = from as usize;
        let end = (to as usize).min(now);
        if from < end {
            if u.elem == t.elem {
                // Byte by byte, as both may share a buffer.
                let size = t.elem.size();
                let room = vm.typed_len(&u).unwrap_or(0);
                let count = (end - from).min(room);
                let (mut i, mut j) = (t.offset + from * size, u.offset);
                for _ in 0..count * size {
                    let b = vm.buffer(t.buffer).and_then(|b| b.data.get(i)).copied();
                    if let (Some(b), Some(to)) = (b, vm.buffer_mut(u.buffer)) {
                        if let Some(x) = to.data.get_mut(j) {
                            *x = b;
                        }
                    }
                    i += 1;
                    j += 1;
                }
            } else {
                for i in 0..end - from {
                    let v = read(vm, &t, from + i);
                    vm.typed_set(&u, Key::Idx(i as u32), v)?;
                }
            }
        }
    }
    Ok(Value::Obj(new))
}

fn subarray(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, t) = this_typed(vm, a, "subarray")?;
    let len = vm.typed_len(&t).unwrap_or(0) as f64;
    let (x, y) = (vm.arg(a, 0), vm.arg(a, 1));
    let from = place(vm, &x, len, 0.0)?;
    let mut args = Vec::new();
    let track = t.length.is_none() && y.is_undefined();
    let to = place(vm, &y, len, len)?;
    let offset = t.offset + from as usize * t.elem.size();
    args.extend([Value::Obj(t.buffer), offset.into()]);
    if !track {
        args.push(Value::Num((to - from).max(0.0)));
    }
    let usual = vm.typed_classes[t.elem as usize];
    let c = vm.species(o, usual)?;
    let (new, u) = made(vm, c, &args)?;
    if u.elem.is_big() != t.elem.is_big() {
        return vm.type_error("Content types of source and target typed arrays are different");
    }
    Ok(Value::Obj(new))
}

fn sorted(vm: &mut Vm, t: &Typed, len: usize, f: &Value) -> Res<Vec<Value>> {
    let mut all: Vec<Value> = (0..len).map(|i| read(vm, t, i)).collect();
    vm.tick(len as u32 / 4)?;
    if !f.is_undefined() {
        let cmp = f.clone();
        return super::array::sorted(vm, all, &cmp, true);
    }
    all.sort_by(|a, b| match (a, b) {
        (Value::Num(a), Value::Num(b)) => {
            if a.is_nan() || b.is_nan() {
                return a.is_nan().cmp(&b.is_nan());
            }
            a.total_cmp(b)
        }
        (Value::Big(a), Value::Big(b)) => a.compare(b),
        _ => std::cmp::Ordering::Equal,
    });
    Ok(all)
}

fn comparer(vm: &mut Vm, a: Args) -> Res<Value> {
    let f = vm.arg(a, 0);
    if !f.is_undefined() && !vm.callable(&f) {
        return vm.type_error("The comparison function must be either a function or undefined");
    }
    Ok(f)
}

fn sort(vm: &mut Vm, a: Args) -> Res<Value> {
    let f = comparer(vm, a)?;
    let (o, t, len) = valid(vm, a, "sort")?;
    let all = sorted(vm, &t, len, &f)?;
    let now = vm.typed_len(&t).unwrap_or(0);
    for (i, v) in all.iter().enumerate().take(now) {
        vm.typed_write(&t, i, v);
    }
    Ok(Value::Obj(o))
}

fn to_sorted(vm: &mut Vm, a: Args) -> Res<Value> {
    let f = comparer(vm, a)?;
    let (_, t, len) = valid(vm, a, "toSorted")?;
    let o = vm.new_typed(t.elem, len)?;
    let to = vm.typed(&Value::Obj(o)).unwrap_or(t);
    let all = sorted(vm, &t, len, &f)?;
    for (i, v) in all.iter().enumerate() {
        vm.typed_write(&to, i, v);
    }
    Ok(Value::Obj(o))
}

fn with(vm: &mut Vm, a: Args) -> Res<Value> {
    let (_, t, len) = valid(vm, a, "with")?;
    let (x, v) = (vm.arg(a, 0), vm.arg(a, 1));
    let mut i = vm.to_integer(&x)?;
    if i < 0.0 {
        i += len as f64;
    }
    let v = vm.elem_value(t.elem, &v)?;
    let now = vm.typed_len(&t).unwrap_or(0) as f64;
    if i < 0.0 || i >= now {
        return vm.range_error("Invalid typed array index");
    }
    let o = vm.new_typed(t.elem, len)?;
    let to = vm.typed(&Value::Obj(o)).unwrap_or(t);
    for k in 0..len {
        let e = if k as f64 == i {
            v.clone()
        } else {
            read(vm, &t, k)
        };
        let e = vm.elem_value(t.elem, &e)?;
        vm.typed_write(&to, k, &e);
    }
    Ok(Value::Obj(o))
}

// ---- base64 and hex ----

fn this_bytes(vm: &mut Vm, a: Args, name: &str) -> Res<(ObjId, Typed)> {
    match this_typed(vm, a, name)? {
        (o, t) if t.elem == Elem::U8 => Ok((o, t)),
        _ => vm.wrong_this(a, &format!("Uint8Array.prototype.{name}")),
    }
}

/// Text options such as `alphabet`, which must be one of a few.
fn choice(vm: &mut Vm, o: &Value, name: &str, all: &[&str]) -> Res<usize> {
    let Value::Obj(o) = o else {
        if o.is_undefined() {
            return Ok(0);
        }
        return vm.type_error("options must be an object");
    };
    let v = vm.get_str(*o, name)?;
    if v.is_undefined() {
        return Ok(0);
    }
    if let Value::Str(s) = &v {
        if let Some(i) = all.iter().position(|x| s.eq_str(x)) {
            return Ok(i);
        }
    }
    vm.type_error(&format!("Invalid value for the option '{name}'"))
}

fn text_arg(vm: &mut Vm, a: Args) -> Res<JsStr> {
    match vm.arg(a, 0) {
        Value::Str(s) => Ok(s),
        _ => vm.type_error("The input must be a string"),
    }
}

struct Decoded {
    bytes: Vec<u8>,
    read: usize,
    bad: bool,
}

fn base64(s: &JsStr, url: bool, last: usize, most: usize) -> Decoded {
    let u = s.units();
    let mut d = Decoded {
        bytes: Vec::new(),
        read: 0,
        bad: false,
    };
    if most == 0 {
        return d;
    }
    let skip = |mut i: usize| {
        while matches!(u.get(i), Some(9 | 10 | 12 | 13 | 32)) {
            i += 1;
        }
        i
    };
    let mut chunk = Vec::new();
    let mut i = 0;
    let flush = |chunk: &[u8], strict: bool| -> Option<Vec<u8>> {
        let v = chunk.iter().fold(0u32, |v, c| v << 6 | *c as u32);
        Some(match chunk.len() {
            4 => vec![(v >> 16) as u8, (v >> 8) as u8, v as u8],
            3 if !strict || v & 3 == 0 => vec![(v >> 10) as u8, (v >> 2) as u8],
            2 if !strict || v & 15 == 0 => vec![(v >> 4) as u8],
            _ => return None,
        })
    };
    loop {
        i = skip(i);
        if i >= u.len() {
            if !chunk.is_empty() {
                // loose, strict, stop-before-partial
                match last {
                    2 => return d,
                    1 => {
                        d.bad = true;
                        return d;
                    }
                    _ => {}
                }
                match flush(&chunk, false) {
                    Some(b) => d.bytes.extend(b),
                    None => {
                        d.bad = true;
                        return d;
                    }
                }
            }
            d.read = u.len();
            return d;
        }
        let c = u[i];
        i += 1;
        if c == b'=' as u16 {
            if chunk.len() < 2 {
                d.bad = true;
                return d;
            }
            i = skip(i);
            if chunk.len() == 2 {
                if i >= u.len() {
                    d.bad = last != 2;
                    return d;
                }
                if u[i] == b'=' as u16 {
                    i = skip(i + 1);
                } else {
                    d.bad = true;
                    return d;
                }
            }
            if i < u.len() {
                d.bad = true;
                return d;
            }
            match flush(&chunk, last == 1) {
                Some(b) => {
                    d.bytes.extend(b);
                    d.read = u.len();
                }
                None => d.bad = true,
            }
            return d;
        }
        let v = match c as u8 {
            _ if c > 127 => None,
            c @ b'A'..=b'Z' => Some(c - b'A'),
            c @ b'a'..=b'z' => Some(c - b'a' + 26),
            c @ b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' if !url => Some(62),
            b'/' if !url => Some(63),
            b'-' if url => Some(62),
            b'_' if url => Some(63),
            _ => None,
        };
        let Some(v) = v else {
            d.bad = true;
            return d;
        };
        let left = most - d.bytes.len();
        if (left == 1 && chunk.len() == 2) || (left == 2 && chunk.len() == 3) {
            return d;
        }
        chunk.push(v);
        if chunk.len() == 4 {
            d.bytes.extend(flush(&chunk, false).unwrap_or_default());
            chunk.clear();
            d.read = i;
            if d.bytes.len() >= most {
                return d;
            }
        }
    }
}

fn hex(s: &JsStr, most: usize) -> Decoded {
    let u = s.units();
    let mut d = Decoded {
        bytes: Vec::new(),
        read: 0,
        bad: u.len() % 2 != 0,
    };
    if d.bad {
        return d;
    }
    while d.read < u.len() && d.bytes.len() < most {
        let digit = |i: usize| char::from_u32(u[i] as u32).and_then(|c| c.to_digit(16));
        let (Some(a), Some(b)) = (digit(d.read), digit(d.read + 1)) else {
            d.bad = true;
            return d;
        };
        d.bytes.push((a * 16 + b) as u8);
        d.read += 2;
    }
    d
}

fn decoded_base64(vm: &mut Vm, a: Args, most: impl FnOnce(&mut Vm) -> Res<usize>) -> Res<Decoded> {
    let s = text_arg(vm, a)?;
    let o = vm.arg(a, 1);
    let url = choice(vm, &o, "alphabet", &["base64", "base64url"])? == 1;
    let kinds = ["loose", "strict", "stop-before-partial"];
    let last = choice(vm, &o, "lastChunkHandling", &kinds)?;
    let most = most(vm)?;
    vm.tick(s.len() as u32 / 16)?;
    Ok(base64(&s, url, last, most))
}

fn new_bytes(vm: &mut Vm, d: Decoded) -> Res<Value> {
    if d.bad {
        return vm.syntax_error("The string is not correctly encoded");
    }
    let o = vm.new_typed(Elem::U8, d.bytes.len())?;
    if let Some(t) = vm.typed(&Value::Obj(o)) {
        vm.typed_put_bytes(&t, 0, &d.bytes);
    }
    Ok(Value::Obj(o))
}

fn from_base64(vm: &mut Vm, a: Args) -> Res<Value> {
    let d = decoded_base64(vm, a, |_| Ok(usize::MAX))?;
    new_bytes(vm, d)
}
fn from_hex(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text_arg(vm, a)?;
    let d = hex(&s, usize::MAX);
    new_bytes(vm, d)
}

fn put_decoded(vm: &mut Vm, t: Typed, d: Decoded) -> Res<Value> {
    vm.typed_put_bytes(&t, 0, &d.bytes);
    if d.bad {
        return vm.syntax_error("The string is not correctly encoded");
    }
    let o = vm.new_object();
    let k = vm.atom("read");
    vm.def(o, k, d.read, WEC);
    let k = vm.atom("written");
    vm.def(o, k, d.bytes.len(), WEC);
    Ok(Value::Obj(o))
}

fn set_base64(vm: &mut Vm, a: Args) -> Res<Value> {
    let (_, t) = this_bytes(vm, a, "setFromBase64")?;
    let d = decoded_base64(vm, a, |vm| match vm.typed_len(&t) {
        Some(l) => Ok(l),
        None => detached(vm),
    })?;
    put_decoded(vm, t, d)
}
fn set_hex(vm: &mut Vm, a: Args) -> Res<Value> {
    let (_, t) = this_bytes(vm, a, "setFromHex")?;
    let s = text_arg(vm, a)?;
    let Some(len) = vm.typed_len(&t) else {
        return detached(vm);
    };
    let d = hex(&s, len);
    put_decoded(vm, t, d)
}

fn to_base64(vm: &mut Vm, a: Args) -> Res<Value> {
    let (_, t) = this_bytes(vm, a, "toBase64")?;
    let o = vm.arg(a, 0);
    let url = choice(vm, &o, "alphabet", &["base64", "base64url"])? == 1;
    let bare = match o {
        Value::Obj(o) => vm.get_str(o, "omitPadding")?.truthy(),
        _ => false,
    };
    if vm.typed_len(&t).is_none() {
        return detached(vm);
    }
    let set: &[u8; 64] = if url {
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
    } else {
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
    };
    let mut out = Vec::new();
    for c in vm.typed_bytes(&t).chunks(3) {
        let v = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(set[(v >> (18 - 6 * i) & 63) as usize]);
            } else if !bare {
                out.push(b'=');
            }
        }
    }
    Ok(Value::Str(JsStr::from_latin1(out)))
}

fn to_hex(vm: &mut Vm, a: Args) -> Res<Value> {
    let (_, t) = this_bytes(vm, a, "toHex")?;
    if vm.typed_len(&t).is_none() {
        return detached(vm);
    }
    let digits = b"0123456789abcdef";
    let b = vm.typed_bytes(&t).iter();
    let out = b
        .flat_map(|b| [digits[(b >> 4) as usize], digits[(b & 15) as usize]])
        .collect();
    Ok(Value::Str(JsStr::from_latin1(out)))
}

// ---- DataView ----

fn view_class(vm: &mut Vm) {
    vm.add_class("DataView", 1, new_view, P::DataView);
    let p = vm.heap.proto(P::DataView);
    vm.add_tag(p, "DataView");
    vm.add_getter(p, n::BUFFER, "buffer", |vm, a| {
        Ok(Value::Obj(this_view(vm, a, "buffer")?.buffer))
    });
    vm.add_getter(p, n::BYTE_LENGTH, "byteLength", |vm, a| {
        let t = this_view(vm, a, "byteLength")?;
        Ok(vm.typed_len(&t).unwrap_or(0).into())
    });
    vm.add_getter(p, n::BYTE_OFFSET, "byteOffset", |vm, a| {
        let t = this_view(vm, a, "byteOffset")?;
        Ok(vm.typed_len(&t).map_or(0, |_| t.offset).into())
    });
    for (e, name) in [
        (Elem::I8, "Int8"),
        (Elem::U8, "Uint8"),
        (Elem::I16, "Int16"),
        (Elem::U16, "Uint16"),
        (Elem::I32, "Int32"),
        (Elem::U32, "Uint32"),
        (Elem::F16, "Float16"),
        (Elem::F32, "Float32"),
        (Elem::F64, "Float64"),
        (Elem::I64, "BigInt64"),
        (Elem::U64, "BigUint64"),
    ] {
        let data = vec![Value::Num(e as u8 as f64)];
        let a = vm.atom(&format!("get{name}"));
        let f = vm.native(a, 1, view_get, data.clone());
        vm.def(p, a, f, WC);
        let a = vm.atom(&format!("set{name}"));
        let f = vm.native(a, 2, view_set, data);
        vm.def(p, a, f, WC);
    }
}

fn new_view(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        return vm.needs_new("DataView");
    }
    let buffer = match vm.arg(a, 0) {
        Value::Obj(o) if vm.buffer(o).is_some() => o,
        _ => return vm.type_error("First argument to DataView constructor must be an ArrayBuffer"),
    };
    let (x, y) = (vm.arg(a, 1), vm.arg(a, 2));
    let offset = vm.to_index(&x)?;
    let sizes = |vm: &Vm| {
        vm.buffer(buffer)
            .map_or((true, 0, None), |b| (b.detached, b.data.len(), b.max))
    };
    let (gone, size, max) = sizes(vm);
    if gone {
        return detached(vm);
    }
    if offset > size {
        return vm.range_error(&format!(
            "Start offset {offset} is outside the bounds of the buffer"
        ));
    }
    let length = if y.is_undefined() {
        max.is_none().then(|| size - offset)
    } else {
        let l = vm.to_index(&y)?;
        if offset + l > size {
            return vm.range_error(&format!("Invalid DataView length {l}"));
        }
        Some(l)
    };
    let p = vm.new_proto(a, P::DataView)?;
    let (gone, size, _) = sizes(vm);
    if gone {
        return detached(vm);
    }
    if offset + length.unwrap_or(0) > size {
        return vm.range_error("Invalid DataView length");
    }
    let t = Typed {
        buffer,
        elem: Elem::U8,
        offset,
        length,
    };
    Ok(Value::Obj(vm.alloc(Some(p), Kind::View(Box::new(t)))))
}

fn this_view(vm: &mut Vm, a: Args, name: &str) -> Res<Typed> {
    if let Value::Obj(o) = vm.this(a) {
        if let Kind::View(t) = &vm.heap.obj(o).kind {
            return Ok(**t);
        }
    }
    vm.wrong_this(a, &format!("DataView.prototype.{name}"))
}

fn view_place(vm: &mut Vm, t: &Typed, at: usize, size: usize) -> Res<usize> {
    let Some(len) = vm.typed_len(t) else {
        return detached(vm);
    };
    if at.checked_add(size).is_none_or(|e| e > len) {
        return vm.range_error("Offset is outside the bounds of the DataView");
    }
    Ok(t.offset + at)
}

fn view_get(vm: &mut Vm, a: Args) -> Res<Value> {
    let e = Elem::ALL[vm.data(a, 0).num().unwrap_or(0.0) as usize];
    let t = this_view(vm, a, "get")?;
    let v = vm.arg(a, 0);
    let at = vm.to_index(&v)?;
    let little = vm.arg(a, 1).truthy();
    let size = e.size();
    let at = view_place(vm, &t, at, size)?;
    let mut b = [0; 8];
    if let Some(x) = vm.buffer(t.buffer) {
        b[..size].copy_from_slice(&x.data[at..at + size]);
    }
    if !little {
        b[..size].reverse();
    }
    Ok(read_elem(&b[..size], e))
}

fn view_set(vm: &mut Vm, a: Args) -> Res<Value> {
    let e = Elem::ALL[vm.data(a, 0).num().unwrap_or(0.0) as usize];
    let t = this_view(vm, a, "set")?;
    let (x, v) = (vm.arg(a, 0), vm.arg(a, 1));
    let at = vm.to_index(&x)?;
    let v = vm.elem_value(e, &v)?;
    let little = vm.arg(a, 2).truthy();
    let size = e.size();
    let at = view_place(vm, &t, at, size)?;
    let mut b = elem_bytes(&v, e);
    if !little {
        b[..size].reverse();
    }
    if let Some(x) = vm.buffer_mut(t.buffer) {
        x.data[at..at + size].copy_from_slice(&b[..size]);
    }
    Ok(Value::Undefined)
}

// ---- Atomics ----

fn atomics(vm: &mut Vm) {
    let o = vm.new_object();
    let g = vm.global;
    let k = vm.atom("Atomics");
    vm.def(g, k, o, WC);
    vm.add_tag(o, "Atomics");
    for (i, name) in ["add", "and", "exchange", "or", "sub", "xor"]
        .into_iter()
        .enumerate()
    {
        let k = vm.atom(name);
        let f = vm.native(k, 3, atomic_change, vec![i.into()]);
        vm.def(o, k, f, WC);
    }
    vm.add_fns(
        o,
        &[
            ("compareExchange", 4, atomic_compare),
            ("isLockFree", 1, |vm, a| {
                let v = vm.arg(a, 0);
                let n = vm.to_integer(&v)?;
                Ok([1.0, 2.0, 4.0, 8.0].contains(&n).into())
            }),
            ("load", 2, |vm, a| {
                let (t, i) = atomic_place(vm, a, false)?;
                still_there(vm, &t, i)?;
                Ok(read(vm, &t, i))
            }),
            ("notify", 3, |vm, a| {
                atomic_place(vm, a, true)?;
                let v = vm.arg(a, 2);
                if !v.is_undefined() {
                    vm.to_integer(&v)?;
                }
                Ok(0.into())
            }),
            ("pause", 0, |vm, a| match vm.arg(a, 0) {
                Value::Undefined => Ok(Value::Undefined),
                Value::Num(x) if x.is_finite() && x.fract() == 0.0 => Ok(Value::Undefined),
                _ => vm.type_error("Atomics.pause: the argument must be a whole number"),
            }),
            ("store", 3, |vm, a| {
                let (t, i) = atomic_place(vm, a, false)?;
                let v = vm.arg(a, 2);
                let v = if t.elem.is_big() {
                    Value::Big(vm.to_bigint(&v)?)
                } else {
                    Value::Num(vm.to_integer(&v)?)
                };
                still_there(vm, &t, i)?;
                vm.typed_write(&t, i, &v);
                Ok(v)
            }),
            ("wait", 4, |vm, a| {
                let v = vm.arg(a, 0);
                if let Some(t) = vm.typed(&v) {
                    let waits = matches!(t.elem, Elem::I32 | Elem::I64);
                    let shared = vm.buffer(t.buffer).is_some_and(|b| b.shared);
                    if waits && !shared {
                        return vm.type_error("Atomics.wait needs a shared buffer");
                    }
                }
                let (t, _) = atomic_place(vm, a, true)?;
                let (v, ms) = (vm.arg(a, 2), vm.arg(a, 3));
                vm.elem_value(t.elem, &v)?;
                vm.to_number(&ms)?;
                vm.type_error("Atomics.wait cannot be called in this context")
            }),
        ],
    );
}

fn atomic_place(vm: &mut Vm, a: Args, waits: bool) -> Res<(Typed, usize)> {
    let v = vm.arg(a, 0);
    let (_, t, len) = check(vm, &v)?;
    let ok = if waits {
        matches!(t.elem, Elem::I32 | Elem::I64)
    } else {
        !matches!(t.elem, Elem::U8C | Elem::F16 | Elem::F32 | Elem::F64)
    };
    if !ok {
        return vm.type_error("[object Array] is not an integer typed array");
    }
    let i = vm.arg(a, 1);
    let i = vm.to_index(&i)?;
    if i >= len {
        return vm.range_error("Invalid atomic access index");
    }
    Ok((t, i))
}

/// Conversions may have made the buffer shorter.
fn still_there(vm: &mut Vm, t: &Typed, i: usize) -> Res<()> {
    match vm.typed_len(t) {
        None => detached(vm),
        Some(len) if i >= len => vm.range_error("Invalid atomic access index"),
        _ => Ok(()),
    }
}

fn atomic_change(vm: &mut Vm, a: Args) -> Res<Value> {
    let (t, i) = atomic_place(vm, a, false)?;
    let v = vm.arg(a, 2);
    let v = if t.elem.is_big() {
        Value::Big(vm.to_bigint(&v)?)
    } else {
        Value::Num(vm.to_integer(&v)?)
    };
    still_there(vm, &t, i)?;
    let old = vm.typed_read(&t, i);
    let bits = |v: &Value| u64::from_le_bytes(elem_bytes(v, t.elem));
    let (x, y) = (bits(&old), bits(&v));
    let new = match vm.data(a, 0).num().unwrap_or(0.0) as u8 {
        0 => x.wrapping_add(y),
        1 => x & y,
        2 => y,
        3 => x | y,
        4 => x.wrapping_sub(y),
        _ => x ^ y,
    };
    let size = t.elem.size();
    vm.typed_put_bytes(&t, i * size, &new.to_le_bytes()[..size]);
    Ok(old)
}

fn atomic_compare(vm: &mut Vm, a: Args) -> Res<Value> {
    let (t, i) = atomic_place(vm, a, false)?;
    let (x, y) = (vm.arg(a, 2), vm.arg(a, 3));
    let convert = |vm: &mut Vm, v: &Value| -> Res<Value> {
        Ok(if t.elem.is_big() {
            Value::Big(vm.to_bigint(v)?)
        } else {
            Value::Num(vm.to_integer(v)?)
        })
    };
    let x = convert(vm, &x)?;
    let y = convert(vm, &y)?;
    still_there(vm, &t, i)?;
    let old = read(vm, &t, i);
    let size = t.elem.size();
    if elem_bytes(&old, t.elem)[..size] == elem_bytes(&x, t.elem)[..size] {
        vm.typed_write(&t, i, &y);
    }
    Ok(old)
}
