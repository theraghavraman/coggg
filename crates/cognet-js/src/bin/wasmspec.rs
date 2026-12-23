//! Runs WebAssembly's official tests, once `wasm-tools json-from-wast` has
//! made files of them:
//!
//!     wasmspec FOLDER [--collect-every BYTES] [PART-OF-A-NAME…]

use cognet_js::value::{ObjId, Value};
use cognet_js::vm::{Halt, Vm};
use cognet_js::wasm::{refs, Extern, Found, HeapType, Instance, Module, Provide, Ref, Ty, WasmObj};
use cognet_js::wasm::{Store, What};
use std::collections::HashMap;
use std::rc::Rc;

/// What JSON holds, as far as it is needed here.
#[derive(Clone, Debug)]
enum Json {
    Null,
    Text(String),
    List(Vec<Json>),
    Map(HashMap<String, Json>),
}

impl Json {
    fn get(&self, k: &str) -> &Json {
        match self {
            Json::Map(m) => m.get(k).unwrap_or(&Json::Null),
            _ => &Json::Null,
        }
    }
    fn str(&self) -> &str {
        match self {
            Json::Text(s) => s,
            _ => "",
        }
    }
    fn list(&self) -> &[Json] {
        match self {
            Json::List(l) => l,
            _ => &[],
        }
    }
    fn has(&self) -> bool {
        !matches!(self, Json::Null)
    }
}

fn parse(b: &[u8], i: &mut usize) -> Json {
    let skip = |i: &mut usize| {
        while b[*i].is_ascii_whitespace() || b[*i] == b',' || b[*i] == b':' {
            *i += 1;
        }
    };
    skip(i);
    let c = b[*i];
    *i += 1;
    match c {
        b'{' => {
            let mut m = HashMap::new();
            loop {
                skip(i);
                if b[*i] == b'}' {
                    *i += 1;
                    return Json::Map(m);
                }
                let k = parse(b, i).str().to_string();
                m.insert(k, parse(b, i));
            }
        }
        b'[' => {
            let mut l = Vec::new();
            loop {
                skip(i);
                if b[*i] == b']' {
                    *i += 1;
                    return Json::List(l);
                }
                l.push(parse(b, i));
            }
        }
        b'"' => {
            let mut s: Vec<u8> = Vec::new();
            loop {
                let c = b[*i];
                *i += 1;
                match c {
                    b'"' => return Json::Text(String::from_utf8_lossy(&s).into_owned()),
                    b'\\' => {
                        let c = b[*i];
                        *i += 1;
                        match c {
                            b'n' => s.push(b'\n'),
                            b't' => s.push(b'\t'),
                            b'r' => s.push(b'\r'),
                            b'b' => s.push(8),
                            b'f' => s.push(12),
                            b'u' => {
                                let h = std::str::from_utf8(&b[*i..*i + 4]).unwrap_or("0");
                                let mut n = u32::from_str_radix(h, 16).unwrap_or(0);
                                *i += 4;
                                if (0xd800..0xdc00).contains(&n) && b[*i] == b'\\' {
                                    let h = std::str::from_utf8(&b[*i + 2..*i + 6]).unwrap_or("0");
                                    let l = u32::from_str_radix(h, 16).unwrap_or(0);
                                    n = 0x10000 + ((n - 0xd800) << 10) + (l - 0xdc00);
                                    *i += 6;
                                }
                                let c = char::from_u32(n).unwrap_or('?');
                                s.extend_from_slice(c.to_string().as_bytes());
                            }
                            c => s.push(c),
                        }
                    }
                    c => s.push(c),
                }
            }
        }
        _ => {
            let from = *i - 1;
            while *i < b.len() && !b",]} \n".contains(&b[*i]) {
                *i += 1;
            }
            let s = String::from_utf8_lossy(&b[from..*i]).into_owned();
            if s == "null" {
                Json::Null
            } else {
                Json::Text(s)
            }
        }
    }
}

/// A whole number, which may be written with a sign.
fn whole(s: &str) -> Result<u64, String> {
    match s.parse::<u64>() {
        Ok(v) => Ok(v),
        Err(_) => s
            .parse::<i64>()
            .map(|v| v as u64)
            .map_err(|e| e.to_string()),
    }
}

struct Run {
    vm: Vm,
    dir: String,
    /// Instances by their name in the test, and by the name that imports use.
    named: HashMap<String, Rc<Instance>>,
    known: HashMap<String, Rc<Instance>>,
    modules: HashMap<String, Rc<Module>>,
    last: Option<Rc<Instance>>,
    spectest: HashMap<&'static str, ObjId>,
}

type Outcome = Result<(), String>;

