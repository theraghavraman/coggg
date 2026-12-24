//! Keys of databases as text that sorts the way the keys do: numbers, then
//! dates, texts, bytes and lists.
//!
//! Each begins with a sign for its kind. The signs up to U+00FF stand for
//! bytes; in UTF-8 they sort as the bytes do.

use crate::Datum;
use cognet_js::heap::{Args, Kind, P};
use cognet_js::string::JsStr;
use cognet_js::value::Value;
use cognet_js::vm::{Res, Vm};

const NUMBER: u8 = 0x10;
const DATE: u8 = 0x20;
const TEXT: u8 = 0x30;
const BYTES: u8 = 0x40;
const LIST: u8 = 0x50;

/// Most lists within lists.
const DEEPEST: usize = 100;

/// A number so that smaller ones come first.
fn put_number(out: &mut Vec<u8>, kind: u8, v: f64) {
    // There is one zero.
    let bits = (if v == 0.0 { 0.0 } else { v }).to_bits();
    let bits = if bits >> 63 == 1 {
        !bits
    } else {
        bits | 1 << 63
    };
    out.push(kind);
    out.extend(bits.to_be_bytes());
}

/// Units one after the other: 1 to 3 bytes each, and never a 0.
fn put_units(out: &mut Vec<u8>, kind: u8, units: impl Iterator<Item = u16>) {
    out.push(kind);
    for u in units {
        match u as u32 {
            u @ 0..=0x7e => out.push(u as u8 + 1),
            u @ 0x7f..=0x407e => {
                let v = u - 0x7f;
                out.extend([0x80 | (v >> 8) as u8, v as u8]);
            }
            u => out.extend([0xc0, (u >> 8) as u8, u as u8]),
        }
    }
    out.push(0);
}

/// `None` if it can't be a key.
fn put(vm: &mut Vm, v: &Value, out: &mut Vec<u8>, inside: &mut Vec<u32>) -> Res<Option<()>> {
    match v {
        Value::Num(n) if !n.is_nan() => put_number(out, NUMBER, *n),
        Value::Str(s) => {
            let units: Vec<u16> = (0..s.len()).filter_map(|i| s.get(i)).collect();
            put_units(out, TEXT, units.into_iter());
        }
        Value::Obj(o) => {
            if let Kind::Date(d) = &vm.heap.obj(*o).kind {
                if d.is_nan() {
                    return Ok(None);
                }
                put_number(out, DATE, *d);
                return Ok(Some(()));
            }
            if let Some(b) = vm.source_bytes(v) {
                put_units(out, BYTES, b.into_iter().map(u16::from));
                return Ok(Some(()));
            }
            if !matches!(vm.heap.obj(*o).kind, Kind::Array) {
                return Ok(None);
            }
            if inside.len() >= DEEPEST || inside.contains(&o.0) {
                return Ok(None);
            }
            inside.push(o.0);
            out.push(LIST);
            for i in 0..vm.length_of(*o)?.min(u32::MAX as usize) as u32 {
                let v = vm.get(*o, i)?;
                if put(vm, &v, out, inside)?.is_none() {
                    return Ok(None);
                }
            }
            out.push(0);
            inside.pop();
        }
        _ => return Ok(None),
    }
    Ok(Some(()))
}

fn number(b: &mut &[u8]) -> Option<f64> {
    let (n, rest) = b.split_first_chunk::<8>()?;
    *b = rest;
    let bits = u64::from_be_bytes(*n);
    let bits = if bits >> 63 == 1 {
        bits & !(1 << 63)
    } else {
        !bits
    };
    Some(f64::from_bits(bits))
}

fn units(b: &mut &[u8]) -> Option<Vec<u16>> {
    let mut out = Vec::new();
    loop {
        let (first, rest) = b.split_first()?;
        *b = rest;
        match *first {
            0 => return Some(out),
            c @ 1..=0x7f => out.push(c as u16 - 1),
            c @ 0x80..=0xbf => {
                let (d, rest) = b.split_first()?;
                *b = rest;
                out.push(((c as u16 & 0x3f) << 8 | *d as u16) + 0x7f);
            }
            _ => {
                let (d, rest) = b.split_first_chunk::<2>()?;
                *b = rest;
                out.push(u16::from_be_bytes(*d));
            }
        }
    }
}

