//! Service workers (3.3): scripts of a site that run without a page and may
//! answer the site's requests, so that it works without a network. Here is
//! who they are, how a new one takes the place of an old one, and how they
//! are asked. They run as other workers do ([`crate::crew`]), begin when
//! there is something for them and end when there hasn't been for a while.

use crate::crew::{Plan, Role, WorkerHold};
use crate::mail::{Address, Letter, Mailbox, Work};
use coggg_browser::caches::{escape, headers_from, unescape};
use coggg_browser::clients::{Behalf, Client, Controller, Guide, Said, Wanted};
use coggg_browser::framed::Framed;
use coggg_browser::net::Seed;
use coggg_browser::scriptnet::{How, ScriptPart, ScriptRequest, ScriptResponse};
use coggg_browser::sitefiles::{Folder, SiteFiles};
use coggg_browser::Fetcher;
use coggg_script::{unique, Ask, Datum};
use std::any::Any;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};
use url::Url;

/// How long one waits for something to do before it ends.
pub const IDLE: Duration = Duration::from_secs(30);
/// Longest it may take over an event, and over the next piece of a reply.
const LONGEST: Duration = Duration::from_secs(300);
const REPLY: Duration = Duration::from_secs(120);
/// How often a page of the site makes CoGgg look for a new version.
const LOOK_AGAIN: Duration = Duration::from_secs(1);
const MOST_REGISTRATIONS: usize = 1000;
/// Most messages kept for a page that doesn't listen yet.
const MOST_EARLY: usize = 1000;

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Parsed,
    Installing,
    Installed,
    Activating,
    Activated,
    Redundant,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            State::Parsed => "parsed",
            State::Installing => "installing",
            State::Installed => "installed",
            State::Activating => "activating",
            State::Activated => "activated",
            State::Redundant => "redundant",
        }
    }
}

/// Word from a service worker about something it was asked.
enum Heard {
    Part(ScriptPart),
    Nothing,
    Done(bool),
}

/// One version of a service worker.
pub struct Version {
    pub id: u64,
    pub url: Url,
    pub module: bool,
    pub registration: Weak<Registration>,
    /// Its script and all it imports.
    files: Mutex<Vec<(String, String)>>,
    state: Mutex<State>,
    changed: Condvar,
    /// It has something to say about requests.
    listens: AtomicBool,
    /// It doesn't want to wait until the old one's pages are gone.
    skips: AtomicBool,
    running: Mutex<Option<WorkerHold>>,
    calls: Mutex<HashMap<u64, Sender<Heard>>>,
}

/// What a site registered for some of its addresses.
pub struct Registration {
    pub id: u64,
    pub key: String,
    pub scope: Url,
    framed: Option<Arc<Framed>>,
    services: Weak<Services>,
    /// One thing at a time.
    job: Mutex<()>,
    now: Mutex<Now>,
}

#[derive(Default)]
struct Now {
    installing: Option<Arc<Version>>,
    waiting: Option<Arc<Version>>,
    active: Option<Arc<Version>>,
    /// Which files may come from the browser's cache.
    via: String,
    looked: Option<Instant>,
    gone: bool,
}

struct Listener {
    key: String,
    home: Address,
    id: u64,
}