impl Run {
    fn new(dir: String, every: Option<usize>) -> Run {
        let mut vm = Vm::new();
        if let Some(n) = every {
            vm.heap.collect_every(n);
        }
        let mut spectest = HashMap::new();
        let nothing = vm.native(
            cognet_js::names::EMPTY,
            0,
            |_, _| Ok(Value::Undefined),
            vec![],
        );
        let mut keep = vec![nothing];
        use Ty::{F32, F64, I32, I64};
        let funcs: [(&str, &[Ty]); 7] = [
            ("print", &[]),
            ("print_i32", &[I32]),
            ("print_i64", &[I64]),
            ("print_f32", &[F32]),
            ("print_f64", &[F64]),
            ("print_i32_f32", &[I32, F32]),
            ("print_f64_f64", &[F64, F64]),
        ];
        for (name, params) in funcs {
            let sig = vm.wasm.types.func(params, &[]);
            let f = vm.func_for(sig, Value::Obj(nothing));
            spectest.insert(name, f);
        }
        for (name, ty, bits) in [
            ("global_i32", I32, 666),
            ("global_i64", I64, 666),
            ("global_f32", F32, 666.6f32.to_bits() as u64),
            ("global_f64", F64, 666.6f64.to_bits()),
        ] {
            spectest.insert(name, vm.new_global(ty, false, [bits, 0]));
        }
        let limits = |min, max, wide, shared| cognet_js::wasm::Limits {
            min,
            max: Some(max),
            wide,
            shared,
        };
        let ty = Ref {
            null: true,
            heap: HeapType::Func,
        };
        for (name, wide) in [("table", false), ("table64", true)] {
            let t = cognet_js::wasm::TableType {
                ty,
                limits: limits(10, 20, wide, false),
            };
            let t = vm.new_table(&t, refs::NULL).ok().expect("a table");
            spectest.insert(name, t);
        }
        for (name, shared) in [("memory", false), ("shared_memory", true)] {
            let m = vm.new_memory(&limits(1, 2, false, shared));
            spectest.insert(name, m.ok().expect("a memory"));
        }
        keep.extend(spectest.values().copied());
        for o in keep {
            vm.hold(Value::Obj(o));
        }
        Run {
            vm,
            dir,
            named: HashMap::new(),
            known: HashMap::new(),
            modules: HashMap::new(),
            last: None,
            spectest,
        }
    }

    fn error(&mut self, h: Halt) -> String {
        let s = cognet_js::cli::describe(&mut self.vm, &h);
        s.lines().next().unwrap_or_default().to_string()
    }

    fn read(&mut self, c: &Json) -> Result<Rc<Module>, String> {
        let file = match c.get("binary_filename").str() {
            "" => c.get("filename").str(),
            f => f,
        };
        let bytes = std::fs::read(format!("{}/{file}", self.dir)).map_err(|e| e.to_string())?;
        let r = self.vm.wasm_module(bytes.into(), &Provide::default());
        r.map_err(|h| self.error(h))
    }

    fn start(&mut self, m: &Rc<Module>) -> Result<Rc<Instance>, String> {
        let mut found = Vec::new();
        for x in &m.imports {
            let o = if x.module == "spectest" {
                self.spectest.get(x.name.as_str()).copied()
            } else {
                let from = self.known.get(&x.module).cloned();
                from.and_then(|i| self.export(&i, &x.name))
            };
            let Some(o) = o else {
                return Err(format!("unknown import {} {}", x.module, x.name));
            };
            let right = matches!(
                (&x.ty, self.vm.wasm(o)),
                (Extern::Func(_), Some(WasmObj::Func(_)))
                    | (Extern::Table(_), Some(WasmObj::Table(_)))
                    | (Extern::Memory(_), Some(WasmObj::Memory(_)))
                    | (Extern::Global(_), Some(WasmObj::Global(_)))
                    | (Extern::Tag(_), Some(WasmObj::Tag(_)))
            );
            if !right {
                return Err("incompatible import type".into());
            }
            found.push(Found::Object(o));
        }
        let i = self.vm.instantiate(m, found).map_err(|h| self.error(h))?;
        self.vm.hold(Value::Obj(i.me));
        Ok(i)
    }

    /// Functions as WebAssembly's objects, not as JavaScript's.
    fn export(&mut self, i: &Rc<Instance>, name: &str) -> Option<ObjId> {
        let e = i.module.exports.iter().find(|e| e.name == name)?;
        Some(match e.what {
            What::Func => self.vm.func_object(i, e.index),
            w => self.vm.export_of(i, w, e.index),
        })
    }

