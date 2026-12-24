//! The `WebAssembly` object.

use super::module::{read, Limits, TableType, MOST_ELEMENTS, MOST_PAGES, PAGE};
use super::*;
use crate::heap::*;
use crate::names as n;
use crate::value::*;
use crate::vm::*;

pub fn setup(vm: &mut Vm) {
    let w = vm.new_object();
    vm.add_tag(w, "WebAssembly");
    vm.add_fns(
        w,
        &[
            ("compile", 1, compile),
            ("instantiate", 1, instantiate),
            ("validate", 1, validate),
        ],
    );
    let g = vm.global;
    for (name, length, f, p) in [
        ("Module", 1, new_module as NativeFn, P::WasmModule),
        ("Instance", 1, new_instance, P::WasmInstance),
        ("Memory", 1, new_memory, P::WasmMemory),
        ("Table", 1, new_table, P::WasmTable),
        ("Global", 1, new_global, P::WasmGlobal),
        ("Tag", 1, new_tag, P::WasmTag),
        ("Exception", 2, new_exception, P::WasmException),
    ] {
        // Not a name of its own: `Map` is one already, `Module` could be the
        // program's.
        let a = vm.atom(name);
        let c = vm.native(a, length, f, Vec::new());
        vm.heap.obj_mut(c).flags |= flag::CONSTRUCTOR;
        let proto = vm.heap.proto(p);
        vm.def(c, n::PROTOTYPE, proto, 0);
        vm.def(proto, n::CONSTRUCTOR, c, WC);
        vm.add_tag(proto, &format!("WebAssembly.{name}"));
        vm.def(w, a, c, WC);
        if name == "Module" {
            vm.add_fns(
                c,
                &[
                    ("customSections", 2, custom_sections),
                    ("exports", 1, module_exports),
                    ("imports", 1, module_imports),
                ],
            );
            listed(vm, c);
        }
    }
    for name in ["CompileError", "LinkError", "RuntimeError"] {
        let a = vm.atom(name);
        if let Ok(c) = vm.get(g, a) {
            vm.def(w, a, c, WC);
            let _ = vm.delete(g, Key::Str(a));
        }
    }
    let t = vm.js_tag();
    let a = vm.atom("JSTag");
    vm.def(w, a, t, C | E);

    let p = vm.heap.proto(P::WasmInstance);
    getter(vm, p, "exports", |vm, a| match this(vm, a) {
        Some(WasmObj::Shown(_, e)) => Ok(Value::Obj(*e)),
        _ => vm.wrong_this(a, "WebAssembly.Instance.exports"),
    });
    let p = vm.heap.proto(P::WasmMemory);
    vm.add_fns(
        p,
        &[
            ("grow", 1, memory_grow),
            ("toFixedLengthBuffer", 0, fixed_buffer),
            ("toResizableBuffer", 0, resizable_buffer),
        ],
    );
    getter(vm, p, "buffer", |vm, a| {
        let m = this_memory(vm, a, "buffer")?;
        Ok(Value::Obj(vm.memory_buffer_of(m)))
    });
    listed(vm, p);
    let p = vm.heap.proto(P::WasmTable);
    vm.add_fns(
        p,
        &[
            ("get", 1, table_get),
            ("grow", 1, table_grow),
            ("set", 1, table_set),
        ],
    );
    getter(vm, p, "length", |vm, a| {
        let t = this_table(vm, a, "length")?;
        let t = vm.wasm_table(t);
        let (len, wide) = (t.elems.len() as u64, t.wide);
        Ok(address(len, wide))
    });
    listed(vm, p);
    let p = vm.heap.proto(P::WasmGlobal);
    vm.add_fn(p, "valueOf", 0, global_get);
    listed(vm, p);
    let k = vm.atom("value");
    vm.add_accessor(p, k, "value", global_get, Some(global_set));
    enumerable(vm, p, k);
    let p = vm.heap.proto(P::WasmException);
    vm.add_fns(p, &[("getArg", 2, get_arg), ("is", 1, is_tag)]);
    listed(vm, p);
    getter(vm, p, "stack", |vm, a| match this(vm, a) {
        Some(WasmObj::Exn(_)) => {
            let Value::Obj(o) = vm.this(a) else {
                return Ok(Value::Undefined);
            };
            let k = vm.atom("[stack]");
            vm.get(o, k)
        }
        _ => vm.wrong_this(a, "WebAssembly.Exception.stack"),
    });
    listed(vm, w);
    vm.def(g, n::N_WEBASSEMBLY, w, WC);
}

