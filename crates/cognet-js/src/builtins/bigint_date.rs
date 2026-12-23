//! `BigInt` and `Date`.

use super::*;
use crate::bigint::BigInt;
use crate::date::*;
use crate::ops::Hint;

pub fn setup(vm: &mut Vm) {
    let c = vm.add_class("BigInt", 1, bigint, P::BigInt);
    vm.add_fns(c, &[("asIntN", 2, as_int), ("asUintN", 2, as_uint)]);
    let p = vm.heap.proto(P::BigInt);
    vm.add_fns(
        p,
        &[
            ("toLocaleString", 0, big_to_locale),
            ("toString", 0, big_to_string),
            ("valueOf", 0, big_value_of),
        ],
    );
    vm.add_tag(p, "BigInt");

    let c = vm.add_class("Date", 7, date, P::Date);
    vm.add_fns(
        c,
        &[("now", 0, now), ("parse", 1, date_parse), ("UTC", 7, utc)],
    );
    let p = vm.heap.proto(P::Date);
    vm.add_fns(
        p,
        &[
            ("getDate", 0, |vm, a| get(vm, a, 2, true)),
            ("getDay", 0, |vm, a| get(vm, a, 7, true)),
            ("getFullYear", 0, |vm, a| get(vm, a, 0, true)),
            ("getHours", 0, |vm, a| get(vm, a, 3, true)),
            ("getMilliseconds", 0, |vm, a| get(vm, a, 6, true)),
            ("getMinutes", 0, |vm, a| get(vm, a, 4, true)),
            ("getMonth", 0, |vm, a| get(vm, a, 1, true)),
            ("getSeconds", 0, |vm, a| get(vm, a, 5, true)),
            ("getUTCDate", 0, |vm, a| get(vm, a, 2, false)),
            ("getUTCDay", 0, |vm, a| get(vm, a, 7, false)),
            ("getUTCFullYear", 0, |vm, a| get(vm, a, 0, false)),
            ("getUTCHours", 0, |vm, a| get(vm, a, 3, false)),
            ("getUTCMilliseconds", 0, |vm, a| get(vm, a, 6, false)),
            ("getUTCMinutes", 0, |vm, a| get(vm, a, 4, false)),
            ("getUTCMonth", 0, |vm, a| get(vm, a, 1, false)),
            ("getUTCSeconds", 0, |vm, a| get(vm, a, 5, false)),
            ("getYear", 0, |vm, a| get(vm, a, 8, true)),
            ("getTime", 0, value_of),
            ("getTimezoneOffset", 0, offset),
            ("setDate", 1, |vm, a| set(vm, a, 2, 1, true)),
            ("setFullYear", 3, |vm, a| set(vm, a, 0, 3, true)),
            ("setHours", 4, |vm, a| set(vm, a, 3, 4, true)),
            ("setMilliseconds", 1, |vm, a| set(vm, a, 6, 1, true)),
            ("setMinutes", 3, |vm, a| set(vm, a, 4, 3, true)),
            ("setMonth", 2, |vm, a| set(vm, a, 1, 2, true)),
            ("setSeconds", 2, |vm, a| set(vm, a, 5, 2, true)),
            ("setUTCDate", 1, |vm, a| set(vm, a, 2, 1, false)),
            ("setUTCFullYear", 3, |vm, a| set(vm, a, 0, 3, false)),
            ("setUTCHours", 4, |vm, a| set(vm, a, 3, 4, false)),
            ("setUTCMilliseconds", 1, |vm, a| set(vm, a, 6, 1, false)),
            ("setUTCMinutes", 3, |vm, a| set(vm, a, 4, 3, false)),
            ("setUTCMonth", 2, |vm, a| set(vm, a, 1, 2, false)),
            ("setUTCSeconds", 2, |vm, a| set(vm, a, 5, 2, false)),
            ("setTime", 1, set_time),
            ("setYear", 1, set_year),
            ("toDateString", 0, |vm, a| shown(vm, a, Form::Date)),
            ("toISOString", 0, to_iso),
            ("toJSON", 1, to_json),
            ("toLocaleDateString", 0, |vm, a| {
                shown(vm, a, Form::LocaleDate)
            }),
            ("toLocaleString", 0, |vm, a| shown(vm, a, Form::Locale)),
            ("toLocaleTimeString", 0, |vm, a| {
                shown(vm, a, Form::LocaleTime)
            }),
            ("toString", 0, |vm, a| shown(vm, a, Form::Full)),
            ("toTimeString", 0, |vm, a| shown(vm, a, Form::Time)),
            ("valueOf", 0, value_of),
        ],
    );
    let f = vm.add_fn(p, "toUTCString", 0, |vm, a| shown(vm, a, Form::Utc));
    let k = vm.atom("toGMTString");
    vm.def(p, k, f, WC);
    let a = vm.atom("[Symbol.toPrimitive]");
    let f = vm.native(a, 1, to_primitive, Vec::new());
    vm.def(p, sym::TO_PRIMITIVE, f, C);
}

