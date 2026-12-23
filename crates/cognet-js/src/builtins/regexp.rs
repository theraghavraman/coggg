//! `RegExp`.

use super::array::Builder;
use super::string::substitute;
use super::*;
use crate::regexp::Captures;
use crate::string::{JsStr, MAX_LEN};
use crate::vm::LastMatch;

pub fn setup(vm: &mut Vm) {
    let c = vm.add_class("RegExp", 2, constructor, P::RegExp);
    vm.intr.regexp = c;
    vm.add_getter(c, sym::SPECIES, "[Symbol.species]", return_this);
    vm.add_fns(c, &[("escape", 1, escape)]);
    old_names(vm, c);
    let p = vm.heap.proto(P::RegExp);
    vm.intr.regexp_exec = vm.add_fn(p, "exec", 1, exec);
    vm.add_fns(
        p,
        &[
            ("test", 1, test),
            ("toString", 0, to_string),
            ("compile", 2, compile),
        ],
    );
    vm.add_getter(p, n::FLAGS, "flags", flags);
    vm.add_getter(p, n::SOURCE, "source", source);
    vm.add_getter(p, n::GLOBAL, "global", |vm, a| one_flag(vm, a, b'g'));
    vm.add_getter(p, n::IGNORE_CASE, "ignoreCase", |vm, a| {
        one_flag(vm, a, b'i')
    });
    vm.add_getter(p, n::MULTILINE, "multiline", |vm, a| one_flag(vm, a, b'm'));
    vm.add_getter(p, n::DOT_ALL, "dotAll", |vm, a| one_flag(vm, a, b's'));
    vm.add_getter(p, n::UNICODE, "unicode", |vm, a| one_flag(vm, a, b'u'));
    vm.add_getter(p, n::UNICODE_SETS, "unicodeSets", |vm, a| {
        one_flag(vm, a, b'v')
    });
    vm.add_getter(p, n::STICKY, "sticky", |vm, a| one_flag(vm, a, b'y'));
    vm.add_getter(p, n::HAS_INDICES, "hasIndices", |vm, a| {
        one_flag(vm, a, b'd')
    });
    vm.add_sym_fn(p, sym::MATCH, "[Symbol.match]", 1, match_);
    vm.add_sym_fn(p, sym::MATCH_ALL, "[Symbol.matchAll]", 1, match_all);
    vm.add_sym_fn(p, sym::REPLACE, "[Symbol.replace]", 2, replace);
    vm.add_sym_fn(p, sym::SEARCH, "[Symbol.search]", 1, search);
    vm.add_sym_fn(p, sym::SPLIT, "[Symbol.split]", 2, split);
    let i = vm.heap.proto(P::RegExpStringIterator);
    vm.add_fn(i, "next", 0, iter_next);
    vm.add_tag(i, "RegExp String Iterator");
}

impl Vm {
    pub fn new_regexp(&mut self, proto: ObjId, body: &JsStr, flags: &JsStr) -> Res<ObjId> {
        let program = self.regex_program(body, flags)?;
        let r = RegExp {
            source: body.clone(),
            flags: flags.clone(),
            program,
        };
        let o = self.alloc(Some(proto), Kind::RegExp(Box::new(r)));
        self.def(o, n::LAST_INDEX, 0, W);
        Ok(o)
    }

    fn regexp(&self, o: ObjId) -> Option<&RegExp> {
        match &self.heap.obj(o).kind {
            Kind::RegExp(r) => Some(r),
            _ => None,
        }
    }

    pub fn is_regexp(&mut self, v: &Value) -> Res<bool> {
        let Value::Obj(o) = v else { return Ok(false) };
        let m = self.get(*o, sym::MATCH)?;
        if !m.is_undefined() {
            return Ok(m.truthy());
        }
        Ok(self.regexp(*o).is_some())
    }

    /// The usual `exec`, giving only the places. Looks after `lastIndex`.
    fn raw_exec(&mut self, o: ObjId, s: &JsStr) -> Res<Option<Captures>> {
        let last = self.get(o, n::LAST_INDEX)?;
        let last = self.to_length(&last)?;
        let Some(r) = self.regexp(o) else {
            return Ok(None);
        };
        let p = r.program.clone();
        let f = p.flags;
        let counts = f.global || f.sticky;
        let from = if counts { last } else { 0.0 };
        let found = if from > s.len() as f64 {
            None
        } else {
            self.regex_match(&p, s, from as usize)?
        };
        if counts {
            let to = match &found {
                Some(c) => c[0].map_or(0, |c| c.1),
                None => 0,
            };
            self.put(o, n::LAST_INDEX, to.into())?;
        }
        Ok(found)
    }

