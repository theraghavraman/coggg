//! `Object`.

use super::*;

pub fn setup(vm: &mut Vm) {
    let c = vm.add_class("Object", 1, constructor, P::Object);
    vm.add_fns(
        c,
        &[
            ("assign", 2, assign),
            ("create", 2, create),
            ("defineProperties", 2, define_properties),
            ("defineProperty", 3, define_property),
            ("entries", 1, entries),
            ("freeze", 1, freeze),
            ("fromEntries", 1, from_entries),
            ("getOwnPropertyDescriptor", 2, get_descriptor),
            ("getOwnPropertyDescriptors", 1, get_descriptors),
            ("getOwnPropertyNames", 1, get_names),
            ("getOwnPropertySymbols", 1, get_symbols),
            ("getPrototypeOf", 1, get_prototype),
            ("groupBy", 2, group),
            ("hasOwn", 2, has_own),
            ("is", 2, is),
            ("isExtensible", 1, is_extensible),
            ("isFrozen", 1, is_frozen),
            ("isSealed", 1, is_sealed),
            ("keys", 1, keys),
            ("preventExtensions", 1, prevent),
            ("seal", 1, seal),
            ("setPrototypeOf", 2, set_prototype),
            ("values", 1, values),
        ],
    );
    let p = vm.heap.proto(P::Object);
    vm.add_fns(
        p,
        &[
            ("hasOwnProperty", 1, has_own_property),
            ("isPrototypeOf", 1, is_prototype_of),
            ("propertyIsEnumerable", 1, is_enumerable),
            ("toLocaleString", 0, to_locale_string),
            ("toString", 0, to_string),
            ("valueOf", 0, value_of),
            ("__defineGetter__", 2, define_getter),
            ("__defineSetter__", 2, define_setter),
            ("__lookupGetter__", 1, lookup_getter),
            ("__lookupSetter__", 1, lookup_setter),
        ],
    );
    vm.add_accessor(p, n::PROTO, "__proto__", proto_get, Some(proto_set));
}

fn constructor(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_some_and(|t| t != vm.callee(a)) {
        let p = vm.new_proto(a, P::Object)?;
        return Ok(Value::Obj(vm.alloc(Some(p), Kind::Ordinary)));
    }
    let v = vm.arg(a, 0);
    if v.is_nullish() {
        return Ok(Value::Obj(vm.new_object()));
    }
    Ok(Value::Obj(vm.to_object(&v)?))
}

fn assign(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let to = vm.to_object(&v)?;
    for i in 1..a.n {
        let from = vm.arg(a, i);
        if from.is_nullish() {
            continue;
        }
        let from = vm.to_object(&from)?;
        for k in vm.own_keys(from)? {
            if vm.get_own(from, k)?.is_some_and(|p| p.attrs & E != 0) {
                let v = vm.get(from, k)?;
                vm.put(to, k, v)?;
            }
        }
    }
    Ok(Value::Obj(to))
}

fn proto_arg(vm: &mut Vm, v: &Value) -> Res<Option<ObjId>> {
    match v {
        Value::Obj(p) => Ok(Some(*p)),
        Value::Null => Ok(None),
        v => {
            let s = vm.show(v);
            vm.type_error(&format!(
                "Object prototype may only be an Object or null: {s}"
            ))
        }
    }
}

fn create(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let p = proto_arg(vm, &v)?;
    let o = vm.alloc(p, Kind::Ordinary);
    let d = vm.arg(a, 1);
    if !d.is_undefined() {
        define_all(vm, o, &d)?;
    }
    Ok(Value::Obj(o))
}

fn define_all(vm: &mut Vm, o: ObjId, d: &Value) -> Res<()> {
    let d = vm.to_object(d)?;
    let mut all = Vec::new();
    for k in vm.own_keys(d)? {
        if vm.get_own(d, k)?.is_some_and(|p| p.attrs & E != 0) {
            let v = vm.get(d, k)?;
            vm.keep(&v);
            all.push((k, vm.to_desc(&v)?));
        }
    }
    for (k, d) in all {
        vm.define_or_throw(o, k, d)?;
    }
    Ok(())
}

