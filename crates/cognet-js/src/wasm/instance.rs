//! Instances of modules and what they consist of, and how values get from
//! JavaScript to WebAssembly and back.

use super::code::PLAIN;
use super::module::*;
use super::num::Trap;
use super::types::FuncType;
use super::*;
use crate::bigint::BigInt;
use crate::heap::*;
use crate::value::Value;
use crate::vm::*;

/// What was given for an import.
#[derive(Clone, Debug)]
pub enum Found {
    /// An object of the engine's: a function, memory, table, global or tag.
    Object(ObjId),
    Js(Value),
}

/// The most bytes a memory may have here.
pub const MOST_BYTES: usize = 4 << 30;

impl Vm {
    pub fn wasm(&self, o: ObjId) -> Option<&WasmObj> {
        match &self.heap.obj(o).kind {
            Kind::Wasm(w) => Some(w),
            _ => None,
        }
    }
    pub fn wasm_mut(&mut self, o: ObjId) -> Option<&mut WasmObj> {
        match &mut self.heap.obj_mut(o).kind {
            Kind::Wasm(w) => Some(w),
            _ => None,
        }
    }

    /// An object that programs see only through the interface, or as
    /// something without properties.
    pub(super) fn wasm_object(&mut self, w: WasmObj) -> ObjId {
        self.heap.bytes += w.weight();
        let flags = match w {
            WasmObj::Struct(..) | WasmObj::Array(..) => flag::FIXED | flag::EXOTIC,
            _ => flag::FIXED,
        };
        let o = self.alloc(None, Kind::Wasm(Box::new(w)));
        self.heap.obj_mut(o).flags |= flags;
        o
    }

    pub fn wasm_trap<T>(&mut self, t: Trap) -> Res<T> {
        let e = self.make_error(P::RuntimeError, t.message());
        self.wasm.trap = e.obj();
        Err(Halt::Throw(e))
    }

    // ---- values ----

    pub fn wasm_to_js(&mut self, ty: Ty, bits: u64) -> Value {
        match ty {
            Ty::I32 => Value::Num(bits as i32 as f64),
            Ty::I64 => Value::Big(Rc::new(BigInt::from_i64(bits as i64))),
            Ty::F32 => Value::Num(f32::from_bits(bits as u32) as f64),
            Ty::F64 => Value::Num(f64::from_bits(bits)),
            _ => self.ref_to_js(bits),
        }
    }

    pub fn ref_to_js(&mut self, bits: u64) -> Value {
        if let Some(v) = refs::as_i31(bits) {
            return Value::Num((((v << 1) as i32) >> 1) as f64);
        }
        let Some(o) = refs::as_object(bits) else {
            return Value::Null;
        };
        match self.wasm(o) {
            Some(WasmObj::Outside(v)) => v.clone(),
            Some(WasmObj::Func(_)) => Value::Obj(self.js_function(o)),
            _ => Value::Obj(o),
        }
    }

    /// Any value as a reference.
    pub fn js_to_ref(&mut self, v: &Value) -> u64 {
        match v {
            Value::Null => refs::NULL,
            Value::Num(x)
                if x.trunc() == *x
                    && (-1073741824.0..1073741824.0).contains(x)
                    && !(*x == 0.0 && x.is_sign_negative()) =>
            {
                refs::i31(*x as i32 as u32)
            }
            Value::Obj(o) => refs::object(*o),
            Value::Undefined => {
                if let Some(o) = self.wasm.undefined {
                    return refs::object(o);
                }
                let o = self.wasm_object(WasmObj::Outside(Value::Undefined));
                self.wasm.undefined = Some(o);
                refs::object(o)
            }
            v => refs::object(self.wasm_object(WasmObj::Outside(v.clone()))),
        }
    }

    /// The function object behind what JavaScript sees.
    pub fn exported(&self, v: &Value) -> Option<ObjId> {
        let Kind::Native(x) = &self.heap.obj(v.obj()?).kind else {
            return None;
        };
        if !std::ptr::fn_addr_eq(x.f, call_export as NativeFn) {
            return None;
        }
        x.data.first()?.obj()
    }

    pub fn js_to_wasm(&mut self, v: &Value, ty: Ty) -> Res<u64> {
        Ok(match ty {
            Ty::I32 => match v {
                Value::Num(x) => crate::conv::to_int32(*x) as u32 as u64,
                v => crate::conv::to_int32(self.to_number(v)?) as u32 as u64,
            },
            Ty::I64 => {
                let b = self.to_bigint(v)?;
                b.to_u64()
            }
            Ty::F32 => (self.to_number(v)? as f32).to_bits() as u64,
            Ty::F64 => self.to_number(v)?.to_bits(),
            Ty::V128 | Ty::Bottom => {
                return self.type_error("type incompatibility when transforming from/to JS")
            }
            Ty::Ref(r) => return self.js_to_typed_ref(v, r),
        })
    }

