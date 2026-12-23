//! JavaScript modules (2.3): `<script type="module">`, `import`, dynamic
//! `import()` and import maps.
//!
//! The host fetches the files. A module runs once every file it imports,
//! directly or not, has arrived; until then the page goes on without it.

use boa_engine::module::{ModuleLoader, ModuleRequest, Referrer, IMPORT_LATER};
use boa_engine::object::JsObject;
use boa_engine::{js_string, Context, JsNativeError, JsResult, JsString, Module, Source};
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::Path;
use std::rc::Rc;
use url::Url;

/// Most module files one page may load.
const MAX_MODULES: usize = 2000;

enum Entry {
    /// Asked for, not here yet.
    Fetching,
    /// Here, with the addresses of what it imports.
    Ready(Module, Vec<String>),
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

    fn want(&mut self, address: &str) {
        if self.entries.contains_key(address) {
            return;
        }
        let entry = if self.entries.len() >= MAX_MODULES {
            Entry::Failed("the page loads too many modules".into())
        } else {
            self.wanted.push(address.to_string());
            Entry::Fetching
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
        s.want(&address);
        Ok(address)
    }

    /// Addresses to fetch, each returned once.
    pub fn take_wanted(&self) -> Vec<String> {
        std::mem::take(&mut self.state.borrow_mut().wanted)
    }

    /// A module's text is here. `address` is what it is known by, and
    /// `found_at` where it was found (another address after a redirect), from
    /// which its own imports count.
    pub fn arrived(&self, address: &str, found_at: &str, text: &str, ctx: &mut Context) {
        let source = Source::from_bytes(text.as_bytes()).with_path(Path::new(found_at));
        let entry = match Module::parse(source, None, ctx) {
            Err(e) => Entry::Failed(format!("{found_at}: {e}")),
            Ok(m) => {
                let mut s = self.state.borrow_mut();
                let mut imports = Vec::new();
                let mut bad = None;
                for name in m.requests() {
                    match s.resolve(&name.to_std_string_lossy(), Some(found_at)) {
                        Ok(a) => {
                            s.want(&a);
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

    pub fn get(&self, address: &str) -> Option<Module> {
        match self.state.borrow().entries.get(address) {
            Some(Entry::Ready(m, _)) => Some(m.clone()),
            _ => None,
        }
    }

    fn find(&self, referrer: &Referrer, request: &ModuleRequest) -> JsResult<Module> {
        let fail = |m: String| Err(JsNativeError::typ().with_message(m).into());
        let from = referrer.path().and_then(Path::to_str);
        let mut s = self.state.borrow_mut();
        let address = match s.resolve(&request.specifier().to_std_string_lossy(), from) {
            Ok(a) => a,
            Err(e) => return fail(e),
        };
        s.want(&address);
        match s.progress(&address) {
            Progress::Ready => match s.entries.get(&address) {
                Some(Entry::Ready(m, _)) => Ok(m.clone()),
                _ => fail(format!("Could not load module {address}")),
            },
            // Not a failure: the engine asks again when more has arrived.
            Progress::Waiting => fail(IMPORT_LATER.into()),
            Progress::Failed(e) => fail(e),
        }
    }
}

impl ModuleLoader for Modules {
    fn load_imported_module(
        self: Rc<Self>,
        referrer: Referrer,
        request: ModuleRequest,
        _context: &RefCell<&mut Context>,
    ) -> impl Future<Output = JsResult<Module>> {
        std::future::ready(self.find(&referrer, &request))
    }

    fn init_import_meta(self: Rc<Self>, meta: &JsObject, module: &Module, ctx: &mut Context) {
        if let Some(at) = module.path().and_then(Path::to_str) {
            let _ = meta.create_data_property(js_string!("url"), JsString::from(at), ctx);
        }
    }
}
