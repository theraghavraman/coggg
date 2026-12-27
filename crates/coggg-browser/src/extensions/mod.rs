//! Extensions in the way of Chrome's (manifest version 3): what is in their
//! package and what they may do. Running their scripts is up to the shell.

pub mod json;
mod page;
pub mod pattern;
pub mod rules;
pub mod zip;

pub use json::Json;
pub use page::{asked, list_html};
pub use pattern::Pattern;

use rules::{Question, Rule, Rules, Verdict};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock};
use url::Url;

pub const SCHEME: &str = "chrome-extension";

/// Most bytes one extension keeps in one of its stores.
const MOST_KEPT: usize = 10 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum When {
    Start,
    End,
    Idle,
}

/// Scripts and styles for web pages.
#[derive(Clone, Debug, PartialEq)]
pub struct Content {
    /// Its name, if a script of the extension made it.
    pub id: Option<String>,
    pub fits: Vec<Pattern>,
    pub not: Vec<Pattern>,
    globs: Vec<String>,
    not_globs: Vec<String>,
    pub js: Vec<String>,
    pub css: Vec<String>,
    pub when: When,
    pub all_frames: bool,
    /// Together with the page's own scripts, not apart from them.
    pub in_page: bool,
}

impl Content {
    /// Read one, with the names of a manifest or those of `scripting`.
    pub fn parse(j: &Json) -> Result<Content, String> {
        let either = |a: &str, b: &str| {
            let v = j.get(a);
            if v.is_null() { j.get(b) } else { v }.clone()
        };
        let patterns = |v: Json| -> Result<Vec<Pattern>, String> {
            v.texts().iter().map(|p| Pattern::parse(p)).collect()
        };
        Ok(Content {
            id: j.get("id").text().map(str::to_string),
            fits: patterns(j.get("matches").clone())?,
            not: patterns(either("exclude_matches", "excludeMatches"))?,
            globs: j.get("include_globs").texts(),
            not_globs: j.get("exclude_globs").texts(),
            js: j.get("js").texts(),
            css: j.get("css").texts(),
            when: match either("run_at", "runAt").text() {
                Some("document_start") => When::Start,
                Some("document_end") => When::End,
                _ => When::Idle,
            },
            all_frames: either("all_frames", "allFrames").flag() == Some(true),
            in_page: j.get("world").text() == Some("MAIN"),
        })
    }

    pub fn is_for(&self, u: &Url, frame: bool) -> bool {
        let t = u.as_str().as_bytes();
        let glob = |g: &String| pattern::glob(g.as_bytes(), t, true);
        (self.all_frames || !frame)
            && self.fits.iter().any(|p| p.fits(u))
            && !self.not.iter().any(|p| p.fits(u))
            && (self.globs.is_empty() || self.globs.iter().any(glob))
            && !self.not_globs.iter().any(glob)
    }
}

/// Reads a file of an extension kept by another process.
pub type FarFiles = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// Reads a file of any of them: `read(id, path)`.
pub type FarReader = Arc<dyn Fn(&str, &str) -> Option<Vec<u8>> + Send + Sync>;

enum Files {
    /// In a folder, where they may change.
    Folder(PathBuf),
    Memory(HashMap<String, Vec<u8>>),
    /// Kept by the window, for a room (see `crate::broker`).
    Far(FarFiles),
}

impl std::fmt::Debug for Files {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Files::Folder(d) => write!(f, "Folder({d:?})"),
            Files::Memory(m) => write!(f, "Memory({} files)", m.len()),
            Files::Far(_) => write!(f, "Far"),
        }
    }
}

impl Files {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        let path = path.trim_start_matches('/');
        match self {
            Files::Memory(m) => m.get(path).cloned(),
            Files::Far(read) => read(path),
            Files::Folder(dir) => {
                let whole = std::fs::canonicalize(dir.join(path)).ok()?;
                let dir = std::fs::canonicalize(dir).ok()?;
                (whole.starts_with(dir) && whole.is_file())
                    .then(|| std::fs::read(whole).ok())
                    .flatten()
            }
        }
    }
}

/// What an extension keeps, as JSON by name.
pub type Store = BTreeMap<String, String>;

/// The stores there are.
pub const STORES: [&str; 3] = ["local", "sync", "session"];

#[derive(Default)]
struct Kept {
    stores: [Store; 3],
    /// Its rules: which files of them count, and those it made itself, for
    /// ever or until the end.
    files: Option<Vec<String>>,
    made: [Vec<Json>; 2],
    /// Scripts for pages that it made itself.
    scripts: Vec<Json>,
    /// What else the user let it do.
    more: Vec<String>,
    /// Other lasting things, by name.
    notes: BTreeMap<String, Json>,
}

pub struct Extension {
    pub id: String,
    pub name: String,
    pub version: String,
    pub about: String,
    pub manifest: Json,
    files: Files,
    /// Where its folder is, if it isn't CoGgg's own.
    pub folder: Option<PathBuf>,
    messages: Json,
    permissions: Vec<String>,
    optional: Vec<String>,
    hosts: Vec<Pattern>,
    content: Vec<Content>,
    /// The script behind it all, and whether it is a module.
    pub behind: Option<(String, bool)>,
    /// Files that pages may ask for.
    open: Vec<(Vec<String>, Vec<Pattern>)>,
    rule_files: Vec<(String, bool, String)>,
    on: AtomicBool,
    /// It was just put in, or is another version than before.
    pub news: Mutex<Option<Json>>,
    rules: RwLock<Arc<Rules>>,
    kept: Mutex<Kept>,
    keep_in: Option<PathBuf>,
    changes: AtomicU64,
}

