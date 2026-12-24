//! Extensions at work (3.3): who of them is running where, what they say to
//! each other, and what they ask of the browser. What needs the window goes
//! to it by mail; the rest is done here, on whichever thread asks.

use crate::crew::{Plan, Role, WorkerHold};
use crate::mail::{Address, Mailbox, What};
use cognet_browser::extensions::{Extension, Json, Pattern, STORES};
use cognet_browser::net::Seed;
use cognet_browser::{profile, Fetcher};
use cognet_script::{Ask, Datum};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use url::Url;

const NOBODY: &str = "Could not establish connection. Receiving end does not exist.";
/// Most things kept for a background script that is still starting.
const MOST_QUEUED: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Beside a page.
    Content,
    /// A page of the extension itself.
    Page,
    /// Its service worker.
    Behind,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Content => "content",
            Kind::Page => "page",
            Kind::Behind => "background",
        }
    }
}

/// Some scripts of an extension.
pub struct Side {
    pub all: Arc<Manager>,
    pub ext: Arc<Extension>,
    pub kind: Kind,
    /// What their page is, in the words extensions have for it.
    pub shown: &'static str,
    /// The tab they are in, and the frame there: 0 for the page itself.
    pub tab: Option<u64>,
    pub frame: u64,
    pub url: String,
}

struct Context {
    home: Address,
    /// The number under which it hears of things.
    hub: u64,
    side: Arc<Side>,
    listens: HashSet<String>,
}

/// A message that waits for an answer.
struct Pending {
    home: Address,
    id: u64,
    /// Who hasn't said yet whether there will be one.
    on: Vec<Address>,
    /// How many are still starting.
    starting: usize,
    seen: bool,
    later: Vec<Address>,
}

/// A port between scripts: who opened it, and who else has it.
struct Line {
    ext: String,
    from: (Address, u64),
    to: Vec<(Address, u64)>,
    /// The background script gets it once it runs.
    starting: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub id: u64,
    pub window: u64,
    pub url: String,
    pub title: String,
    pub active: bool,
    pub loading: bool,
    pub size: (f32, f32),
}

type Queued = (&'static str, Vec<Datum>);

#[derive(Default)]
struct Behind {
    hold: Option<WorkerHold>,
    /// It runs, and what is kept for it until it does.
    ready: bool,
    queue: Vec<Queued>,
    /// What it has listened to, ever: it is started for that.
    wakes: HashSet<String>,
    ran: bool,
}

#[derive(Clone, Debug)]
pub struct MenuItem {
    pub ext: String,
    pub id: Json,
    pub says: Json,
}

#[derive(Clone, Debug, PartialEq)]
struct Alarm {
    ext: String,
    name: String,
    /// Milliseconds since 1970, and minutes between.
    due: f64,
    every: Option<f64>,
}

#[derive(Default)]
struct Inside {
    contexts: Vec<Context>,
    pending: HashMap<u64, Pending>,
    lines: HashMap<u64, Line>,
    tabs: Vec<Tab>,
    behind: HashMap<String, Behind>,
    menus: Vec<MenuItem>,
    /// Of the buttons: by extension, tab (or none for all) and name.
    actions: HashMap<(String, Option<u64>, String), Json>,
    alarms: Vec<Alarm>,
    ticking: bool,
    /// Tabs an extension may use since the user clicked its button there.
    granted: HashSet<(String, u64)>,
    known: HashMap<String, Weak<Extension>>,
    /// Stores an extension has opened to its scripts in pages, or shut.
    opened: HashMap<(String, usize), bool>,
}

impl Inside {
    /// Whether scripts in pages may use a store: not the one of the
    /// session, if nothing else was said.
    fn open_to_pages(&self, ext: &str, store: usize) -> bool {
        let said = self.opened.get(&(ext.to_string(), store));
        said.copied().unwrap_or(store < 2)
    }
}

/// Who gets the answer to a wish, when not its scripts.
pub type WishAnswer = Box<dyn FnOnce(Result<Json, String>) + Send>;

/// Something that only the window can do.
pub struct Wish {
    pub side: Arc<Side>,
    pub what: String,
    pub args: Json,
    home: Address,
    id: u64,
    all: Arc<Manager>,
    /// Who gets the answer instead (in a room: the window).
    then: Option<WishAnswer>,
}

impl std::fmt::Debug for Wish {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Wish({} {})", self.what, self.args)
    }
}

impl Wish {
    pub fn answer(self, r: Result<Json, String>) {
        match self.then {
            Some(then) => then(r),
            None => reply(&self.home, self.id, r),
        }
    }

    /// A wish the window hands to a room, answered by `then`.
    pub fn far(side: Arc<Side>, what: String, args: Json, then: WishAnswer) -> Wish {
        Wish {
            all: side.all.clone(),
            side,
            what,
            args,
            home: Address {
                mail: Arc::new(Mailbox::default()),
                page: 0,
            },
            id: 0,
            then: Some(then),
        }
    }

    pub fn arg(&self, i: usize) -> &Json {
        self.args.list().get(i).unwrap_or(&Json::Null)
    }

    /// The tab a call names, or else the one in front.
    pub fn tab(&self, i: usize) -> Result<u64, String> {
        match self.arg(i).number() {
            Some(n) => {
                let known = guard(&self.all.inside)
                    .tabs
                    .iter()
                    .any(|t| t.id as f64 == n);
                known
                    .then_some(n as u64)
                    .ok_or(format!("No tab with id: {n}."))
            }
            None => self.all.front().ok_or("there is no tab".into()),
        }
    }
}

/// In a room, what the extensions' scripts in its pages ask, and what
/// their menus are used for, goes to the window: their background scripts
/// and what they keep are there.
#[derive(Debug)]
pub enum FarCall {
    Ask {
        ext: String,
        tab: u64,
        frame: u64,
        url: String,
        /// The page of the room the scripts are in.
        page: u64,
        what: String,
        ask: Ask,
    },
    /// The scripts of that page are gone.
    Gone {
        page: u64,
    },
    MenuClick {
        ext: String,
        tab: u64,
        info: String,
    },
}

type FarHook = Box<dyn Fn(FarCall) + Send + Sync>;
static FAR: std::sync::OnceLock<FarHook> = std::sync::OnceLock::new();

/// This process is a room: extensions' calls go to `f`.
pub fn go_far(f: FarHook) {
    let _ = FAR.set(f);
}

pub fn is_far() -> bool {
    FAR.get().is_some()
}

pub fn far(c: FarCall) {
    if let Some(f) = FAR.get() {
        f(c);
    }
}

