//! `Function` and its methods, and functions made from text.

use super::*;
use crate::code::{Constant, Source};
use crate::compiler::{self, Unit};
use crate::parser;
use crate::resolve::{self, Mode};
use crate::string::JsStr;

/// `Function.prototype` is itself a function that does nothing.
pub fn prototype(vm: &mut Vm, object: ObjId) -> ObjId {
    fn nothing(_: &mut Vm, _: Args) -> Res<Value> {
        Ok(Value::Undefined)
    }
    let kind = Kind::Native(Box::new(Native {
        f: nothing,
        name: n::EMPTY,
        length: 0,
        data: Vec::new(),
        realm: vm.realm,
    }));
    let f = vm.heap.alloc(Some(object), kind);
    vm.heap.obj_mut(f).flags |= flag::CALLABLE;
    vm.def(f, n::LENGTH, 0, C);
    vm.def(f, n::NAME, "", C);
    f
}

pub fn setup(vm: &mut Vm) {
    let p = vm.heap.proto(P::Function);
    let c = vm.add_class("Function", 1, constructor, P::Function);
    vm.set_kind(c, 0);
    vm.add_fns(
        p,
        &[
            ("apply", 2, apply),
            ("bind", 1, bind),
            ("call", 1, call),
            ("toString", 0, to_string),
        ],
    );
    let a = vm.atom("[Symbol.hasInstance]");
    let h = vm.native(a, 1, has_instance, Vec::new());
    vm.def(p, sym::HAS_INSTANCE, h, 0);
    vm.intr.has_instance = h;
    let t = vm.native(n::EMPTY, 0, thrower, Vec::new());
    vm.heap.wake(t);
    let _ = vm.set_integrity(t, true);
    vm.intr.thrower = t;
    for name in [n::CALLER, n::ARGUMENTS] {
        let both = Accessor {
            get: Some(t),
            set: Some(t),
        };
        vm.def(p, name, Value::Accessor(Rc::new(both)), C | ACC);
    }
    // Constructors that have no global name.
    for (i, name, f, inner) in [
        (
            1,
            "GeneratorFunction",
            P::GeneratorFunction,
            Some(P::Generator),
        ),
        (2, "AsyncFunction", P::AsyncFunction, None),
        (
            3,
            "AsyncGeneratorFunction",
            P::AsyncGeneratorFunction,
            Some(P::AsyncGenerator),
        ),
    ] {
        let a = vm.atom(name);
        let k = vm.native(a, 1, constructor, vec![Value::Num(i as f64)]);
        vm.heap.obj_mut(k).flags |= flag::CONSTRUCTOR;
        vm.heap.wake(k);
        vm.heap.set_proto(k, Some(c));
        let p = vm.heap.proto(f);
        vm.def(k, n::PROTOTYPE, p, 0);
        vm.def(p, n::CONSTRUCTOR, k, C);
        vm.add_tag(p, name);
        if let Some(g) = inner {
            let g = vm.heap.proto(g);
            vm.def(p, n::PROTOTYPE, g, C);
            vm.def(g, n::CONSTRUCTOR, p, C);
        }
    }
}

impl Vm {
    fn set_kind(&mut self, f: ObjId, k: u8) {
        if let Kind::Native(x) = &mut self.heap.obj_mut(f).kind {
            x.data = vec![Value::Num(k as f64)];
        }
    }

    /// `new Function(…params, body)`
    fn function_from_text(&mut self, args: &[Value], kind: u8) -> Res<ObjId> {
        let mut all = Vec::new();
        for a in args {
            all.push(self.to_str(a)?);
        }
        let body = all.pop().unwrap_or(JsStr::empty());
        let list: Vec<String> = all.iter().map(JsStr::to_rust).collect();
        let list = list.join(",");
        let head = match kind {
            0 => "function",
            1 => "function*",
            2 => "async function",
            _ => "async function*",
        };
        // Each part must be right by itself: `*/` and the like can't join
        // them into something else.
        let mark = if kind & 1 == 1 { "*" } else { "" };
        let is_async = kind >= 2;
        let pre = if is_async { "async " } else { "" };
        for alone in [
            format!("{pre}function{mark} f(\n) {{\n{body}\n}}"),
            format!("{pre}function{mark} f({list}\n) {{\n}}"),
        ] {
            let t: Vec<u16> = alone.encode_utf16().collect();
            if let Err(e) = parser::parse_function(&t, &mut self.heap.atoms, is_async) {
                let s = Source::new(alone.as_str().into(), JsStr::empty());
                return self.throw_syntax(&e, &s);
            }
        }
        let text = JsStr::concat(
            &format!("{head} anonymous({list}\n) {{\n").into(),
            &JsStr::concat(&body, &"\n}".into()),
        );
        let source = self.source_within(text);
        let units = source.text.units();
        let atoms = &mut self.heap.atoms;
        let made = parser::parse_function(&units, atoms, is_async).and_then(|(p, hoisted)| {
            let info = resolve::resolve(&p, &hoisted, Mode::Script)?;
            let unit = Rc::new(Unit {
                info,
                hoisted,
                source: source.clone(),
                mode: Mode::Script,
            });
            compiler::compile_program(&p, unit, None, atoms)
        });
        let mut code = match made {
            Ok(c) => c,
            Err(e) => return self.throw_syntax(&e, &source),
        };
        code.settle(self.realm);
        let proto = code.constants.iter().find_map(|c| match c {
            Constant::Function(p) => Some(p.clone()),
            _ => None,
        });
        let proto = proto.expect("the function");
        Ok(self.make_closure(proto, NO_ENV))
    }

