//! `String`.

use super::array::Builder;
use super::*;
use crate::string::{push_code_point, JsStr, MAX_LEN};
use crate::unicode::{self, Form};

pub fn setup(vm: &mut Vm) {
    let c = vm.add_class("String", 1, constructor, P::String);
    vm.add_fns(
        c,
        &[
            ("fromCharCode", 1, from_char_code),
            ("fromCodePoint", 1, from_code_point),
            ("raw", 1, raw),
        ],
    );
    let p = vm.heap.proto(P::String);
    vm.add_fns(
        p,
        &[
            ("at", 1, at),
            ("charAt", 1, char_at),
            ("charCodeAt", 1, char_code_at),
            ("codePointAt", 1, code_point_at),
            ("concat", 1, concat),
            ("endsWith", 1, ends_with),
            ("includes", 1, includes),
            ("indexOf", 1, index_of),
            ("isWellFormed", 0, is_well_formed),
            ("lastIndexOf", 1, last_index_of),
            ("localeCompare", 1, locale_compare),
            ("match", 1, match_),
            ("matchAll", 1, match_all),
            ("normalize", 0, normalize),
            ("padEnd", 1, pad_end),
            ("padStart", 1, pad_start),
            ("repeat", 1, repeat),
            ("replace", 2, replace),
            ("replaceAll", 2, replace_all),
            ("search", 1, search),
            ("slice", 2, slice),
            ("split", 2, split),
            ("startsWith", 1, starts_with),
            ("substr", 2, substr),
            ("substring", 2, substring),
            ("toLocaleLowerCase", 0, to_lower),
            ("toLocaleUpperCase", 0, to_upper),
            ("toLowerCase", 0, to_lower),
            ("toString", 0, value_of),
            ("toUpperCase", 0, to_upper),
            ("toWellFormed", 0, to_well_formed),
            ("trim", 0, trim),
            ("valueOf", 0, value_of),
            ("anchor", 1, |vm, a| html(vm, a, "a", "name")),
            ("big", 0, |vm, a| html(vm, a, "big", "")),
            ("blink", 0, |vm, a| html(vm, a, "blink", "")),
            ("bold", 0, |vm, a| html(vm, a, "b", "")),
            ("fixed", 0, |vm, a| html(vm, a, "tt", "")),
            ("fontcolor", 1, |vm, a| html(vm, a, "font", "color")),
            ("fontsize", 1, |vm, a| html(vm, a, "font", "size")),
            ("italics", 0, |vm, a| html(vm, a, "i", "")),
            ("link", 1, |vm, a| html(vm, a, "a", "href")),
            ("small", 0, |vm, a| html(vm, a, "small", "")),
            ("strike", 0, |vm, a| html(vm, a, "strike", "")),
            ("sub", 0, |vm, a| html(vm, a, "sub", "")),
            ("sup", 0, |vm, a| html(vm, a, "sup", "")),
        ],
    );
    for (name, old, f) in [
        ("trimStart", "trimLeft", trim_start as NativeFn),
        ("trimEnd", "trimRight", trim_end),
    ] {
        let f = vm.add_fn(p, name, 0, f);
        let k = vm.atom(old);
        vm.def(p, k, f, WC);
    }
    vm.add_sym_fn(p, sym::ITERATOR, "[Symbol.iterator]", 0, |vm, a| {
        let s = text(vm, a, "[Symbol.iterator]")?;
        Ok(super::iterator::over_string(vm, s))
    });
}

fn constructor(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let s = match &v {
        _ if a.n == 0 => JsStr::empty(),
        Value::Sym(s) if a.target.is_none() => vm.key_text(Key::Sym(*s)).into(),
        v => vm.to_str(v)?,
    };
    if a.target.is_none() {
        return Ok(Value::Str(s));
    }
    let p = vm.new_proto(a, P::String)?;
    let o = vm.alloc(Some(p), Kind::Str(s));
    vm.heap.obj_mut(o).flags |= flag::EXOTIC;
    Ok(Value::Obj(o))
}