struct Here {
    client: Weak<Client>,
    /// Its scripts, once they run.
    home: Option<Address>,
    early: Vec<(&'static str, Vec<Datum>)>,
}

#[derive(Default)]
struct Inside {
    loaded: bool,
    all: Vec<Arc<Registration>>,
    clients: HashMap<String, Here>,
    listeners: Vec<Listener>,
}

/// All of one profile.
pub struct Services {
    me: Weak<Services>,
    seed: Seed,
    /// Where registrations are kept: the profile's folder, or (in a room)
    /// the window's folder for the room's site.
    files: Option<Arc<dyn SiteFiles>>,
    inside: Mutex<Inside>,
}

/// An error's name and what it says.
pub type Refused = (&'static str, String);

fn refuse<T>(name: &'static str, why: impl Into<String>) -> Result<T, Refused> {
    Err((name, why.into()))
}

impl Version {
    pub fn state(&self) -> State {
        *guard(&self.state)
    }

    fn listed(&self) -> [Datum; 3] {
        [
            Datum::Number(self.id as f64),
            self.url.as_str().into(),
            self.state().name().into(),
        ]
    }

    /// A file of it, if it is known.
    pub fn file(&self, url: &str) -> Option<String> {
        let files = guard(&self.files);
        files.iter().find(|f| f.0 == url).map(|f| f.1.clone())
    }

    /// Whether files it asks for now belong to it.
    pub fn still_growing(&self) -> bool {
        matches!(self.state(), State::Parsed | State::Installing)
    }

    pub fn add_file(&self, url: &str, text: &str) {
        let mut files = guard(&self.files);
        if !files.iter().any(|f| f.0 == url) {
            files.push((url.to_string(), text.to_string()));
        }
    }

    fn fetcher(&self) -> Option<Fetcher> {
        self.registration.upgrade()?.fetcher()
    }

    /// Leave word for it; it begins if it doesn't run.
    fn post(self: &Arc<Self>, kind: &'static str, values: Vec<Datum>) -> Result<(), String> {
        let mut running = guard(&self.running);
        if running.is_none() {
            let fetcher = self.fetcher().ok_or("its profile is closed")?;
            *running = Some(Plan::service(self.clone(), fetcher).ok_or("too many workers")?);
        }
        if let Some(w) = running.as_ref() {
            w.put(Letter::news(0, kind, values));
        }
        Ok(())
    }

    /// Its thread is about to end for want of work. Not if word came just
    /// now.
    pub fn may_end(&self) -> bool {
        let mut running = guard(&self.running);
        if !guard(&self.calls).is_empty() || running.as_ref().is_some_and(|w| w.has_mail()) {
            return false;
        }
        *running = None;
        true
    }

    /// The thread with this box is gone: nobody is to wait for it.
    pub fn ended(&self, mail: &Arc<Mailbox>) {
        let mut running = guard(&self.running);
        if running.as_ref().is_some_and(|w| w.has_box(mail)) {
            *running = None;
            guard(&self.calls).clear();
        }
    }

    fn stop(&self) {
        let old = guard(&self.running).take();
        drop(old);
        guard(&self.calls).clear();
    }

    fn call(
        self: &Arc<Self>,
        kind: &'static str,
        values: Vec<Datum>,
    ) -> Result<(u64, Receiver<Heard>), String> {
        let id = unique();
        let (tell, hear) = channel();
        guard(&self.calls).insert(id, tell);
        let mut all = vec![Datum::Number(id as f64)];
        all.extend(values);
        if let Err(e) = self.post(kind, all) {
            guard(&self.calls).remove(&id);
            return Err(e);
        }
        Ok((id, hear))
    }

    /// Have it run through an event, with all it wants to wait for. Whether
    /// that went well.
    fn event(self: &Arc<Self>, kind: &'static str, values: Vec<Datum>) -> bool {
        let Ok((id, hear)) = self.call(kind, values) else {
            return false;
        };
        let until = Instant::now() + LONGEST;
        loop {
            match hear.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(Heard::Done(ok)) => return ok,
                Ok(_) => continue,
                Err(_) => {
                    guard(&self.calls).remove(&id);
                    return false;
                }
            }
        }
    }

    /// Begin it for the first time; whether its script ran without errors.
    fn begin(self: &Arc<Self>) -> Result<(), String> {
        let (_, hear) = self.call("service-begun", Vec::new())?;
        match hear.recv_timeout(LONGEST) {
            Ok(Heard::Done(true)) => Ok(()),
            _ => Err("its script has an error".into()),
        }
    }

    /// Wait until it is ready to answer.
    fn ready(&self) -> bool {
        let until = Instant::now() + LONGEST;
        let mut state = guard(&self.state);
        while *state == State::Activating && Instant::now() < until {
            let left = until.saturating_duration_since(Instant::now());
            let r = self.changed.wait_timeout(state, left);
            state = r.unwrap_or_else(|e| e.into_inner()).0;
        }
        matches!(*state, State::Activated | State::Redundant)
    }

    /// Its script asks for something. What isn't for this comes back.
    pub fn heard(self: &Arc<Self>, a: Ask) -> Option<Ask> {
        let Some(what) = a.kind.strip_prefix("service-") else {
            return Some(a);
        };
        let text = |i: usize| a.values.get(i).map_or("", |v| v.text());
        let tell = |h: Heard| {
            if let Some(s) = guard(&self.calls).get(&a.id) {
                let _ = s.send(h);
            }
        };
        match what {
            "head" => {
                let headers = headers_from(text(5));
                let kind = headers.iter().find(|h| h.0 == "content-type");
                let head = ScriptResponse {
                    status: a.values.first().map_or(0, |v| v.number() as u16),
                    status_text: text(1).into(),
                    url: text(2).into(),
                    content_type: kind.map_or(String::new(), |h| h.1.clone()),
                    kind: text(3).into(),
                    redirected: a.values.get(4) == Some(&Datum::Flag(true)),
                    headers,
                    body: Vec::new(),
                };
                tell(Heard::Part(ScriptPart::Head(head)));
            }
            "body" => {
                if let Some(Datum::Bytes(b)) = a.values.first() {
                    tell(Heard::Part(ScriptPart::Body(b.clone())));
                }
            }
            "end" => tell(Heard::Part(ScriptPart::End)),
            "fail" => tell(Heard::Part(ScriptPart::Failed(text(0).into()))),
            "none" => tell(Heard::Nothing),
            "done" => {
                tell(Heard::Done(a.values.first() == Some(&Datum::Flag(true))));
                guard(&self.calls).remove(&a.id);
            }
            "listens" => self.listens.store(true, Ordering::Relaxed),
            "skip" => {
                self.skips.store(true, Ordering::Relaxed);
                if let Some(r) = self.registration.upgrade() {
                    r.later(|r| r.try_activate());
                }
            }
            _ => return Some(a),
        }
        None
    }

    fn become_(&self, s: State) {
        *guard(&self.state) = s;
        self.changed.notify_all();
        if let Some(r) = self.registration.upgrade() {
            r.tell_all(
                "state",
                vec![Datum::Number(self.id as f64), s.name().into()],
            );
        }
        if s == State::Redundant {
            self.stop();
        }
    }
}

/// A version as others ask it: they have a share in it.
struct Asked(Arc<Version>);

impl Controller for Asked {
    fn number(&self) -> u64 {
        self.0.id
    }