fn read(vm: &mut Vm, b: &mut &[u8]) -> Res<Value> {
    let kind = b.first().copied().unwrap_or(0);
    *b = b.get(1..).unwrap_or(&[]);
    Ok(match kind {
        NUMBER => Value::Num(number(b).unwrap_or(0.0)),
        DATE => {
            let ms = number(b).unwrap_or(0.0);
            Value::Obj(vm.alloc_as(P::Date, Kind::Date(ms)))
        }
        TEXT => Value::Str(JsStr::from_units(&units(b).unwrap_or_default())),
        BYTES => {
            let bytes = units(b).unwrap_or_default();
            let bytes: Vec<u8> = bytes.into_iter().map(|u| u as u8).collect();
            Value::Obj(vm.new_buffer(bytes))
        }
        LIST => {
            let mut all = Vec::new();
            while b.first().is_some_and(|k| *k != 0) {
                let v = read(vm, b)?;
                vm.keep(&v);
                all.push(v);
            }
            *b = b.get(1..).unwrap_or(&[]);
            Value::Obj(vm.new_array(all))
        }
        _ => Value::Undefined,
    })
}

/// The kind and content of what a script gave.
pub(crate) fn datum(vm: &mut Vm, v: &Value) -> Res<Datum> {
    Ok(match v {
        Value::Undefined | Value::Null => Datum::None,
        Value::Bool(b) => Datum::Flag(*b),
        Value::Num(n) => Datum::Number(*n),
        _ => match vm.source_bytes(v) {
            Some(b) => Datum::Bytes(b),
            None => Datum::Text(vm.to_str(v)?.to_rust()),
        },
    })
}

pub(crate) fn value(vm: &mut Vm, d: &Datum) -> Res<Value> {
    Ok(match d {
        Datum::None => Value::Null,
        Datum::Flag(b) => Value::from(*b),
        Datum::Number(n) => Value::from(*n),
        Datum::Text(t) => Value::from(t.as_str()),
        Datum::Bytes(b) => vm.bytes_value(b)?,
    })
}

pub(crate) fn install(vm: &mut Vm) {
    native!(vm, "__c_key", 1, |vm: &mut Vm, a: Args| {
        let v = vm.arg(a, 0);
        let mut out = Vec::new();
        Ok(match put(vm, &v, &mut out, &mut Vec::new())? {
            Some(()) => {
                let t: String = out.iter().map(|b| *b as char).collect();
                Value::from(t.as_str())
            }
            None => Value::Null,
        })
    });
    native!(vm, "__c_unkey", 1, |vm: &mut Vm, a: Args| {
        let v = vm.arg(a, 0);
        let t = vm.to_str(&v)?.to_rust();
        let b: Vec<u8> = t.chars().map(|c| c as u32 as u8).collect();
        read(vm, &mut b.as_slice())
    });
    // Something of a database: an answer as a list, or an error's name and
    // words as an object.
    native!(vm, "__c_db", 1, |vm: &mut Vm, a: Args| {
        let v = vm.arg(a, 0);
        let kind = vm.to_str(&v)?.to_rust();
        let mut values = Vec::new();
        for v in vm.args_from(a, 1) {
            values.push(datum(vm, &v)?);
        }
        let db = crate::host(vm, |h| Ok(h.env.db.clone()))?;
        let answer = match db {
            Some(d) => (d.0)(&kind, values),
            None => Err(("UnknownError".into(), "there are no databases here".into())),
        };
        match answer {
            Ok(all) => {
                let mut out = Vec::with_capacity(all.len());
                for d in &all {
                    let v = value(vm, d)?;
                    vm.keep(&v);
                    out.push(v);
                }
                Ok(Value::Obj(vm.new_array(out)))
            }
            Err((name, why)) => Ok(Value::from(format!("{name}\n{why}").as_str())),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number_text(v: f64) -> Vec<u8> {
        let mut out = Vec::new();
        put_number(&mut out, NUMBER, v);
        out
    }

    #[test]
    fn numbers_and_texts_sort_as_they_should() {
        let all = [
            f64::NEG_INFINITY,
            -1e300,
            -2.0,
            -1.5,
            -1e-300,
            0.0,
            1e-300,
            1.0,
            2.0,
            1e300,
            f64::INFINITY,
        ];
        for w in all.windows(2) {
            assert!(number_text(w[0]) < number_text(w[1]), "{w:?}");
        }
        assert_eq!(number_text(0.0), number_text(-0.0));
        for v in all {
            assert_eq!(number(&mut &number_text(v)[1..]), Some(v));
        }
        let text = |u: &[u16]| {
            let mut out = Vec::new();
            put_units(&mut out, TEXT, u.iter().copied());
            out
        };
        let all: [&[u16]; 9] = [
            &[],
            &[0],
            &[0, 0],
            &[1],
            &[0x7e],
            &[0x7f],
            &[0x407e],
            &[0x407f],
            &[0xffff, 1],
        ];
        for w in all.windows(2) {
            assert!(text(w[0]) < text(w[1]), "{w:?}");
        }
        for u in all {
            assert_eq!(units(&mut &text(u)[1..]).as_deref(), Some(u));
        }
    }
}
