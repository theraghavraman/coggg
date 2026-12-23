//! `console`, and values as text for people.

use super::*;
use crate::string::JsStr;

pub fn setup(vm: &mut Vm) {
    let o = vm.new_object();
    let g = vm.global;
    let k = vm.atom("console");
    vm.def(g, k, o, WC);
    for name in ["log", "info", "debug", "warn", "error", "trace", "dir"] {
        let k = vm.atom(name);
        let f = vm.native(k, 0, log, vec![name.into()]);
        vm.def(o, k, f, WEC);
    }
    let k = vm.atom("assert");
    let f = vm.native(k, 0, assert, Vec::new());
    vm.def(o, k, f, WEC);
}

fn log(vm: &mut Vm, a: Args) -> Res<Value> {
    let level = vm.data(a, 0);
    let level = vm.to_text(&level)?;
    let args = vm.args_from(a, 0);
    let s = vm.log_text(&args);
    vm.with_host(|h, _| h.print(&level, &s));
    Ok(Value::Undefined)
}

fn assert(vm: &mut Vm, a: Args) -> Res<Value> {
    if !vm.arg(a, 0).truthy() {
        let args = vm.args_from(a, 1);
        let s = vm.log_text(&args);
        let s = if s.is_empty() { s } else { format!(": {s}") };
        vm.with_host(|h, _| h.print("error", &format!("Assertion failed{s}")));
    }
    Ok(Value::Undefined)
}

impl Vm {
    /// Arguments of `console.log` as one line.
    pub fn log_text(&mut self, args: &[Value]) -> String {
        let mut rest = args;
        let mut out = String::new();
        if let (Some(Value::Str(f)), true) = (args.first(), args.len() > 1) {
            let f = f.to_rust();
            if f.contains('%') {
                rest = &args[1..];
                let mut c = f.chars().peekable();
                while let Some(x) = c.next() {
                    let kind = match (x, c.peek()) {
                        ('%', Some(k)) => *k,
                        _ => {
                            out.push(x);
                            continue;
                        }
                    };
                    if kind == '%' {
                        c.next();
                        out.push('%');
                        continue;
                    }
                    if !"sdifoOcj".contains(kind) || rest.is_empty() {
                        out.push('%');
                        continue;
                    }
                    c.next();
                    let v = rest[0].clone();
                    rest = &rest[1..];
                    match kind {
                        's' => out.push_str(&match &v {
                            Value::Str(s) => s.to_rust(),
                            v => self.inspect(v),
                        }),
                        'd' | 'i' | 'f' => {
                            let x = self.to_number(&v).unwrap_or(f64::NAN);
                            let x = if kind == 'i' { x.trunc() } else { x };
                            out.push_str(&crate::conv::number_to_string(x));
                        }
                        'c' => {}
                        _ => out.push_str(&self.inspect(&v)),
                    }
                }
                if !rest.is_empty() {
                    out.push(' ');
                }
            }
        }
        let all: Vec<String> = rest
            .iter()
            .map(|v| match v {
                Value::Str(s) => s.to_rust(),
                v => self.inspect(v),
            })
            .collect();
        out + &all.join(" ")
    }

    /// A value as people like to see it. Runs nothing of the program.
    pub fn inspect(&mut self, v: &Value) -> String {
        self.look(v, 0, &mut Vec::new())
    }