/// The methods of these classes can be listed, unlike the language's own.
fn listed(vm: &mut Vm, o: ObjId) {
    for (k, a) in vm.heap.names(o).iter().copied() {
        let slot = vm.heap.find(o, k).map(|f| f.0 as usize);
        let method = slot.is_some_and(|s| {
            let v = &vm.heap.obj(o).slots[s];
            v.obj()
                .is_some_and(|f| matches!(vm.heap.obj(f).kind, Kind::Native(_)))
        });
        let own = matches!(k, Key::Str(k) if k == n::CONSTRUCTOR || k == n::PROTOTYPE);
        let class = slot.is_some_and(|s| {
            let v = &vm.heap.obj(o).slots[s];
            v.obj()
                .is_some_and(|f| vm.heap.has_flag(f, flag::CONSTRUCTOR))
        });
        if method && !own && !class && a & E == 0 {
            enumerable(vm, o, k);
        }
    }
}

fn enumerable(vm: &mut Vm, o: ObjId, k: impl Into<Key>) {
    let d = crate::object::Desc {
        enumerable: Some(true),
        ..Default::default()
    };
    let _ = vm.define(o, k.into(), d);
}

fn getter(vm: &mut Vm, p: ObjId, name: &str, f: NativeFn) {
    let k = vm.atom(name);
    vm.add_getter(p, k, name, f);
    enumerable(vm, p, k);
}

fn this(vm: &mut Vm, a: Args) -> Option<&WasmObj> {
    let o = vm.this(a).obj()?;
    vm.wasm(o)
}

macro_rules! this_kind {
    ($($f:ident $kind:ident $name:literal;)*) => {
        $(fn $f(vm: &mut Vm, a: Args, method: &str) -> Res<ObjId> {
            match (vm.this(a), this(vm, a)) {
                (Value::Obj(o), Some(WasmObj::$kind(..))) => Ok(o),
                _ => vm.wrong_this(a, &format!(concat!("WebAssembly.", $name, ".{}"), method)),
            }
        })*
    };
}
this_kind! {
    this_memory Memory "Memory";
    this_table Table "Table";
    this_global Global "Global";
    this_exception Exn "Exception";
}

/// Give an object that was just made to the class that was asked for.
fn as_class(vm: &mut Vm, a: Args, o: ObjId, p: P) -> Res<Value> {
    let p = vm.new_proto(a, p)?;
    vm.heap.set_proto(o, Some(p));
    Ok(Value::Obj(o))
}

fn need_new<T>(vm: &mut Vm, name: &str) -> Res<T> {
    vm.type_error(&format!("WebAssembly.{name} must be invoked with 'new'"))
}

fn address(v: u64, wide: bool) -> Value {
    if wide {
        Value::Big(Rc::new(crate::bigint::BigInt::from_u64(v)))
    } else {
        Value::Num(v as f64)
    }
}

/// A size or place, which must be a whole number that isn't too large.
fn to_address(vm: &mut Vm, v: &Value, wide: bool, what: &str) -> Res<u64> {
    if wide {
        let b = vm.to_bigint(v)?;
        if b.is_negative() || b.bits() > 64 {
            return vm.type_error(&format!("{what} must be a non-negative 64-bit number"));
        }
        return Ok(b.to_u64());
    }
    let x = vm.to_number(v)?;
    if !x.is_finite() {
        return vm.type_error(&format!("{what} must be convertible to a valid number"));
    }
    let x = x.trunc();
    if !(0.0..=u32::MAX as f64).contains(&x) {
        return vm.type_error(&format!("{what} must be in the unsigned long range"));
    }
    Ok(x as u64)
}

// ---- modules ----

fn bytes_of(vm: &mut Vm, v: &Value) -> Res<Rc<[u8]>> {
    match vm.source_bytes(v) {
        Some(b) => Ok(b.into()),
        None => vm.type_error(
            "WebAssembly: Argument 0 must be a buffer source: an ArrayBuffer or a view on one",
        ),
    }
}

/// `{builtins, importedStringConstants}`, or nothing if a set is named twice.
fn options(vm: &mut Vm, v: &Value) -> Res<Option<Provide>> {
    let mut p = Provide::default();
    if v.is_nullish() {
        return Ok(Some(p));
    }
    let Value::Obj(o) = v else {
        return vm.type_error("WebAssembly: the options must be an object");
    };
    let (o, k) = (*o, vm.atom("builtins"));
    let sets = vm.get(o, k)?;
    let mut twice = false;
    if !sets.is_undefined() {
        if sets.obj().is_none() {
            return vm.type_error("WebAssembly: builtins must be a list");
        }
        let mut names: Vec<String> = Vec::new();
        vm.iterate(&sets, |vm, v| {
            let s = vm.to_str(&v)?.to_rust();
            twice |= names.contains(&s);
            names.push(s);
            Ok(())
        })?;
        for s in names {
            if s == "js-string" || s == "js/string" {
                p.strings.push(format!("wasm:{s}"));
            }
        }
    }
    let k = vm.atom("importedStringConstants");
    let texts = vm.get(o, k)?;
    if !texts.is_nullish() {
        p.texts = Some(vm.to_str(&texts)?.to_rust());
    }
    Ok((!twice).then_some(p))
}