    fn js_to_typed_ref(&mut self, v: &Value, ty: Ref) -> Res<u64> {
        let wrong = |vm: &mut Vm| {
            let t = vm.wasm.types.show(Ty::Ref(ty));
            vm.type_error(&format!(
                "type incompatibility when transforming from/to JS: not a {t}"
            ))
        };
        if matches!(v, Value::Null) {
            return if ty.null { Ok(refs::NULL) } else { wrong(self) };
        }
        let bits = match self.wasm.types.top(ty.heap) {
            HeapType::Exn => return wrong(self),
            HeapType::Func => match self.exported(v) {
                Some(f) => refs::object(f),
                None => return wrong(self),
            },
            _ => self.js_to_ref(v),
        };
        if self.ref_is(bits, ty.heap) {
            Ok(bits)
        } else {
            wrong(self)
        }
    }

    /// Whether what a reference (that isn't null) refers to is of a type.
    pub fn ref_is(&self, bits: u64, h: HeapType) -> bool {
        if refs::as_i31(bits).is_some() {
            return matches!(
                h,
                HeapType::Any | HeapType::Eq | HeapType::I31 | HeapType::Extern
            );
        }
        let Some(o) = refs::as_object(bits) else {
            return false;
        };
        let below = |ty: &u32| matches!(h, HeapType::Type(t) if self.wasm.types.below(*ty, t));
        match self.wasm(o) {
            Some(WasmObj::Struct(t, _)) => {
                matches!(
                    h,
                    HeapType::Struct | HeapType::Eq | HeapType::Any | HeapType::Extern
                ) || below(t)
            }
            Some(WasmObj::Array(t, _)) => {
                matches!(
                    h,
                    HeapType::Array | HeapType::Eq | HeapType::Any | HeapType::Extern
                ) || below(t)
            }
            Some(WasmObj::Func(f)) => h == HeapType::Func || below(&f.sig),
            Some(WasmObj::Exn(_)) => matches!(h, HeapType::Exn | HeapType::Any | HeapType::Extern),
            _ => matches!(h, HeapType::Any | HeapType::Extern),
        }
    }

    /// The same for a type in an instruction.
    pub(super) fn ref_test(&self, bits: u64, null: bool, code: u32) -> bool {
        if bits == refs::NULL {
            return null;
        }
        use HeapType::*;
        let h = if code & PLAIN == 0 {
            Type(code)
        } else {
            [
                Func, NoFunc, Extern, NoExtern, Any, Eq, I31, Struct, Array, None, Exn, NoExn,
            ][(code & !PLAIN) as usize]
        };
        self.ref_is(bits, h)
    }

    // ---- functions ----

    /// The function JavaScript sees for a function object.
    pub fn js_function(&mut self, f: ObjId) -> ObjId {
        let Some(WasmObj::Func(x)) = self.wasm(f) else {
            return f;
        };
        if let Some(js) = x.js.get() {
            return js;
        }
        let (sig, index) = match &x.what {
            Target::Own(_, i) => (x.sig, *i),
            _ => (x.sig, 0),
        };
        let params = self.wasm.types.as_func(sig).map_or(0, |t| t.params.len());
        let name = self.atom(&index.to_string());
        let js = self.native(name, params as u32, call_export, vec![Value::Obj(f)]);
        if let Some(WasmObj::Func(x)) = self.wasm(f) {
            x.js.set(Some(js));
        }
        js
    }

    /// A function object for a function of JavaScript's.
    pub fn func_for(&mut self, sig: u32, js: Value) -> ObjId {
        self.wasm_object(WasmObj::Func(super::Func {
            sig,
            what: Target::Js(js),
            js: Default::default(),
        }))
    }

    /// An object for a value that isn't one.
    pub fn outside(&mut self, v: Value) -> ObjId {
        self.wasm_object(WasmObj::Outside(v))
    }

    /// A function of an instance as an object.
    pub fn func_object(&mut self, inst: &Rc<Instance>, i: u32) -> ObjId {
        if let Some(f) = inst.funcs.borrow()[i as usize] {
            return f;
        }
        let f = self.wasm_object(WasmObj::Func(super::Func {
            sig: inst.module.func_types[i as usize],
            what: Target::Own(inst.clone(), i),
            js: Default::default(),
        }));
        inst.funcs.borrow_mut()[i as usize] = Some(f);
        f
    }

