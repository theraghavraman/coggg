//! Run the official test suite of JavaScript, https://github.com/tc39/test262
//!
//!     test262 PATH-TO-TEST262 [--jobs N] [--quiet] [--collect-every BYTES] [PART-OF-A-NAME…]

use cognet_js::cli::{describe, Files};
use cognet_js::heap::{Args, WC};
use cognet_js::value::Value;
use cognet_js::vm::{Halt, Host, ModuleAnswer, Res, Vm};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(feature = "jit")]
#[global_allocator]
static MEMORY: cognet_js::alloc::Quick = cognet_js::alloc::Quick;

/// Proposals that aren't part of the language yet, or parts that this
/// engine doesn't have.
const WITHOUT: &[&str] = &[
    "Temporal",
    "ShadowRealm",
    "decorators",
    "source-phase-imports",
    "source-phase-imports-module-source",
    "import-defer",
    "tail-call-optimization",
    "IsHTMLDDA",
    "canonical-tz",
    "immutable-arraybuffer",
    "joint-iteration",
    "await-dictionary",
    "error-stack-accessor",
    "iterator-chunking",
    "iterator-includes",
    "Iterator.prototype.join",
    "Atomics.waitAsync",
];

#[derive(Default, Clone)]
struct Meta {
    negative: Option<(String, String)>,
    includes: Vec<String>,
    flags: Vec<String>,
    features: Vec<String>,
}

fn list(line: &str) -> Vec<String> {
    let l = line.trim().trim_start_matches('[').trim_end_matches(']');
    l.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn meta(text: &str) -> Meta {
    let mut m = Meta::default();
    let Some(part) = text
        .split("/*---")
        .nth(1)
        .and_then(|p| p.split("---*/").next())
    else {
        return m;
    };
    let lines: Vec<&str> = part.split(['\n', '\r']).collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        let mut all = |rest: &str| {
            let mut v = list(rest);
            while v.is_empty() || !rest.contains('[') {
                match lines.get(i).map(|l| l.trim()) {
                    Some(l) if l.starts_with("- ") => v.push(l[2..].trim().to_string()),
                    _ => break,
                }
                i += 1;
            }
            v
        };
        if let Some(r) = line.strip_prefix("includes:") {
            m.includes = all(r);
        } else if let Some(r) = line.strip_prefix("flags:") {
            m.flags = all(r);
        } else if let Some(r) = line.strip_prefix("features:") {
            m.features = all(r);
        } else if line.starts_with("negative:") {
            let (mut phase, mut kind) = (String::new(), String::new());
            while let Some(l) = lines.get(i) {
                let l = l.trim();
                if let Some(p) = l.strip_prefix("phase:") {
                    phase = p.trim().into();
                } else if let Some(t) = l.strip_prefix("type:") {
                    kind = t.trim().into();
                } else {
                    break;
                }
                i += 1;
            }
            m.negative = Some((phase, kind));
        }
    }
    m
}

struct TestHost {
    files: Files,
    printed: Arc<Mutex<Vec<String>>>,
}

impl Host for TestHost {
    fn load_module(&mut self, vm: &mut Vm, from: &str, what: &str, kind: &str) -> ModuleAnswer {
        self.files.load_module(vm, from, what, kind)
    }
    fn module_known(&mut self, url: &str, id: u32) {
        self.files.module_known(url, id);
    }
    fn print(&mut self, _: &str, text: &str) {
        self.printed.lock().expect("a lock").push(text.to_string());
    }
}

fn print(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let s = vm.to_text(&v)?;
    vm.with_host(|h, _| h.print("log", &s));
    Ok(Value::Undefined)
}

fn eval_script(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let s = vm.to_text(&v)?;
    vm.run_script(&s, "")
}

fn detach(vm: &mut Vm, a: Args) -> Res<Value> {
    if let Value::Obj(o) = vm.arg(a, 0) {
        vm.detach(o);
    }
    Ok(Value::Null)
}

fn gc(vm: &mut Vm, _: Args) -> Res<Value> {
    vm.collect();
    Ok(Value::Undefined)
}

fn create_realm(vm: &mut Vm, _: Args) -> Res<Value> {
    let r = vm.new_realm();
    let o = vm.in_realm(r, helpers);
    vm.guard(o);
    Ok(Value::Obj(o))
}