impl Vm {
    /// Read a module, or throw what is wrong with it.
    pub fn wasm_module(&mut self, bytes: Rc<[u8]>, provide: &Provide) -> Res<Rc<Module>> {
        self.room_for(bytes.len())?;
        match read(bytes, &mut self.wasm.types, provide) {
            Ok(m) => Ok(Rc::new(m)),
            Err(e) => {
                let s = format!("WebAssembly.Module(): {} @+{}", e.what, e.at);
                self.throw(P::CompileError, &s)
            }
        }
    }

    pub fn module_object(&mut self, m: Rc<Module>) -> ObjId {
        let o = self.wasm_object(WasmObj::Module(m));
        self.heap.obj_mut(o).flags &= !flag::FIXED;
        let p = self.heap.proto(P::WasmModule);
        self.heap.set_proto(o, Some(p));
        o
    }

    fn memory_buffer_of(&self, m: ObjId) -> ObjId {
        match self.wasm(m) {
            Some(WasmObj::Memory(m)) => m.buffer,
            _ => m,
        }
    }

    /// Find what a module imports in an object.
    pub fn wasm_imports(&mut self, m: &Rc<Module>, imports: &Value) -> Res<Vec<Found>> {
        let mut found = Vec::with_capacity(m.imports.len());
        let mut funcs = 0;
        for (i, x) in m.imports.iter().enumerate() {
            if let Extern::Func(_) = x.ty {
                funcs += 1;
                if m.builtins.contains_key(&(funcs - 1)) {
                    found.push(Found::Js(Value::Undefined));
                    continue;
                }
            }
            if m.texts.as_ref() == Some(&x.module) {
                found.push(Found::Js(Value::Str(x.name.as_str().into())));
                continue;
            }
            let k = self.atom(&x.module);
            let from = match imports {
                Value::Obj(o) => self.get(*o, k)?,
                _ => Value::Undefined,
            };
            let Value::Obj(from) = from else {
                return self.type_error(&format!(
                    "WebAssembly.Instance(): Import #{i} \"{}\": module is not an object or function",
                    x.module
                ));
            };
            self.guard(from);
            let k = self.atom(&x.name);
            let v = self.get(from, Key::Str(k))?;
            self.keep(&v);
            found.push(self.find_import(m, i, v)?);
        }
        Ok(found)
    }

    /// Make an instance: that and the object with its exports.
    pub fn link_wasm(&mut self, m: &Rc<Module>, found: Vec<Found>) -> Res<(ObjId, ObjId)> {
        let inst = self.instantiate(m, found)?;
        let e = self.exports_object(&inst)?;
        Ok((inst.me, e))
    }

    fn find_import(&mut self, m: &Module, i: usize, v: Value) -> Res<Found> {
        if let Extern::Func(_) = m.imports[i].ty {
            if let Some(f) = self.exported(&v) {
                return Ok(Found::Object(f));
            }
            if !self.callable(&v) {
                let x = &m.imports[i];
                let s = format!(
                    "WebAssembly.Instance(): Import #{i} \"{}\" \"{}\": function import requires a callable",
                    x.module, x.name
                );
                return self.throw(P::LinkError, &s);
            }
            return Ok(Found::Js(v));
        }
        let o = v.obj();
        let kind = o.and_then(|o| self.wasm(o));
        let right = matches!(
            (&m.imports[i].ty, kind),
            (Extern::Table(_), Some(WasmObj::Table(_)))
                | (Extern::Memory(_), Some(WasmObj::Memory(_)))
                | (Extern::Global(_), Some(WasmObj::Global(_)))
                | (Extern::Tag(_), Some(WasmObj::Tag(_)))
        );
        Ok(match o {
            Some(o) if right => Found::Object(o),
            _ => Found::Js(v),
        })
    }

    fn exports_object(&mut self, inst: &Rc<Instance>) -> Res<ObjId> {
        let e = self.alloc(None, Kind::Ordinary);
        for x in &inst.module.exports {
            let o = self.export_of(inst, x.what, x.index);
            let k = self.key_of(&x.name.as_str().into());
            self.def(e, k, o, WEC);
        }
        self.set_integrity(e, true)?;
        Ok(e)
    }

    /// Run a program that is a WebAssembly module: an instance and its
    /// exports.
    fn instance_object(&mut self, m: &Rc<Module>, found: Vec<Found>) -> Res<ObjId> {
        let (me, e) = self.link_wasm(m, found)?;
        let o = self.wasm_object(WasmObj::Shown(me, e));
        self.heap.obj_mut(o).flags &= !flag::FIXED;
        let p = self.heap.proto(P::WasmInstance);
        self.heap.set_proto(o, Some(p));
        Ok(o)
    }
}

