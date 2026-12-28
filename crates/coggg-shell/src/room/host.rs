//! The window's side of the rooms: starting `coggg --room` for a site,
//! sending it what the user does, answering what it asks, and noticing when
//! it ends.

use super::shared::{spawn_with, Shared};
use super::{FromRoom, ToRoom};
use crate::media::line::Projector;
use coggg_browser::broker::{Answer, Ask, Desk};
use coggg_browser::calls::{Call, CallNews, CallOrder};
use coggg_browser::socket::SocketOrder;
use coggg_browser::wire::{from_bytes, read_frame, to_bytes, write_frame, Bytes};
use coggg_browser::Fetcher;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use url::Url;

/// How long after the user pastes into a page its room may read the
/// clipboard.
const PASTE_WINDOW: Duration = Duration::from_secs(2);

/// How long a room may keep the user waiting before the window asks them
/// what to do.
const PATIENCE: Duration = Duration::from_secs(8);
/// And once they said that they'll wait.
const MORE_PATIENCE: Duration = Duration::from_secs(30);
/// How long it has to come back to its senses when the user stops it.
const TO_STOP: Duration = Duration::from_secs(5);

/// What the window hears from its rooms, in the order it came.
#[derive(Debug)]
pub enum News {
    From(u64, Box<FromRoom>),
    /// The room's process ended: by itself, or it crashed.
    Gone(u64, String),
}

type Wake = Arc<dyn Fn() + Send + Sync>;

/// One room's process.
pub struct Room {
    pub id: u64,
    pub site: String,
    child: Child,
    input: Arc<Mutex<ChildStdin>>,
    alive: Arc<AtomicBool>,
    pub pid: u32,
    /// What the room said about its sandbox.
    pub sandbox: String,
    /// When the user last pasted into one of its pages.
    pasted: Arc<Mutex<Option<Instant>>>,
    /// The tabs it has, by the window's number for them.
    pub tabs: Vec<u64>,
    /// Those that the user sees, as the room was last told.
    front: Vec<u64>,
    /// The process that plays its films, if there is one now.
    pub films: crate::media::line::Watch,
    /// And the one that opens the microphone for it (5.1).
    microphone: Option<Arc<Projector>>,
    /// The user has said yes to that.
    may_hear: Arc<AtomicBool>,
    /// The same for the one that draws its 3D canvases.
    pub pictures: crate::media::line::Watch,
    /// Where it puts its pictures.
    pub memory: Option<Arc<Shared>>,
    /// Pending clipboard questions (answered on the window's thread).
    pub when_started: Instant,
    /// How often the user did something there.
    knocks: u64,
    /// The room hasn't come to all of it: when to ask them about that.
    ask_at: Option<Instant>,
    /// The user stopped its scripts: when to end it, if that doesn't help.
    end_at: Option<Instant>,
}

impl Room {
    pub fn send(&self, m: &ToRoom) -> bool {
        send_to(&self.input, m)
    }
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }
}

fn send_to(input: &Mutex<ChildStdin>, m: &ToRoom) -> bool {
    let bytes = to_bytes(m);
    let mut w = input.lock().unwrap_or_else(|e| e.into_inner());
    write_frame(&mut *w, &bytes).is_ok()
}

/// The window's rooms.
pub struct Rooms {
    inner: RefCell<Inner>,
    news: Arc<Mutex<VecDeque<News>>>,
    wake: Wake,
    fetcher: Fetcher,
    exe: std::path::PathBuf,
    /// Turn the sandbox on in the rooms (tests may turn it off).
    pub sandbox: bool,
    /// Films make no sound (tests).
    pub quiet: bool,
    /// Settings the rooms start with.
    pub javascript: std::cell::Cell<bool>,
    /// Windows of one room that a page of another holds.
    far: RefCell<Vec<Far>>,
    /// Ports whose ends are in two rooms: for each end the room, and the
    /// number it has there.
    lines: RefCell<Vec<[(u64, u64); 2]>>,
    /// The rooms that draw a tab, and which.
    shown: RefCell<HashMap<u64, u64>>,
    /// The extensions as the rooms were last told of them.
    extensions: RefCell<Option<ToRoom>>,
    /// For each room, where extensions' word for its pages goes: on to the
    /// room.
    relays: RefCell<HashMap<u64, Arc<crate::mail::Mailbox>>>,
}

