//! What scripts have done beside them (3.2): WebSockets, workers, ports to
//! other threads and channels to the rest of their site. A page has a crew,
//! and so has each worker.

use crate::mail::{office, Address, Letter, Mailbox, What};
use cognet_browser::databases::{Site, Tell, Word};
use cognet_browser::scriptnet::{ScriptPart, ScriptRequest};
use cognet_browser::socket::{SocketCall, SocketOrder, SocketPart};
use cognet_browser::Fetcher;
use cognet_engine::image::{ImageStatus, RgbaImage};
use cognet_engine::{FontSet, FontSpec, NodeId};
use cognet_script::{
    Answer, Ask, Datum, Db, Env, FetchPart, FetchReply, Load, LooksOf, ModuleSource, Now, Outcome, PageModules,
    PageScript, ScriptSource,
};
use std::collections::HashMap;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use url::Url;

/// Most connections and most workers one page or worker has at once.
const MAX_SOCKETS: usize = 200;
const MAX_WORKERS: usize = 64;
/// Most workers there are at all: each has memory of its own.
const MOST_WORKERS: usize = 256;

static WORKERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

enum Beside {
    Socket(Sender<SocketOrder>),
    Worker(WorkerHold),
}

/// Ends its worker when it is dropped.
struct WorkerHold {
    mail: Arc<Mailbox>,
    cancel: Arc<AtomicBool>,
}

impl Drop for WorkerHold {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.mail.nudge();
    }
}

/// All that runs beside some scripts. Dropping it ends it.
pub struct Crew {
    pub home: Address,
    fetcher: Fetcher,
    /// The page all of it is for.
    page: Url,
    /// Its window, or 0 for a worker.
    window: u64,
    beside: HashMap<u64, Beside>,
    /// Workers it shares with other pages.
    shared: Vec<Arc<WorkerHold>>,
    /// Ports or channels lead here.
    known: bool,
    /// The site's databases, once asked for, and how they answer.
    databases: Option<(Arc<Site>, Tell)>,
}

impl Drop for Crew {
    fn drop(&mut self) {
        if self.known || self.window != 0 {
            office().forget(&self.home);
        }
        if let Some((site, mine)) = self.databases.take() {
            site.gone(&|t| Arc::ptr_eq(t, &mine));
        }
    }
}

fn word(d: Datum) -> Word {
    match d {
        Datum::None => Word::None,
        Datum::Flag(b) => Word::Flag(b),
        Datum::Number(n) => Word::Number(n),
        Datum::Text(t) => Word::Text(t),
        Datum::Bytes(b) => Word::Bytes(b),
    }
}

fn datum(w: Word) -> Datum {
    match w {
        Word::None => Datum::None,
        Word::Flag(b) => Datum::Flag(b),
        Word::Number(n) => Datum::Number(n),
        Word::Text(t) => Datum::Text(t),
        Word::Bytes(b) => Datum::Bytes(b),
    }
}

fn text(a: &Ask, i: usize) -> &str {
    a.values.get(i).map_or("", |v| v.text())
}

fn number(a: &Ask, i: usize) -> u64 {
    a.values.get(i).map_or(0, |v| v.number() as u64)
}

fn or_list(n: Option<u64>) -> Vec<Datum> {
    n.map(|n| Datum::Number(n as f64)).into_iter().collect()
}

impl Crew {
    pub fn new(home: Address, fetcher: Fetcher, page: Url, window: u64) -> Crew {
        let page = fetcher.asking(&page);
        if window != 0 {
            let origin = page.origin().ascii_serialization();
            office().move_in(window, &home, &origin);
        }
        Crew {
            window,
            home,
            fetcher,
            page,
            beside: HashMap::new(),
            shared: Vec::new(),
            known: false,
            databases: None,
        }
    }

    /// Whether anything runs, or may still say something.
    pub fn is_idle(&self) -> bool {
        self.beside.is_empty()
            && self.shared.is_empty()
            && !(self.known && office().knows(&self.home))
    }