    /// The array `exec` gives.
    fn match_array(&mut self, o: ObjId, s: &JsStr, c: &Captures) -> ObjId {
        let p = match self.regexp(o) {
            Some(r) => r.program.clone(),
            None => return o,
        };
        let part = |r: &Option<(usize, usize)>| match r {
            Some((a, b)) => Value::Str(s.slice(*a, *b)),
            None => Value::Undefined,
        };
        let out = self.new_array(c.iter().map(part).collect());
        let at = c[0].map_or(0, |c| c.0);
        self.def(out, n::INDEX, at, WEC);
        self.def(out, n::INPUT, s.clone(), WEC);
        let groups = self.group_object(&p, c, |_, r| part(r));
        self.def(out, n::GROUPS, groups, WEC);
        if p.flags.indices {
            let pair = |vm: &mut Vm, r: &Option<(usize, usize)>| match r {
                Some((a, b)) => Value::Obj(vm.new_array(vec![(*a).into(), (*b).into()])),
                None => Value::Undefined,
            };
            let all = c.iter().map(|r| pair(self, r)).collect();
            let list = self.new_array(all);
            let groups = self.group_object(&p, c, pair);
            self.def(list, n::GROUPS, groups, WEC);
            self.def(out, n::INDICES, list, WEC);
        }
        out
    }

    fn group_object(
        &mut self,
        p: &crate::regexp::Program,
        c: &Captures,
        value: impl Fn(&mut Vm, &Option<(usize, usize)>) -> Value,
    ) -> Value {
        if p.names.is_empty() {
            return Value::Undefined;
        }
        let o = self.alloc(None, Kind::Ordinary);
        for (name, places) in &p.names {
            let r = places.iter().find_map(|i| c[*i]);
            let v = value(self, &r);
            let k = self.heap.atoms.intern(name);
            self.def(o, k, v, WEC);
        }
        Value::Obj(o)
    }

    /// Whether `exec` and the flags are the usual ones, so that nothing of
    /// the program can notice a shorter way.
    fn plain_regexp(&mut self, o: ObjId) -> bool {
        if self.regexp(o).is_none() {
            return false;
        }
        let p = self.heap.proto(P::RegExp);
        if self.heap.proto_of(o) != Some(p) || self.heap.obj(o).slots.len() != 1 {
            return false;
        }
        let last = &self.heap.obj(o).slots[0];
        if !matches!(last, Value::Num(_)) {
            return false;
        }
        // Checked again only when something behind it changed.
        if self.regexp_epoch == self.heap.epoch {
            return true;
        }
        let exec = match self.heap.find(p, Key::Str(n::EXEC)) {
            Some((slot, _)) => self.heap.obj(p).slots[slot as usize].obj(),
            None => None,
        };
        let mut usual = exec == Some(self.intr.regexp_exec);
        for k in [
            n::FLAGS,
            n::GLOBAL,
            n::UNICODE,
            n::UNICODE_SETS,
            n::STICKY,
            n::HAS_INDICES,
            n::IGNORE_CASE,
            n::MULTILINE,
            n::DOT_ALL,
        ] {
            let g = match self.heap.find(p, Key::Str(k)) {
                Some((slot, _)) => match &self.heap.obj(p).slots[slot as usize] {
                    Value::Accessor(a) => a.get,
                    _ => None,
                },
                None => None,
            };
            usual &= g.is_some_and(|g| {
                matches!(&self.heap.obj(g).kind, Kind::Native(x)
                    if self.heap.atoms.str(x.name).to_rust().starts_with("get "))
            });
        }
        if usual {
            self.regexp_epoch = self.heap.epoch;
        }
        usual
    }
}

fn this_object(vm: &mut Vm, a: Args, name: &str) -> Res<ObjId> {
    match vm.this(a) {
        Value::Obj(o) => Ok(o),
        v => {
            let v = vm.show(&v);
            vm.type_error(&format!(
                "RegExp.prototype.{name} called on incompatible receiver {v}"
            ))
        }
    }
}