/// What tests find as `$262` in the realm that runs.
fn helpers(vm: &mut Vm) -> cognet_js::value::ObjId {
    let g = vm.global;
    vm.add_fn(g, "print", 1, print);
    let o = vm.new_object();
    vm.add_fn(o, "evalScript", 1, eval_script);
    vm.add_fn(o, "createRealm", 0, create_realm);
    vm.add_fn(o, "detachArrayBuffer", 1, detach);
    vm.add_fn(o, "gc", 0, gc);
    let k = vm.atom("global");
    vm.def(o, k, g, WC);
    let agent = vm.new_object();
    let k = vm.atom("agent");
    vm.def(o, k, agent, WC);
    let k = vm.atom("$262");
    vm.def(g, k, o, WC);
    o
}

struct Suite {
    /// How often to collect garbage, to find what is freed too early.
    every: Option<usize>,
    root: String,
    harness: HashMap<String, String>,
}

/// What went wrong, or nothing.
fn run(s: &Suite, path: &str, text: &str, m: &Meta, strict: bool) -> Result<(), String> {
    let mut vm = Vm::new();
    if let Some(n) = s.every {
        vm.heap.collect_every(n);
    }
    let printed = Arc::new(Mutex::new(Vec::new()));
    vm.set_host(Box::new(TestHost {
        files: Files::default(),
        printed: printed.clone(),
    }));
    vm.limits.until = Some(Instant::now() + Duration::from_secs(20));
    vm.limits.heap = 1 << 30;
    vm.limits.frames = 4000;
    helpers(&mut vm);
    let raw = m.flags.iter().any(|f| f == "raw");
    let is_async = m.flags.iter().any(|f| f == "async");
    if !raw {
        let mut files = vec!["assert.js", "sta.js"];
        if is_async {
            files.push("doneprintHandle.js");
        }
        files.extend(m.includes.iter().map(String::as_str));
        for f in files {
            let Some(t) = s.harness.get(f) else {
                return Err(format!("no harness file {f}"));
            };
            if let Err(h) = vm.run_script(t, f) {
                return Err(format!("harness {f}: {}", describe(&mut vm, &h)));
            }
        }
    }
    let r = if m.flags.iter().any(|f| f == "module") {
        vm.parse_module(text, path)
            .map_err(|h| ("parse", h))
            .and_then(|id| {
                vm.with_host(|h, _| h.module_known(path, id));
                let r = vm.run_module(id).map_err(|h| ("resolution", h))?;
                vm.run_jobs().map_err(|h| ("runtime", h))?;
                match vm.promise_state(r) {
                    Some((cognet_js::heap::State::Rejected, e)) => Err(("runtime", Halt::Throw(e))),
                    _ => Ok(()),
                }
            })
    } else {
        let text = if strict {
            format!("\"use strict\";\n{text}")
        } else {
            text.to_string()
        };
        vm.check_script(&text, path)
            .map_err(|h| ("parse", h))
            .and_then(|_| {
                vm.run_script(&text, path).map_err(|h| ("runtime", h))?;
                Ok(())
            })
    };
    let r = r.and_then(|_| vm.run_jobs().map_err(|h| ("runtime", h)));
    match (&m.negative, r) {
        (None, Err((_, h))) => Err(describe(&mut vm, &h)),
        (None, Ok(())) if is_async => {
            let p = printed.lock().expect("a lock");
            match p.first() {
                Some(t) if t == "Test262:AsyncTestComplete" => Ok(()),
                Some(t) => Err(t.clone()),
                None => Err("the test never said it was done".into()),
            }
        }
        (None, Ok(())) => Ok(()),
        (Some((phase, kind)), Ok(())) => Err(format!("no {kind} in phase {phase}")),
        (Some((phase, kind)), Err((at, h))) => {
            let name = match &h {
                Halt::Throw(Value::Obj(o)) => vm.class_name(*o),
                _ => describe(&mut vm, &h),
            };
            // Errors of modules it imports count as "resolution".
            if name == *kind && (at == phase || (phase == "resolution" && at == "runtime")) {
                Ok(())
            } else {
                Err(format!("{name} in phase {at} instead of {kind} in {phase}"))
            }
        }
    }
}

fn walk(p: &Path, out: &mut Vec<String>) {
    if p.is_dir() {
        let Ok(d) = std::fs::read_dir(p) else { return };
        let mut v: Vec<_> = d.filter_map(|e| e.ok().map(|e| e.path())).collect();
        v.sort();
        v.iter().for_each(|p| walk(p, out));
    } else if let Some(s) = p.to_str() {
        if s.ends_with(".js") && !s.contains("_FIXTURE") {
            out.push(s.into());
        }
    }
}

