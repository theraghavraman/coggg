//! `JSON`.

use super::array::Builder;
use super::*;
use crate::string::{Flat, JsStr, MAX_LEN};

pub fn setup(vm: &mut Vm) {
    let o = vm.new_object();
    let g = vm.global;
    vm.def(g, n::C_JSON, o, WC);
    vm.add_tag(o, "JSON");
    vm.add_fns(
        o,
        &[
            ("isRawJSON", 1, |vm, a| {
                let v = vm.arg(a, 0);
                Ok(is_raw(vm, &v).is_some().into())
            }),
            ("parse", 2, parse),
            ("rawJSON", 1, raw),
            ("stringify", 3, stringify),
        ],
    );
}

// ---- reading ----

trait Text {
    fn at(&self, i: usize) -> u16;
    fn size(&self) -> usize;
    fn part(&self, a: usize, b: usize) -> JsStr;
}
impl Text for [u8] {
    #[inline(always)]
    fn at(&self, i: usize) -> u16 {
        self.get(i).map_or(0, |c| *c as u16)
    }
    fn size(&self) -> usize {
        self.len()
    }
    fn part(&self, a: usize, b: usize) -> JsStr {
        JsStr::from_latin1(self[a..b].to_vec())
    }
}
impl Text for [u16] {
    #[inline(always)]
    fn at(&self, i: usize) -> u16 {
        self.get(i).copied().unwrap_or(0)
    }
    fn size(&self) -> usize {
        self.len()
    }
    fn part(&self, a: usize, b: usize) -> JsStr {
        JsStr::from_units(&self[a..b])
    }
}

/// Where simple values stood in the text, for the function that looks at
/// each value.
enum Seen {
    Plain(Value, JsStr),
    Array(Vec<Seen>),
    Object(Vec<(Key, Seen)>),
}

struct Reader<'a, T: Text + ?Sized> {
    t: &'a T,
    i: usize,
    vm: &'a mut Vm,
    /// Note where values stood.
    note: bool,
    scratch: Vec<u16>,
}