    fn answer(&self, w: Wanted, on: &mut dyn FnMut(ScriptPart) -> bool) -> Said {
        let v = &self.0;
        if !v.listens.load(Ordering::Relaxed) || !v.ready() {
            return Said::Nothing;
        }
        let lines = w.headers.iter().map(|(k, v)| format!("{k}:{v}\n"));
        let values = vec![
            w.url.into(),
            w.method.into(),
            lines.collect::<String>().into(),
            w.body.map_or(Datum::None, Datum::Bytes),
            w.how.mode.into(),
            w.how.credentials.into(),
            w.how.redirect.into(),
            w.how.cache.into(),
            w.how.destination.into(),
            w.client.into(),
            w.resulting.into(),
            Datum::Flag(w.reload),
        ];
        let Ok((_, hear)) = v.call("service-fetch", values) else {
            return Said::Nothing;
        };
        let mut said = false;
        loop {
            match hear.recv_timeout(REPLY) {
                Ok(Heard::Nothing) => return Said::Nothing,
                Ok(Heard::Part(p)) => {
                    said = true;
                    let last = matches!(p, ScriptPart::End | ScriptPart::Failed(_));
                    if !on(p) || last {
                        return Said::Something;
                    }
                }
                // Those who asked for more hear of nothing any more.
                Ok(Heard::Done(_)) => continue,
                // It was stopped, or fell over: the network is still there.
                Err(RecvTimeoutError::Disconnected) if !said => return Said::Nothing,
                Err(_) => {
                    on(ScriptPart::Failed(
                        "the service worker didn't answer".into(),
                    ));
                    return Said::Something;
                }
            }
        }
    }
}

impl Registration {
    fn fetcher(&self) -> Option<Fetcher> {
        let f = self.services.upgrade()?.seed.grow()?;
        Some(f.on_behalf(&Behalf {
            framed: self.framed.clone(),
            client: None,
            ..Default::default()
        }))
    }

    /// `[id, scope, via, three times (id, url, state)]`
    pub fn listed(&self) -> Vec<Datum> {
        let now = guard(&self.now);
        let mut out = vec![
            Datum::Number(self.id as f64),
            self.scope.as_str().into(),
            now.via.as_str().into(),
        ];
        for v in [&now.installing, &now.waiting, &now.active] {
            match v {
                Some(v) => out.extend(v.listed()),
                None => out.extend([Datum::Number(0.0), "".into(), "".into()]),
            }
        }
        out
    }

    fn newest(&self) -> Option<Arc<Version>> {
        let now = guard(&self.now);
        let all = [&now.installing, &now.waiting, &now.active];
        let one = all.into_iter().flatten().next();
        one.cloned()
    }

    fn tell_all(&self, kind: &'static str, values: Vec<Datum>) {
        if let Some(s) = self.services.upgrade() {
            let mut all = vec![Datum::Number(self.id as f64)];
            all.extend(values);
            s.tell_all(&self.key, kind, &all);
        }
    }

    fn changed(&self) {
        if let Some(s) = self.services.upgrade() {
            s.tell_all(&self.key, "registration", &self.listed());
        }
    }

    /// Do something on a thread of its own.
    fn later(self: &Arc<Self>, f: impl FnOnce(&Arc<Registration>) + Send + 'static) {
        let me = self.clone();
        let _ = std::thread::Builder::new()
            .name("service".into())
            .spawn(move || f(&me));
    }