    /// What a table holds for a reference.
    pub fn element(&self, r: u64) -> Element {
        let null = Element { r, ..Element::NULL };
        let Some(WasmObj::Func(f)) = refs::as_object(r).and_then(|o| self.wasm(o)) else {
            return null;
        };
        match &f.what {
            Target::Own(i, n) => Element {
                r,
                sig: f.sig,
                inst: i.me.0,
                body: n - i.module.imported_funcs,
            },
            _ => Element { sig: f.sig, ..null },
        }
    }

    /// Call a function with its arguments in registers from `base` on; its
    /// results go to the same place.
    pub(super) fn wasm_invoke(&mut self, f: ObjId, base: usize) -> Res<()> {
        let Some(WasmObj::Func(x)) = self.wasm(f) else {
            return self.wasm_trap(Trap::NullCall);
        };
        let sig = x.sig;
        match x.what.clone() {
            Target::Own(inst, i) => self.wasm_run(&inst, i - inst.module.imported_funcs, base),
            Target::Builtin(b) => {
                let mut r = [0; 3];
                r.copy_from_slice(&self.wasm.stack[base..base + 3]);
                super::strings::run(self, b, &mut r)?;
                self.wasm.stack[base] = r[0];
                Ok(())
            }
            Target::Js(js) => {
                let t = self.wasm.types.as_func(sig).expect("a function").clone();
                if t.params.contains(&Ty::V128) || t.results.contains(&Ty::V128) {
                    return self.type_error("type incompatibility when transforming from/to JS");
                }
                let mark = self.temps.len();
                let r = self.call_js(&js, &t, base);
                self.temps.truncate(mark);
                r
            }
        }
    }

    fn call_js(&mut self, js: &Value, t: &FuncType, base: usize) -> Res<()> {
        let mut args = Vec::with_capacity(t.params.len());
        for (i, ty) in t.params.iter().enumerate() {
            let v = self.wasm_to_js(*ty, self.wasm.stack[base + i]);
            self.keep(&v);
            args.push(v);
        }
        let r = self.call(js, &Value::Undefined, &args)?;
        match t.results.len() {
            0 => {}
            1 => {
                let v = self.js_to_wasm(&r, t.results[0])?;
                self.wasm.stack[base] = v;
            }
            count => {
                let mut all = Vec::new();
                self.iterate(&r, |vm, v| {
                    vm.keep(&v);
                    all.push(v);
                    Ok(())
                })?;
                if all.len() != count {
                    return self.type_error("multi-return length mismatch");
                }
                for (i, v) in all.iter().enumerate() {
                    let v = self.js_to_wasm(v, t.results[i])?;
                    self.keep_ref(v);
                    self.wasm.stack[base + i] = v;
                }
            }
        }
        Ok(())
    }

    /// Keep a reference while a native function runs.
    pub(super) fn keep_ref(&mut self, bits: u64) {
        if let Some(o) = refs::as_object(bits) {
            self.guard(o);
        }
    }

    // ---- memories and tables ----

    pub fn new_memory(&mut self, l: &super::module::Limits) -> Res<ObjId> {
        let size = usize::try_from(l.min)
            .ok()
            .and_then(|n| n.checked_mul(PAGE));
        let Some(size) = size.filter(|n| *n <= MOST_BYTES) else {
            return self.range_error("WebAssembly.Memory(): could not allocate memory");
        };
        self.room_for(size)?;
        let buffer = self.memory_buffer(vec![0; size], l.shared);
        let m = Memory {
            buffer,
            max: l.max,
            wide: l.wide,
            shared: l.shared,
        };
        let o = self.wasm_object(WasmObj::Memory(m));
        self.heap.obj_mut(o).flags &= !flag::FIXED;
        let p = self.heap.proto(P::WasmMemory);
        self.heap.set_proto(o, Some(p));
        Ok(o)
    }

    fn memory_buffer(&mut self, data: Vec<u8>, shared: bool) -> ObjId {
        let p = if shared {
            P::SharedArrayBuffer
        } else {
            P::ArrayBuffer
        };
        let o = self.alloc_as(
            p,
            Kind::Buffer(Box::new(Buffer {
                data,
                shared,
                memory: true,
                ..Default::default()
            })),
        );
        if shared {
            self.heap.obj_mut(o).flags |= flag::FIXED;
        }
        o
    }

