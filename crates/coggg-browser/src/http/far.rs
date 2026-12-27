//! The network in a process of its own (5.0).
//!
//! `coggg --network` makes the connections: it looks up names, encrypts,
//! speaks HTTP and WebSocket, and unpacks what arrives. All of that reads
//! what strangers send, so it is done behind walls, where a bug in it reaches
//! neither the profile nor the user's files. The window keeps what decides:
//! which addresses may be asked for, cookies, the cache and the settings. It
//! sends a request with everything in it, and gets an answer.
//!
//! [`serve`] is that process. In the window, [`go_far`] says how to start it;
//! from then on every [`Client`] sends its requests there. If it ends, what
//! was on its way is lost, and the next request starts it again.

use super::{Client, HttpError, Kind, Reply, Request};
use crate::calls::{Call, CallNews, CallOrder, Tell as CallTell};
use crate::socket::{Dial, Link, SocketOrder, SocketPart};
use crate::wire::{from_bytes, read_frame, to_bytes, write_frame, Bytes};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::SocketAddr;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;
use url::Url;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// So much of a body may be on its way before the window has read it.
const AHEAD: usize = 1 << 20;
/// The largest piece of a body.
const PIECE: usize = 64 << 10;
/// What is sent with a request goes in pieces of this size.
const UPLOAD: usize = 8 << 20;
/// Messages of a WebSocket that nobody has read yet.
const UNREAD: usize = 256 << 20;

/// A request, as it goes to the process.
struct Ask {
    /// Which [`Client`] asks: they don't share connections.
    client: u64,
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    /// Whether [`Order::Body`] came before.
    body: bool,
    partition: String,
    urgency: u8,
    connect_ms: u64,
    idle_ms: u64,
    proxied: bool,
    known: Vec<String>,
}
crate::wire_struct!(Ask {
    client,
    method,
    url,
    headers,
    body,
    partition,
    urgency,
    connect_ms,
    idle_ms,
    proxied,
    known
});

enum Order {
    Body {
        id: u64,
        bytes: Bytes,
    },
    Send {
        id: u64,
        ask: Ask,
    },
    /// So many bytes of its body have been read.
    More {
        id: u64,
        n: u64,
    },
    /// Nobody waits for it any more.
    Drop {
        id: u64,
    },
    Socket {
        id: u64,
        to: Dial,
    },
    Say {
        id: u64,
        what: SocketOrder,
    },
    /// A call: the first order makes it (5.1).
    Call {
        id: u64,
        what: CallOrder,
    },
}
crate::wire_enum!(Order {
    Body { id, bytes },
    Send { id, ask },
    More { id, n },
    Drop { id },
    Socket { id, to },
    Say { id, what },
    Call { id, what }
});

enum News {
    Hello {
        walls: String,
    },
    Head {
        id: u64,
        status: u16,
        text: String,
        headers: Vec<(String, String)>,
        packed: bool,
    },
    /// There is no answer, or no more of it.
    Failed {
        id: u64,
        kind: u8,
        text: String,
    },
    Part {
        id: u64,
        bytes: Bytes,
    },
    End {
        id: u64,
    },
    /// A WebSocket's server has answered.
    Up {
        id: u64,
        first: String,
        headers: Vec<(String, String)>,
    },
    Happened {
        id: u64,
        part: SocketPart,
    },
    Call {
        id: u64,
        what: CallNews,
    },
}
crate::wire_enum!(News {
    Hello { walls },
    Head { id, status, text, headers, packed },
    Failed { id, kind, text },
    Part { id, bytes },
    End { id },
    Up { id, first, headers },
    Happened { id, part },
    Call { id, what }
});

const KINDS: [Kind; 7] = [
    Kind::Dns,
    Kind::Connect,
    Kind::ConnectTimeout,
    Kind::Proxy,
    Kind::Tls,
    Kind::Timeout,
    Kind::Broken,
];

fn number(k: Kind) -> u8 {
    KINDS.iter().position(|x| *x == k).unwrap_or(6) as u8
}

fn kind(n: u8) -> Kind {
    KINDS.get(n as usize).copied().unwrap_or(Kind::Broken)
}

// ------------------------------------------------------------ the process

/// What a request of the window's is doing.
#[derive(Default)]
struct Job {
    /// How much more of its body may be sent, and whether it was dropped.
    room: Mutex<(usize, bool)>,
    news: Condvar,
}