/// What a far window is, as the window knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FarTarget {
    /// The room's window by the room's own number.
    Window { room: u64, window: u64 },
    /// The top window of the window's tab (wherever its page is).
    Tab(u64),
}

struct Far {
    id: u64,
    /// The room that may use it.
    holder: Option<u64>,
    target: FarTarget,
}

/// Most far windows at once.
const MOST_FAR: usize = 10_000;

#[derive(Default)]
struct Inner {
    rooms: HashMap<u64, Room>,
    next: u64,
    opaque: u64,
}

/// A tab whose page is in a room.
#[derive(Debug, Clone, Default)]
pub struct Remote {
    pub room: u64,
    /// The latest picture: its size in screen pixels and RGBA rows.
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub url: Option<Url>,
    pub title: String,
    pub loading: bool,
    pub cursor: u8,
    pub error: bool,
    /// A frame of the page has something to go back or forward to.
    pub back: bool,
    pub forward: bool,
    /// Where text is typed in the room's picture, if it is.
    pub typing: Option<(f32, f32, f32, f32)>,
    /// Where the room's history starts in the tab's, and how many entries
    /// it has.
    pub start: usize,
    pub len: usize,
    /// The size the room was last told, in window pixels, and the scale.
    pub told: (f32, f32, f32),
    /// A mouse button went down over the page.
    pub pressed: bool,
    /// The page last written into the history.
    pub visited: Option<Url>,
    /// Pictures and bytes of pixels that came, for measuring.
    pub pictures: u64,
    pub bytes: u64,
    /// For the graphics card (3.7): which picture this is (0 before it was
    /// first shown), and the rows that changed since it was last sent.
    pub id: u64,
    pub changed: Option<(u32, u32)>,
}

impl Rooms {
    /// Rooms of the program `exe` (`coggg`), whose requests `fetcher`
    /// answers. `wake` is called from other threads when news has come.
    pub fn new(exe: std::path::PathBuf, fetcher: Fetcher, wake: Wake) -> Rooms {
        Rooms {
            inner: Default::default(),
            news: Default::default(),
            wake,
            fetcher,
            exe,
            sandbox: true,
            quiet: std::env::var_os("COGGG_QUIET").is_some(),
            javascript: std::cell::Cell::new(true),
            far: RefCell::new(Vec::new()),
            lines: RefCell::new(Vec::new()),
            shown: RefCell::default(),
            extensions: RefCell::new(None),
            relays: RefCell::new(HashMap::new()),
        }
    }

    /// The program that runs rooms: this one, unless `COGGG_ROOM_EXE` says
    /// otherwise (tests).
    pub fn default_exe() -> std::path::PathBuf {
        std::env::var_os("COGGG_ROOM_EXE")
            .map(Into::into)
            .or_else(|| std::env::current_exe().ok())
            .unwrap_or_else(|| "coggg".into())
    }

    /// Whatever has come from the rooms since the last time.
    pub fn take_news(&self) -> Vec<News> {
        let mut q = self.news.lock().unwrap_or_else(|e| e.into_inner());
        q.drain(..).collect()
    }

    pub fn has_news(&self) -> bool {
        !self
            .news
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
    }

    /// The room key for a page at `url`: its site, a room of its own for a
    /// `data:` page, or `None` for the window's own pages.
    pub fn key_for(&self, url: &Url) -> Option<String> {
        if let Some(s) = coggg_browser::broker::room_site(url) {
            return Some(s);
        }
        match url.scheme() {
            "data" => {
                let mut i = self.inner.borrow_mut();
                i.opaque += 1;
                Some(format!("opaque:{}", i.opaque))
            }
            _ => None,
        }
    }

    /// The room for `site`, started if there is none.
    pub fn room_for(&self, site: &str, size: (f32, f32, f32), zoom: f32) -> Result<u64, String> {
        {
            let i = self.inner.borrow();
            if let Some(r) = i.rooms.values().find(|r| r.site == site && r.is_alive()) {
                return Ok(r.id);
            }
        }
        self.start(site, size, zoom)
    }