    /// Something ended by itself.
    pub fn ended(&mut self, id: u64) {
        self.beside.remove(&id);
    }

    /// Something of the site's databases.
    pub fn database(&mut self, kind: &str, values: Vec<Datum>) -> Answer {
        if let Some(what) = kind.strip_prefix("window-") {
            return Ok(self.about_windows(what, &values));
        }
        if self.databases.is_none() {
            let Some(site) = self.fetcher.site_key(&self.page) else {
                let why = "pages without a site have no databases";
                return Err(("SecurityError".into(), why.into()));
            };
            let home = self.home.clone();
            let tell: Tell = Arc::new(move |id, kind, words: Vec<Word>| {
                home.tell(id, kind, words.into_iter().map(datum).collect())
            });
            self.databases = Some((self.fetcher.databases().of(&site), tell));
        }
        let Some((site, tell)) = &self.databases else {
            return Ok(Vec::new());
        };
        let n = |i: usize| values.get(i).map_or(0, |v| v.number() as u64);
        let on = |i: usize| values.get(i) == Some(&Datum::Flag(true));
        let text = |i: usize| values.get(i).map_or("", |v| v.text());
        match kind {
            "run" => {
                let (id, what) = (n(0), text(1).to_string());
                let words: Vec<Word> = values.into_iter().skip(2).map(word).collect();
                let r = site.run(id, &what, &words);
                return r
                    .map(|w| w.into_iter().map(datum).collect())
                    .map_err(|e| (e.0.to_string(), e.1));
            }
            "ask" => {
                let version = values.get(4).map(|v| v.number()).filter(|v| *v > 0.0);
                site.ask(tell.clone(), text(0), [n(1), n(2), n(3)], version, on(5));
            }
            "begin" => {
                let stores = values.iter().skip(3).map(|v| v.text().to_string());
                site.begin(n(0), n(1), stores.collect(), on(2));
            }
            "finish" => site.finish(n(0), on(1)),
            "answered" => site.answered(n(0)),
            "close" => site.close(n(0)),
            "list" => {
                let all = site.list().into_iter();
                return Ok(all.flat_map(|(n, v)| [n.into(), v.into()]).collect());
            }
            _ => {}
        }
        Ok(Vec::new())
    }

    /// Do what the scripts asked for; what isn't for the crew comes back.
    pub fn take(&mut self, a: Ask) -> Option<Ask> {
        let mut a = a;
        {
            let home = self.home.clone();
            if a.kind.starts_with("port") || a.kind.starts_with("channel") {
                self.known = true;
            }
            match a.kind.as_str() {
                "socket" => self.open_socket(a),
                "socket-send" => {
                    if let Some(Beside::Socket(s)) = self.beside.get(&a.id) {
                        let _ = match a.values.into_iter().next() {
                            Some(Datum::Text(t)) => s.send(SocketOrder::Text(t)),
                            Some(Datum::Bytes(b)) => s.send(SocketOrder::Binary(b)),
                            _ => Ok(()),
                        };
                    }
                }
                "socket-close" => {
                    if let Some(Beside::Socket(s)) = self.beside.get(&a.id) {
                        let why = match a.values.as_slice() {
                            [Datum::Number(code), reason] => {
                                Some((*code as u16, reason.text().to_string()))
                            }
                            _ => None,
                        };
                        let _ = s.send(SocketOrder::Close(why));
                    }
                }
                "worker" => self.open_worker(a),
                "shared-worker" => self.open_shared(a),
                "worker-post" => {
                    if let Some(Beside::Worker(w)) = self.beside.get(&a.id) {
                        w.mail.put(Letter {
                            page: 0,
                            id: 0,
                            what: What::News("message", a.values),
                        });
                    }
                }
                "worker-stop" => self.ended(a.id),
                "port-pair" => office().pair(&home, a.id, number(&a, 0)),
                "port-claim" => office().claim(&home, a.id),
                "port-release" => office().release(a.id),
                "port-put" => office().put(a.id, a.values),
                "port-post" => office().post(a.id, a.values),
                "port-close" => office().close(a.id),
                "channel" => office().listen(&home, &self.site(), text(&a, 0), a.id),
                "channel-post" => {
                    let rest = a.values.split_off(1.min(a.values.len()));
                    office().broadcast(&home, &self.site(), text(&a, 0), a.id, &rest);
                }
                "channel-close" => office().leave(&home, a.id),
                "window-post" => {
                    let rest = a.values.split_off(1.min(a.values.len()));
                    office().say(a.id, text(&a, 0), self.window, rest);
                }
                _ => return Some(a),
            }
        }
        None
    }