fn main() {
    let mut jobs = std::thread::available_parallelism().map_or(2, |n| n.get());
    let (mut root, mut only, mut quiet, mut every) = (None, Vec::new(), false, None);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--jobs" => jobs = args.next().and_then(|n| n.parse().ok()).unwrap_or(jobs),
            "--quiet" => quiet = true,
            "--collect-every" => every = args.next().and_then(|n| n.parse().ok()),
            _ if root.is_none() => root = Some(a),
            _ => only.push(a),
        }
    }
    let Some(root) = root else {
        eprintln!("test262 PATH-TO-TEST262 [--jobs N] [--quiet] [PART-OF-A-NAME…]");
        std::process::exit(2);
    };
    let mut names = Vec::new();
    walk(&Path::new(&root).join("harness"), &mut names);
    let start = format!("{root}/harness/");
    let harness = names
        .into_iter()
        .filter_map(|n| {
            Some((
                n.strip_prefix(&start)?.to_string(),
                std::fs::read_to_string(&n).ok()?,
            ))
        })
        .collect();
    let mut files = Vec::new();
    for d in ["language", "built-ins", "annexB"] {
        walk(&Path::new(&root).join("test").join(d), &mut files);
    }
    files.retain(|f| only.is_empty() || only.iter().any(|o| f.contains(o.as_str())));
    let suite = Arc::new(Suite {
        every,
        root,
        harness,
    });
    let files = Arc::new(files);
    let next = Arc::new(AtomicUsize::new(0));
    // By folder: right, wrong, left out.
    type Counts = BTreeMap<String, [usize; 3]>;
    let counts: Arc<Mutex<Counts>> = Arc::default();
    let threads: Vec<_> = (0..jobs)
        .map(|_| {
            let (suite, files, next, counts) =
                (suite.clone(), files.clone(), next.clone(), counts.clone());
            let go = move || {
                cognet_js::stack::set_room(100 << 20);
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(f) = files.get(i) else { return };
                    one(&suite, f, quiet, &counts);
                }
            };
            std::thread::Builder::new()
                .stack_size(128 << 20)
                .spawn(go)
                .expect("a thread")
        })
        .collect();
    for t in threads {
        let _ = t.join();
    }
    let counts = counts.lock().expect("a lock");
    let mut all = [0; 3];
    for (k, c) in counts.iter() {
        if c[1] > 0 || !quiet {
            println!(
                "{:>6} right {:>5} wrong {:>5} left out  {k}",
                c[0], c[1], c[2]
            );
        }
        (0..3).for_each(|i| all[i] += c[i]);
    }
    let share = 100.0 * all[0] as f64 / (all[0] + all[1]).max(1) as f64;
    println!(
        "{} right, {} wrong ({share:.2} %), {} left out",
        all[0], all[1], all[2]
    );
}

fn one(s: &Suite, path: &str, quiet: bool, counts: &Mutex<BTreeMap<String, [usize; 3]>>) {
    let Ok(text) = std::fs::read(path) else {
        return;
    };
    let text = String::from_utf8_lossy(&text).into_owned();
    let m = meta(&text);
    let short = path
        .strip_prefix(&format!("{}/test/", s.root))
        .unwrap_or(path);
    let folder: Vec<&str> = short
        .split('/')
        .take(3)
        .filter(|p| !p.ends_with(".js"))
        .collect();
    let folder = folder.join("/");
    let count = |i: usize| {
        counts
            .lock()
            .expect("a lock")
            .entry(folder.clone())
            .or_default()[i] += 1;
    };
    let out = m.features.iter().any(|f| WITHOUT.contains(&f.as_str()))
        || text.contains("$262.agent")
        || text.contains("$262.AbstractModuleSource")
        || m.includes.iter().any(|i| i == "atomicsHelper.js")
        || m.flags.iter().any(|f| f == "CanBlockIsTrue");
    if out {
        return count(2);
    }
    let has = |f: &str| m.flags.iter().any(|x| x == f);
    let modes: &[bool] = if has("onlyStrict") {
        &[true]
    } else if has("noStrict") || has("raw") || has("module") {
        &[false]
    } else {
        &[false, true]
    };
    for strict in modes {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(s, path, &text, &m, *strict)
        }));
        let r = r.unwrap_or_else(|_| Err("PANIC".into()));
        match r {
            Ok(()) => count(0),
            Err(e) => {
                count(1);
                if !quiet {
                    let mode = if *strict { " (strict)" } else { "" };
                    let e: Vec<&str> = e.lines().map(str::trim).collect();
                    let e: String = e.join(" ").chars().take(300).collect();
                    println!("WRONG {short}{mode}: {e}");
                }
            }
        }
    }
}