    pub fn memory_len(&self, m: ObjId) -> usize {
        match self.wasm(m) {
            Some(WasmObj::Memory(m)) => match &self.heap.obj(m.buffer).kind {
                Kind::Buffer(b) => b.data.len(),
                _ => 0,
            },
            _ => 0,
        }
    }

    /// Grow a memory by some pages. How many there were, or nothing if there
    /// isn't enough memory.
    pub fn grow_memory(&mut self, m: ObjId, by: u64) -> Res<Option<u64>> {
        let old = self.memory_len(m);
        let Some(WasmObj::Memory(x)) = self.wasm(m) else {
            return Ok(None);
        };
        let (buffer, shared, wide) = (x.buffer, x.shared, x.wide);
        let pages = (old / PAGE) as u64;
        let most = if wide { 1 << 48 } else { MOST_PAGES };
        let most = x.max.unwrap_or(most).min(most);
        let new = match pages.checked_add(by) {
            Some(n) if n <= most.min((MOST_BYTES / PAGE) as u64) => n as usize * PAGE,
            _ => return Ok(None),
        };
        if let Some((used, most)) = self.limits.memory {
            // The old bytes are there too while they are copied.
            if used().saturating_add(new) > most {
                return Ok(None);
            }
        }
        self.heap.bytes += new - old;
        let mut data = match self.buffer_mut(buffer) {
            Some(b) => std::mem::take(&mut b.data),
            None => Vec::new(),
        };
        if data.capacity() < new {
            // A little more, for programs that grow page by page.
            let more = (new - data.len()).max(data.len() / 4);
            if data.try_reserve_exact(more).is_err() {
                if let Some(b) = self.buffer_mut(buffer) {
                    b.data = data;
                }
                return Ok(None);
            }
        }
        data.resize(new, 0);
        if shared {
            if let Some(b) = self.buffer_mut(buffer) {
                b.data = data;
            }
            return Ok(Some(pages));
        }
        if let Some(b) = self.buffer_mut(buffer) {
            b.detached = true;
            b.max = b.max.map(|_| 0);
        }
        let b = self.memory_buffer(data, false);
        if let Some(WasmObj::Memory(x)) = self.wasm_mut(m) {
            x.buffer = b;
        }
        Ok(Some(pages))
    }

    pub fn new_table(&mut self, t: &TableType, with: u64) -> Res<ObjId> {
        if t.limits.min > MOST_ELEMENTS {
            return self.range_error("WebAssembly.Table(): could not allocate a table so large");
        }
        let len = t.limits.min as usize;
        self.room_for(len * std::mem::size_of::<Element>())?;
        let e = self.element(with);
        let x = RefTable {
            ty: t.ty,
            elems: vec![e; len],
            max: t.limits.max,
            wide: t.limits.wide,
        };
        let o = self.wasm_object(WasmObj::Table(x));
        self.heap.obj_mut(o).flags &= !flag::FIXED;
        let p = self.heap.proto(P::WasmTable);
        self.heap.set_proto(o, Some(p));
        Ok(o)
    }

    pub fn wasm_table(&self, t: ObjId) -> &RefTable {
        match self.wasm(t) {
            Some(WasmObj::Table(t)) => t,
            _ => unreachable!("not a table"),
        }
    }
    pub fn wasm_table_mut(&mut self, t: ObjId) -> &mut RefTable {
        match self.wasm_mut(t) {
            Some(WasmObj::Table(t)) => t,
            _ => unreachable!("not a table"),
        }
    }

    /// Grow a table. How long it was, or nothing if it can't.
    pub fn grow_table(&mut self, t: ObjId, by: u64, with: u64) -> Option<u64> {
        let e = self.element(with);
        let x = self.wasm_table_mut(t);
        let old = x.elems.len() as u64;
        let new = old.checked_add(by)?;
        if new > x.max.unwrap_or(MOST_ELEMENTS).min(MOST_ELEMENTS) {
            return None;
        }
        x.elems.resize(new as usize, e);
        self.heap.bytes += by as usize * std::mem::size_of::<Element>();
        Some(old)
    }

    pub fn new_global(&mut self, ty: Ty, mutable: bool, bits: [u64; 2]) -> ObjId {
        let o = self.wasm_object(WasmObj::Global(super::Global { ty, mutable, bits }));
        self.heap.obj_mut(o).flags &= !flag::FIXED;
        let p = self.heap.proto(P::WasmGlobal);
        self.heap.set_proto(o, Some(p));
        o
    }