impl std::fmt::Debug for Extension {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Extension({} {})", self.name, self.version)
    }
}

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// An extension's name from a sum of what is its own: 32 letters from a to p.
fn name_of(b: &[u8]) -> String {
    let letters = b.iter().take(16).flat_map(|b| [b >> 4, b & 15]);
    letters.map(|n| (b'a' + n) as char).collect()
}

fn sum(b: &[u8]) -> Vec<u8> {
    ring::digest::digest(&ring::digest::SHA256, b)
        .as_ref()
        .to_vec()
}

/// The kind of file a name stands for.
fn kind_of(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or_default() {
        "html" | "htm" => "text/html",
        "js" | "mjs" => "text/javascript",
        "css" => "text/css",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        "txt" | "md" => "text/plain",
        _ => "application/octet-stream",
    }
}

/// A message with its places filled in: `$1` and `$NAME$`.
fn message(all: &Json, name: &str, with: &[String]) -> Option<String> {
    let same = |k: &&(String, Json)| k.0.eq_ignore_ascii_case(name);
    let m = &all.map().iter().find(same)?.1;
    let t = m.get("message").text()?;
    let mut out = String::new();
    let mut rest = t;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        if let Some(r) = rest.strip_prefix('$') {
            out.push('$');
            rest = r;
            continue;
        }
        let number = |r: &str| r.chars().next().and_then(|c| c.to_digit(10));
        if let Some(n) = number(rest) {
            let v = with.get((n as usize).wrapping_sub(1));
            out.push_str(v.map_or("", |v| v));
            rest = &rest[1..];
            continue;
        }
        let end = rest.find('$');
        let word = |w: &&str| {
            w.chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '@'))
        };
        match end
            .map(|e| &rest[..e])
            .filter(|w| !w.is_empty())
            .filter(word)
        {
            Some(w) => {
                let all = m.get("placeholders").map();
                let p = all.iter().find(|p| p.0.eq_ignore_ascii_case(w));
                let p = p.and_then(|p| p.1.get("content").text()).unwrap_or("");
                match p.strip_prefix('$').and_then(number) {
                    Some(n) => {
                        let v = with.get((n as usize).wrapping_sub(1));
                        out.push_str(v.map_or("", |v| v));
                    }
                    None => out.push_str(p),
                }
                rest = &rest[w.len() + 1..];
            }
            None => out.push('$'),
        }
    }
    out.push_str(rest);
    Some(out)
}

/// `__MSG_name__` in a text.
fn fill_in(t: &str, messages: &Json) -> String {
    let mut out = String::new();
    let mut rest = t;
    while let Some(i) = rest.find("__MSG_") {
        out.push_str(&rest[..i]);
        let name = &rest[i + 6..];
        let Some(e) = name.find("__") else {
            out.push_str(&rest[i..]);
            return out;
        };
        out.push_str(&message(messages, &name[..e], &[]).unwrap_or_default());
        rest = &name[e + 2..];
    }
    out + rest
}

impl Extension {
    fn new(
        files: Files,
        given: Option<[u8; 16]>,
        keep: Option<&Path>,
    ) -> Result<Extension, String> {
        let text = |p: &str| {
            let b = files.read(p)?;
            Some(String::from_utf8_lossy(&b).into_owned())
        };
        let raw = text("manifest.json").ok_or("there is no manifest.json in it")?;
        let mut manifest = Json::parse(&raw).map_err(|e| format!("manifest.json: {e}"))?;
        if manifest.get("manifest_version").number() != Some(3.0) {
            return Err("it is made for an older way of building extensions; CoGgg, like Chrome, runs those of manifest version 3".into());
        }
        // The language of the browser, or else its own.
        let own = manifest.get("default_locale").text().unwrap_or("en");
        let read = |l: &str| {
            let t = text(&format!("_locales/{l}/messages.json"))?;
            Json::parse(&t).ok()
        };
        let messages = match (read("en"), read(own)) {
            (Some(Json::Map(mut a)), Some(Json::Map(b))) => {
                // What isn't there in the first is taken from the second.
                let more = b.into_iter().filter(|b| !a.iter().any(|a| a.0 == b.0));
                let more: Vec<_> = more.collect();
                a.extend(more);
                Json::Map(a)
            }
            (Some(m), _) | (None, Some(m)) => m,
            _ => Json::Map(Vec::new()),
        };
        manifest.each_text(&mut |t| {
            if t.contains("__MSG_") {
                *t = fill_in(t, &messages);
            }
        });
        let m = &manifest;
        let named = |k: &str| m.get(k).text().map(str::trim).unwrap_or_default();
        let (name, version) = (named("name"), named("version"));
        if name.is_empty() || version.is_empty() {
            return Err("its manifest has no name or no version".into());
        }
        let key = m.get("key").text().and_then(|k| {
            let k: String = k.split_whitespace().collect();
            crate::net::decode_base64(k.as_bytes())
        });
        let id = match (&key, given, &files) {
            (Some(k), ..) => name_of(&sum(k)),
            (None, Some(g), _) => name_of(&g),
            (None, None, Files::Folder(d)) => {
                let d = std::fs::canonicalize(d).unwrap_or(d.clone());
                name_of(&sum(d.to_string_lossy().as_bytes()))
            }
            (None, None, _) => name_of(&sum(raw.as_bytes())),
        };
        let mut content = Vec::new();
        for c in m.get("content_scripts").list() {
            content.push(Content::parse(c).map_err(|e| format!("content_scripts: {e}"))?);
        }
        let mut hosts = Vec::new();
        let mut permissions = Vec::new();
        // Some write sites among the other permissions.
        let asked = m.get("host_permissions").texts();
        for p in asked.into_iter().chain(m.get("permissions").texts()) {
            match Pattern::parse(&p) {
                Ok(p) => hosts.push(p),
                Err(e) if p.contains("://") => return Err(e),
                Err(_) => permissions.push(p),
            }
        }
        let mut optional = m.get("optional_permissions").texts();
        optional.extend(m.get("optional_host_permissions").texts());
        let behind = m.at(&["background", "service_worker"]).text();
        let behind = behind.map(|b| {
            let kind = m.at(&["background", "type"]).text();
            (b.to_string(), kind == Some("module"))
        });
        let open = m.get("web_accessible_resources").list().iter().map(|r| {
            let fits = r.get("matches").texts();
            let fits = fits.iter().filter_map(|p| Pattern::parse(p).ok());
            (r.get("resources").texts(), fits.collect())
        });
        let of_rules = m.at(&["declarative_net_request", "rule_resources"]).list();
        let rule_files = of_rules.iter().filter_map(|r| {
            let id = r.get("id").text()?.to_string();
            let on = r.get("enabled").flag() != Some(false);
            Some((id, on, r.get("path").text()?.to_string()))
        });
        let folder = match &files {
            Files::Folder(f) => Some(f.clone()),
            _ => None,
        };
        let e = Extension {
            name: name.to_string(),
            version: version.to_string(),
            about: named("description").to_string(),
            open: open.collect(),
            rule_files: rule_files.collect(),
            keep_in: keep.map(|d| d.join(format!("{id}.json"))),
            id,
            folder,
            files,
            messages,
            permissions,
            optional,
            hosts,
            content,
            behind,
            on: AtomicBool::new(true),
            news: Mutex::new(None),
            rules: Default::default(),
            kept: Default::default(),
            changes: AtomicU64::new(0),
            manifest,
        };
        e.remember();
        if !matches!(e.files, Files::Far(_)) {
            // A room's copy blocks nothing: the window does.
            e.sort_rules()?;
        }
        Ok(e)
    }

    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    /// The address its own files begin with.
    pub fn base(&self) -> String {
        format!("{SCHEME}://{}/", self.id)
    }