fn need_object(vm: &mut Vm, a: Args, who: &str) -> Res<ObjId> {
    match vm.arg(a, 0) {
        Value::Obj(o) => Ok(o),
        _ => vm.type_error(&format!("{who} called on non-object")),
    }
}

fn define_properties(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = need_object(vm, a, "Object.defineProperties")?;
    let d = vm.arg(a, 1);
    define_all(vm, o, &d)?;
    Ok(Value::Obj(o))
}

fn define_property(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = need_object(vm, a, "Object.defineProperty")?;
    let k = vm.arg(a, 1);
    let k = vm.to_key(&k)?;
    let d = vm.arg(a, 2);
    let d = vm.to_desc(&d)?;
    vm.define_or_throw(o, k, d)?;
    Ok(Value::Obj(o))
}

fn list(vm: &mut Vm, a: Args, each: Each) -> Res<Value> {
    let v = vm.arg(a, 0);
    let o = vm.to_object(&v)?;
    let v = vm.listed(o, each)?;
    Ok(Value::Obj(vm.new_array(v)))
}
fn keys(vm: &mut Vm, a: Args) -> Res<Value> {
    list(vm, a, Each::Keys)
}
fn values(vm: &mut Vm, a: Args) -> Res<Value> {
    list(vm, a, Each::Values)
}
fn entries(vm: &mut Vm, a: Args) -> Res<Value> {
    list(vm, a, Each::Entries)
}

fn harden(vm: &mut Vm, a: Args, freeze: bool) -> Res<Value> {
    let v = vm.arg(a, 0);
    if let Value::Obj(o) = v {
        if freeze {
            if let Kind::Typed(t) = &vm.heap.obj(o).kind {
                if vm.typed_len(t).unwrap_or(0) > 0 {
                    return vm.type_error("Cannot freeze array buffer views with elements");
                }
            }
        }
        if !vm.set_integrity(o, freeze)? {
            let what = if freeze { "freeze" } else { "seal" };
            return vm.type_error(&format!("Cannot {what}"));
        }
    }
    Ok(v)
}
fn freeze(vm: &mut Vm, a: Args) -> Res<Value> {
    harden(vm, a, true)
}
fn seal(vm: &mut Vm, a: Args) -> Res<Value> {
    harden(vm, a, false)
}
fn prevent(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    if let Value::Obj(o) = v {
        if !vm.prevent_extensions(o)? {
            return vm.type_error("Cannot prevent extensions");
        }
    }
    Ok(v)
}

fn test(vm: &mut Vm, a: Args, frozen: bool) -> Res<Value> {
    match vm.arg(a, 0) {
        Value::Obj(o) => Ok(vm.test_integrity(o, frozen)?.into()),
        _ => Ok(true.into()),
    }
}
fn is_frozen(vm: &mut Vm, a: Args) -> Res<Value> {
    test(vm, a, true)
}
fn is_sealed(vm: &mut Vm, a: Args) -> Res<Value> {
    test(vm, a, false)
}
fn is_extensible(vm: &mut Vm, a: Args) -> Res<Value> {
    match vm.arg(a, 0) {
        Value::Obj(o) => Ok(vm.is_extensible(o)?.into()),
        _ => Ok(false.into()),
    }
}

fn from_entries(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let o = vm.new_object();
    vm.iterate(&v, |vm, e| {
        let Value::Obj(e) = e else {
            let e = vm.show(&e);
            return vm.type_error(&format!("Iterator value {e} is not an entry object"));
        };
        let k = vm.get(e, 0u32)?;
        vm.keep(&k);
        let v = vm.get(e, 1u32)?;
        vm.keep(&v);
        let k = vm.to_key(&k)?;
        vm.create(o, k, v)
    })?;
    Ok(Value::Obj(o))
}

fn get_descriptor(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let o = vm.to_object(&v)?;
    let k = vm.arg(a, 1);
    let k = vm.to_key(&k)?;
    Ok(match vm.get_own(o, k)? {
        Some(p) => vm.from_prop(&p),
        None => Value::Undefined,
    })
}