    /// Who may hear each other on a channel: pages of one site; and in
    /// private windows only those of the same window, which are the only
    /// ones in this program.
    fn site(&self) -> String {
        let own = || format!("alone {}", self.home.page);
        self.fetcher.site_key(&self.page).unwrap_or_else(own)
    }

    /// What scripts ask about windows. A window is `[number, closed, name,
    /// parent, opener, origin]`.
    fn about_windows(&self, what: &str, values: &[Datum]) -> Vec<Datum> {
        let mut office = office();
        let own = self.window;
        let n = values.first().map_or(0, |v| v.number() as u64);
        let or_none = |n: Option<u64>| n.map_or(Datum::None, |n| Datum::Number(n as f64));
        match what {
            "own" => {
                let w = office.window(own);
                let (parent, opener) = w.map_or((None, None), |w| (w.parent, w.opener));
                let opener = opener.filter(|o| office.window(*o).is_some());
                let top = Some(office.top(own));
                [Some(own), parent, top, opener].map(or_none).to_vec()
            }
            // The one that the element `n` is.
            "of" => vec![or_none(Some(office.frame(own, n as usize)))],
            "told" => {
                let number = office.frame(own, n as usize);
                if let Some(w) = office.window_mut(number) {
                    w.told = true;
                }
                Vec::new()
            }
            "look" => match office.window(n) {
                Some(w) => vec![
                    w.name.as_str().into(),
                    or_none(w.parent),
                    or_none(w.opener),
                    w.origin.as_str().into(),
                    Datum::Number(w.node as f64),
                ],
                None => Vec::new(),
            },
            "frames" => {
                let numbers = office.frames(n).map(|w| or_none(Some(w.number)));
                numbers.collect()
            }
            "called" => {
                let name = values.get(1).map_or("", |v| v.text());
                let one = office.frames(n).find(|w| w.name == name && !name.is_empty());
                one.map(|w| or_none(Some(w.number))).into_iter().collect()
            }
            "name" => {
                if let Some(w) = office.window_mut(own) {
                    w.name = values.first().map_or("", |v| v.text()).into();
                }
                Vec::new()
            }
            // A tab to be, by its number.
            "new" => vec![or_none(Some(office.new_window(None, 0, Some(own))))],
            "find" => {
                let name = values.first().map_or("", |v| v.text());
                or_list(office.named(own, name))
            }
            _ => Vec::new(),
        }
    }

