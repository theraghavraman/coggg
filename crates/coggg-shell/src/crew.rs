//! What scripts have done beside them (3.2): WebSockets, workers, ports to
//! other threads and channels to the rest of their site. A page has a crew,
//! and so has each worker.

use crate::extensions::Side;
use crate::mail::{office, Address, Letter, Mailbox, Waiting, What};
use crate::media::reel::{self, Level, Piece, Reel, Wish};
use crate::service::{Services, Version, IDLE};
use coggg_browser::caches::{headers_from, Entry, Loosely, SiteCaches};
use coggg_browser::clients::new_id;
use coggg_browser::databases::{Site, Tell, Word};
use coggg_browser::packed::Packed;
use coggg_browser::scriptnet::{How, ScriptPart, ScriptRequest};
use coggg_browser::socket::{SocketCall, SocketOrder, SocketPart};
use coggg_browser::Fetcher;
use coggg_browser::Place;
use coggg_engine::image::{ImageStatus, RgbaImage};
use coggg_engine::{FontSet, FontSpec, NodeId};
use coggg_media::film::Codec;
use coggg_media::shelves::{self, Terms};
use coggg_script::{
    Answer, Ask, Datum, Db, Env, FetchCall, FetchPart, FetchReply, Load, LooksOf, ModuleSource,
    Now, Outcome, PageModules, PageScript, ScriptSource,
};
use std::cell::RefCell;
use std::collections::HashMap;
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

/// Most films and sounds a page has open.
const MAX_FILMS: usize = 1000;

enum Beside {
    Socket(Sender<SocketOrder>),
    Film(Reel),
    Worker(WorkerHold),
}

/// Ends its worker when it is dropped.
pub struct WorkerHold {
    mail: Arc<Mailbox>,
    cancel: Arc<AtomicBool>,
}

impl WorkerHold {
    pub fn put(&self, l: Letter) {
        self.mail.put(l);
    }
    pub fn has_mail(&self) -> bool {
        !self.mail.is_empty()
    }
    pub fn has_box(&self, mail: &Arc<Mailbox>) -> bool {
        Arc::ptr_eq(&self.mail, mail)
    }
}

impl Drop for WorkerHold {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.mail.nudge();
    }
}

/// So many `CompressionStream`s and the like that aren't at their end may one
/// page have: each takes a quarter of a megabyte that its scripts aren't
/// charged for.
const MOST_PACKED: usize = 1000;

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
    /// Its calls, and tracks of sound (5.1).
    calls: crate::calls::tracks::Calls,
    /// Sound its scripts make (5.0).
    tunes: crate::media::sound::Tunes,
    /// What its scripts pack and unpack.
    packed: HashMap<u64, Packed>,
    /// The service workers there are, and what the site keeps with `caches`.
    services: Option<Arc<Services>>,
    caches: Option<Arc<SiteCaches>>,
    /// Set for a service worker itself.
    version: Option<Arc<Version>>,
    /// Service workers may have something to say to the page.
    serves: bool,
    /// Set for scripts of an extension.
    pub side: Option<Arc<Side>>,
}