/// `this` as a string.
fn text(vm: &mut Vm, a: Args, name: &str) -> Res<JsStr> {
    let v = vm.this(a);
    match &v {
        Value::Str(s) => Ok(s.clone()),
        v if v.is_nullish() => vm.type_error(&format!(
            "String.prototype.{name} called on null or undefined"
        )),
        v => vm.to_str(v),
    }
}

fn value_of(vm: &mut Vm, a: Args) -> Res<Value> {
    match vm.this(a) {
        Value::Str(s) => Ok(Value::Str(s)),
        Value::Obj(o) => match &vm.heap.obj(o).kind {
            Kind::Str(s) => Ok(Value::Str(s.clone())),
            _ => vm.type_error("String.prototype.valueOf requires that 'this' be a String"),
        },
        _ => vm.type_error("String.prototype.valueOf requires that 'this' be a String"),
    }
}

fn from_char_code(vm: &mut Vm, a: Args) -> Res<Value> {
    if a.n == 1 {
        let v = vm.arg(a, 0);
        let c = vm.to_int32(&v)? as u16;
        if c < 256 {
            return Ok(Value::Str(vm.char_str(c as u8)));
        }
        return Ok(Value::Str(JsStr::from_units(&[c])));
    }
    let mut out = Vec::with_capacity(a.n);
    for i in 0..a.n {
        let v = vm.arg(a, i);
        out.push(vm.to_int32(&v)? as u16);
    }
    Ok(Value::Str(JsStr::from_units(&out)))
}

fn from_code_point(vm: &mut Vm, a: Args) -> Res<Value> {
    let mut out = Vec::with_capacity(a.n);
    for i in 0..a.n {
        let v = vm.arg(a, i);
        let c = vm.to_number(&v)?;
        if !(0.0..=1114111.0).contains(&c) || c.fract() != 0.0 {
            let v = vm.show(&v);
            return vm.range_error(&format!("Invalid code point {v}"));
        }
        push_code_point(&mut out, c as u32);
    }
    Ok(Value::Str(JsStr::from_units(&out)))
}

fn raw(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let o = vm.to_object(&v)?;
    let r = vm.get(o, n::RAW)?;
    let r = vm.to_object(&r)?;
    let len = vm.length_of(r)?;
    let mut out = Builder::default();
    for i in 0..len {
        vm.tick(1)?;
        let k = vm.key_num(i as f64);
        let v = vm.get(r, k)?;
        out.push(&vm.to_str(&v)?);
        if i + 1 < len && i + 1 < a.n {
            let v = vm.arg(a, i + 1);
            out.push(&vm.to_str(&v)?);
        }
    }
    Ok(Value::Str(out.finish()))
}

fn at(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text(vm, a, "at")?;
    let v = vm.arg(a, 0);
    let mut i = vm.to_integer(&v)?;
    if i < 0.0 {
        i += s.len() as f64;
    }
    if i < 0.0 || i >= s.len() as f64 {
        return Ok(Value::Undefined);
    }
    Ok(vm.char_at(&s, i as usize))
}

fn index(vm: &mut Vm, a: Args, s: &JsStr) -> Res<Option<usize>> {
    let v = vm.arg(a, 0);
    let i = vm.to_integer(&v)?;
    Ok((i >= 0.0 && i < s.len() as f64).then_some(i as usize))
}

fn char_at(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text(vm, a, "charAt")?;
    Ok(match index(vm, a, &s)? {
        Some(i) => vm.char_at(&s, i),
        None => "".into(),
    })
}

fn char_code_at(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text(vm, a, "charCodeAt")?;
    Ok(match index(vm, a, &s)? {
        Some(i) => Value::Num(s.at(i) as f64),
        None => Value::NAN,
    })
}

fn code_point_at(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text(vm, a, "codePointAt")?;
    Ok(match index(vm, a, &s)? {
        Some(i) => s.code_point_at(i).0.into(),
        None => Value::Undefined,
    })
}

fn concat(vm: &mut Vm, a: Args) -> Res<Value> {
    let mut s = text(vm, a, "concat")?;
    for i in 0..a.n {
        let v = vm.arg(a, i);
        let v = vm.to_str(&v)?;
        s = vm.concat(&s, &v)?;
    }
    Ok(Value::Str(s))
}