    /// The address of one of its files.
    pub fn url(&self, path: &str) -> Option<Url> {
        let base = Url::parse(&self.base()).ok()?;
        let u = base.join(path.trim_start_matches('/')).ok()?;
        (u.scheme() == SCHEME && u.host_str() == Some(&self.id)).then_some(u)
    }

    pub fn file(&self, path: &str) -> Option<Vec<u8>> {
        let path = path.split(['?', '#']).next()?;
        let b = self.files.read(path)?;
        if path.ends_with(".css") {
            let t = String::from_utf8_lossy(&b);
            if t.contains("__MSG_") {
                return Some(fill_in(&t, &self.messages).into_bytes());
            }
        }
        Some(b)
    }

    pub fn text(&self, path: &str) -> Option<String> {
        let b = self.file(path)?;
        let t = String::from_utf8_lossy(&b);
        Some(t.trim_start_matches('\u{feff}').to_string())
    }

    pub fn messages(&self) -> &Json {
        &self.messages
    }

    /// Its picture, as close to a size as there is one.
    pub fn picture(&self, size: f64) -> Option<String> {
        let of = |icons: &Json| -> Option<String> {
            if let Some(t) = icons.text() {
                return Some(t.to_string());
            }
            let sized =
                |(k, v): &(String, Json)| Some((k.parse::<f64>().ok()?, v.text()?.to_string()));
            let mut all: Vec<_> = icons.map().iter().filter_map(sized).collect();
            all.sort_by(|a, b| a.0.total_cmp(&b.0));
            let at = all.iter().position(|i| i.0 >= size);
            let at = at.unwrap_or(all.len().checked_sub(1)?);
            Some(all.swap_remove(at).1)
        };
        of(self.manifest.at(&["action", "default_icon"])).or_else(|| of(self.manifest.get("icons")))
    }

    /// The page with its options.
    pub fn options(&self) -> Option<Url> {
        let m = &self.manifest;
        let p = m.at(&["options_ui", "page"]).text();
        self.url(p.or_else(|| m.get("options_page").text())?)
    }

    // ------------------------------------------------- what it may do

    /// Whether it may do something, such as `tabs`.
    pub fn may(&self, what: &str) -> bool {
        self.permissions.iter().any(|p| p == what)
            || guard(&self.kept).more.iter().any(|p| p == what)
    }

    /// Whether it may read and change the pages at an address.
    pub fn may_use(&self, u: &Url) -> bool {
        if u.scheme() == SCHEME {
            return u.host_str() == Some(&self.id);
        }
        let more = |p: &String| Pattern::parse(p).is_ok_and(|p| p.is_of(u));
        self.hosts.iter().any(|p| p.is_of(u)) || guard(&self.kept).more.iter().any(more)
    }

    /// What a room needs to know of it besides its files: the scripts for
    /// pages it made, and the sites the user let it use later.
    pub fn far_state(&self) -> (Vec<String>, Vec<String>) {
        let k = guard(&self.kept);
        let scripts = k.scripts.iter().map(Json::to_string).collect();
        (scripts, k.more.clone())
    }

    fn set_far_state(&self, scripts: &[String], more: &[String]) {
        let mut k = guard(&self.kept);
        k.scripts = scripts.iter().filter_map(|t| Json::parse(t).ok()).collect();
        k.more = more.to_vec();
    }