    fn open_socket(&mut self, a: Ask) {
        let (home, id) = (self.home.clone(), a.id);
        let refuse = |home: &Address, why: &str| {
            let v = vec![
                1006.0.into(),
                "".into(),
                Datum::Flag(false),
                Datum::from(why),
            ];
            home.tell(id, "closed", v)
        };
        let open = |b: &&Beside| matches!(b, Beside::Socket(_));
        if self.beside.values().filter(open).count() >= MAX_SOCKETS {
            return refuse(&home, "the page has too many of them open");
        }
        let protocols = text(&a, 1).lines().filter(|p| !p.is_empty());
        let call = SocketCall {
            url: text(&a, 0).to_string(),
            protocols: protocols.map(str::to_string).collect(),
        };
        let (tell, orders) = channel();
        let (fetcher, page) = (self.fetcher.clone(), self.page.clone());
        // Until it is open or won't be, there is something to wait for.
        let connecting = Mutex::new(Some(home.mail.work()));
        let there = home.clone();
        let run = move || {
            fetcher.socket(&page, &call, orders, &|part| {
                let (kind, values) = match part {
                    SocketPart::Open { protocol } => ("open", vec![protocol.into()]),
                    SocketPart::Text(t) => ("text", vec![t.into()]),
                    SocketPart::Binary(b) => ("bytes", vec![b.into()]),
                    SocketPart::Sent(n) => ("sent", vec![(n as f64).into()]),
                    SocketPart::Closed {
                        code,
                        reason,
                        clean,
                        why,
                    } => {
                        let code = Datum::Number(code as f64);
                        let v = vec![code, reason.into(), Datum::Flag(clean), why.into()];
                        ("closed", v)
                    }
                };
                connecting.lock().unwrap_or_else(|e| e.into_inner()).take();
                there.tell(id, kind, values);
            });
        };
        let thread = std::thread::Builder::new().name("socket".into());
        match thread.spawn(run) {
            Ok(_) => drop(self.beside.insert(id, Beside::Socket(tell))),
            Err(e) => refuse(&home, &e.to_string()),
        }
    }

    fn open_worker(&mut self, a: Ask) {
        let running = |b: &&Beside| matches!(b, Beside::Worker(_));
        let many = self.beside.values().filter(running).count() >= MAX_WORKERS;
        let plan = Plan {
            url: text(&a, 0).to_string(),
            module: text(&a, 1) == "module",
            name: text(&a, 2).to_string(),
            shared: false,
            page: self.page.clone(),
            fetcher: self.fetcher.clone(),
        };
        match Plan::start(plan, self.home.clone(), a.id, many) {
            Some(w) => drop(self.beside.insert(a.id, Beside::Worker(w))),
            None => self.home.tell(a.id, "failed", vec!["too many workers".into()]),
        }
    }

    /// A worker for all pages of the site, begun by the first that asks. It
    /// goes when the last page that asked for it does.
    fn open_shared(&mut self, a: Ask) {
        type Known = (String, Weak<WorkerHold>);
        static ALL: Mutex<Vec<Known>> = Mutex::new(Vec::new());
        let key = [&self.site(), text(&a, 0), text(&a, 2)].join("\n");
        let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|k| k.1.strong_count() > 0);
        let known = all.iter().find(|k| k.0 == key).and_then(|k| k.1.upgrade());
        let hold = match known {
            Some(w) => w,
            None => {
                let plan = Plan {
                    url: text(&a, 0).to_string(),
                    module: text(&a, 1) == "module",
                    name: text(&a, 2).to_string(),
                    shared: true,
                    page: self.page.clone(),
                    fetcher: self.fetcher.clone(),
                };
                let Some(w) = Plan::start(plan, self.home.clone(), a.id, false) else {
                    let why = vec!["too many workers".into()];
                    return self.home.tell(a.id, "failed", why);
                };
                let w = Arc::new(w);
                all.push((key, Arc::downgrade(&w)));
                w
            }
        };
        hold.mail.put(Letter {
            page: 0,
            id: 0,
            what: What::News("connect", vec![Datum::Number(number(&a, 3) as f64)]),
        });
        self.shared.push(hold);
    }
}

/// A worker to be.
struct Plan {
    url: String,
    module: bool,
    name: String,
    shared: bool,
    page: Url,
    fetcher: Fetcher,
}

/// Room for a worker's thread besides its scripts, which have their own.
const STACK: usize = 8 << 20;