impl<T: Text + ?Sized> Reader<'_, T> {
    fn space(&mut self) {
        while matches!(self.t.at(self.i), 32 | 9 | 10 | 13) {
            self.i += 1;
        }
    }

    fn fail<R>(&mut self) -> Res<R> {
        if self.i >= self.t.size() {
            return self.vm.syntax_error("Unexpected end of JSON input");
        }
        let c = self.t.part(self.i, self.i + 1).to_rust();
        let all = self.t.size();
        let from = self.i.saturating_sub(10);
        let near = self.t.part(from, (self.i + 10).min(all)).to_rust();
        let i = self.i;
        self.vm.syntax_error(&format!(
            "Unexpected token '{c}', \"{near}\" is not valid JSON at position {i}"
        ))
    }

    fn value(&mut self) -> Res<(Value, Option<Seen>)> {
        if crate::stack::low() {
            return self.vm.range_error("Maximum call stack size exceeded");
        }
        self.vm.tick(1)?;
        self.space();
        let from = self.i;
        let v = match self.t.at(self.i) as u8 {
            _ if self.t.at(self.i) > 127 => return self.fail(),
            b'{' => return self.object(),
            b'[' => return self.array(),
            b'"' => {
                self.i += 1;
                Value::Str(self.string()?)
            }
            b'-' | b'0'..=b'9' => self.number()?,
            b't' => self.word("true", Value::Bool(true))?,
            b'f' => self.word("false", Value::Bool(false))?,
            b'n' => self.word("null", Value::Null)?,
            _ => return self.fail(),
        };
        let seen = self
            .note
            .then(|| Seen::Plain(v.clone(), self.t.part(from, self.i)));
        Ok((v, seen))
    }

    fn word(&mut self, w: &str, v: Value) -> Res<Value> {
        for b in w.bytes() {
            if self.t.at(self.i) != b as u16 {
                return self.fail();
            }
            self.i += 1;
        }
        Ok(v)
    }

    fn digits(&mut self) -> Res<()> {
        let from = self.i;
        while (48..58).contains(&self.t.at(self.i)) {
            self.i += 1;
        }
        if self.i == from {
            return self.fail();
        }
        Ok(())
    }

    fn number(&mut self) -> Res<Value> {
        let from = self.i;
        if self.t.at(self.i) == b'-' as u16 {
            self.i += 1;
        }
        if self.t.at(self.i) == 48 {
            self.i += 1;
        } else {
            self.digits()?;
        }
        let whole = self.i;
        if self.t.at(self.i) == b'.' as u16 {
            self.i += 1;
            self.digits()?;
        }
        if matches!(self.t.at(self.i), 101 | 69) {
            self.i += 1;
            if matches!(self.t.at(self.i), 43 | 45) {
                self.i += 1;
            }
            self.digits()?;
        }
        if whole == self.i && self.i - from < 16 {
            let neg = self.t.at(from) == b'-' as u16;
            let digits = from + neg as usize..self.i;
            let v = digits.fold(0u64, |v, i| v * 10 + (self.t.at(i) - 48) as u64) as f64;
            return Ok(Value::Num(if neg { -v } else { v }));
        }
        let s: String = (from..self.i).map(|i| self.t.at(i) as u8 as char).collect();
        Ok(Value::Num(s.parse().unwrap_or(f64::NAN)))
    }

    /// A string whose first quote was read.
    fn string(&mut self) -> Res<JsStr> {
        let from = self.i;
        loop {
            let c = self.t.at(self.i);
            if c == b'"' as u16 {
                let s = self.t.part(from, self.i);
                self.i += 1;
                return Ok(s);
            }
            if c == b'\\' as u16 || c < 32 {
                break;
            }
            self.i += 1;
        }
        // One with escapes.
        self.scratch.clear();
        self.scratch.extend((from..self.i).map(|i| self.t.at(i)));
        loop {
            let c = self.t.at(self.i);
            if c < 32 {
                if self.i < self.t.size() {
                    return self
                        .vm
                        .syntax_error("Bad control character in string literal in JSON");
                }
                return self.vm.syntax_error("Unterminated string in JSON");
            }
            self.i += 1;
            if c == b'"' as u16 {
                return Ok(JsStr::from_units(&self.scratch));
            }
            if c != b'\\' as u16 {
                self.scratch.push(c);
                continue;
            }
            let e = self.t.at(self.i);
            self.i += 1;
            let c = match e as u8 {
                _ if e > 127 => return self.bad_escape(),
                b'"' | b'\\' | b'/' => e,
                b'b' => 8,
                b'f' => 12,
                b'n' => 10,
                b'r' => 13,
                b't' => 9,
                b'u' => {
                    let mut v = 0;
                    for _ in 0..4 {
                        let d =
                            char::from_u32(self.t.at(self.i) as u32).and_then(|c| c.to_digit(16));
                        let Some(d) = d else { return self.bad_escape() };
                        v = v * 16 + d as u16;
                        self.i += 1;
                    }
                    v
                }
                _ => return self.bad_escape(),
            };
            self.scratch.push(c);
        }
    }

    fn bad_escape<R>(&mut self) -> Res<R> {
        self.vm.syntax_error("Bad escaped character in JSON")
    }

    fn array(&mut self) -> Res<(Value, Option<Seen>)> {
        self.i += 1;
        let o = self.vm.new_array(Vec::new());
        let mark = self.vm.temps.len();
        let mut seen = Vec::new();
        self.space();
        if self.t.at(self.i) == b']' as u16 {
            self.i += 1;
        } else {
            let mut all = Vec::new();
            loop {
                let (v, s) = self.value()?;
                seen.extend(s);
                self.vm.keep(&v);
                all.push(v);
                self.space();
                self.i += 1;
                match self.t.at(self.i - 1) as u8 {
                    b',' => {}
                    b']' => break,
                    _ => {
                        self.i -= 1;
                        return self.fail();
                    }
                }
            }
            all.shrink_to_fit();
            self.vm.heap.bytes += all.len() * 16;
            self.vm.heap.obj_mut(o).elems = all;
        }
        self.vm.temps.truncate(mark);
        Ok((Value::Obj(o), self.note.then_some(Seen::Array(seen))))
    }

    fn object(&mut self) -> Res<(Value, Option<Seen>)> {
        self.i += 1;
        let o = self.vm.new_object();
        let mark = self.vm.temps.len();
        let mut seen: Vec<(Key, Seen)> = Vec::new();
        self.space();
        if self.t.at(self.i) == b'}' as u16 {
            self.i += 1;
        } else {
            loop {
                self.space();
                if self.t.at(self.i) != b'"' as u16 {
                    return self.fail();
                }
                self.i += 1;
                let k = self.string()?;
                let k = self.vm.key_of(&k);
                self.space();
                if self.t.at(self.i) != b':' as u16 {
                    return self.fail();
                }
                self.i += 1;
                let (v, s) = self.value()?;
                if let Some(s) = s {
                    seen.retain(|x| x.0 != k);
                    seen.push((k, s));
                }
                self.vm.def(o, k, v, WEC);
                self.vm.temps.truncate(mark);
                self.space();
                self.i += 1;
                match self.t.at(self.i - 1) as u8 {
                    b',' => {}
                    b'}' => break,
                    _ => {
                        self.i -= 1;
                        return self.fail();
                    }
                }
            }
        }
        Ok((Value::Obj(o), self.note.then_some(Seen::Object(seen))))
    }
}