    /// Whether it has a permission: something it may do, or sites.
    pub fn has(&self, what: &str) -> bool {
        let Ok(p) = Pattern::parse(what) else {
            return self.may(what);
        };
        let more = |m: &String| Pattern::parse(m).is_ok_and(|m| m.covers(&p));
        self.hosts.iter().any(|h| h.covers(&p)) || guard(&self.kept).more.iter().any(more)
    }

    /// Whether its package says that it may ask for it.
    pub fn may_ask(&self, what: &str) -> bool {
        let covers = |o: &String| {
            let (o, w) = (Pattern::parse(o), Pattern::parse(what));
            matches!((o, w), (Ok(o), Ok(w)) if o.covers(&w))
        };
        self.optional.iter().any(|o| o == what || covers(o))
    }

    /// All it may do, those things it may ask for, and all sites it has
    /// something to do with.
    pub fn permissions(&self) -> (Vec<String>, Vec<String>, Vec<String>) {
        let texts = |k: &str| self.manifest.get(k).texts();
        let mut sites = texts("host_permissions");
        for c in self.manifest.get("content_scripts").list() {
            sites.extend(c.get("matches").texts());
        }
        sites.sort();
        sites.dedup();
        let mut now = self.permissions.clone();
        let more = guard(&self.kept).more.clone();
        let left = self.optional.iter().filter(|o| !more.contains(o));
        let left = left.cloned().collect();
        now.extend(more);
        (now, left, sites)
    }

    /// The user lets it do one more of the things it may ask for, or not.
    pub fn allow(&self, what: &str, yes: bool) {
        if !self.may_ask(what) {
            return;
        }
        {
            let mut k = guard(&self.kept);
            k.more.retain(|m| m != what);
            if yes {
                k.more.push(what.to_string());
            }
        }
        self.save();
    }

    /// Whether a page may have one of its files. `from` is who asks; none
    /// for the user.
    pub fn may_have(&self, path: &str, from: Option<&Url>) -> bool {
        let Some(from) = from else { return true };
        if from.scheme() == SCHEME && from.host_str() == Some(&self.id) || from.scheme() == "coggg"
        {
            return true;
        }
        let path = path.trim_start_matches('/').as_bytes();
        self.open.iter().any(|(files, fits)| {
            let file =
                |g: &String| pattern::glob(g.trim_start_matches('/').as_bytes(), path, false);
            files.iter().any(file) && fits.iter().any(|p| p.is_of(from))
        })
    }

    /// The scripts and styles for a page.
    pub fn content_for(&self, u: &Url, frame: bool) -> Vec<Content> {
        let made = guard(&self.kept).scripts.clone();
        let made = made.iter().filter_map(|c| Content::parse(c).ok());
        let made = made.filter(|_| self.may_use(u));
        let all = self.content.iter().cloned().chain(made);
        all.filter(|c| c.is_for(u, frame)).collect()
    }

    // ------------------------------------------------- what it keeps

    fn remember(&self) {
        let text = self.keep_in.as_ref();
        let text = text.and_then(|p| std::fs::read_to_string(p).ok());
        let Some(j) = text.and_then(|t| Json::parse(&t).ok()) else {
            return;
        };
        let mut k = guard(&self.kept);
        for (n, s) in STORES.iter().zip(k.stores.iter_mut()) {
            let all = j.get(n).map().iter();
            *s = all.map(|(k, v)| (k.clone(), v.to_string())).collect();
        }
        let files = j.get("rulesets");
        k.files = (!files.is_null()).then(|| files.texts());
        k.made[0] = j.get("rules").list().to_vec();
        k.scripts = j.get("scripts").list().to_vec();
        k.more = j.get("more").texts();
        k.notes = j.get("notes").map().iter().cloned().collect();
        self.on
            .store(j.get("off").flag() != Some(true), Ordering::Relaxed);
        let was = j.get("version").text().unwrap_or_default();
        if was != self.version {
            *guard(&self.news) = Some(Json::Map(vec![
                ("reason".into(), "update".into()),
                ("previousVersion".into(), was.into()),
            ]));
        }
    }

    fn write(&self) {
        let Some(path) = &self.keep_in else { return };
        let t = {
            let k = guard(&self.kept);
            let store = |s: &Store| {
                let all = s
                    .iter()
                    .filter_map(|(k, v)| Some((k.clone(), Json::parse(v).ok()?)));
                Json::Map(all.collect())
            };
            let texts = |v: &[String]| Json::List(v.iter().map(|t| Json::from(&**t)).collect());
            let mut all = vec![
                ("version".into(), Json::from(&*self.version)),
                ("off".into(), Json::Bool(!self.is_on())),
                ("local".into(), store(&k.stores[0])),
                ("sync".into(), store(&k.stores[1])),
                ("rules".into(), Json::List(k.made[0].clone())),
                ("more".into(), texts(&k.more)),
                ("scripts".into(), {
                    let lasts = |s: &&Json| s.get("persistAcrossSessions").flag() != Some(false);
                    Json::List(k.scripts.iter().filter(lasts).cloned().collect())
                }),
                (
                    "notes".into(),
                    Json::Map(k.notes.clone().into_iter().collect()),
                ),
            ];
            if let Some(f) = &k.files {
                all.push(("rulesets".into(), texts(f)));
            }
            Json::Map(all).to_string()
        };
        crate::profile::write_private(path, &t);
    }

    /// Write down what it keeps, a moment later with all that changes until
    /// then.
    fn save(&self) {
        self.changes.fetch_add(1, Ordering::Relaxed);
    }