/// The text to look for, which must not be a regular expression.
fn needle(vm: &mut Vm, a: Args, name: &str) -> Res<JsStr> {
    let v = vm.arg(a, 0);
    if vm.is_regexp(&v)? {
        return vm.type_error(&format!(
            "First argument to String.prototype.{name} must not be a regular expression"
        ));
    }
    vm.to_str(&v)
}

fn clamped(vm: &mut Vm, v: &Value, len: usize, missing: usize) -> Res<usize> {
    if v.is_undefined() {
        return Ok(missing);
    }
    Ok(vm.to_integer(v)?.clamp(0.0, len as f64) as usize)
}

fn includes(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text(vm, a, "includes")?;
    let x = needle(vm, a, "includes")?;
    let v = vm.arg(a, 1);
    let from = clamped(vm, &v, s.len(), 0)?;
    Ok(s.index_of(&x, from).is_some().into())
}

fn starts_with(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text(vm, a, "startsWith")?;
    let x = needle(vm, a, "startsWith")?;
    let v = vm.arg(a, 1);
    let from = clamped(vm, &v, s.len(), 0)?;
    Ok(s.starts_with_at(&x, from).into())
}

fn ends_with(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text(vm, a, "endsWith")?;
    let x = needle(vm, a, "endsWith")?;
    let v = vm.arg(a, 1);
    let end = clamped(vm, &v, s.len(), s.len())?;
    Ok((end >= x.len() && s.starts_with_at(&x, end - x.len())).into())
}

fn index_of(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text(vm, a, "indexOf")?;
    let x = vm.arg(a, 0);
    let x = vm.to_str(&x)?;
    let v = vm.arg(a, 1);
    let from = clamped(vm, &v, s.len(), 0)?;
    Ok(s.index_of(&x, from).map_or((-1).into(), Value::from))
}

fn last_index_of(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text(vm, a, "lastIndexOf")?;
    let x = vm.arg(a, 0);
    let x = vm.to_str(&x)?;
    let v = vm.arg(a, 1);
    let from = vm.to_number(&v)?;
    let from = if from.is_nan() {
        s.len()
    } else {
        crate::conv::to_integer(from).clamp(0.0, s.len() as f64) as usize
    };
    Ok(s.last_index_of(&x, from).map_or((-1).into(), Value::from))
}

fn is_well_formed(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text(vm, a, "isWellFormed")?;
    let ok = char::decode_utf16(s.units()).all(|c| c.is_ok());
    Ok(ok.into())
}

fn to_well_formed(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text(vm, a, "toWellFormed")?;
    let mut out = Vec::with_capacity(s.len());
    for c in char::decode_utf16(s.units()) {
        push_code_point(&mut out, c.map_or(0xFFFD, u32::from));
    }
    Ok(Value::Str(JsStr::from_units(&out)))
}

/// Letters sorted as people expect: first without looking at accents and
/// case, then by accents, then small letters before large ones.
fn locale_compare(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text(vm, a, "localeCompare")?;
    let x = vm.arg(a, 0);
    let x = vm.to_str(&x)?;
    Ok((compare(&s, &x) as i32).into())
}

pub fn compare(a: &JsStr, b: &JsStr) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    if a == b {
        return Ordering::Equal;
    }
    let keys = |s: &JsStr| {
        let d = unicode::normalize(&s.units(), Form::Nfd);
        let (mut base, mut marks, mut large) = (Vec::new(), Vec::new(), Vec::new());
        for c in char::decode_utf16(d) {
            let c = c.unwrap_or('\u{FFFD}');
            if ('\u{300}'..='\u{36F}').contains(&c) {
                marks.push((base.len(), c));
                continue;
            }
            // Spaces, then signs, then digits, then letters.
            let kind = match c {
                c if c.is_whitespace() => 0,
                c if c.is_numeric() => 2,
                c if c.is_alphabetic() => 3,
                _ => 1,
            };
            let small: String = c.to_lowercase().collect();
            large.push(!small.chars().eq([c]));
            base.push((kind, small));
        }
        (base, marks, large)
    };
    let (a, b) = (keys(a), keys(b));
    a.0.cmp(&b.0)
        .then_with(|| a.1.cmp(&b.1))
        .then_with(|| a.2.cmp(&b.2))
}

