//! Global functions and values that belong to nothing else.

use super::*;
use crate::parser::Options;
use crate::resolve::Mode;
use crate::string::JsStr;

pub fn setup(vm: &mut Vm) {
    let g = vm.global;
    vm.def(g, n::GLOBAL_THIS, g, WC);
    vm.def(g, n::N_UNDEFINED, Value::Undefined, 0);
    vm.def(g, n::N_NAN, Value::NAN, 0);
    vm.def(g, n::N_INFINITY, f64::INFINITY, 0);
    vm.intr.eval = vm.add_fn(g, "eval", 1, eval);
    const MARKS: &str = "-_.!~*'()";
    const RESERVED: &str = ";/?:@&=+$,";
    vm.add_fns(
        g,
        &[
            ("encodeURI", 1, |vm, a| {
                encode(vm, a, &[MARKS, RESERVED, "#"])
            }),
            ("encodeURIComponent", 1, |vm, a| encode(vm, a, &[MARKS])),
            ("decodeURI", 1, |vm, a| decode(vm, a, ";/?:@&=+$,#")),
            ("decodeURIComponent", 1, |vm, a| decode(vm, a, "")),
            ("escape", 1, escape),
            ("unescape", 1, unescape),
        ],
    );
}

/// `eval` called through another name: always in the global scope.
fn eval(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let Value::Str(s) = v else { return Ok(v) };
    let source = vm.source_within(s);
    let mode = Mode::Eval {
        own_vars: false,
        direct: false,
    };
    let code = vm.compile_text(&source, &Options::default(), mode, None)?;
    let g = Value::Obj(vm.global);
    vm.run_code(code, u32::MAX, NO_ENV, &g, None)
}

fn encode(vm: &mut Vm, a: Args, plain: &[&str]) -> Res<Value> {
    let v = vm.arg(a, 0);
    let s = vm.to_str(&v)?;
    let mut out = String::with_capacity(s.len());
    let mut buf = [0; 4];
    for c in char::decode_utf16(s.units()) {
        match c {
            Err(_) => return vm.throw(P::URIError, "URI malformed"),
            Ok(c) if c.is_ascii_alphanumeric() || plain.iter().any(|p| p.contains(c)) => {
                out.push(c)
            }
            Ok(c) => {
                for b in c.encode_utf8(&mut buf).bytes() {
                    out.push_str(&format!("%{b:02X}"));
                }
            }
        }
    }
    vm.tick(s.len() as u32 / 16)?;
    Ok(out.into())
}

fn decode(vm: &mut Vm, a: Args, keep: &str) -> Res<Value> {
    let v = vm.arg(a, 0);
    let s = vm.to_str(&v)?;
    if s.index_of(&"%".into(), 0).is_none() {
        return Ok(Value::Str(s));
    }
    let u = s.units();
    let byte = |i: usize| -> Option<u8> {
        if *u.get(i)? != 37 {
            return None;
        }
        let d = |i: usize| char::from_u32(*u.get(i)? as u32)?.to_digit(16);
        Some((d(i + 1)? * 16 + d(i + 2)?) as u8)
    };
    let mut out: Vec<u16> = Vec::with_capacity(u.len());
    let mut i = 0;
    while i < u.len() {
        if u[i] != 37 {
            out.push(u[i]);
            i += 1;
            continue;
        }
        let Some(b) = byte(i) else {
            return vm.throw(P::URIError, "URI malformed");
        };
        let size = match b {
            0..=127 => 1,
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => return vm.throw(P::URIError, "URI malformed"),
        };
        let all: Option<Vec<u8>> = (0..size).map(|k| byte(i + k * 3)).collect();
        let c = all.as_deref().and_then(|b| std::str::from_utf8(b).ok());
        let Some(c) = c.and_then(|c| c.chars().next()) else {
            return vm.throw(P::URIError, "URI malformed");
        };
        if keep.contains(c) {
            out.extend_from_slice(&u[i..i + 3]);
        } else {
            crate::string::push_code_point(&mut out, c as u32);
        }
        i += size * 3;
    }
    vm.tick(u.len() as u32 / 16)?;
    Ok(Value::Str(JsStr::from_units(&out)))
}

fn escape(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let s = vm.to_str(&v)?;
    let mut out = String::with_capacity(s.len());
    for c in s.units() {
        match char::from_u32(c as u32) {
            Some(x) if x.is_ascii_alphanumeric() || "@*_+-./".contains(x) => out.push(x),
            _ if c < 256 => out.push_str(&format!("%{c:02X}")),
            _ => out.push_str(&format!("%u{c:04X}")),
        }
    }
    Ok(out.into())
}

fn unescape(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let s = vm.to_str(&v)?;
    let u = s.units();
    let hex = |i: usize, n: usize| -> Option<u16> {
        (0..n)
            .try_fold(0u32, |v, k| {
                Some(v * 16 + char::from_u32(*u.get(i + k)? as u32)?.to_digit(16)?)
            })
            .map(|v| v as u16)
    };
    let mut out = Vec::with_capacity(u.len());
    let mut i = 0;
    while i < u.len() {
        if u[i] == 37 {
            if u.get(i + 1) == Some(&117) {
                if let Some(v) = hex(i + 2, 4) {
                    out.push(v);
                    i += 6;
                    continue;
                }
            } else if let Some(v) = hex(i + 1, 2) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(u[i]);
        i += 1;
    }
    Ok(Value::Str(JsStr::from_units(&out)))
}