fn read<T: Text + ?Sized>(vm: &mut Vm, t: &T, note: bool) -> Res<(Value, Option<Seen>)> {
    let mut r = Reader {
        t,
        i: 0,
        vm,
        note,
        scratch: Vec::new(),
    };
    let v = r.value()?;
    r.space();
    if r.i < t.size() {
        return r.fail();
    }
    Ok(v)
}

impl Vm {
    pub fn parse_json(&mut self, s: &JsStr) -> Res<Value> {
        Ok(self.json(s, false)?.0)
    }

    fn json(&mut self, s: &JsStr, note: bool) -> Res<(Value, Option<Seen>)> {
        match s.flat() {
            Flat::L(b) => read(self, &**b, note),
            Flat::W(b) => read(self, &**b, note),
        }
    }
}

fn parse(vm: &mut Vm, a: Args) -> Res<Value> {
    let (v, f) = (vm.arg(a, 0), vm.arg(a, 1));
    let s = vm.to_str(&v)?;
    if !vm.callable(&f) {
        return vm.parse_json(&s);
    }
    let (v, seen) = vm.json(&s, true)?;
    let root = vm.new_object();
    vm.def(root, n::EMPTY, v, WEC);
    revive(vm, root, Key::Str(n::EMPTY), &f, seen.as_ref())
}

fn revive(vm: &mut Vm, holder: ObjId, k: Key, f: &Value, seen: Option<&Seen>) -> Res<Value> {
    if crate::stack::low() {
        return vm.range_error("Maximum call stack size exceeded");
    }
    vm.tick(1)?;
    let v = vm.get(holder, k)?;
    vm.keep(&v);
    let context = vm.new_object();
    if let Value::Obj(o) = v {
        let part = |vm: &mut Vm, k: Key, seen: Option<&Seen>| {
            let new = revive(vm, o, k, f, seen)?;
            if new.is_undefined() {
                vm.delete(o, k)?;
            } else {
                vm.keep(&new);
                vm.define(o, k, crate::object::Desc::data(new, WEC))?;
            }
            Ok(())
        };
        if vm.is_array(&v)? {
            let len = vm.length_of(o)?;
            for i in 0..len {
                let s = match seen {
                    Some(Seen::Array(all)) => all.get(i),
                    _ => None,
                };
                let k = vm.key_num(i as f64);
                part(vm, k, s)?;
            }
        } else {
            for k in vm.listed(o, Each::Keys)? {
                let k = vm.to_key(&k)?;
                let s = match seen {
                    Some(Seen::Object(all)) => all.iter().find(|x| x.0 == k).map(|x| &x.1),
                    _ => None,
                };
                part(vm, k, s)?;
            }
        }
    } else if let Some(Seen::Plain(was, text)) = seen {
        // Only if nobody changed it on the way.
        if was.same_value(&v) {
            vm.def(context, n::SOURCE, text.clone(), WEC);
        }
    }
    let k = vm.key_value(k);
    vm.call(f, &Value::Obj(holder), &[k, v, Value::Obj(context)])
}

/// Text to be written into JSON as it is.
fn is_raw(vm: &mut Vm, v: &Value) -> Option<Value> {
    let Value::Obj(o) = v else { return None };
    let x = vm.heap.obj(*o);
    if !matches!(x.kind, Kind::Host(u32::MAX)) {
        return None;
    }
    x.slots.first().cloned()
}

fn raw(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let s = vm.to_str(&v)?;
    let ends = |c: Option<u16>| matches!(c, None | Some(9 | 10 | 13 | 32));
    if ends(s.get(0)) || ends(s.get(s.len().wrapping_sub(1))) {
        return vm.syntax_error("Invalid value for JSON.rawJSON");
    }
    if matches!(s.at(0) as u8, b'{' | b'[') {
        return vm.syntax_error("Invalid value for JSON.rawJSON");
    }
    vm.parse_json(&s)?;
    let o = vm.alloc(None, Kind::Host(u32::MAX));
    let k = vm.atom("rawJSON");
    vm.def(o, k, s, WEC);
    vm.set_integrity(o, true)?;
    Ok(Value::Obj(o))
}