fn normalize(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text(vm, a, "normalize")?;
    let f = vm.arg(a, 0);
    let form = if f.is_undefined() {
        Form::Nfc
    } else {
        match vm.to_text(&f)?.as_str() {
            "NFC" => Form::Nfc,
            "NFD" => Form::Nfd,
            "NFKC" => Form::Nfkc,
            "NFKD" => Form::Nfkd,
            _ => {
                return vm
                    .range_error("The normalization form should be one of NFC, NFD, NFKC, NFKD.")
            }
        }
    };
    let u = s.units();
    if u.iter().all(|c| *c < 128) {
        return Ok(Value::Str(s));
    }
    vm.tick(u.len() as u32 / 8)?;
    Ok(Value::Str(JsStr::from_units(&unicode::normalize(&u, form))))
}

fn pad(vm: &mut Vm, a: Args, start: bool) -> Res<Value> {
    let s = text(vm, a, if start { "padStart" } else { "padEnd" })?;
    let v = vm.arg(a, 0);
    let len = vm.to_length(&v)?;
    let fill = vm.arg(a, 1);
    if len <= s.len() as f64 {
        return Ok(Value::Str(s));
    }
    let fill = if fill.is_undefined() {
        " ".into()
    } else {
        vm.to_str(&fill)?
    };
    if fill.is_empty() {
        return Ok(Value::Str(s));
    }
    if len > MAX_LEN as f64 {
        return vm.range_error("Invalid string length");
    }
    let need = len as usize - s.len();
    let all = repeated(vm, &fill, need.div_ceil(fill.len()))?.slice(0, need);
    let r = if start {
        JsStr::concat(&all, &s)
    } else {
        JsStr::concat(&s, &all)
    };
    Ok(Value::Str(r))
}
fn pad_start(vm: &mut Vm, a: Args) -> Res<Value> {
    pad(vm, a, true)
}
fn pad_end(vm: &mut Vm, a: Args) -> Res<Value> {
    pad(vm, a, false)
}

fn repeated(vm: &mut Vm, s: &JsStr, n: usize) -> Res<JsStr> {
    use crate::string::Flat;
    if s.is_empty() || n == 0 {
        return Ok(JsStr::empty());
    }
    let size = s.len().saturating_mul(n);
    if size > MAX_LEN {
        return vm.range_error("Invalid string length");
    }
    vm.room_for(size)?;
    Ok(match s.flat() {
        Flat::L(b) => JsStr::from_latin1(b.repeat(n)),
        Flat::W(b) => JsStr::from_units(&b.repeat(n)),
    })
}

fn repeat(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text(vm, a, "repeat")?;
    let v = vm.arg(a, 0);
    let count = vm.to_integer(&v)?;
    if count < 0.0 || count.is_infinite() {
        let v = vm.show(&v);
        return vm.range_error(&format!("Invalid count value: {v}"));
    }
    Ok(Value::Str(repeated(vm, &s, count as usize)?))
}

fn slice(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text(vm, a, "slice")?;
    let len = s.len() as f64;
    let (x, y) = (vm.arg(a, 0), vm.arg(a, 1));
    let from = super::array::place(vm, &x, len, 0.0)?;
    let to = super::array::place(vm, &y, len, len)?;
    if from >= to {
        return Ok("".into());
    }
    Ok(Value::Str(s.slice(from as usize, to as usize)))
}

fn substring(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text(vm, a, "substring")?;
    let (x, y) = (vm.arg(a, 0), vm.arg(a, 1));
    let from = clamped(vm, &x, s.len(), 0)?;
    let to = clamped(vm, &y, s.len(), s.len())?;
    Ok(Value::Str(s.slice(from.min(to), from.max(to))))
}

fn substr(vm: &mut Vm, a: Args) -> Res<Value> {
    let s = text(vm, a, "substr")?;
    let len = s.len() as f64;
    let (x, y) = (vm.arg(a, 0), vm.arg(a, 1));
    let from = super::array::place(vm, &x, len, 0.0)?;
    let count = if y.is_undefined() {
        len
    } else {
        vm.to_integer(&y)?
    };
    let count = count.clamp(0.0, len - from);
    Ok(Value::Str(s.slice(from as usize, (from + count) as usize)))
}