impl Plan {
    fn start(plan: Plan, maker: Address, id: u64, many: bool) -> Option<WorkerHold> {
        if many || WORKERS.load(Ordering::Relaxed) >= MOST_WORKERS {
            return None;
        }
        let hold = WorkerHold {
            mail: Default::default(),
            cancel: Default::default(),
        };
        let (mail, cancel) = (hold.mail.clone(), hold.cancel.clone());
        // Its maker waits for it while it works.
        let work = maker.mail.work();
        WORKERS.fetch_add(1, Ordering::Relaxed);
        let thread = std::thread::Builder::new()
            .name("worker".into())
            .stack_size(STACK);
        let spawned = thread.spawn(move || {
            let page = plan.page.clone();
            let to = maker.clone();
            let r = cognet_browser::crash::guard("running a worker", Some(&page), || {
                Worker::run(plan, maker, id, mail, cancel, work);
            });
            if let Err(c) = r {
                to.tell(id, "failed", vec![c.detail.into()]);
            }
            WORKERS.fetch_sub(1, Ordering::Relaxed);
        });
        if spawned.is_err() {
            WORKERS.fetch_sub(1, Ordering::Relaxed);
            return None;
        }
        Some(hold)
    }
}

/// Fonts and pictures for a worker's canvases.
struct Plain(Rc<FontSet>);

impl cognet_script::Looks for Plain {
    fn picture(&self, _: NodeId) -> Option<(ImageStatus, bool)> {
        None
    }
    fn font(&self, name: &str, _: Option<NodeId>) -> Option<(FontSpec, String)> {
        let plain = cognet_engine::style::ComputedStyle::initial();
        let (cs, read) = cognet_engine::style::canvas_font(name, &plain)?;
        Some((cs.font(), read))
    }
    fn fonts(&self) -> Rc<FontSet> {
        self.0.clone()
    }
    fn font_count(&self) -> usize {
        0
    }
    fn decode(&self, bytes: &[u8]) -> Result<RgbaImage, String> {
        cognet_browser::images::decode(bytes, &Default::default())
    }
}

/// A worker at work, on its own thread.
struct Worker {
    script: PageScript,
    doc: cognet_engine::dom::Document,
    env: Env,
    begun: Instant,
    crew: Rc<RefCell<Crew>>,
    home: Address,
    fetcher: Fetcher,
    maker: Address,
    id: u64,
    page: Url,
    cancel: Arc<AtomicBool>,
    /// Requests on their way: set to stop them.
    fetches: HashMap<u64, Arc<AtomicBool>>,
    /// Its own script, which is here already when it is asked for.
    first: Option<(String, String)>,
    closing: bool,
}