    fn instance(&self, c: &Json) -> Result<Rc<Instance>, String> {
        let i = match c.get("module").str() {
            "" => self.last.clone(),
            n => self.named.get(n).cloned(),
        };
        i.ok_or_else(|| "no such module".to_string())
    }

    fn bits(&mut self, v: &Json) -> Result<Vec<u64>, String> {
        let s = v.get("value").str();
        Ok(match v.get("type").str() {
            "i32" | "f32" => vec![whole(s)? as u32 as u64],
            "i64" | "f64" => vec![whole(s)?],
            "v128" => {
                let lanes = v.get("value").list();
                let bits = 128 / lanes.len() as u32;
                let mut all = 0u128;
                for (i, l) in lanes.iter().enumerate() {
                    let mask = if bits == 64 {
                        u64::MAX
                    } else {
                        (1 << bits) - 1
                    };
                    let l = whole(l.str())? & mask;
                    all |= (l as u128) << (i as u32 * bits);
                }
                vec![all as u64, (all >> 64) as u64]
            }
            "externref" | "anyref" if s != "null" => {
                let n: f64 = s.parse().map_err(|_| format!("not a number: {s}"))?;
                // Something that is no i31, as the tests want it.
                let o = self.vm.outside(Value::Num(n + 0.5));
                vec![refs::object(o)]
            }
            _ => vec![refs::NULL],
        })
    }

    fn act(&mut self, a: &Json) -> Result<Vec<u64>, String> {
        let i = self.instance(a)?;
        let name = a.get("field").str();
        let Some(o) = self.export(&i, name) else {
            return Err(format!("no export {name}"));
        };
        if a.get("type").str() == "get" {
            return match self.vm.wasm(o) {
                Some(WasmObj::Global(g)) => Ok(g.bits.to_vec()),
                _ => Err("not a global".into()),
            };
        }
        let mut args = Vec::new();
        for v in a.get("args").list() {
            args.extend(self.bits(v)?);
        }
        let sig = match self.vm.wasm(o) {
            Some(WasmObj::Func(f)) => f.sig,
            _ => return Err("not a function".into()),
        };
        let store: &Store = &self.vm.wasm;
        let t = store.types.as_func(sig).expect("a function type");
        let n = t.results.iter().map(|t| t.slots() as usize).sum();
        let r = self.vm.wasm_call(o, &args, n).map_err(|h| self.error(h));
        self.vm.temps.clear();
        r
    }

    /// Whether the registers from `at` on hold what is expected.
    fn is(&mut self, v: &Json, got: &[u64], at: &mut usize) -> bool {
        let float = |s: &str, bits: u64, mask: u64| -> bool {
            let wide = mask == u64::MAX;
            let (quiet, sign, all) = if wide {
                (0x7ff8 << 48, 1 << 63, bits)
            } else {
                (0x7fc0_0000, 1 << 31, bits & mask)
            };
            match s {
                "nan:canonical" => all & !sign == quiet,
                "nan:arithmetic" => all & quiet == quiet,
                s => whole(s).is_ok_and(|x| x & mask == all),
            }
        };
        let s = v.get("value").str();
        let x = got.get(*at).copied().unwrap_or(0);
        *at += 1;
        match v.get("type").str() {
            "either" => {
                let from = *at - 1;
                v.get("values").list().iter().any(|v| {
                    *at = from;
                    self.is(v, got, at)
                })
            }
            "i32" => whole(s).is_ok_and(|v| v as u32 as u64 == x),
            "i64" => whole(s).is_ok_and(|v| v == x),
            "f32" => float(s, x, 0xffff_ffff),
            "f64" => float(s, x, u64::MAX),
            "v128" => {
                *at += 1;
                let all = x as u128 | (got[*at - 1] as u128) << 64;
                let lanes = v.get("value").list();
                let bits = 128 / lanes.len() as u32;
                lanes.iter().enumerate().all(|(i, l)| {
                    let mask = if bits == 64 {
                        u64::MAX
                    } else {
                        (1 << bits) - 1
                    };
                    let lane = (all >> (i as u32 * bits)) as u64 & mask;
                    float(l.str(), lane, mask)
                })
            }
            t => {
                let heap = match t {
                    "refnull" => return x == refs::NULL,
                    "externref" if s != "null" && v.get("value").has() => {
                        let n: f64 = s.parse().unwrap_or(f64::NAN);
                        let v = self.vm.ref_to_js(x);
                        return matches!(v, Value::Num(x) if x == n + 0.5);
                    }
                    "anyref" if s != "null" && v.get("value").has() => {
                        let n: f64 = s.parse().unwrap_or(f64::NAN);
                        let v = self.vm.ref_to_js(x);
                        return matches!(v, Value::Num(x) if x == n + 0.5);
                    }
                    _ if s == "null" => return x == refs::NULL,
                    "externref" => HeapType::Extern,
                    "funcref" => HeapType::Func,
                    "anyref" => HeapType::Any,
                    "eqref" => HeapType::Eq,
                    "i31ref" => HeapType::I31,
                    "structref" => HeapType::Struct,
                    "arrayref" => HeapType::Array,
                    "exnref" => HeapType::Exn,
                    _ => return x == refs::NULL,
                };
                x != refs::NULL && self.vm.ref_is(x, heap)
            }
        }
    }

