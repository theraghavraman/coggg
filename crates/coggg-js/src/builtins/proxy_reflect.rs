//! `Proxy` and `Reflect`.

use super::*;

pub fn setup(vm: &mut Vm) {
    let g = vm.global;
    let a = vm.atom("Proxy");
    let c = vm.native(a, 2, constructor, Vec::new());
    vm.heap.obj_mut(c).flags |= flag::CONSTRUCTOR;
    vm.def(g, a, c, WC);
    vm.add_fn(c, "revocable", 2, revocable);

    let o = vm.new_object();
    vm.def(g, n::C_REFLECT, o, WC);
    vm.add_tag(o, "Reflect");
    vm.add_fns(
        o,
        &[
            ("apply", 3, |vm, a| {
                let (f, this, list) = (vm.arg(a, 0), vm.arg(a, 1), vm.arg(a, 2));
                vm.need_fn(&f)?;
                let args = vm.list_from_like(&list)?;
                vm.call(&f, &this, &args)
            }),
            ("construct", 2, construct),
            ("defineProperty", 3, |vm, a| {
                let o = target(vm, a, "defineProperty")?;
                let k = key(vm, a)?;
                let d = vm.arg(a, 2);
                let d = vm.to_desc(&d)?;
                Ok(vm.define(o, k, d)?.into())
            }),
            ("deleteProperty", 2, |vm, a| {
                let o = target(vm, a, "deleteProperty")?;
                let k = key(vm, a)?;
                Ok(vm.delete(o, k)?.into())
            }),
            ("get", 2, |vm, a| {
                let o = target(vm, a, "get")?;
                let k = key(vm, a)?;
                let me = if a.n > 2 { vm.arg(a, 2) } else { Value::Obj(o) };
                vm.get_from(o, k, &me)
            }),
            ("getOwnPropertyDescriptor", 2, |vm, a| {
                let o = target(vm, a, "getOwnPropertyDescriptor")?;
                let k = key(vm, a)?;
                Ok(match vm.get_own(o, k)? {
                    Some(p) => vm.from_prop(&p),
                    None => Value::Undefined,
                })
            }),
            ("getPrototypeOf", 1, |vm, a| {
                let o = target(vm, a, "getPrototypeOf")?;
                Ok(Value::opt(vm.get_proto(o)?))
            }),
            ("has", 2, |vm, a| {
                let o = target(vm, a, "has")?;
                let k = key(vm, a)?;
                Ok(vm.has(o, k)?.into())
            }),
            ("isExtensible", 1, |vm, a| {
                let o = target(vm, a, "isExtensible")?;
                Ok(vm.is_extensible(o)?.into())
            }),
            ("ownKeys", 1, |vm, a| {
                let o = target(vm, a, "ownKeys")?;
                let keys = vm.own_keys(o)?;
                let keys = keys.into_iter().map(|k| vm.key_value(k)).collect();
                Ok(Value::Obj(vm.new_array(keys)))
            }),
            ("preventExtensions", 1, |vm, a| {
                let o = target(vm, a, "preventExtensions")?;
                Ok(vm.prevent_extensions(o)?.into())
            }),
            ("set", 3, |vm, a| {
                let o = target(vm, a, "set")?;
                let k = key(vm, a)?;
                let me = if a.n > 3 { vm.arg(a, 3) } else { Value::Obj(o) };
                let v = vm.arg(a, 2);
                Ok(vm.set_on(o, k, v, &me)?.into())
            }),
            ("setPrototypeOf", 2, |vm, a| {
                let o = target(vm, a, "setPrototypeOf")?;
                let p = match vm.arg(a, 1) {
                    Value::Obj(p) => Some(p),
                    Value::Null => None,
                    _ => return vm.type_error("Object prototype may only be an Object or null"),
                };
                Ok(vm.set_proto(o, p)?.into())
            }),
        ],
    );
}

fn target(vm: &mut Vm, a: Args, name: &str) -> Res<ObjId> {
    match vm.arg(a, 0) {
        Value::Obj(o) => Ok(o),
        _ => vm.type_error(&format!("Reflect.{name} called on non-object")),
    }
}

fn key(vm: &mut Vm, a: Args) -> Res<Key> {
    let k = vm.arg(a, 1);
    vm.to_key(&k)
}

fn construct(vm: &mut Vm, a: Args) -> Res<Value> {
    let f = vm.arg(a, 0);
    let t = if a.n > 2 { vm.arg(a, 2) } else { f.clone() };
    for x in [&f, &t] {
        if !vm.is_constructor(x) {
            let x = vm.show(x);
            return vm.type_error(&format!("{x} is not a constructor"));
        }
    }
    let list = vm.arg(a, 1);
    let args = vm.list_from_like(&list)?;
    let (Value::Obj(f), Value::Obj(t)) = (f, t) else {
        unreachable!()
    };
    vm.construct(f, &args, t)
}

fn make(vm: &mut Vm, a: Args) -> Res<ObjId> {
    let (Value::Obj(t), Value::Obj(h)) = (vm.arg(a, 0), vm.arg(a, 1)) else {
        return vm.type_error("Cannot create proxy with a non-object as target or handler");
    };
    let p = vm.alloc(None, Kind::Proxy(Box::new(Proxy { both: Some((t, h)) })));
    let flags = vm.heap.obj(t).flags & (flag::CALLABLE | flag::CONSTRUCTOR);
    vm.heap.obj_mut(p).flags |= flags | flag::EXOTIC;
    Ok(p)
}

fn constructor(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        return vm.needs_new("Proxy");
    }
    Ok(Value::Obj(make(vm, a)?))
}

fn revocable(vm: &mut Vm, a: Args) -> Res<Value> {
    fn revoke(vm: &mut Vm, a: Args) -> Res<Value> {
        if let Value::Obj(p) = vm.data(a, 0) {
            vm.set_data(a, 0, Value::Null);
            if let Kind::Proxy(p) = &mut vm.heap.obj_mut(p).kind {
                p.both = None;
            }
        }
        Ok(Value::Undefined)
    }
    let p = make(vm, a)?;
    let f = vm.native(n::EMPTY, 0, revoke, vec![Value::Obj(p)]);
    let o = vm.new_object();
    vm.def(o, n::PROXY, p, WEC);
    vm.def(o, n::REVOKE, f, WEC);
    Ok(Value::Obj(o))
}