fn new_module(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        return need_new(vm, "Module");
    }
    let v = vm.arg(a, 0);
    let bytes = bytes_of(vm, &v)?;
    let v = vm.arg(a, 1);
    let m = checked(vm, bytes, &v)?;
    let o = vm.module_object(m);
    as_class(vm, a, o, P::WasmModule)
}

fn checked(vm: &mut Vm, bytes: Rc<[u8]>, wanted: &Value) -> Res<Rc<Module>> {
    match options(vm, wanted)? {
        Some(p) => vm.wasm_module(bytes, &p),
        None => vm.throw(
            P::CompileError,
            "WebAssembly.Module(): a set of builtins is named twice",
        ),
    }
}

fn validate(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let bytes = bytes_of(vm, &v)?;
    let v = vm.arg(a, 1);
    let Some(p) = options(vm, &v)? else {
        return Ok(false.into());
    };
    Ok(read(bytes, &mut vm.wasm.types, &p).is_ok().into())
}

/// The promise of what `f` gives.
fn promise(vm: &mut Vm, f: impl FnOnce(&mut Vm) -> Res<Value>) -> Res<Value> {
    let p = vm.new_promise();
    match f(vm) {
        Ok(v) => vm.resolve_promise(p, v),
        Err(Halt::Throw(e)) => vm.reject_promise(p, e),
        Err(h) => return Err(h),
    }
    Ok(Value::Obj(p))
}

fn compile(vm: &mut Vm, a: Args) -> Res<Value> {
    promise(vm, |vm| {
        let v = vm.arg(a, 0);
        let bytes = bytes_of(vm, &v)?;
        let v = vm.arg(a, 1);
        let m = checked(vm, bytes, &v)?;
        Ok(Value::Obj(vm.module_object(m)))
    })
}

fn instantiate(vm: &mut Vm, a: Args) -> Res<Value> {
    promise(vm, |vm| {
        let (v, imports) = (vm.arg(a, 0), vm.arg(a, 1));
        let given = match v.obj().and_then(|o| vm.wasm(o)) {
            Some(WasmObj::Module(m)) => Some(m.clone()),
            _ => None,
        };
        if !imports.is_undefined() && imports.obj().is_none() {
            return vm.type_error("WebAssembly.instantiate(): Argument 1 must be an object");
        }
        let (m, both) = match given {
            Some(m) => (m, false),
            None => {
                let bytes = bytes_of(vm, &v)?;
                let v = vm.arg(a, 2);
                (checked(vm, bytes, &v)?, true)
            }
        };
        need_imports(vm, &m, &imports, "WebAssembly.instantiate()")?;
        // The program sees the rest happen later; but for a module that is
        // there already, only making the instance.
        let data = if both {
            let module = vm.module_object(m);
            vec![Value::Obj(module), imports]
        } else {
            let found = vm.wasm_imports(&m, &imports)?;
            let ready = vm.wasm_object(WasmObj::Ready(m, found));
            vec![Value::Obj(ready)]
        };
        let f = vm.native(n::EMPTY, 0, finish, data);
        let p = vm.settled(Value::Undefined);
        let next = vm.new_promise();
        vm.on_settled(
            p,
            Reaction::Then {
                ok: Value::Obj(f),
                err: Value::Undefined,
                next: Some(Capability {
                    promise: Value::Obj(next),
                    resolve: Value::Undefined,
                    reject: Value::Undefined,
                }),
            },
        );
        Ok(Value::Obj(next))
    })
}

fn finish(vm: &mut Vm, a: Args) -> Res<Value> {
    let (module, imports) = (vm.data(a, 0), vm.data(a, 1));
    let m = match module.obj().and_then(|o| vm.wasm(o)) {
        Some(WasmObj::Module(m)) => m.clone(),
        Some(WasmObj::Ready(m, found)) => {
            let (m, found) = (m.clone(), found.clone());
            return Ok(Value::Obj(vm.instance_object(&m, found)?));
        }
        _ => return Ok(Value::Undefined),
    };
    let found = vm.wasm_imports(&m, &imports)?;
    let o = vm.instance_object(&m, found)?;
    let both = vm.new_object();
    let k = vm.atom("module");
    vm.def(both, k, module, WEC);
    let k = vm.atom("instance");
    vm.def(both, k, o, WEC);
    Ok(Value::Obj(both))
}

fn need_imports(vm: &mut Vm, m: &Module, imports: &Value, who: &str) -> Res<()> {
    let mut funcs = 0..;
    let needed = m.imports.iter().any(|x| match x.ty {
        Extern::Func(_) => !m.builtins.contains_key(&funcs.next().unwrap_or(0)),
        _ => m.texts.as_ref() != Some(&x.module),
    });
    if needed && imports.is_undefined() {
        return vm.type_error(&format!(
            "{who}: Imports argument must be present and must be an object"
        ));
    }
    Ok(())
}