impl Drop for Crew {
    fn drop(&mut self) {
        if let Some(s) = &self.side {
            s.all.moved_out(&self.home);
        }
        if self.known || self.window != 0 && self.side.is_none() {
            office().forget(&self.home);
        }
        if let Some(s) = &self.services {
            s.moved_out(&self.home);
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

/// The kind of files a script speaks of.
fn files_of(name: &str) -> Option<shelves::Kind> {
    match name {
        "mp4" => Some(shelves::Kind::Mp4),
        "webm" => Some(shelves::Kind::WebM),
        "mpeg" | "aac" => Some(shelves::Kind::Plain),
        _ => None,
    }
}

/// A piece of a film that a script hands over.
fn piece_of(a: Ask, work: crate::mail::Work) -> Piece {
    let n = |i: usize| a.values.get(i).map_or(0.0, |v: &Datum| v.number());
    let time = |i: usize| (n(i) * 1e6).clamp(-9e18, 9e18) as i64;
    let terms = Terms {
        offset: time(3),
        window: (time(4), time(5)),
        sequence: a.values.get(6) == Some(&Datum::Flag(true)),
    };
    let start = Some(n(7)).filter(|s| s.is_finite()).map(|_| time(7));
    let (shelf, request) = (n(0) as u32, n(1));
    let mut values = a.values;
    let bytes = match values.get_mut(2).map(|v| std::mem::replace(v, Datum::None)) {
        Some(Datum::Bytes(b)) => b,
        _ => Vec::new(),
    };
    Piece {
        shelf,
        request,
        bytes,
        terms,
        start,
        work,
    }
}

fn level(name: &str) -> Level {
    match name {
        "auto" => Level::Auto,
        _ => Level::Metadata,
    }
}

fn or_list(n: Option<u64>) -> Vec<Datum> {
    n.map(|n| Datum::Number(n as f64)).into_iter().collect()
}

impl Crew {
    pub fn new(home: Address, fetcher: Fetcher, page: Url, window: u64) -> Crew {
        let page = fetcher.asking(&page);
        if window != 0 {
            let origin = page.site_text();
            office().move_in(window, &home, &origin);
        }
        let services = Services::of(&fetcher);
        if let (Some(s), Some(c)) = (&services, fetcher.client()) {
            s.moved_in(c, &home);
        }
        Crew {
            services,
            caches: None,
            version: None,
            serves: false,
            side: None,
            window,
            home,
            fetcher,
            page,
            beside: HashMap::new(),
            shared: Vec::new(),
            known: false,
            databases: None,
            calls: Default::default(),
            tunes: Default::default(),
            packed: Default::default(),
        }
    }

    /// The same for the scripts of an extension beside the page in a
    /// window, which isn't theirs.
    pub fn beside(home: Address, fetcher: Fetcher, page: Url, window: u64) -> Crew {
        let mut crew = Crew::new(home, fetcher, page, 0);
        crew.window = window;
        crew
    }

    /// Whether anything runs, or may still say something.
    pub fn is_idle(&self) -> bool {
        self.beside.is_empty()
            && self.tunes.is_empty()
            && self.calls.is_empty()
            && self.shared.is_empty()
            && !self.serves
            && !(self.known && office().knows(&self.home))
    }

    /// Something ended by itself.
    pub fn ended(&mut self, id: u64) {
        self.beside.remove(&id);
    }

    /// `CompressionStream` and `DecompressionStream`.
    fn about_packed(&mut self, what: &str, values: &[Datum]) -> Answer {
        let id = || values.first().map_or(0, |v| v.number() as u64);
        let r = match (what, values) {
            ("new", [format, unpack]) => {
                let unpack = *unpack == Datum::Flag(true);
                if self.packed.len() >= MOST_PACKED {
                    let why = "too many streams are open that pack or unpack";
                    return Err(("QuotaExceededError".into(), why.into()));
                }
                let Some(p) = Packed::new(format.text(), unpack) else {
                    return Ok(Vec::new());
                };
                let id = coggg_script::unique();
                self.packed.insert(id, p);
                return Ok(vec![Datum::Number(id as f64)]);
            }
            ("give", [_, Datum::Bytes(b)]) => self.packed.get_mut(&id()).map(|p| p.give(b)),
            ("end", _) => self.packed.remove(&id()).map(|mut p| p.end()),
            _ => {
                self.packed.remove(&id());
                None
            }
        };
        match r {
            Some(Ok(b)) => Ok(vec![Datum::Bytes(b)]),
            Some(Err(why)) => {
                self.packed.remove(&id());
                Err(("TypeError".into(), why.into()))
            }
            None => Ok(Vec::new()),
        }
    }

    /// Something of the site's databases.
    pub fn database(&mut self, kind: &str, values: Vec<Datum>) -> Answer {
        if let Some(what) = kind.strip_prefix("window-") {
            return Ok(self.about_windows(what, &values));
        }
        if let Some(what) = kind.strip_prefix("cache-") {
            return self.about_caches(what, values);
        }
        if let Some(what) = kind.strip_prefix("service-") {
            return Ok(self.about_services(what, &values));
        }
        if kind == "pick-read" {
            // A file the user chose for this page: the window reads it.
            let n = |i: usize| values.get(i).map_or(0.0, Datum::number).max(0.0) as u64;
            let bytes = self.fetcher.read_pick(n(0), n(1), n(2)).unwrap_or_default();
            return Ok(vec![Datum::Bytes(bytes)]);
        }
        if let Some(what) = kind.strip_prefix("pack-") {
            return self.about_packed(what, &values);
        }
        if let Some(what) = kind.strip_prefix("sound-") {
            let r = self.tunes.ask(what, &values, &self.home);
            // A graph's own track is the page's, like any other.
            if let ("add", Some("mouth"), Ok(l)) =
                (what, values.get(2).map(|v| v.text()), r.as_ref())
            {
                l.iter().for_each(|t| self.calls.owns(t.number() as u64));
            }
            return r;
        }
        if let Some(what) = kind.strip_prefix("call-") {
            return self.calls.ask(what, &values, &self.home, &self.page);
        }
        if kind == "film-can" {
            let can = |c: &Codec| Datum::Flag(crate::media::line::can(*c));
            return Ok(crate::media::CODECS.iter().map(can).collect());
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
        if let Some(v) = &self.version {
            a = v.heard(a)?;
        }
        if let Some(what) = a.kind.strip_prefix("ext-") {
            // Only from scripts of an extension.
            if let Some(s) = self.side.clone() {
                let what = what.to_string();
                s.all.heard(&s, &self.home, &what, a);
            }
            return None;
        }
        if let Some(what) = a.kind.strip_prefix("service-") {
            let what = what.to_string();
            self.serve(&what, a);
            return None;
        }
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
                "film" => self.open_film(a),
                "film-close" => self.ended(a.id),
                k if k.starts_with("film-") => {
                    let film = match self.beside.get(&a.id) {
                        Some(Beside::Film(f)) => f,
                        _ => return None,
                    };
                    if k == "film-add" {
                        film.wish(Wish::Add(piece_of(a, home.mail.work())));
                        return None;
                    }
                    let n = |i: usize| a.values.get(i).map_or(0.0, |v| v.number());
                    let time = |i: usize| (n(i) * 1e6).clamp(-9e18, 9e18) as i64;
                    let on = |i: usize| a.values.get(i) == Some(&Datum::Flag(true));
                    film.wish(match k {
                        "film-play" => Wish::Play(on(0)),
                        "film-seek" => Wish::Seek((n(0) * 1e6) as i64),
                        "film-sound" => Wish::Sound {
                            volume: n(0) as f32,
                            speed: n(1) as f32,
                            same_pitch: on(2),
                        },
                        "film-level" => Wish::Level(level(text(&a, 0))),
                        "film-frames" => Wish::Frames(on(0)),
                        "film-shelf" => Wish::Shelf(n(0) as u32, files_of(text(&a, 1))),
                        "film-cut" => Wish::Cut {
                            shelf: n(0) as u32,
                            request: n(1),
                            times: (time(2), time(3)),
                            work: home.mail.work(),
                        },
                        "film-reset" => Wish::Reset(n(0) as u32, files_of(text(&a, 1))),
                        "film-lasts" => Wish::Lasts(n(0)),
                        "film-all" => Wish::All(on(0)),
                        "film-tidy" => Wish::Tidy(time(0)),
                        _ => return None,
                    });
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

    /// What a page or worker asks of the service workers.
    fn serve(&mut self, what: &str, a: Ask) {
        let home = self.home.clone();
        let refuse = |why: &str| {
            let v = vec!["SecurityError".into(), why.into()];
            home.tell(a.id, "refused", v)
        };
        let key = self.fetcher.site_key(&self.page);
        let (Some(s), Some(key)) = (&self.services, key) else {
            return refuse("this page can't have service workers");
        };
        let client = self.fetcher.client().map(|c| &**c);
        let work = || home.mail.work();
        match what {
            "register" => s.register(
                &self.fetcher,
                &key,
                text(&a, 0),
                text(&a, 1),
                text(&a, 2) == "module",
                text(&a, 3),
                home.clone(),
                a.id,
                work(),
            ),
            "update" => s.update(&key, number(&a, 0), home.clone(), a.id, work()),
            "unregister" => {
                let gone = s.unregister(&key, number(&a, 0));
                home.tell(a.id, "done", vec![Datum::Flag(gone)]);
            }
            "listen" => {
                self.serves = true;
                s.listen(&key, client, &home, a.id);
            }
            "post" => s.post(&key, a.id, client, a.values),
            "claim" => {
                if let Some(v) = &self.version {
                    s.claim(v);
                }
            }
            "tell" => {
                let mut values = a.values;
                let rest = values.split_off(1.min(values.len()));
                if let (Some(v), Some(to)) = (&self.version, values.first()) {
                    s.say(v, to.text(), rest);
                }
            }
            _ => {}
        }
    }

    fn about_services(&self, what: &str, values: &[Datum]) -> Vec<Datum> {
        let text = |i: usize| values.get(i).map_or("", |v| v.text());
        let key = self.fetcher.site_key(&self.page);
        let (Some(s), Some(key)) = (&self.services, key) else {
            return Vec::new();
        };
        match (what, &self.version) {
            ("match", _) => {
                let url = Url::parse(text(0)).ok();
                let r = url.and_then(|u| s.matching(&key, &u));
                r.map_or(Vec::new(), |r| r.listed())
            }
            ("all", _) => {
                let all = s.registrations(&key);
                all.iter().flat_map(|r| r.listed()).collect()
            }
            ("controller", _) => {
                let by = self.fetcher.client().and_then(|c| c.controller());
                by.map_or(Vec::new(), |v| s.listed_version(&key, v.number()))
            }
            ("own", Some(v)) => s.own(v),
            ("clients", Some(v)) => {
                s.clients(v, text(0), values.get(1) == Some(&Datum::Flag(true)))
            }
            ("client", Some(v)) => s.client(v, text(0)),
            _ => Vec::new(),
        }
    }

    /// What `caches` keeps. A request is `method, url, headers`, and how
    /// loosely to look three flags after it.
    fn about_caches(&mut self, what: &str, values: Vec<Datum>) -> Answer {
        if self.caches.is_none() {
            let Some(site) = self.fetcher.site_key(&self.page) else {
                let why = "pages without a site keep nothing";
                return Err(("SecurityError".into(), why.into()));
            };
            self.caches = Some(self.fetcher.caches().of(&site));
        }
        let Some(all) = &self.caches else {
            return Ok(Vec::new());
        };
        let full = |why: String| ("QuotaExceededError".to_string(), why);
        let text = |i: usize| values.get(i).map_or("", |v| v.text());
        let on = |i: usize| values.get(i) == Some(&Datum::Flag(true));
        let cache = values.first().map(|v| v.number() as u64);
        let how = Loosely {
            search: on(4),
            method: on(5),
            vary: on(6),
        };
        let asked = headers_from(text(3));
        let request = (text(1), text(2), asked.as_slice());
        Ok(match what {
            "open" => vec![Datum::Number(all.cache(text(0)).map_err(full)? as f64)],
            "names" => {
                let names = all.names().into_iter();
                names
                    .flat_map(|(id, n)| [Datum::Number(id as f64), n.into()])
                    .collect()
            }
            "drop" => vec![Datum::Flag(all.delete_cache(text(0)))],
            // The requests and replies that fit, all of them without one.
            "find" => {
                let most = values.get(7).map_or(1.0, |v| v.number()) as usize;
                let cache = cache.filter(|c| *c != 0);
                let request = (!request.1.is_empty()).then_some(request);
                let found = all.find(cache, request, how, most.max(1));
                let one = |(id, e): (u64, Entry)| {
                    let lines = e.asked.iter().map(|(k, v)| format!("{k}:{v}\n"));
                    let lines: String = lines.collect();
                    let id = Datum::Number(id as f64);
                    [
                        id,
                        e.method.into(),
                        e.url.into(),
                        lines.into(),
                        e.reply.into(),
                    ]
                };
                found.into_iter().flat_map(one).collect()
            }
            "body" => match all.body(cache.unwrap_or(0)) {
                Some(b) => vec![Datum::Bytes(b)],
                None => Vec::new(),
            },
            "delete" => vec![Datum::Flag(all.delete(cache.unwrap_or(0), request, how))],
            "put" => {
                let entry = Entry {
                    method: text(1).into(),
                    url: text(2).into(),
                    asked,
                    reply: text(4).into(),
                    vary: text(5).into(),
                };
                let body = match values.into_iter().nth(6) {
                    Some(Datum::Bytes(b)) => b,
                    _ => Vec::new(),
                };
                all.put(cache.unwrap_or(0), entry, body).map_err(full)?;
                Vec::new()
            }
            _ => Vec::new(),
        })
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
                let one = office
                    .frames(n)
                    .find(|w| w.name == name && !name.is_empty());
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

    fn open_film(&mut self, a: Ask) {
        let films = self.beside.values();
        let many = films.filter(|b| matches!(b, Beside::Film(_))).count() >= MAX_FILMS;
        let on = |i: usize| a.values.get(i) == Some(&Datum::Flag(true));
        let screen = coggg_script::screen_of(a.id).filter(|_| on(5));
        let address = reel::Source::Address {
            url: text(&a, 0).to_string(),
            mode: text(&a, 1).to_string(),
            credentials: on(2),
            policy: text(&a, 3).to_string(),
        };
        let start = reel::Start {
            home: self.home.clone(),
            id: a.id,
            fetcher: self.fetcher.clone(),
            page: self.page.clone(),
            source: match text(&a, 1) {
                "pieces" => reel::Source::Pieces,
                _ => address,
            },
            level: level(text(&a, 4)),
            screen,
        };
        match Reel::open(start) {
            Ok(r) if !many => drop(self.beside.insert(a.id, Beside::Film(r))),
            _ => {
                let why = "the page has too many films".into();
                self.home.tell(a.id, "failed", vec![4.0.into(), why]);
            }
        }
    }

    /// The pictures of a film are shown in this size.
    pub fn size_film(&self, film: u64, (width, height): (u32, u32)) {
        if let Some(Beside::Film(f)) = self.beside.get(&film) {
            f.wish(Wish::Size(width, height));
        }
    }

    fn open_worker(&mut self, a: Ask) {
        let running = |b: &&Beside| matches!(b, Beside::Worker(_));
        let many = self.beside.values().filter(running).count() >= MAX_WORKERS;
        let plan = Plan {
            url: text(&a, 0).to_string(),
            module: text(&a, 1) == "module",
            name: text(&a, 2).to_string(),
            role: Role::Own,
            page: self.page.clone(),
            fetcher: self.fetcher.clone(),
        };
        match plan.start(Some(self.home.clone()), a.id, many) {
            Some(w) => drop(self.beside.insert(a.id, Beside::Worker(w))),
            None => self
                .home
                .tell(a.id, "failed", vec!["too many workers".into()]),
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
                    role: Role::Shared,
                    page: self.page.clone(),
                    fetcher: self.fetcher.clone(),
                };
                let Some(w) = plan.start(Some(self.home.clone()), a.id, false) else {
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

/// What a worker is there for.
#[derive(Clone)]
pub enum Role {
    /// The page or worker that made it.
    Own,
    /// All pages of the site.
    Shared,
    /// The site's requests.
    Service(Arc<Version>),
    /// An extension.
    Extension(Arc<Side>),
}

impl Role {
    fn service(&self) -> Option<&Arc<Version>> {
        match self {
            Role::Service(v) => Some(v),
            _ => None,
        }
    }

    fn side(&self) -> Option<&Arc<Side>> {
        match self {
            Role::Extension(s) => Some(s),
            _ => None,
        }
    }
}

/// A worker to be.
pub struct Plan {
    pub url: String,
    pub module: bool,
    pub name: String,
    pub role: Role,
    pub page: Url,
    pub fetcher: Fetcher,
}

/// Room for a worker's thread besides its scripts, which have their own.
const STACK: usize = 8 << 20;

impl Plan {
    /// `maker` hears of it under the number `id`, if somebody made it.
    pub fn start(self, maker: Option<Address>, id: u64, many: bool) -> Option<WorkerHold> {
        let plan = self;
        if many || WORKERS.load(Ordering::Relaxed) >= MOST_WORKERS {
            return None;
        }
        let hold = WorkerHold {
            mail: Default::default(),
            cancel: Default::default(),
        };
        let (mail, cancel) = (hold.mail.clone(), hold.cancel.clone());
        // Its maker waits for it while it works.
        let work = maker.as_ref().map(|m| m.mail.work());
        WORKERS.fetch_add(1, Ordering::Relaxed);
        let thread = std::thread::Builder::new()
            .name("worker".into())
            .stack_size(STACK);
        let spawned = thread.spawn(move || {
            let page = plan.page.clone();
            let to = maker.clone();
            // Its maker hears when it ends by itself.
            let own_end = maker.clone().filter(|_| matches!(plan.role, Role::Own));
            let version = plan.role.service().cloned();
            let side = plan.role.side().cloned();
            let own = mail.clone();
            let r = coggg_browser::crash::guard("running a worker", Some(&page), || {
                Worker::run(plan, maker, id, mail, cancel, work);
            });
            let why = r.err().map(|c| c.detail);
            if let (Some(w), Some(to)) = (&why, to) {
                to.tell(id, "failed", vec![w.clone().into()]);
            }
            if let Some(s) = side {
                s.all.ended(&s.ext, why);
            }
            if let Some(v) = version {
                v.ended(&own);
            }
            WORKERS.fetch_sub(1, Ordering::Relaxed);
            if let Some(to) = own_end {
                to.tell(id, "closed", Vec::new());
            }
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

impl coggg_script::Looks for Plain {
    fn picture(&self, _: NodeId) -> Option<(ImageStatus, bool)> {
        None
    }
    fn font(&self, name: &str, _: Option<NodeId>) -> Option<(FontSpec, String)> {
        let plain = coggg_engine::style::ComputedStyle::initial();
        let (cs, read) = coggg_engine::style::canvas_font(name, &plain)?;
        Some((cs.font(), read))
    }
    fn fonts(&self) -> Rc<FontSet> {
        self.0.clone()
    }
    fn font_count(&self) -> usize {
        0
    }
    fn decode(&self, bytes: &[u8]) -> Result<RgbaImage, String> {
        coggg_browser::images::decode(bytes, &Default::default())
    }
}

/// A worker at work, on its own thread.
struct Worker {
    script: PageScript,
    doc: coggg_engine::dom::Document,
    env: Env,
    begun: Instant,
    crew: Rc<RefCell<Crew>>,
    home: Address,
    fetcher: Fetcher,
    /// Who made it, unless it is a service worker.
    maker: Option<Address>,
    role: Role,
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
        maker: Option<Address>,
        id: u64,
        mail: Arc<Mailbox>,
        cancel: Arc<AtomicBool>,
        work: Option<crate::mail::Work>,
    ) {
        let Plan {
            url,
            module,
            name,
            role,
            page,
            fetcher,
        } = plan;
        let service = role.service().cloned();
        let fail = |why: String| {
            let why = format!("the worker {} could not begin: {why}", short(&url));
            if let Some(s) = role.side() {
                s.all.said(&s.ext, &why);
            }
            if let Some(m) = &maker {
                m.tell(id, "failed", vec![why.into()]);
            }
        };
        // A script made by the page itself counts as the page's; its address
        // stays out of sight, as it is all of its text.
        let own = url.starts_with("data:") || url.starts_with("blob:");
        let known = service.as_ref().and_then(|v| v.file(&url));
        let found = match (known, Url::parse(&url)) {
            (Some(text), Ok(u)) => Ok((u, text)),
            _ => read(&fetcher, &page, &url),
        };
        let (at, code) = match found {
            Ok(v) => v,
            Err(e) => return fail(e),
        };
        let here = if at.scheme() == "data" {
            format!("blob:{}/{:012x}", page.site_text(), coggg_script::unique())
        } else {
            at.to_string()
        };
        let site = if own { page.clone() } else { at.clone() };
        // To service workers it is somebody of its own, whose requests they
        // see; one made by the page itself is whose the page is.
        let fetcher = match (&role, own, fetcher.client()) {
            (Role::Service(_) | Role::Extension(_), ..) => fetcher,
            (_, true, Some(c)) => {
                let new = fetcher.new_client(new_id(), &c.url, kind_of(&role));
                if let Some(n) = &new {
                    n.set_controller(c.controller());
                }
                fetcher.of_client(new)
            }
            _ => fetcher.of_client(fetcher.new_client(new_id(), &at, kind_of(&role))),
        };
        let loads = (fetcher.clone(), page.clone());
        let home = Address { mail, page: 0 };
        let mut crew = Crew::new(home.clone(), fetcher.clone(), site, 0);
        crew.version = service.clone();
        crew.side = role.side().cloned();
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
            if let Some(up) = &up {
                up.tell(id, kind, values.collect());
            }
            None
        };
        let keeper = crew.clone();
        let db = move |kind: &str, values| keeper.borrow_mut().database(kind, values);
        let env = Env {
            origin: page.site_text(),
            ask: Some(Now(Rc::new(ask))),
            db: Some(Db(Rc::new(db))),
            url: here.clone(),
            base: own.then(|| page.to_string()),
            looks: Some(LooksOf(Rc::new(Plain(Rc::new(FontSet::new()))))),
            load: Some(Load(Rc::new({
                let service = service.clone();
                move |u| read_for(service.as_deref(), &loads.0, &loads.1, u).map(|r| r.1)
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
            role: role.clone(),
            id,
            page,
            cancel: cancel.clone(),
            fetches: HashMap::new(),
            first: module.then(|| (here.clone(), code.clone())),
            closing: false,
        };
        let kind = kind_of(&role);
        let out = w.script.become_worker(w.env.clone(), kind, &name, cancel);
        w.apply(out);
        if let Some(s) = role.side() {
            let env = w.now();
            let out = w.script.extension(&mut w.doc, env, &s.all.info(s));
            w.apply(out);
        }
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
        let broken = !out.errors.is_empty();
        w.apply(out);
        if service.is_some() && broken {
            return;
        }
        w.go_on(work);
    }

    fn now(&self) -> Env {
        Env {
            now_ms: self.begun.elapsed().as_secs_f64() * 1000.0,
            ..self.env.clone()
        }
    }

    /// Until nobody wants it any more.
    fn go_on(&mut self, mut work: Option<crate::mail::Work>) {
        let mut quiet = Instant::now();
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
                if let (None, Some(m)) = (&work, &self.maker) {
                    work = Some(m.mail.work());
                }
                self.read(l);
                quiet = Instant::now();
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
                let mut left = Duration::from_micros((left * 1000.0) as u64 + 1);
                if let Role::Service(v) = &self.role {
                    if quiet.elapsed() >= IDLE && self.fetches.is_empty() {
                        if v.may_end() {
                            return;
                        }
                        quiet = Instant::now();
                    }
                    left = left.min(IDLE);
                }
                if let Role::Extension(s) = &self.role {
                    if quiet.elapsed() >= IDLE && self.fetches.is_empty() {
                        if s.all.may_end(&s.ext) {
                            return;
                        }
                        quiet = Instant::now();
                    }
                    left = left.min(IDLE);
                }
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
                let part = part.take();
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
            What::Wish(_) => return,
            What::Painted => {
                if let Some(m) = &self.maker {
                    m.send(self.id, What::Painted);
                }
                return;
            }
        };
        self.apply(out);
    }

    fn apply(&mut self, out: Outcome) {
        let lines = out.console.into_iter().map(|l| ("log", l));
        for (kind, line) in lines.chain(out.errors.into_iter().map(|e| ("error", e))) {
            if let Some(m) = &self.maker {
                m.tell(self.id, "said", vec![kind.into(), line.into()]);
            } else if let Role::Service(v) = &self.role {
                let all = self.crew.borrow().services.clone();
                all.into_iter().for_each(|s| s.said(v, kind, line.clone()));
            } else if let Role::Extension(s) = &self.role {
                s.all.said(&s.ext, &line);
            }
        }
        if let Some(m) = self.maker.as_ref().filter(|_| out.painted) {
            m.send(self.id, What::Painted);
        }
        for id in out.aborted {
            if let Some(stop) = self.fetches.remove(&id) {
                stop.store(true, Ordering::Relaxed);
            }
        }
        for f in out.fetches {
            let stop = Arc::new(AtomicBool::new(false));
            self.fetches.insert(f.id, stop.clone());
            let id = f.id;
            let request = request_of(f);
            let (fetcher, page, home) =
                (self.fetcher.clone(), self.page.clone(), self.home.clone());
            let cancel = self.cancel.clone();
            let run = move || {
                fetcher.script_stream(&page, &request, &mut |part| {
                    if stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
                        return false;
                    }
                    let (part, more) = Waiting::new(part);
                    home.send(id, What::Fetch(part));
                    more
                });
            };
            if std::thread::Builder::new().spawn(run).is_err() {
                let failed = ScriptPart::Failed("no thread for the request".into());
                self.home.send(id, What::Fetch(Waiting::new(failed).0));
            }
        }
        self.closing |= out.asks.iter().any(|a| a.kind == "close");
        for m in out.load_modules {
            let file = match self.first.take_if(|f| f.0 == m) {
                Some(f) => Ok(f),
                None => {
                    let service = self.role.service().map(|v| &**v);
                    read_for(service, &self.fetcher, &self.page, &m)
                        .map(|(u, t)| (u.to_string(), t))
                }
            };
            let env = self.now();
            let out = self.script.module_arrived(&mut self.doc, env, &m, file);
            self.apply(out);
        }
    }
}

/// A script's request the way the network takes it.
pub fn request_of(f: FetchCall) -> ScriptRequest {
    let [mode, redirect, credentials, cache, referrer, policy] = f.how;
    ScriptRequest {
        url: f.url,
        method: f.method,
        headers: f.headers,
        body: f.body,
        include_credentials: f.include_credentials,
        how: How {
            mode,
            redirect,
            credentials,
            cache,
            destination: String::new(),
            referrer,
            policy,
        },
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
            kind: r.kind,
            redirected: r.redirected,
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
    let (at, text) = read_any(fetcher, page, url, "worker")?;
    // What is at a `blob:` address was found for the page's own site.
    if !matches!(at.scheme(), "data" | "blob" | "file") && at.site() != page.site() {
        return Err("it belongs to another site".into());
    }
    Ok((at, text))
}

fn kind_of(r: &Role) -> &'static str {
    match r {
        Role::Own => "worker",
        Role::Shared => "sharedworker",
        Role::Service(_) | Role::Extension(_) => "service",
    }
}

/// The same for a service worker, which has the files it began with for as
/// long as it lives.
fn read_for(
    v: Option<&Version>,
    fetcher: &Fetcher,
    page: &Url,
    url: &str,
) -> Result<(Url, String), String> {
    let Some(v) = v else {
        return read_any(fetcher, page, url, "script");
    };
    if let (Some(text), Ok(u)) = (v.file(url), Url::parse(url)) {
        return Ok((u, text));
    }
    if !v.still_growing() {
        return Err("it wasn't asked for when the service worker was installed".into());
    }
    let (at, text) = read_any(fetcher, page, url, "script")?;
    v.add_file(url, &text);
    Ok((at, text))
}

/// A script or module a worker asks for.
fn read_any(
    fetcher: &Fetcher,
    page: &Url,
    url: &str,
    destination: &'static str,
) -> Result<(Url, String), String> {
    let u = Url::parse(url).map_err(|e| e.to_string())?;
    if !matches!(
        u.scheme(),
        "http" | "https" | "data" | "blob" | "file" | "coggg" | coggg_browser::extensions::SCHEME
    ) {
        return Err(format!("\"{}:\" addresses have no scripts", u.scheme()));
    }
    let opts = coggg_browser::FetchOptions {
        first_party: Some(page.clone()),
        destination,
        // A script asked for it.
        own: coggg_browser::csp::Own {
            trusted: true,
            ..Default::default()
        },
        ..Default::default()
    };
    fetcher
        .fetch_script_at(&u, &opts)
        .map_err(|e| e.to_string())
}