    fn start(&self, site: &str, size: (f32, f32, f32), zoom: f32) -> Result<u64, String> {
        let mut c = Command::new(&self.exe);
        c.arg("--room")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        // Memory for its pictures of pages, and for those that the graphics
        // card draws for it. Without it they go through the pipes.
        let memory = Shared::new().and_then(|a| Ok((Arc::new(a), Arc::new(Shared::new()?))));
        let (memory, drawn) = memory.ok().unzip();
        let all: Vec<&Shared> = memory.iter().chain(&drawn).map(|m| &**m).collect();
        let mut child = spawn_with(c, &all).map_err(|e| format!("could not start a room: {e}"))?;
        let input = Arc::new(Mutex::new(child.stdin.take().ok_or("no pipe")?));
        let output = child.stdout.take().ok_or("no pipe")?;
        let id = {
            let mut i = self.inner.borrow_mut();
            i.next += 1;
            i.next
        };
        let alive = Arc::new(AtomicBool::new(true));
        let pasted: Arc<Mutex<Option<Instant>>> = Default::default();
        let pid = child.id();
        let room = Room {
            id,
            site: site.to_string(),
            child,
            input: input.clone(),
            alive: alive.clone(),
            pid,
            sandbox: String::new(),
            pasted: pasted.clone(),
            tabs: Vec::new(),
            front: Vec::new(),
            when_started: Instant::now(),
            knocks: 0,
            ask_at: None,
            end_at: None,
            films: Default::default(),
            microphone: None,
            may_hear: Default::default(),
            pictures: Default::default(),
            memory,
        };
        room.send(&ToRoom::Hello {
            site: site.to_string(),
            width: size.0,
            height: size.1,
            scale: size.2,
            javascript: self.javascript.get(),
            zoom,
            sandbox: self.sandbox,
            keeps: self.fetcher.profile_dir().is_some(),
        });
        if let Some(e) = &*self.extensions.borrow() {
            room.send(e);
        }
        self.inner.borrow_mut().rooms.insert(id, room);
        let to_room = input.clone();
        let tell = move |b| {
            let news = Bytes(b);
            send_to(&to_room, &ToRoom::Film { news });
        };
        let films = Projector::new(self.exe.clone(), self.quiet, Arc::new(tell));
        let to_room = input.clone();
        let tell = move |b| {
            let news = Bytes(b);
            send_to(&to_room, &ToRoom::Pictures { news });
        };
        let pictures =
            Projector::of_pictures(self.exe.clone(), !self.sandbox, drawn, Arc::new(tell));
        let to_room = input.clone();
        let (news, wake) = (self.news.clone(), self.wake.clone());
        let tell = move |b: Vec<u8>| {
            use crate::calls::MicNews;
            if b.len() < 16 && from_bytes(&b).is_ok_and(|n: MicNews| n == MicNews::Silent {}) {
                let arg = "The microphone gives only silence: look at the system's settings";
                let what = super::order::STATUS;
                let arg = arg.into();
                let m = Box::new(FromRoom::Order { what, arg });
                let mut n = news.lock().unwrap_or_else(|e| e.into_inner());
                n.push_back(News::From(id, m));
                drop(n);
                wake();
            }
            let news = Bytes(b);
            send_to(&to_room, &ToRoom::Microphone { news });
        };
        let ear = Projector::of_microphone(self.exe.clone(), !self.sandbox, Arc::new(tell));
        let microphone = Arc::new(ear);
        let may_hear: Arc<AtomicBool> = Default::default();
        self.with_room(id, |r| {
            r.microphone = Some(microphone.clone());
            r.may_hear = may_hear.clone();
            r.films = films.watch();
            r.pictures = pictures.watch();
        });
        let reader = Reader {
            microphone,
            may_hear,
            calls: Default::default(),
            films,
            pictures,
            id,
            site: site.to_string(),
            input,
            alive,
            pasted,
            news: self.news.clone(),
            wake: self.wake.clone(),
            fetcher: self.fetcher.clone(),
            sockets: Default::default(),
            streams: Default::default(),
        };
        std::thread::Builder::new()
            .name(format!("room {id}"))
            .spawn(move || reader.run(output))
            .map_err(|e| e.to_string())?;
        Ok(id)
    }

    pub fn send(&self, room: u64, m: &ToRoom) -> bool {
        let i = self.inner.borrow();
        i.rooms.get(&room).is_some_and(|r| r.send(m))
    }

    /// Have a room draw this tab from now on.
    pub fn show(&self, room: u64, tab: u64) {
        self.shown.borrow_mut().insert(room, tab);
        self.send(room, &ToRoom::Show { tab });
    }