fn new_instance(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        return need_new(vm, "Instance");
    }
    let (v, imports) = (vm.arg(a, 0), vm.arg(a, 1));
    let m = module_arg(vm, &v)?;
    if !imports.is_undefined() && imports.obj().is_none() {
        return vm.type_error("WebAssembly.Instance(): Argument 1 must be an object");
    }
    need_imports(vm, &m, &imports, "WebAssembly.Instance()")?;
    let found = vm.wasm_imports(&m, &imports)?;
    let o = vm.instance_object(&m, found)?;
    as_class(vm, a, o, P::WasmInstance)
}

fn module_arg(vm: &mut Vm, v: &Value) -> Res<Rc<Module>> {
    match v.obj().and_then(|o| vm.wasm(o)) {
        Some(WasmObj::Module(m)) => Ok(m.clone()),
        _ => vm.type_error("WebAssembly: Argument 0 must be a WebAssembly.Module"),
    }
}

fn kind_name(ty: &Extern) -> &'static str {
    match ty {
        Extern::Func(_) => What::Func,
        Extern::Table(_) => What::Table,
        Extern::Memory(_) => What::Memory,
        Extern::Global(_) => What::Global,
        Extern::Tag(_) => What::Tag,
    }
    .name()
}

fn module_exports(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let m = module_arg(vm, &v)?;
    let mut all = Vec::new();
    let kind = vm.atom("kind");
    for x in &m.exports {
        let o = vm.new_object();
        vm.def(o, n::NAME, x.name.as_str(), WEC);
        vm.def(o, kind, x.what.name(), WEC);
        all.push(Value::Obj(o));
    }
    Ok(Value::Obj(vm.new_array(all)))
}

fn module_imports(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let m = module_arg(vm, &v)?;
    let mut all = Vec::new();
    let (module, kind) = (vm.atom("module"), vm.atom("kind"));
    let mut funcs = 0;
    for x in &m.imports {
        if let Extern::Func(_) = x.ty {
            funcs += 1;
            if m.builtins.contains_key(&(funcs - 1)) {
                continue;
            }
        }
        if m.texts.as_ref() == Some(&x.module) {
            continue;
        }
        let o = vm.new_object();
        vm.def(o, module, x.module.as_str(), WEC);
        vm.def(o, n::NAME, x.name.as_str(), WEC);
        vm.def(o, kind, kind_name(&x.ty), WEC);
        all.push(Value::Obj(o));
    }
    Ok(Value::Obj(vm.new_array(all)))
}

fn custom_sections(vm: &mut Vm, a: Args) -> Res<Value> {
    let (v, name) = (vm.arg(a, 0), vm.arg(a, 1));
    let m = module_arg(vm, &v)?;
    if name.is_undefined() {
        return vm.type_error("WebAssembly.Module.customSections(): Argument 1 is required");
    }
    let name = vm.to_str(&name)?;
    let mut all = Vec::new();
    for (k, from, to) in &m.customs {
        if name == k.as_str().into() {
            let b = vm.new_buffer(m.bytes[*from..*to].to_vec());
            all.push(Value::Obj(b));
        }
    }
    Ok(Value::Obj(vm.new_array(all)))
}

// ---- memories, tables and globals ----

/// `{initial, maximum, address}`
fn limits(vm: &mut Vm, o: ObjId, who: &str) -> Res<Limits> {
    let k = vm.atom("address");
    let v = vm.get(o, k)?;
    let wide = if v.is_undefined() {
        false
    } else {
        match vm.to_str(&v)?.to_rust().as_str() {
            "i32" => false,
            "i64" => true,
            _ => return vm.type_error(&format!("{who}: 'address' must be 'i32' or 'i64'")),
        }
    };
    let k = vm.atom("initial");
    let v = vm.get(o, k)?;
    if v.is_undefined() {
        return vm.type_error(&format!("{who}: Property 'initial' is required"));
    }
    let min = to_address(vm, &v, wide, &format!("{who}: Property 'initial'"))?;
    let k = vm.atom("maximum");
    let v = vm.get(o, k)?;
    let max = if v.is_undefined() {
        None
    } else {
        Some(to_address(
            vm,
            &v,
            wide,
            &format!("{who}: Property 'maximum'"),
        )?)
    };
    if max.is_some_and(|m| m < min) {
        return vm.range_error(&format!(
            "{who}: Property 'maximum': value is below the lower bound"
        ));
    }
    Ok(Limits {
        min,
        max,
        wide,
        shared: false,
    })
}

fn new_memory(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        return need_new(vm, "Memory");
    }
    let Value::Obj(o) = vm.arg(a, 0) else {
        return vm.type_error("WebAssembly.Memory(): Argument 0 must be a memory descriptor");
    };
    let mut l = limits(vm, o, "WebAssembly.Memory()")?;
    let k = vm.atom("shared");
    l.shared = vm.get(o, k)?.truthy();
    if l.shared && l.max.is_none() {
        return vm.type_error(
            "WebAssembly.Memory(): If shared is true, maximum property must be specified.",
        );
    }
    let most = if l.wide { 1 << 48 } else { MOST_PAGES };
    if l.min > most || l.max.is_some_and(|m| m > most) {
        return vm.range_error("WebAssembly.Memory(): a size is above the upper bound");
    }
    let m = vm.new_memory(&l)?;
    if l.shared {
        let b = vm.memory_buffer_of(m);
        let _ = vm.set_integrity(b, true);
    }
    as_class(vm, a, m, P::WasmMemory)
}