/// `exec`, also one the program put there.
fn run_exec(vm: &mut Vm, o: ObjId, s: &JsStr) -> Res<Value> {
    let f = vm.get(o, n::EXEC)?;
    if f.obj() != Some(vm.intr.regexp_exec) && vm.callable(&f) {
        let r = vm.call(&f, &Value::Obj(o), &[Value::Str(s.clone())])?;
        if r.obj().is_none() && !matches!(r, Value::Null) {
            return vm.type_error("object null or function expected from exec");
        }
        return Ok(r);
    }
    if vm.regexp(o).is_none() {
        let v = vm.show(&Value::Obj(o));
        return vm.type_error(&format!(
            "RegExp.prototype.exec called on incompatible receiver {v}"
        ));
    }
    Ok(match vm.raw_exec(o, s)? {
        Some(c) => Value::Obj(vm.match_array(o, s, &c)),
        None => Value::Null,
    })
}

fn constructor(vm: &mut Vm, a: Args) -> Res<Value> {
    let (p, f) = (vm.arg(a, 0), vm.arg(a, 1));
    let is = vm.is_regexp(&p)?;
    let mut target = a.target;
    if target.is_none() {
        let me = vm.callee(a);
        target = Some(me);
        if let (true, true, Value::Obj(o)) = (is, f.is_undefined(), &p) {
            if vm.get(*o, n::CONSTRUCTOR)?.obj() == Some(me) {
                return Ok(p);
            }
        }
    }
    let (mut body, mut flags) = (p.clone(), f.clone());
    if let Value::Obj(o) = p {
        if let Some(r) = vm.regexp(o) {
            body = Value::Str(r.source.clone());
            if f.is_undefined() {
                flags = Value::Str(r.flags.clone());
            }
        } else if is {
            body = vm.get(o, n::SOURCE)?;
            if f.is_undefined() {
                flags = vm.get(o, n::FLAGS)?;
            }
        }
    }
    let proto = vm.proto_from(target.unwrap_or(vm.global), P::RegExp)?;
    let text = |vm: &mut Vm, v: &Value| {
        if v.is_undefined() {
            Ok(JsStr::empty())
        } else {
            vm.to_str(v)
        }
    };
    let body = text(vm, &body)?;
    let flags = text(vm, &flags)?;
    Ok(Value::Obj(vm.new_regexp(proto, &body, &flags)?))
}

fn compile(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_object(vm, a, "compile")?;
    if vm.regexp(o).is_none() {
        return vm.wrong_this(a, "RegExp.prototype.compile");
    }
    // An old function, kept for the plain class only.
    if vm.heap.proto_of(o) != Some(vm.heap.proto(P::RegExp)) {
        return vm.type_error("RegExp.prototype.compile doesn't work on other classes");
    }
    let (p, f) = (vm.arg(a, 0), vm.arg(a, 1));
    let other = p
        .obj()
        .and_then(|x| vm.regexp(x).map(|r| (r.source.clone(), r.flags.clone())));
    let (body, flags) = match other {
        Some(_) if !f.is_undefined() => {
            return vm.type_error("Cannot supply flags when constructing one RegExp from another");
        }
        Some(x) => x,
        None => {
            let b = if p.is_undefined() {
                "".into()
            } else {
                vm.to_str(&p)?
            };
            let f = if f.is_undefined() {
                "".into()
            } else {
                vm.to_str(&f)?
            };
            (b, f)
        }
    };
    let program = vm.regex_program(&body, &flags)?;
    if let Kind::RegExp(r) = &mut vm.heap.obj_mut(o).kind {
        (r.source, r.flags, r.program) = (body, flags, program);
    }
    vm.put(o, n::LAST_INDEX, 0.into())?;
    Ok(Value::Obj(o))
}

/// Make any text safe to put into a regular expression.
fn escape(vm: &mut Vm, a: Args) -> Res<Value> {
    let Value::Str(s) = vm.arg(a, 0) else {
        return vm.type_error("RegExp.escape requires a string");
    };
    let mut out = Builder::default();
    let u = s.units();
    let mut i = 0;
    while i < u.len() {
        let (c, size) = s.code_point_at(i);
        let one = s.slice(i, i + size);
        let ch = char::from_u32(c);
        if i == 0 && ch.is_some_and(|c| c.is_ascii_alphanumeric()) {
            out.push_str(&format!("\\x{c:02x}"));
        } else {
            match ch {
                Some(c) if "^$\\.*+?()[]{}|/".contains(c) => {
                    out.push_str("\\");
                    out.push(&one);
                }
                Some('\t') => out.push_str("\\t"),
                Some('\n') => out.push_str("\\n"),
                Some('\u{b}') => out.push_str("\\v"),
                Some('\u{c}') => out.push_str("\\f"),
                Some('\r') => out.push_str("\\r"),
                Some(x)
                    if ",-=<>#&!%:;@~'`\"".contains(x)
                        || crate::conv::trimmed(&one, true, false).0 > 0 =>
                {
                    if c < 256 {
                        out.push_str(&format!("\\x{c:02x}"));
                    } else {
                        out.push_str(&format!("\\u{c:04x}"));
                    }
                }
                None => out.push_str(&format!("\\u{c:04x}")),
                _ => out.push(&one),
            }
        }
        i += size;
    }
    Ok(Value::Str(out.finish()))
}

