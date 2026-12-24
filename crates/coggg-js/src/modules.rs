//! Modules: finding one another, sharing variables, and running in order,
//! also when some of them wait at their top (`await`).

use crate::ast::{Export, Request};
use crate::code::*;
use crate::compiler::{self, Unit};
use crate::heap::*;
use crate::names as n;
use crate::object::{Desc, Prop};
use crate::parser::{self, Options};
use crate::resolve::{self, Mode};
use crate::string::{Atom, JsStr, QuickMap};
use crate::value::*;
use crate::vm::*;
use std::rc::Rc;

/// The number of a module.
pub type ModId = u32;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage {
    /// Read, but what it imports isn't known yet.
    Parsed,
    Linking,
    Linked,
    Evaluating,
    /// Waits for others, or for itself.
    Waiting,
    Done,
}

/// Where an imported name's value is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Binding {
    Slot(EnvId, u32),
    Namespace(ModId),
}

pub struct Module {
    pub url: JsStr,
    pub requests: Vec<Request>,
    /// What each request was found to be.
    pub loaded: Vec<Option<ModId>>,
    imports: Vec<crate::ast::Import>,
    exports: Vec<Export>,
    bindings: Vec<Option<Binding>>,
    pub env: EnvId,
    /// Names of its variables and their slots.
    slots: QuickMap<Atom, u32>,
    code: Option<Rc<Code>>,
    body: Option<ObjId>,
    pub stage: Stage,
    index: u32,
    low: u32,
    has_await: bool,
    /// Modules it waits for, and those that wait for it.
    pending: u32,
    parents: Vec<ModId>,
    /// The first module of a circle.
    root: ModId,
    order: u64,
    pub error: Option<Value>,
    /// Settled when it has run.
    promise: Option<ObjId>,
    namespace: Option<ObjId>,
    names: Vec<Atom>,
    meta: Option<ObjId>,
}

impl Module {
    pub fn trace(&self, m: &mut Marker) {
        m.envs.push(self.env);
        m.objs.extend(self.body);
        m.objs.extend(self.promise);
        m.objs.extend(self.namespace);
        m.objs.extend(self.meta);
        if let Some(e) = &self.error {
            m.value(e);
        }
    }
}

/// An `import()` whose file isn't here yet.
pub struct Waiting {
    pub promise: ObjId,
    pub referrer: String,
    pub specifier: String,
    pub kind: String,
}