fn get_descriptors(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let o = vm.to_object(&v)?;
    let out = vm.new_object();
    for k in vm.own_keys(o)? {
        if let Some(p) = vm.get_own(o, k)? {
            let d = vm.from_prop(&p);
            vm.create(out, k, d)?;
        }
    }
    Ok(Value::Obj(out))
}

fn own(vm: &mut Vm, a: Args, symbols: bool) -> Res<Value> {
    let v = vm.arg(a, 0);
    let o = vm.to_object(&v)?;
    let keys = vm.own_keys(o)?;
    let keys = keys
        .into_iter()
        .filter(|k| matches!(k, Key::Sym(_)) == symbols);
    let out = keys.map(|k| vm.key_value(k)).collect();
    Ok(Value::Obj(vm.new_array(out)))
}
fn get_names(vm: &mut Vm, a: Args) -> Res<Value> {
    own(vm, a, false)
}
fn get_symbols(vm: &mut Vm, a: Args) -> Res<Value> {
    own(vm, a, true)
}

fn get_prototype(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let o = vm.to_object(&v)?;
    Ok(Value::opt(vm.get_proto(o)?))
}

fn set_prototype(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    if v.is_nullish() {
        return vm.type_error("Object.setPrototypeOf called on null or undefined");
    }
    let p = vm.arg(a, 1);
    let p = proto_arg(vm, &p)?;
    if let Value::Obj(o) = v {
        change_proto(vm, o, p)?;
    }
    Ok(v)
}

fn change_proto(vm: &mut Vm, o: ObjId, p: Option<ObjId>) -> Res<()> {
    if vm.set_proto(o, p)? {
        return Ok(());
    }
    if !vm.is_extensible(o)? {
        let s = vm.show(&Value::Obj(o));
        return vm.type_error(&format!("{s} is not extensible"));
    }
    if o == vm.heap.proto(P::Object) {
        return vm.type_error(
            "Immutable prototype object 'Object.prototype' cannot have their prototype set",
        );
    }
    vm.type_error("Cyclic __proto__ value")
}

fn group(vm: &mut Vm, a: Args) -> Res<Value> {
    let groups = super::group_by(vm, a, true)?;
    let o = vm.alloc(None, Kind::Ordinary);
    for (k, all) in groups {
        let k = vm.to_key(&k)?;
        let all = vm.new_array(all);
        vm.create(o, k, Value::Obj(all))?;
    }
    Ok(Value::Obj(o))
}

fn has_own(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let o = vm.to_object(&v)?;
    let k = vm.arg(a, 1);
    let k = vm.to_key(&k)?;
    Ok(vm.has_own(o, k)?.into())
}

fn is(vm: &mut Vm, a: Args) -> Res<Value> {
    Ok(vm.arg(a, 0).same_value(&vm.arg(a, 1)).into())
}

// ---- Object.prototype ----

fn has_own_property(vm: &mut Vm, a: Args) -> Res<Value> {
    let k = vm.arg(a, 0);
    let k = vm.to_key(&k)?;
    let v = vm.this(a);
    let o = vm.to_object(&v)?;
    Ok(vm.has_own(o, k)?.into())
}

fn is_prototype_of(vm: &mut Vm, a: Args) -> Res<Value> {
    let Value::Obj(v) = vm.arg(a, 0) else {
        return Ok(false.into());
    };
    let t = vm.this(a);
    let o = vm.to_object(&t)?;
    let mut at = vm.get_proto(v)?;
    while let Some(p) = at {
        if p == o {
            return Ok(true.into());
        }
        vm.tick(1)?;
        at = vm.get_proto(p)?;
    }
    Ok(false.into())
}

fn is_enumerable(vm: &mut Vm, a: Args) -> Res<Value> {
    let k = vm.arg(a, 0);
    let k = vm.to_key(&k)?;
    let v = vm.this(a);
    let o = vm.to_object(&v)?;
    let p = vm.get_own(o, k)?;
    Ok(p.is_some_and(|p| p.attrs & E != 0).into())
}

fn to_locale_string(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.this(a);
    let f = vm.get_v(&v, n::TO_STRING)?;
    vm.need_fn(&f)?;
    vm.call(&f, &v, &[])
}