    /// Whether something is to be written; it is, with this.
    pub fn save_now(&self) {
        if self.changes.swap(0, Ordering::Relaxed) > 0 {
            self.write();
        }
    }

    pub fn store<R>(&self, n: usize, f: impl FnOnce(&Store) -> R) -> R {
        f(&guard(&self.kept).stores[n.min(2)])
    }

    /// Change a store: each name with its new value, or none. What it was,
    /// for each that is another now.
    #[allow(clippy::type_complexity)]
    pub fn keep(
        &self,
        n: usize,
        new: Vec<(String, Option<String>)>,
    ) -> Result<Vec<(String, Option<String>, Option<String>)>, String> {
        let mut changed = Vec::new();
        let most = if self.may("unlimitedStorage") {
            MOST_KEPT * 20
        } else {
            MOST_KEPT
        };
        {
            let mut k = guard(&self.kept);
            let s = &mut k.stores[n.min(2)];
            let size = |s: &Store| s.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>();
            let more: usize = new
                .iter()
                .map(|(k, v)| k.len() + v.as_ref().map_or(0, String::len))
                .sum();
            if more > 0 && size(s) + more > most {
                return Err("the extension's store is full".into());
            }
            for (name, v) in new {
                let old = match &v {
                    Some(v) => s.insert(name.clone(), v.clone()),
                    None => s.remove(&name),
                };
                if old != v {
                    changed.push((name, old, v));
                }
            }
        }
        if n < 2 && !changed.is_empty() {
            self.save();
        }
        Ok(changed)
    }

    pub fn note(&self, name: &str) -> Json {
        guard(&self.kept)
            .notes
            .get(name)
            .cloned()
            .unwrap_or_default()
    }

    pub fn set_note(&self, name: &str, v: Json) {
        guard(&self.kept).notes.insert(name.to_string(), v);
        self.save();
    }

    /// The scripts for pages it made itself.
    pub fn made_scripts(&self) -> Vec<Json> {
        guard(&self.kept).scripts.clone()
    }

    pub fn set_made_scripts(&self, all: Vec<Json>) -> Result<(), String> {
        for c in &all {
            let c = Content::parse(c)?;
            if c.fits.is_empty() || c.js.is_empty() && c.css.is_empty() {
                return Err("a script needs \"matches\" and files".into());
            }
        }
        guard(&self.kept).scripts = all;
        self.save();
        Ok(())
    }

    // ------------------------------------------------- its rules

    fn sort_rules(&self) -> Result<(), String> {
        let (files, made) = {
            let k = guard(&self.kept);
            (self.rulesets_of(&k), k.made.concat())
        };
        let mut all = Vec::new();
        for (_, _, path) in self.rule_files.iter().filter(|f| files.contains(&f.0)) {
            let t = self.text(path).ok_or(format!("there is no file {path}"))?;
            let j = Json::parse(&t).map_err(|e| format!("{path}: {e}"))?;
            // One that can't be read doesn't keep the others out.
            all.extend(j.list().iter().filter_map(|r| Rule::parse(r).ok()));
        }
        all.extend(made.iter().filter_map(|r| Rule::parse(r).ok()));
        let new = Arc::new(Rules::new(all));
        *self.rules.write().unwrap_or_else(|e| e.into_inner()) = new;
        Ok(())
    }

    fn rulesets_of(&self, k: &Kept) -> Vec<String> {
        k.files.clone().unwrap_or_else(|| {
            let on = self.rule_files.iter().filter(|f| f.1);
            on.map(|f| f.0.clone()).collect()
        })
    }

    pub fn rulesets(&self) -> Vec<String> {
        self.rulesets_of(&guard(&self.kept))
    }

    pub fn set_rulesets(&self, on: &[String], off: &[String]) -> Result<(), String> {
        if let Some(no) = on
            .iter()
            .find(|o| !self.rule_files.iter().any(|f| f.0 == **o))
        {
            return Err(format!("there are no rules called {no}"));
        }
        {
            let mut k = guard(&self.kept);
            let mut now = self.rulesets_of(&k);
            now.retain(|n| !off.contains(n) && !on.contains(n));
            now.extend(on.iter().cloned());
            k.files = Some(now);
        }
        self.save();
        self.sort_rules()
    }

    /// The rules it made: those that last, or those of now.
    pub fn made_rules(&self, now: bool) -> Vec<Json> {
        guard(&self.kept).made[now as usize].clone()
    }

    pub fn change_rules(&self, now: bool, add: &[Json], remove: &[Json]) -> Result<(), String> {
        let gone: Vec<f64> = remove.iter().filter_map(Json::number).collect();
        let id = |r: &Json| r.get("id").number().unwrap_or(0.0);
        for r in add {
            Rule::parse(r)?;
        }
        {
            let mut k = guard(&self.kept);
            let all = &mut k.made[now as usize];
            let left = all.iter().filter(|r| !gone.contains(&id(r)));
            let mut new: Vec<Json> = left.cloned().collect();
            for r in add {
                if new.iter().any(|n| id(n) == id(r)) {
                    return Err(format!("there already is a rule {}", id(r)));
                }
                new.push(r.clone());
            }
            if new.len() > 30_000 {
                return Err("these are too many rules".into());
            }
            *all = new;
        }
        self.save();
        self.sort_rules()
    }