    pub fn new_tag(&mut self, sig: u32) -> ObjId {
        let o = self.wasm_object(WasmObj::Tag(sig));
        self.heap.obj_mut(o).flags &= !flag::FIXED;
        let p = self.heap.proto(P::WasmTag);
        self.heap.set_proto(o, Some(p));
        o
    }

    pub fn new_exception(&mut self, tag: ObjId, values: Vec<u64>) -> ObjId {
        let o = self.wasm_object(WasmObj::Exn(Exn { tag, values }));
        self.heap.obj_mut(o).flags &= !flag::FIXED;
        let p = self.heap.proto(P::WasmException);
        self.heap.set_proto(o, Some(p));
        o
    }

    // ---- exceptions ----

    /// The tag of every value that JavaScript throws.
    pub fn js_tag(&mut self) -> ObjId {
        if let Some(t) = self.wasm.js_tag {
            return t;
        }
        let sig = self.wasm.types.func(&[Ty::EXTERN], &[]);
        let t = self.new_tag(sig);
        self.wasm.js_tag = Some(t);
        t
    }

    /// What was thrown, as WebAssembly's own exception.
    pub(super) fn as_exception(&mut self, v: &Value) -> ObjId {
        if let Value::Obj(o) = v {
            if matches!(self.wasm(*o), Some(WasmObj::Exn(_))) {
                return *o;
            }
        }
        let tag = self.js_tag();
        let bits = self.js_to_ref(v);
        self.new_exception(tag, vec![bits])
    }

    /// What JavaScript catches for an exception.
    pub(super) fn as_thrown(&mut self, e: ObjId) -> Value {
        if let Some(WasmObj::Exn(x)) = self.wasm(e) {
            if Some(x.tag) == self.wasm.js_tag {
                let bits = x.values[0];
                return self.ref_to_js(bits);
            }
        }
        Value::Obj(e)
    }

    // ---- making instances ----

    fn no_link<T>(&mut self, m: &Module, i: usize, what: &str) -> Res<T> {
        let x = &m.imports[i];
        let s = format!(
            "WebAssembly.Instance(): Import #{i} \"{}\" \"{}\": {what}",
            x.module, x.name
        );
        self.throw(P::LinkError, &s)
    }

    /// Whether something given for an import has the limits it needs.
    fn within(have: u64, max: Option<u64>, l: &super::module::Limits) -> bool {
        have >= l.min && (l.max.is_none() || max.is_some_and(|m| m <= l.max.unwrap_or(m)))
    }

