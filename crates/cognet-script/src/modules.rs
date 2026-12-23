//! JavaScript modules (2.3): `<script type="module">`, `import`, dynamic
//! `import()` and import maps.
//!
//! The host fetches the files. A module runs once every file it imports,
//! directly or not, has arrived; until then the page goes on without it.

use crate::{describe, HOST};
use cognet_js::vm::{Host, ModuleAnswer, Res, Vm};
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use url::Url;

/// Most module files one page may load.
const MAX_MODULES: usize = 2000;

enum Entry {
    /// Asked for, not here yet; with the `type` it was asked for as.
    Fetching(String),
    /// Here, by its number in the engine, with the addresses of what it
    /// imports.
    Ready(u32, Vec<String>),
    Failed(String),
}

/// Names and the addresses they stand for, longest name first.
type Names = Vec<(String, String)>;

#[derive(Default)]
struct State {
    /// Where addresses in the page itself count from.
    base: Option<Url>,
    entries: HashMap<String, Entry>,
    /// Files for the host to fetch.
    wanted: Vec<String>,
    /// From `<script type="importmap">`: for modules whose own address starts
    /// with the first part (empty: for all), most specific first.
    map: Vec<(String, Names)>,
}

/// The page's modules by address. Also what the script engine asks for them.
#[derive(Default)]
pub(crate) struct Modules {
    state: RefCell<State>,
}

/// How far the files a module needs have come.
#[derive(Debug, PartialEq)]
pub(crate) enum Progress {
    Waiting,
    Ready,
    Failed(String),
}

fn join(address: &str, base: Option<&Url>) -> Option<Url> {
    match (Url::parse(address), base) {
        (Ok(u), _) => Some(u),
        (Err(_), Some(b)) => b.join(address).ok(),
        _ => None,
    }
}

impl State {
    /// The address `name` means in the module at `from`.
    fn resolve(&self, name: &str, from: Option<&str>) -> Result<String, String> {
        let from = from.and_then(|f| Url::parse(f).ok());
        let base = from.as_ref().or(self.base.as_ref());
        let relative = name.starts_with(['/', '.'])
            && (name.starts_with('/') || name.starts_with("./") || name.starts_with("../"));
        let direct = if relative {
            join(name, base)
        } else {
            Url::parse(name).ok()
        };
        let known = direct.as_ref().map_or(name, |u| u.as_str());
        let of = base.map_or("", |u| u.as_str());
        for (scope, names) in &self.map {
            if !of.starts_with(scope.as_str()) {
                continue;
            }
            for (k, to) in names {
                if k == known {
                    return Ok(to.clone());
                }
                if let Some(rest) = known.strip_prefix(k.as_str()).filter(|_| k.ends_with('/')) {
                    return Ok(format!("{to}{rest}"));
                }
            }
        }
        direct
            .map(|u| u.to_string())
            .ok_or_else(|| format!("\"{name}\" is neither an address nor in the import map"))
    }

    fn want(&mut self, address: &str, kind: &str) {
        if self.entries.contains_key(address) {
            return;
        }
        let entry = if self.entries.len() >= MAX_MODULES {
            Entry::Failed("the page loads too many modules".into())
        } else {
            self.wanted.push(address.to_string());
            Entry::Fetching(kind.to_string())
        };
        self.entries.insert(address.to_string(), entry);
    }

    fn progress(&self, address: &str) -> Progress {
        let mut seen = HashSet::new();
        let mut open = vec![address];
        let mut waiting = false;
        while let Some(a) = open.pop() {
            if !seen.insert(a) {
                continue;
            }
            match self.entries.get(a) {
                Some(Entry::Ready(_, imports)) => open.extend(imports.iter().map(String::as_str)),
                Some(Entry::Failed(e)) => return Progress::Failed(e.clone()),
                _ => waiting = true,
            }
        }
        if waiting {
            Progress::Waiting
        } else {
            Progress::Ready
        }
    }
}

impl Modules {
    pub fn set_base(&self, base: &str) {
        self.state.borrow_mut().base = Url::parse(base).ok();
    }

    pub fn base(&self) -> String {
        let s = self.state.borrow();
        s.base.as_ref().map(|u| u.to_string()).unwrap_or_default()
    }