fn memory_grow(vm: &mut Vm, a: Args) -> Res<Value> {
    let m = this_memory(vm, a, "grow")?;
    let wide = matches!(vm.wasm(m), Some(WasmObj::Memory(m)) if m.wide);
    let v = vm.arg(a, 0);
    let by = to_address(vm, &v, wide, "WebAssembly.Memory.grow(): Argument 0")?;
    match vm.grow_memory(m, by)? {
        Some(old) => Ok(address(old, wide)),
        None => vm.range_error("WebAssembly.Memory.grow(): Maximum memory size exceeded"),
    }
}

/// A new buffer for the same bytes, with or without the right to grow.
fn rebuffer(vm: &mut Vm, m: ObjId, resizable: bool) -> Res<Value> {
    let (old, max, wide) = match vm.wasm(m) {
        Some(WasmObj::Memory(m)) => (m.buffer, m.max, m.wide),
        _ => return Ok(Value::Undefined),
    };
    let now = vm.buffer(old).is_some_and(|b| b.max.is_some());
    if now == resizable {
        return Ok(Value::Obj(old));
    }
    if vm.buffer(old).is_some_and(|b| b.shared) {
        return Ok(Value::Obj(old));
    }
    let most = max.unwrap_or(MOST_PAGES);
    if resizable && (wide && most > 1 << 32) {
        return vm.range_error("WebAssembly.Memory.toResizableBuffer(): the maximum is too large");
    }
    let data = vm.detach(old);
    let b = vm.new_buffer(data);
    if let Some(x) = vm.buffer_mut(b) {
        x.memory = true;
        x.max = resizable.then_some(most as usize * PAGE);
    }
    if let Some(WasmObj::Memory(x)) = vm.wasm_mut(m) {
        x.buffer = b;
    }
    Ok(Value::Obj(b))
}

fn fixed_buffer(vm: &mut Vm, a: Args) -> Res<Value> {
    let m = this_memory(vm, a, "toFixedLengthBuffer")?;
    rebuffer(vm, m, false)
}

fn resizable_buffer(vm: &mut Vm, a: Args) -> Res<Value> {
    let m = this_memory(vm, a, "toResizableBuffer")?;
    rebuffer(vm, m, true)
}

/// A type by its name; tables also take the older `anyfunc`.
fn type_named(vm: &mut Vm, v: &Value, table: bool) -> Res<Ty> {
    let s = vm.to_str(v)?.to_rust();
    let t = match s.as_str() {
        "i32" => Ty::I32,
        "i64" => Ty::I64,
        "f32" => Ty::F32,
        "f64" => Ty::F64,
        "v128" => Ty::V128,
        "externref" => Ty::EXTERN,
        "anyfunc" | "funcref" => Ty::FUNC,
        "exnref" => Ty::EXN,
        "anyref" => Ty::nullable(HeapType::Any),
        "eqref" => Ty::nullable(HeapType::Eq),
        "i31ref" => Ty::nullable(HeapType::I31),
        "structref" => Ty::nullable(HeapType::Struct),
        "arrayref" => Ty::nullable(HeapType::Array),
        "nullref" => Ty::nullable(HeapType::None),
        "nullfuncref" => Ty::nullable(HeapType::NoFunc),
        "nullexternref" => Ty::nullable(HeapType::NoExtern),
        _ => Ty::Bottom,
    };
    if t == Ty::Bottom || (table && !t.is_ref()) || (table && s == "exnref") {
        return vm.type_error(&format!("WebAssembly: '{s}' is not a type that fits here"));
    }
    Ok(t)
}

/// What a variable of a type is if nothing is given.
fn default_ref(vm: &mut Vm, ty: Ref) -> Res<u64> {
    if ty.heap == HeapType::Extern {
        Ok(vm.js_to_ref(&Value::Undefined))
    } else if ty.null {
        Ok(refs::NULL)
    } else {
        vm.type_error("WebAssembly: a value is needed: this type has no null")
    }
}

/// A reference in an argument, which may be missing.
fn ref_arg(vm: &mut Vm, a: Args, i: usize, ty: Ref) -> Res<u64> {
    let v = vm.arg(a, i);
    let r = if v.is_undefined() {
        default_ref(vm, ty)?
    } else {
        vm.js_to_wasm(&v, Ty::Ref(ty))?
    };
    vm.keep_ref(r);
    Ok(r)
}