    /// Make an instance from what was found for its imports.
    pub fn instantiate(&mut self, m: &Rc<Module>, found: Vec<Found>) -> Res<Rc<Instance>> {
        let me = self.wasm_object(WasmObj::Tag(0));
        let inst = Rc::new(Instance {
            me,
            module: m.clone(),
            funcs: RefCell::new(vec![None; m.func_types.len()]),
            tables: Default::default(),
            memories: Default::default(),
            tags: Default::default(),
            globals: RefCell::new(vec![0; m.own_globals as usize]),
            shared: Default::default(),
            elems: Default::default(),
            dropped: RefCell::new(vec![false; m.datas.len()]),
            shown: Default::default(),
        });
        self.heap.obj_mut(me).kind = Kind::Wasm(Box::new(WasmObj::Instance(inst.clone())));
        let (mut funcs, mut globals) = (0, 0);
        for (i, (x, f)) in m.imports.iter().zip(found).enumerate() {
            match x.ty {
                Extern::Func(sig) => {
                    self.import_func(m, &inst, i, funcs, sig, f)?;
                    funcs += 1;
                }
                Extern::Table(want) => {
                    let Found::Object(o) = f else {
                        return self.no_link(m, i, "table import requires a WebAssembly.Table");
                    };
                    let t = self.wasm_table(o);
                    let len = t.elems.len() as u64;
                    let fits = Self::within(len, t.max, &want.limits)
                        && t.wide == want.limits.wide
                        && self.wasm.types.is_ref(t.ty, want.ty)
                        && self.wasm.types.is_ref(want.ty, t.ty);
                    if !fits {
                        return self.no_link(m, i, "table import has an incompatible type or size");
                    }
                    inst.tables.borrow_mut().push(o);
                }
                Extern::Memory(want) => {
                    let Found::Object(o) = f else {
                        return self.no_link(
                            m,
                            i,
                            "memory import must be a WebAssembly.Memory object",
                        );
                    };
                    let pages = (self.memory_len(o) / PAGE) as u64;
                    let Some(WasmObj::Memory(x)) = self.wasm(o) else {
                        unreachable!("not a memory");
                    };
                    let same = x.wide == want.wide && x.shared == want.shared;
                    if !same || !Self::within(pages, x.max, &want) {
                        return self.no_link(
                            m,
                            i,
                            "memory import has an incompatible type or size",
                        );
                    }
                    inst.memories.borrow_mut().push(o);
                }
                Extern::Global(want) => {
                    let o = match f {
                        Found::Object(o) => o,
                        Found::Js(v) => self.import_value(m, i, want, &v)?,
                    };
                    let Some(WasmObj::Global(g)) = self.wasm(o) else {
                        unreachable!("not a global");
                    };
                    let (ty, bits) = (g.ty, g.bits);
                    let t = &self.wasm.types;
                    let fits = g.mutable == want.mutable
                        && t.is(ty, want.ty)
                        && (!want.mutable || t.is(want.ty, ty));
                    if !fits {
                        return self.no_link(
                            m,
                            i,
                            "imported global does not match the expected type",
                        );
                    }
                    self.place_global(&inst, globals, o, bits, want.ty);
                    if !want.mutable {
                        inst.shown.borrow_mut().push((globals as u32, o));
                    }
                    globals += 1;
                }
                Extern::Tag(sig) => {
                    let Found::Object(o) = f else {
                        return self.no_link(m, i, "tag import requires a WebAssembly.Tag");
                    };
                    if !matches!(self.wasm(o), Some(WasmObj::Tag(t)) if *t == sig) {
                        return self.no_link(m, i, "imported tag does not match the expected type");
                    }
                    inst.tags.borrow_mut().push(o);
                }
            }
        }
        for t in &m.tags[m.imported_tags as usize..] {
            let o = self.new_tag(*t);
            inst.tags.borrow_mut().push(o);
        }
        for l in &m.memories[m.imported_memories as usize..] {
            let o = self.new_memory(l)?;
            inst.memories.borrow_mut().push(o);
        }
        for (i, (g, init)) in m
            .globals
            .iter()
            .enumerate()
            .skip(m.imported_globals as usize)
        {
            let bits = self.initial(&inst, *init)?;
            let o = if m.places[i] & SHARED != 0 {
                self.keep_ref(bits[0]);
                self.new_global(g.ty, true, bits)
            } else {
                ObjId(u32::MAX)
            };
            self.place_global(&inst, i, o, bits, g.ty);
        }
        for (t, init) in &m.tables[m.imported_tables as usize..] {
            let with = match init {
                Some(i) => self.initial(&inst, *i)?[0],
                None => refs::NULL,
            };
            self.keep_ref(with);
            let o = self.new_table(t, with)?;
            inst.tables.borrow_mut().push(o);
        }
        for e in &m.elems {
            // Those that go into a table at once are computed then.
            let mut all = Vec::new();
            if !matches!(e.mode, Mode::Declared) {
                all.reserve_exact(e.items.len());
                for i in &e.items {
                    let v = self.initial(&inst, *i)?[0];
                    self.keep_ref(v);
                    all.push(v);
                }
            }
            inst.elems.borrow_mut().push(all.into());
        }
        for (i, e) in m.elems.iter().enumerate() {
            if let Mode::Active(t, at) = e.mode {
                let at = self.initial(&inst, at)?[0];
                self.table_init(&inst, t, i as u32, at, 0, e.items.len() as u64)?;
                inst.elems.borrow_mut()[i] = Rc::new([]);
            }
        }
        for (i, d) in m.datas.iter().enumerate() {
            if let Mode::Active(x, at) = d.mode {
                let at = self.initial(&inst, at)?[0];
                self.memory_init(&inst, x, i as u32, at, 0, d.len as u64)?;
                inst.dropped.borrow_mut()[i] = true;
            }
        }
        if let Some(f) = m.start {
            let o = self.func_object(&inst, f);
            let base = self.wasm_room(0)?;
            self.wasm_invoke(o, base)?;
        }
        Ok(inst)
    }

    fn import_func(
        &mut self,
        m: &Rc<Module>,
        inst: &Rc<Instance>,
        i: usize,
        at: u32,
        sig: u32,
        f: Found,
    ) -> Res<()> {
        let what = match f {
            Found::Object(o) => {
                let Some(WasmObj::Func(x)) = self.wasm(o) else {
                    return self.no_link(m, i, "function import requires a callable");
                };
                if !self.wasm.types.below(x.sig, sig) {
                    return self.no_link(
                        m,
                        i,
                        "imported function does not match the expected type",
                    );
                }
                inst.funcs.borrow_mut()[at as usize] = Some(o);
                return Ok(());
            }
            Found::Js(v) => match m.builtins.get(&at) {
                Some(b) => Target::Builtin(*b),
                None => Target::Js(v),
            },
        };
        let o = self.wasm_object(WasmObj::Func(super::Func {
            sig,
            what,
            js: Default::default(),
        }));
        inst.funcs.borrow_mut()[at as usize] = Some(o);
        Ok(())
    }