    /// Only this room's tab is in front (or none): the others needn't draw.
    pub fn show_only(&self, room: Option<u64>) {
        self.shown.borrow_mut().retain(|r, tab| {
            let stays = Some(*r) == room;
            if !stays {
                self.send(*r, &ToRoom::Hide { tab: *tab });
            }
            stays
        });
    }

    pub fn with_room<R>(&self, room: u64, f: impl FnOnce(&mut Room) -> R) -> Option<R> {
        let mut i = self.inner.borrow_mut();
        i.rooms.get_mut(&room).map(f)
    }

    /// The user wants something of `room`: does it still answer?
    pub fn knock(&self, room: u64) {
        self.with_room(room, |r| {
            r.knocks += 1;
            r.send(&ToRoom::Knock { turn: r.knocks });
            r.ask_at.get_or_insert_with(|| Instant::now() + PATIENCE);
        });
    }

    /// It does: it has come to the knock number `turn`.
    pub fn answered(&self, room: u64, turn: u64) {
        self.with_room(room, |r| {
            let waits = turn != r.knocks;
            r.ask_at = waits.then(|| Instant::now() + PATIENCE);
            r.end_at = None;
        });
    }

    /// When to ask the user about `room`, if it doesn't answer before. Not
    /// again once they have stopped it.
    pub fn ask_at(&self, room: u64) -> Option<Instant> {
        let i = self.inner.borrow();
        let r = i.rooms.get(&room).filter(|r| r.end_at.is_none())?;
        r.ask_at
    }

    /// The user will wait for it.
    pub fn wait_more(&self, room: u64) {
        self.with_room(room, |r| {
            if let Some(t) = &mut r.ask_at {
                *t = Instant::now() + MORE_PATIENCE;
            }
        });
    }

    /// The user stops what `room` is doing.
    pub fn halt(&self, room: u64) {
        self.with_room(room, |r| {
            r.send(&ToRoom::Halt {});
            r.end_at = Some(Instant::now() + TO_STOP);
        });
    }

    /// End the rooms that went on all the same.
    pub fn end_deaf(&self) {
        for r in self.inner.borrow_mut().rooms.values_mut() {
            if r.end_at.is_some_and(|t| t <= Instant::now()) {
                r.end_at = None;
                // Its reader notices, and tells the window.
                let _ = r.child.kill();
            }
        }
    }

    /// When to do that.
    pub fn next_end(&self) -> Option<Instant> {
        let i = self.inner.borrow();
        i.rooms.values().filter_map(|r| r.end_at).min()
    }

    /// Tell each room which of its pages the user sees.
    pub fn tell_front(&self, seen: &[(u64, u64)]) {
        for r in self.inner.borrow_mut().rooms.values_mut() {
            let own = seen.iter().filter(|s| s.0 == r.id).map(|s| s.1);
            let tabs: Vec<u64> = own.collect();
            if tabs != r.front {
                r.send(&ToRoom::Front { tabs: tabs.clone() });
                r.front = tabs;
            }
        }
    }

    /// The user is pasting into a page of `room`: it may read the clipboard
    /// for a moment.
    pub fn paste_allowed(&self, room: u64) {
        let i = self.inner.borrow();
        if let Some(r) = i.rooms.get(&room) {
            *r.pasted.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        }
    }

    /// Note that tab `tab` is in `room` now.
    pub fn add_tab(&self, room: u64, tab: u64) {
        self.with_room(room, |r| {
            if !r.tabs.contains(&tab) {
                r.tabs.push(tab);
            }
        });
    }

    /// Tab `tab` left `room`; a room without tabs ends.
    pub fn remove_tab(&self, room: u64, tab: u64) {
        let empty = self.with_room(room, |r| {
            r.tabs.retain(|t| *t != tab);
            r.send(&ToRoom::Close { tab });
            r.tabs.is_empty()
        });
        if empty == Some(true) {
            self.end(room);
        }
    }