fn new_table(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        return need_new(vm, "Table");
    }
    let Value::Obj(o) = vm.arg(a, 0) else {
        return vm.type_error("WebAssembly.Table(): Argument 0 must be a table descriptor");
    };
    let k = vm.atom("element");
    let v = vm.get(o, k)?;
    if v.is_undefined() {
        return vm.type_error("WebAssembly.Table(): Property 'element' is required");
    }
    let Ty::Ref(ty) = type_named(vm, &v, true)? else {
        unreachable!("a table's elements are references");
    };
    let limits = limits(vm, o, "WebAssembly.Table()")?;
    if limits.min > MOST_ELEMENTS {
        return vm.range_error(
            "WebAssembly.Table(): Property 'initial': value is above the upper bound",
        );
    }
    let with = ref_arg(vm, a, 1, ty)?;
    let t = vm.new_table(&TableType { ty, limits }, with)?;
    as_class(vm, a, t, P::WasmTable)
}

fn table_place(vm: &mut Vm, a: Args, method: &str) -> Res<(ObjId, usize)> {
    let t = this_table(vm, a, method)?;
    let wide = vm.wasm_table(t).wide;
    let v = vm.arg(a, 0);
    let i = to_address(
        vm,
        &v,
        wide,
        &format!("WebAssembly.Table.{method}(): Argument 0"),
    )?;
    if vm.wasm_table(t).ty.heap == HeapType::Exn {
        return vm.type_error("WebAssembly.Table: exnref can't be seen by JavaScript");
    }
    if i >= vm.wasm_table(t).elems.len() as u64 {
        return vm.range_error(&format!(
            "WebAssembly.Table.{method}(): invalid address {i} in a table of size {}",
            vm.wasm_table(t).elems.len()
        ));
    }
    Ok((t, i as usize))
}

fn table_get(vm: &mut Vm, a: Args) -> Res<Value> {
    let (t, i) = table_place(vm, a, "get")?;
    let r = vm.wasm_table(t).elems[i].r;
    Ok(vm.ref_to_js(r))
}

fn table_set(vm: &mut Vm, a: Args) -> Res<Value> {
    let (t, i) = table_place(vm, a, "set")?;
    let ty = vm.wasm_table(t).ty;
    let r = ref_arg(vm, a, 1, ty)?;
    let e = vm.element(r);
    vm.wasm_table_mut(t).elems[i] = e;
    Ok(Value::Undefined)
}

fn table_grow(vm: &mut Vm, a: Args) -> Res<Value> {
    let t = this_table(vm, a, "grow")?;
    let (ty, wide) = (vm.wasm_table(t).ty, vm.wasm_table(t).wide);
    let v = vm.arg(a, 0);
    let by = to_address(vm, &v, wide, "WebAssembly.Table.grow(): Argument 0")?;
    let r = ref_arg(vm, a, 1, ty)?;
    match vm.grow_table(t, by, r) {
        Some(old) => Ok(address(old, wide)),
        None => vm.range_error("WebAssembly.Table.grow(): failed to grow table"),
    }
}

fn new_global(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        return need_new(vm, "Global");
    }
    let Value::Obj(o) = vm.arg(a, 0) else {
        return vm.type_error("WebAssembly.Global(): Argument 0 must be a global descriptor");
    };
    let k = vm.atom("mutable");
    let mutable = vm.get(o, k)?.truthy();
    let v = vm.get(o, n::VALUE)?;
    if v.is_undefined() {
        return vm.type_error("WebAssembly.Global(): Property 'value' is required");
    }
    let ty = type_named(vm, &v, false)?;
    let v = vm.arg(a, 1);
    let bits = match ty {
        Ty::V128 => return vm.type_error("WebAssembly.Global(): v128 can't come from JavaScript"),
        Ty::Ref(r) => ref_arg(vm, a, 1, r)?,
        _ if v.is_undefined() => 0,
        _ => vm.js_to_wasm(&v, ty)?,
    };
    vm.keep_ref(bits);
    let g = vm.new_global(ty, mutable, [bits, 0]);
    as_class(vm, a, g, P::WasmGlobal)
}

fn global_get(vm: &mut Vm, a: Args) -> Res<Value> {
    let g = this_global(vm, a, "value")?;
    let (ty, bits) = match vm.wasm(g) {
        Some(WasmObj::Global(g)) => (g.ty, g.bits),
        _ => return Ok(Value::Undefined),
    };
    if ty == Ty::V128 || ty == Ty::EXN {
        return vm
            .type_error("get WebAssembly.Global.value: this type can't be seen by JavaScript");
    }
    Ok(vm.wasm_to_js(ty, bits[0]))
}