    /// Its script, as the server has it now, and the scope that allows.
    fn read_script(&self, f: &Fetcher, url: &Url) -> Result<(String, String), Refused> {
        let request = ScriptRequest {
            url: url.to_string(),
            method: "GET".into(),
            headers: vec![("service-worker".into(), "script".into())],
            body: None,
            include_credentials: true,
            how: How {
                mode: "same-origin".into(),
                redirect: "manual".into(),
                ..Default::default()
            },
        };
        let wrong = |why: String| {
            let why = format!("the script {url} {why}");
            Err::<(String, String), Refused>(("TypeError", why))
        };
        let r = match f.script_request(url, &request) {
            Ok(r) => r,
            Err(e) => return wrong(format!("couldn't be loaded: {e}")),
        };
        if r.kind == "opaqueredirect" {
            return refuse(
                "SecurityError",
                format!("the script {url} is somewhere else"),
            );
        }
        if !(200..300).contains(&r.status) {
            return wrong(format!("couldn't be loaded: the server said {}", r.status));
        }
        let kind = r.content_type.split(';').next().unwrap_or("").trim();
        let kind = kind.to_ascii_lowercase();
        if !(kind.ends_with("/javascript")
            || kind.ends_with("/x-javascript")
            || kind.ends_with("/ecmascript"))
        {
            let why = format!("the script {url} is \"{kind}\", not JavaScript");
            return refuse("SecurityError", why);
        }
        let allowed = r
            .headers
            .iter()
            .find(|h| h.0.eq_ignore_ascii_case("service-worker-allowed"));
        let allowed = allowed.map_or("./", |h| h.1.trim());
        let most = url
            .join(allowed)
            .map_or("/".into(), |u| u.path().to_string());
        Ok((String::from_utf8_lossy(&r.body).into_owned(), most))
    }

    /// Register or update: see to it that the newest version is the one the
    /// server has. `tell` hears of it as soon as there is something to tell.
    fn install(
        self: &Arc<Self>,
        url: Url,
        module: bool,
        tell: &mut dyn FnMut(Result<Vec<Datum>, Refused>),
    ) {
        let Some(f) = self.fetcher() else { return };
        guard(&self.now).looked = Some(Instant::now());
        let newest = self.newest();
        let found = self.read_script(&f, &url).and_then(|(text, most)| {
            if self.scope.path().starts_with(&most) {
                Ok(text)
            } else {
                let why = format!("{} is outside of what {url} may have, {most}", self.scope);
                refuse("SecurityError", why)
            }
        });
        let text = match found {
            Ok(t) => t,
            Err(e) => {
                self.forget_if_empty();
                return tell(Err(e));
            }
        };
        if let Some(v) = &newest {
            if v.url == url && v.module == module && self.same_files(&f, v, &text) {
                return tell(Ok(self.listed()));
            }
        }
        let v = Arc::new(Version {
            id: unique(),
            url: url.clone(),
            module,
            registration: Arc::downgrade(self),
            files: Mutex::new(vec![(url.to_string(), text)]),
            state: Mutex::new(State::Parsed),
            changed: Condvar::new(),
            listens: AtomicBool::new(false),
            skips: AtomicBool::new(false),
            running: Mutex::new(None),
            calls: Default::default(),
        });
        if let Err(e) = v.begin() {
            v.stop();
            self.forget_if_empty();
            return tell(Err(("TypeError", format!("{url}: {e}"))));
        }
        *guard(&v.state) = State::Installing;
        guard(&self.now).installing = Some(v.clone());
        if let Some(s) = self.services.upgrade() {
            s.add(self);
        }
        tell(Ok(self.listed()));
        self.changed();
        self.tell_all("updatefound", Vec::new());
        let fine = v.event("service-install", Vec::new());
        let old = {
            let mut now = guard(&self.now);
            now.installing = None;
            match fine && !now.gone {
                true => now.waiting.replace(v.clone()),
                false => None,
            }
        };
        if let Some(o) = old {
            o.become_(State::Redundant);
        }
        self.changed();
        if !fine {
            v.become_(State::Redundant);
            return self.forget_if_empty();
        }
        v.become_(State::Installed);
        self.save();
        self.activate();
    }

    /// Whether all files of a version are still what the server has.
    fn same_files(&self, f: &Fetcher, v: &Version, text: &str) -> bool {
        let files = guard(&v.files).clone();
        files.iter().enumerate().all(|(i, (url, old))| {
            if i == 0 {
                return old == text;
            }
            let Ok(u) = Url::parse(url) else { return true };
            let opts = coggg_browser::FetchOptions {
                first_party: Some(self.scope.clone()),
                reload: guard(&self.now).via != "all",
                ..Default::default()
            };
            // What can't be reached now counts as unchanged.
            f.fetch_script_at(&u, &opts).map_or(true, |n| n.1 == *old)
        })
    }