/// Greek has two forms of the small sigma: this one ends a word.
fn final_sigma(all: &[char], i: usize) -> bool {
    let ignorable = |c: &&char| {
        unicode::property("Case_Ignorable").is_some_and(|r| unicode::within(r, **c as u32))
    };
    let cased = |c: Option<&char>| {
        c.is_some_and(|c| unicode::property("Cased").is_some_and(|r| unicode::within(r, *c as u32)))
    };
    cased(all[..i].iter().rev().find(|c| !ignorable(c)))
        && !cased(all[i + 1..].iter().find(|c| !ignorable(c)))
}

fn case(vm: &mut Vm, a: Args, upper: bool) -> Res<Value> {
    use crate::string::Flat;
    let s = text(vm, a, if upper { "toUpperCase" } else { "toLowerCase" })?;
    vm.tick(s.len() as u32 / 32)?;
    if let Flat::L(b) = s.flat() {
        if b.is_ascii() {
            let changes = b.iter().any(|c| {
                if upper {
                    c.is_ascii_lowercase()
                } else {
                    c.is_ascii_uppercase()
                }
            });
            if !changes {
                return Ok(Value::Str(s));
            }
            let b = if upper {
                b.to_ascii_uppercase()
            } else {
                b.to_ascii_lowercase()
            };
            return Ok(Value::Str(JsStr::from_latin1(b)));
        }
    }
    let mut out: Vec<u16> = Vec::with_capacity(s.len());
    let all: Vec<Result<char, u16>> = char::decode_utf16(s.units())
        .map(|c| c.map_err(|e| e.unpaired_surrogate()))
        .collect();
    let has_sigma = !upper && all.contains(&Ok('Σ'));
    let chars: Vec<char> = if has_sigma {
        all.iter().map(|c| c.unwrap_or('\u{FFFD}')).collect()
    } else {
        Vec::new()
    };
    for (i, c) in all.iter().enumerate() {
        match c {
            Err(u) => out.push(*u),
            Ok('Σ') if !upper => {
                out.push(if final_sigma(&chars, i) { 0x3C2 } else { 0x3C3 });
            }
            Ok(c) if upper => c
                .to_uppercase()
                .for_each(|c| push_code_point(&mut out, c as u32)),
            Ok(c) => c
                .to_lowercase()
                .for_each(|c| push_code_point(&mut out, c as u32)),
        }
    }
    Ok(Value::Str(JsStr::from_units(&out)))
}
fn to_upper(vm: &mut Vm, a: Args) -> Res<Value> {
    case(vm, a, true)
}
fn to_lower(vm: &mut Vm, a: Args) -> Res<Value> {
    case(vm, a, false)
}

fn trimmed(vm: &mut Vm, a: Args, name: &str, start: bool, end: bool) -> Res<Value> {
    let s = text(vm, a, name)?;
    let (from, to) = crate::conv::trimmed(&s, start, end);
    if from == 0 && to == s.len() {
        return Ok(Value::Str(s));
    }
    Ok(Value::Str(s.slice(from, to)))
}
fn trim(vm: &mut Vm, a: Args) -> Res<Value> {
    trimmed(vm, a, "trim", true, true)
}
fn trim_start(vm: &mut Vm, a: Args) -> Res<Value> {
    trimmed(vm, a, "trimStart", true, false)
}
fn trim_end(vm: &mut Vm, a: Args) -> Res<Value> {
    trimmed(vm, a, "trimEnd", false, true)
}

fn html(vm: &mut Vm, a: Args, tag: &str, attr: &str) -> Res<Value> {
    let s = text(vm, a, tag)?;
    let mut out = Builder::default();
    out.push_str(&format!("<{tag}"));
    if !attr.is_empty() {
        let v = vm.arg(a, 0);
        let v = vm.to_str(&v)?;
        out.push_str(&format!(" {attr}=\""));
        for u in v.units() {
            if u == b'"' as u16 {
                out.push_str("&quot;");
            } else {
                out.push(&JsStr::from_units(&[u]));
            }
        }
        out.push_str("\"");
    }
    out.push_str(">");
    out.push(&s);
    out.push_str(&format!("</{tag}>"));
    Ok(Value::Str(out.finish()))
}