// ---- writing ----

struct Writer {
    out: Builder,
    f: Value,
    /// Only these properties.
    list: Option<Vec<Key>>,
    gap: JsStr,
    indent: JsStr,
    stack: Vec<ObjId>,
}

fn stringify(vm: &mut Vm, a: Args) -> Res<Value> {
    let (v, f, space) = (vm.arg(a, 0), vm.arg(a, 1), vm.arg(a, 2));
    let mut w = Writer {
        out: Builder::default(),
        f: Value::Undefined,
        list: None,
        gap: JsStr::empty(),
        indent: JsStr::empty(),
        stack: Vec::new(),
    };
    if vm.callable(&f) {
        w.f = f;
    } else if vm.is_array(&f)? {
        let Value::Obj(o) = f else { unreachable!() };
        let mut list = Vec::new();
        for i in 0..vm.length_of(o)? {
            let k = vm.key_num(i as f64);
            let v = vm.get(o, k)?;
            let is = match &v {
                Value::Str(_) | Value::Num(_) => true,
                Value::Obj(x) => matches!(vm.heap.obj(*x).kind, Kind::Str(_) | Kind::Num(_)),
                _ => false,
            };
            if is {
                let s = vm.to_str(&v)?;
                let k = vm.key_of(&s);
                if !list.contains(&k) {
                    list.push(k);
                }
            }
        }
        w.list = Some(list);
    }
    let space = match &space {
        Value::Obj(o) => match &vm.heap.obj(*o).kind {
            Kind::Num(_) => Value::Num(vm.to_number(&space)?),
            Kind::Str(_) => Value::Str(vm.to_str(&space)?),
            _ => Value::Undefined,
        },
        _ => space,
    };
    match space {
        Value::Num(x) => {
            w.gap = " "
                .repeat(crate::conv::to_integer(x).clamp(0.0, 10.0) as usize)
                .into()
        }
        Value::Str(s) => w.gap = s.slice(0, s.len().min(10)),
        _ => {}
    }
    let holder = if w.f.is_undefined() {
        None
    } else {
        let h = vm.new_object();
        vm.def(h, n::EMPTY, v.clone(), WEC);
        Some(h)
    };
    if !w.value(vm, v, Key::Str(n::EMPTY), holder, false, &mut |_| {})? {
        return Ok(Value::Undefined);
    }
    vm.heap.bytes += w.out.len();
    Ok(Value::Str(w.out.finish()))
}

impl Writer {
    /// Write a value; false if it has no JSON. `before` writes what comes
    /// in front of it once that is known.
    fn value(
        &mut self,
        vm: &mut Vm,
        mut v: Value,
        k: Key,
        holder: Option<ObjId>,
        nulls: bool,
        before: &mut dyn FnMut(&mut Builder),
    ) -> Res<bool> {
        vm.tick(1)?;
        if matches!(v, Value::Obj(_) | Value::Big(_)) {
            let f = vm.get_v(&v, n::TO_JSON)?;
            if vm.callable(&f) {
                let key = vm.key_value(k);
                v = vm.call(&f, &v, &[key])?;
            }
        }
        if let Some(h) = holder {
            let key = vm.key_value(k);
            v = vm.call(&self.f, &Value::Obj(h), &[key, v])?;
        }
        if let Value::Obj(o) = v {
            match &vm.heap.obj(o).kind {
                Kind::Num(_) => v = Value::Num(vm.to_number(&v)?),
                Kind::Str(_) => v = Value::Str(vm.to_str(&v)?),
                Kind::Bool(b) => v = Value::Bool(*b),
                Kind::Big(b) => v = Value::Big(b.clone()),
                _ => {}
            }
        }
        if self.out.len() > MAX_LEN {
            return vm.range_error("Invalid string length");
        }
        match &v {
            Value::Obj(o) if !vm.heap.has_flag(*o, flag::CALLABLE) => {
                before(&mut self.out);
                if let Some(Value::Str(s)) = is_raw(vm, &v) {
                    self.out.push(&s);
                    return Ok(true);
                }
                vm.keep(&v);
                self.object(vm, *o)?;
                return Ok(true);
            }
            Value::Big(_) => return vm.type_error("Do not know how to serialize a BigInt"),
            Value::Null | Value::Bool(_) | Value::Num(_) | Value::Str(_) => before(&mut self.out),
            _ if nulls => {
                before(&mut self.out);
                self.out.push_str("null");
                return Ok(true);
            }
            _ => return Ok(false),
        }
        match v {
            Value::Bool(true) => self.out.push_str("true"),
            Value::Bool(false) => self.out.push_str("false"),
            Value::Num(x) if x.is_finite() => {
                if x.fract() == 0.0 && x.abs() < 1e15 {
                    self.out.push_str(&(x as i64).to_string());
                } else {
                    self.out.push_str(&crate::conv::number_to_string(x));
                }
            }
            Value::Str(s) => quote(&mut self.out, &s),
            _ => self.out.push_str("null"),
        }
        Ok(true)
    }