    fn forget_if_empty(&self) {
        if self.newest().is_none() {
            if let Some(s) = self.services.upgrade() {
                guard(&s.inside).all.retain(|r| r.id != self.id);
            }
        }
    }

    fn try_activate(self: &Arc<Self>) {
        let _one = guard(&self.job);
        self.activate();
    }

    /// Put the version that waits in the place of the active one, if nobody
    /// uses that any more.
    fn activate(self: &Arc<Self>) {
        let Some(s) = self.services.upgrade() else {
            return;
        };
        let before = guard(&self.now).active.clone();
        let used = before.is_some_and(|a| s.is_used(a.id));
        let (new, old) = {
            let mut now = guard(&self.now);
            let Some(w) = now.waiting.clone() else { return };
            if used && !w.skips.load(Ordering::Relaxed) {
                return;
            }
            now.waiting = None;
            (w.clone(), now.active.replace(w))
        };
        *guard(&new.state) = State::Activating;
        self.changed();
        new.become_(State::Activating);
        if let Some(o) = &old {
            s.hand_over(o.id, &new);
            o.become_(State::Redundant);
        }
        // Whatever it makes of the event, it is the active one then.
        new.event("service-activate", Vec::new());
        new.become_(State::Activated);
        self.save();
    }

    fn save(&self) {
        if let Some(s) = self.services.upgrade() {
            s.save(self);
        }
    }

    /// Look for a new version, if nobody did just now.
    fn look_again(self: &Arc<Self>) {
        if guard(&self.now)
            .looked
            .is_some_and(|l| l.elapsed() < LOOK_AGAIN)
        {
            return;
        }
        self.later(|r| {
            let _one = guard(&r.job);
            if let Some(v) = r.newest() {
                r.install(v.url.clone(), v.module, &mut |_| {});
            }
        });
    }
}

impl Services {
    /// Give a profile its service workers.
    pub fn attach(fetcher: &Fetcher) {
        if fetcher.guide().is_some() {
            return;
        }
        let files: Option<Arc<dyn SiteFiles>> = match fetcher.link() {
            Some(_) => fetcher.room_files("services"),
            None => fetcher
                .profile_dir()
                .map(|d| Arc::new(Folder(d.join("services"))) as Arc<dyn SiteFiles>),
        };
        fetcher.set_guide(Arc::new_cyclic(|me| Services {
            me: me.clone(),
            seed: fetcher.seed(),
            files,
            inside: Default::default(),
        }));
    }

    pub fn of(fetcher: &Fetcher) -> Option<Arc<Services>> {
        fetcher.guide()?.any().downcast().ok()
    }

    fn open(&self) -> MutexGuard<'_, Inside> {
        let mut i = guard(&self.inside);
        if !i.loaded {
            i.loaded = true;
            let names = self.files.as_ref().map(|f| f.list()).unwrap_or_default();
            for (name, _) in names {
                let bytes = self.files.as_ref().and_then(|f| f.read(&name));
                let text = bytes
                    .and_then(|b| String::from_utf8(b).ok())
                    .unwrap_or_default();
                if let Some(r) = self.read(&text) {
                    i.all.push(r);
                }
            }
        }
        i
    }

    fn file(&self, r: &Registration) -> Option<String> {
        // Those in frames of other sites go with the program.
        self.files.as_ref().filter(|_| r.framed.is_none())?;
        let name = [r.key.as_str(), r.scope.as_str()].join("\n");
        Some(coggg_browser::databases::file_name(&name))
    }

    fn save(&self, r: &Registration) {
        let Some(file) = self.file(r) else { return };
        let mut out = format!("CoGgg service 1\nkey\t{}\n", escape(&r.key));
        {
            let now = guard(&r.now);
            if now.gone {
                return;
            }
            out += &format!("scope\t{}\nvia\t{}\n", r.scope, escape(&now.via));
            for (what, v) in [("active", &now.active), ("waiting", &now.waiting)] {
                let Some(v) = v else { continue };
                let listens = v.listens.load(Ordering::Relaxed);
                out += &format!("{what}\t{}\t{}\n", v.module, listens);
                for (url, text) in guard(&v.files).iter() {
                    out += &format!("file\t{}\t{}\n", escape(url), escape(text));
                }
            }
        }
        if let Some(files) = &self.files {
            let _ = files.replace(&file, out.as_bytes());
        }
    }