    /// End a room's process.
    pub fn end(&self, room: u64) {
        self.forget_far(room);
        self.shown.borrow_mut().remove(&room);
        let r = self.inner.borrow_mut().rooms.remove(&room);
        if let Some(mut r) = r {
            r.send(&ToRoom::Bye {});
            r.alive.store(false, Ordering::Relaxed);
            // Give it a moment to go by itself.
            std::thread::spawn(move || {
                let until = Instant::now() + Duration::from_secs(2);
                while Instant::now() < until {
                    if let Ok(Some(_)) = r.child.try_wait() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                let _ = r.child.kill();
                let _ = r.child.wait();
            });
        }
    }

    /// Tell the rooms about the extensions, if anything changed since.
    pub fn tell_extensions(&self, m: ToRoom) {
        if self.extensions.borrow().as_ref() == Some(&m) {
            return;
        }
        for r in self.inner.borrow().rooms.values() {
            r.send(&m);
        }
        *self.extensions.borrow_mut() = Some(m);
    }

    /// Where extensions' word for room `room`'s pages goes.
    pub fn relay(&self, room: u64) -> Option<Arc<crate::mail::Mailbox>> {
        if let Some(m) = self.relays.borrow().get(&room) {
            return Some(m.clone());
        }
        let input = self.with_room(room, |r| r.input.clone())?;
        let mail = Arc::new(crate::mail::Mailbox::default());
        let weak = Arc::downgrade(&mail);
        mail.set_wake(Box::new(move || {
            let Some(mail) = weak.upgrade() else { return };
            for l in mail.take() {
                if let crate::mail::What::News(kind, values) = l.what {
                    let m = ToRoom::Letter {
                        page: l.page,
                        id: l.id,
                        kind: kind.to_string(),
                        values: values.into_iter().map(super::WireDatum).collect(),
                    };
                    send_to(&input, &m);
                }
            }
        }));
        self.relays.borrow_mut().insert(room, mail.clone());
        Some(mail)
    }

    /// A message goes from one room to another, and the ports in it do too.
    pub fn move_ports(&self, from: u64, to: u64, values: &mut [super::WireDatum]) {
        // Apart from the numbers that rooms give.
        static NEXT: AtomicU64 = AtomicU64::new(1 << 50);
        let mut data: Vec<_> = values.iter_mut().take(1).collect();
        let Some(first) = data.pop() else { return };
        crate::mail::each_port(std::slice::from_mut(&mut first.0), |n| {
            let mut lines = self.lines.borrow_mut();
            let new = NEXT.fetch_add(1, Ordering::Relaxed);
            let end = lines.iter_mut().flatten().find(|e| **e == (from, n));
            match end {
                Some(e) => *e = (to, new),
                None => {
                    if lines.len() >= MOST_FAR {
                        lines.remove(0);
                    }
                    lines.push([(from, n), (to, new)]);
                }
            }
            new
        });
    }

    /// Pass on what was said at a port in `room`.
    pub fn port_word(&self, room: u64, port: u64, mut values: Vec<super::WireDatum>) {
        let end = (room, port);
        let known = self.lines.borrow().iter().position(|l| l.contains(&end));
        let Some(i) = known else { return };
        if values.is_empty() {
            self.lines.borrow_mut().remove(i);
            return;
        }
        let [a, b] = self.lines.borrow()[i];
        let (to, port) = if a == end { b } else { a };
        self.move_ports(room, to, &mut values);
        self.send(to, &ToRoom::PortWord { port, values });
    }

    fn forget_far(&self, room: u64) {
        let gone = |l: &[(u64, u64); 2]| l.iter().any(|e| e.0 == room);
        self.lines.borrow_mut().retain(|l| !gone(l));
        self.relays.borrow_mut().remove(&room);
        self.far.borrow_mut().retain(|f| {
            let of = matches!(f.target, FarTarget::Window { room: r, .. } if r == room);
            f.holder != Some(room) && !of
        });
    }

    /// The number for `target` that room `holder` may use.
    pub fn far_id(&self, holder: Option<u64>, target: FarTarget) -> u64 {
        let mut far = self.far.borrow_mut();
        if let Some(f) = far
            .iter()
            .find(|f| f.holder == holder && f.target == target)
        {
            return f.id;
        }
        if far.len() >= MOST_FAR {
            far.remove(0);
        }
        let id = coggg_script::unique();
        far.push(Far { id, holder, target });
        id
    }

    /// The room that shows tab `tab` may use the far window `id` (it had
    /// nobody before).
    pub fn give_far(&self, id: u64, tab: u64) {
        let room = self
            .inner
            .borrow()
            .rooms
            .values()
            .find(|r| r.tabs.contains(&tab))
            .map(|r| r.id);
        if let Some(f) = self.far.borrow_mut().iter_mut().find(|f| f.id == id) {
            f.holder = room;
        }
    }

    /// What the far window `id` that room `holder` speaks of is.
    pub fn far_target(&self, holder: u64, id: u64) -> Option<FarTarget> {
        let far = self.far.borrow();
        let f = far
            .iter()
            .find(|f| f.id == id && f.holder == Some(holder))?;
        Some(f.target)
    }

    /// The room is gone: forget it.
    pub fn forget(&self, room: u64) {
        self.forget_far(room);
        let r = self.inner.borrow_mut().rooms.remove(&room);
        if let Some(mut r) = r {
            let _ = r.child.kill();
            let _ = r.child.wait();
        }
    }

    /// The rooms there are: (id, site, process id, sandbox, tabs).
    pub fn list(&self) -> Vec<(u64, String, u32, String, usize)> {
        let i = self.inner.borrow();
        let mut v: Vec<_> = i
            .rooms
            .values()
            .map(|r| (r.id, r.site.clone(), r.pid, r.sandbox.clone(), r.tabs.len()))
            .collect();
        v.sort();
        v
    }

    /// The processes that play the rooms' films: site, process, sandbox.
    pub fn films(&self) -> Vec<(String, u32, String)> {
        let i = self.inner.borrow();
        let mut v: Vec<_> = i
            .rooms
            .values()
            .filter_map(|r| Some((r.site.clone(), r.films.pid()?, r.films.sandbox())))
            .collect();
        v.sort();
        v
    }

    /// And those that have the microphone open.
    pub fn ears(&self) -> Vec<(String, u32, String)> {
        let i = self.inner.borrow();
        let mut v: Vec<_> = i
            .rooms
            .values()
            .filter_map(|r| {
                let w = r.microphone.as_ref()?.watch();
                Some((r.site.clone(), w.pid()?, w.sandbox()))
            })
            .collect();
        v.sort();
        v
    }

    /// The user lets `room` hear the microphone.
    pub fn let_hear(&self, room: u64) {
        self.with_room(room, |r| r.may_hear.store(true, Ordering::Relaxed));
    }

    pub fn hears(&self, room: u64) -> bool {
        self.with_room(room, |r| r.may_hear.load(Ordering::Relaxed))
            .unwrap_or(false)
    }

    /// No room hears it any more.
    pub fn deafen(&self) {
        for r in self.inner.borrow().rooms.values() {
            let could = r.may_hear.swap(false, Ordering::Relaxed);
            if let (true, Some(m)) = (could, &r.microphone) {
                m.order(b"");
                let news = Bytes(to_bytes(&crate::calls::MicNews::Gone {}));
                r.send(&ToRoom::Microphone { news });
            }
        }
    }

    /// The same for those that draw 3D canvases with the graphics card.
    pub fn pictures(&self) -> Vec<(String, u32, String)> {
        let i = self.inner.borrow();
        let one = |r: &Room| Some((r.site.clone(), r.pictures.pid()?, r.pictures.sandbox()));
        let mut v: Vec<_> = i.rooms.values().filter_map(one).collect();
        v.sort();
        v
    }

    /// Answer a clipboard question on the window's thread.
    pub fn answer(&self, room: u64, id: u64, answer: Answer) {
        self.send(room, &ToRoom::Answer { id, answer });
    }

    /// Whether `room` may read the clipboard now.
    pub fn may_paste(&self, room: u64) -> bool {
        let i = self.inner.borrow();
        i.rooms.get(&room).is_some_and(|r| {
            r.pasted
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some_and(|t| t.elapsed() < PASTE_WINDOW)
        })
    }

    /// End every room (the window closes).
    pub fn end_all(&self) {
        let ids: Vec<u64> = self.inner.borrow().rooms.keys().copied().collect();
        for id in ids {
            self.end(id);
        }
    }
}

impl Drop for Rooms {
    fn drop(&mut self) {
        for (_, mut r) in self.inner.get_mut().rooms.drain() {
            r.send(&ToRoom::Bye {});
            let _ = r.child.kill();
            let _ = r.child.wait();
        }
    }
}

/// Reads one room's messages on a thread of its own.
struct Reader {
    microphone: Arc<Projector>,
    may_hear: Arc<AtomicBool>,
    /// The room's connections (5.1).
    calls: Mutex<HashMap<u64, Call>>,
    /// The process that plays the room's films.
    films: Projector,
    /// And the one that draws its 3D canvases.
    pictures: Projector,
    id: u64,
    site: String,
    input: Arc<Mutex<ChildStdin>>,
    alive: Arc<AtomicBool>,
    pasted: Arc<Mutex<Option<Instant>>>,
    news: Arc<Mutex<VecDeque<News>>>,
    wake: Wake,
    fetcher: Fetcher,
    sockets: Arc<Mutex<HashMap<u64, Sender<SocketOrder>>>>,
    streams: Arc<Mutex<HashMap<u64, Arc<AtomicBool>>>>,
}

/// Most connections a room may have at once.
const MOST_CALLS: usize = 64;

/// Most questions a room may have open at once.
const MAX_OPEN_ASKS: usize = 512;

impl Reader {
    fn tell(&self, n: News) {
        self.news
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(n);
        (self.wake)();
    }