    /// The text of a function, as `toString` gives it.
    pub fn function_text(&mut self, f: ObjId) -> Option<JsStr> {
        if !self.heap.has_flag(f, flag::CALLABLE) {
            return None;
        }
        let name = match &self.heap.obj(f).kind {
            Kind::Function(c) => {
                let p = &c.proto;
                return Some(p.source.text.slice(p.start as usize, p.end as usize));
            }
            Kind::Native(x) => self.heap.atoms.str(x.name).to_rust(),
            _ => String::new(),
        };
        Some(format!("function {name}() {{ [native code] }}").into())
    }

    /// Arguments from an array or something like one.
    pub fn list_from_like(&mut self, v: &Value) -> Res<Vec<Value>> {
        let Value::Obj(o) = v else {
            return self.type_error("CreateListFromArrayLike called on non-object");
        };
        let x = self.heap.obj(*o);
        if x.flags & flag::ARRAY != 0
            && x.flags & flag::SPARSE == 0
            && !x.elems.iter().any(Value::is_empty)
        {
            return Ok(x.elems.clone());
        }
        if matches!(x.kind, Kind::Arguments) && !x.elems.iter().any(Value::is_empty) {
            let at = self.heap.find(*o, Key::Str(n::LENGTH));
            let x = self.heap.obj(*o);
            let len = at.and_then(|(slot, _)| x.slots[slot as usize].num());
            if len == Some(x.elems.len() as f64) {
                return Ok(x.elems.clone());
            }
        }
        let len = self.length_of(*o)?;
        if len > 4_000_000 {
            return self.range_error("Maximum call stack size exceeded");
        }
        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            let v = self.get(*o, i as u32)?;
            self.keep(&v);
            out.push(v);
        }
        Ok(out)
    }
}

fn constructor(vm: &mut Vm, a: Args) -> Res<Value> {
    let kind = vm.data(a, 0).num().unwrap_or(0.0) as u8;
    let args = vm.args_from(a, 0);
    let f = vm.function_from_text(&args, kind)?;
    vm.guard(f);
    if let Some(t) = a.target {
        if t != vm.callee(a) {
            let usual = [
                P::Function,
                P::GeneratorFunction,
                P::AsyncFunction,
                P::AsyncGeneratorFunction,
            ];
            let p = vm.proto_from(t, usual[kind as usize])?;
            vm.heap.set_proto(f, Some(p));
        }
    }
    Ok(Value::Obj(f))
}

fn thrower(vm: &mut Vm, a: Args) -> Res<Value> {
    // Old functions used to tell who called them; now they say nobody.
    if let Value::Obj(f) = vm.this(a) {
        if let Kind::Function(c) = &vm.heap.obj(f).kind {
            let p = &c.proto;
            let old = p.kind == crate::ast::FnKind::Normal;
            if old && !(p.strict || p.is_async || p.is_gen) {
                return Ok(Value::Undefined);
            }
        }
    }
    vm.type_error("'caller', 'callee', and 'arguments' properties may not be accessed on strict mode functions or the arguments objects for calls to them")
}

fn apply(vm: &mut Vm, a: Args) -> Res<Value> {
    let f = vm.this(a);
    vm.need_fn(&f)?;
    let (this, list) = (vm.arg(a, 0), vm.arg(a, 1));
    let args = if list.is_nullish() {
        Vec::new()
    } else {
        vm.list_from_like(&list)?
    };
    vm.call(&f, &this, &args)
}

fn call(vm: &mut Vm, a: Args) -> Res<Value> {
    let f = vm.this(a);
    vm.need_fn(&f)?;
    let this = vm.arg(a, 0);
    let args = vm.args_from(a, 1);
    vm.call(&f, &this, &args)
}

fn bind(vm: &mut Vm, a: Args) -> Res<Value> {
    let f = vm.this(a);
    vm.need_fn(&f)?;
    let Value::Obj(target) = f else {
        unreachable!()
    };
    let args = vm.args_from(a, 1);
    let count = args.len() as f64;
    let proto = vm.get_proto(target)?;
    let mut flags = vm.heap.obj(target).flags & (flag::CONSTRUCTOR | flag::CALLABLE);
    flags |= flag::CALLABLE;
    let b = Bound {
        target,
        this: vm.arg(a, 0),
        args,
    };
    let o = vm.alloc(proto, Kind::Bound(Box::new(b)));
    vm.heap.obj_mut(o).flags |= flags;
    let mut length = 0.0;
    if vm.has_own(target, Key::Str(n::LENGTH))? {
        if let Value::Num(l) = vm.get(target, n::LENGTH)? {
            length = match crate::conv::to_integer(l) {
                l if l.is_infinite() => l.max(0.0),
                l => (l - count).max(0.0),
            };
        }
    }
    vm.def(o, n::LENGTH, length, C);
    let name = match vm.get(target, n::NAME)? {
        Value::Str(s) => s,
        _ => JsStr::empty(),
    };
    let name = JsStr::concat(&"bound ".into(), &name);
    vm.def(o, n::NAME, name, C);
    Ok(Value::Obj(o))
}

fn to_string(vm: &mut Vm, a: Args) -> Res<Value> {
    if let Value::Obj(f) = vm.this(a) {
        if let Some(s) = vm.function_text(f) {
            return Ok(Value::Str(s));
        }
    }
    vm.type_error("Function.prototype.toString requires that 'this' be a Function")
}

fn has_instance(vm: &mut Vm, a: Args) -> Res<Value> {
    let (c, v) = (vm.this(a), vm.arg(a, 0));
    Ok(vm.has_instance(&c, &v)?.into())
}