/// Do what `input` asks for and tell `output`, until the window is gone.
/// `walls` is said first.
pub fn serve(input: &mut dyn Read, output: impl Write + Send + 'static, walls: String) {
    let output = Arc::new(Mutex::new(output));
    let say = move |n: &News| write_frame(&mut *lock(&output), &to_bytes(n)).is_ok();
    let say: Arc<dyn Fn(&News) -> bool + Send + Sync> = Arc::new(say);
    say(&News::Hello { walls });
    let mut clients: HashMap<u64, Client> = HashMap::new();
    let mut bodies: HashMap<u64, Vec<u8>> = HashMap::new();
    let jobs: Arc<Mutex<HashMap<u64, Arc<Job>>>> = Arc::default();
    let sockets: Arc<Mutex<HashMap<u64, Sender<SocketOrder>>>> = Arc::default();
    let mut calls: HashMap<u64, Call> = HashMap::new();
    let start = |id: u64, work: Box<dyn FnOnce() + Send>| {
        let thread = std::thread::Builder::new().name("request".into());
        if thread.spawn(work).is_err() {
            let text = "too many requests at once".into();
            say(&News::Failed {
                id,
                kind: number(Kind::Broken),
                text,
            });
        }
    };
    while let Ok(Some(f)) = read_frame(input) {
        let Ok(o) = from_bytes::<Order>(&f) else {
            return;
        };
        match o {
            Order::Body { id, bytes } => bodies.entry(id).or_default().extend(bytes.0),
            Order::Send { id, ask } => {
                let body = bodies
                    .remove(&id)
                    .filter(|_| ask.body)
                    .or(ask.body.then(Vec::new));
                let client = clients
                    .entry(ask.client)
                    .or_insert_with(Client::here)
                    .clone();
                let job = Arc::new(Job::default());
                lock(&job.room).0 = AHEAD;
                lock(&jobs).insert(id, job.clone());
                let (say, jobs) = (say.clone(), jobs.clone());
                start(
                    id,
                    Box::new(move || {
                        answer(id, &ask, body.as_deref(), &client, &job, &*say);
                        lock(&jobs).remove(&id);
                    }),
                );
            }
            Order::More { id, n } => {
                if let Some(j) = lock(&jobs).get(&id) {
                    lock(&j.room).0 += n as usize;
                    j.news.notify_all();
                }
            }
            Order::Drop { id } => {
                if let Some(j) = lock(&jobs).get(&id) {
                    lock(&j.room).1 = true;
                    j.news.notify_all();
                }
                lock(&sockets).remove(&id);
                calls.remove(&id);
            }
            Order::Call { id, what } => {
                if let std::collections::hash_map::Entry::Vacant(new) = calls.entry(id) {
                    let tell = say.clone();
                    let tell = Arc::new(move |what| {
                        tell(&News::Call { id, what });
                    });
                    match Call::here(tell) {
                        Some(c) => {
                            new.insert(c);
                        }
                        None => {
                            let why = "too many calls at once".into();
                            let what = CallNews::Failed { why };
                            say(&News::Call { id, what });
                            continue;
                        }
                    }
                }
                if let Some(c) = calls.get(&id) {
                    c.order(what);
                }
            }
            Order::Socket { id, to } => {
                let (tx, orders) = channel();
                lock(&sockets).insert(id, tx);
                let (say, sockets) = (say.clone(), sockets.clone());
                start(
                    id,
                    Box::new(move || {
                        talk(id, &to, orders, &*say);
                        lock(&sockets).remove(&id);
                    }),
                );
            }
            Order::Say { id, what } => {
                if let Some(s) = lock(&sockets).get(&id) {
                    let _ = s.send(what);
                }
            }
        }
    }
}

type Tell = dyn Fn(&News) -> bool + Send + Sync;

