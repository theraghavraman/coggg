//! Worlds beside a page's own, for the scripts of extensions (3.3): see
//! [`crate::agent`]. This is how word goes from one to the others.

use crate::{agent, call_global, host, Env, Outcome, PageScript};
use cognet_engine::dom::Document;
use cognet_js::heap::Args;
use cognet_js::value::Value;
use cognet_js::vm::{Res, Vm};

/// The numbers of worlds begin here; no window has one that high.
const FIRST: u64 = 1 << 52;

/// The realm of the page itself, if an extension's script is running.
pub(crate) fn main_realm(vm: &Vm) -> Option<u32> {
    let agent = agent::running()?;
    if !agent.is_world(vm.realm) {
        return None;
    }
    agent.realm_of(agent.page_of(vm.realm))
}

fn worlds(vm: &mut Vm, a: Args) -> Res<Value> {
    let what = crate::arg_str(vm, a, 0)?;
    let Some(agent) = agent::running() else {
        return Ok(Value::from(0.0));
    };
    if what == "turn" {
        return Ok(Value::from(agent.turn.get() as f64));
    }
    // Only plain values go from one to the other.
    let mut args = vec![crate::s(&what)];
    let mut bytes = Vec::new();
    for i in 1..a.n {
        let v = vm.arg(a, i);
        if let Some(b) = vm.source_bytes(&v) {
            bytes.push((args.len(), b));
            args.push(Value::Undefined);
        } else {
            args.push(if v.obj().is_some() {
                Value::Undefined
            } else {
                v
            });
        }
    }
    let mut all = 0u32;
    for realm in agent.others(vm.realm) {
        if !agent::fetch(realm) {
            continue;
        }
        // The page goes along.
        let _ = agent::with(realm, |_| ());
        let r = vm.in_realm(realm, |vm| {
            for (i, b) in &bytes {
                let v = vm.bytes_value(b)?;
                vm.keep(&v);
                args[*i] = v;
            }
            call_global(vm, "__cognet_cross", &args)
        })?;
        all |= r.num().unwrap_or(0.0) as u32;
        // Nobody else hears of it.
        if all & 2 != 0 {
            break;
        }
    }
    // Back to where it was.
    host(vm, |_| Ok(()))?;
    Ok(Value::from(all as f64))
}

pub(crate) fn install(vm: &mut Vm) {
    native!(vm, "__c_worlds", 1, worlds);
}

impl PageScript {
    /// A world for the scripts of an extension beside this page's own, which
    /// it is lent by `number`.
    pub fn world(&self, window: u64) -> Option<(u64, PageScript)> {
        let new = PageScript::beside(&self.agent, None)?;
        let number = FIRST + crate::unique();
        self.agent.add_world(window, number, new.realm);
        Some((number, new))
    }

    /// These are scripts of an extension: `info` says of which, as JSON.
    pub fn extension(&mut self, doc: &mut Document, env: Env, info: &str) -> Outcome {
        let info = crate::s(info);
        self.enter(doc, env, |vm| {
            call_global(vm, "__cognet_extension", &[info])
        })
        .1
    }

    /// Run code for an extension; what comes of it as JSON. Of a promise,
    /// what it has come to by the end.
    pub fn inject(
        &mut self,
        doc: &mut Document,
        env: Env,
        code: &str,
    ) -> (Result<String, String>, Outcome) {
        let code = crate::s(code);
        let (_, out) = self.enter(doc, env, |vm| call_global(vm, "__cognet_inject", &[code]));
        let said = self.ask("__cognet_injected", &[]);
        let text = said.ok().and_then(|v| match v {
            Value::Str(s) => Some(s.to_rust()),
            _ => None,
        });
        let text = text.unwrap_or_default();
        let r = match text.strip_prefix('!') {
            Some(e) => Err(e.to_string()),
            None if text.is_empty() => Ok("null".to_string()),
            None => Ok(text),
        };
        (r, out)
    }

    /// Tell the page's own scripts, or those of a new world, that there are
    /// others now.
    pub fn crossing(&mut self, doc: &mut Document, env: Env, apart: bool) -> Outcome {
        self.enter(doc, env, |vm| {
            call_global(vm, "__cognet_crossing", &[apart.into()])
        })
        .1
    }
}

/// Whether a number is a world's, not a window's.
pub fn is_world(number: u64) -> bool {
    number >= FIRST
}