    fn object(&mut self, vm: &mut Vm, o: ObjId) -> Res<()> {
        if self.stack.contains(&o) {
            let name = vm.class_name(o);
            return vm.type_error(&format!(
                "Converting circular structure to JSON\n    --> starting at object with constructor '{name}'"
            ));
        }
        if crate::stack::low() {
            return vm.range_error("Maximum call stack size exceeded");
        }
        self.stack.push(o);
        let outer = self.indent.clone();
        self.indent = JsStr::concat(&outer, &self.gap);
        let holder = (!self.f.is_undefined()).then_some(o);
        let line: JsStr = if self.gap.is_empty() {
            JsStr::empty()
        } else {
            JsStr::concat(&"\n".into(), &self.indent)
        };
        let mut any = false;
        let is_array = vm.is_array(&Value::Obj(o))?;
        self.out.push_str(if is_array { "[" } else { "{" });
        let mark = vm.temps.len();
        if is_array {
            for i in 0..vm.length_of(o)? {
                let k = vm.key_num(i as f64);
                let v = vm.get(o, k)?;
                self.value(vm, v, k, holder, true, &mut |out| {
                    if any {
                        out.push_str(",");
                    }
                    out.push(&line);
                })?;
                any = true;
                vm.temps.truncate(mark);
            }
        } else {
            let keys = match &self.list {
                Some(l) => l.clone(),
                None => {
                    let all = vm.listed(o, Each::Keys)?;
                    let mut keys = Vec::with_capacity(all.len());
                    for k in all {
                        keys.push(vm.to_key(&k)?);
                    }
                    keys
                }
            };
            let colon = if self.gap.is_empty() { ":" } else { ": " };
            for k in keys {
                let v = vm.get(o, k)?;
                let name = match k {
                    Key::Str(a) => vm.heap.atoms.str(a).clone(),
                    k => vm.key_text(k).into(),
                };
                any |= self.value(vm, v, k, holder, false, &mut |out| {
                    if any {
                        out.push_str(",");
                    }
                    out.push(&line);
                    quote(out, &name);
                    out.push_str(colon);
                })?;
                vm.temps.truncate(mark);
            }
        }
        if any && !self.gap.is_empty() {
            self.out.push_str("\n");
            self.out.push(&outer);
        }
        self.out.push_str(if is_array { "]" } else { "}" });
        self.indent = outer;
        self.stack.pop();
        Ok(())
    }
}

/// A string between quotes, with escapes where JSON needs them.
fn quote(out: &mut Builder, s: &JsStr) {
    out.push_str("\"");
    let odd = |c: u16| c < 32 || c == 34 || c == 92 || (0xD800..0xE000).contains(&c);
    let plain = match s.flat() {
        Flat::L(b) => !b.iter().any(|c| odd(*c as u16)),
        Flat::W(b) => !b.iter().any(|c| odd(*c)),
    };
    if plain {
        out.push(s);
    } else {
        let u = s.units();
        let mut from = 0;
        let mut i = 0;
        while i < u.len() {
            let c = u[i];
            if !odd(c) {
                i += 1;
                continue;
            }
            let pair = (0xD800..0xDC00).contains(&c)
                && u.get(i + 1).is_some_and(|d| (0xDC00..0xE000).contains(d));
            if pair {
                i += 2;
                continue;
            }
            out.push(&JsStr::from_units(&u[from..i]));
            match c {
                34 => out.push_str("\\\""),
                92 => out.push_str("\\\\"),
                8 => out.push_str("\\b"),
                9 => out.push_str("\\t"),
                10 => out.push_str("\\n"),
                12 => out.push_str("\\f"),
                13 => out.push_str("\\r"),
                c => out.push_str(&format!("\\u{c:04x}")),
            }
            i += 1;
            from = i;
        }
        out.push(&JsStr::from_units(&u[from..]));
    }
    out.push_str("\"");
}