impl Worker {
    fn run(
        plan: Plan,
        maker: Address,
        id: u64,
        mail: Arc<Mailbox>,
        cancel: Arc<AtomicBool>,
        work: crate::mail::Work,
    ) {
        let Plan {
            url,
            module,
            name,
            shared,
            page,
            fetcher,
        } = plan;
        let fail = |why: String| {
            let why = format!("the worker {} could not begin: {why}", short(&url));
            maker.tell(id, "failed", vec![why.into()]);
        };
        // A script made by the page itself counts as the page's; its address
        // stays out of sight, as it is all of its text.
        let own = url.starts_with("data:");
        let found = read(&fetcher, &page, &url);
        let (at, code) = match found {
            Ok(v) => v,
            Err(e) => return fail(e),
        };
        let here = if own {
            format!(
                "blob:{}/{:012x}",
                page.origin().ascii_serialization(),
                cognet_script::unique()
            )
        } else {
            at.to_string()
        };
        let site = if own { page.clone() } else { at.clone() };
        let loads = (fetcher.clone(), page.clone());
        let home = Address { mail, page: 0 };
        let crew = Crew::new(home.clone(), fetcher.clone(), site, 0);
        let crew = Rc::new(RefCell::new(crew));
        let (hands, up) = (crew.clone(), maker.clone());
        let ask = move |a: Ask| {
            let a = hands.borrow_mut().take(a)?;
            if a.kind != "parent" {
                return Some(a);
            }
            let mut values = a.values.into_iter();
            let kind = match values.next() {
                Some(k) if k.text() == "error" => "error",
                _ => "message",
            };
            up.tell(id, kind, values.collect());
            None
        };
        let keeper = crew.clone();
        let db = move |kind: &str, values| keeper.borrow_mut().database(kind, values);
        let env = Env {
            origin: page.origin().ascii_serialization(),
            ask: Some(Now(Rc::new(ask))),
            db: Some(Db(Rc::new(db))),
            url: here.clone(),
            base: own.then(|| page.to_string()),
            looks: Some(LooksOf(Rc::new(Plain(Rc::new(FontSet::new()))))),
            load: Some(Load(Rc::new(move |u| {
                read_any(&loads.0, &loads.1, u).map(|r| r.1)
            }))),
            ratio: 1.0,
            ..Default::default()
        };
        let mut w = Worker {
            script: PageScript::new(),
            doc: Default::default(),
            env,
            begun: Instant::now(),
            crew,
            home,
            fetcher,
            maker,
            id,
            page,
            cancel: cancel.clone(),
            fetches: HashMap::new(),
            first: module.then(|| (here.clone(), code.clone())),
            closing: false,
        };
        let out = w
            .script
            .become_worker(w.env.clone(), shared, &name, cancel);
        w.apply(out);
        let env = w.now();
        let out = if module {
            let modules = PageModules {
                base: w.env.base.clone().unwrap_or(here.clone()),
                import_map: None,
                list: vec![ModuleSource {
                    node: NodeId(0),
                    src: (!own).then(|| here.clone()),
                    text: code.clone(),
                }],
            };
            w.script.run_page(&mut w.doc, env, &[], &modules)
        } else {
            let source = ScriptSource {
                node: None,
                url: Some(here.clone()),
                text: code.clone(),
            };
            w.script.run_more(&mut w.doc, env, &[source])
        };
        w.apply(out);
        w.go_on(work);
    }

    fn now(&self) -> Env {
        Env {
            now_ms: self.begun.elapsed().as_secs_f64() * 1000.0,
            ..self.env.clone()
        }
    }

    /// Until nobody wants it any more.
    fn go_on(&mut self, work: crate::mail::Work) {
        let mut work = Some(work);
        loop {
            if self.closing || self.script.stopped() || self.cancel.load(Ordering::Relaxed) {
                return;
            }
            let now = self.now().now_ms;
            let due = self.script.next_timer();
            if due.is_some_and(|t| t <= now) {
                let env = self.now();
                let out = self.script.run_timers(&mut self.doc, env);
                self.apply(out);
            }
            if let Some(l) = self.home.mail.take_one() {
                work.get_or_insert_with(|| self.maker.mail.work());
                self.read(l);
                continue;
            }
            let due = self.script.next_timer();
            let left = due.map_or(3600.0 * 1e3, |t| (t - self.now().now_ms).max(0.0));
            if left > 0.0 {
                // A pause: nothing to wait for, unless it is a short one.
                if left > 200.0 && self.fetches.is_empty() {
                    work = None;
                }
                // Not all of a millisecond is lost to rounding.
                let left = Duration::from_micros((left * 1000.0) as u64 + 1);
                self.home.mail.wait(left);
            }
        }
    }

    fn read(&mut self, l: Letter) {
        let env = self.now();
        let out = match l.what {
            What::News(kind, values) => {
                if kind == "closed" {
                    self.crew.borrow_mut().ended(l.id);
                }
                self.script.news(&mut self.doc, env, l.id, kind, &values)
            }
            What::Fetch(part) => {
                if !self.fetches.contains_key(&l.id) {
                    return;
                }
                let last = matches!(part, ScriptPart::End | ScriptPart::Failed(_));
                if last {
                    self.fetches.remove(&l.id);
                }
                let part = [part_of(part)];
                self.script.fetch_parts(&mut self.doc, env, l.id, &part)
            }
            What::Painted => {
                self.maker.send(self.id, What::Painted);
                return;
            }
        };
        self.apply(out);
    }