impl Waiting {
    pub fn trace(&self, m: &mut Marker) {
        m.objs.push(self.promise);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Found {
    Yes(Binding),
    No,
    Twice,
}

fn kind_of(r: &Request) -> String {
    let t = r.attributes.iter().find(|a| a.0.eq_str("type"));
    t.map(|a| a.1.to_rust()).unwrap_or_default()
}

/// The request of an import that is only used as a type.
const NO_REQUEST: usize = usize::MAX;

/// TypeScript's names of types can be imported like others. Leave out those
/// that no code uses, and files that only gave such names.
fn drop_types(m: &mut crate::ast::ModuleInfo, vars: &[resolve::Var]) {
    let used = |a: Atom| vars.iter().any(|v| v.name == a && v.used);
    let mut wanted: Vec<bool> = m.requests.iter().map(|r| r.bare).collect();
    for i in &mut m.imports {
        if used(i.local) {
            wanted[i.request] = true;
        } else {
            i.request = NO_REQUEST;
        }
    }
    for e in &m.exports {
        if let Export::From { request, .. } | Export::Star { request } = e {
            let r: &usize = request;
            wanted[*r] = true;
        }
    }
    let mut places = Vec::new();
    let mut n = 0;
    for w in &wanted {
        places.push(n);
        n += *w as usize;
    }
    let mut w = wanted.iter();
    m.requests.retain(|_| *w.next().expect("as many"));
    let imports = m.imports.iter_mut().map(|i| &mut i.request);
    let exports = m.exports.iter_mut().filter_map(|e| match e {
        Export::From { request, .. } | Export::Star { request } => Some(request),
        Export::Local { .. } => None,
    });
    for r in imports.chain(exports).filter(|r| **r != NO_REQUEST) {
        *r = places[*r];
    }
}

impl Vm {
    /// Read a module. What it imports is in [`Vm::module_requests`].
    pub fn parse_module(&mut self, text: &str, url: &str) -> Res<ModId> {
        let source = Source::new(text.into(), url.into());
        let units = source.text.units();
        let options = Options {
            module: true,
            ts: is_typescript(url),
            ..Default::default()
        };
        let id = self.modules.len() as ModId;
        source.module.set(Some(id));
        let atoms = &mut self.heap.atoms;
        let made = parser::parse_program(&units, atoms, &options).and_then(|(p, hoisted)| {
            let info = resolve::resolve(&p, &hoisted, Mode::Module)?;
            let vars = info.scopes[p.func.scope as usize].vars.clone();
            let unit = Rc::new(Unit {
                info,
                hoisted,
                source: source.clone(),
                mode: Mode::Module,
            });
            let code = compiler::compile_program(&p, unit, None, atoms)?;
            Ok((p, vars, code))
        });
        let (mut p, vars, mut code) = match made {
            Ok(x) => x,
            Err(e) => return self.throw_syntax(&e, &source),
        };
        code.source = Some(source);
        code.settle(self.realm);
        let mut m = p.module.take().expect("a module");
        if options.ts {
            drop_types(&mut m, &vars);
        }
        // The same order the compiler gives them.
        let mut slots: QuickMap<Atom, u32> = Default::default();
        let mut vals = Vec::new();
        for unset in [false, true] {
            for v in vars.iter().filter(|v| v.kind.unset_first() == unset) {
                if v.kind != resolve::VarKind::Import {
                    slots.insert(v.name, vals.len() as u32);
                    vals.push(if unset {
                        Value::Empty
                    } else {
                        Value::Undefined
                    });
                }
            }
        }
        let env = self.heap.alloc_env(NO_ENV, vals);
        let count = m.requests.len();
        self.modules.push(Module {
            url: url.into(),
            loaded: vec![None; count],
            requests: m.requests,
            bindings: vec![None; m.imports.len()],
            imports: m.imports,
            exports: m.exports,
            env,
            slots,
            code: Some(Rc::new(code)),
            body: None,
            stage: Stage::Parsed,
            index: 0,
            low: 0,
            has_await: m.has_await,
            pending: 0,
            parents: Vec::new(),
            root: id,
            order: 0,
            error: None,
            promise: None,
            namespace: None,
            names: Vec::new(),
            meta: None,
        });
        Ok(id)
    }

    /// A module with a single value, such as a JSON file.
    pub fn value_module(&mut self, v: Value, url: &str) -> ModId {
        let env = self.heap.alloc_env(NO_ENV, vec![v]);
        let id = self.modules.len() as ModId;
        let mut slots: QuickMap<Atom, u32> = Default::default();
        slots.insert(n::STAR_DEFAULT, 0);
        self.modules.push(Module {
            url: url.into(),
            requests: Vec::new(),
            loaded: Vec::new(),
            imports: Vec::new(),
            exports: vec![Export::Local {
                local: n::STAR_DEFAULT,
                name: n::DEFAULT,
            }],
            bindings: Vec::new(),
            env,
            slots,
            code: None,
            body: None,
            stage: Stage::Parsed,
            index: 0,
            low: 0,
            has_await: false,
            pending: 0,
            parents: Vec::new(),
            root: id,
            order: 0,
            error: None,
            promise: None,
            namespace: None,
            names: Vec::new(),
            meta: None,
        });
        id
    }

    /// The names a module imports from, and their kinds (`"json"` or empty).
    pub fn module_requests(&self, id: ModId) -> Vec<(String, String)> {
        let m = &self.modules[id as usize];
        let all = m.requests.iter();
        all.map(|r| (r.specifier.to_rust(), kind_of(r))).collect()
    }

    pub fn module_url(&self, id: ModId) -> String {
        self.modules[id as usize].url.to_rust()
    }

    /// Find all modules it needs, directly or not. `Later` if some are on
    /// their way.
    pub fn load_requests(&mut self, id: ModId) -> ModuleAnswer {
        let mut seen = vec![id];
        let mut i = 0;
        let mut later = false;
        while i < seen.len() {
            let m = seen[i];
            i += 1;
            for r in 0..self.modules[m as usize].requests.len() {
                let x = &self.modules[m as usize];
                let next = match x.loaded[r] {
                    Some(t) => t,
                    None => {
                        let (from, what) = (x.url.to_rust(), x.requests[r].specifier.to_rust());
                        let kind = kind_of(&x.requests[r]);
                        match self.with_host(|h, vm| h.load_module(vm, &from, &what, &kind)) {
                            ModuleAnswer::Ready(t) => {
                                self.modules[m as usize].loaded[r] = Some(t);
                                t
                            }
                            ModuleAnswer::Later => {
                                later = true;
                                continue;
                            }
                            f => return f,
                        }
                    }
                };
                if !seen.contains(&next) {
                    seen.push(next);
                }
            }
        }
        if later {
            ModuleAnswer::Later
        } else {
            ModuleAnswer::Ready(id)
        }
    }

    // ---- linking ----

    pub fn link_module(&mut self, id: ModId) -> Res<()> {
        let mut stack = Vec::new();
        let r = self.link(id, &mut stack);
        if r.is_err() {
            for m in stack {
                self.modules[m as usize].stage = Stage::Parsed;
            }
        }
        r
    }

    fn link(&mut self, id: ModId, stack: &mut Vec<ModId>) -> Res<()> {
        if self.modules[id as usize].stage != Stage::Parsed {
            return Ok(());
        }
        if crate::stack::low() {
            return self.range_error("Maximum call stack size exceeded");
        }
        self.modules[id as usize].stage = Stage::Linking;
        stack.push(id);
        for r in 0..self.modules[id as usize].loaded.len() {
            match self.modules[id as usize].loaded[r] {
                Some(t) => self.link(t, stack)?,
                None => return self.type_error("A module it needs is not loaded"),
            }
        }
        self.connect(id)?;
        // A circle is done when all of it is; there is no harm in being
        // early, as nothing runs before everything is linked.
        self.modules[id as usize].stage = Stage::Linked;
        Ok(())
    }

    fn connect(&mut self, id: ModId) -> Res<()> {
        let m = &self.modules[id as usize];
        for e in m.exports.clone() {
            if let Export::From {
                name: Some(name),
                exported,
                request,
            } = e
            {
                if !matches!(
                    self.find_export(id, exported, &mut Vec::new()),
                    Found::Yes(_)
                ) {
                    return self.no_export(id, request, name);
                }
            }
        }
        for i in 0..self.modules[id as usize].imports.len() {
            let m = &self.modules[id as usize];
            if m.imports[i].request == NO_REQUEST {
                continue;
            }
            let (request, name) = (m.imports[i].request, m.imports[i].name);
            let from = m.loaded[request].expect("loaded");
            let b = match name {
                None => Binding::Namespace(from),
                Some(a) => match self.find_export(from, a, &mut Vec::new()) {
                    Found::Yes(b) => b,
                    _ => return self.no_export(id, request, a),
                },
            };
            self.modules[id as usize].bindings[i] = Some(b);
        }
        // Functions exist before anything runs.
        let Some(code) = self.modules[id as usize].code.clone() else {
            return Ok(());
        };
        let env = self.modules[id as usize].env;
        let body = self.run_code(code, u32::MAX, env, &Value::Undefined, None)?;
        self.modules[id as usize].body = body.obj();
        Ok(())
    }

    fn no_export<T>(&mut self, id: ModId, request: usize, a: Atom) -> Res<T> {
        let what = self.modules[id as usize].requests[request]
            .specifier
            .to_rust();
        let name = self.heap.atoms.str(a).to_rust();
        self.syntax_error(&format!(
            "The requested module '{what}' does not provide an export named '{name}'"
        ))
    }

    fn find_export(&self, id: ModId, a: Atom, seen: &mut Vec<(ModId, Atom)>) -> Found {
        if seen.contains(&(id, a)) || crate::stack::low() {
            return Found::No;
        }
        seen.push((id, a));
        let m = &self.modules[id as usize];
        for e in &m.exports {
            match e {
                Export::Local { local, name } if *name == a => {
                    if let Some(i) = m.imports.iter().find(|i| i.local == *local) {
                        // Passing on what it imported itself.
                        let Some(from) = m.loaded[i.request] else {
                            return Found::No;
                        };
                        return match i.name {
                            None => Found::Yes(Binding::Namespace(from)),
                            Some(x) => self.find_export(from, x, seen),
                        };
                    }
                    let slot = m.slots.get(local).copied().unwrap_or(0);
                    return Found::Yes(Binding::Slot(m.env, slot));
                }
                Export::From {
                    request,
                    name,
                    exported,
                } if *exported == a => {
                    let Some(from) = m.loaded[*request] else {
                        return Found::No;
                    };
                    return match name {
                        None => Found::Yes(Binding::Namespace(from)),
                        Some(x) => self.find_export(from, *x, seen),
                    };
                }
                _ => {}
            }
        }
        if a == n::DEFAULT {
            return Found::No;
        }
        let mut found = Found::No;
        for e in &m.exports {
            let Export::Star { request } = e else {
                continue;
            };
            let Some(from) = m.loaded[*request] else {
                continue;
            };
            match self.find_export(from, a, seen) {
                Found::Yes(b) => match found {
                    Found::Yes(old) if old != b => return Found::Twice,
                    _ => found = Found::Yes(b),
                },
                Found::Twice => return Found::Twice,
                Found::No => {}
            }
        }
        found
    }

    fn export_names(&self, id: ModId, seen: &mut Vec<ModId>) -> Vec<Atom> {
        if seen.contains(&id) {
            return Vec::new();
        }
        seen.push(id);
        let m = &self.modules[id as usize];
        let mut out: Vec<Atom> = Vec::new();
        for e in &m.exports {
            match e {
                Export::Local { name, .. } => out.push(*name),
                Export::From { exported, .. } => out.push(*exported),
                Export::Star { request } => {
                    if let Some(from) = m.loaded[*request] {
                        for a in self.export_names(from, seen) {
                            if a != n::DEFAULT && !out.contains(&a) {
                                out.push(a);
                            }
                        }
                    }
                }
            }
        }
        out
    }

    // ---- reading what was imported ----

    fn read_binding(&mut self, b: Binding, a: Atom) -> Res<Value> {
        match b {
            Binding::Namespace(m) => Ok(Value::Obj(self.namespace_of(m))),
            Binding::Slot(env, slot) => {
                let v = self.heap.envs[env.0 as usize].vals[slot as usize].clone();
                if v.is_empty() {
                    let s = self.heap.atoms.str(a).to_rust();
                    let m = format!("Cannot access '{s}' before initialization");
                    return self.throw(P::ReferenceError, &m);
                }
                Ok(v)
            }
        }
    }

    pub fn get_import(&mut self, code: &Code, i: u32) -> Res<Value> {
        let m = code.module.unwrap_or(0) as usize;
        let Some(b) = self.modules[m].bindings.get(i as usize).copied().flatten() else {
            return Ok(Value::Undefined);
        };
        let a = self.modules[m].imports[i as usize].local;
        self.read_binding(b, a)
    }

    /// The object `import * as x` gives.
    pub fn namespace_of(&mut self, id: ModId) -> ObjId {
        if let Some(o) = self.modules[id as usize].namespace {
            return o;
        }
        let mut names = self.export_names(id, &mut Vec::new());
        names.retain(|a| matches!(self.find_export(id, *a, &mut Vec::new()), Found::Yes(_)));
        names.sort_by(|a, b| self.heap.atoms.str(*a).cmp(self.heap.atoms.str(*b)));
        let o = self.alloc(None, Kind::Namespace(id));
        self.def(o, sym::TO_STRING_TAG, "Module", 0);
        self.heap.obj_mut(o).flags |= flag::EXOTIC | flag::FIXED;
        let m = &mut self.modules[id as usize];
        m.names = names;
        m.namespace = Some(o);
        o
    }

    pub fn namespace_get_own(&mut self, m: u32, o: ObjId, k: Key) -> Res<Option<Prop>> {
        let a = match k {
            Key::Str(a) => a,
            Key::Idx(i) => self.atom(&i.to_string()),
            Key::Sym(_) => {
                return Ok(self.heap.find(o, k).map(|(slot, attrs)| Prop {
                    value: self.heap.obj(o).slots[slot as usize].clone(),
                    attrs,
                }))
            }
        };
        if !self.modules[m as usize].names.contains(&a) {
            return Ok(None);
        }
        let Found::Yes(b) = self.find_export(m, a, &mut Vec::new()) else {
            return Ok(None);
        };
        let value = self.read_binding(b, a)?;
        Ok(Some(Prop {
            value,
            attrs: W | E,
        }))
    }

    /// Whether a module gives out this name; its value isn't looked at.
    pub fn namespace_has(&mut self, m: u32, k: Key) -> bool {
        let a = match k {
            Key::Str(a) => a,
            Key::Idx(i) => self.atom(&i.to_string()),
            Key::Sym(_) => return false,
        };
        self.modules[m as usize].names.contains(&a)
    }

    pub fn namespace_keys(&mut self, m: u32, o: ObjId) -> Res<Vec<Key>> {
        let names = self.modules[m as usize].names.clone();
        let mut out: Vec<Key> = Vec::new();
        for a in names {
            let s = self.heap.atoms.str(a).clone();
            out.push(self.key_of(&s));
        }
        out.extend(self.heap.names(o).iter().map(|k| k.0));
        Ok(out)
    }

    // ---- running ----

    /// Run a module and all it needs. The promise is settled when they are
    /// done.
    pub fn evaluate_module(&mut self, id: ModId) -> Res<ObjId> {
        let mut id = id;
        if matches!(
            self.modules[id as usize].stage,
            Stage::Waiting | Stage::Done
        ) {
            id = self.modules[id as usize].root;
        }
        if let Some(p) = self.modules[id as usize].promise {
            return Ok(p);
        }
        let p = self.new_promise();
        self.modules[id as usize].promise = Some(p);
        let mut stack = Vec::new();
        let mut index = 0;
        match self.evaluate(id, &mut stack, &mut index) {
            Ok(()) => {
                let m = &self.modules[id as usize];
                if m.stage == Stage::Done && m.error.is_none() {
                    self.resolve_promise(p, Value::Undefined);
                }
            }
            Err(Halt::Throw(e)) => {
                for m in stack {
                    let m = &mut self.modules[m as usize];
                    m.stage = Stage::Done;
                    m.error = Some(e.clone());
                }
                self.reject_promise(p, e);
            }
            Err(h) => return Err(h),
        }
        Ok(p)
    }

    fn evaluate(&mut self, id: ModId, stack: &mut Vec<ModId>, index: &mut u32) -> Res<()> {
        let m = &self.modules[id as usize];
        match m.stage {
            Stage::Waiting | Stage::Done => {
                return match &m.error {
                    Some(e) => Err(Halt::Throw(e.clone())),
                    None => Ok(()),
                }
            }
            Stage::Evaluating => return Ok(()),
            _ => {}
        }
        if crate::stack::low() {
            return self.range_error("Maximum call stack size exceeded");
        }
        let m = &mut self.modules[id as usize];
        m.stage = Stage::Evaluating;
        (m.index, m.low, m.pending) = (*index, *index, 0);
        *index += 1;
        stack.push(id);
        for r in 0..self.modules[id as usize].loaded.len() {
            let mut t = self.modules[id as usize].loaded[r].expect("loaded");
            self.evaluate(t, stack, index)?;
            if self.modules[t as usize].stage == Stage::Evaluating {
                let low = self.modules[t as usize].low;
                let m = &mut self.modules[id as usize];
                m.low = m.low.min(low);
            } else {
                t = self.modules[t as usize].root;
                if let Some(e) = &self.modules[t as usize].error {
                    return Err(Halt::Throw(e.clone()));
                }
            }
            if self.modules[t as usize].order > 0
                && self.modules[t as usize].stage != Stage::Done
                && t != id
            {
                self.modules[id as usize].pending += 1;
                self.modules[t as usize].parents.push(id);
            }
        }
        let m = &self.modules[id as usize];
        if m.pending > 0 || m.has_await {
            let order = self.modules.iter().map(|m| m.order).max().unwrap_or(0) + 1;
            self.modules[id as usize].order = order;
            if self.modules[id as usize].pending == 0 {
                self.run_async_module(id)?;
            }
        } else {
            self.run_body(id)?;
        }
        let m = &self.modules[id as usize];
        if m.low == m.index {
            while let Some(x) = stack.pop() {
                let m = &mut self.modules[x as usize];
                m.stage = if m.order > 0 {
                    Stage::Waiting
                } else {
                    Stage::Done
                };
                m.root = id;
                if x == id {
                    break;
                }
            }
        }
        Ok(())
    }

    fn run_body(&mut self, id: ModId) -> Res<()> {
        if let Some(b) = self.modules[id as usize].body.take() {
            self.resume(b, 0, Value::Undefined)?;
        }
        Ok(())
    }

    fn run_async_module(&mut self, id: ModId) -> Res<()> {
        let p = self.new_promise();
        let ok = self.native(n::EMPTY, 0, module_done, vec![id.into(), true.into()]);
        let err = self.native(n::EMPTY, 1, module_done, vec![id.into(), false.into()]);
        self.on_settled(
            p,
            Reaction::Then {
                ok: Value::Obj(ok),
                err: Value::Obj(err),
                next: None,
            },
        );
        let Some(b) = self.modules[id as usize].body.take() else {
            return Ok(());
        };
        if let Some(f) = self.coroutine(b).and_then(|c| c.frame.as_mut()) {
            f.flags |= ASYNC | WAITED;
            f.more().promise = Some(p);
        }
        self.resume(b, 0, Value::Undefined)?;
        Ok(())
    }

    fn async_module_done(&mut self, id: ModId, r: Result<(), Value>) -> Res<()> {
        let m = &mut self.modules[id as usize];
        if m.stage == Stage::Done {
            return Ok(());
        }
        m.stage = Stage::Done;
        let promise = m.promise;
        let parents = std::mem::take(&mut m.parents);
        if let Err(e) = r {
            m.error = Some(e.clone());
            if let Some(p) = promise {
                self.reject_promise(p, e.clone());
            }
            for p in parents {
                self.async_module_done(p, Err(e.clone()))?;
            }
            return Ok(());
        }
        if let Some(p) = promise {
            self.resolve_promise(p, Value::Undefined);
        }
        // Everything that now has all it waited for, in order.
        let mut ready = Vec::new();
        let mut open = parents;
        while let Some(p) = open.pop() {
            let root = self.modules[p as usize].root;
            if ready.contains(&p) || self.modules[root as usize].error.is_some() {
                continue;
            }
            let m = &mut self.modules[p as usize];
            m.pending -= 1;
            if m.pending == 0 {
                ready.push(p);
                if !m.has_await {
                    open.extend(m.parents.iter().copied());
                }
            }
        }
        ready.sort_by_key(|m| self.modules[*m as usize].order);
        for m in ready {
            if self.modules[m as usize].stage == Stage::Done {
                continue;
            }
            if self.modules[m as usize].has_await {
                self.run_async_module(m)?;
                continue;
            }
            match self.run_body(m) {
                Ok(()) => {
                    self.modules[m as usize].stage = Stage::Done;
                    if let Some(p) = self.modules[m as usize].promise {
                        self.resolve_promise(p, Value::Undefined);
                    }
                }
                Err(Halt::Throw(e)) => self.async_module_done(m, Err(e))?,
                Err(h) => return Err(h),
            }
        }
        Ok(())
    }

    // ---- import() and import.meta ----

    pub fn import_call(&mut self, what: &Value, options: &Value, code: &Rc<Code>) -> Res<Value> {
        let p = self.new_promise();
        let was = std::mem::replace(&mut self.in_native, true);
        let mark = self.temps.len();
        self.temps.push(Value::Obj(p));
        let r = self.import_parts(what, options);
        let r = r.and_then(|(specifier, kind)| {
            let referrer = match (code.module, &code.source) {
                (Some(m), _) => self.modules[m as usize].url.to_rust(),
                (None, Some(s)) => s.from.get().unwrap_or(&s.url).to_rust(),
                _ => String::new(),
            };
            self.import_into(p, referrer, specifier, kind)
        });
        self.temps.truncate(mark);
        self.in_native = was;
        match r {
            Ok(()) => {}
            Err(Halt::Throw(e)) => self.reject_promise(p, e),
            Err(h) => return Err(h),
        }
        Ok(Value::Obj(p))
    }

    fn import_parts(&mut self, what: &Value, options: &Value) -> Res<(String, String)> {
        let s = self.to_text(what)?;
        let mut kind = String::new();
        if !options.is_undefined() {
            let Value::Obj(o) = options else {
                return self.type_error("The second argument of import() must be an object");
            };
            let with = self.get(*o, n::WITH)?;
            if !with.is_undefined() {
                let Value::Obj(w) = with else {
                    return self.type_error("The 'with' option of import() must be an object");
                };
                for e in self.listed(w, Each::Entries)? {
                    let Value::Obj(e) = e else { continue };
                    let (k, v) = (self.get(e, 0u32)?, self.get(e, 1u32)?);
                    let Value::Str(v) = v else {
                        return self.type_error("Import attribute value must be a string");
                    };
                    if matches!(&k, Value::Str(k) if k.eq_str("type")) {
                        kind = v.to_rust();
                    } else {
                        let k = self.show(&k);
                        return self.type_error(&format!("Import attribute {k} is not supported"));
                    }
                }
            }
        }
        Ok((s, kind))
    }

    fn import_into(
        &mut self,
        p: ObjId,
        referrer: String,
        specifier: String,
        kind: String,
    ) -> Res<()> {
        let mut a = self.with_host(|h, vm| h.load_module(vm, &referrer, &specifier, &kind));
        if let ModuleAnswer::Ready(m) = a {
            a = self.load_requests(m);
        }
        match a {
            ModuleAnswer::Failed(m) => self.type_error(&m),
            ModuleAnswer::Threw(v) => Err(Halt::Throw(v)),
            ModuleAnswer::Later => {
                self.waiting_imports.push(Waiting {
                    promise: p,
                    referrer,
                    specifier,
                    kind,
                });
                Ok(())
            }
            ModuleAnswer::Ready(m) => {
                // Never before the running code is done.
                let go = self.native(n::EMPTY, 0, import_go, vec![m.into(), p.into()]);
                self.jobs.push_back(Job::Call(Value::Obj(go), Vec::new()));
                Ok(())
            }
        }
    }

    fn import_run(&mut self, m: ModId, p: ObjId) -> Res<()> {
        self.link_module(m)?;
        let done = self.evaluate_module(m)?;
        let ok = self.native(n::EMPTY, 0, import_done, vec![m.into(), p.into()]);
        let err = self.native(n::EMPTY, 1, import_failed, vec![p.into()]);
        self.on_settled(
            done,
            Reaction::Then {
                ok: Value::Obj(ok),
                err: Value::Obj(err),
                next: None,
            },
        );
        Ok(())
    }

    /// More files have come: try again what waits for them.
    pub fn retry_imports(&mut self) -> Res<()> {
        for w in std::mem::take(&mut self.waiting_imports) {
            let p = w.promise;
            match self.import_into(p, w.referrer, w.specifier, w.kind) {
                Err(Halt::Throw(e)) => self.reject_promise(p, e),
                r => r?,
            }
        }
        Ok(())
    }

    pub fn import_meta(&mut self, code: &Rc<Code>) -> Res<Value> {
        let Some(m) = code.module else {
            return Ok(Value::Undefined);
        };
        if let Some(o) = self.modules[m as usize].meta {
            return Ok(Value::Obj(o));
        }
        let o = self.alloc(None, Kind::Ordinary);
        let url = self.modules[m as usize].url.clone();
        self.define(o, Key::Str(n::URL), Desc::data(Value::Str(url), WEC))?;
        let resolve = self.atom("resolve");
        let f = self.native(resolve, 1, meta_resolve, vec![m.into()]);
        self.def(o, resolve, f, WEC);
        self.modules[m as usize].meta = Some(o);
        Ok(Value::Obj(o))
    }
}

fn module_done(vm: &mut Vm, a: Args) -> Res<Value> {
    let id = vm.data(a, 0).num().unwrap_or(0.0) as ModId;
    let r = if vm.data(a, 1).truthy() {
        Ok(())
    } else {
        Err(vm.arg(a, 0))
    };
    vm.async_module_done(id, r)?;
    Ok(Value::Undefined)
}

fn import_go(vm: &mut Vm, a: Args) -> Res<Value> {
    let id = vm.data(a, 0).num().unwrap_or(0.0) as ModId;
    if let Value::Obj(p) = vm.data(a, 1) {
        match vm.import_run(id, p) {
            Err(Halt::Throw(e)) => vm.reject_promise(p, e),
            r => r?,
        }
    }
    Ok(Value::Undefined)
}

fn import_done(vm: &mut Vm, a: Args) -> Res<Value> {
    let id = vm.data(a, 0).num().unwrap_or(0.0) as ModId;
    let o = vm.namespace_of(id);
    if let Value::Obj(p) = vm.data(a, 1) {
        vm.resolve_promise(p, Value::Obj(o));
    }
    Ok(Value::Undefined)
}

fn import_failed(vm: &mut Vm, a: Args) -> Res<Value> {
    let e = vm.arg(a, 0);
    if let Value::Obj(p) = vm.data(a, 0) {
        vm.reject_promise(p, e);
    }
    Ok(Value::Undefined)
}

/// `import.meta.resolve`: what an address relative to the module means.
fn meta_resolve(vm: &mut Vm, a: Args) -> Res<Value> {
    let v = vm.arg(a, 0);
    let s = vm.to_text(&v)?;
    let id = vm.data(a, 0).num().unwrap_or(0.0) as usize;
    let from = vm.modules[id].url.to_rust();
    Ok(vm.with_host(|h, _| h.resolve(&from, &s)).into())
}