/// Send one request and pass the answer on.
fn answer(id: u64, ask: &Ask, body: Option<&[u8]>, client: &Client, job: &Job, say: &Tell) {
    let failed = |e: HttpError| {
        say(&News::Failed {
            id,
            kind: number(e.kind),
            text: e.text,
        });
    };
    let Ok(url) = Url::parse(&ask.url) else {
        return failed(HttpError::new(Kind::Broken, "the address is not valid"));
    };
    let known: Vec<SocketAddr> = ask.known.iter().filter_map(|a| a.parse().ok()).collect();
    let r = Request {
        method: &ask.method,
        url: &url,
        headers: ask.headers.clone(),
        body,
        partition: ask.partition.clone(),
        urgency: ask.urgency,
        connect_timeout: Duration::from_millis(ask.connect_ms),
        idle: Duration::from_millis(ask.idle_ms),
        proxied: ask.proxied,
        known: &known,
    };
    let mut reply = match client.send(&r) {
        Ok(r) => r,
        Err(e) => return failed(e),
    };
    let head = News::Head {
        id,
        status: reply.status,
        text: std::mem::take(&mut reply.status_text),
        headers: std::mem::take(&mut reply.headers),
        packed: reply.packed,
    };
    if !say(&head) {
        return;
    }
    let mut piece = vec![0; PIECE];
    loop {
        let most = {
            let mut room = lock(&job.room);
            while room.0 == 0 && !room.1 {
                room = job.news.wait(room).unwrap_or_else(|e| e.into_inner());
            }
            if room.1 {
                return;
            }
            room.0.min(PIECE)
        };
        match reply.body.read(&mut piece[..most]) {
            Ok(0) => {
                say(&News::End { id });
                return;
            }
            Ok(n) => {
                lock(&job.room).0 -= n;
                let bytes = Bytes(piece[..n].to_vec());
                if !say(&News::Part { id, bytes }) {
                    return;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                let kind = match e.kind() {
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => Kind::Timeout,
                    std::io::ErrorKind::InvalidData => Kind::Tls,
                    _ => Kind::Broken,
                };
                return failed(HttpError::new(kind, e.to_string()));
            }
        }
    }
}

/// One WebSocket, until it is closed or dropped.
fn talk(id: u64, to: &Dial, orders: Receiver<SocketOrder>, say: &Tell) {
    let (link, first, headers, rest) = match Link::open(to) {
        Ok(l) => l,
        Err(e) => {
            say(&News::Failed {
                id,
                kind: number(e.kind),
                text: e.text,
            });
            return;
        }
    };
    if say(&News::Up { id, first, headers }) {
        link.converse(rest, orders, &|part| {
            say(&News::Happened { id, part });
        });
    }
}

// ------------------------------------------------------------- the window

/// What has come for one request or WebSocket.
#[derive(Default)]
struct Inbox {
    head: Option<Reply>,
    up: Option<(String, Vec<(String, String)>)>,
    parts: VecDeque<Vec<u8>>,
    happened: VecDeque<SocketPart>,
    /// Bytes in the two before.
    unread: usize,
    end: Option<Result<(), HttpError>>,
}

struct Slot {
    /// The process it is waited for from.
    of: u64,
    inbox: Mutex<Inbox>,
    news: Condvar,
}

struct Running {
    number: u64,
    child: Child,
    input: ChildStdin,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The way to the process.
struct Line {
    start: Box<dyn Fn() -> Command + Send + Sync>,
    running: Mutex<Option<Running>>,
    slots: Mutex<HashMap<u64, Arc<Slot>>>,
    /// Who hears of calls, and the process that has them.
    calls: Mutex<HashMap<u64, (u64, CallTell)>>,
    walls: Mutex<String>,
}

static LINE: OnceLock<Line> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(1);

/// The way there, if the network has a process.
fn line() -> Option<&'static Line> {
    static ASKED: OnceLock<()> = OnceLock::new();
    ASKED.get_or_init(|| {
        // For running all the tests this way.
        if let Some(exe) = std::env::var_os("COGGG_NETWORK_PROGRAM") {
            go_far(move || {
                let mut c = Command::new(&exe);
                c.arg("--network");
                c
            });
        }
    });
    LINE.get()
}

/// From now on the network is in the process that `start` starts. It is
/// started now, so that it is there when the first page is wanted.
pub fn go_far(start: impl Fn() -> Command + Send + Sync + 'static) {
    let line = Line {
        start: Box::new(start),
        running: Mutex::new(None),
        slots: Mutex::default(),
        calls: Mutex::default(),
        walls: Mutex::default(),
    };
    if LINE.set(line).is_ok() {
        if let Some(l) = LINE.get() {
            let mut r = lock(&l.running);
            *r = l.begin();
        }
    }
}

/// The process there is now, and what it said of its walls.
pub fn process() -> Option<(u32, String)> {
    let l = LINE.get()?;
    let pid = lock(&l.running).as_ref().map(|r| r.child.id())?;
    Some((pid, lock(&l.walls).clone()))
}

/// Whether requests go to another process.
pub fn is_far() -> bool {
    LINE.get().is_some()
}

fn lost() -> HttpError {
    HttpError::new(Kind::Broken, "CoGgg's network process ended")
}

impl Line {
    fn begin(&'static self) -> Option<Running> {
        let mut c = (self.start)();
        c.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = c.spawn().ok()?;
        let (input, mut output) = (child.stdin.take()?, child.stdout.take()?);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let read = move || {
            while let Ok(Some(f)) = read_frame(&mut output) {
                // It reads what strangers send: what it says may be nonsense.
                let Ok(n) = from_bytes::<News>(&f) else {
                    break;
                };
                if !self.heard(number, n) {
                    break;
                }
            }
            let mut r = lock(&self.running);
            if r.as_ref().is_some_and(|r| r.number == number) {
                *r = None;
            }
            drop(r);
            let mut slots = lock(&self.slots);
            slots.retain(|_, s| {
                let its = s.of == number;
                if its {
                    let mut i = lock(&s.inbox);
                    i.end = i.end.take().or(Some(Err(lost())));
                    s.news.notify_all();
                }
                !its
            });
            drop(slots);
            let mut over = Vec::new();
            lock(&self.calls).retain(|_, c| {
                let its = c.0 == number;
                if its {
                    over.push(c.1.clone());
                }
                !its
            });
            for tell in over {
                tell(CallNews::Failed { why: lost().text });
            }
        };
        let thread = std::thread::Builder::new().name("network".into());
        thread.spawn(read).ok()?;
        Some(Running {
            number,
            child,
            input,
        })
    }

    /// `false` if the process can't be trusted any more.
    fn heard(&self, number: u64, n: News) -> bool {
        if let News::Call { id, what } = n {
            let its = lock(&self.calls).get(&id).cloned();
            if let Some((_, tell)) = its.filter(|c| c.0 == number) {
                tell(what);
            }
            return true;
        }
        let id = match &n {
            News::Hello { walls } => {
                *lock(&self.walls) = walls.clone();
                return true;
            }
            News::Head { id, .. }
            | News::Failed { id, .. }
            | News::Part { id, .. }
            | News::End { id }
            | News::Up { id, .. }
            | News::Happened { id, .. }
            | News::Call { id, .. } => *id,
        };
        let slot = lock(&self.slots).get(&id).cloned();
        let Some(slot) = slot.filter(|s| s.of == number) else {
            return true;
        };
        let mut i = lock(&slot.inbox);
        let mut most = AHEAD;
        match n {
            News::Hello { .. } | News::Call { .. } => {}
            News::Head {
                status,
                text,
                headers,
                packed,
                ..
            } => {
                i.head = Some(Reply {
                    status,
                    status_text: text,
                    headers,
                    body: Box::new(std::io::empty()),
                    packed,
                });
            }
            News::Failed { kind: k, text, .. } => {
                i.end = Some(Err(HttpError::new(kind(k), text)));
            }
            News::Part { bytes, .. } => {
                i.unread += bytes.0.len();
                i.parts.push_back(bytes.0);
            }
            News::End { .. } => i.end = Some(Ok(())),
            News::Up { first, headers, .. } => i.up = Some((first, headers)),
            News::Happened { part, .. } => {
                most = UNREAD;
                i.unread += weight(&part);
                i.happened.push_back(part);
            }
        }
        slot.news.notify_all();
        i.unread <= most
    }

    /// Say something to the process that is there, or to a new one if `new`.
    /// The number of the process it went to.
    fn say(&'static self, orders: &[Order], new: bool, slot: Option<u64>) -> Option<u64> {
        let mut running = lock(&self.running);
        if running.is_none() && new {
            *running = self.begin();
        }
        let r = running.as_mut()?;
        if let Some(id) = slot {
            let slot = Slot {
                of: r.number,
                inbox: Mutex::default(),
                news: Condvar::new(),
            };
            lock(&self.slots).insert(id, Arc::new(slot));
        }
        for o in orders {
            if write_frame(&mut r.input, &to_bytes(o)).is_err() {
                let number = r.number;
                *running = None;
                drop(running);
                // The thread that listens may have looked before.
                if let Some(s) = slot.and_then(|id| lock(&self.slots).remove(&id)) {
                    lock(&s.inbox).end = Some(Err(lost()));
                }
                let _ = number;
                return None;
            }
        }
        Some(r.number)
    }

    fn slot(&self, id: u64) -> Option<Arc<Slot>> {
        lock(&self.slots).get(&id).cloned()
    }
}

fn weight(p: &SocketPart) -> usize {
    match p {
        SocketPart::Text(t) => t.len() + 64,
        SocketPart::Binary(b) => b.len() + 64,
        _ => 64,
    }
}

/// Send a request there, if the network is there. The body is read from it
/// as it comes.
pub(super) fn send(client: u64, r: &Request) -> Option<Result<Reply, HttpError>> {
    let line = line()?;
    let mut sent = one(line, client, r, &[]);
    if let Err(e) = &sent {
        if e.text == lost().text && r.body.is_none() {
            // It ended by a bug, or somebody ended it: ask the new one.
            sent = one(line, client, r, &[]);
        }
    }
    // Some names only the window can look up: those on the local network
    // (`.local`), or if the walls are too narrow on this system.
    if let Err(HttpError {
        kind: Kind::Dns, ..
    }) = &sent
    {
        let host = r.url.host_str().unwrap_or("");
        let port = r.url.port_or_known_default().unwrap_or(80);
        let known = crate::net::resolve(&format!("{host}:{port}")).unwrap_or_default();
        if !known.is_empty() {
            sent = one(line, client, r, &known);
        }
    }
    Some(sent)
}

fn one(
    line: &'static Line,
    client: u64,
    r: &Request,
    known: &[SocketAddr],
) -> Result<Reply, HttpError> {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut orders = Vec::new();
    for bytes in r.body.unwrap_or(&[]).chunks(UPLOAD) {
        let bytes = Bytes(bytes.to_vec());
        orders.push(Order::Body { id, bytes });
    }
    let ask = Ask {
        client,
        method: r.method.into(),
        url: r.url.to_string(),
        headers: r.headers.clone(),
        body: r.body.is_some(),
        partition: r.partition.clone(),
        urgency: r.urgency,
        connect_ms: r.connect_timeout.as_millis() as u64,
        idle_ms: r.idle.as_millis() as u64,
        proxied: r.proxied,
        known: known.iter().map(SocketAddr::to_string).collect(),
    };
    orders.push(Order::Send { id, ask });
    line.say(&orders, true, Some(id)).ok_or_else(lost)?;
    let slot = line.slot(id).ok_or_else(lost)?;
    let held = Held { line, id, slot };
    let mut i = lock(&held.slot.inbox);
    loop {
        if let Some(mut head) = i.head.take() {
            drop(i);
            head.body = Box::new(Body {
                held,
                piece: Vec::new(),
                at: 0,
                read: 0,
            });
            return Ok(head);
        }
        if let Some(e) = i.end.take() {
            return Err(e.err().unwrap_or_else(lost));
        }
        i = held.slot.news.wait(i).unwrap_or_else(|e| e.into_inner());
    }
}

/// A place where something is waited for; given up when it is dropped.
struct Held {
    line: &'static Line,
    id: u64,
    slot: Arc<Slot>,
}

impl Drop for Held {
    fn drop(&mut self) {
        lock(&self.line.slots).remove(&self.id);
        if lock(&self.slot.inbox).end.is_none() {
            self.line.say(&[Order::Drop { id: self.id }], false, None);
        }
    }
}

struct Body {
    held: Held,
    piece: Vec<u8>,
    at: usize,
    /// What the process hasn't been told of yet.
    read: usize,
}

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.at == self.piece.len() {
            let slot = self.held.slot.clone();
            let mut i = lock(&slot.inbox);
            loop {
                if let Some(p) = i.parts.pop_front() {
                    i.unread -= p.len();
                    (self.piece, self.at) = (p, 0);
                    break;
                }
                match &i.end {
                    Some(Ok(())) => return Ok(0),
                    Some(Err(e)) => return Err(e.clone().into_io()),
                    None => {}
                }
                i = slot.news.wait(i).unwrap_or_else(|e| e.into_inner());
            }
        }
        let n = buf.len().min(self.piece.len() - self.at);
        buf[..n].copy_from_slice(&self.piece[self.at..self.at + n]);
        self.at += n;
        self.read += n;
        if self.read >= AHEAD / 4 {
            let (id, n) = (self.held.id, std::mem::take(&mut self.read) as u64);
            self.held.line.say(&[Order::More { id, n }], false, None);
        }
        Ok(n)
    }
}