/// `RegExp.$1` and its kin, what the last search found. Old, and still used.
fn old_names(vm: &mut Vm, c: ObjId) {
    fn check(vm: &mut Vm, a: Args) -> Res<()> {
        let real = vm.intr.regexp;
        match vm.this(a) {
            Value::Obj(o) if o == real => Ok(()),
            _ => vm.throw(P::TypeError, "Only the RegExp constructor itself has this"),
        }
    }
    fn piece(vm: &mut Vm, a: Args, of: fn(&LastMatch) -> (usize, usize)) -> Res<Value> {
        check(vm, a)?;
        let (from, to) = of(&vm.last_match);
        Ok(Value::Str(vm.last_match.text.slice(from, to)))
    }
    fn group<const I: usize>(vm: &mut Vm, a: Args) -> Res<Value> {
        piece(vm, a, |m| m.parts[I])
    }
    let groups: [NativeFn; 9] = [
        group::<1>, group::<2>, group::<3>, group::<4>, group::<5>, group::<6>, group::<7>,
        group::<8>, group::<9>,
    ];
    for (i, f) in groups.into_iter().enumerate() {
        let name = format!("${}", i + 1);
        let k = vm.atom(&name);
        vm.add_getter(c, k, &name, f);
    }
    let others: [(&str, &str, NativeFn); 4] = [
        ("lastMatch", "$&", group::<0>),
        ("lastParen", "$+", |vm, a| piece(vm, a, |m| m.last)),
        ("leftContext", "$`", |vm, a| {
            piece(vm, a, |m| (0, m.parts[0].0))
        }),
        ("rightContext", "$'", |vm, a| {
            piece(vm, a, |m| (m.parts[0].1, m.text.len()))
        }),
    ];
    for (long, short, f) in others {
        for name in [long, short] {
            let k = vm.atom(name);
            vm.add_getter(c, k, long, f);
        }
    }
    let get: NativeFn = |vm, a| {
        check(vm, a)?;
        Ok(Value::Str(vm.last_match.input.clone()))
    };
    let set: NativeFn = |vm, a| {
        check(vm, a)?;
        let v = vm.arg(a, 0);
        vm.last_match.input = vm.to_str(&v)?;
        Ok(Value::Undefined)
    };
    for name in ["input", "$_"] {
        let k = vm.atom(name);
        vm.add_accessor(c, k, "input", get, Some(set));
    }
}

fn exec(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = match vm.this(a) {
        Value::Obj(o) if vm.regexp(o).is_some() => o,
        _ => return vm.wrong_this(a, "RegExp.prototype.exec"),
    };
    let v = vm.arg(a, 0);
    let s = vm.to_str(&v)?;
    Ok(match vm.raw_exec(o, &s)? {
        Some(c) => Value::Obj(vm.match_array(o, &s, &c)),
        None => Value::Null,
    })
}

fn test(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_object(vm, a, "test")?;
    let v = vm.arg(a, 0);
    let s = vm.to_str(&v)?;
    if vm.plain_regexp(o) {
        return Ok(vm.raw_exec(o, &s)?.is_some().into());
    }
    let r = run_exec(vm, o, &s)?;
    Ok((!matches!(r, Value::Null)).into())
}

fn to_string(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_object(vm, a, "toString")?;
    let s = vm.get(o, n::SOURCE)?;
    let s = vm.to_str(&s)?;
    let f = vm.get(o, n::FLAGS)?;
    let f = vm.to_str(&f)?;
    let s = JsStr::concat(&"/".into(), &s);
    Ok(Value::Str(JsStr::concat(
        &JsStr::concat(&s, &"/".into()),
        &f,
    )))
}

fn flags(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_object(vm, a, "flags")?;
    let mut out = String::new();
    for (k, c) in [
        (n::HAS_INDICES, 'd'),
        (n::GLOBAL, 'g'),
        (n::IGNORE_CASE, 'i'),
        (n::MULTILINE, 'm'),
        (n::DOT_ALL, 's'),
        (n::UNICODE, 'u'),
        (n::UNICODE_SETS, 'v'),
        (n::STICKY, 'y'),
    ] {
        if vm.get(o, k)?.truthy() {
            out.push(c);
        }
    }
    Ok(out.into())
}

