//! What the command line programs share: modules from files, timers, and a
//! few things programs expect outside a browser.

use crate::heap::*;
use crate::string::QuickMap;
use crate::value::*;
use crate::vm::*;
use std::path::{Path, PathBuf};

/// Modules come from files.
#[derive(Default)]
pub struct Files {
    loaded: QuickMap<(String, String), u32>,
}

impl Files {
    /// The file a specifier means, also in `node_modules`.
    fn find(from: &str, what: &str) -> Option<PathBuf> {
        let near = Path::new(from).parent().unwrap_or(Path::new("."));
        if what.starts_with("./") || what.starts_with("../") || what.starts_with('/') {
            let p = near.join(what);
            let tries = ["", ".js", ".mjs", ".ts", ".mts", "/index.js", "/index.ts"];
            let name = p.to_string_lossy().into_owned();
            let mut all = tries.iter().map(|t| PathBuf::from(format!("{name}{t}")));
            return all.find(|p| p.is_file());
        }
        let near = near.canonicalize().ok()?;
        near.ancestors().find_map(|d| {
            let p = d.join("node_modules").join(what);
            p.is_file().then_some(p)
        })
    }
}

impl Host for Files {
    fn module_known(&mut self, url: &str, id: u32) {
        self.loaded
            .insert((clean(Path::new(url)), String::new()), id);
    }
    fn load_module(&mut self, vm: &mut Vm, from: &str, what: &str, kind: &str) -> ModuleAnswer {
        let Some(path) = Self::find(from, what) else {
            return ModuleAnswer::Failed(format!("Cannot find module '{what}' from '{from}'"));
        };
        let url = clean(&path);
        let key = (url.clone(), kind.to_string());
        if let Some(m) = self.loaded.get(&key) {
            return ModuleAnswer::Ready(*m);
        }
        let r = load(vm, &path, &url, kind);
        match r {
            Ok(m) => {
                self.loaded.insert(key, m);
                ModuleAnswer::Ready(m)
            }
            Err(Halt::Throw(v)) => ModuleAnswer::Threw(v),
            Err(Halt::Stop) => ModuleAnswer::Failed("stopped".into()),
        }
    }
}

/// A path without `.` and `..` in it.
fn clean(p: &Path) -> String {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir if out.file_name().is_some() => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out.to_string_lossy().into_owned()
}

fn load(vm: &mut Vm, path: &Path, url: &str, kind: &str) -> Res<u32> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => return vm.type_error(&format!("Cannot read '{url}': {e}")),
    };
    match kind {
        "bytes" => {
            let v = vm.bytes_value(&bytes)?;
            return Ok(vm.value_module(v, url));
        }
        "text" => {
            let v = Value::from(String::from_utf8_lossy(&bytes).into_owned());
            return Ok(vm.value_module(v, url));
        }
        "json" => {
            let v = vm.parse_json(&String::from_utf8_lossy(&bytes).into_owned().into())?;
            return Ok(vm.value_module(v, url));
        }
        _ => {}
    }
    vm.parse_module(&String::from_utf8_lossy(&bytes), url)
}

/// An error as the terminal shows it.
pub fn describe(vm: &mut Vm, h: &Halt) -> String {
    match h {
        Halt::Stop => format!("Stopped: {}", vm.stopped.unwrap_or("the host asked for it")),
        Halt::Throw(v) => format!("Uncaught {}", vm.inspect(v)),
    }
}

impl Vm {
    /// `scriptArgs`, and `setTimeout` and its like.
    pub fn set_arguments(&mut self, args: &[String]) {
        let all = args.iter().map(|a| Value::from(a.as_str())).collect();
        let all = self.new_array(all);
        let g = self.global;
        let k = self.atom("scriptArgs");
        self.def(g, k, all, WC);
        self.temps.clear();
    }