pub struct Manager {
    seed: Seed,
    me: Weak<Manager>,
    ui: Mutex<Arc<Mailbox>>,
    inside: Mutex<Inside>,
    tick: Condvar,
    /// The button of an extension looks different now.
    pub buttons: AtomicBool,
}

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// JSON of names and values.
pub fn map<const N: usize>(all: [(&str, Json); N]) -> Json {
    Json::Map(all.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn number(n: u64) -> Json {
    Json::Number(n as f64)
}

fn text(j: &Json) -> Datum {
    Datum::Text(j.to_string())
}

/// What is asked to be written of extensions, to the terminal: what their
/// scripts write, or with "calls" what they ask for as well.
fn logged() -> Option<&'static std::ffi::OsStr> {
    static ON: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();
    ON.get_or_init(|| std::env::var_os("COGNET_EXTENSION_LOG"))
        .as_deref()
}

fn reply(home: &Address, id: u64, r: Result<Json, String>) {
    if logged().is_some_and(|v| v == "calls") {
        let r: String = format!("{r:?}").chars().take(200).collect();
        eprintln!("[answer] {id} {r}");
    }
    match r {
        Ok(Json::Null) => home.tell(id, "done", vec!["".into()]),
        Ok(v) => home.tell(id, "done", vec![text(&v)]),
        Err(e) => home.tell(id, "refused", vec![e.into()]),
    }
}

/// Milliseconds since 1970.
fn now() -> f64 {
    let t = SystemTime::now().duration_since(UNIX_EPOCH);
    t.map_or(0.0, |t| (t.as_secs_f64() * 1000.0).floor())
}

impl Manager {
    /// Let the extensions of a profile work. Word for the window goes to
    /// `ui`.
    pub fn attach(fetcher: &Fetcher, ui: &Arc<Mailbox>) -> Arc<Manager> {
        if let Some(m) = Manager::of(fetcher) {
            *guard(&m.ui) = ui.clone();
            return m;
        }
        let m = Arc::new_cyclic(|me| Manager {
            seed: fetcher.seed(),
            me: me.clone(),
            ui: Mutex::new(ui.clone()),
            inside: Default::default(),
            tick: Condvar::new(),
            buttons: AtomicBool::new(false),
        });
        let _ = fetcher.extensions().host.set(m.clone());
        m
    }

    pub fn of(fetcher: &Fetcher) -> Option<Arc<Manager>> {
        let m = fetcher.extensions().host.get()?.clone();
        m.downcast().ok()
    }

    fn fetcher(&self) -> Option<Fetcher> {
        self.seed.grow()
    }

    fn front(&self) -> Option<u64> {
        let i = guard(&self.inside);
        i.tabs.iter().find(|t| t.active).map(|t| t.id)
    }

    // ------------------------------------------------ extensions come and go

    /// Start those that are new and end those that are gone.
    pub fn look(self: &Arc<Self>) {
        if is_far() {
            // The window runs them.
            return;
        }
        let Some(f) = self.fetcher() else { return };
        let active = f.extensions().active();
        let mut gone = Vec::new();
        let mut new = Vec::new();
        {
            let mut i = guard(&self.inside);
            let is =
                |e: &Arc<Extension>, k: &Weak<Extension>| std::ptr::eq(Arc::as_ptr(e), k.as_ptr());
            i.known.retain(|id, k| {
                let still = active.iter().any(|e| e.id == *id && is(e, k));
                if !still {
                    gone.push(id.clone());
                }
                still
            });
            for e in &active {
                if !i.known.contains_key(&e.id) {
                    i.known.insert(e.id.clone(), Arc::downgrade(e));
                    new.push(e.clone());
                }
            }
            for id in &gone {
                i.behind.remove(id);
                i.menus.retain(|m| m.ext != *id);
                i.actions.retain(|k, _| k.0 != *id);
                i.alarms.retain(|a| a.ext != *id);
                let lines: Vec<u64> = i
                    .lines
                    .iter()
                    .filter(|l| l.1.ext == *id)
                    .map(|l| *l.0)
                    .collect();
                for n in lines {
                    if let Some(l) = i.lines.remove(&n) {
                        for (home, hub) in l.to.iter().chain([&l.from]) {
                            home.tell(*hub, "port-end", vec![Datum::Number(n as f64), "".into()]);
                        }
                    }
                }
            }
        }
        for e in new {
            {
                let mut i = guard(&self.inside);
                let b = i.behind.entry(e.id.clone()).or_default();
                b.wakes = e.note("wakes").texts().into_iter().collect();
                for a in e.note("alarms").list() {
                    let Some(name) = a.get("name").text() else {
                        continue;
                    };
                    i.alarms.push(Alarm {
                        ext: e.id.clone(),
                        name: name.to_string(),
                        due: a.get("scheduledTime").number().unwrap_or(0.0),
                        every: a.get("periodInMinutes").number(),
                    });
                }
            }
            let news = guard(&e.news).take();
            if e.behind.is_some() {
                let first = match news {
                    Some(n) => ("runtime.onInstalled", Json::List(vec![n])),
                    None => ("runtime.onStartup", Json::List(Vec::new())),
                };
                self.to_behind(&e, "event", vec![first.0.into(), text(&first.1)], true);
            }
        }
        self.start_ticking();
        self.buttons.store(true, Ordering::Relaxed);
    }

    /// Give a background script something, and start it for that if it
    /// doesn't run. Whether there is one that will get it.
    fn to_behind(
        self: &Arc<Self>,
        e: &Arc<Extension>,
        kind: &'static str,
        values: Vec<Datum>,
        start: bool,
    ) -> bool {
        let Some((path, module)) = &e.behind else {
            return false;
        };
        let mut i = guard(&self.inside);
        let hub = i
            .contexts
            .iter()
            .find(|c| c.side.ext.id == e.id && c.side.kind == Kind::Behind);
        let hub = hub.map(|c| (c.home.clone(), c.hub));
        let b = i.behind.entry(e.id.clone()).or_default();
        if let (Some((home, hub)), true) = (hub, b.ready) {
            home.tell(hub, kind, values);
            return true;
        }
        if b.queue.len() < MOST_QUEUED {
            b.queue.push((kind, values));
        }
        if b.hold.is_some() || !start {
            return true;
        }
        let (Some(url), Some(f)) = (e.url(path), self.fetcher()) else {
            return false;
        };
        let side = Arc::new(Side {
            all: self.clone(),
            ext: e.clone(),
            kind: Kind::Behind,
            shown: "BACKGROUND",
            tab: None,
            frame: 0,
            url: url.to_string(),
        });
        let plan = Plan {
            url: url.to_string(),
            module: *module,
            name: String::new(),
            role: Role::Extension(side),
            page: url,
            fetcher: f,
        };
        b.hold = plan.start(None, 0, false);
        b.ran = true;
        b.hold.is_some()
    }

    /// A background script has ended.
    pub fn ended(self: &Arc<Self>, e: &Arc<Extension>, why: Option<String>) {
        if let (Some(why), Some(f)) = (why, self.fetcher()) {
            let _ = f;
            self.said(e, &why);
        }
        let mut again = false;
        {
            let mut i = guard(&self.inside);
            i.contexts
                .retain(|c| c.side.kind != Kind::Behind || c.side.ext.id != e.id);
            if let Some(b) = i.behind.get_mut(&e.id) {
                b.hold = None;
                // Something came while it ended.
                again = b.ready && !b.queue.is_empty();
                b.ready = false;
                if !again {
                    b.queue.clear();
                }
            }
        }
        if again && e.is_on() {
            self.to_behind(e, "event", vec!["".into(), "[]".into()], true);
        }
    }

    /// Whether a background script has nothing to do for now.
    pub fn may_end(&self, e: &Extension) -> bool {
        let i = guard(&self.inside);
        let of = |c: &&Context| c.side.kind == Kind::Behind && c.side.ext.id == e.id;
        let Some(c) = i.contexts.iter().find(of) else {
            return true;
        };
        let here = |a: &Address| a.is(&c.home);
        !i.lines
            .values()
            .any(|l| here(&l.from.0) || l.to.iter().any(|t| here(&t.0)))
            && !i
                .pending
                .values()
                .any(|p| here(&p.home) || p.on.iter().chain(&p.later).any(here))
    }

    /// What a background script writes to its console.
    pub fn said(&self, e: &Extension, line: &str) {
        if logged().is_some() {
            eprintln!("[{}] {line}", e.name);
        }
        let mut all = e.note("log").texts();
        all.push(line.chars().take(400).collect());
        let from = all.len().saturating_sub(50);
        e.set_note(
            "log",
            Json::List(all[from..].iter().map(|t| Json::from(&**t)).collect()),
        );
    }

    /// Scripts are gone.
    pub fn moved_out(&self, home: &Address) {
        if is_far() {
            return far(FarCall::Gone { page: home.page });
        }
        let mut i = guard(&self.inside);
        let known = i.contexts.iter().any(|c| c.home.is(home));
        if !known {
            return;
        }
        i.contexts.retain(|c| !c.home.is(home));
        let mut ended = Vec::new();
        i.lines.retain(|n, l| {
            if l.from.0.is(home) {
                for (h, hub) in &l.to {
                    ended.push((h.clone(), *hub, *n));
                }
                return false;
            }
            let before = l.to.len();
            l.to.retain(|t| !t.0.is(home));
            if l.to.is_empty() && before > 0 {
                ended.push((l.from.0.clone(), l.from.1, *n));
                return false;
            }
            true
        });
        for (h, hub, n) in ended {
            h.tell(hub, "port-end", vec![Datum::Number(n as f64), "".into()]);
        }
        i.pending.retain(|_, p| {
            if p.home.is(home) {
                return false;
            }
            p.on.retain(|a| !a.is(home));
            p.later.retain(|a| !a.is(home));
            if p.on.is_empty() && p.later.is_empty() && p.starting == 0 {
                reply(&p.home, p.id, Ok(Json::Null));
                return false;
            }
            true
        });
    }

    // ------------------------------------------------------- what is said

    /// Something for a background script, or for the browser, from scripts
    /// of an extension.
    pub fn heard(self: &Arc<Self>, side: &Arc<Side>, home: &Address, what: &str, a: Ask) {
        if is_far() {
            if side.kind != Kind::Content {
                return reply(home, a.id, Err("not in a room".into()));
            }
            return far(FarCall::Ask {
                ext: side.ext.id.clone(),
                tab: side.tab.unwrap_or(0),
                frame: side.frame,
                url: side.url.clone(),
                page: home.page,
                what: what.to_string(),
                ask: a,
            });
        }
        let v = |i: usize| a.values.get(i).map_or("", |v| v.text());
        match what {
            "hello" => self.hello(side, home, a.id),
            "listen" | "unlisten" => {
                let mut i = guard(&self.inside);
                let name = v(0).to_string();
                if let Some(c) = i.contexts.iter_mut().find(|c| c.hub == a.id) {
                    if what == "listen" {
                        c.listens.insert(name.clone());
                    } else {
                        c.listens.remove(&name);
                    }
                }
                if side.kind == Kind::Behind && what == "listen" {
                    let b = i.behind.entry(side.ext.id.clone()).or_default();
                    if b.wakes.insert(name) {
                        let all = b.wakes.iter().map(|w| Json::from(&**w)).collect();
                        side.ext.set_note("wakes", Json::List(all));
                    }
                }
            }
            "answer" => self.answered(home, a.id, v(0), v(1)),
            "connect" => {
                let hub = a.values.first().map_or(0.0, |v| v.number()) as u64;
                let to = Json::parse(v(1)).unwrap_or_default();
                self.connect(side, home, a.id, hub, &to);
            }
            "port-post" | "port-end" => {
                let hub = a.values.first().map_or(0.0, |v| v.number()) as u64;
                let n = Datum::Number(a.id as f64);
                let mut i = guard(&self.inside);
                let Some(l) = i.lines.get_mut(&a.id) else {
                    return;
                };
                let from_first = l.from.1 == hub;
                let to: Vec<(Address, u64)> = if from_first {
                    l.to.clone()
                } else {
                    vec![l.from.clone()]
                };
                if what == "port-post" {
                    for (h, hub) in to {
                        h.tell(hub, "port", vec![n.clone(), v(1).into()]);
                    }
                    if from_first && l.starting {
                        let ext = l.ext.clone();
                        let b = i.behind.entry(ext).or_default();
                        b.queue.push(("port", vec![n, v(1).into()]));
                    }
                    return;
                }
                l.to.retain(|t| t.1 != hub);
                if from_first || l.to.is_empty() {
                    i.lines.remove(&a.id);
                    for (h, hub) in to {
                        h.tell(hub, "port-end", vec![n.clone(), "".into()]);
                    }
                }
            }
            _ => {
                let args = Json::parse(v(1)).unwrap_or_default();
                if logged().is_some_and(|v| v == "calls") {
                    let args: String = v(1).chars().take(300).collect();
                    eprintln!("[{}] {} {what} {args}", side.ext.name, a.id);
                }
                match self.call(side, home, a.id, what, &args) {
                    Ok(Some(r)) => reply(home, a.id, Ok(r)),
                    Ok(None) => {}
                    Err(e) => reply(home, a.id, Err(e)),
                }
            }
        }
    }

    fn hello(self: &Arc<Self>, side: &Arc<Side>, home: &Address, hub: u64) {
        let mut i = guard(&self.inside);
        i.contexts.push(Context {
            home: home.clone(),
            hub,
            side: side.clone(),
            listens: HashSet::new(),
        });
        if side.kind != Kind::Behind {
            return;
        }
        let ext = &side.ext.id;
        let b = i.behind.entry(ext.clone()).or_default();
        b.ready = true;
        // It reads these when its script has run once.
        for (kind, values) in std::mem::take(&mut b.queue) {
            home.tell(hub, kind, values);
        }
        for l in i.lines.values_mut().filter(|l| l.starting && l.ext == *ext) {
            l.starting = false;
            l.to.push((home.clone(), hub));
        }
        for p in i.pending.values_mut().filter(|p| p.starting > 0) {
            p.starting = 0;
            p.on.push(home.clone());
        }
    }

    /// Who sends a message.
    fn sender(&self, side: &Side) -> Json {
        let mut m = vec![
            ("id".to_string(), Json::from(&*side.ext.id)),
            ("url".into(), Json::from(&*side.url)),
        ];
        if let Ok(u) = Url::parse(&side.url) {
            use cognet_browser::Place;
            m.push(("origin".into(), Json::from(&*u.site_text())));
        }
        if let Some(t) = side.tab {
            let tab = {
                let i = guard(&self.inside);
                i.tabs
                    .iter()
                    .find(|x| x.id == t)
                    .map(|x| self.tab_json(&i, &side.ext, x))
            };
            if let Some(t) = tab {
                m.push(("tab".into(), t));
                m.push(("frameId".into(), number(side.frame)));
                m.push(("documentLifecycle".into(), "active".into()));
            }
        }
        Json::Map(m)
    }

    fn answered(&self, home: &Address, n: u64, how: &str, t: &str) {
        let mut i = guard(&self.inside);
        let Some(p) = i.pending.get_mut(&n) else {
            return;
        };
        if how == "value" {
            let r = if t.is_empty() {
                Json::Null
            } else {
                Json::parse(t).unwrap_or_default()
            };
            reply(&p.home, p.id, Ok(r));
            i.pending.remove(&n);
            return;
        }
        p.on.retain(|a| !a.is(home));
        match how {
            "wait" => p.later.push(home.clone()),
            "seen" => p.seen = true,
            _ => {}
        }
        if p.on.is_empty() && p.later.is_empty() && p.starting == 0 {
            let r = if p.seen {
                Ok(Json::Null)
            } else {
                Err(NOBODY.to_string())
            };
            reply(&p.home, p.id, r);
            i.pending.remove(&n);
        }
    }

    /// The scripts of an extension that hear a message or get a port: its
    /// own pages and background script, or those beside a page.
    fn receivers(
        &self,
        i: &Inside,
        me: &Address,
        ext: &str,
        tab: Option<(u64, Option<u64>)>,
        name: &str,
    ) -> Vec<(Address, u64)> {
        let fits = |c: &&Context| {
            c.side.ext.id == ext
                && !c.home.is(me)
                && c.listens.contains(name)
                && match tab {
                    Some((t, f)) => {
                        c.side.tab == Some(t)
                            && c.side.kind != Kind::Behind
                            && f.is_none_or(|f| f == c.side.frame)
                    }
                    None => c.side.kind != Kind::Content,
                }
        };
        let all = i.contexts.iter().filter(fits);
        all.map(|c| (c.home.clone(), c.hub)).collect()
    }

    fn behind_will(&self, i: &Inside, e: &Extension, name: &str) -> bool {
        e.behind.is_some()
            && i.behind.get(&e.id).is_none_or(|b| {
                !b.ready
                    && (!b.ran && b.wakes.is_empty() || b.wakes.contains(name) || b.hold.is_some())
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn message(
        self: &Arc<Self>,
        side: &Arc<Side>,
        home: &Address,
        id: u64,
        ext: &Arc<Extension>,
        tab: Option<(u64, Option<u64>)>,
        name: &'static str,
        m: &Json,
    ) -> Result<Option<Json>, String> {
        let sender = self.sender(side);
        let n = cognet_script::unique();
        let what = vec![Datum::Number(n as f64), name.into(), text(m), text(&sender)];
        let starting = {
            let mut i = guard(&self.inside);
            let to = self.receivers(&i, home, &ext.id, tab, name);
            let starting =
                tab.is_none() && side.kind != Kind::Behind && self.behind_will(&i, ext, name);
            if to.is_empty() && !starting {
                return Err(NOBODY.into());
            }
            let p = Pending {
                home: home.clone(),
                id,
                on: to.iter().map(|t| t.0.clone()).collect(),
                starting: starting as usize,
                seen: false,
                later: Vec::new(),
            };
            i.pending.insert(n, p);
            for (h, hub) in to {
                h.tell(hub, "ask", what.clone());
            }
            starting
        };
        if starting && !self.to_behind(ext, "ask", what, true) {
            guard(&self.inside).pending.remove(&n);
            return Err(NOBODY.into());
        }
        Ok(None)
    }

    fn connect(self: &Arc<Self>, side: &Arc<Side>, home: &Address, n: u64, hub: u64, to: &Json) {
        let at = |i: usize| {
            to.list()
                .get(i)
                .and_then(Json::number)
                .filter(|n| *n >= 0.0)
        };
        let tab = at(0).map(|t| (t as u64, at(1).map(|f| f as u64)));
        let name = to.list().get(2).and_then(Json::text).unwrap_or_default();
        let sender = self.sender(side);
        let what = vec![Datum::Number(n as f64), name.into(), text(&sender)];
        const HEARS: &str = "runtime.onConnect";
        let starting = {
            let mut i = guard(&self.inside);
            let all = self.receivers(&i, home, &side.ext.id, tab, HEARS);
            let starting = tab.is_none()
                && side.kind != Kind::Behind
                && self.behind_will(&i, &side.ext, HEARS);
            if all.is_empty() && !starting {
                home.tell(
                    hub,
                    "port-end",
                    vec![Datum::Number(n as f64), NOBODY.into()],
                );
                return;
            }
            for (h, hub) in &all {
                h.tell(*hub, "connect", what.clone());
            }
            i.lines.insert(
                n,
                Line {
                    ext: side.ext.id.clone(),
                    from: (home.clone(), hub),
                    to: all,
                    starting,
                },
            );
            starting
        };
        if starting {
            self.to_behind(&side.ext, "connect", what, true);
        }
    }

    /// Tell the scripts of an extension of something that happened.
    pub fn fire(self: &Arc<Self>, e: &Arc<Extension>, name: &str, args: &Json) {
        let what = vec![Datum::from(name), text(args)];
        let wake = {
            let i = guard(&self.inside);
            for c in i
                .contexts
                .iter()
                .filter(|c| c.side.ext.id == e.id && c.listens.contains(name))
            {
                c.home.tell(c.hub, "event", what.clone());
            }
            let b = i.behind.get(&e.id);
            b.is_some_and(|b| !b.ready && (b.hold.is_some() || b.wakes.contains(name)))
        };
        if wake {
            self.to_behind(e, "event", what, true);
        }
    }

    fn fire_all(self: &Arc<Self>, name: &str, args: &dyn Fn(&Inside, &Extension) -> Json) {
        let Some(f) = self.fetcher() else { return };
        for e in f.extensions().active() {
            let args = args(&guard(&self.inside), &e);
            self.fire(&e, name, &args);
        }
    }

    // ------------------------------------------------------------- tabs

    /// Whether an extension may know the address of a tab.
    fn may_see(&self, i: &Inside, e: &Extension, t: &Tab) -> bool {
        e.may("tabs")
            || i.granted.contains(&(e.id.clone(), t.id))
            || Url::parse(&t.url).is_ok_and(|u| e.may_use(&u))
    }

    /// The user clicked an extension's button or menu in a tab: it may use
    /// the page there until it is left.
    pub fn grant(&self, e: &Extension, tab: u64) {
        if e.may("activeTab") {
            guard(&self.inside).granted.insert((e.id.clone(), tab));
        }
    }

    /// The user let the extension use the tab (by its button or a menu).
    pub fn is_granted(&self, e: &Extension, tab: u64) -> bool {
        guard(&self.inside).granted.contains(&(e.id.clone(), tab))
    }

    pub fn may_use_tab(&self, e: &Extension, tab: u64, u: &Url) -> bool {
        e.may_use(u)
            || guard(&self.inside).granted.contains(&(e.id.clone(), tab))
                && matches!(u.scheme(), "http" | "https" | "file")
    }

    fn tab_json(&self, i: &Inside, e: &Extension, t: &Tab) -> Json {
        let index = i.tabs.iter().position(|x| x.id == t.id).unwrap_or(0);
        let state = if t.loading { "loading" } else { "complete" };
        let mut m = map([
            ("id", number(t.id)),
            ("index", number(index as u64)),
            ("windowId", number(1)),
            ("active", t.active.into()),
            ("highlighted", t.active.into()),
            ("selected", t.active.into()),
            ("pinned", false.into()),
            ("incognito", false.into()),
            ("discarded", false.into()),
            ("frozen", false.into()),
            ("autoDiscardable", true.into()),
            ("audible", false.into()),
            ("mutedInfo", map([("muted", false.into())])),
            ("groupId", Json::Number(-1.0)),
            ("status", state.into()),
            ("width", Json::Number(t.size.0 as f64)),
            ("height", Json::Number(t.size.1 as f64)),
            ("lastAccessed", Json::Number(now())),
        ]);
        if let (Json::Map(m), true) = (&mut m, self.may_see(i, e, t)) {
            m.push(("url".into(), Json::from(&*t.url)));
            m.push(("title".into(), Json::from(&*t.title)));
        }
        m
    }

    pub fn tab_for(&self, e: &Extension, id: u64) -> Json {
        let i = guard(&self.inside);
        let t = i.tabs.iter().find(|t| t.id == id);
        t.map_or(Json::Null, |t| self.tab_json(&i, e, t))
    }

    /// The tabs there are now; those that listen are told what is new.
    pub fn tabs_are(self: &Arc<Self>, new: Vec<Tab>) {
        if is_far() {
            return;
        }
        let old = {
            let mut i = guard(&self.inside);
            if i.tabs == new {
                return;
            }
            let old = std::mem::replace(&mut i.tabs, new.clone());
            // Another page: what the user allowed was for the one before.
            for t in &old {
                let same = new
                    .iter()
                    .any(|n| n.id == t.id && origin(&n.url) == origin(&t.url));
                if !same {
                    i.granted.retain(|g| g.1 != t.id);
                    i.actions.retain(|k, _| k.1 != Some(t.id));
                }
            }
            old
        };
        self.buttons.store(true, Ordering::Relaxed);
        for t in &old {
            if !new.iter().any(|n| n.id == t.id) {
                let info = map([("windowId", number(1)), ("isWindowClosing", false.into())]);
                let args = Json::List(vec![number(t.id), info]);
                self.fire_all("tabs.onRemoved", &|_, _| args.clone());
            }
        }
        for t in &new {
            let was = old.iter().find(|o| o.id == t.id);
            let Some(was) = was else {
                self.fire_all("tabs.onCreated", &|i, e| {
                    Json::List(vec![self.tab_json(i, e, t)])
                });
                continue;
            };
            let mut news = Vec::new();
            if was.loading != t.loading || was.url != t.url {
                let state = if t.loading { "loading" } else { "complete" };
                news.push(("status", Json::from(state), false));
            }
            if was.url != t.url {
                news.push(("url", Json::from(&*t.url), true));
            }
            if was.title != t.title {
                news.push(("title", Json::from(&*t.title), true));
            }
            if !news.is_empty() {
                self.fire_all("tabs.onUpdated", &|i, e| {
                    let see = self.may_see(i, e, t);
                    let all = news.iter().filter(|n| see || !n.2);
                    let all = all.map(|n| (n.0.to_string(), n.1.clone())).collect();
                    Json::List(vec![number(t.id), Json::Map(all), self.tab_json(i, e, t)])
                });
            }
        }
        let front = |l: &[Tab]| l.iter().find(|t| t.active).map(|t| t.id);
        if let (now, Some(id)) = (front(&new), front(&new)) {
            if now != front(&old) {
                let info = map([("tabId", number(id)), ("windowId", number(1))]);
                self.fire_all("tabs.onActivated", &|_, _| Json::List(vec![info.clone()]));
            }
        }
    }

    /// A page came to a frame of a tab.
    pub fn navigated(self: &Arc<Self>, stage: &str, tab: u64, frame: u64, url: &str) {
        if is_far() {
            return;
        }
        let info = map([
            ("tabId", number(tab)),
            ("frameId", number(frame)),
            (
                "parentFrameId",
                if frame == 0 {
                    Json::Number(-1.0)
                } else {
                    number(0)
                },
            ),
            ("url", url.into()),
            ("timeStamp", Json::Number(now())),
            ("processId", number(1)),
            (
                "frameType",
                if frame == 0 {
                    "outermost_frame"
                } else {
                    "sub_frame"
                }
                .into(),
            ),
            ("documentLifecycle", "active".into()),
            ("transitionType", "link".into()),
            ("transitionQualifiers", Json::List(Vec::new())),
        ]);
        self.fire_all(&format!("webNavigation.{stage}"), &|_, _| {
            Json::List(vec![info.clone()])
        });
    }

    // ------------------------------------------------ buttons and menus

    /// What a button's property is in a tab.
    pub fn action(&self, e: &Extension, tab: Option<u64>, name: &str) -> Json {
        let i = guard(&self.inside);
        let get = |t: Option<u64>| i.actions.get(&(e.id.clone(), t, name.to_string()));
        if let Some(v) = tab.and_then(|t| get(Some(t))).or_else(|| get(None)) {
            return v.clone();
        }
        match name {
            "Title" => match e.manifest.at(&["action", "default_title"]).text() {
                Some(t) => t.into(),
                None => Json::from(&*e.name),
            },
            "Popup" => e.manifest.at(&["action", "default_popup"]).clone(),
            "SideOpens" => e.note("side-opens"),
            _ => Json::Null,
        }
    }

    /// The menu items extensions have for what was clicked: `kinds` are the
    /// words for it, such as `link`.
    /// In a room: the menu entries extensions made, as the window has them.
    pub fn set_far_menus(&self, menus: Vec<MenuItem>) {
        guard(&self.inside).menus = menus;
    }

    /// The menu entries extensions made.
    pub fn menu_items(&self) -> Vec<MenuItem> {
        guard(&self.inside).menus.clone()
    }

    pub fn menus(&self, kinds: &[&str], page: &Url) -> Vec<(Arc<Extension>, MenuItem)> {
        let Some(f) = self.fetcher() else {
            return Vec::new();
        };
        let active = f.extensions().active();
        let i = guard(&self.inside);
        let mut all = Vec::new();
        for m in &i.menus {
            let Some(e) = active.iter().find(|e| e.id == m.ext) else {
                continue;
            };
            let mut on = m.says.get("contexts").texts();
            on.extend(m.says.get("contexts").text().map(str::to_string));
            if on.is_empty() {
                on.push("page".into());
            }
            let there = on
                .iter()
                .any(|c| c == "all" && !kinds.contains(&"action") || kinds.contains(&c.as_str()));
            let pages = m.says.get("documentUrlPatterns").texts();
            let here = pages.is_empty()
                || pages
                    .iter()
                    .any(|p| Pattern::parse(p).is_ok_and(|p| p.fits(page)));
            let shown = m.says.get("visible").flag() != Some(false)
                && m.says.get("type").text() != Some("separator");
            if there && here && shown {
                all.push((e.clone(), m.clone()));
            }
        }
        all
    }

    // ------------------------------------------------------------- alarms

    fn keep_alarms(&self, i: &Inside, e: &Extension) {
        let all = i.alarms.iter().filter(|a| a.ext == e.id);
        e.set_note("alarms", Json::List(all.map(alarm_json).collect()));
    }

    /// Have somebody look after the alarms.
    fn start_ticking(self: &Arc<Self>) {
        let mut i = guard(&self.inside);
        if i.ticking || i.alarms.is_empty() {
            self.tick.notify_all();
            return;
        }
        i.ticking = true;
        let me = self.me.clone();
        let run = move || loop {
            let Some(m) = me.upgrade() else { return };
            let mut due = Vec::new();
            {
                let mut i = guard(&m.inside);
                let t = now();
                for a in i.alarms.iter_mut().filter(|a| a.due <= t) {
                    due.push(a.clone());
                    if let Some(every) = a.every {
                        a.due = (a.due + every * 60_000.0).max(t + 1.0);
                    }
                }
                i.alarms.retain(|a| a.due > t);
                if i.alarms.is_empty() && due.is_empty() {
                    i.ticking = false;
                    return;
                }
                if due.is_empty() {
                    let next = i.alarms.iter().map(|a| a.due - t).fold(5000.0, f64::min);
                    let next = Duration::from_millis(next.max(1.0) as u64);
                    // Not longer than the browser may last.
                    drop(m.tick.wait_timeout(i, next));
                    continue;
                }
            }
            let Some(f) = m.fetcher() else { return };
            for a in due {
                if let Some(e) = f.extensions().get(&a.ext) {
                    m.keep_alarms(&guard(&m.inside), &e);
                    m.fire(&e, "alarms.onAlarm", &Json::List(vec![alarm_json(&a)]));
                }
            }
        };
        let _ = std::thread::Builder::new().name("alarms".into()).spawn(run);
    }

    // ----------------------------------------------------- what is asked for

    /// Do what a script of an extension asks for. `None`: the answer comes
    /// later.
    fn call(
        self: &Arc<Self>,
        side: &Arc<Side>,
        home: &Address,
        id: u64,
        what: &str,
        args: &Json,
    ) -> Result<Option<Json>, String> {
        let e = &side.ext;
        let arg = |i: usize| args.list().get(i).unwrap_or(&Json::Null);
        let f = self.fetcher().ok_or("the browser is closing")?;
        let inside = side.kind != Kind::Content;
        if let Some(what) = what.strip_prefix("store-") {
            let n = STORES.iter().position(|s| arg(0).text() == Some(s));
            let n = n.ok_or("there is no such store")?;
            if !inside && !guard(&self.inside).open_to_pages(&e.id, n) {
                return Err("Access to storage is not allowed from this context.".into());
            }
            if what == "level" {
                if !inside {
                    return Err("only the extension's own pages may say that".into());
                }
                let open = arg(1).text() == Some("TRUSTED_AND_UNTRUSTED_CONTEXTS");
                guard(&self.inside).opened.insert((e.id.clone(), n), open);
                return Ok(Some(Json::Null));
            }
            return self.store(e, n, what, arg(1)).map(Some);
        }
        match what {
            "message" => {
                let other = arg(0).text().filter(|t| !t.is_empty());
                if let Some(o) = other {
                    let o = f.extensions().get(o).ok_or(NOBODY)?;
                    return self.message(
                        side,
                        home,
                        id,
                        &o,
                        None,
                        "runtime.onMessageExternal",
                        arg(1),
                    );
                }
                return self.message(side, home, id, e, None, "runtime.onMessage", arg(1));
            }
            _ if !inside => return Err("content scripts can't do that".into()),
            "tab-message" => {
                let tab = arg(0).number().ok_or("it needs a tab")? as u64;
                let frame = arg(1).number().filter(|f| *f >= 0.0).map(|f| f as u64);
                return self.message(
                    side,
                    home,
                    id,
                    e,
                    Some((tab, frame)),
                    "runtime.onMessage",
                    arg(2),
                );
            }
            _ => {}
        }
        let i = || guard(&self.inside);
        Ok(Some(match what {
            "tabs-query" => {
                let i = i();
                let q = arg(0);
                let fits = |t: &&Tab| {
                    let flag = |k: &str, is: bool| q.get(k).flag().is_none_or(|f| f == is);
                    let (index, see) = (
                        i.tabs.iter().position(|x| x.id == t.id),
                        self.may_see(&i, e, t),
                    );
                    let urls = match q.get("url") {
                        Json::Text(t) => vec![t.clone()],
                        l => l.texts(),
                    };
                    let u = Url::parse(&t.url).ok();
                    let url = urls.is_empty()
                        || see
                            && u.is_some_and(|u| {
                                urls.iter()
                                    .any(|p| Pattern::parse(p).is_ok_and(|p| p.fits(&u)))
                            });
                    let title = q.get("title").text().is_none_or(|p| {
                        see && cognet_browser::extensions::pattern::glob(
                            p.as_bytes(),
                            t.title.as_bytes(),
                            true,
                        )
                    });
                    flag("active", t.active)
                        && flag("highlighted", t.active)
                        && flag("pinned", false)
                        && flag("audible", false)
                        && flag("currentWindow", true)
                        && flag("lastFocusedWindow", true)
                        && q.get("windowId")
                            .number()
                            .is_none_or(|w| w == 1.0 || w == -2.0)
                        && q.get("index")
                            .number()
                            .is_none_or(|n| index == Some(n as usize))
                        && q.get("status")
                            .text()
                            .is_none_or(|s| (s == "loading") == t.loading)
                        && url
                        && title
                };
                Json::List(
                    i.tabs
                        .iter()
                        .filter(fits)
                        .map(|t| self.tab_json(&i, e, t))
                        .collect(),
                )
            }
            "tabs-get" => match arg(0).number().map(|n| self.tab_for(e, n as u64)) {
                Some(t) if !t.is_null() => t,
                _ => return Err(format!("No tab with id: {}.", arg(0))),
            },
            "tabs-current" => side.tab.map_or(Json::Null, |t| self.tab_for(e, t)),
            "window" | "windows" => {
                let i = i();
                let populate = arg(if what == "window" { 1 } else { 0 })
                    .get("populate")
                    .flag()
                    .or(arg(0).get("populate").flag());
                let mut w = vec![
                    ("id".to_string(), number(1)),
                    ("focused".into(), true.into()),
                    ("top".into(), number(0)),
                    ("left".into(), number(0)),
                    (
                        "width".into(),
                        Json::Number(i.tabs.first().map_or(1200.0, |t| t.size.0 as f64)),
                    ),
                    (
                        "height".into(),
                        Json::Number(i.tabs.first().map_or(800.0, |t| t.size.1 as f64)),
                    ),
                    ("incognito".into(), false.into()),
                    ("type".into(), "normal".into()),
                    ("state".into(), "normal".into()),
                    ("alwaysOnTop".into(), false.into()),
                ];
                if populate == Some(true) {
                    w.push((
                        "tabs".into(),
                        Json::List(i.tabs.iter().map(|t| self.tab_json(&i, e, t)).collect()),
                    ));
                }
                if what == "windows" {
                    Json::List(vec![Json::Map(w)])
                } else {
                    Json::Map(w)
                }
            }
            "contexts" => {
                let i = i();
                let of = i
                    .contexts
                    .iter()
                    .filter(|c| c.side.ext.id == e.id && c.side.kind != Kind::Content);
                let of = of.map(|c| {
                    map([
                        ("contextType", c.side.shown.into()),
                        ("contextId", Json::from(&*c.hub.to_string())),
                        ("documentUrl", Json::from(&*c.side.url)),
                        ("tabId", c.side.tab.map_or(Json::Number(-1.0), number)),
                        ("windowId", number(1)),
                        ("frameId", number(c.side.frame)),
                        ("incognito", false.into()),
                    ])
                });
                let wanted = arg(0).get("contextTypes").texts();
                let all = of.filter(|c| {
                    wanted.is_empty()
                        || wanted
                            .iter()
                            .any(|w| c.get("contextType").text() == Some(w))
                });
                Json::List(all.collect())
            }
            "frame" | "frames" => {
                let tab = arg(0).get("tabId").number().unwrap_or(-1.0) as u64;
                let i = i();
                let t = i
                    .tabs
                    .iter()
                    .find(|t| t.id == tab)
                    .ok_or("there is no such tab")?;
                let top = map([
                    ("frameId", number(0)),
                    ("parentFrameId", Json::Number(-1.0)),
                    ("url", Json::from(&*t.url)),
                    ("errorOccurred", false.into()),
                    ("processId", number(1)),
                ]);
                if what == "frame" {
                    top
                } else {
                    Json::List(vec![top])
                }
            }
            "scripts-add" => {
                let mut all = e.made_scripts();
                for s in arg(0).list() {
                    let id = s.get("id").text().ok_or("a script needs an id")?;
                    if all.iter().any(|a| a.get("id").text() == Some(id)) {
                        return Err(format!("Duplicate script ID '{id}'"));
                    }
                    all.push(s.clone());
                }
                e.set_made_scripts(all)?;
                Json::Null
            }
            "scripts-get" | "scripts-remove" | "scripts-update" => {
                let ids = arg(0).get("ids").texts();
                let all = e.made_scripts();
                let is = |s: &Json| {
                    (ids.is_empty() && what != "scripts-update")
                        || ids.iter().any(|i| s.get("id").text() == Some(i))
                };
                match what {
                    "scripts-get" => Json::List(all.into_iter().filter(is).collect()),
                    "scripts-remove" => {
                        e.set_made_scripts(all.into_iter().filter(|s| !is(s)).collect())?;
                        Json::Null
                    }
                    _ => {
                        let mut all = all;
                        for new in arg(0).list() {
                            let old = all.iter_mut().find(|a| a.get("id") == new.get("id"));
                            let Json::Map(old) = old.ok_or("there is no such script")? else {
                                continue;
                            };
                            for (k, v) in new.map() {
                                old.retain(|o| o.0 != *k);
                                old.push((k.clone(), v.clone()));
                            }
                        }
                        e.set_made_scripts(all)?;
                        Json::Null
                    }
                }
            }
            "action-set" => {
                let (name, o) = (arg(0).text().unwrap_or_default(), arg(1));
                let tab = o.get("tabId").number().map(|t| t as u64);
                let v = match name {
                    "BadgeText"
                    | "BadgeBackgroundColor"
                    | "BadgeTextColor"
                    | "Title"
                    | "Popup"
                    | "Off"
                    | "Icon" => match name {
                        "BadgeText" => o.get("text"),
                        "Title" => o.get("title"),
                        "Popup" => o.get("popup"),
                        "Off" => o.get("off"),
                        "Icon" => o.get("path"),
                        _ => o.get("color"),
                    },
                    _ => return Err("there is no such thing".into()),
                };
                let key = (e.id.clone(), tab, name.to_string());
                if v.is_null() {
                    i().actions.remove(&key);
                } else {
                    i().actions.insert(key, v.clone());
                }
                self.buttons.store(true, Ordering::Relaxed);
                guard(&self.ui).nudge_window();
                Json::Null
            }
            "side-set" => {
                let o = arg(0);
                let tab = o.get("tabId").number().map(|t| t as u64);
                let key = (e.id.clone(), tab, "Side".to_string());
                let mut i = i();
                let was = i.actions.get(&key).cloned().unwrap_or_default();
                let or = |k: &str| match o.get(k) {
                    Json::Null => was.get(k).clone(),
                    v => v.clone(),
                };
                let new = map([("path", or("path")), ("enabled", or("enabled"))]);
                i.actions.insert(key, new);
                Json::Null
            }
            "side-get" => {
                let tab = arg(0).get("tabId").number().map(|t| t as u64);
                let o = self.action(e, tab, "Side");
                let path = match o.get("path") {
                    Json::Null => e.manifest.at(&["side_panel", "default_path"]).clone(),
                    p => p.clone(),
                };
                let on = o.get("enabled").flag() != Some(false);
                map([("path", path), ("enabled", on.into())])
            }
            "side-behave" => {
                if let Some(on) = arg(0).get("openPanelOnActionClick").flag() {
                    e.set_note("side-opens", on.into());
                }
                let on = e.note("side-opens").flag() == Some(true);
                map([("openPanelOnActionClick", on.into())])
            }
            "action-get" => {
                let name = arg(0).text().unwrap_or_default();
                let tab = arg(1).get("tabId").number().map(|t| t as u64);
                if name == "On" {
                    return Ok(Some(
                        (self.action(e, tab, "Off").flag() != Some(true)).into(),
                    ));
                }
                match self.action(e, tab, name) {
                    Json::Null => arg(2).clone(),
                    v if name == "Popup" && v.text().is_some_and(|t| !t.is_empty()) => {
                        let u = e.url(v.text().unwrap_or_default());
                        u.map_or(Json::Null, |u| Json::from(u.as_str()))
                    }
                    v => v,
                }
            }
            "alarm-add" => {
                let (name, o) = (arg(0).text().unwrap_or_default(), arg(1));
                let minutes = |k: &str| o.get(k).number().map(|m| m.max(0.5));
                let (delay, every) = (minutes("delayInMinutes"), minutes("periodInMinutes"));
                let due = match (o.get("when").number(), delay.or(every)) {
                    (Some(w), _) => w,
                    (None, Some(m)) => now() + m * 60_000.0,
                    _ => return Err("an alarm needs a time".into()),
                };
                {
                    let mut i = i();
                    i.alarms.retain(|a| a.ext != e.id || a.name != name);
                    if i.alarms.iter().filter(|a| a.ext == e.id).count() >= 500 {
                        return Err("these are too many alarms".into());
                    }
                    i.alarms.push(Alarm {
                        ext: e.id.clone(),
                        name: name.into(),
                        due,
                        every,
                    });
                    self.keep_alarms(&i, e);
                }
                self.start_ticking();
                Json::Null
            }
            "alarm-get" => {
                let i = i();
                let a = i
                    .alarms
                    .iter()
                    .find(|a| a.ext == e.id && Some(&*a.name) == arg(0).text());
                a.map_or(Json::Null, alarm_json)
            }
            "alarm-all" => Json::List(
                i().alarms
                    .iter()
                    .filter(|a| a.ext == e.id)
                    .map(alarm_json)
                    .collect(),
            ),
            "alarm-remove" => {
                let mut i = i();
                let before = i.alarms.len();
                i.alarms
                    .retain(|a| a.ext != e.id || arg(0).text().is_some_and(|n| n != a.name));
                self.keep_alarms(&i, e);
                (i.alarms.len() < before).into()
            }
            "menu-add" => {
                let mut i = i();
                let id = arg(0).get("id").clone();
                if i.menus.iter().any(|m| m.ext == e.id && m.id == id) {
                    return Err(format!(
                        "Cannot create item with duplicate id {}",
                        id.text().unwrap_or("")
                    ));
                }
                i.menus.push(MenuItem {
                    ext: e.id.clone(),
                    id,
                    says: arg(0).clone(),
                });
                Json::Null
            }
            "menu-update" => {
                let mut i = i();
                let m = i
                    .menus
                    .iter_mut()
                    .find(|m| m.ext == e.id && m.id == *arg(0));
                let m = m.ok_or("there is no such menu item")?;
                if let Json::Map(old) = &mut m.says {
                    for (k, v) in arg(1).map() {
                        old.retain(|o| o.0 != *k);
                        old.push((k.clone(), v.clone()));
                    }
                }
                Json::Null
            }
            "menu-remove" => {
                i().menus
                    .retain(|m| m.ext != e.id || !arg(0).is_null() && m.id != *arg(0));
                Json::Null
            }
            "rules-change" => {
                e.change_rules(arg(0).flag() == Some(true), arg(1).list(), arg(2).list())?;
                Json::Null
            }
            "rules-get" => {
                let mut all = e.made_rules(arg(0).flag() == Some(true));
                if !arg(1).is_null() {
                    all.retain(|r| arg(1).list().contains(r.get("id")));
                }
                Json::List(all)
            }
            "rulesets-change" => {
                e.set_rulesets(&arg(0).texts(), &arg(1).texts())?;
                Json::Null
            }
            "rulesets-get" => Json::List(e.rulesets().iter().map(|t| Json::from(&**t)).collect()),
            "may" => {
                let has = |p: &String| e.has(p);
                (arg(0).get("permissions").texts().iter().all(has)
                    && arg(0).get("origins").texts().iter().all(has))
                .into()
            }
            "may-all" => {
                let (now, _, sites) = e.permissions();
                let texts =
                    |v: Vec<String>| Json::List(v.iter().map(|t| Json::from(&**t)).collect());
                let (o, p): (Vec<String>, Vec<String>) =
                    now.into_iter().partition(|p| Pattern::parse(p).is_ok());
                map([
                    ("permissions", texts(p)),
                    ("origins", texts([sites, o].concat())),
                ])
            }
            "may-not" => {
                let all = [
                    arg(0).get("permissions").texts(),
                    arg(0).get("origins").texts(),
                ]
                .concat();
                all.iter().for_each(|p| e.allow(p, false));
                self.fire(
                    e,
                    "permissions.onRemoved",
                    &Json::List(vec![arg(0).clone()]),
                );
                true.into()
            }
            "cookies" | "cookie-get" | "cookie-set" | "cookie-remove" => {
                self.cookies(&f, e, what, arg(0))?
            }
            "history" => {
                let q = arg(0).get("text").text().unwrap_or_default().to_lowercase();
                let most = arg(0).get("maxResults").number().unwrap_or(100.0) as usize;
                let p = f.profile();
                let has = |t: &str| q.split_whitespace().all(|w| t.to_lowercase().contains(w));
                let all = p
                    .recent(10_000)
                    .into_iter()
                    .filter(|v| has(&format!("{} {}", v.url, v.title)));
                let one = |(n, v): (usize, &profile::Visit)| {
                    map([
                        ("id", number(n as u64)),
                        ("url", Json::from(&*v.url)),
                        ("title", Json::from(&*v.title)),
                        ("lastVisitTime", Json::Number(v.time as f64 * 1000.0)),
                        ("visitCount", number(1)),
                        ("typedCount", number(0)),
                    ])
                };
                Json::List(all.take(most).enumerate().map(one).collect())
            }
            "history-forget" => {
                let u = arg(0).get("url").text().unwrap_or_default().to_string();
                let mut p = f.profile();
                let times: Vec<u64> = p
                    .visits
                    .iter()
                    .filter(|v| v.url == u)
                    .map(|v| v.time)
                    .collect();
                times.into_iter().for_each(|t| p.remove_visit(t, &u));
                Json::Null
            }
            "bookmarks" | "bookmarks-find" | "bookmark-add" | "bookmark-remove" => {
                let mut p = f.profile();
                let one = |b: &profile::Bookmark| {
                    map([
                        ("id", Json::from(&*b.url)),
                        ("parentId", "1".into()),
                        ("title", Json::from(&*b.title)),
                        ("url", Json::from(&*b.url)),
                        ("dateAdded", Json::Number(b.added as f64 * 1000.0)),
                    ])
                };
                match what {
                    "bookmarks" => {
                        let all = Json::List(p.bookmarks.iter().map(one).collect());
                        let bar = map([
                            ("id", "1".into()),
                            ("parentId", "0".into()),
                            ("title", "Bookmarks".into()),
                            ("children", all),
                        ]);
                        Json::List(vec![map([
                            ("id", "0".into()),
                            ("title", "".into()),
                            ("children", Json::List(vec![bar])),
                        ])])
                    }
                    "bookmarks-find" => {
                        let q = arg(0).text().unwrap_or_default().to_lowercase();
                        let has = |b: &&profile::Bookmark| {
                            b.url.to_lowercase().contains(&q) || b.title.to_lowercase().contains(&q)
                        };
                        Json::List(p.bookmarks.iter().filter(has).map(one).collect())
                    }
                    "bookmark-add" => {
                        let u = arg(0)
                            .get("url")
                            .text()
                            .ok_or("folders of bookmarks are not known here")?;
                        if !p.is_bookmarked(u) {
                            p.toggle_bookmark(
                                u,
                                arg(0).get("title").text().unwrap_or(u),
                                profile::now(),
                            );
                        }
                        let b = p.bookmarks.iter().find(|b| b.url == u);
                        b.map_or(Json::Null, one)
                    }
                    _ => {
                        p.remove_bookmark(arg(0).text().unwrap_or_default());
                        Json::Null
                    }
                }
            }
            _ => {
                let wish = Wish {
                    side: side.clone(),
                    what: what.to_string(),
                    args: args.clone(),
                    home: home.clone(),
                    id,
                    all: self.clone(),
                    then: None,
                };
                let window = Address {
                    mail: guard(&self.ui).clone(),
                    page: 0,
                };
                window.send(0, What::Wish(Box::new(wish)));
                return Ok(None);
            }
        }))
    }

    fn store(
        self: &Arc<Self>,
        e: &Arc<Extension>,
        n: usize,
        what: &str,
        a: &Json,
    ) -> Result<Json, String> {
        let keys = match a {
            Json::Text(t) => Some(vec![t.clone()]),
            Json::List(_) => Some(a.texts()),
            Json::Map(m) => Some(m.iter().map(|m| m.0.clone()).collect()),
            _ => None,
        };
        let change = match what {
            "get" => {
                let read = |v: &String| Json::parse(v).unwrap_or_default();
                return Ok(e.store(n, |s| {
                    let Some(keys) = &keys else {
                        return Json::Map(s.iter().map(|(k, v)| (k.clone(), read(v))).collect());
                    };
                    let one = |k: &String| match s.get(k) {
                        Some(v) => Some((k.clone(), read(v))),
                        None => {
                            let other = a.get(k);
                            (!matches!(a, Json::Text(_) | Json::List(_)) && !other.is_null())
                                .then(|| (k.clone(), other.clone()))
                        }
                    };
                    Json::Map(keys.iter().filter_map(one).collect())
                }));
            }
            "keys" => {
                return Ok(e.store(n, |s| {
                    Json::List(s.keys().map(|k| Json::from(&**k)).collect())
                }))
            }
            "size" => {
                let counts = |k: &String| keys.as_ref().is_none_or(|all| all.contains(k));
                return Ok(e.store(n, |s| {
                    let all = s.iter().filter(|i| counts(i.0));
                    number(all.map(|(k, v)| (k.len() + v.len()) as u64).sum())
                }));
            }
            "set" => a
                .map()
                .iter()
                .map(|(k, v)| (k.clone(), Some(v.to_string())))
                .collect(),
            "remove" => keys
                .unwrap_or_default()
                .into_iter()
                .map(|k| (k, None))
                .collect(),
            "clear" => e.store(n, |s| s.keys().map(|k| (k.clone(), None)).collect()),
            _ => return Err("there is no such thing".into()),
        };
        let changed = e.keep(n, change)?;
        if changed.is_empty() {
            return Ok(Json::Null);
        }
        let one = |(k, old, new): (String, Option<String>, Option<String>)| {
            let mut m = Vec::new();
            for (n, v) in [("oldValue", old), ("newValue", new)] {
                if let Some(v) = v {
                    m.push((n.to_string(), Json::parse(&v).unwrap_or_default()));
                }
            }
            (k, Json::Map(m))
        };
        let changes = Json::Map(changed.into_iter().map(one).collect());
        let what = vec![Datum::from(STORES[n]), text(&changes)];
        let names = [
            "storage.onChanged".to_string(),
            format!("storage.{}.onChanged", STORES[n]),
        ];
        let wake = {
            let i = guard(&self.inside);
            let hears = |l: &HashSet<String>| names.iter().any(|n| l.contains(n));
            for c in i
                .contexts
                .iter()
                .filter(|c| c.side.ext.id == e.id && hears(&c.listens))
            {
                if c.side.kind != Kind::Content || i.open_to_pages(&e.id, n) {
                    c.home.tell(c.hub, "stores", what.clone());
                }
            }
            i.behind
                .get(&e.id)
                .is_some_and(|b| !b.ready && hears(&b.wakes))
        };
        if wake {
            self.to_behind(e, "stores", what, true);
        }
        Ok(Json::Null)
    }

    fn cookies(&self, f: &Fetcher, e: &Extension, what: &str, a: &Json) -> Result<Json, String> {
        let t = profile::now();
        let one = |c: &cognet_browser::cookies::Cookie| {
            use cognet_browser::cookies::SameSite;
            let same = match c.same_site {
                SameSite::Strict => "strict",
                SameSite::Lax => "lax",
                _ => "no_restriction",
            };
            let domain = if c.host_only {
                c.domain.clone()
            } else {
                format!(".{}", c.domain)
            };
            let mut m = map([
                ("name", Json::from(&*c.name)),
                ("value", Json::from(&*c.value)),
                ("domain", Json::from(&*domain)),
                ("hostOnly", c.host_only.into()),
                ("path", Json::from(&*c.path)),
                ("secure", c.secure.into()),
                ("httpOnly", c.http_only.into()),
                ("sameSite", same.into()),
                ("session", c.expires.is_none().into()),
                ("storeId", "0".into()),
            ]);
            if let (Json::Map(m), Some(x)) = (&mut m, c.expires) {
                m.push(("expirationDate".into(), Json::Number(x as f64)));
            }
            m
        };
        let url = a.get("url").text().map(Url::parse);
        let url = match url {
            Some(Ok(u)) if e.may_use(&u) => Some(u),
            Some(Ok(u)) => return Err(format!("No host permissions for cookies at url: \"{u}\".")),
            Some(Err(_)) => return Err("the address can't be read".into()),
            None if what == "cookies" => None,
            None => return Err("it needs an address".into()),
        };
        let name = a.get("name").text();
        let fits = |c: &&cognet_browser::cookies::Cookie| {
            let here = |u: &Url| {
                let h = u.host_str().unwrap_or_default();
                let under = h
                    .strip_suffix(&*c.domain)
                    .is_some_and(|r| r.is_empty() || !c.host_only && r.ends_with('.'));
                under
                    && u.path().starts_with(c.path.trim_end_matches('/'))
                    && (!c.secure || u.scheme() == "https")
            };
            let domain = a.get("domain").text().map(|d| d.trim_start_matches('.'));
            let of = domain.is_none_or(|d| c.domain == d || c.domain.ends_with(&format!(".{d}")));
            let own = Url::parse(&format!("https://{}/", c.domain)).is_ok_and(|u| e.may_use(&u));
            name.is_none_or(|n| n == c.name)
                && url.as_ref().map_or(own && of, here)
                && a.get("secure").flag().is_none_or(|s| s == c.secure)
                && a.get("path")
                    .text()
                    .is_none_or(|p| p == c.path || what == "cookie-set")
                && c.expires.is_none_or(|x| x > t)
        };
        match (what, url.clone()) {
            ("cookies", _) => {
                let jar = f.cookies();
                Ok(Json::List(jar.iter().filter(fits).map(one).collect()))
            }
            ("cookie-get", _) => {
                let jar = f.cookies();
                let found = jar.iter().find(fits).map(one);
                Ok(found.unwrap_or_default())
            }
            (_, Some(u)) => {
                let set = what == "cookie-set";
                let plain = |v: &str| !v.contains([';', '\r', '\n']);
                let (n, v) = (
                    name.unwrap_or_default(),
                    a.get("value").text().unwrap_or_default(),
                );
                if !plain(n) || !plain(v) {
                    return Err("the cookie has letters it can't have".into());
                }
                let mut h = format!("{n}={v}");
                for (k, name) in [("domain", "Domain"), ("path", "Path")] {
                    if let Some(v) = a.get(k).text().filter(|v| plain(v)) {
                        h.push_str(&format!("; {name}={v}"));
                    }
                }
                let on = |k: &str| a.get(k).flag() == Some(true);
                if on("secure") {
                    h.push_str("; Secure");
                }
                if on("httpOnly") {
                    h.push_str("; HttpOnly");
                }
                match a.get("sameSite").text() {
                    Some("strict") => h.push_str("; SameSite=Strict"),
                    Some("lax") => h.push_str("; SameSite=Lax"),
                    Some("no_restriction") => h.push_str("; SameSite=None"),
                    _ => {}
                }
                if set {
                    if let Some(x) = a.get("expirationDate").number() {
                        h.push_str(&format!("; Max-Age={}", x as i64 - t as i64));
                    }
                } else {
                    let old = {
                        let jar = f.cookies();
                        let found = jar
                            .iter()
                            .find(fits)
                            .map(|c| (c.path.clone(), c.domain.clone(), c.host_only, c.secure));
                        found
                    };
                    let Some((path, domain, own, secure)) = old else {
                        return Ok(Json::Null);
                    };
                    h = format!(
                        "{n}=; Path={path}; Max-Age=0{}",
                        if secure { "; Secure" } else { "" }
                    );
                    if !own {
                        h.push_str(&format!("; Domain={domain}"));
                    }
                }
                let stored = f.cookies().store(&u, &h, t);
                stored?;
                f.keep_cookies();
                if !set {
                    return Ok(map([
                        ("url", u.as_str().into()),
                        ("name", n.into()),
                        ("storeId", "0".into()),
                    ]));
                }
                let jar = f.cookies();
                let found = jar.iter().find(fits).map(one);
                Ok(found.unwrap_or_default())
            }
            _ => Ok(Json::Null),
        }
    }

    /// What a script of an extension is told at first.
    pub fn info(&self, side: &Side) -> String {
        let e = &side.ext;
        let (now, _, sites) = e.permissions();
        let os = match std::env::consts::OS {
            "macos" => "mac",
            "windows" => "win",
            _ => "linux",
        };
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x86-64"
        };
        let all = now.iter().chain(&sites).map(|p| Json::from(&**p)).collect();
        map([
            ("id", Json::from(&*e.id)),
            ("kind", side.kind.name().into()),
            ("base", Json::from(&*e.base())),
            ("manifest", e.manifest.clone()),
            ("messages", e.messages().clone()),
            ("permissions", Json::List(all)),
            ("os", os.into()),
            ("arch", arch.into()),
        ])
        .to_string()
    }
}

fn origin(u: &str) -> &str {
    let from = u.find("://").map_or(0, |i| i + 3);
    let end = u[from..].find('/').map_or(u.len(), |i| from + i);
    &u[..end]
}

fn alarm_json(a: &Alarm) -> Json {
    let mut m = vec![
        ("name".to_string(), Json::from(&*a.name)),
        ("scheduledTime".into(), Json::Number(a.due)),
    ];
    if let Some(e) = a.every {
        m.push(("periodInMinutes".into(), Json::Number(e)));
    }
    Json::Map(m)
}