    fn command(&mut self, c: &Json) -> Outcome {
        let fails = |r: Result<(), String>, with: &str| match r {
            Ok(()) => Err(format!("should fail: {with}")),
            Err(_) => Ok(()),
        };
        let text = c.get("text").str().to_string();
        match c.get("type").str() {
            "module" => {
                let m = self.read(c)?;
                let i = self.start(&m)?;
                if c.get("name").has() {
                    let name = c.get("name").str().to_string();
                    self.named.insert(name, i.clone());
                }
                self.last = Some(i);
                Ok(())
            }
            "module_definition" => {
                let m = self.read(c)?;
                self.modules.insert(c.get("name").str().to_string(), m);
                Ok(())
            }
            "module_instance" => {
                let m = self.modules.get(c.get("module").str()).cloned();
                let i = self.start(&m.ok_or("no such module")?)?;
                let name = c.get("instance").str().to_string();
                self.named.insert(name, i.clone());
                self.last = Some(i);
                Ok(())
            }
            "register" => {
                let i = match c.get("name").str() {
                    "" => self.last.clone(),
                    n => self.named.get(n).cloned(),
                };
                let i = i.ok_or("no such module")?;
                self.known.insert(c.get("as").str().to_string(), i);
                Ok(())
            }
            "action" => self.act(c.get("action")).map(|_| ()),
            "assert_return" => {
                let got = self.act(c.get("action"))?;
                let mut at = 0;
                for v in c.get("expected").list() {
                    if !self.is(v, &got, &mut at) {
                        return Err(format!("got {got:x?}, expected {v:?}"));
                    }
                }
                Ok(())
            }
            "assert_trap" | "assert_exhaustion" | "assert_exception" => {
                let r = self.act(c.get("action")).map(|_| ());
                let r = fails(r, &text);
                self.vm.wasm.trap = None;
                r
            }
            "assert_invalid" | "assert_malformed" => {
                if c.get("module_type").str() == "text" {
                    return Ok(());
                }
                fails(self.read(c).map(|_| ()), &text)
            }
            "assert_unlinkable" | "assert_uninstantiable" => {
                let m = self.read(c)?;
                fails(self.start(&m).map(|_| ()), &text)
            }
            t => Err(format!("unknown command {t}")),
        }
    }
}

fn main() {
    let (mut root, mut only, mut every) = (None, Vec::new(), None);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--collect-every" => every = args.next().and_then(|n| n.parse().ok()),
            _ if root.is_none() => root = Some(a),
            _ => only.push(a),
        }
    }
    let Some(root) = root else {
        eprintln!("wasmspec FOLDER [--collect-every BYTES] [PART-OF-A-NAME…]");
        std::process::exit(2);
    };
    let mut names: Vec<String> = std::fs::read_dir(&root)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
        })
        .map(Iterator::collect)
        .unwrap_or_default();
    names.sort();
    let (mut right, mut wrong) = (0, 0);
    for name in names {
        if !only.is_empty() && !only.iter().any(|o| name.contains(o.as_str())) {
            continue;
        }
        let dir = format!("{root}/{name}");
        let Ok(text) = std::fs::read(format!("{dir}/t.json")) else {
            continue;
        };
        if text.is_empty() {
            continue;
        }
        // Deep recursion is among the tests.
        let run = std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(move || {
                cognet_js::stack::set_room(48 << 20);
                let json = parse(&text, &mut 0);
                let mut run = Run::new(dir, every);
                let mut counts = (0, 0);
                for c in json.get("commands").list() {
                    let line = c.get("line").str().to_string();
                    match run.command(c) {
                        Ok(()) => counts.0 += 1,
                        Err(e) => {
                            counts.1 += 1;
                            println!("WRONG {name}:{line} {}: {e}", c.get("type").str());
                        }
                    }
                }
                counts
            });
        match run.map(|t| t.join()) {
            Ok(Ok((a, b))) => {
                right += a;
                wrong += b;
            }
            _ => {
                wrong += 1;
                println!("WRONG a panic");
            }
        }
    }
    println!("{right} right, {wrong} wrong");
}