fn one_flag(vm: &mut Vm, a: Args, c: u8) -> Res<Value> {
    if let Value::Obj(o) = vm.this(a) {
        if let Some(r) = vm.regexp(o) {
            return Ok(r.flags.units().contains(&(c as u16)).into());
        }
        if o == vm.heap.proto(P::RegExp) {
            return Ok(Value::Undefined);
        }
    }
    vm.wrong_this(a, "RegExp flag getter")
}

fn source(vm: &mut Vm, a: Args) -> Res<Value> {
    if let Value::Obj(o) = vm.this(a) {
        if let Some(r) = vm.regexp(o) {
            return Ok(Value::Str(shown_source(&r.source)));
        }
        if o == vm.heap.proto(P::RegExp) {
            return Ok("(?:)".into());
        }
    }
    vm.wrong_this(a, "RegExp.prototype.source getter")
}

/// The body so that it can stand between two slashes.
pub fn shown_source(s: &JsStr) -> JsStr {
    if s.is_empty() {
        return "(?:)".into();
    }
    let u = s.units();
    let mut out: Vec<u16> = Vec::with_capacity(u.len());
    let (mut class, mut i, mut changed) = (false, 0, false);
    while i < u.len() {
        let c = u[i];
        let named = |c: u16| match c {
            10 => Some("\\n"),
            13 => Some("\\r"),
            0x2028 => Some("\\u2028"),
            0x2029 => Some("\\u2029"),
            _ => None,
        };
        if c == b'\\' as u16 && i + 1 < u.len() {
            match named(u[i + 1]) {
                Some(t) => {
                    out.extend(t.encode_utf16());
                    changed = true;
                }
                None => out.extend([c, u[i + 1]]),
            }
            i += 2;
            continue;
        }
        match c {
            91 => class = true,
            93 => class = false,
            _ => {}
        }
        if c == b'/' as u16 && !class {
            out.extend([92, 47]);
            changed = true;
        } else if let Some(t) = named(c) {
            out.extend(t.encode_utf16());
            changed = true;
        } else {
            out.push(c);
        }
        i += 1;
    }
    if changed {
        JsStr::from_units(&out)
    } else {
        s.clone()
    }
}

fn advance(s: &JsStr, i: f64, full: bool) -> f64 {
    if full && i < s.len() as f64 {
        return i + s.code_point_at(i as usize).1 as f64;
    }
    i + 1.0
}

/// After an empty match, go one further.
fn bump(vm: &mut Vm, o: ObjId, s: &JsStr, full: bool) -> Res<()> {
    let i = vm.get(o, n::LAST_INDEX)?;
    let i = vm.to_length(&i)?;
    vm.put(o, n::LAST_INDEX, Value::Num(advance(s, i, full)))
}

fn has_flag(f: &JsStr, c: u8) -> bool {
    f.units().contains(&(c as u16))
}

fn flags_of(vm: &mut Vm, o: ObjId) -> Res<JsStr> {
    let f = vm.get(o, n::FLAGS)?;
    vm.to_str(&f)
}

/// All matches of a plain expression with the `g` flag. `f` gets the places.
fn all_matches(
    vm: &mut Vm,
    o: ObjId,
    s: &JsStr,
    mut f: impl FnMut(&mut Vm, Captures) -> Res<()>,
) -> Res<()> {
    let Some(r) = vm.regexp(o) else { return Ok(()) };
    let p = r.program.clone();
    vm.put(o, n::LAST_INDEX, 0.into())?;
    let mut at = 0;
    while at <= s.len() {
        vm.tick(1)?;
        let Some(c) = vm.regex_match(&p, s, at)? else {
            break;
        };
        let (from, to) = c[0].unwrap_or((at, at));
        f(vm, c)?;
        at = if to == from {
            advance(s, to as f64, p.flags.full()) as usize
        } else {
            to
        };
    }
    Ok(())
}