// ---- together with regular expressions ----

/// If the first argument knows how to do this itself, let it.
fn delegated(vm: &mut Vm, a: Args, name: &str, s: SymId, more: bool) -> Res<Option<Value>> {
    let this = vm.this(a);
    if this.is_nullish() {
        return vm.type_error(&format!(
            "String.prototype.{name} called on null or undefined"
        ));
    }
    let r = vm.arg(a, 0);
    if r.obj().is_none() {
        return Ok(None);
    }
    if name == "matchAll" || name == "replaceAll" {
        if let (true, Value::Obj(o)) = (vm.is_regexp(&r)?, &r) {
            let f = vm.get(*o, n::FLAGS)?;
            if f.is_nullish() {
                return vm.type_error("The flags of the regular expression are missing");
            }
            if !vm.to_str(&f)?.units().contains(&(b'g' as u16)) {
                return vm.type_error(&format!(
                    "String.prototype.{name} called with a non-global RegExp argument"
                ));
            }
        }
    }
    let Some(f) = vm.method(&r, s)? else {
        return Ok(None);
    };
    let mut args = vec![this];
    if more {
        args.push(vm.arg(a, 1));
    }
    vm.call(&f, &r, &args).map(Some)
}

fn with_regexp(vm: &mut Vm, a: Args, name: &str, s: SymId, flags: &str) -> Res<Value> {
    if let Some(v) = delegated(vm, a, name, s, false)? {
        return Ok(v);
    }
    let t = text(vm, a, name)?;
    let v = vm.arg(a, 0);
    let body = if v.is_undefined() {
        "".into()
    } else {
        vm.to_str(&v)?
    };
    let p = vm.heap.proto(P::RegExp);
    let r = vm.new_regexp(p, &body, &flags.into())?;
    vm.guard(r);
    let f = vm.get(r, s)?;
    vm.call(&f, &Value::Obj(r), &[Value::Str(t)])
}
fn match_(vm: &mut Vm, a: Args) -> Res<Value> {
    with_regexp(vm, a, "match", sym::MATCH, "")
}
fn match_all(vm: &mut Vm, a: Args) -> Res<Value> {
    with_regexp(vm, a, "matchAll", sym::MATCH_ALL, "g")
}
fn search(vm: &mut Vm, a: Args) -> Res<Value> {
    with_regexp(vm, a, "search", sym::SEARCH, "")
}

/// `$1`, `$&` and so on in a replacement.
#[allow(clippy::too_many_arguments)]
pub fn substitute(
    vm: &mut Vm,
    out: &mut Builder,
    with: &JsStr,
    s: &JsStr,
    at: usize,
    found: &JsStr,
    groups: &[Value],
    named: &Value,
) -> Res<()> {
    let Some(mut from) = with.index_of(&"$".into(), 0) else {
        out.push(with);
        return Ok(());
    };
    out.push(&with.slice(0, from));
    let len = with.len();
    while from < len {
        let c = with.at(from);
        if c != b'$' as u16 || from + 1 >= len {
            let next = with.index_of(&"$".into(), from + 1).unwrap_or(len);
            out.push(&with.slice(from, next));
            from = next;
            continue;
        }
        let digit = |i: usize| {
            let c = with.get(i)?;
            (48..58).contains(&c).then(|| c as usize - 48)
        };
        match with.at(from + 1) as u8 {
            _ if with.at(from + 1) > 127 => {
                out.push_str("$");
                from += 1;
            }
            b'$' => {
                out.push_str("$");
                from += 2;
            }
            b'&' => {
                out.push(found);
                from += 2;
            }
            b'`' => {
                out.push(&s.slice(0, at.min(s.len())));
                from += 2;
            }
            b'\'' => {
                let end = (at + found.len()).min(s.len());
                out.push(&s.slice(end, s.len()));
                from += 2;
            }
            b'0'..=b'9' => {
                let one = digit(from + 1).unwrap_or(0);
                let two = digit(from + 2).map(|d| one * 10 + d);
                let (i, size) = match two {
                    Some(t) if (1..=groups.len()).contains(&t) => (t, 3),
                    _ => (one, 2),
                };
                if (1..=groups.len()).contains(&i) {
                    if let Value::Str(g) = &groups[i - 1] {
                        out.push(g);
                    }
                } else {
                    out.push(&with.slice(from, from + size));
                }
                from += size;
            }
            b'<' if !named.is_undefined() => {
                let Some(end) = with.index_of(&">".into(), from) else {
                    out.push_str("$<");
                    from += 2;
                    continue;
                };
                let k = vm.key_of(&with.slice(from + 2, end));
                let v = vm.get_v(named, k)?;
                if !v.is_undefined() {
                    out.push(&vm.to_str(&v)?);
                }
                from = end + 1;
            }
            _ => {
                out.push_str("$");
                from += 1;
            }
        }
    }
    Ok(())
}