// ---- BigInt ----

fn bigint(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_some() {
        return vm.type_error("BigInt is not a constructor");
    }
    let v = vm.arg(a, 0);
    let p = vm.to_primitive(&v, Hint::Number)?;
    if let Value::Num(x) = p {
        return match BigInt::from_f64(x) {
            Some(b) => Ok(Value::Big(Rc::new(b))),
            None => {
                let s = vm.show(&p);
                vm.range_error(&format!(
                    "The number {s} cannot be converted to a BigInt because it is not an integer"
                ))
            }
        };
    }
    Ok(Value::Big(vm.to_bigint(&p)?))
}

fn wrapped(vm: &mut Vm, a: Args, signed: bool) -> Res<Value> {
    let (x, y) = (vm.arg(a, 0), vm.arg(a, 1));
    let bits = vm.to_index(&x)? as u64;
    let b = vm.to_bigint(&y)?;
    if b.bits() < bits && !b.is_negative() {
        return Ok(Value::Big(b));
    }
    if bits > crate::bigint::MAX_BITS {
        if signed || !b.is_negative() {
            return Ok(Value::Big(b));
        }
        return vm.range_error("Maximum BigInt size exceeded");
    }
    vm.tick(bits as u32 / 512)?;
    Ok(Value::Big(Rc::new(b.wrap(bits, signed))))
}
fn as_int(vm: &mut Vm, a: Args) -> Res<Value> {
    wrapped(vm, a, true)
}
fn as_uint(vm: &mut Vm, a: Args) -> Res<Value> {
    wrapped(vm, a, false)
}

fn this_big(vm: &mut Vm, a: Args, name: &str) -> Res<Rc<BigInt>> {
    match vm.this(a) {
        Value::Big(b) => return Ok(b),
        Value::Obj(o) => {
            if let Kind::Big(b) = &vm.heap.obj(o).kind {
                return Ok(b.clone());
            }
        }
        _ => {}
    }
    vm.type_error(&format!(
        "BigInt.prototype.{name} requires that 'this' be a BigInt"
    ))
}

fn big_value_of(vm: &mut Vm, a: Args) -> Res<Value> {
    Ok(Value::Big(this_big(vm, a, "valueOf")?))
}

fn big_to_string(vm: &mut Vm, a: Args) -> Res<Value> {
    let b = this_big(vm, a, "toString")?;
    let r = vm.arg(a, 0);
    let r = if r.is_undefined() {
        10.0
    } else {
        vm.to_integer(&r)?
    };
    if !(2.0..=36.0).contains(&r) {
        return vm.range_error("toString() radix must be between 2 and 36");
    }
    vm.tick((b.bits() / 64) as u32)?;
    Ok(b.to_radix(r as u32).into())
}

fn big_to_locale(vm: &mut Vm, a: Args) -> Res<Value> {
    let b = this_big(vm, a, "toLocaleString")?;
    Ok(super::math_number::grouped(&b.to_radix(10)).into())
}

// ---- Date ----

impl Vm {
    /// Milliseconds local time is ahead.
    pub fn offset_at(&mut self, t: f64, local: bool) -> f64 {
        if t.is_nan() {
            return 0.0;
        }
        (self.with_host(|h, _| h.offset_minutes(t, local)) * 60_000.0).round()
    }
    pub fn local(&mut self, t: f64) -> f64 {
        t + self.offset_at(t, false)
    }
    fn from_local(&mut self, t: f64) -> f64 {
        t - self.offset_at(t, true)
    }
    fn time_now(&mut self) -> f64 {
        self.with_host(|h, _| h.now()).floor()
    }
    pub fn date_value(&self, o: ObjId) -> Option<f64> {
        match self.heap.obj(o).kind {
            Kind::Date(t) => Some(t),
            _ => None,
        }
    }
}

fn this_date(vm: &mut Vm, a: Args) -> Res<(ObjId, f64)> {
    if let Value::Obj(o) = vm.this(a) {
        if let Some(t) = vm.date_value(o) {
            return Ok((o, t));
        }
    }
    vm.type_error("this is not a Date object.")
}

fn put(vm: &mut Vm, o: ObjId, t: f64) -> Value {
    vm.heap.obj_mut(o).kind = Kind::Date(t);
    Value::Num(t)
}