    /// Take an import map: lines of scope, name and address with tabs
    /// between them. Only a page's first map counts.
    pub fn set_import_map(&self, lines: &str) {
        let mut s = self.state.borrow_mut();
        if !s.map.is_empty() {
            return;
        }
        let base = s.base.clone();
        let absolute = |a: &str| join(a, base.as_ref()).map(|u| u.to_string());
        let mut map: Vec<(String, Names)> = Vec::new();
        for l in lines.lines() {
            let mut parts = l.splitn(3, '\t');
            let (Some(scope), Some(name), Some(to)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let scope = match scope {
                "" => Some(String::new()),
                s => absolute(s),
            };
            let (Some(scope), Some(to)) = (scope, absolute(to)) else {
                continue;
            };
            let own = name
                .starts_with(['/', '.'])
                .then(|| absolute(name))
                .flatten();
            let pair = (own.unwrap_or_else(|| name.to_string()), to);
            match map.iter_mut().find(|m| m.0 == scope) {
                Some(m) => m.1.push(pair),
                None => map.push((scope, vec![pair])),
            }
        }
        map.sort_by_key(|(s, _)| Reverse(s.len()));
        for (_, names) in &mut map {
            names.sort_by_key(|(k, _)| Reverse(k.len()));
        }
        s.map = map;
    }

    /// Ask for the module at `src`, an address in the page. Returns the
    /// address it is known by.
    pub fn want_from_page(&self, src: &str) -> Result<String, String> {
        let mut s = self.state.borrow_mut();
        let address = join(src, s.base.as_ref())
            .map(|u| u.to_string())
            .ok_or_else(|| format!("\"{src}\" is not a valid address"))?;
        s.want(&address, "");
        Ok(address)
    }

    /// Addresses to fetch, each returned once.
    pub fn take_wanted(&self) -> Vec<String> {
        std::mem::take(&mut self.state.borrow_mut().wanted)
    }

    /// A module's text is here. `address` is what it is known by, and
    /// `found_at` where it was found (another address after a redirect), from
    /// which its own imports count.
    pub fn arrived(&self, address: &str, found_at: &str, text: &str, vm: &mut Vm) {
        let kind = match self.state.borrow().entries.get(address) {
            Some(Entry::Fetching(k)) => k.clone(),
            _ => String::new(),
        };
        let entry = match read(vm, found_at, text, &kind) {
            Err(e) => Entry::Failed(format!("{found_at}: {}", describe(&e, vm))),
            Ok(m) => {
                let mut s = self.state.borrow_mut();
                let mut imports = Vec::new();
                let mut bad = None;
                for (name, kind) in vm.module_requests(m) {
                    match s.resolve(&name, Some(found_at)) {
                        Ok(a) => {
                            s.want(&a, &kind);
                            imports.push(a);
                        }
                        Err(e) => bad = Some(format!("{found_at}: {e}")),
                    }
                }
                match bad {
                    Some(e) => Entry::Failed(e),
                    None => Entry::Ready(m, imports),
                }
            }
        };
        vm.temps.clear();
        let mut s = self.state.borrow_mut();
        s.entries.insert(address.to_string(), entry);
    }

    pub fn failed(&self, address: &str, why: &str) {
        let entry = Entry::Failed(format!("Could not load module {address}: {why}"));
        let mut s = self.state.borrow_mut();
        s.entries.insert(address.to_string(), entry);
    }

    pub fn progress(&self, address: &str) -> Progress {
        self.state.borrow().progress(address)
    }

    pub fn get(&self, address: &str) -> Option<u32> {
        match self.state.borrow().entries.get(address) {
            Some(Entry::Ready(m, _)) => Some(*m),
            _ => None,
        }
    }

    fn find(&self, from: &str, name: &str, kind: &str) -> ModuleAnswer {
        let mut s = self.state.borrow_mut();
        let from = Some(from).filter(|f| !f.is_empty());
        let address = match s.resolve(name, from) {
            Ok(a) => a,
            Err(e) => return ModuleAnswer::Failed(e),
        };
        s.want(&address, kind);
        match s.progress(&address) {
            Progress::Ready => match s.entries.get(&address) {
                Some(Entry::Ready(m, _)) => ModuleAnswer::Ready(*m),
                _ => ModuleAnswer::Failed(format!("Could not load module {address}")),
            },
            // Not a failure: the engine asks again when more has arrived.
            Progress::Waiting => ModuleAnswer::Later,
            Progress::Failed(e) => ModuleAnswer::Failed(e),
        }
    }
}

/// Make a module of a file, by the `type` it was asked for as.
fn read(vm: &mut Vm, address: &str, text: &str, kind: &str) -> Res<u32> {
    match kind {
        "" => vm.parse_module(text, address),
        "json" => {
            let v = vm.parse_json(&text.into())?;
            Ok(vm.value_module(v, address))
        }
        "text" => Ok(vm.value_module(text.into(), address)),
        k => vm.type_error(&format!("Modules of type \"{k}\" are not supported")),
    }
}

/// What the engine asks the page for.
pub(crate) struct PageHost(pub Rc<Modules>);

impl Host for PageHost {
    fn load_module(&mut self, _: &mut Vm, from: &str, name: &str, kind: &str) -> ModuleAnswer {
        self.0.find(from, name, kind)
    }

    fn resolve(&mut self, from: &str, address: &str) -> String {
        let s = self.0.state.borrow();
        s.resolve(address, Some(from)).unwrap_or_default()
    }

    /// Errors in what promises left to do.
    fn print(&mut self, _: &str, text: &str) {
        let text = text.strip_prefix("Uncaught ").unwrap_or(text);
        HOST.with(|h| {
            if let Ok(mut h) = h.try_borrow_mut() {
                if let Some(h) = h.as_mut() {
                    let line = text.lines().next().unwrap_or("");
                    h.out.errors.push(line.chars().take(500).collect());
                }
            }
        });
    }

    #[cfg(windows)]
    fn offset_minutes(&mut self, ms: f64, local: bool) -> f64 {
        use chrono::{Local, LocalResult, Offset, TimeZone};
        let at = ms.clamp(-8.64e15, 8.64e15) as i64;
        let zone = if local {
            let Some(t) = chrono::DateTime::from_timestamp_millis(at) else {
                return 0.0;
            };
            match Local.offset_from_local_datetime(&t.naive_utc()) {
                LocalResult::Single(z) | LocalResult::Ambiguous(z, _) => z,
                LocalResult::None => return self.offset_minutes(ms - 3_600_000.0, true),
            }
        } else {
            match Local.timestamp_millis_opt(at) {
                LocalResult::Single(t) | LocalResult::Ambiguous(t, _) => *t.offset(),
                LocalResult::None => return 0.0,
            }
        };
        zone.fix().local_minus_utc() as f64 / 60.0
    }
}