    fn read(&self, text: &str) -> Option<Arc<Registration>> {
        let mut lines = text.lines();
        if lines.next()? != "CoGgg service 1" {
            return None;
        }
        let (mut key, mut scope) = (None, None);
        let mut via = String::new();
        let mut versions = Vec::new();
        for l in lines {
            match l.split('\t').collect::<Vec<_>>().as_slice() {
                ["key", k] => key = Some(unescape(k)),
                ["scope", s] => scope = Url::parse(s).ok(),
                ["via", v] => via = unescape(v),
                [what @ ("active" | "waiting"), module, listens] => {
                    versions.push((*what, *module == "true", *listens == "true", Vec::new()))
                }
                ["file", url, text] => {
                    let f = (unescape(url), unescape(text));
                    versions.last_mut()?.3.push(f);
                }
                _ => return None,
            }
        }
        let r = Arc::new(Registration {
            id: unique(),
            key: key?,
            scope: scope?,
            framed: None,
            services: self.me.clone(),
            job: Mutex::new(()),
            now: Mutex::new(Now {
                via,
                ..Default::default()
            }),
        });
        for (what, module, listens, files) in versions {
            let active = what == "active";
            let v = Arc::new(Version {
                id: unique(),
                url: Url::parse(&files.first()?.0).ok()?,
                module,
                registration: Arc::downgrade(&r),
                files: Mutex::new(files),
                state: Mutex::new(if active {
                    State::Activated
                } else {
                    State::Installed
                }),
                changed: Condvar::new(),
                listens: AtomicBool::new(listens),
                skips: AtomicBool::new(false),
                running: Mutex::new(None),
                calls: Default::default(),
            });
            let mut now = guard(&r.now);
            if active {
                now.active = Some(v);
            } else {
                now.waiting = Some(v);
            }
        }
        r.newest().is_some().then_some(r)
    }

    fn add(&self, r: &Arc<Registration>) {
        let mut i = self.open();
        if !i.all.iter().any(|x| x.id == r.id) {
            i.all.push(r.clone());
        }
    }

    /// The registration whose scope is the closest around an address.
    pub fn matching(&self, key: &str, url: &Url) -> Option<Arc<Registration>> {
        let mut at = url.clone();
        at.set_fragment(None);
        let all = self.registrations(key).into_iter();
        all.filter(|r| at.as_str().starts_with(r.scope.as_str()))
            .max_by_key(|r| r.scope.as_str().len())
    }

    pub fn registrations(&self, key: &str) -> Vec<Arc<Registration>> {
        let mut all: Vec<_> = {
            let i = self.open();
            i.all.iter().filter(|r| r.key == key).cloned().collect()
        };
        // Not those whose first version is still to come.
        all.retain(|r| r.newest().is_some());
        all
    }

    fn registration(&self, key: &str, id: u64) -> Option<Arc<Registration>> {
        let i = self.open();
        i.all.iter().find(|r| r.key == key && r.id == id).cloned()
    }

    fn version(&self, key: &str, id: u64) -> Option<Arc<Version>> {
        self.registrations(key).iter().find_map(|r| {
            let now = guard(&r.now);
            let all = [&now.installing, &now.waiting, &now.active];
            let one = all.into_iter().flatten().find(|v| v.id == id);
            one.cloned()
        })
    }

    pub fn listed_version(&self, key: &str, id: u64) -> Vec<Datum> {
        let v = self.version(key, id);
        v.map_or(Vec::new(), |v| v.listed().to_vec())
    }

    fn living(&self) -> Vec<Arc<Client>> {
        let i = guard(&self.inside);
        i.clients
            .values()
            .filter_map(|c| c.client.upgrade())
            .collect()
    }

    fn is_used(&self, version: u64) -> bool {
        let by = |c: &Arc<Client>| c.controller().is_some_and(|v| v.number() == version);
        self.living().iter().any(by)
    }

    /// The pages of one version belong to another from now on.
    fn hand_over(&self, old: u64, new: &Arc<Version>) {
        for c in self.living() {
            if c.controller().is_some_and(|v| v.number() == old) {
                self.control(&c, new);
            }
        }
    }

    fn control(&self, c: &Arc<Client>, v: &Arc<Version>) {
        c.set_controller(Some(Arc::new(Asked(v.clone()))));
        self.tell(&c.id, "controller", v.listed().to_vec());
    }

    /// Tell one page or worker something.
    fn tell(&self, client: &str, kind: &'static str, values: Vec<Datum>) {
        let mut i = guard(&self.inside);
        let Some(c) = i.clients.get_mut(client) else {
            return;
        };
        let home = c.home.clone();
        let at = home.as_ref().and_then(|h| {
            let l = i.listeners.iter().find(|l| l.home.is(h))?;
            Some((l.home.clone(), l.id))
        });
        match at {
            Some((home, id)) => home.tell(id, kind, values),
            None => {
                if let Some(c) = i.clients.get_mut(client) {
                    if c.early.len() < MOST_EARLY {
                        c.early.push((kind, values));
                    }
                }
            }
        }
    }

    /// Tell all pages and workers of a site that listen.
    fn tell_all(&self, key: &str, kind: &'static str, values: &[Datum]) {
        let i = guard(&self.inside);
        for l in i.listeners.iter().filter(|l| l.key == key) {
            l.home.tell(l.id, kind, values.to_vec());
        }
    }