fn match_(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_object(vm, a, "[Symbol.match]")?;
    let v = vm.arg(a, 0);
    let s = vm.to_str(&v)?;
    let plain = vm.plain_regexp(o);
    if plain && vm.regexp(o).is_some_and(|r| r.program.flags.global) {
        let mut out = Vec::new();
        all_matches(vm, o, &s, |_, c| {
            let (x, y) = c[0].unwrap_or_default();
            out.push(Value::Str(s.slice(x, y)));
            Ok(())
        })?;
        if out.is_empty() {
            return Ok(Value::Null);
        }
        return Ok(Value::Obj(vm.new_array(out)));
    }
    let f = flags_of(vm, o)?;
    if !has_flag(&f, b'g') {
        return run_exec(vm, o, &s);
    }
    let full = has_flag(&f, b'u') || has_flag(&f, b'v');
    vm.put(o, n::LAST_INDEX, 0.into())?;
    let mut out = Vec::new();
    loop {
        vm.tick(1)?;
        let Value::Obj(r) = run_exec(vm, o, &s)? else {
            break;
        };
        let m = vm.get(r, 0u32)?;
        let m = vm.to_str(&m)?;
        if m.is_empty() {
            bump(vm, o, &s, full)?;
        }
        out.push(Value::Str(m));
    }
    if out.is_empty() {
        return Ok(Value::Null);
    }
    Ok(Value::Obj(vm.new_array(out)))
}

fn match_all(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_object(vm, a, "[Symbol.matchAll]")?;
    let v = vm.arg(a, 0);
    let s = vm.to_str(&v)?;
    let usual = vm.intr.regexp;
    let c = vm.species(o, usual)?;
    let f = flags_of(vm, o)?;
    let r = vm.construct(c, &[Value::Obj(o), Value::Str(f.clone())], c)?;
    let last = vm.get(o, n::LAST_INDEX)?;
    let last = vm.to_length(&last)?;
    if let Value::Obj(r) = r {
        vm.put(r, n::LAST_INDEX, Value::Num(last))?;
    }
    let i = RegExpIter {
        regexp: r,
        text: s,
        global: has_flag(&f, b'g'),
        full: has_flag(&f, b'u') || has_flag(&f, b'v'),
        done: false,
    };
    Ok(Value::Obj(vm.alloc_as(
        P::RegExpStringIterator,
        Kind::RegExpIter(Box::new(i)),
    )))
}

fn iter_next(vm: &mut Vm, a: Args) -> Res<Value> {
    let this = vm.this(a);
    let state = match &this {
        Value::Obj(o) => match &vm.heap.obj(*o).kind {
            Kind::RegExpIter(i) => Some((
                *o,
                i.regexp.clone(),
                i.text.clone(),
                i.global,
                i.full,
                i.done,
            )),
            _ => None,
        },
        _ => None,
    };
    let Some((it, r, s, global, full, done)) = state else {
        return vm.wrong_this(a, "%RegExpStringIterator%.prototype.next");
    };
    let finish = |vm: &mut Vm| {
        if let Kind::RegExpIter(i) = &mut vm.heap.obj_mut(it).kind {
            i.done = true;
        }
    };
    let Value::Obj(r) = r else {
        return Ok(vm.iter_result(Value::Undefined, true));
    };
    if done {
        return Ok(vm.iter_result(Value::Undefined, true));
    }
    let m = run_exec(vm, r, &s)?;
    let Value::Obj(x) = m else {
        finish(vm);
        return Ok(vm.iter_result(Value::Undefined, true));
    };
    if !global {
        finish(vm);
        return Ok(vm.iter_result(m, false));
    }
    let t = vm.get(x, 0u32)?;
    if vm.to_str(&t)?.is_empty() {
        bump(vm, r, &s, full)?;
    }
    Ok(vm.iter_result(m, false))
}

fn search(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_object(vm, a, "[Symbol.search]")?;
    let v = vm.arg(a, 0);
    let s = vm.to_str(&v)?;
    let before = vm.get(o, n::LAST_INDEX)?;
    if !before.same_value(&Value::Num(0.0)) {
        vm.put(o, n::LAST_INDEX, 0.into())?;
    }
    let r = run_exec(vm, o, &s)?;
    let now = vm.get(o, n::LAST_INDEX)?;
    if !now.same_value(&before) {
        vm.put(o, n::LAST_INDEX, before)?;
    }
    match r {
        Value::Obj(r) => vm.get(r, n::INDEX),
        _ => Ok((-1).into()),
    }
}