    /// Run a script or module from a file.
    pub fn run_file(&mut self, path: &str, module: bool) -> Res<()> {
        self.add_timers();
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => return self.type_error(&format!("Cannot read '{path}': {e}")),
        };
        let ends = |s: &str| path.ends_with(s);
        if ends(".wasm") || bytes.starts_with(b"\0asm") {
            return self.run_wasm(path, &bytes);
        }
        let text = String::from_utf8_lossy(&bytes);
        if !(module || ends(".mjs") || ends(".mts") || ends(".ts")) {
            return self.run_script(&text, path).map(|_| ());
        }
        let m = self.parse_module(&text, path)?;
        self.with_host(|h, _| h.module_known(path, m));
        self.run_module(m).map(|_| ())
    }

    /// Link and run a module whose files are all there.
    pub fn run_module(&mut self, m: u32) -> Res<ObjId> {
        match self.load_requests(m) {
            ModuleAnswer::Ready(_) => {}
            ModuleAnswer::Failed(e) => return self.type_error(&e),
            ModuleAnswer::Threw(v) => return Err(Halt::Throw(v)),
            ModuleAnswer::Later => return self.type_error("A module is not there yet"),
        }
        self.link_module(m)?;
        self.evaluate_module(m)
    }

    /// Run a WebAssembly program. Its arguments are in `scriptArgs`.
    fn run_wasm(&mut self, path: &str, bytes: &[u8]) -> Res<()> {
        let f = self.run_script(include_str!("wasi.js"), "wasi.js")?;
        self.keep(&f);
        let bytes = self.bytes_value(bytes)?;
        self.keep(&bytes);
        let (g, k) = (self.global, self.atom("scriptArgs"));
        let mut args = vec![Value::from(path)];
        if let Value::Obj(given) = self.get(g, k)? {
            args.extend(self.list_from_like(&Value::Obj(given))?);
        }
        let args = self.new_array(args);
        let env = std::env::vars().map(|(k, v)| Value::from(format!("{k}={v}")));
        let env = self.new_array(env.collect());
        let sys = self.new_object();
        for (name, f) in [
            ("write", sys_write as NativeFn),
            ("read", sys_read),
            ("exit", sys_exit),
            ("sleep", sys_sleep),
            ("random", sys_random),
        ] {
            self.add_fn(sys, name, 1, f);
        }
        let all = [bytes, args.into(), env.into(), sys.into()];
        self.call(&f, &Value::Undefined, &all)?;
        self.temps.clear();
        Ok(())
    }

    fn add_timers(&mut self) {
        let g = self.global;
        if self
            .heap
            .find(g, Key::Str(crate::names::C_PROMISE))
            .is_none()
        {
            return;
        }
        for (name, f) in [
            ("setTimeout", set_timer as NativeFn),
            ("setInterval", set_interval),
            ("clearTimeout", clear_timer),
            ("clearInterval", clear_timer),
            ("queueMicrotask", queue),
        ] {
            self.add_fn(g, name, 1, f);
        }
        let now = self.new_object();
        self.add_fn(now, "now", 0, |vm, _| {
            Ok(Value::Num(vm.timers.start.elapsed().as_secs_f64() * 1000.0))
        });
        let k = self.atom("performance");
        self.def(g, k, now, WC);
        self.temps.clear();
    }

    /// Run promises' jobs and timers until nothing is left.
    pub fn run_until_idle(&mut self) -> Res<()> {
        loop {
            self.run_jobs()?;
            let Some(i) = self.timers.next() else {
                return Ok(());
            };
            let wait = self.timers.all[i].at - self.timers.now();
            if wait > 0.0 {
                std::thread::sleep(std::time::Duration::from_secs_f64(wait / 1000.0));
            }
            let t = self.timers.all.remove(i);
            let (f, args) = (self.held(t.f), self.held(t.args));
            if let Some(every) = t.every {
                let at = self.timers.now() + every.max(1.0);
                self.timers.all.push(Timer { at, ..t });
            } else {
                self.release(t.f);
                self.release(t.args);
            }
            let mark = self.temps.len();
            self.keep(&f);
            self.keep(&args);
            let args = self.list_from_like(&args)?;
            let r = self.call(&f, &Value::Undefined, &args);
            self.temps.truncate(mark);
            r?;
        }
    }
}

pub struct Timer {
    id: u32,
    at: f64,
    every: Option<f64>,
    f: Handle,
    args: Handle,
}

/// What `setTimeout` has been asked for.
pub struct Timers {
    all: Vec<Timer>,
    last: u32,
    start: std::time::Instant,
}