/// A call in the process.
pub(crate) struct FarCall {
    line: &'static Line,
    id: u64,
    of: u64,
}

/// A call there, if the network is there.
pub(crate) fn call(tell: &CallTell) -> Option<Option<FarCall>> {
    let line = line()?;
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    // Saying nothing starts it, if it isn't running.
    let of = line.say(&[], true, None);
    Some(of.map(|of| {
        lock(&line.calls).insert(id, (of, tell.clone()));
        FarCall { line, id, of }
    }))
}

impl FarCall {
    pub fn order(&self, what: CallOrder) {
        let id = self.id;
        let went = self.line.say(&[Order::Call { id, what }], false, None);
        if went != Some(self.of) {
            // It ended, and the one there is now knows nothing of this call.
            if let Some((_, tell)) = lock(&self.line.calls).remove(&id) {
                tell(CallNews::Failed { why: lost().text });
            }
        }
    }
}

impl Drop for FarCall {
    fn drop(&mut self) {
        lock(&self.line.calls).remove(&self.id);
        self.line.say(&[Order::Drop { id: self.id }], false, None);
    }
}

/// A WebSocket in the process.
pub(crate) struct FarSocket(Held);

type Up = (FarSocket, String, Vec<(String, String)>);

/// Connect there, if the network is there.
pub(crate) fn socket(to: &Dial) -> Option<Result<Up, HttpError>> {
    let line = line()?;
    let mut made = up(line, to);
    if let Err(HttpError {
        kind: Kind::Dns, ..
    }) = &made
    {
        let known = crate::net::resolve(&format!("{}:{}", to.host, to.port)).unwrap_or_default();
        if !known.is_empty() {
            let known = known.iter().map(SocketAddr::to_string).collect();
            made = up(
                line,
                &Dial {
                    known,
                    ..to.clone()
                },
            );
        }
    }
    Some(made)
}