impl Vm {
    /// Whether it is an array, also through a proxy.
    pub fn is_array(&mut self, v: &Value) -> Res<bool> {
        let Value::Obj(o) = v else { return Ok(false) };
        let mut o = *o;
        loop {
            match &self.heap.obj(o).kind {
                Kind::Proxy(p) => match p.both {
                    Some((t, _)) => o = t,
                    None => {
                        return self.type_error(
                            "Cannot perform 'IsArray' on a proxy that has been revoked",
                        )
                    }
                },
                Kind::Array => return Ok(true),
                _ => return Ok(false),
            }
        }
    }
}

pub fn to_string(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.this(a);
    match v {
        Value::Undefined => return Ok("[object Undefined]".into()),
        Value::Null => return Ok("[object Null]".into()),
        _ => {}
    }
    let o = vm.to_object(&v)?;
    let usual = if vm.is_array(&Value::Obj(o))? {
        "Array"
    } else {
        match &vm.heap.obj(o).kind {
            _ if vm.heap.has_flag(o, flag::CALLABLE) => "Function",
            Kind::Arguments | Kind::Mapped(_) => "Arguments",
            Kind::Error => "Error",
            Kind::Bool(_) => "Boolean",
            Kind::Num(_) => "Number",
            Kind::Str(_) => "String",
            Kind::Date(_) => "Date",
            Kind::RegExp(_) => "RegExp",
            _ => "Object",
        }
    };
    if let Value::Str(t) = vm.get(o, sym::TO_STRING_TAG)? {
        return Ok(format!("[object {t}]").into());
    }
    Ok(format!("[object {usual}]").into())
}

fn value_of(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.this(a);
    Ok(Value::Obj(vm.to_object(&v)?))
}

fn proto_get(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.this(a);
    let o = vm.to_object(&v)?;
    Ok(Value::opt(vm.get_proto(o)?))
}

fn proto_set(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.this(a);
    if v.is_nullish() {
        return vm.type_error("Object.prototype.__proto__ called on null or undefined");
    }
    let p = match vm.arg(a, 0) {
        Value::Obj(p) => Some(p),
        Value::Null => None,
        _ => return Ok(Value::Undefined),
    };
    if let Value::Obj(o) = v {
        change_proto(vm, o, p)?;
    }
    Ok(Value::Undefined)
}

fn define_half(vm: &mut Vm, a: Args, getter: bool) -> Res<Value> {
    let v = vm.this(a);
    let o = vm.to_object(&v)?;
    let f = vm.arg(a, 1);
    vm.need_fn(&f)?;
    let k = vm.arg(a, 0);
    let k = vm.to_key(&k)?;
    let mut d = crate::object::Desc {
        enumerable: Some(true),
        configurable: Some(true),
        ..Default::default()
    };
    if getter {
        d.get = Some(f.obj());
    } else {
        d.set = Some(f.obj());
    }
    vm.define_or_throw(o, k, d)?;
    Ok(Value::Undefined)
}
fn define_getter(vm: &mut Vm, a: Args) -> Res<Value> {
    define_half(vm, a, true)
}
fn define_setter(vm: &mut Vm, a: Args) -> Res<Value> {
    define_half(vm, a, false)
}

fn lookup(vm: &mut Vm, a: Args, getter: bool) -> Res<Value> {
    let v = vm.this(a);
    let mut at = Some(vm.to_object(&v)?);
    let k = vm.arg(a, 0);
    let k = vm.to_key(&k)?;
    while let Some(o) = at {
        if let Some(p) = vm.get_own(o, k)? {
            return Ok(match &p.value {
                Value::Accessor(x) => {
                    let f = if getter { x.get } else { x.set };
                    f.map_or(Value::Undefined, Value::Obj)
                }
                _ => Value::Undefined,
            });
        }
        at = vm.get_proto(o)?;
    }
    Ok(Value::Undefined)
}
fn lookup_getter(vm: &mut Vm, a: Args) -> Res<Value> {
    lookup(vm, a, true)
}
fn lookup_setter(vm: &mut Vm, a: Args) -> Res<Value> {
    lookup(vm, a, false)
}