    fn judge(&self, q: &Question) -> Option<Verdict> {
        let rules = self.rules.read().unwrap_or_else(|e| e.into_inner()).clone();
        if rules.is_empty() {
            return None;
        }
        let plain = self.may("declarativeNetRequest");
        let with_sites = self.may("declarativeNetRequestWithHostAccess");
        if !plain && !with_sites {
            return None;
        }
        let mut v = rules.judge(q, &self.base());
        // To look into requests or send them elsewhere takes more.
        let ours = self.may_use(q.url) && q.by.is_none_or(|b| self.may_use(b));
        if !ours {
            v.headers = Default::default();
            if v.go
                .as_ref()
                .is_some_and(|g| g.scheme() != "https" || !plain)
            {
                v.go = None;
            }
            v.block &= plain;
        }
        Some(v)
    }
}

/// All extensions there are.
#[derive(Debug, Default)]
pub struct Extensions {
    /// Where the list and what they keep is, if anything is written.
    dir: Option<PathBuf>,
    all: RwLock<Vec<Arc<Extension>>>,
    /// Goes up whenever one comes, goes or changes.
    serial: AtomicU64,
    /// Those that could not be read at the start, and why.
    pub broken: Mutex<Vec<String>>,
    /// Who runs them.
    pub host: OnceLock<Arc<dyn std::any::Any + Send + Sync>>,
}

impl Extensions {
    pub fn open(dir: Option<PathBuf>) -> Extensions {
        let new = Extensions {
            dir,
            ..Default::default()
        };
        let Some(dir) = new.dir.clone() else {
            return new;
        };
        let list = std::fs::read_to_string(dir.join("list.json")).unwrap_or_default();
        let list = Json::parse(&list).unwrap_or_default();
        for e in list.list() {
            let folder = match (e.get("folder").text(), e.get("id").text()) {
                (Some(f), _) => PathBuf::from(f),
                (None, Some(id)) if id.bytes().all(|b| b.is_ascii_lowercase()) => dir.join(id),
                _ => continue,
            };
            let own = e.get("folder").is_null();
            let id = e.get("id").text().and_then(|t| {
                let half = |b: u8| b.checked_sub(b'a').filter(|b| *b < 16);
                let t = t.as_bytes();
                let mut id = [0; 16];
                for (i, b) in id.iter_mut().enumerate() {
                    *b = half(*t.get(i * 2)?)? << 4 | half(*t.get(i * 2 + 1)?)?;
                }
                Some(id)
            });
            match Extension::new(Files::Folder(folder.clone()), id, Some(&dir)) {
                Ok(mut e) => {
                    if own {
                        e.folder = None;
                    }
                    new.put(e);
                }
                Err(why) => guard(&new.broken).push(format!("{}: {why}", folder.display())),
            }
        }
        new
    }

    fn put(&self, e: Extension) -> Arc<Extension> {
        let e = Arc::new(e);
        let mut all = self.all.write().unwrap_or_else(|e| e.into_inner());
        all.retain(|x| x.id != e.id);
        all.push(e.clone());
        self.serial.fetch_add(1, Ordering::Relaxed);
        e
    }