fn replaced(vm: &mut Vm, a: Args, all: bool) -> Res<Value> {
    let name = if all { "replaceAll" } else { "replace" };
    if let Some(v) = delegated(vm, a, name, sym::REPLACE, true)? {
        return Ok(v);
    }
    let s = text(vm, a, name)?;
    let x = vm.arg(a, 0);
    let x = vm.to_str(&x)?;
    let f = vm.arg(a, 1);
    let is_fn = vm.callable(&f);
    let with = if is_fn {
        JsStr::empty()
    } else {
        vm.to_str(&f)?
    };
    let mut out = Builder::default();
    let mut done = 0;
    let mut from = 0;
    let mut any = false;
    while let Some(i) = s.index_of(&x, from) {
        vm.tick(1)?;
        any = true;
        out.push(&s.slice(done, i));
        if is_fn {
            let args = [Value::Str(x.clone()), i.into(), Value::Str(s.clone())];
            let r = vm.call(&f, &Value::Undefined, &args)?;
            out.push(&vm.to_str(&r)?);
        } else {
            substitute(vm, &mut out, &with, &s, i, &x, &[], &Value::Undefined)?;
        }
        done = i + x.len();
        from = done.max(i + 1);
        if !all || from > s.len() || out.len() > MAX_LEN {
            break;
        }
    }
    if !any {
        return Ok(Value::Str(s));
    }
    out.push(&s.slice(done, s.len()));
    if out.len() > MAX_LEN {
        return vm.range_error("Invalid string length");
    }
    Ok(Value::Str(out.finish()))
}
fn replace(vm: &mut Vm, a: Args) -> Res<Value> {
    replaced(vm, a, false)
}
fn replace_all(vm: &mut Vm, a: Args) -> Res<Value> {
    replaced(vm, a, true)
}

fn split(vm: &mut Vm, a: Args) -> Res<Value> {
    if let Some(v) = delegated(vm, a, "split", sym::SPLIT, true)? {
        return Ok(v);
    }
    let s = text(vm, a, "split")?;
    let l = vm.arg(a, 1);
    let limit = if l.is_undefined() {
        u32::MAX
    } else {
        vm.to_uint32(&l)?
    } as usize;
    let sep = vm.arg(a, 0);
    let x = vm.to_str(&sep)?;
    let mut out = Vec::new();
    if limit == 0 {
        return Ok(Value::Obj(vm.new_array(out)));
    }
    if sep.is_undefined() || s.is_empty() {
        if !(s.is_empty() && !sep.is_undefined() && x.is_empty()) {
            out.push(Value::Str(s));
        }
        return Ok(Value::Obj(vm.new_array(out)));
    }
    if x.is_empty() {
        for i in 0..s.len().min(limit) {
            out.push(vm.char_at(&s, i));
        }
        vm.tick(out.len() as u32 / 8)?;
        return Ok(Value::Obj(vm.new_array(out)));
    }
    let mut from = 0;
    while let Some(i) = s.index_of(&x, from) {
        vm.tick(1)?;
        out.push(Value::Str(s.slice(from, i)));
        if out.len() >= limit {
            return Ok(Value::Obj(vm.new_array(out)));
        }
        from = i + x.len();
    }
    out.push(Value::Str(s.slice(from, s.len())));
    Ok(Value::Obj(vm.new_array(out)))
}