    /// What a console line of a service worker is for the pages of its site.
    pub fn said(&self, v: &Version, kind: &str, line: String) {
        if let Some(r) = v.registration.upgrade() {
            self.tell_all(&r.key, "said", &[kind.into(), line.into()]);
        }
    }

    /// The scripts of a client run, and there they are.
    pub fn moved_in(&self, client: &Client, home: &Address) {
        if let Some(c) = guard(&self.inside).clients.get_mut(&client.id) {
            c.home = Some(home.clone());
        }
    }

    pub fn listen(&self, key: &str, client: Option<&Client>, home: &Address, id: u64) {
        let mut i = guard(&self.inside);
        i.listeners.push(Listener {
            key: key.to_string(),
            home: home.clone(),
            id,
        });
        let c = client.and_then(|c| i.clients.get_mut(&c.id));
        for (kind, values) in c.map_or(Vec::new(), |c| std::mem::take(&mut c.early)) {
            home.tell(id, kind, values);
        }
    }

    pub fn moved_out(&self, home: &Address) {
        let mut i = guard(&self.inside);
        i.listeners.retain(|l| !l.home.is(home));
    }

    /// `[id, url, type, frame type]`
    fn listed(c: &Client) -> Vec<Datum> {
        let frame = match (c.kind, c.nested) {
            ("window", true) => "nested",
            ("window", false) => "top-level",
            _ => "none",
        };
        let texts = [&c.id, c.url.as_str(), c.kind, frame];
        texts.map(Datum::from).to_vec()
    }

    /// `navigator.serviceWorker.register`
    #[allow(clippy::too_many_arguments)]
    pub fn register(
        &self,
        fetcher: &Fetcher,
        key: &str,
        url: &str,
        scope: &str,
        module: bool,
        via: &str,
        home: Address,
        id: u64,
        work: Work,
    ) {
        let answer = move |r: Result<Vec<Datum>, Refused>| match r {
            Ok(v) => home.tell(id, "done", v),
            Err((name, why)) => home.tell(id, "refused", vec![name.into(), why.into()]),
        };
        let (Ok(url), Ok(scope)) = (Url::parse(url), Url::parse(scope)) else {
            return answer(Err(("TypeError", "the address is not valid".into())));
        };
        let old = {
            let i = self.open();
            if i.all.len() >= MOST_REGISTRATIONS {
                return answer(Err(("QuotaExceededError", "there are too many".into())));
            }
            let same = |r: &&Arc<Registration>| r.key == key && r.scope == scope;
            i.all.iter().find(same).cloned()
        };
        let r = old.unwrap_or_else(|| {
            Arc::new(Registration {
                id: unique(),
                key: key.to_string(),
                scope,
                framed: fetcher.frame(),
                services: self.me.clone(),
                job: Mutex::new(()),
                now: Default::default(),
            })
        });
        // At once, so that the next one for the same scope finds it.
        self.add(&r);
        let via = via.to_string();
        r.later(move |r| {
            let _one = guard(&r.job);
            guard(&r.now).via = via;
            let same = |v: Arc<Version>| v.url == url && v.module == module;
            let known = r.newest().is_some_and(same);
            if known {
                answer(Ok(r.listed()));
                return drop(work);
            }
            let mut left = Some(answer);
            r.install(url, module, &mut |x| {
                if let Some(answer) = left.take() {
                    answer(x);
                }
            });
            // Until it is installed and maybe active there is more to come.
            drop(work);
        });
    }

    pub fn update(&self, key: &str, number: u64, home: Address, id: u64, work: Work) {
        let r = self.registration(key, number);
        let Some((r, v)) = r.and_then(|r| r.newest().map(|v| (r, v))) else {
            let why = "it is not registered any more";
            return home.tell(id, "refused", vec!["TypeError".into(), why.into()]);
        };
        r.later(move |r| {
            let _one = guard(&r.job);
            let mut left = Some(work);
            r.install(v.url.clone(), v.module, &mut |x| {
                match x {
                    Ok(v) => home.tell(id, "done", v),
                    Err((name, why)) => home.tell(id, "refused", vec![name.into(), why.into()]),
                }
                left.take();
            });
        });
    }

    /// Pages that have it keep it; new ones don't get it.
    pub fn unregister(&self, key: &str, number: u64) -> bool {
        let Some(r) = self.registration(key, number) else {
            return false;
        };
        guard(&self.inside).all.retain(|x| x.id != r.id);
        let file = self.file(&r);
        let active = guard(&r.now).active.clone();
        let used = active.is_some_and(|a| self.is_used(a.id));
        let all = {
            let mut now = guard(&r.now);
            now.gone = true;
            let active = if used { None } else { now.active.take() };
            [now.installing.take(), now.waiting.take(), active]
        };
        if let (Some(f), Some(files)) = (file, &self.files) {
            files.remove(&f);
        }
        for v in all.into_iter().flatten() {
            v.become_(State::Redundant);
        }
        r.changed();
        true
    }