    /// In a room: the extensions are the window's, with their files read
    /// through `read(id, path)`. Each is `(id, scripts, more)` as
    /// [`Extension::far_state`] gives them.
    pub fn set_far(&self, list: &[(String, Vec<String>, Vec<String>)], read: FarReader) {
        let mut changed = false;
        {
            let mut all = self.all.write().unwrap_or_else(|e| e.into_inner());
            let before = all.len();
            all.retain(|e| list.iter().any(|l| l.0 == e.id));
            changed |= all.len() != before;
        }
        for (id, scripts, more) in list {
            if let Some(e) = self.list().into_iter().find(|e| e.id == *id) {
                if e.far_state() != (scripts.clone(), more.clone()) {
                    e.set_far_state(scripts, more);
                    changed = true;
                }
                continue;
            }
            let (r, who) = (read.clone(), id.clone());
            let files = Files::Far(Arc::new(move |p: &str| r(&who, p)));
            match Extension::new(files, None, None) {
                Ok(mut e) => {
                    e.id = id.clone();
                    e.set_far_state(scripts, more);
                    self.put(e);
                }
                Err(why) => guard(&self.broken).push(format!("{id}: {why}")),
            }
        }
        if changed {
            self.serial.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn serial(&self) -> u64 {
        self.serial.load(Ordering::Relaxed)
    }

    pub fn list(&self) -> Vec<Arc<Extension>> {
        self.all.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Those that are switched on.
    pub fn active(&self) -> Vec<Arc<Extension>> {
        let mut all = self.list();
        all.retain(|e| e.is_on());
        all
    }

    pub fn get(&self, id: &str) -> Option<Arc<Extension>> {
        self.active().into_iter().find(|e| e.id == id)
    }

    fn write_list(&self) {
        let Some(dir) = &self.dir else { return };
        let _ = std::fs::create_dir_all(dir);
        let one = |e: &Arc<Extension>| {
            let mut m = vec![("id".to_string(), Json::from(&*e.id))];
            if let Some(f) = &e.folder {
                m.push(("folder".into(), Json::from(&*f.to_string_lossy())));
            }
            Json::Map(m)
        };
        let all = Json::List(self.list().iter().map(one).collect());
        crate::profile::write_private(&dir.join("list.json"), &all.to_string());
    }

    fn arrived(&self, e: Extension) -> Arc<Extension> {
        let known = self.list().into_iter().find(|x| x.id == e.id);
        let mut news = vec![("reason".to_string(), Json::from("install"))];
        if let Some(k) = known {
            k.on.store(false, Ordering::Relaxed);
            let was = Json::from(&*k.version);
            news = vec![
                ("reason".into(), "update".into()),
                ("previousVersion".into(), was),
            ];
        }
        *guard(&e.news) = Some(Json::Map(news));
        let e = self.put(e);
        e.write();
        self.write_list();
        e
    }

    /// Put in what is at `path`: a folder, or a `.zip` or `.crx` file.
    pub fn add(&self, path: &str) -> Result<Arc<Extension>, String> {
        let path = path.trim().trim_matches('"');
        if path.is_empty() {
            return Err("write where the folder or file is".into());
        }
        let path = match path.strip_prefix("~/") {
            Some(rest) => std::env::var_os("HOME").map(|h| Path::new(&h).join(rest)),
            None => None,
        }
        .unwrap_or_else(|| PathBuf::from(path));
        if path.is_dir() {
            let files = Files::Folder(path);
            return Ok(self.arrived(Extension::new(files, None, self.dir.as_deref())?));
        }
        let size = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if size.len() > 256 << 20 {
            return Err("the file is too large".into());
        }
        let b = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        self.add_package(&b)
    }

    pub fn add_package(&self, b: &[u8]) -> Result<Arc<Extension>, String> {
        let a = zip::open(b)?;
        // Many are packed with a folder around them.
        let top = a.files.iter().any(|f| f.0 == "manifest.json");
        let around = a
            .files
            .iter()
            .find_map(|f| f.0.strip_suffix("/manifest.json"));
        let around = around.filter(|a| !top && !a.contains('/'));
        let around = around.map(|a| format!("{a}/"));
        let mut files = HashMap::new();
        for (name, data) in a.files {
            match &around {
                Some(x) => match name.strip_prefix(&**x) {
                    Some(n) => files.insert(n.to_string(), data),
                    None => continue,
                },
                None => files.insert(name, data),
            };
        }
        let e = Extension::new(Files::Memory(files), a.id, self.dir.as_deref())?;
        let (Some(dir), Files::Memory(all)) = (&self.dir, &e.files) else {
            return Ok(self.arrived(e));
        };
        // Into a folder of its own, beside the old one until it is whole.
        let (to, new) = (dir.join(&e.id), dir.join(format!("{}.new", e.id)));
        let _ = std::fs::remove_dir_all(&new);
        for (name, data) in all {
            let p = new.join(name);
            let write = p.parent().map_or(Ok(()), std::fs::create_dir_all);
            write
                .and_then(|_| std::fs::write(&p, data))
                .map_err(|e| format!("{}: {e}", p.display()))?;
        }
        let _ = std::fs::remove_dir_all(&to);
        std::fs::rename(&new, &to).map_err(|e| format!("{}: {e}", to.display()))?;
        let id = a.id.or_else(|| {
            let half = |b: u8| b - b'a';
            let t = e.id.as_bytes();
            Some(std::array::from_fn(|i| {
                half(t[i * 2]) << 4 | half(t[i * 2 + 1])
            }))
        });
        let mut e = Extension::new(Files::Folder(to), id, Some(dir))?;
        e.folder = None;
        Ok(self.arrived(e))
    }

    /// Read a folder's files again.
    pub fn reload(&self, id: &str) -> Result<(), String> {
        let e = self.list().into_iter().find(|e| e.id == id);
        let e = e.ok_or("there is no such extension")?;
        e.save_now();
        match &e.folder {
            Some(f) => self.add(&f.to_string_lossy()).map(|_| ()),
            None => {
                self.serial.fetch_add(1, Ordering::Relaxed);
                Ok(())
            }
        }
    }

    pub fn remove(&self, id: &str) {
        let mut all = self.all.write().unwrap_or_else(|e| e.into_inner());
        let Some(i) = all.iter().position(|e| e.id == id) else {
            return;
        };
        let e = all.remove(i);
        drop(all);
        e.on.store(false, Ordering::Relaxed);
        self.serial.fetch_add(1, Ordering::Relaxed);
        self.write_list();
        if let (Some(dir), None) = (&self.dir, &e.folder) {
            let _ = std::fs::remove_dir_all(dir.join(&e.id));
        }
        if let Some(p) = &e.keep_in {
            let _ = std::fs::remove_file(p);
        }
    }

    pub fn switch(&self, id: &str, on: bool) {
        if let Some(e) = self.list().iter().find(|e| e.id == id) {
            e.on.store(on, Ordering::Relaxed);
            e.write();
            self.serial.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn save(&self) {
        self.list().iter().for_each(|e| e.save_now());
    }

    /// What becomes of a request, whatever the extensions think of it.
    pub fn judge(&self, q: &Question) -> Verdict {
        let mut all = Verdict::default();
        if !matches!(q.url.scheme(), "http" | "https" | "ws" | "wss") {
            return all;
        }
        // Not what extensions do themselves.
        if q.by.is_some_and(|b| matches!(b.scheme(), SCHEME | "coggg")) {
            return all;
        }
        for e in self.active() {
            let Some(v) = e.judge(q) else { continue };
            all.block |= v.block;
            all.go = all.go.or(v.go);
            for (a, v) in all.headers.iter_mut().zip(v.headers) {
                a.extend(v);
            }
        }
        all
    }

    /// One of an extension's files, for whoever asks: its kind and what is
    /// in it.
    pub fn file(&self, u: &Url, from: Option<&Url>) -> Option<(&'static str, Vec<u8>)> {
        let e = self.get(u.host_str()?)?;
        let path = percent_decode(u.path());
        if !e.may_have(&path, from) {
            return None;
        }
        Some((kind_of(&path), e.file(&path)?))
    }
}

fn percent_decode(p: &str) -> String {
    let b = p.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| p.get(i + 1..i + 3)).flatten();
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(files: &[(&str, &str)]) -> Vec<u8> {
        let all: Vec<(&str, &[u8])> = files.iter().map(|f| (f.0, f.1.as_bytes())).collect();
        zip::tests::zip(&all)
    }

    const PLAIN: &str = r#"{ "manifest_version": 3, "name": "__MSG_title__", "version": "1.2", "default_locale": "de",
        "permissions": ["storage", "declarativeNetRequest"], "host_permissions": ["https://*.site.test/*"],
        "optional_permissions": ["tabs"],
        "content_scripts": [{ "matches": ["*://*.site.test/*"], "exclude_matches": ["*://not.site.test/*"], "js": ["a.js"], "run_at": "document_start" }],
        "declarative_net_request": { "rule_resources": [{ "id": "main", "enabled": true, "path": "rules.json" }] },
        "web_accessible_resources": [{ "resources": ["img/*.png"], "matches": ["https://site.test/*"] }],
        "icons": { "16": "s.png", "48": "m.png", "128": "l.png" } }"#;
    const RULES: &str = r#"[{ "id": 1, "action": { "type": "block" }, "condition": { "urlFilter": "||ads.test^" } }]"#;

    fn plain() -> Vec<u8> {
        some(&[
            ("manifest.json", PLAIN),
            (
                "_locales/de/messages.json",
                r#"{ "title": { "message": "Titel" }, "hello": { "message": "Hallo $WHO$, $1 $$", "placeholders": { "who": { "content": "$2" } } } }"#,
            ),
            ("rules.json", RULES),
            ("a.js", "1"),
            ("img/x.png", "png"),
        ])
    }

    #[test]
    fn a_package_says_what_it_is_for() {
        let all = Extensions::open(None);
        let e = all.add_package(&plain()).unwrap();
        assert_eq!((&*e.name, e.id.len(), all.list().len()), ("Titel", 32, 1));
        let u = |t: &str| Url::parse(t).unwrap();
        assert_eq!(e.content_for(&u("http://a.site.test/x"), false).len(), 1);
        assert_eq!(e.content_for(&u("http://a.site.test/x"), true).len(), 0);
        assert_eq!(e.content_for(&u("http://not.site.test/x"), false).len(), 0);
        assert!(e.may("storage") && !e.may("tabs"));
        e.allow("tabs", true);
        e.allow("cookies", true);
        assert!(e.may("tabs") && !e.may("cookies"));
        assert!(e.may_use(&u("https://a.site.test/")) && !e.may_use(&u("http://a.site.test/")));
        assert_eq!(e.picture(32.0).unwrap(), "m.png");
        let hello = message(e.messages(), "HELLO", &["x".into(), "y".into()]);
        assert_eq!(hello.unwrap(), "Hallo y, x $");
        let png = u(&format!("{}img/x.png", e.base()));
        assert!(all.file(&png, Some(&u("https://site.test/"))).is_some());
        assert!(all.file(&png, Some(&u("https://other.test/"))).is_none());
        let js = u(&format!("{}a.js", e.base()));
        assert!(all.file(&js, Some(&u("https://site.test/"))).is_none());
        assert_eq!(all.file(&js, None).unwrap().0, "text/javascript");
    }

    #[test]
    fn requests_are_judged_and_rules_changed() {
        let all = Extensions::open(None);
        let e = all.add_package(&plain()).unwrap();
        let page = Url::parse("https://page.test/").unwrap();
        let ask = |u: &str| {
            let url = Url::parse(u).unwrap();
            let q = Question {
                url: &url,
                kind: "image",
                method: "GET",
                by: Some(&page),
            };
            all.judge(&q)
        };
        assert!(ask("https://ads.test/x").block);
        e.set_rulesets(&[], &["main".into()]).unwrap();
        assert!(!ask("https://ads.test/x").block);
        let rule = Json::parse(
            r#"{ "id": 7, "action": { "type": "block" }, "condition": { "urlFilter": "/b/" } }"#,
        )
        .unwrap();
        e.change_rules(false, std::slice::from_ref(&rule), &[])
            .unwrap();
        assert!(e.change_rules(false, &[rule], &[]).is_err());
        assert!(ask("https://x.test/b/").block);
        all.switch(&e.id, false);
        assert!(!ask("https://x.test/b/").block);
    }

    #[test]
    fn it_is_still_there_the_next_time() {
        let dir = std::env::temp_dir().join(format!("coggg-ext-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let id = {
            let all = Extensions::open(Some(dir.clone()));
            let e = all.add_package(&plain()).unwrap();
            e.keep(
                0,
                vec![("k".into(), Some("[1]".into())), ("gone".into(), None)],
            )
            .unwrap();
            e.keep(2, vec![("now".into(), Some("1".into()))]).unwrap();
            all.save();
            e.id.clone()
        };
        let all = Extensions::open(Some(dir.clone()));
        let e = all.get(&id).unwrap();
        assert_eq!(e.store(0, |s| s.get("k").cloned()).unwrap(), "[1]");
        assert!(e.store(2, |s| s.is_empty()) && guard(&e.news).is_none());
        all.remove(&id);
        assert!(Extensions::open(Some(dir.clone())).list().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_is_wrong_is_said() {
        let all = Extensions::open(None);
        let why = |t: &str| all.add_package(&some(&[("manifest.json", t)])).unwrap_err();
        assert!(why("{").contains("manifest.json"));
        assert!(why(r#"{"manifest_version":2,"name":"x","version":"1"}"#).contains("older"));
        assert!(why(r#"{"manifest_version":3}"#).contains("name"));
        assert!(all.add_package(b"nothing").is_err());
        assert!(all.add("/nowhere/at/all").is_err());
    }
}