fn text_to_time(vm: &mut Vm, s: &str) -> f64 {
    match parse(s.trim()) {
        Some((t, true)) => clip(t),
        Some((t, false)) => clip(vm.from_local(t)),
        None => f64::NAN,
    }
}

/// Year, month and so on as arguments.
fn from_parts(vm: &mut Vm, a: Args) -> Res<f64> {
    let mut p = [f64::NAN, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    for (i, slot) in p.iter_mut().enumerate().take(a.n.max(1)) {
        let v = vm.arg(a, i);
        *slot = vm.to_number(&v)?;
    }
    let y = crate::conv::to_integer(p[0]);
    if !p[0].is_nan() && (0.0..=99.0).contains(&y) {
        p[0] = 1900.0 + y;
    }
    Ok(make_date(
        make_day(p[0], p[1], p[2]),
        make_time(p[3], p[4], p[5], p[6]),
    ))
}

fn date(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.target.is_none() {
        let t = vm.time_now();
        return Ok(text(vm, t, Form::Full).into());
    }
    let t = match a.n {
        0 => vm.time_now(),
        1 => {
            let v = vm.arg(a, 0);
            let there = v.obj().and_then(|o| vm.date_value(o));
            match there {
                Some(t) => t,
                None => match vm.to_primitive(&v, Hint::Default)? {
                    Value::Str(s) => text_to_time(vm, &s.to_rust()),
                    p => clip(vm.to_number(&p)?),
                },
            }
        }
        _ => {
            let t = from_parts(vm, a)?;
            clip(vm.from_local(t))
        }
    };
    let p = vm.new_proto(a, P::Date)?;
    Ok(Value::Obj(vm.alloc(Some(p), Kind::Date(t))))
}

fn now(vm: &mut Vm, _: Args) -> Res<Value> {
    Ok(Value::Num(vm.time_now()))
}

fn date_parse(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let s = vm.to_text(&v)?;
    Ok(Value::Num(text_to_time(vm, &s)))
}

fn utc(vm: &mut Vm, a: Args) -> Res<Value> {
    Ok(Value::Num(clip(from_parts(vm, a)?)))
}

fn value_of(vm: &mut Vm, a: Args) -> Res<Value> {
    Ok(Value::Num(this_date(vm, a)?.1))
}

fn offset(vm: &mut Vm, a: Args) -> Res<Value> {
    let (_, t) = this_date(vm, a)?;
    if t.is_nan() {
        return Ok(Value::NAN);
    }
    Ok(Value::Num(-vm.offset_at(t, false) / 60_000.0 + 0.0))
}

/// Year, month, day, hours, minutes, seconds, milliseconds, weekday, or the
/// year from 1900 on.
fn get(vm: &mut Vm, a: Args, which: usize, local: bool) -> Res<Value> {
    let (_, t) = this_date(vm, a)?;
    if t.is_nan() {
        return Ok(Value::NAN);
    }
    let p = split(if local { vm.local(t) } else { t });
    let all = [p.year, p.month, p.day, p.hour, p.minute, p.second, p.ms];
    Ok(Value::Num(match which {
        7 => p.weekday as f64,
        8 => p.year - 1900.0,
        i => all[i],
    }))
}

/// Set parts from `first` on, as many as there are arguments, up to `most`.
fn set(vm: &mut Vm, a: Args, first: usize, most: usize, local: bool) -> Res<Value> {
    let (o, t) = this_date(vm, a)?;
    let mut new = Vec::new();
    for i in 0..most.min(a.n.max(1)) {
        let v = vm.arg(a, i);
        new.push(vm.to_number(&v)?);
    }
    let t = if t.is_nan() {
        if first != 0 {
            return Ok(Value::NAN);
        }
        0.0
    } else if local {
        vm.local(t)
    } else {
        t
    };
    let p = split(t);
    let mut all = [p.year, p.month, p.day, p.hour, p.minute, p.second, p.ms];
    all[first..first + new.len()].copy_from_slice(&new);
    let [y, mo, d, h, m, s, ms] = all;
    let t = make_date(make_day(y, mo, d), make_time(h, m, s, ms));
    let t = clip(if local { vm.from_local(t) } else { t });
    Ok(put(vm, o, t))
}

fn set_time(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, _) = this_date(vm, a)?;
    let v = vm.arg(a, 0);
    let t = clip(vm.to_number(&v)?);
    Ok(put(vm, o, t))
}

