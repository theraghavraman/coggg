//! Conversions between kinds of values, and operators on values that the
//! interpreter has no short way for.

use crate::bigint::BigInt;
use crate::conv;
use crate::heap::*;
use crate::names as n;
use crate::string::{JsStr, MAX_LEN};
use crate::value::*;
use crate::vm::{Res, Vm};
use std::cmp::Ordering;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hint {
    Default,
    Number,
    String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Math {
    Sub,
    Mul,
    Div,
    Mod,
    Exp,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    UShr,
}

/// `a ** b`, which differs from the usual function in two cases.
pub fn power(a: f64, b: f64) -> f64 {
    if b.is_nan() || (a.abs() == 1.0 && b.is_infinite()) {
        return f64::NAN;
    }
    if b == 2.0 {
        return a * a;
    }
    a.powf(b)
}

impl Vm {
    pub fn callable(&self, v: &Value) -> bool {
        matches!(v, Value::Obj(o) if self.heap.has_flag(*o, flag::CALLABLE))
    }

    pub fn is_constructor(&self, v: &Value) -> bool {
        matches!(v, Value::Obj(o) if self.heap.has_flag(*o, flag::CONSTRUCTOR))
    }

    pub fn to_primitive(&mut self, v: &Value, hint: Hint) -> Res<Value> {
        let Value::Obj(o) = v else {
            return Ok(v.clone());
        };
        if let Some(f) = self.method(v, sym::TO_PRIMITIVE)? {
            let h = match hint {
                Hint::Default => "default",
                Hint::Number => "number",
                Hint::String => "string",
            };
            let r = self.call(&f, v, &[Value::str(h)])?;
            if r.obj().is_none() {
                return Ok(r);
            }
            return self.type_error("Cannot convert object to primitive value");
        }
        let order = if hint == Hint::String {
            [n::TO_STRING, n::VALUE_OF]
        } else {
            [n::VALUE_OF, n::TO_STRING]
        };
        for a in order {
            let f = self.get(*o, a)?;
            if self.callable(&f) {
                let r = self.call(&f, v, &[])?;
                if r.obj().is_none() {
                    return Ok(r);
                }
            }
        }
        self.type_error("Cannot convert object to primitive value")
    }

    pub fn to_number(&mut self, v: &Value) -> Res<f64> {
        Ok(match v {
            Value::Num(n) => *n,
            Value::Undefined => f64::NAN,
            Value::Null => 0.0,
            Value::Bool(b) => *b as u8 as f64,
            Value::Str(s) => conv::string_to_number(s),
            Value::Sym(_) => return self.type_error("Cannot convert a Symbol value to a number"),
            Value::Big(_) => return self.type_error("Cannot convert a BigInt value to a number"),
            Value::Obj(_) => {
                let p = self.to_primitive(v, Hint::Number)?;
                return self.to_number(&p);
            }
            _ => f64::NAN,
        })
    }

    /// A number or big integer.
    pub fn to_numeric(&mut self, v: &Value) -> Res<Value> {
        let p = self.to_primitive(v, Hint::Number)?;
        if let Value::Big(_) = p {
            return Ok(p);
        }
        Ok(Value::Num(self.to_number(&p)?))
    }

    pub fn to_integer(&mut self, v: &Value) -> Res<f64> {
        Ok(conv::to_integer(self.to_number(v)?))
    }

    pub fn to_int32(&mut self, v: &Value) -> Res<i32> {
        Ok(conv::to_int32(self.to_number(v)?))
    }

    pub fn to_uint32(&mut self, v: &Value) -> Res<u32> {
        Ok(self.to_int32(v)? as u32)
    }

    /// A length: from 0 to 2^53 - 1.
    pub fn to_length(&mut self, v: &Value) -> Res<f64> {
        Ok(self.to_integer(v)?.clamp(0.0, 9007199254740991.0))
    }

    /// An index such as a typed array's: an error if out of reach.
    pub fn to_index(&mut self, v: &Value) -> Res<usize> {
        let i = self.to_integer(v)?;
        if !(0.0..=9007199254740991.0).contains(&i) {
            return self.range_error("Invalid index");
        }
        Ok(i as usize)
    }

    pub fn to_bigint(&mut self, v: &Value) -> Res<Rc<BigInt>> {
        let p = self.to_primitive(v, Hint::Number)?;
        match &p {
            Value::Big(b) => Ok(b.clone()),
            Value::Bool(b) => Ok(Rc::new(BigInt::from_i64(*b as i64))),
            Value::Str(s) => match string_to_bigint(s) {
                Some(b) => Ok(Rc::new(b)),
                None => {
                    let m = format!("Cannot convert {} to a BigInt", s.to_rust());
                    self.syntax_error(&m)
                }
            },
            _ => {
                let p = self.show(&p);
                self.type_error(&format!("Cannot convert {p} to a BigInt"))
            }
        }
    }

    pub fn to_str(&mut self, v: &Value) -> Res<JsStr> {
        Ok(match v {
            Value::Str(s) => s.clone(),
            Value::Num(n) => self.num_str(*n),
            Value::Undefined => self.heap.atoms.str(n::N_UNDEFINED).clone(),
            Value::Null => self.heap.atoms.str(n::NULL).clone(),
            Value::Bool(b) => {
                let a = if *b { n::TRUE } else { n::FALSE };
                self.heap.atoms.str(a).clone()
            }
            Value::Big(b) => b.to_radix(10).into(),
            Value::Sym(_) => return self.type_error("Cannot convert a Symbol value to a string"),
            Value::Obj(_) => {
                let p = self.to_primitive(v, Hint::String)?;
                return self.to_str(&p);
            }
            _ => JsStr::empty(),
        })
    }

    pub fn num_str(&mut self, v: f64) -> JsStr {
        if (0.0..10.0).contains(&v) && v.fract() == 0.0 {
            return self.char_str(48 + v as u8);
        }
        conv::number_to_string(v).into()
    }

    /// A Rust string, for the host and for messages.
    pub fn to_text(&mut self, v: &Value) -> Res<String> {
        Ok(self.to_str(v)?.to_rust())
    }

    /// A string of one Latin-1 character, made only once.
    pub fn char_str(&mut self, c: u8) -> JsStr {
        self.chars[c as usize]
            .get_or_insert_with(|| JsStr::from_latin1(vec![c]))
            .clone()
    }

    pub fn char_at(&mut self, s: &JsStr, i: usize) -> Value {
        let c = s.at(i);
        Value::Str(if c < 256 {
            self.char_str(c as u8)
        } else {
            JsStr::from_units(&[c])
        })
    }

    pub fn to_key(&mut self, v: &Value) -> Res<Key> {
        Ok(match v {
            Value::Str(s) => self.key_of(s),
            Value::Num(n) => self.key_num(*n),
            Value::Sym(s) => Key::Sym(*s),
            Value::Obj(_) => {
                let p = self.to_primitive(v, Hint::String)?;
                return self.to_key(&p);
            }
            _ => {
                let s = self.to_str(v)?;
                self.key_of(&s)
            }
        })
    }

    pub fn to_object(&mut self, v: &Value) -> Res<ObjId> {
        let kind = match v {
            Value::Obj(o) => return Ok(*o),
            Value::Str(s) => Kind::Str(s.clone()),
            Value::Num(n) => Kind::Num(*n),
            Value::Bool(b) => Kind::Bool(*b),
            Value::Sym(s) => Kind::Sym(*s),
            Value::Big(b) => Kind::Big(b.clone()),
            _ => return self.type_error("Cannot convert undefined or null to object"),
        };
        let exotic = matches!(kind, Kind::Str(_));
        let proto = self.proto_for(v);
        let o = self.alloc(proto, kind);
        if exotic {
            self.heap.obj_mut(o).flags |= flag::EXOTIC;
        }
        Ok(o)
    }

    pub fn length_of(&mut self, o: ObjId) -> Res<usize> {
        if self.heap.has_flag(o, flag::ARRAY) {
            return Ok(self.heap.array_len(o) as usize);
        }
        let v = self.get(o, n::LENGTH)?;
        Ok(self.to_length(&v)? as usize)
    }

    pub fn type_of(&self, v: &Value) -> crate::string::Atom {
        match v {
            Value::Null => n::OBJECT,
            Value::Bool(_) => n::BOOLEAN,
            Value::Num(_) => n::NUMBER,
            Value::Str(_) => n::STRING,
            Value::Sym(_) => n::SYMBOL,
            Value::Big(_) => n::BIGINT,
            Value::Obj(o) if self.heap.has_flag(*o, flag::CALLABLE) => n::FUNCTION,
            Value::Obj(_) => n::OBJECT,
            _ => n::N_UNDEFINED,
        }
    }

    /// A value as messages show it.
    pub fn show(&mut self, v: &Value) -> String {
        match v {
            Value::Str(s) => {
                let t = s.slice(0, s.len().min(60)).to_rust();
                format!("\"{t}\"")
            }
            Value::Sym(s) => self.key_text(Key::Sym(*s)),
            Value::Obj(o) => {
                let o = *o;
                if self.heap.has_flag(o, flag::CALLABLE) {
                    let name = self.function_name(o);
                    let word = if self.heap.has_flag(o, flag::CLASS) {
                        "class"
                    } else {
                        "function"
                    };
                    return format!("{word} {name}").trim_end().to_string();
                }
                if self.heap.has_flag(o, flag::ARRAY) {
                    return "[object Array]".into();
                }
                let name = self.class_name(o);
                format!("#<{name}>")
            }
            v => self.to_text(v).unwrap_or_default(),
        }
    }

    /// The name of what made an object, found without running any code.
    pub fn class_name(&mut self, o: ObjId) -> String {
        let mut at = Some(o);
        while let Some(x) = at {
            if self.heap.has_flag(x, flag::EXOTIC) {
                break;
            }
            if let Some((slot, a)) = self.heap.find(x, Key::Str(n::CONSTRUCTOR)) {
                if a & ACC == 0 {
                    if let Value::Obj(c) = self.heap.obj(x).slots[slot as usize] {
                        let name = self.function_name(c);
                        if !name.is_empty() {
                            return name;
                        }
                    }
                }
            }
            at = self.heap.proto_of(x);
        }
        "Object".into()
    }

    /// A function's name as it is now, without running any code.
    pub fn function_name(&mut self, f: ObjId) -> String {
        if self.is_proxy(f) {
            return String::new();
        }
        match self.heap.find(f, Key::Str(n::NAME)) {
            Some((slot, a)) if a & ACC == 0 => match &self.heap.obj(f).slots[slot as usize] {
                Value::Str(s) => s.to_rust(),
                _ => String::new(),
            },
            _ => String::new(),
        }
    }

    // ---- operators ----

    pub fn concat(&mut self, a: &JsStr, b: &JsStr) -> Res<JsStr> {
        let len = a.len() + b.len();
        if len > MAX_LEN {
            return self.range_error("Invalid string length");
        }
        self.heap.bytes += 48;
        Ok(JsStr::concat(a, b))
    }

    pub fn add(&mut self, a: &Value, b: &Value) -> Res<Value> {
        if let (Value::Num(x), Value::Num(y)) = (a, b) {
            return Ok(Value::Num(x + y));
        }
        let a = self.to_primitive(a, Hint::Default)?;
        let b = self.to_primitive(b, Hint::Default)?;
        if matches!(a, Value::Str(_)) || matches!(b, Value::Str(_)) {
            let (x, y) = (self.to_str(&a)?, self.to_str(&b)?);
            return Ok(Value::Str(self.concat(&x, &y)?));
        }
        let (a, b) = (self.to_numeric(&a)?, self.to_numeric(&b)?);
        match (&a, &b) {
            (Value::Num(x), Value::Num(y)) => Ok(Value::Num(x + y)),
            (Value::Big(x), Value::Big(y)) => Ok(Value::Big(Rc::new(x.add(y)))),
            _ => self.mixed(),
        }
    }

    fn mixed<T>(&mut self) -> Res<T> {
        self.type_error("Cannot mix BigInt and other types, use explicit conversions")
    }

    pub fn arith(&mut self, op: Math, a: &Value, b: &Value) -> Res<Value> {
        let a = self.to_numeric(a)?;
        let b = self.to_numeric(b)?;
        match (&a, &b) {
            (Value::Num(x), Value::Num(y)) => Ok(Value::Num(num_op(op, *x, *y))),
            (Value::Big(x), Value::Big(y)) => self.big_op(op, x, y),
            _ => self.mixed(),
        }
    }

    fn big_op(&mut self, op: Math, x: &BigInt, y: &BigInt) -> Res<Value> {
        let too_big = |bits: u64| bits > crate::bigint::MAX_BITS;
        let r = match op {
            Math::Sub => x.sub(y),
            Math::Mul => {
                if too_big(x.bits() + y.bits()) {
                    return self.range_error("Maximum BigInt size exceeded");
                }
                self.tick(((x.bits() * y.bits()) >> 16) as u32)?;
                x.mul(y)
            }
            Math::Div | Math::Mod => {
                if y.is_zero() {
                    return self.range_error("Division by zero");
                }
                self.tick(((x.bits() * y.bits()) >> 16) as u32)?;
                let (q, r) = x.div_rem(y);
                if op == Math::Div {
                    q
                } else {
                    r
                }
            }
            Math::Exp => {
                if y.is_negative() {
                    return self.range_error("Exponent must be non-negative");
                }
                if x.bits() <= 1 {
                    // 0, 1 and -1: the exponent may be anything.
                    let odd = y.to_u64() & 1 == 1;
                    if y.is_zero() || !odd {
                        let one = BigInt::from_u64(1);
                        return Ok(Value::Big(Rc::new(if x.is_zero() && !y.is_zero() {
                            BigInt::default()
                        } else {
                            one
                        })));
                    }
                    return Ok(Value::Big(Rc::new(x.clone())));
                }
                if y.bits() > 32 || too_big(x.bits().saturating_mul(y.to_u64())) {
                    return self.range_error("Maximum BigInt size exceeded");
                }
                let bits = x.bits() * y.to_u64();
                self.tick((bits >> 8).saturating_mul(bits >> 8).min(1 << 30) as u32)?;
                x.pow(y.to_u64() as u32)
            }
            Math::And => x.bitwise(y, |a, b| a & b),
            Math::Or => x.bitwise(y, |a, b| a | b),
            Math::Xor => x.bitwise(y, |a, b| a ^ b),
            Math::Shl | Math::Shr => {
                let left = (op == Math::Shl) != y.is_negative();
                let n = if y.bits() > 40 {
                    u64::MAX >> 1
                } else {
                    y.to_u64().min(y.neg().to_u64())
                };
                if left {
                    if !x.is_zero() && too_big(x.bits().saturating_add(n)) {
                        return self.range_error("Maximum BigInt size exceeded");
                    }
                    if x.is_zero() {
                        BigInt::default()
                    } else {
                        x.shl(n)
                    }
                } else if n > x.bits() {
                    BigInt::from_i64(-(x.is_negative() as i64))
                } else {
                    x.shr(n)
                }
            }
            Math::UShr => {
                return self.type_error("BigInts have no unsigned right shift, use >> instead")
            }
        };
        Ok(Value::Big(Rc::new(r)))
    }

    /// `a < b`; nothing if one of them is no number.
    pub fn less(&mut self, a: &Value, b: &Value) -> Res<Option<Ordering>> {
        let a = self.to_primitive(a, Hint::Number)?;
        let b = self.to_primitive(b, Hint::Number)?;
        self.compare_primitives(&a, &b)
    }

    fn compare_primitives(&mut self, a: &Value, b: &Value) -> Res<Option<Ordering>> {
        match (a, b) {
            (Value::Str(x), Value::Str(y)) => return Ok(Some(x.cmp(y))),
            (Value::Big(x), Value::Str(y)) => {
                return Ok(string_to_bigint(y).map(|y| x.compare(&y)));
            }
            (Value::Str(x), Value::Big(y)) => {
                return Ok(string_to_bigint(x).map(|x| x.compare(y)));
            }
            _ => {}
        }
        let (x, y) = (self.to_numeric(a)?, self.to_numeric(b)?);
        Ok(match (&x, &y) {
            (Value::Num(x), Value::Num(y)) => x.partial_cmp(y),
            (Value::Big(x), Value::Big(y)) => Some(x.compare(y)),
            (Value::Big(x), Value::Num(y)) => x.compare_f64(*y),
            (Value::Num(x), Value::Big(y)) => y.compare_f64(*x).map(Ordering::reverse),
            _ => None,
        })
    }

    /// `a == b`
    pub fn loose_eq(&mut self, a: &Value, b: &Value) -> Res<bool> {
        Ok(match (a, b) {
            (Value::Undefined | Value::Null, Value::Undefined | Value::Null) => true,
            (Value::Undefined | Value::Null, _) | (_, Value::Undefined | Value::Null) => false,
            (Value::Num(_), Value::Num(_))
            | (Value::Str(_), Value::Str(_))
            | (Value::Bool(_), Value::Bool(_))
            | (Value::Obj(_), Value::Obj(_))
            | (Value::Sym(_), Value::Sym(_))
            | (Value::Big(_), Value::Big(_)) => a.same(b),
            (Value::Num(x), Value::Str(s)) | (Value::Str(s), Value::Num(x)) => {
                *x == conv::string_to_number(s)
            }
            (Value::Big(x), Value::Str(s)) | (Value::Str(s), Value::Big(x)) => {
                string_to_bigint(s).is_some_and(|s| **x == s)
            }
            (Value::Bool(x), o) | (o, Value::Bool(x)) => {
                return self.loose_eq(&Value::Num(*x as u8 as f64), &o.clone());
            }
            (Value::Obj(_), _) => {
                let p = self.to_primitive(a, Hint::Default)?;
                return self.loose_eq(&p, b);
            }
            (_, Value::Obj(_)) => {
                let p = self.to_primitive(b, Hint::Default)?;
                return self.loose_eq(a, &p);
            }
            (Value::Big(x), Value::Num(y)) | (Value::Num(y), Value::Big(x)) => {
                x.compare_f64(*y) == Some(Ordering::Equal)
            }
            _ => false,
        })
    }

    pub fn instance_of(&mut self, v: &Value, class: &Value) -> Res<bool> {
        if class.obj().is_none() {
            return self.type_error("Right-hand side of 'instanceof' is not an object");
        }
        if let Some(f) = self.method(class, sym::HAS_INSTANCE)? {
            // The usual method does what follows anyway.
            if f.obj() != Some(self.intr.has_instance) {
                return Ok(self.call(&f, class, std::slice::from_ref(v))?.truthy());
            }
        } else if !self.callable(class) {
            return self.type_error("Right-hand side of 'instanceof' is not callable");
        }
        self.has_instance(class, v)
    }

    /// `instanceof` for a function whose prototype is known already.
    pub fn quick_instance(&self, o: Option<ObjId>, class: ObjId) -> Option<bool> {
        let x = self.heap.obj(class);
        let Kind::Function(c) = &x.kind else {
            return None;
        };
        let m = &c.made;
        if m.of != x.shape || !m.direct {
            return None;
        }
        if !matches!(x.slots.get(m.slot as usize), Some(Value::Obj(p)) if p.0 == m.proto) {
            return None;
        }
        let Some(mut at) = o else {
            return Some(false);
        };
        for _ in 0..64 {
            if matches!(self.heap.obj(at).kind, Kind::Proxy(_)) {
                return None;
            }
            match self.heap.proto_of(at) {
                None => return Some(false),
                Some(p) if p.0 == m.proto => return Some(true),
                Some(p) => at = p,
            }
        }
        None
    }

    pub fn has_instance(&mut self, class: &Value, v: &Value) -> Res<bool> {
        let Value::Obj(c) = class else {
            return Ok(false);
        };
        if !self.callable(class) {
            return Ok(false);
        }
        if let Kind::Bound(b) = &self.heap.obj(*c).kind {
            let t = Value::Obj(b.target);
            return self.instance_of(v, &t);
        }
        let Value::Obj(o) = v else { return Ok(false) };
        let p = self.get(*c, n::PROTOTYPE)?;
        let Value::Obj(p) = p else {
            let p = self.show(&p);
            return self.type_error(&format!(
                "Function has non-object prototype '{p}' in instanceof check"
            ));
        };
        let mut at = self.get_proto(*o)?;
        while let Some(x) = at {
            if x == p {
                return Ok(true);
            }
            self.tick(1)?;
            at = self.get_proto(x)?;
        }
        Ok(false)
    }

    /// `k in o`
    pub fn is_in(&mut self, k: &Value, o: &Value) -> Res<bool> {
        let Value::Obj(o) = o else {
            let (k, o) = (self.show(k), self.show(o));
            return self.type_error(&format!(
                "Cannot use 'in' operator to search for {k} in {o}"
            ));
        };
        let k = self.to_key(k)?;
        self.has(*o, k)
    }
}

pub fn num_op(op: Math, x: f64, y: f64) -> f64 {
    let (i, j) = (conv::to_int32(x), conv::to_int32(y));
    match op {
        Math::Sub => x - y,
        Math::Mul => x * y,
        Math::Div => x / y,
        Math::Mod => modulo(x, y),
        Math::Exp => power(x, y),
        Math::And => (i & j) as f64,
        Math::Or => (i | j) as f64,
        Math::Xor => (i ^ j) as f64,
        Math::Shl => i.wrapping_shl(j as u32) as f64,
        Math::Shr => i.wrapping_shr(j as u32) as f64,
        Math::UShr => (i as u32).wrapping_shr(j as u32) as f64,
    }
}

#[inline]
pub fn modulo(x: f64, y: f64) -> f64 {
    let (i, j) = (x as i32, y as i32);
    if i > 0 && j > 0 && i as f64 == x && j as f64 == y {
        return (i % j) as f64;
    }
    x % y
}

pub fn string_to_bigint(s: &JsStr) -> Option<BigInt> {
    let (a, b) = conv::trimmed(s, true, true);
    BigInt::parse(&s.slice(a, b).to_rust())
}