    fn apply(&mut self, out: Outcome) {
        for line in out.console {
            self.maker
                .tell(self.id, "said", vec!["log".into(), line.into()]);
        }
        for e in out.errors {
            self.maker
                .tell(self.id, "said", vec!["error".into(), e.into()]);
        }
        if out.painted {
            self.maker.send(self.id, What::Painted);
        }
        for id in out.aborted {
            if let Some(stop) = self.fetches.remove(&id) {
                stop.store(true, Ordering::Relaxed);
            }
        }
        for f in out.fetches {
            let stop = Arc::new(AtomicBool::new(false));
            self.fetches.insert(f.id, stop.clone());
            let request = ScriptRequest {
                url: f.url,
                method: f.method,
                headers: f.headers,
                body: f.body,
                include_credentials: f.include_credentials,
            };
            let (fetcher, page, home) = (
                self.fetcher.clone(),
                self.page.clone(),
                self.home.clone(),
            );
            let cancel = self.cancel.clone();
            let id = f.id;
            let run = move || {
                fetcher.script_stream(&page, &request, &mut |part| {
                    if stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
                        return false;
                    }
                    home.send(id, What::Fetch(part));
                    true
                });
            };
            if std::thread::Builder::new().spawn(run).is_err() {
                let failed = ScriptPart::Failed("no thread for the request".into());
                self.home.send(id, What::Fetch(failed));
            }
        }
        self.closing |= out.asks.iter().any(|a| a.kind == "close");
        for m in out.load_modules {
            let file = match self.first.take_if(|f| f.0 == m) {
                Some(f) => Ok(f),
                None => read_any(&self.fetcher, &self.page, &m)
                    .map(|(u, t)| (u.to_string(), t)),
            };
            let env = self.now();
            let out = self.script.module_arrived(&mut self.doc, env, &m, file);
            self.apply(out);
        }
    }
}

/// Parts of an answer the way scripts take them.
pub fn part_of(p: ScriptPart) -> FetchPart {
    match p {
        ScriptPart::Head(r) => FetchPart::Head(FetchReply {
            status: r.status,
            status_text: r.status_text,
            url: r.url,
            content_type: r.content_type,
            headers: r.headers,
        }),
        ScriptPart::Body(b) => FetchPart::Body(b),
        ScriptPart::End => FetchPart::End,
        ScriptPart::Failed(e) => FetchPart::Failed(e),
    }
}

fn short(url: &str) -> String {
    match url.char_indices().nth(120) {
        Some((i, _)) => format!("{}…", &url[..i]),
        None => url.to_string(),
    }
}

/// A worker's own script: from the page's site, or made by the page.
fn read(fetcher: &Fetcher, page: &Url, url: &str) -> Result<(Url, String), String> {
    let (at, text) = read_any(fetcher, page, url)?;
    if at.scheme() != "data" && at.origin() != page.origin() && at.scheme() != "file" {
        return Err("it belongs to another site".into());
    }
    Ok((at, text))
}

/// A script or module a worker asks for.
fn read_any(fetcher: &Fetcher, page: &Url, url: &str) -> Result<(Url, String), String> {
    let u = Url::parse(url).map_err(|e| e.to_string())?;
    if !matches!(u.scheme(), "http" | "https" | "data" | "file" | "cognet") {
        return Err(format!("\"{}:\" addresses have no scripts", u.scheme()));
    }
    let opts = cognet_browser::FetchOptions {
        first_party: Some(page.clone()),
        ..Default::default()
    };
    fetcher
        .fetch_script_at(&u, &opts)
        .map_err(|e| e.to_string())
}