impl Default for Timers {
    fn default() -> Self {
        Timers {
            all: Vec::new(),
            last: 0,
            start: std::time::Instant::now(),
        }
    }
}

impl Timers {
    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64() * 1000.0
    }
    fn next(&self) -> Option<usize> {
        let all = self.all.iter().enumerate();
        all.min_by(|a, b| a.1.at.total_cmp(&b.1.at).then(a.1.id.cmp(&b.1.id)))
            .map(|t| t.0)
    }
}

fn timer(vm: &mut Vm, a: Args, repeat: bool) -> Res<Value> {
    let (f, ms) = (vm.arg(a, 0), vm.arg(a, 1));
    vm.need_fn(&f)?;
    let ms = vm.to_number(&ms)?.max(0.0);
    let ms = if ms.is_nan() { 0.0 } else { ms };
    let args = vm.args_from(a, 2);
    let args = vm.new_array(args);
    let (f, args) = (vm.hold(f), vm.hold(Value::Obj(args)));
    vm.timers.last += 1;
    let id = vm.timers.last;
    let at = vm.timers.now() + ms;
    vm.timers.all.push(Timer {
        id,
        at,
        every: repeat.then_some(ms),
        f,
        args,
    });
    Ok(id.into())
}
fn set_timer(vm: &mut Vm, a: Args) -> Res<Value> {
    timer(vm, a, false)
}
fn set_interval(vm: &mut Vm, a: Args) -> Res<Value> {
    timer(vm, a, true)
}

fn clear_timer(vm: &mut Vm, a: Args) -> Res<Value> {
    let id = vm.arg(a, 0).num().unwrap_or(0.0);
    let gone = vm.timers.all.iter().position(|t| t.id as f64 == id);
    if let Some(i) = gone {
        let t = vm.timers.all.remove(i);
        vm.release(t.f);
        vm.release(t.args);
    }
    Ok(Value::Undefined)
}

fn queue(vm: &mut Vm, a: Args) -> Res<Value> {
    let f = vm.arg(a, 0);
    vm.need_fn(&f)?;
    vm.jobs.push_back(Job::Call(f, Vec::new()));
    Ok(Value::Undefined)
}

// ---- what WebAssembly programs ask the system for ----

fn sys_write(vm: &mut Vm, a: Args) -> Res<Value> {
    use std::io::Write;
    let bytes = vm.arg(a, 1);
    let bytes = vm.source_bytes(&bytes).unwrap_or_default();
    let _ = if vm.arg(a, 0).num() == Some(2.0) {
        std::io::stderr().write_all(&bytes)
    } else {
        std::io::stdout().write_all(&bytes)
    };
    Ok(Value::Undefined)
}

fn sys_read(vm: &mut Vm, a: Args) -> Res<Value> {
    use std::io::Read;
    let n = vm.arg(a, 0).num().unwrap_or(0.0).clamp(0.0, 1e6) as usize;
    let mut b = vec![0; n];
    let got = std::io::stdin().read(&mut b).unwrap_or(0);
    vm.bytes_value(&b[..got])
}

fn sys_exit(vm: &mut Vm, a: Args) -> Res<Value> {
    use std::io::Write;
    let _ = std::io::stdout().flush();
    std::process::exit(vm.arg(a, 0).num().unwrap_or(0.0) as i32)
}

fn sys_sleep(vm: &mut Vm, a: Args) -> Res<Value> {
    let ms = vm.arg(a, 0).num().unwrap_or(0.0).clamp(0.0, 1e9);
    std::thread::sleep(std::time::Duration::from_secs_f64(ms / 1000.0));
    Ok(Value::Undefined)
}

/// Fill a `Uint8Array` with random numbers.
fn sys_random(vm: &mut Vm, a: Args) -> Res<Value> {
    use std::hash::{BuildHasher, Hasher};
    let Value::Obj(o) = vm.arg(a, 0) else {
        return Ok(Value::Undefined);
    };
    let len = vm.length_of(o)?;
    let mut part = [0; 8];
    for i in 0..len {
        if i % 8 == 0 {
            let r = std::collections::hash_map::RandomState::new();
            part = r.build_hasher().finish().to_le_bytes();
        }
        vm.put(o, i as u32, Value::Num(part[i % 8] as f64))?;
    }
    Ok(Value::Undefined)
}