fn set_year(vm: &mut Vm, a: Args) -> Res<Value> {
    let (o, t) = this_date(vm, a)?;
    let v = vm.arg(a, 0);
    let y = vm.to_number(&v)?;
    if y.is_nan() {
        return Ok(put(vm, o, f64::NAN));
    }
    let y = crate::conv::to_integer(y);
    let y = if (0.0..=99.0).contains(&y) {
        y + 1900.0
    } else {
        y
    };
    let t = if t.is_nan() { 0.0 } else { vm.local(t) };
    let p = split(t);
    let t = make_date(make_day(y, p.month, p.day), t.rem_euclid(DAY));
    let t = clip(vm.from_local(t));
    Ok(put(vm, o, t))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Form {
    Full,
    Date,
    Time,
    Utc,
    Locale,
    LocaleDate,
    LocaleTime,
}

fn year(y: f64) -> String {
    if y < 0.0 {
        format!("-{:04}", -y)
    } else {
        format!("{y:04}")
    }
}

fn text(vm: &mut Vm, t: f64, f: Form) -> String {
    if t.is_nan() {
        return "Invalid Date".into();
    }
    let offset = if f == Form::Utc {
        0.0
    } else {
        vm.offset_at(t, false)
    };
    let p = split(t + offset);
    let (day, month) = (WEEKDAYS[p.weekday], MONTHS[p.month as usize]);
    let y = year(p.year);
    let clock = format!("{:02}:{:02}:{:02}", p.hour, p.minute, p.second);
    let date = format!("{day} {month} {:02} {y}", p.day);
    let zone = || {
        let m = (offset.abs() / 60_000.0) as u32;
        let sign = if offset < 0.0 { '-' } else { '+' };
        format!("GMT{sign}{:02}{:02}", m / 60, m % 60)
    };
    let half = if p.hour < 12.0 { "AM" } else { "PM" };
    let hour = (p.hour + 11.0) % 12.0 + 1.0;
    let locale_time = format!("{hour}:{:02}:{:02} {half}", p.minute, p.second);
    let locale_date = format!("{}/{}/{}", p.month + 1.0, p.day, p.year);
    match f {
        Form::Full => format!("{date} {clock} {}", zone()),
        Form::Date => date,
        Form::Time => format!("{clock} {}", zone()),
        Form::Utc => format!("{day}, {:02} {month} {y} {clock} GMT", p.day),
        Form::Locale => format!("{locale_date}, {locale_time}"),
        Form::LocaleDate => locale_date,
        Form::LocaleTime => locale_time,
    }
}

fn shown(vm: &mut Vm, a: Args, f: Form) -> Res<Value> {
    let (_, t) = this_date(vm, a)?;
    Ok(text(vm, t, f).into())
}

pub fn iso(t: f64) -> String {
    let p = split(t);
    let y = match p.year {
        y if (0.0..=9999.0).contains(&y) => format!("{y:04}"),
        y if y < 0.0 => format!("-{:06}", -y),
        y => format!("+{y:06}"),
    };
    format!(
        "{y}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        p.month + 1.0,
        p.day,
        p.hour,
        p.minute,
        p.second,
        p.ms
    )
}

fn to_iso(vm: &mut Vm, a: Args) -> Res<Value> {
    let (_, t) = this_date(vm, a)?;
    if t.is_nan() {
        return vm.range_error("Invalid time value");
    }
    Ok(iso(t).into())
}

fn to_json(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.this(a);
    let o = vm.to_object(&v)?;
    let p = vm.to_primitive(&Value::Obj(o), Hint::Number)?;
    if matches!(p, Value::Num(n) if !n.is_finite()) {
        return Ok(Value::Null);
    }
    let k = vm.atom("toISOString");
    let f = vm.get(o, k)?;
    vm.need_fn(&f)?;
    vm.call(&f, &Value::Obj(o), &[])
}

fn to_primitive(vm: &mut Vm, a: Args) -> Res<Value> {
    let this = vm.this(a);
    let Value::Obj(o) = this else {
        return vm.type_error("Date.prototype[Symbol.toPrimitive] called on non-object");
    };
    let hint = match vm.arg(a, 0) {
        Value::Str(s) if s.eq_str("string") || s.eq_str("default") => [n::TO_STRING, n::VALUE_OF],
        Value::Str(s) if s.eq_str("number") => [n::VALUE_OF, n::TO_STRING],
        v => {
            let v = vm.show(&v);
            return vm.type_error(&format!("Invalid hint: {v}"));
        }
    };
    for k in hint {
        let f = vm.get(o, k)?;
        if vm.callable(&f) {
            let r = vm.call(&f, &this, &[])?;
            if r.obj().is_none() {
                return Ok(r);
            }
        }
    }
    vm.type_error("Cannot convert object to primitive value")
}