    /// A global made for a plain value that was given for one.
    fn import_value(&mut self, m: &Module, i: usize, want: GlobalType, v: &Value) -> Res<ObjId> {
        if want.mutable {
            return self.no_link(
                m,
                i,
                "imported mutable global must be a WebAssembly.Global object",
            );
        }
        let fits = match (want.ty, v) {
            (Ty::I32 | Ty::F32 | Ty::F64, Value::Num(_)) | (Ty::I64, Value::Big(_)) => true,
            (Ty::Ref(_), _) => true,
            _ => false,
        };
        if !fits {
            return self.no_link(m, i, "global import must be a number, valid Wasm reference, or WebAssembly.Global object");
        }
        let bits = match self.js_to_wasm(v, want.ty) {
            Ok(b) => b,
            Err(Halt::Throw(_)) => {
                return self.no_link(m, i, "imported reference does not match the expected type")
            }
            Err(h) => return Err(h),
        };
        self.keep_ref(bits);
        Ok(self.new_global(want.ty, false, [bits, 0]))
    }

    fn place_global(&mut self, inst: &Instance, i: usize, o: ObjId, bits: [u64; 2], ty: Ty) {
        let p = inst.module.places[i];
        if p & SHARED != 0 {
            inst.shared.borrow_mut().push(o);
            return;
        }
        let mut g = inst.globals.borrow_mut();
        g[p as usize] = bits[0];
        if ty == Ty::V128 {
            g[p as usize + 1] = bits[1];
        }
    }

    /// Compute a value that is needed before the program runs.
    fn initial(&mut self, inst: &Rc<Instance>, i: Init) -> Res<[u64; 2]> {
        Ok(match i {
            Init::Bits(b) => [b, 0],
            Init::Func(f) => [refs::object(self.func_object(inst, f)), 0],
            Init::Global(g) => self.global_of(inst, g),
            Init::Run(k) => {
                let base = self.wasm_room(2)?;
                self.wasm_run(inst, inst.module.init_body(k), base)?;
                [self.wasm.stack[base], self.wasm.stack[base + 1]]
            }
        })
    }

    /// The value of any global of an instance.
    pub(super) fn global_of(&self, inst: &Instance, i: u32) -> [u64; 2] {
        let p = inst.module.places[i as usize];
        if p & SHARED != 0 {
            let o = inst.shared.borrow()[(p & !SHARED) as usize];
            return match self.wasm(o) {
                Some(WasmObj::Global(g)) => g.bits,
                _ => [0; 2],
            };
        }
        let g = inst.globals.borrow();
        let wide = inst.module.globals[i as usize].0.ty == Ty::V128;
        [g[p as usize], if wide { g[p as usize + 1] } else { 0 }]
    }

    /// An object for something an instance exports.
    pub fn export_of(&mut self, inst: &Rc<Instance>, what: What, i: u32) -> ObjId {
        let k = i as usize;
        match what {
            What::Func => {
                let f = self.func_object(inst, i);
                self.js_function(f)
            }
            What::Table => inst.tables.borrow()[k],
            What::Memory => inst.memories.borrow()[k],
            What::Tag => inst.tags.borrow()[k],
            What::Global => {
                let p = inst.module.places[k];
                if p & SHARED != 0 {
                    return inst.shared.borrow()[(p & !SHARED) as usize];
                }
                if let Some(s) = inst.shown.borrow().iter().find(|s| s.0 == i) {
                    return s.1;
                }
                let bits = self.global_of(inst, i);
                let g = inst.module.globals[k].0;
                let o = self.new_global(g.ty, false, bits);
                inst.shown.borrow_mut().push((i, o));
                o
            }
        }
    }

    pub(super) fn table_init(
        &mut self,
        inst: &Instance,
        t: u32,
        e: u32,
        at: u64,
        from: u64,
        n: u64,
    ) -> Res<()> {
        let table = inst.tables.borrow()[t as usize];
        let elems = inst.elems.borrow()[e as usize].clone();
        let len = self.wasm_table(table).elems.len() as u64;
        let fits = from.checked_add(n).is_some_and(|x| x <= elems.len() as u64)
            && at.checked_add(n).is_some_and(|x| x <= len);
        if !fits {
            return self.wasm_trap(Trap::Elements);
        }
        for i in 0..n as usize {
            let e = self.element(elems[from as usize + i]);
            self.wasm_table_mut(table).elems[at as usize + i] = e;
        }
        Ok(())
    }