fn replace(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_object(vm, a, "[Symbol.replace]")?;
    let v = vm.arg(a, 0);
    let s = vm.to_str(&v)?;
    let mut f = vm.arg(a, 1);
    let is_fn = vm.callable(&f);
    if !is_fn {
        f = Value::Str(vm.to_str(&f)?);
    }
    if vm.plain_regexp(o) {
        return replace_plain(vm, o, &s, &f, is_fn);
    }
    let flags = flags_of(vm, o)?;
    let global = has_flag(&flags, b'g');
    let full = has_flag(&flags, b'u') || has_flag(&flags, b'v');
    if global {
        vm.put(o, n::LAST_INDEX, 0.into())?;
    }
    let mut results = Vec::new();
    loop {
        vm.tick(1)?;
        let Value::Obj(r) = run_exec(vm, o, &s)? else {
            break;
        };
        vm.guard(r);
        results.push(r);
        if !global {
            break;
        }
        let m = vm.get(r, 0u32)?;
        if vm.to_str(&m)?.is_empty() {
            bump(vm, o, &s, full)?;
        }
    }
    let mut out = Builder::default();
    let mut next = 0;
    for r in results {
        vm.tick(1)?;
        let count = vm.length_of(r)?.max(1) - 1;
        let m = vm.get(r, 0u32)?;
        let m = vm.to_str(&m)?;
        let at = vm.get(r, n::INDEX)?;
        let at = vm.to_integer(&at)?.clamp(0.0, s.len() as f64) as usize;
        let mut groups = Vec::new();
        for i in 1..=count {
            let mut g = vm.get(r, i as u32)?;
            if !g.is_undefined() {
                g = Value::Str(vm.to_str(&g)?);
            }
            groups.push(g);
        }
        let mut named = vm.get(r, n::GROUPS)?;
        let mut part = Builder::default();
        if is_fn {
            let mut args = vec![Value::Str(m.clone())];
            args.extend(groups);
            args.extend([at.into(), Value::Str(s.clone())]);
            if !named.is_undefined() {
                args.push(named);
            }
            let r = vm.call(&f, &Value::Undefined, &args)?;
            part.push(&vm.to_str(&r)?);
        } else if let Value::Str(with) = &f {
            if !named.is_undefined() {
                named = Value::Obj(vm.to_object(&named)?);
            }
            substitute(vm, &mut part, with, &s, at, &m, &groups, &named)?;
        }
        if at >= next {
            out.push(&s.slice(next, at));
            out.push(&part.finish());
            next = at + m.len();
        }
        if out.len() > MAX_LEN {
            return vm.range_error("Invalid string length");
        }
    }
    if next < s.len() {
        out.push(&s.slice(next, s.len()));
    }
    Ok(Value::Str(out.finish()))
}

/// The same when nothing can notice that `exec` isn't called.
fn replace_plain(vm: &mut Vm, o: ObjId, s: &JsStr, f: &Value, is_fn: bool) -> Res<Value> {
    let Some(r) = vm.regexp(o) else {
        return Ok(Value::Undefined);
    };
    let p = r.program.clone();
    let mut found = Vec::new();
    if p.flags.global {
        all_matches(vm, o, s, |_, c| {
            found.push(c);
            Ok(())
        })?;
    } else {
        found.extend(vm.raw_exec(o, s)?);
    }
    if found.is_empty() {
        return Ok(Value::Str(s.clone()));
    }
    let mut out = Builder::default();
    let mut next = 0;
    let part = |r: &Option<(usize, usize)>| match r {
        Some((a, b)) => Value::Str(s.slice(*a, *b)),
        None => Value::Undefined,
    };
    for c in found {
        let (from, to) = c[0].unwrap_or_default();
        out.push(&s.slice(next, from));
        next = to;
        if is_fn {
            let mut args: Vec<Value> = c.iter().map(part).collect();
            args.extend([from.into(), Value::Str(s.clone())]);
            let named = vm.group_object(&p, &c, |_, r| part(r));
            if !named.is_undefined() {
                args.push(named);
            }
            let r = vm.call(f, &Value::Undefined, &args)?;
            out.push(&vm.to_str(&r)?);
        } else if let Value::Str(with) = f {
            if with.index_of(&"$".into(), 0).is_none() {
                out.push(with);
            } else {
                let groups: Vec<Value> = c[1..].iter().map(part).collect();
                let named = vm.group_object(&p, &c, |_, r| part(r));
                substitute(
                    vm,
                    &mut out,
                    with,
                    s,
                    from,
                    &s.slice(from, to),
                    &groups,
                    &named,
                )?;
            }
        }
        if out.len() > MAX_LEN {
            return vm.range_error("Invalid string length");
        }
    }
    out.push(&s.slice(next, s.len()));
    Ok(Value::Str(out.finish()))
}