    /// `[…registration, its own number]`, for a service worker itself.
    pub fn own(&self, v: &Version) -> Vec<Datum> {
        let mut out = v.registration.upgrade().map_or(Vec::new(), |r| r.listed());
        out.push(Datum::Number(v.id as f64));
        out
    }

    /// The pages and workers a service worker may speak to.
    pub fn clients(&self, v: &Version, kind: &str, all: bool) -> Vec<Datum> {
        let Some(r) = v.registration.upgrade() else {
            return Vec::new();
        };
        let mut found = self.living();
        found.retain(|c| {
            c.key == r.key
                && (kind == "all" || c.kind == kind)
                && (all || c.controller().is_some_and(|x| x.number() == v.id))
        });
        found.sort_by(|a, b| a.id.cmp(&b.id));
        found.iter().flat_map(|c| Services::listed(c)).collect()
    }

    pub fn client(&self, v: &Version, id: &str) -> Vec<Datum> {
        let key = v.registration.upgrade().map(|r| r.key.clone());
        let mut all = self.living().into_iter();
        let one = all.find(|c| c.id == id && Some(&c.key) == key.as_ref());
        one.map_or(Vec::new(), |c| Services::listed(&c))
    }

    /// `clients.claim()`: all pages in its scope are its own now.
    pub fn claim(&self, v: &Arc<Version>) {
        let Some(r) = v.registration.upgrade() else {
            return;
        };
        for c in self.living() {
            let closest = self.matching(&c.key, &c.url);
            let mine = c.key == r.key && closest.is_some_and(|x| x.id == r.id);
            if mine && c.controller().is_none_or(|x| x.number() != v.id) {
                self.control(&c, v);
            }
        }
    }

    /// A message from a service worker to one of its pages.
    pub fn say(&self, v: &Version, client: &str, message: Vec<Datum>) {
        let mut all = v.listed().to_vec();
        all.extend(message);
        self.tell(client, "message", all);
    }

    /// A message to a service worker.
    pub fn post(&self, key: &str, number: u64, from: Option<&Client>, message: Vec<Datum>) {
        let Some(v) = self.version(key, number) else {
            return;
        };
        let mut all = match from {
            Some(c) => Services::listed(c),
            None => vec!["".into(); 4],
        };
        all.extend(message);
        let _ = v.call("service-message", all);
    }
}

impl Guide for Services {
    fn controller(&self, key: &str, url: &Url) -> Option<Arc<dyn Controller>> {
        let r = self.matching(key, url)?;
        let v = guard(&r.now).active.clone()?;
        r.look_again();
        Some(Arc::new(Asked(v)))
    }

    fn arrived(&self, c: &Arc<Client>) {
        let here = Here {
            client: Arc::downgrade(c),
            home: None,
            early: Vec::new(),
        };
        guard(&self.inside).clients.insert(c.id.clone(), here);
    }

    fn gone(&self, c: &Client) {
        guard(&self.inside).clients.remove(&c.id);
        // One that waited for this may take over.
        let Some(by) = c.controller() else { return };
        for r in self.registrations(&c.key) {
            let now = guard(&r.now);
            let mine = now.active.as_ref().is_some_and(|a| a.id == by.number());
            if mine && now.waiting.is_some() {
                drop(now);
                r.later(|r| r.try_activate());
            }
        }
    }

    fn clear(&self) {
        let all = {
            let mut i = guard(&self.inside);
            i.loaded = true;
            std::mem::take(&mut i.all)
        };
        for c in self.living() {
            c.set_controller(None);
        }
        for r in all {
            let now = std::mem::take(&mut *guard(&r.now));
            guard(&r.now).gone = true;
            let versions = [now.installing, now.waiting, now.active];
            versions.into_iter().flatten().for_each(|v| v.stop());
        }
        if let Some(f) = &self.files {
            f.remove_all();
        }
    }

    fn any(self: Arc<Self>) -> Arc<dyn Any + Send + Sync> {
        self
    }
}

impl Plan {
    /// A service worker to be.
    fn service(v: Arc<Version>, fetcher: Fetcher) -> Option<WorkerHold> {
        let page = v.registration.upgrade()?.scope.clone();
        let plan = Plan {
            url: v.url.to_string(),
            module: v.module,
            name: String::new(),
            role: Role::Service(v),
            page,
            fetcher,
        };
        plan.start(None, 0, false)
    }
}