    fn look(&mut self, v: &Value, depth: usize, seen: &mut Vec<ObjId>) -> String {
        let Value::Obj(o) = v else {
            return match v {
                Value::Str(s) => text_quoted(s),
                Value::Num(x) if *x == 0.0 && x.is_sign_negative() => "-0".into(),
                Value::Sym(s) => self.key_text(Key::Sym(*s)),
                Value::Big(_) => self.show(v) + "n",
                v => self.show(v),
            };
        };
        let o = *o;
        if seen.contains(&o) {
            return "[Circular]".into();
        }
        if self.is_proxy(o) {
            return "Proxy {}".into();
        }
        let class = self.class_name(o);
        let mut parts = Vec::new();
        let mut open = "{";
        let mut close = "}";
        let mut head = if class == "Object" {
            String::new()
        } else {
            class.clone()
        };
        enum More {
            Nothing,
            Pairs(Vec<(Value, Value)>, bool),
        }
        let mut more = More::Nothing;
        match &self.heap.obj(o).kind {
            Kind::Function(_) | Kind::Native(_) | Kind::Bound(_) => {
                let is_class = self.heap.has_flag(o, flag::CLASS);
                let name = self.function_name(o);
                let what = if is_class { "class" } else { "Function" };
                head = if name.is_empty() {
                    format!("[{what} (anonymous)]")
                } else if is_class {
                    format!("[class {name}]")
                } else {
                    format!("[Function: {name}]")
                };
            }
            Kind::Error => {
                let stack = match self.heap.find(o, Key::Str(n::STACK)) {
                    Some((slot, a)) if a & ACC == 0 => {
                        self.heap.obj(o).slots[slot as usize].clone()
                    }
                    _ => Value::Undefined,
                };
                let s = match stack {
                    Value::Str(s) => s.to_rust(),
                    _ => self.error_text(v),
                };
                return if depth > 0 {
                    format!("[{}]", s.lines().next().unwrap_or(""))
                } else {
                    s
                };
            }
            Kind::Array => {
                (open, close) = ("[", "]");
                if class == "Array" {
                    head.clear();
                }
            }
            Kind::Str(s) => head = format!("[String: {}]", text_quoted(s)),
            Kind::Num(x) => head = format!("[Number: {}]", crate::conv::number_to_string(*x)),
            Kind::Bool(b) => head = format!("[Boolean: {b}]"),
            Kind::Date(t) => {
                let t = *t;
                return if t.is_nan() {
                    "Invalid Date".into()
                } else {
                    super::bigint_date::iso(t)
                };
            }
            Kind::RegExp(r) => {
                let s = super::regexp::shown_source(&r.source);
                head = format!("/{s}/{}", r.flags);
            }
            Kind::Map(t) => {
                head = format!("{class}({})", t.len());
                more = More::Pairs(t.pairs().cloned().collect(), true);
            }
            Kind::Set(t) => {
                head = format!("{class}({})", t.len());
                more = More::Pairs(t.pairs().cloned().collect(), false);
            }
            Kind::Promise(_) => {
                if let Some((s, v)) = super::promise::describe(self, o) {
                    let v = if s.eq_str("<pending>") {
                        String::new()
                    } else {
                        seen.push(o);
                        let v = self.look(&v, depth + 1, seen);
                        seen.pop();
                        v
                    };
                    return format!("Promise {{ {s}{v} }}");
                }
            }
            Kind::Typed(t) => {
                let t = **t;
                let len = self.typed_len(&t).unwrap_or(0);
                let mut all: Vec<String> = (0..len.min(100))
                    .map(|i| {
                        let v = self.typed_read(&t, i);
                        self.show(&v)
                    })
                    .collect();
                if len > 100 {
                    all.push(format!("... {} more items", len - 100));
                }
                return format!("{class}({len}) [ {} ]", all.join(", "));
            }
            _ => {}
        }
        if depth > 2 {
            return if open == "[" {
                "[Array]".into()
            } else {
                format!("[{class}]")
            };
        }
        seen.push(o);
        if open == "[" {
            let len = self.heap.array_len(o);
            let mut gap = 0;
            let mut shown = 0;
            for i in 0..len {
                if shown >= 100 {
                    parts.push(format!("... {} more items", len - i));
                    break;
                }
                match self.heap.elem(o, i) {
                    Some((v, _)) => {
                        if gap > 0 {
                            parts.push(empties(gap));
                            gap = 0;
                        }
                        let v = self.look(&v, depth + 1, seen);
                        parts.push(v);
                        shown += 1;
                    }
                    None => gap += 1,
                }
            }
            if gap > 0 {
                parts.push(empties(gap));
            }
        } else {
            for (i, a) in self.heap.elem_keys(o) {
                if a & E == 0 {
                    continue;
                }
                if let Some((v, _)) = self.heap.elem(o, i) {
                    let v = self.look(&v, depth + 1, seen);
                    parts.push(format!("'{i}': {v}"));
                }
            }
        }
        if let More::Pairs(all, both) = more {
            for (k, v) in all.iter().take(100) {
                let k = self.look(k, depth + 1, seen);
                if both {
                    let v = self.look(v, depth + 1, seen);
                    parts.push(format!("{k} => {v}"));
                } else {
                    parts.push(k);
                }
            }
        }
        for (k, a) in self.heap.names(o).iter() {
            if a & E == 0 || self.heap.is_private(*k) {
                continue;
            }
            let Some((slot, _)) = self.heap.find(o, *k) else {
                continue;
            };
            let name = match k {
                Key::Sym(_) => format!("[{}]", self.key_text(*k)),
                k => {
                    let t = self.key_text(*k);
                    let simple = !t.is_empty()
                        && t.chars()
                            .all(|c| c.is_alphanumeric() || c == '_' || c == '$');
                    if simple {
                        t
                    } else {
                        format!("'{t}'")
                    }
                }
            };
            let v = match self.heap.obj(o).slots[slot as usize].clone() {
                Value::Accessor(x) => match (x.get, x.set) {
                    (Some(_), Some(_)) => "[Getter/Setter]".into(),
                    (Some(_), None) => "[Getter]".into(),
                    _ => "[Setter]".to_string(),
                },
                v => self.look(&v, depth + 1, seen),
            };
            parts.push(format!("{name}: {v}"));
        }
        seen.pop();
        let whole = !matches!(
            self.heap.obj(o).kind,
            Kind::Function(_)
                | Kind::Native(_)
                | Kind::Bound(_)
                | Kind::Str(_)
                | Kind::Num(_)
                | Kind::Bool(_)
                | Kind::RegExp(_)
        );
        if parts.is_empty() {
            return match (whole, head.is_empty()) {
                (false, _) => head,
                (true, true) => format!("{open}{close}"),
                (true, false) => format!("{head} {open}{close}"),
            };
        }
        if !head.is_empty() {
            head.push(' ');
        }
        let short: usize = parts.iter().map(|p| p.chars().count() + 2).sum();
        if short + head.len() <= 76 && !parts.iter().any(|p| p.contains('\n')) {
            return format!("{head}{open} {} {close}", parts.join(", "));
        }
        let pad = "  ".repeat(depth + 1);
        let end = "  ".repeat(depth);
        format!(
            "{head}{open}\n{pad}{}\n{end}{close}",
            parts.join(&format!(",\n{pad}"))
        )
    }
}

fn empties(n: u32) -> String {
    format!("<{n} empty item{}>", if n == 1 { "" } else { "s" })
}

fn text_quoted(s: &JsStr) -> String {
    let s = s.to_rust();
    let q = if !s.contains('\'') {
        '\''
    } else if !s.contains('"') {
        '"'
    } else if !s.contains('`') {
        '`'
    } else {
        '\''
    };
    let mut out = String::from(q);
    for c in s.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\\' => out.push_str("\\\\"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push(q);
    out
}