    fn run(self, mut output: std::process::ChildStdout) {
        let open = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let why = loop {
            let frame = match read_frame(&mut output) {
                Ok(Some(f)) => f,
                Ok(None) => break "it ended".to_string(),
                Err(e) => break format!("its messages broke off: {e}"),
            };
            let m: FromRoom = match from_bytes(&frame) {
                Ok(m) => m,
                // A room that says nonsense is not trusted with more.
                Err(e) => break format!("it sent a message that makes no sense ({e})"),
            };
            match m {
                FromRoom::Ask { id, ask } => {
                    if open.load(Ordering::Relaxed) >= MAX_OPEN_ASKS {
                        let refused = Answer::Refused {
                            why: "too many questions at once".into(),
                        };
                        send_to(
                            &self.input,
                            &ToRoom::Answer {
                                id,
                                answer: refused,
                            },
                        );
                        continue;
                    }
                    match ask {
                        // The clipboard is the window's thread's.
                        Ask::ClipboardText {}
                        | Ask::ClipboardHtml {}
                        | Ask::SetClipboardText { .. } => {
                            self.tell(News::From(self.id, Box::new(FromRoom::Ask { id, ask })))
                        }
                        ask => self.serve(id, ask, open.clone()),
                    }
                }
                // Not by way of the window's thread, which may be busy.
                FromRoom::Film { order } => self.films.order(&order.0),
                FromRoom::Pictures { order } => self.pictures.order(&order.0),
                FromRoom::Call { call, order } => self.call(call, &order.0),
                FromRoom::Microphone { on } => {
                    if on && !self.may_hear.load(Ordering::Relaxed) {
                        let why = "The user has not said yes".into();
                        let n = crate::calls::MicNews::Failed { why };
                        let news = Bytes(to_bytes(&n));
                        send_to(&self.input, &ToRoom::Microphone { news });
                    } else {
                        self.microphone.order(if on { b"on" } else { b"" });
                    }
                    // The toolbar shows it.
                    self.tell(News::From(self.id, Box::new(FromRoom::Microphone { on })));
                }
                FromRoom::SocketOrder { id, order } => {
                    let s = self.sockets.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(tx) = s.get(&id) {
                        let _ = tx.send(order);
                    }
                }
                FromRoom::Order {
                    what: super::order::CANCEL,
                    arg,
                } => {
                    if let Ok(id) = arg.parse::<u64>() {
                        let s = self.streams.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(stop) = s.get(&id) {
                            stop.store(true, Ordering::Relaxed);
                        }
                    }
                }
                m => self.tell(News::From(self.id, Box::new(m))),
            }
        };
        self.alive.store(false, Ordering::Relaxed);
        if std::env::var_os("COGGG_DEBUG_ROOMS").is_some() {
            eprintln!("room {} ({}) is gone: {why}", self.id, self.site);
        }
        self.tell(News::Gone(self.id, why));
    }