    pub(super) fn memory_init(
        &mut self,
        inst: &Instance,
        x: u32,
        d: u32,
        at: u64,
        from: u64,
        n: u64,
    ) -> Res<()> {
        let m = &inst.module;
        let data: &[u8] = if inst.dropped.borrow()[d as usize] {
            &[]
        } else {
            let d = &m.datas[d as usize];
            &m.bytes[d.from..d.from + d.len]
        };
        let memory = inst.memories.borrow()[x as usize];
        let len = self.memory_len(memory) as u64;
        let fits = from.checked_add(n).is_some_and(|x| x <= data.len() as u64)
            && at.checked_add(n).is_some_and(|x| x <= len);
        if !fits {
            return self.wasm_trap(Trap::Memory);
        }
        let buffer = match self.wasm(memory) {
            Some(WasmObj::Memory(m)) => m.buffer,
            _ => return Ok(()),
        };
        if let Some(b) = self.buffer_mut(buffer) {
            let (at, from, n) = (at as usize, from as usize, n as usize);
            b.data[at..at + n].copy_from_slice(&data[from..from + n]);
        }
        Ok(())
    }

    /// Call a function object with its arguments as they are in registers.
    pub fn wasm_call(&mut self, f: ObjId, args: &[u64], results: usize) -> Res<Vec<u64>> {
        let room = args.len().max(results).max(2);
        let base = self.wasm_room(room)?;
        self.wasm.stack[base..base + args.len()].copy_from_slice(args);
        let was = self.wasm.top;
        self.wasm.top = base + room;
        let r = self.wasm_invoke(f, base);
        self.wasm.top = was;
        r?;
        Ok(self.wasm.stack[base..base + results].to_vec())
    }

    /// Room for `n` values above everything that is running.
    pub(super) fn wasm_room(&mut self, n: usize) -> Res<usize> {
        if self.wasm.stack.is_empty() {
            self.wasm.stack = vec![0; super::run::STACK + super::run::WINDOW];
        }
        let base = self.wasm.top;
        if base + n + 1024 > super::run::STACK {
            return self.range_error("Maximum call stack size exceeded");
        }
        Ok(base)
    }
}

/// What JavaScript calls when it calls a function of an instance.
pub fn call_export(vm: &mut Vm, a: Args) -> Res<Value> {
    let f = vm.data(a, 0).obj().expect("a function object");
    let Some(WasmObj::Func(x)) = vm.wasm(f) else {
        return Ok(Value::Undefined);
    };
    let t = vm.wasm.types.as_func(x.sig).expect("a function").clone();
    if t.params.contains(&Ty::V128) || t.results.contains(&Ty::V128) {
        return vm.type_error("type incompatibility when transforming from/to JS");
    }
    // Converting may run other code, so nothing is placed before.
    let mut few = [0u64; 8];
    let mut many = Vec::new();
    let args = if t.params.len() <= 8 {
        &mut few[..t.params.len()]
    } else {
        many.resize(t.params.len(), 0);
        &mut many[..]
    };
    for (i, ty) in t.params.iter().enumerate() {
        let v = vm.arg(a, i);
        args[i] = vm.js_to_wasm(&v, *ty)?;
        if ty.is_ref() {
            vm.keep_ref(args[i]);
        }
    }
    let room = t.params.len().max(t.results.len());
    let base = vm.wasm_room(room)?;
    vm.wasm.stack[base..base + args.len()].copy_from_slice(args);
    let was = vm.wasm.top;
    vm.wasm.top = base + room;
    let r = vm.wasm_invoke(f, base);
    vm.wasm.top = was;
    r?;
    match t.results.len() {
        0 => Ok(Value::Undefined),
        1 => Ok(vm.wasm_to_js(t.results[0], vm.wasm.stack[base])),
        n => {
            let bits = vm.wasm.stack[base..base + n].to_vec();
            bits.iter().for_each(|b| vm.keep_ref(*b));
            let mut all = Vec::with_capacity(n);
            for (t, b) in t.results.iter().zip(bits) {
                let v = vm.wasm_to_js(*t, b);
                vm.keep(&v);
                all.push(v);
            }
            Ok(Value::Obj(vm.new_array(all)))
        }
    }
}