fn split(vm: &mut Vm, a: Args) -> Res<Value> {
    let o = this_object(vm, a, "[Symbol.split]")?;
    let v = vm.arg(a, 0);
    let s = vm.to_str(&v)?;
    let usual = vm.intr.regexp;
    let c = vm.species(o, usual)?;
    if c == usual && vm.plain_regexp(o) {
        return split_plain(vm, a, o, &s);
    }
    let f = flags_of(vm, o)?;
    let full = has_flag(&f, b'u') || has_flag(&f, b'v');
    let f = if has_flag(&f, b'y') {
        f
    } else {
        JsStr::concat(&f, &"y".into())
    };
    let r = vm.construct(c, &[Value::Obj(o), Value::Str(f)], c)?;
    let Value::Obj(r) = r else {
        return vm.type_error("RegExp species did not construct an object");
    };
    let l = vm.arg(a, 1);
    let limit = if l.is_undefined() {
        u32::MAX
    } else {
        vm.to_uint32(&l)?
    } as usize;
    let mut out = Vec::new();
    if limit == 0 {
        return Ok(Value::Obj(vm.new_array(out)));
    }
    if s.is_empty() {
        if matches!(run_exec(vm, r, &s)?, Value::Null) {
            out.push(Value::Str(s));
        }
        return Ok(Value::Obj(vm.new_array(out)));
    }
    let (mut from, mut at) = (0usize, 0f64);
    while at < s.len() as f64 {
        vm.tick(1)?;
        vm.put(r, n::LAST_INDEX, Value::Num(at))?;
        let m = run_exec(vm, r, &s)?;
        let Value::Obj(m) = m else {
            at = advance(&s, at, full);
            continue;
        };
        let end = vm.get(r, n::LAST_INDEX)?;
        let end = vm.to_length(&end)?.min(s.len() as f64) as usize;
        if end == from {
            at = advance(&s, at, full);
            continue;
        }
        out.push(Value::Str(s.slice(from, at as usize)));
        if out.len() >= limit {
            return Ok(Value::Obj(vm.new_array(out)));
        }
        from = end;
        for i in 1..vm.length_of(m)? {
            let v = vm.get(m, i as u32)?;
            vm.keep(&v);
            out.push(v);
            if out.len() >= limit {
                return Ok(Value::Obj(vm.new_array(out)));
            }
        }
        at = from as f64;
    }
    out.push(Value::Str(s.slice(from, s.len())));
    Ok(Value::Obj(vm.new_array(out)))
}

fn split_plain(vm: &mut Vm, a: Args, o: ObjId, s: &JsStr) -> Res<Value> {
    let Some(r) = vm.regexp(o) else {
        return Ok(Value::Undefined);
    };
    let (body, old) = (r.source.clone(), r.flags.clone());
    let l = vm.arg(a, 1);
    let limit = if l.is_undefined() {
        u32::MAX
    } else {
        vm.to_uint32(&l)?
    } as usize;
    // Without `y` and `g` it finds the next place itself.
    let keep: Vec<u16> = old
        .units()
        .into_iter()
        .filter(|c| !matches!(*c, 121 | 103))
        .collect();
    let p = vm.regex_program(&body, &JsStr::from_units(&keep))?;
    let mut out = Vec::new();
    if limit == 0 {
        return Ok(Value::Obj(vm.new_array(out)));
    }
    if s.is_empty() {
        if vm.regex_match(&p, s, 0)?.is_none() {
            out.push(Value::Str(s.clone()));
        }
        return Ok(Value::Obj(vm.new_array(out)));
    }
    let (mut from, mut at) = (0, 0);
    while at < s.len() {
        vm.tick(1)?;
        let Some(c) = vm.regex_match(&p, s, at)? else {
            break;
        };
        let (x, y) = c[0].unwrap_or_default();
        if x >= s.len() {
            break;
        }
        if y == from {
            at = advance(s, x.max(at) as f64, p.flags.full()) as usize;
            continue;
        }
        out.push(Value::Str(s.slice(from, x)));
        if out.len() >= limit {
            return Ok(Value::Obj(vm.new_array(out)));
        }
        for r in &c[1..] {
            out.push(match r {
                Some((a, b)) => Value::Str(s.slice(*a, *b)),
                None => Value::Undefined,
            });
            if out.len() >= limit {
                return Ok(Value::Obj(vm.new_array(out)));
            }
        }
        from = y;
        at = y;
    }
    out.push(Value::Str(s.slice(from, s.len())));
    Ok(Value::Obj(vm.new_array(out)))
}
