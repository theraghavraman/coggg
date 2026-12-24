//! Functions on JavaScript's strings that a module can import without
//! anything being given for them.

use super::*;
use crate::string::JsStr;
use crate::vm::*;
use std::cmp::Ordering;

const NAMES: [&str; 13] = [
    "cast",
    "test",
    "fromCharCodeArray",
    "intoCharCodeArray",
    "fromCharCode",
    "fromCodePoint",
    "charCodeAt",
    "codePointAt",
    "length",
    "concat",
    "substring",
    "equals",
    "compare",
];

pub fn named(name: &str) -> Option<u8> {
    NAMES.iter().position(|n| *n == name).map(|i| i as u8)
}

/// Whether a function type is right for one of them.
pub fn fits(which: u8, sig: u32, types: &mut Types) -> bool {
    let units = types.group(vec![types::Def {
        comp: types::Comp::Array(types::Field {
            ty: types::Storage::I16,
            mutable: true,
        }),
        sup: None,
        fin: true,
    }]);
    let (i, s) = (Ty::I32, Ty::EXTERN);
    let (a, text) = (
        Ty::nullable(HeapType::Type(units)),
        Ty::never_null(HeapType::Extern),
    );
    let (params, result): (&[Ty], Ty) = match which {
        0 => (&[s], text),
        1 | 8 => (&[s], i),
        2 => (&[a, i, i], text),
        3 => (&[s, a, i], i),
        4 | 5 => (&[i], text),
        6 | 7 => (&[s, i], i),
        9 => (&[s, s], text),
        10 => (&[s, i, i], text),
        _ => (&[s, s], i),
    };
    types.func(params, &[result]) == sig
}

/// Run one of them on its registers.
pub fn run(vm: &mut Vm, which: u8, regs: &mut [u64]) -> Res<()> {
    let args = [regs[0], regs[1], regs[2]];
    let int = |i: usize| args[i] as u32;
    let text = |vm: &mut Vm, i: usize| -> Res<JsStr> {
        let v = refs::as_object(args[i]).and_then(|o| vm.wasm(o));
        match v {
            Some(WasmObj::Outside(Value::Str(s))) => Ok(s.clone()),
            _ => vm.wasm_trap(Trap::Text),
        }
    };
    let array = |vm: &Vm, i: usize| {
        let o = refs::as_object(args[i])?;
        matches!(vm.wasm(o), Some(WasmObj::Array(..))).then_some(o)
    };
    let mut new = None;
    let mut out = 0;
    match which {
        0 => {
            text(vm, 0)?;
            return Ok(());
        }
        1 => out = text(vm, 0).is_ok() as u32,
        2 => {
            let (from, to) = (int(1) as usize, int(2) as usize);
            let Some(o) = array(vm, 0) else {
                return vm.wasm_trap(Trap::Null);
            };
            let part = match vm.wasm(o) {
                Some(WasmObj::Array(_, Items::B2(v))) => v.get(from..to).map(JsStr::from_units),
                _ => None,
            };
            match part {
                Some(s) => new = Some(s),
                None => return vm.wasm_trap(Trap::ArrayBounds),
            }
        }
        3 => {
            let s = text(vm, 0)?.units();
            let at = int(2) as usize;
            let Some(o) = array(vm, 1) else {
                return vm.wasm_trap(Trap::Null);
            };
            let done = match vm.wasm_mut(o) {
                Some(WasmObj::Array(_, Items::B2(v))) => v
                    .get_mut(at..at + s.len())
                    .map(|part| part.copy_from_slice(&s)),
                _ => None,
            };
            if done.is_none() {
                return vm.wasm_trap(Trap::ArrayBounds);
            }
            out = s.len() as u32;
        }
        4 => new = Some(JsStr::from_units(&[int(0) as u16])),
        5 => {
            let c = int(0);
            if c > 0x10ffff {
                return vm.wasm_trap(Trap::Text);
            }
            new = Some(JsStr::from_code_point(c));
        }
        6 | 7 => {
            let s = text(vm, 0)?;
            let i = int(1) as usize;
            if i >= s.len() {
                return vm.wasm_trap(Trap::Text);
            }
            out = if which == 6 {
                s.at(i) as u32
            } else {
                s.code_point_at(i).0
            };
        }
        8 => out = text(vm, 0)?.len() as u32,
        9 => {
            let (a, b) = (text(vm, 0)?, text(vm, 1)?);
            if a.len() + b.len() > crate::string::MAX_LEN {
                return vm.wasm_trap(Trap::Text);
            }
            new = Some(JsStr::concat(&a, &b));
        }
        10 => {
            let s = text(vm, 0)?;
            let (from, to) = (int(1) as usize, int(2) as usize);
            new = Some(if from > to || from > s.len() {
                JsStr::empty()
            } else {
                s.slice(from, to.min(s.len()))
            });
        }
        11 => {
            // Null is allowed here, and equal to itself.
            out = match (args[0] == refs::NULL, args[1] == refs::NULL) {
                (true, true) => 1,
                (false, false) => (text(vm, 0)? == text(vm, 1)?) as u32,
                (a, _) => {
                    text(vm, a as usize)?;
                    0
                }
            };
        }
        _ => {
            let (a, b) = (text(vm, 0)?, text(vm, 1)?);
            out = match a.units().cmp(&b.units()) {
                Ordering::Less => -1i32 as u32,
                Ordering::Equal => 0,
                Ordering::Greater => 1,
            };
        }
    }
    regs[0] = match new {
        Some(s) => {
            let mark = vm.temps.len();
            let v = vm.js_to_ref(&Value::Str(s));
            vm.temps.truncate(mark);
            v
        }
        None => out as u64,
    };
    Ok(())
}