    /// An order for one of the room's connections. What the room can't know
    /// or may not decide is put in here.
    fn call(&self, id: u64, order: &[u8]) {
        let mut calls = self.calls.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(mut o) = from_bytes::<CallOrder>(order) else {
            calls.remove(&id);
            return;
        };
        if let CallOrder::Open {
            shy,
            proxied,
            inside,
            ..
        } = &mut o
        {
            let page =
                Url::parse(&self.site).or_else(|_| Url::parse(&format!("https://{}", self.site)));
            let page = page.ok();
            *shy = !self.may_hear.load(Ordering::Relaxed);
            *proxied = coggg_browser::calls::proxied(page.as_ref());
            *inside = page.is_none_or(|p| coggg_browser::scriptnet::is_private_host(&p));
            if calls.len() < MOST_CALLS {
                let input = self.input.clone();
                let tell = move |n: CallNews| {
                    let news = Bytes(to_bytes(&n));
                    send_to(&input, &ToRoom::Call { call: id, news });
                };
                if let Some(c) = Call::new(Arc::new(tell)) {
                    calls.insert(id, c);
                }
            }
        }
        match calls.get(&id) {
            Some(c) => c.order(o),
            None => {
                let why = "There are too many connections".into();
                let news = Bytes(to_bytes(&CallNews::Failed { why }));
                send_to(&self.input, &ToRoom::Call { call: id, news });
            }
        }
    }