fn global_set(vm: &mut Vm, a: Args) -> Res<Value> {
    let g = this_global(vm, a, "value")?;
    let (ty, mutable) = match vm.wasm(g) {
        Some(WasmObj::Global(g)) => (g.ty, g.mutable),
        _ => return Ok(Value::Undefined),
    };
    if ty == Ty::V128 || ty == Ty::EXN {
        return vm.type_error("set WebAssembly.Global.value: this type can't come from JavaScript");
    }
    if !mutable {
        return vm.type_error(
            "set WebAssembly.Global.value: Can't set the value of an immutable global.",
        );
    }
    let v = vm.arg(a, 0);
    let bits = vm.js_to_wasm(&v, ty)?;
    if let Some(WasmObj::Global(g)) = vm.wasm_mut(g) {
        g.bits[0] = bits;
    }
    Ok(Value::Undefined)
}

// ---- tags and exceptions ----

fn new_tag(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        return need_new(vm, "Tag");
    }
    let Value::Obj(o) = vm.arg(a, 0) else {
        return vm.type_error("WebAssembly.Tag(): Argument 0 must be a tag type");
    };
    let k = vm.atom("parameters");
    let v = vm.get(o, k)?;
    if v.obj().is_none() {
        return vm.type_error("WebAssembly.Tag(): Argument 0 must be a tag type with 'parameters'");
    }
    let mut params = Vec::new();
    vm.iterate(&v, |vm, v| {
        params.push(type_named(vm, &v, false)?);
        Ok(())
    })?;
    let sig = vm.wasm.types.func(&params, &[]);
    let t = vm.new_tag(sig);
    as_class(vm, a, t, P::WasmTag)
}

/// The tag in an argument, and the types of what it carries.
fn tag_arg(vm: &mut Vm, a: Args, i: usize) -> Res<(ObjId, Rc<[Ty]>)> {
    let v = vm.arg(a, i);
    if let Value::Obj(o) = v {
        if let Some(WasmObj::Tag(t)) = vm.wasm(o) {
            let t = vm.wasm.types.as_func(*t).expect("a function type");
            return Ok((o, t.params.clone()));
        }
    }
    vm.type_error(&format!(
        "WebAssembly.Exception: Argument {i} must be a WebAssembly tag"
    ))
}

fn new_exception(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        return need_new(vm, "Exception");
    }
    let (tag, types) = tag_arg(vm, a, 0)?;
    if Some(tag) == vm.wasm.js_tag {
        return vm.type_error("WebAssembly.Exception(): Argument 0 cannot be WebAssembly.JSTag");
    }
    let given = vm.arg(a, 1);
    if given.obj().is_none() {
        return vm.type_error("WebAssembly.Exception(): Argument 1 must be iterable");
    }
    let mut all = Vec::new();
    vm.iterate(&given, |vm, v| {
        vm.keep(&v);
        all.push(v);
        Ok(())
    })?;
    if all.len() != types.len() {
        return vm.type_error(
            "WebAssembly.Exception(): Number of exception values does not match signature length",
        );
    }
    let mut values = Vec::new();
    for (v, t) in all.iter().zip(types.iter()) {
        let bits = vm.js_to_wasm(v, *t)?;
        vm.keep_ref(bits);
        values.push(bits);
    }
    let e = vm.new_exception(tag, values);
    let o = vm.arg(a, 2);
    if let Value::Obj(o) = o {
        let k = vm.atom("traceStack");
        if vm.get(o, k)?.truthy() {
            let k = vm.atom("[stack]");
            let err = vm.make_error(P::Error, "");
            if let Value::Obj(x) = err {
                let s = vm.get(x, n::STACK)?;
                vm.def(e, k, s, 0);
            }
        }
    }
    as_class(vm, a, e, P::WasmException)
}

fn is_tag(vm: &mut Vm, a: Args) -> Res<Value> {
    let e = this_exception(vm, a, "is")?;
    let (tag, _) = tag_arg(vm, a, 0)?;
    Ok(matches!(vm.wasm(e), Some(WasmObj::Exn(x)) if x.tag == tag).into())
}

fn get_arg(vm: &mut Vm, a: Args) -> Res<Value> {
    let e = this_exception(vm, a, "getArg")?;
    let (tag, types) = tag_arg(vm, a, 0)?;
    let v = vm.arg(a, 1);
    let i = to_address(vm, &v, false, "WebAssembly.Exception.getArg(): Index")? as usize;
    let values =
        match vm.wasm(e) {
            Some(WasmObj::Exn(x)) if x.tag == tag => x.values.clone(),
            _ => return vm.type_error(
                "WebAssembly.Exception.getArg(): First argument does not match the exception tag",
            ),
        };
    let Some(ty) = types.get(i) else {
        return vm.range_error(
            "WebAssembly.Exception.getArg(): Index must be convertible to a valid number",
        );
    };
    if matches!(ty, Ty::V128) || *ty == Ty::EXN {
        return vm
            .type_error("WebAssembly.Exception.getArg(): this type can't be seen by JavaScript");
    }
    let at = types::slots(&types[..i]) as usize;
    Ok(vm.wasm_to_js(*ty, values[at]))
}