fn up(line: &'static Line, to: &Dial) -> Result<Up, HttpError> {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let to = to.clone();
    line.say(&[Order::Socket { id, to }], true, Some(id))
        .ok_or_else(lost)?;
    let slot = line.slot(id).ok_or_else(lost)?;
    let held = Held { line, id, slot };
    let mut i = lock(&held.slot.inbox);
    loop {
        if let Some((first, headers)) = i.up.take() {
            drop(i);
            return Ok((FarSocket(held), first, headers));
        }
        if let Some(e) = i.end.take() {
            return Err(e.err().unwrap_or_else(lost));
        }
        i = held.slot.news.wait(i).unwrap_or_else(|e| e.into_inner());
    }
}

impl FarSocket {
    /// As [`Link::converse`].
    pub fn converse(self, orders: Receiver<SocketOrder>, on: &(dyn Fn(SocketPart) + Sync)) {
        let Held { line, id, .. } = self.0;
        let over = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            let over = &over;
            scope.spawn(move || {
                while !over.load(Ordering::Acquire) {
                    let o = match orders.recv_timeout(Duration::from_millis(250)) {
                        Ok(what) => Order::Say { id, what },
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => Order::Drop { id },
                    };
                    let last = matches!(o, Order::Drop { .. });
                    line.say(&[o], false, None);
                    if last {
                        break;
                    }
                }
            });
            let slot = &self.0.slot;
            loop {
                let mut i = lock(&slot.inbox);
                let part = loop {
                    if let Some(p) = i.happened.pop_front() {
                        i.unread -= weight(&p);
                        break p;
                    }
                    if let Some(e) = &i.end {
                        let why = e.as_ref().err().map_or(String::new(), |e| e.text.clone());
                        break crate::socket::broken(why);
                    }
                    i = slot.news.wait(i).unwrap_or_else(|e| e.into_inner());
                };
                if let SocketPart::Closed { .. } = part {
                    i.end = Some(Ok(()));
                    drop(i);
                    over.store(true, Ordering::Release);
                    on(part);
                    return;
                }
                drop(i);
                on(part);
            }
        });
    }
}