    /// Answer a question on a thread of its own: a slow server holds up
    /// nothing else.
    fn serve(&self, id: u64, ask: Ask, open: Arc<std::sync::atomic::AtomicUsize>) {
        let fetcher = self.fetcher.clone();
        let site = self.site.clone();
        let input = self.input.clone();
        let sockets = self.sockets.clone();
        let streams = self.streams.clone();
        let pasted = self.pasted.clone();
        open.fetch_add(1, Ordering::Relaxed);
        let _ = std::thread::Builder::new()
            .name("room question".into())
            .spawn(move || {
                let fonts = || {
                    coggg_engine::text::system_font_files()
                        .into_iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect()
                };
                let may_paste = pasted
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_some_and(|t| t.elapsed() < PASTE_WINDOW);
                let desk = Desk {
                    fetcher: &fetcher,
                    site: &site,
                    fonts: &fonts,
                    may_paste,
                    clipboard: &|_| None,
                };
                if let Ask::Socket { .. } = ask {
                    let (tx, rx) = std::sync::mpsc::channel();
                    sockets
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(id, tx);
                    desk.socket(ask, rx, &|answer| {
                        send_to(&input, &ToRoom::Answer { id, answer });
                    });
                    sockets
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&id);
                } else {
                    let stop = Arc::new(AtomicBool::new(false));
                    streams
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(id, stop.clone());
                    desk.serve(ask, &mut |answer| {
                        send_to(&input, &ToRoom::Answer { id, answer })
                            && !stop.load(Ordering::Relaxed)
                    });
                    streams
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&id);
                }
                open.fetch_sub(1, Ordering::Relaxed);
            });
    }
}

/// Copy strips of a room's picture into the tab's picture.
pub fn apply_strips(r: &mut Remote, width: u32, height: u32, strips: &[(u32, u32, Bytes)]) {
    let strips = strips.iter().map(|(y, rows, px)| (*y, *rows, px));
    apply(r, width, height, strips, |px, out| {
        let fits = px.0.len() == out.len();
        if fits {
            out.copy_from_slice(&px.0);
        }
        fits
    });
}

/// The same for strips in the memory shared with the room.
pub fn apply_shown(
    r: &mut Remote,
    width: u32,
    height: u32,
    strips: &[(u32, u32, u64)],
    from: &Shared,
) {
    let strips = strips.iter().copied();
    apply(r, width, height, strips, |at, out| from.read(at, out));
}

/// Longer sides than any screen has.
const LONGEST: u32 = 32_768;

fn apply<T>(
    r: &mut Remote,
    width: u32,
    height: u32,
    strips: impl Iterator<Item = (u32, u32, T)>,
    copy: impl Fn(T, &mut [u8]) -> bool,
) {
    // A room that says nonsense gets no memory for it.
    if width > LONGEST || height > LONGEST || width as u64 * height as u64 > 1 << 28 {
        return;
    }
    let row = width as usize * 4;
    if r.width != width || r.height != height {
        r.width = width;
        r.height = height;
        r.pixels = vec![255; row * height as usize];
        r.changed = Some((0, height));
    }
    r.pictures += 1;
    for (y, rows, px) in strips {
        let start = y as usize * row;
        let end = start.saturating_add((rows as usize).saturating_mul(row));
        let Some(out) = r.pixels.get_mut(start..end) else {
            continue;
        };
        r.bytes += out.len() as u64;
        if copy(px, out) {
            let (a, b) = r.changed.unwrap_or((y, y + rows));
            r.changed = Some((a.min(y), b.max(y + rows)));
        }
    }
}
