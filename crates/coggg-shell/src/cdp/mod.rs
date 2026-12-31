//! `coggg cdp` (5.4): the Chrome DevTools Protocol, so that Puppeteer,
//! Playwright and other programs made for Chrome can drive CoGgg.
//!
//! CoGgg listens on a port of this computer only (9222 unless set) and
//! answers as Chrome does: `/json/version` and `/json/list` over HTTP,
//! then the protocol over a WebSocket. Pages have no window: each is the
//! same headless browser as `--screenshot`, shown without its toolbar so
//! that the window is the page's view.
//!
//! What is there: targets (a tab with its page, as Chrome 120 and later
//! have them), sessions in flat mode, navigation with its events, script
//! (`Runtime.evaluate`, `callFunctionOn` with objects kept by id, promises,
//! bindings), the mouse and the keyboard, screenshots, PDFs, the size of the
//! view and what Puppeteer needs of `DOM`. The page's scripts run in
//! CoGgg's own script engine, so "isolated worlds" share the page's own.
//! What is not there answers that it isn't.

use crate::app::{BrowserApp, Button, Key, Mods};
use crate::headless;
use coggg_browser::extensions::Json;
use coggg_browser::Fetcher;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SHIM: &str = include_str!("shim.js");
/// What a page's view is unless a program sets it, as Chrome's.
const VIEW: (u32, u32) = (800, 600);
/// How long a promise in a page may take before the call fails.
const PATIENCE: Duration = Duration::from_secs(180);
const CONTEXT: &str = "DEFAULT";

type Writer = Arc<Mutex<TcpStream>>;

enum Net {
    Open {
        conn: u64,
        writer: Writer,
        page: Option<String>,
    },
    Text {
        conn: u64,
        text: String,
    },
    Closed {
        conn: u64,
    },
}

/// What a program sees of the pages, for `/json/list`.
#[derive(Clone, Default)]
struct Shown {
    browser: String,
    port: u16,
    /// Where web pages that may connect are from (`--remote-allow-origins`).
    origins: Vec<String>,
    pages: Vec<(String, String, String)>,
}

/// `coggg cdp [--port N] [--profile DIR] [--no-js] [--one-process]
/// [--no-sandbox]`.
pub fn serve(args: &[String]) -> Result<(), String> {
    let mut port: u16 = 9222;
    let mut profile: Option<std::path::PathBuf> = None;
    let mut no_js = false;
    let mut one_process = std::env::var_os("COGGG_ONE_PROCESS").is_some();
    let mut no_sandbox = std::env::var_os("COGGG_NO_SANDBOX").is_some();
    let mut start: Option<String> = None;
    let mut origins: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let flag = args[i].clone();
        let mut value = || {
            i += 1;
            args.get(i)
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag.as_str() {
            "--port" => port = value()?.parse().map_err(|_| "--port wants a number")?,
            "--profile" => profile = Some(value()?.into()),
            "--no-js" => no_js = true,
            "--one-process" => one_process = true,
            "--no-sandbox" => no_sandbox = true,
            // What Puppeteer and others give Chrome when they start it.
            f if f.starts_with("--remote-debugging-port=") => {
                port = f[24..].parse().map_err(|_| "bad --remote-debugging-port")?
            }
            f if f.starts_with("--user-data-dir=") => profile = Some(f[16..].into()),
            f if f.starts_with("--remote-allow-origins=") => {
                origins = f[23..].split(',').map(|o| o.trim().to_string()).collect()
            }
            f if f.starts_with("--") => {}
            a => start = Some(a.to_string()),
        }
        i += 1;
    }
    if !one_process {
        let exe = crate::room::host::Rooms::default_exe();
        crate::network::use_it(exe, no_sandbox);
    }
    let fetcher = match &profile {
        Some(d) => Fetcher::with_profile(d),
        None => Fetcher::new(),
    };
    let listener =
        TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("port {port}: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let browser = format!("{:032x}", random());
    let shown = Arc::new(Mutex::new(Shown {
        browser: browser.clone(),
        port,
        origins,
        pages: Vec::new(),
    }));
    let (tx, rx) = channel();
    let mut cdp = Cdp {
        fetcher,
        no_js,
        browser: browser.clone(),
        pages: Vec::new(),
        sessions: HashMap::new(),
        conns: HashMap::new(),
        next: 1,
        streams: HashMap::new(),
        shown: shown.clone(),
    };
    let first = cdp.new_page();
    if let Some(a) = start {
        if let Ok(u) = crate::scrape::address(&a) {
            cdp.go(first, u);
        }
    }
    // The first page is listed before anyone can ask.
    cdp.publish();
    std::thread::Builder::new()
        .name("cdp-listen".into())
        .spawn(move || listen(listener, tx, shown))
        .map_err(|e| e.to_string())?;
    // Puppeteer reads this line to know where to connect.
    eprintln!("\nDevTools listening on ws://127.0.0.1:{port}/devtools/browser/{browser}");
    cdp.run(rx);
    Ok(())
}

/// A number for ids: different each time. The hasher's keys are random,
/// and a counter makes each number new.
fn random() -> u128 {
    use std::hash::{BuildHasher, Hasher};
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let half = || {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(n);
        h.finish() as u128
    };
    half() << 64 | half()
}

// The network side: HTTP for /json, then WebSockets.

fn listen(listener: TcpListener, tx: Sender<Net>, shown: Arc<Mutex<Shown>>) {
    let mut n = 0;
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        n += 1;
        let (tx, shown) = (tx.clone(), shown.clone());
        let _ = std::thread::Builder::new()
            .name("cdp-conn".into())
            .spawn(move || connection(n, stream, tx, shown));
    }
}

fn connection(conn: u64, stream: TcpStream, tx: Sender<Net>, shown: Arc<Mutex<Shown>>) {
    let Ok(write) = stream.try_clone() else {
        return;
    };
    let mut read = BufReader::new(stream);
    let mut head = Vec::new();
    loop {
        let mut line = String::new();
        match read.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        head.push(line.trim_end().to_string());
        if head.len() > 100 {
            return;
        }
    }
    let first = head.first().cloned().unwrap_or_default();
    let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
    let header = |name: &str| {
        head.iter().skip(1).find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case(name)
                .then(|| v.trim().to_string())
        })
    };
    let mut write = write;
    // Only pages of this computer may ask: a site that some name leads to
    // this computer may not.
    let host = header("host").unwrap_or_default();
    let name = host.rsplit_once(':').map_or(host.as_str(), |(h, _)| h);
    let local = matches!(name, "localhost" | "127.0.0.1" | "[::1]")
        || name.parse::<std::net::IpAddr>().is_ok();
    if !local {
        let body = "Host header is specified and is not an IP address or localhost.";
        let _ = write!(
            write,
            "HTTP/1.1 500 Internal Server Error\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        return;
    }
    let upgrade = header("upgrade").is_some_and(|u| u.eq_ignore_ascii_case("websocket"));
    // A web page may not drive the browser: what pages send comes with
    // where they are from, and programs send no such thing.
    let origin = header("origin");
    let allowed = shown
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .origins
        .clone();
    if upgrade
        && origin
            .as_deref()
            .is_some_and(|o| !allowed.iter().any(|a| a == "*" || a == o))
    {
        let body = "Rejected an incoming WebSocket connection from a web page. Start CoGgg with --remote-allow-origins to allow it.";
        let _ = write!(
            write,
            "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        return;
    }
    if !upgrade {
        let s = shown.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let (status, body) = json_page(&s, &path);
        let _ = write!(
            write,
            "HTTP/1.1 {status}\r\nContent-Type: application/json; charset=UTF-8\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        return;
    }
    let Some(key) = header("sec-websocket-key") else {
        return;
    };
    let page = match path.strip_prefix("/devtools/page/") {
        Some(id) => Some(id.to_string()),
        None if path.starts_with("/devtools/browser") => None,
        None => {
            let _ = write!(write, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
            return;
        }
    };
    let accept = coggg_browser::socket::accepted(&key);
    if write!(
        write,
        "HTTP/1.1 101 WebSocket Protocol Handshake\r\nUpgrade: WebSocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    )
    .is_err()
    {
        return;
    }
    let writer = Arc::new(Mutex::new(write));
    if tx
        .send(Net::Open {
            conn,
            writer: writer.clone(),
            page,
        })
        .is_err()
    {
        return;
    }
    let mut message = Vec::new();
    while let Some((fin, op, body)) = read_frame(&mut read) {
        match op {
            0x0..=0x2 => {
                message.extend_from_slice(&body);
                if message.len() > 256 << 20 {
                    break;
                }
                if fin {
                    let text = String::from_utf8_lossy(&std::mem::take(&mut message)).into_owned();
                    if tx.send(Net::Text { conn, text }).is_err() {
                        break;
                    }
                }
            }
            0x8 => {
                let w = writer.lock().unwrap_or_else(|e| e.into_inner());
                let _ = write_frame(&w, 0x8, &body);
                break;
            }
            0x9 => {
                let w = writer.lock().unwrap_or_else(|e| e.into_inner());
                let _ = write_frame(&w, 0xA, &body);
            }
            _ => {}
        }
    }
    let _ = tx.send(Net::Closed { conn });
}

/// What `/json/version` and `/json/list` say.
fn json_page(s: &Shown, path: &str) -> (&'static str, String) {
    let at = format!("127.0.0.1:{}", s.port);
    let path = path.split('?').next().unwrap_or(path);
    match path.trim_end_matches('/') {
        "/json/version" => {
            let j = map(vec![
                (
                    "Browser",
                    text(format!("CoGgg/{}", env!("CARGO_PKG_VERSION"))),
                ),
                ("Protocol-Version", text("1.3")),
                ("User-Agent", text(coggg_browser::net::USER_AGENT)),
                ("V8-Version", text("")),
                ("WebKit-Version", text("")),
                (
                    "webSocketDebuggerUrl",
                    text(format!("ws://{at}/devtools/browser/{}", s.browser)),
                ),
            ]);
            ("200 OK", j.to_string())
        }
        "/json" | "/json/list" => {
            let all = s
                .pages
                .iter()
                .map(|(id, title, url)| {
                    map(vec![
                        ("description", text("")),
                        ("devtoolsFrontendUrl", text("")),
                        ("id", text(id.clone())),
                        ("title", text(title.clone())),
                        ("type", text("page")),
                        ("url", text(url.clone())),
                        (
                            "webSocketDebuggerUrl",
                            text(format!("ws://{at}/devtools/page/{id}")),
                        ),
                    ])
                })
                .collect();
            ("200 OK", Json::List(all).to_string())
        }
        "/json/protocol" => ("200 OK", "{\"domains\":[]}".into()),
        _ => ("404 Not Found", "{}".into()),
    }
}

fn read_frame(r: &mut impl Read) -> Option<(bool, u8, Vec<u8>)> {
    let mut h = [0u8; 2];
    r.read_exact(&mut h).ok()?;
    let fin = h[0] & 0x80 != 0;
    let op = h[0] & 0x0F;
    let masked = h[1] & 0x80 != 0;
    let mut len = (h[1] & 0x7F) as u64;
    if len == 126 {
        let mut b = [0u8; 2];
        r.read_exact(&mut b).ok()?;
        len = u16::from_be_bytes(b) as u64;
    } else if len == 127 {
        let mut b = [0u8; 8];
        r.read_exact(&mut b).ok()?;
        len = u64::from_be_bytes(b);
    }
    if len > 256 << 20 {
        return None;
    }
    let mut mask = [0u8; 4];
    if masked {
        r.read_exact(&mut mask).ok()?;
    }
    let mut body = vec![0u8; len as usize];
    r.read_exact(&mut body).ok()?;
    if masked {
        for (i, b) in body.iter_mut().enumerate() {
            *b ^= mask[i % 4];
        }
    }
    Some((fin, op, body))
}

fn write_frame(mut w: &TcpStream, op: u8, body: &[u8]) -> std::io::Result<()> {
    let mut out = Vec::with_capacity(body.len() + 10);
    out.push(0x80 | op);
    match body.len() {
        n if n < 126 => out.push(n as u8),
        n if n < 65536 => {
            out.push(126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    out.extend_from_slice(body);
    w.write_all(&out)?;
    w.flush()
}

// JSON.

fn map(pairs: Vec<(&str, Json)>) -> Json {
    Json::Map(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn text(t: impl Into<String>) -> Json {
    Json::Text(t.into())
}

fn num(n: impl Into<f64>) -> Json {
    Json::Number(n.into())
}

fn empty() -> Json {
    Json::Map(Vec::new())
}

fn now_seconds() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// An error as Chrome gives them.
struct Wrong(i64, String);

fn wrong(m: impl Into<String>) -> Wrong {
    Wrong(-32000, m.into())
}

/// What a call comes to: an answer now, or one when a promise in the
/// page settles.
enum Outcome {
    Now(Json),
    Later(u64, f64),
}

type Answer = Result<Outcome, Wrong>;

fn now(j: Json) -> Answer {
    Ok(Outcome::Now(j))
}

// The browser side.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Target {
    Browser,
    Tab(u64),
    Page(u64),
}

struct Session {
    conn: u64,
    target: Target,
    /// Whose session it was made in, if any.
    parent: Option<String>,
    /// `Target.setAutoAttach`'s filter, once it was asked.
    attach: Option<Json>,
}

struct Conn {
    writer: Writer,
    discover: bool,
    attach: Option<Json>,
    /// A connection to one page (`/devtools/page/ID`).
    page: Option<u64>,
}

struct World {
    name: String,
    context: i64,
}

struct Waiting {
    conn: u64,
    session: Option<String>,
    id: Json,
    number: f64,
    since: Instant,
}

struct Page {
    n: u64,
    tab: String,
    id: String,
    app: BrowserApp,
    size: (u32, u32),
    /// What the program was last told of the page.
    seen: u64,
    url: String,
    title: String,
    loader: String,
    /// The page's own script world, then the others asked for.
    worlds: Vec<World>,
    /// Scripts to run in each new document, by id, with their world.
    scripts: Vec<(String, String, String)>,
    bindings: Vec<String>,
    waiting: Vec<Waiting>,
}

struct Cdp {
    fetcher: Fetcher,
    no_js: bool,
    browser: String,
    pages: Vec<Page>,
    sessions: HashMap<String, Session>,
    conns: HashMap<u64, Conn>,
    next: u64,
    streams: HashMap<String, (Vec<u8>, usize)>,
    shown: Arc<Mutex<Shown>>,
}

impl Cdp {
    fn run(&mut self, rx: Receiver<Net>) {
        let mut last_tick = Instant::now();
        loop {
            match rx.recv_timeout(Duration::from_millis(8)) {
                Ok(Net::Open { conn, writer, page }) => {
                    let page =
                        page.and_then(|id| self.pages.iter().find(|p| p.id == id).map(|p| p.n));
                    self.conns.insert(
                        conn,
                        Conn {
                            writer,
                            discover: false,
                            attach: None,
                            page,
                        },
                    );
                }
                Ok(Net::Text { conn, text }) => self.message(conn, &text),
                Ok(Net::Closed { conn }) => {
                    self.conns.remove(&conn);
                    self.sessions.retain(|_, s| s.conn != conn);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if last_tick.elapsed() >= Duration::from_millis(15) {
                last_tick = Instant::now();
                self.tick();
            }
        }
    }

    fn new_id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn new_page(&mut self) -> u64 {
        let n = self.new_id();
        let mut app = BrowserApp::with_fetcher(self.fetcher.clone());
        if self.no_js {
            app.force_no_javascript();
        }
        app.show_page_only(true);
        app.set_size(VIEW.0 as f32, VIEW.1 as f32);
        let id = format!("{:032X}", random());
        let main = self.new_id() as i64;
        self.pages.push(Page {
            n,
            tab: format!("{:032X}", random()),
            id,
            app,
            size: VIEW,
            seen: 0,
            url: "about:blank".into(),
            title: String::new(),
            loader: format!("{:032X}", random()),
            worlds: vec![World {
                name: String::new(),
                context: main,
            }],
            scripts: Vec::new(),
            bindings: Vec::new(),
            waiting: Vec::new(),
        });
        let i = self.pages.len() - 1;
        self.pages[i].seen = self.pages[i].app.page_number();
        n
    }

    fn page(&mut self, n: u64) -> Option<&mut Page> {
        self.pages.iter_mut().find(|p| p.n == n)
    }

    fn page_index(&self, n: u64) -> Option<usize> {
        self.pages.iter().position(|p| p.n == n)
    }

    /// Keep `/json/list` up to date.
    fn publish(&self) {
        let pages = self
            .pages
            .iter()
            .map(|p| (p.id.clone(), p.title.clone(), p.url.clone()))
            .collect();
        self.shown.lock().unwrap_or_else(|e| e.into_inner()).pages = pages;
    }

    fn send(&self, conn: u64, m: &Json) {
        if let Some(c) = self.conns.get(&conn) {
            let w = c.writer.lock().unwrap_or_else(|e| e.into_inner());
            let _ = write_frame(&w, 0x1, m.to_string().as_bytes());
        }
    }

    fn event_to(&self, conn: u64, session: Option<&str>, method: &str, params: Json) {
        let mut m = vec![("method", text(method)), ("params", params)];
        if let Some(s) = session {
            m.push(("sessionId", text(s)));
        }
        self.send(conn, &map(m));
    }

    /// An event of page `n`, to all who listen to it.
    fn page_event(&self, n: u64, method: &str, params: Json) {
        for (id, s) in &self.sessions {
            if s.target == Target::Page(n) {
                self.event_to(s.conn, Some(id), method, params.clone());
            }
        }
        for (c, conn) in &self.conns {
            if conn.page == Some(n) {
                self.event_to(*c, None, method, params.clone());
            }
        }
    }

    /// An event about targets, to the connections that asked for them.
    fn target_event(&self, method: &str, params: Json) {
        for (c, conn) in &self.conns {
            if conn.discover {
                self.event_to(*c, None, method, params.clone());
            }
        }
    }

    fn info(&self, t: Target) -> Json {
        let attached = |t: Target| self.sessions.values().any(|s| s.target == t);
        match t {
            Target::Browser => map(vec![
                ("targetId", text(self.browser.clone())),
                ("type", text("browser")),
                ("title", text("")),
                ("url", text("")),
                ("attached", true.into()),
                ("canAccessOpener", false.into()),
            ]),
            Target::Tab(n) | Target::Page(n) => {
                let Some(p) = self.pages.iter().find(|p| p.n == n) else {
                    return empty();
                };
                let tab = matches!(t, Target::Tab(_));
                map(vec![
                    (
                        "targetId",
                        text(if tab { p.tab.clone() } else { p.id.clone() }),
                    ),
                    ("type", text(if tab { "tab" } else { "page" })),
                    (
                        "title",
                        text(if p.title.is_empty() {
                            p.url.clone()
                        } else {
                            p.title.clone()
                        }),
                    ),
                    ("url", text(p.url.clone())),
                    ("attached", attached(t).into()),
                    ("canAccessOpener", false.into()),
                    ("browserContextId", text(CONTEXT)),
                ])
            }
        }
    }

    fn target_of(&self, id: &str) -> Option<Target> {
        if id == self.browser {
            return Some(Target::Browser);
        }
        self.pages.iter().find_map(|p| {
            if p.id == id {
                Some(Target::Page(p.n))
            } else if p.tab == id {
                Some(Target::Tab(p.n))
            } else {
                None
            }
        })
    }

    /// Whether `Target.setAutoAttach`'s filter takes targets of `kind`.
    fn takes(filter: &Json, kind: &str) -> bool {
        if filter.is_null() {
            return kind != "tab" && kind != "browser";
        }
        for f in filter.list() {
            let t = f.get("type").text();
            if t.is_none() || t == Some(kind) {
                return !f.get("exclude").flag().unwrap_or(false);
            }
        }
        false
    }

    /// Make a session for `target` and say so, in `parent` or on the
    /// connection itself.
    fn attach(&mut self, conn: u64, target: Target, parent: Option<String>) -> String {
        let id = format!("{:032X}", random());
        self.sessions.insert(
            id.clone(),
            Session {
                conn,
                target,
                parent: parent.clone(),
                attach: None,
            },
        );
        let info = self.info(target);
        self.event_to(
            conn,
            parent.as_deref(),
            "Target.attachedToTarget",
            map(vec![
                ("sessionId", text(id.clone())),
                ("targetInfo", info),
                ("waitingForDebugger", false.into()),
            ]),
        );
        id
    }

    /// Attach the targets a filter takes that have no session of this
    /// connection yet.
    fn auto_attach(&mut self, conn: u64, filter: &Json) {
        let ns: Vec<u64> = self.pages.iter().map(|p| p.n).collect();
        for n in ns {
            for (kind, t) in [("tab", Target::Tab(n)), ("page", Target::Page(n))] {
                let has = self
                    .sessions
                    .values()
                    .any(|s| s.conn == conn && s.target == t && s.parent.is_none());
                if Self::takes(filter, kind) && !has {
                    self.attach(conn, t, None);
                }
            }
        }
    }

    fn tick(&mut self) {
        let ns: Vec<u64> = self.pages.iter().map(|p| p.n).collect();
        for n in ns {
            let fetcher = self.fetcher.clone();
            if let Some(p) = self.page(n) {
                p.app.run_script_timers();
                headless::settle(&mut p.app, &fetcher);
                p.app.show_page_only(true);
            }
            self.news(n);
            self.check_waiting(n);
            self.check_bindings(n);
        }
    }

    /// Tell what changed in page `n` since it was last told: another
    /// document, an address within the same one, a title.
    fn news(&mut self, n: u64) {
        let Some(i) = self.page_index(n) else { return };
        let p = &self.pages[i];
        let number = p.app.page_number();
        let url = p
            .app
            .current_url()
            .map(|u| u.to_string())
            .unwrap_or_else(|| "about:blank".into());
        let title = p.app.page_title().unwrap_or_default();
        if number != p.seen {
            let loader = format!("{:032X}", random());
            self.pages[i].loader = loader.clone();
            self.started(n, &loader);
            self.arrived(n);
        } else if url != p.url {
            self.pages[i].url = url.clone();
            let id = self.pages[i].id.clone();
            self.page_event(
                n,
                "Page.navigatedWithinDocument",
                map(vec![
                    ("frameId", text(id)),
                    ("url", text(url)),
                    ("navigationType", text("historyApi")),
                ]),
            );
            self.target_event(
                "Target.targetInfoChanged",
                map(vec![("targetInfo", self.info(Target::Page(n)))]),
            );
            self.publish();
        } else if title != p.title {
            self.pages[i].title = title;
            self.target_event(
                "Target.targetInfoChanged",
                map(vec![("targetInfo", self.info(Target::Page(n)))]),
            );
            self.publish();
        }
    }

    fn frame(&self, i: usize) -> Json {
        let p = &self.pages[i];
        let (url, fragment) = match p.url.split_once('#') {
            Some((u, f)) => (u.to_string(), Some(format!("#{f}"))),
            None => (p.url.clone(), None),
        };
        let origin = url::Url::parse(&url)
            .map(|u| u.origin().ascii_serialization())
            .unwrap_or_else(|_| "null".into());
        let secure =
            url.starts_with("https:") || url.starts_with("file:") || url.contains("://localhost");
        let mut f = vec![
            ("id", text(p.id.clone())),
            ("loaderId", text(p.loader.clone())),
            ("url", text(url)),
            ("domainAndRegistry", text("")),
            ("securityOrigin", text(origin)),
            ("mimeType", text("text/html")),
            (
                "secureContextType",
                text(if secure { "Secure" } else { "InsecureScheme" }),
            ),
            ("crossOriginIsolatedContextType", text("NotIsolated")),
            ("gatedAPIFeatures", Json::List(vec![])),
        ];
        if let Some(frag) = fragment {
            f.push(("urlFragment", text(frag)));
        }
        map(f)
    }

    fn context(&self, i: usize, w: &World) -> Json {
        let p = &self.pages[i];
        let origin = url::Url::parse(&p.url)
            .map(|u| u.origin().ascii_serialization())
            .unwrap_or_else(|_| "null".into());
        map(vec![
            ("id", num(w.context as f64)),
            ("origin", text(origin)),
            ("name", text(w.name.clone())),
            ("uniqueId", text(format!("{}.{}", p.loader, w.context))),
            (
                "auxData",
                map(vec![
                    ("isDefault", w.name.is_empty().into()),
                    (
                        "type",
                        text(if w.name.is_empty() {
                            "default"
                        } else {
                            "isolated"
                        }),
                    ),
                    ("frameId", text(p.id.clone())),
                ]),
            ),
        ])
    }

    fn lifecycle(&self, n: u64, name: &str) {
        let Some(i) = self.page_index(n) else { return };
        let p = &self.pages[i];
        self.page_event(
            n,
            "Page.lifecycleEvent",
            map(vec![
                ("frameId", text(p.id.clone())),
                ("loaderId", text(p.loader.clone())),
                ("name", text(name)),
                ("timestamp", num(now_seconds())),
            ]),
        );
    }

    /// A navigation of page `n` began, with this loader.
    fn started(&mut self, n: u64, loader: &str) {
        let Some(i) = self.page_index(n) else { return };
        self.pages[i].loader = loader.to_string();
        let id = self.pages[i].id.clone();
        self.page_event(
            n,
            "Page.frameStartedLoading",
            map(vec![("frameId", text(id))]),
        );
        self.lifecycle(n, "init");
    }

    /// Page `n` shows another document, loaded: say all that Chrome says.
    fn arrived(&mut self, n: u64) {
        let Some(i) = self.page_index(n) else { return };
        let number = self.pages[i].app.page_number();
        let url = self.pages[i]
            .app
            .current_url()
            .map(|u| u.to_string())
            .unwrap_or_else(|| "about:blank".into());
        self.pages[i].seen = number;
        self.pages[i].url = url;
        self.pages[i].title = self.pages[i].app.page_title().unwrap_or_default();
        // The objects of the old document are gone with it, and so are its
        // promises.
        let waiting = std::mem::take(&mut self.pages[i].waiting);
        for w in waiting {
            self.reply(
                w.conn,
                w.session.as_deref(),
                w.id,
                Err(wrong("Execution context was destroyed.")),
            );
        }
        for w in 0..self.pages[i].worlds.len() {
            let old = self.pages[i].worlds[w].context;
            self.page_event(
                n,
                "Runtime.executionContextDestroyed",
                map(vec![
                    ("executionContextId", num(old as f64)),
                    ("executionContextUniqueId", text(format!("{}", old))),
                ]),
            );
            let fresh = self.new_id() as i64;
            self.pages[i].worlds[w].context = fresh;
        }
        self.page_event(n, "Runtime.executionContextsCleared", empty());
        let frame = self.frame(i);
        self.page_event(
            n,
            "Page.frameNavigated",
            map(vec![("frame", frame), ("type", text("Navigation"))]),
        );
        let contexts: Vec<Json> = self.pages[i]
            .worlds
            .iter()
            .map(|w| self.context(i, w))
            .collect();
        for c in contexts {
            self.page_event(
                n,
                "Runtime.executionContextCreated",
                map(vec![("context", c)]),
            );
        }
        // What is to be run in each new document, and the bindings.
        let scripts: Vec<String> = self.pages[i].scripts.iter().map(|s| s.1.clone()).collect();
        let bindings = self.pages[i].bindings.clone();
        for b in bindings {
            let _ = self.shim(n, &format!("bind({})", Json::Text(b)));
        }
        for s in scripts {
            if let Some(p) = self.page(n) {
                p.app.eval_script(&s);
            }
        }
        self.lifecycle(n, "commit");
        self.lifecycle(n, "DOMContentLoaded");
        let ts = map(vec![("timestamp", num(now_seconds()))]);
        self.page_event(n, "Page.domContentEventFired", ts.clone());
        self.lifecycle(n, "load");
        self.page_event(n, "Page.loadEventFired", ts);
        let id = self.pages[i].id.clone();
        self.page_event(
            n,
            "Page.frameStoppedLoading",
            map(vec![("frameId", text(id))]),
        );
        self.lifecycle(n, "networkAlmostIdle");
        self.lifecycle(n, "networkIdle");
        self.target_event(
            "Target.targetInfoChanged",
            map(vec![("targetInfo", self.info(Target::Page(n)))]),
        );
        self.target_event(
            "Target.targetInfoChanged",
            map(vec![("targetInfo", self.info(Target::Tab(n)))]),
        );
        self.publish();
    }

    /// Open `url` in page `n`; why it could not be, if it could not.
    fn go(&mut self, n: u64, url: url::Url) -> Option<String> {
        let loader = format!("{:032X}", random());
        self.started(n, &loader);
        let fetcher = self.fetcher.clone();
        let p = self.page(n)?;
        p.app.navigate_to(url);
        headless::settle(&mut p.app, &fetcher);
        p.app.show_page_only(true);
        let error = p.app.page_error();
        self.arrived(n);
        error
    }

    /// Run a call of the shim in page `n`, and read its JSON.
    fn shim(&mut self, n: u64, call: &str) -> Result<Json, Wrong> {
        let p = self
            .page(n)
            .ok_or_else(|| wrong("No target with given id found"))?;
        let code = format!("({SHIM}).{call}");
        let out = p.app.eval_script(&code);
        if out.is_empty() {
            return Err(wrong(
                "Execution context was destroyed, or scripts are off.",
            ));
        }
        Json::parse(&out).map_err(|_| wrong(out))
    }

    /// A call to the page's script that may wait for a promise.
    fn script(&mut self, n: u64, call: &str) -> Answer {
        let j = self.shim(n, call)?;
        if let Some(pending) = j.get("pending").number() {
            return Ok(Outcome::Later(n, pending));
        }
        now(j)
    }

    fn check_waiting(&mut self, n: u64) {
        let Some(i) = self.page_index(n) else { return };
        if self.pages[i].waiting.is_empty() {
            return;
        }
        let waiting = std::mem::take(&mut self.pages[i].waiting);
        let mut still = Vec::new();
        for w in waiting {
            let got = self.shim(n, &format!("take({})", w.number));
            match got {
                Ok(j) => self.reply(w.conn, w.session.as_deref(), w.id, Ok(Outcome::Now(j))),
                // Not settled yet: `take` gave nothing, which is no JSON.
                Err(_) if w.since.elapsed() < PATIENCE => still.push(w),
                Err(_) => self.reply(
                    w.conn,
                    w.session.as_deref(),
                    w.id,
                    Err(wrong("The promise did not settle in time.")),
                ),
            }
        }
        if let Some(i) = self.page_index(n) {
            still.append(&mut self.pages[i].waiting);
            self.pages[i].waiting = still;
        }
    }

    fn check_bindings(&mut self, n: u64) {
        let Some(i) = self.page_index(n) else { return };
        if self.pages[i].bindings.is_empty() {
            return;
        }
        let Ok(calls) = self.shim(n, "calls()") else {
            return;
        };
        let context = self.pages[i].worlds[0].context;
        for c in calls.list() {
            let (Some(name), Some(payload)) = (c.list().first(), c.list().get(1)) else {
                continue;
            };
            self.page_event(
                n,
                "Runtime.bindingCalled",
                map(vec![
                    ("name", name.clone()),
                    ("payload", payload.clone()),
                    ("executionContextId", num(context as f64)),
                ]),
            );
        }
    }

    fn reply(&mut self, conn: u64, session: Option<&str>, id: Json, a: Answer) {
        let mut m = vec![("id", id.clone())];
        match a {
            Ok(Outcome::Now(r)) => m.push(("result", r)),
            Ok(Outcome::Later(n, number)) => {
                if let Some(p) = self.page(n) {
                    p.waiting.push(Waiting {
                        conn,
                        session: session.map(str::to_string),
                        id,
                        number,
                        since: Instant::now(),
                    });
                }
                // The promise may have settled already.
                self.check_waiting(n);
                return;
            }
            Err(Wrong(code, message)) => m.push((
                "error",
                map(vec![("code", num(code as f64)), ("message", text(message))]),
            )),
        }
        if let Some(s) = session {
            m.push(("sessionId", text(s)));
        }
        self.send(conn, &map(m));
    }

    fn message(&mut self, conn: u64, raw: &str) {
        let Ok(m) = Json::parse(raw) else {
            return;
        };
        let id = m.get("id").clone();
        let method = m.get("method").text().unwrap_or("").to_string();
        let params = m.get("params").clone();
        let session = m.get("sessionId").text().map(str::to_string);
        let target = match &session {
            Some(s) => match self.sessions.get(s) {
                Some(s) => s.target,
                None => {
                    let e = Wrong(-32001, "Session with given id not found.".to_string());
                    self.reply(conn, session.as_deref(), id, Err(e));
                    return;
                }
            },
            None => match self.conns.get(&conn).and_then(|c| c.page) {
                Some(n) => Target::Page(n),
                None => Target::Browser,
            },
        };
        let a = self.call(conn, session.as_deref(), target, &method, &params);
        if matches!(a, Err(Wrong(1, _))) {
            // Browser.close: answered, then gone.
            self.reply(conn, session.as_deref(), id, now(empty()));
            std::process::exit(0);
        }
        self.reply(conn, session.as_deref(), id, a);
        // What the call made happen.
        if let Target::Page(n) | Target::Tab(n) = target {
            if method.starts_with("Input.") || method.starts_with("Runtime.") {
                let fetcher = self.fetcher.clone();
                if let Some(p) = self.page(n) {
                    headless::settle(&mut p.app, &fetcher);
                    p.app.show_page_only(true);
                }
                self.news(n);
            }
        }
    }

    fn call(
        &mut self,
        conn: u64,
        session: Option<&str>,
        target: Target,
        method: &str,
        p: &Json,
    ) -> Answer {
        // What any target takes.
        match method {
            "Browser.getVersion" => {
                return now(map(vec![
                    ("protocolVersion", text("1.3")),
                    (
                        "product",
                        text(format!("CoGgg/{}", env!("CARGO_PKG_VERSION"))),
                    ),
                    ("revision", text("")),
                    ("userAgent", text(coggg_browser::net::USER_AGENT)),
                    ("jsVersion", text("CoGgg JS")),
                ]))
            }
            "Browser.close" => return Err(Wrong(1, String::new())),
            "Browser.getWindowForTarget" => {
                let (w, h) = self.pages.first().map_or(VIEW, |p| p.size);
                return now(map(vec![
                    ("windowId", num(1)),
                    (
                        "bounds",
                        map(vec![
                            ("left", num(0)),
                            ("top", num(0)),
                            ("width", num(w)),
                            ("height", num(h)),
                            ("windowState", text("normal")),
                        ]),
                    ),
                ]));
            }
            "Target.setDiscoverTargets" => {
                let on = p.get("discover").flag().unwrap_or(false);
                let was = self.conns.get(&conn).is_some_and(|c| c.discover);
                if let Some(c) = self.conns.get_mut(&conn) {
                    c.discover = on;
                }
                if on && !was {
                    let ns: Vec<u64> = self.pages.iter().map(|p| p.n).collect();
                    for n in ns {
                        for t in [Target::Tab(n), Target::Page(n)] {
                            let info = self.info(t);
                            self.event_to(
                                conn,
                                None,
                                "Target.targetCreated",
                                map(vec![("targetInfo", info)]),
                            );
                        }
                    }
                }
                return now(empty());
            }
            "Target.getTargets" => {
                let mut all = Vec::new();
                for p in &self.pages {
                    all.push(self.info(Target::Tab(p.n)));
                    all.push(self.info(Target::Page(p.n)));
                }
                return now(map(vec![("targetInfos", Json::List(all))]));
            }
            "Target.getTargetInfo" => {
                let t = match p.get("targetId").text() {
                    Some(id) => self
                        .target_of(id)
                        .ok_or_else(|| wrong("No target with given id found"))?,
                    None => target,
                };
                return now(map(vec![("targetInfo", self.info(t))]));
            }
            "Target.setAutoAttach" => {
                let filter = p.get("filter").clone();
                match session {
                    Some(s) => {
                        if let Some(sess) = self.sessions.get_mut(s) {
                            sess.attach = Some(filter.clone());
                        }
                        // A tab's page is its child.
                        if let Target::Tab(n) = target {
                            let has = self.sessions.values().any(|x| {
                                x.parent.as_deref() == Some(s) && x.target == Target::Page(n)
                            });
                            if Self::takes(&filter, "page") && !has {
                                self.attach(conn, Target::Page(n), Some(s.to_string()));
                            }
                        }
                    }
                    None => {
                        if let Some(c) = self.conns.get_mut(&conn) {
                            c.attach = Some(filter.clone());
                        }
                        if p.get("autoAttach").flag().unwrap_or(false) {
                            self.auto_attach(conn, &filter);
                        }
                    }
                }
                return now(empty());
            }
            "Target.attachToTarget" => {
                let id = p.get("targetId").text().unwrap_or("");
                let t = self
                    .target_of(id)
                    .ok_or_else(|| wrong("No target with given id found"))?;
                let s = self.attach(conn, t, None);
                return now(map(vec![("sessionId", text(s))]));
            }
            "Target.attachToBrowserTarget" => {
                let s = self.attach(conn, Target::Browser, None);
                return now(map(vec![("sessionId", text(s))]));
            }
            "Target.detachFromTarget" => {
                if let Some(s) = p.get("sessionId").text() {
                    self.detach(s);
                }
                return now(empty());
            }
            "Target.createTarget" => {
                let url = p.get("url").text().unwrap_or("about:blank").to_string();
                let n = self.create();
                let id = self.page(n).map(|p| p.id.clone()).unwrap_or_default();
                if url != "about:blank" && !url.is_empty() {
                    if let Ok(u) = crate::scrape::address(&url) {
                        self.go(n, u);
                    }
                }
                return now(map(vec![("targetId", text(id))]));
            }
            "Target.closeTarget" => {
                let id = p.get("targetId").text().unwrap_or("");
                let t = self
                    .target_of(id)
                    .ok_or_else(|| wrong("No target with given id found"))?;
                if let Target::Tab(n) | Target::Page(n) = t {
                    self.close(n);
                }
                return now(map(vec![("success", true.into())]));
            }
            "Target.createBrowserContext" => {
                return now(map(vec![(
                    "browserContextId",
                    text(format!("{:032X}", random())),
                )]))
            }
            "Target.getBrowserContexts" => {
                return now(map(vec![("browserContextIds", Json::List(vec![]))]))
            }
            "Target.activateTarget"
            | "Target.disposeBrowserContext"
            | "Target.setRemoteLocations"
            | "Browser.setDownloadBehavior"
            | "Browser.grantPermissions"
            | "Browser.resetPermissions"
            | "Browser.setPermission"
            | "Browser.setWindowBounds"
            | "Storage.clearDataForOrigin"
            | "Runtime.runIfWaitingForDebugger" => return now(empty()),
            _ => {}
        }
        let n = match target {
            Target::Page(n) | Target::Tab(n) => n,
            Target::Browser => {
                return Err(Wrong(-32601, format!("'{method}' wasn't found")));
            }
        };
        self.page_call(n, method, p)
    }

    fn create(&mut self) -> u64 {
        let n = self.new_page();
        for t in [Target::Tab(n), Target::Page(n)] {
            let info = self.info(t);
            self.target_event("Target.targetCreated", map(vec![("targetInfo", info)]));
        }
        let conns: Vec<(u64, Json)> = self
            .conns
            .iter()
            .filter_map(|(c, conn)| conn.attach.clone().map(|f| (*c, f)))
            .collect();
        for (c, f) in conns {
            for (kind, t) in [("tab", Target::Tab(n)), ("page", Target::Page(n))] {
                if Self::takes(&f, kind) {
                    self.attach(c, t, None);
                }
            }
        }
        self.publish();
        n
    }

    fn detach(&mut self, s: &str) {
        let Some(sess) = self.sessions.remove(s) else {
            return;
        };
        let target = match sess.target {
            Target::Browser => self.browser.clone(),
            Target::Tab(n) => self.page(n).map(|p| p.tab.clone()).unwrap_or_default(),
            Target::Page(n) => self.page(n).map(|p| p.id.clone()).unwrap_or_default(),
        };
        self.event_to(
            sess.conn,
            sess.parent.as_deref(),
            "Target.detachedFromTarget",
            map(vec![("sessionId", text(s)), ("targetId", text(target))]),
        );
        // Its children go with it.
        let children: Vec<String> = self
            .sessions
            .iter()
            .filter(|(_, x)| x.parent.as_deref() == Some(s))
            .map(|(k, _)| k.clone())
            .collect();
        for c in children {
            self.detach(&c);
        }
    }

    fn close(&mut self, n: u64) {
        let ids: Vec<String> = self
            .sessions
            .iter()
            .filter(|(_, s)| matches!(s.target, Target::Tab(m) | Target::Page(m) if m == n))
            .map(|(k, _)| k.clone())
            .collect();
        for s in ids {
            self.detach(&s);
        }
        let Some(i) = self.page_index(n) else { return };
        let (tab, id) = (self.pages[i].tab.clone(), self.pages[i].id.clone());
        self.pages.remove(i);
        for t in [id, tab] {
            self.target_event("Target.targetDestroyed", map(vec![("targetId", text(t))]));
        }
        self.publish();
    }

    fn world_of(&self, n: u64, context: Option<f64>) -> Result<(), Wrong> {
        let Some(c) = context else { return Ok(()) };
        let p = self
            .pages
            .iter()
            .find(|p| p.n == n)
            .ok_or_else(|| wrong("No target"))?;
        if p.worlds.iter().any(|w| w.context as f64 == c) {
            Ok(())
        } else {
            Err(wrong("Cannot find context with specified id"))
        }
    }

    fn page_call(&mut self, n: u64, method: &str, p: &Json) -> Answer {
        let i = self
            .page_index(n)
            .ok_or_else(|| wrong("No target with given id found"))?;
        match method {
            "Runtime.enable" => {
                let contexts: Vec<Json> = self.pages[i]
                    .worlds
                    .iter()
                    .map(|w| self.context(i, w))
                    .collect();
                for c in contexts {
                    self.page_event(
                        n,
                        "Runtime.executionContextCreated",
                        map(vec![("context", c)]),
                    );
                }
                now(empty())
            }
            "Page.getFrameTree" => now(map(vec![(
                "frameTree",
                map(vec![
                    ("frame", self.frame(i)),
                    ("childFrames", Json::List(vec![])),
                ]),
            )])),
            "Page.getResourceTree" => now(map(vec![(
                "frameTree",
                map(vec![
                    ("frame", self.frame(i)),
                    ("childFrames", Json::List(vec![])),
                    ("resources", Json::List(vec![])),
                ]),
            )])),
            "Page.createIsolatedWorld" => {
                let name = p.get("worldName").text().unwrap_or("").to_string();
                now(map(vec![(
                    "executionContextId",
                    num(self.world(n, &name) as f64),
                )]))
            }
            "Page.addScriptToEvaluateOnNewDocument" => {
                let source = p.get("source").text().unwrap_or("").to_string();
                let world = p.get("worldName").text().unwrap_or("").to_string();
                if !world.is_empty() {
                    self.world(n, &world);
                }
                let id = self.new_id().to_string();
                if let Some(pg) = self.page(n) {
                    pg.scripts.push((id.clone(), source, world));
                }
                now(map(vec![("identifier", text(id))]))
            }
            "Page.removeScriptToEvaluateOnNewDocument" => {
                let id = p.get("identifier").text().unwrap_or("").to_string();
                if let Some(pg) = self.page(n) {
                    pg.scripts.retain(|s| s.0 != id);
                }
                now(empty())
            }
            "Page.navigate" => {
                let to = p.get("url").text().unwrap_or("");
                let url = crate::scrape::address(to)
                    .map_err(|e| Wrong(-32000, format!("Cannot navigate to invalid URL: {e}")))?;
                let error = self.go(n, url);
                let pg = &self.pages[self.page_index(n).ok_or_else(|| wrong("gone"))?];
                let mut r = vec![
                    ("frameId", text(pg.id.clone())),
                    ("loaderId", text(pg.loader.clone())),
                ];
                if let Some(e) = error {
                    r.push(("errorText", text(format!("net::ERR_FAILED ({e})"))));
                }
                now(map(r))
            }
            "Page.reload" => {
                let fetcher = self.fetcher.clone();
                let loader = format!("{:032X}", random());
                self.started(n, &loader);
                if let Some(pg) = self.page(n) {
                    pg.app.press(Button::Reload);
                    headless::settle(&mut pg.app, &fetcher);
                    pg.app.show_page_only(true);
                }
                self.arrived(n);
                now(empty())
            }
            "Page.stopLoading" => {
                self.pages[i].app.stop();
                now(empty())
            }
            "Page.getNavigationHistory" => {
                let pg = &self.pages[i];
                let h = &pg.app.nav.history;
                let entries: Vec<Json> = h
                    .entries()
                    .iter()
                    .enumerate()
                    .map(|(k, u)| {
                        map(vec![
                            ("id", num(k as f64)),
                            ("url", text(u.to_string())),
                            ("userTypedURL", text(u.to_string())),
                            (
                                "title",
                                text(if Some(k) == h.index() {
                                    pg.title.clone()
                                } else {
                                    String::new()
                                }),
                            ),
                            ("transitionType", text("typed")),
                        ])
                    })
                    .collect();
                now(map(vec![
                    ("currentIndex", num(h.index().unwrap_or(0) as f64)),
                    ("entries", Json::List(entries)),
                ]))
            }
            "Page.navigateToHistoryEntry" => {
                let to = p.get("entryId").number().unwrap_or(0.0) as i64;
                let at = self.pages[i].app.nav.history.index().unwrap_or(0) as i64;
                let fetcher = self.fetcher.clone();
                let steps = to - at;
                for _ in 0..steps.unsigned_abs() {
                    if let Some(pg) = self.page(n) {
                        pg.app.press(if steps < 0 {
                            Button::Back
                        } else {
                            Button::Forward
                        });
                        headless::settle(&mut pg.app, &fetcher);
                        pg.app.show_page_only(true);
                    }
                }
                self.news(n);
                now(empty())
            }
            "Page.close" => {
                self.close(n);
                now(empty())
            }
            "Page.getLayoutMetrics" => Ok(Outcome::Now(self.shim(n, "metrics()")?)),
            "Page.captureScreenshot" => self.screenshot(n, p),
            "Page.printToPDF" => self.pdf(n, p),
            "IO.read" => {
                let h = p.get("handle").text().unwrap_or("").to_string();
                let size = p.get("size").number().unwrap_or(1048576.0).max(1.0) as usize;
                let (bytes, at) = self
                    .streams
                    .get_mut(&h)
                    .ok_or_else(|| wrong("Invalid stream handle"))?;
                let end = (*at + size).min(bytes.len());
                let part = coggg_browser::socket::base64(&bytes[*at..end]);
                *at = end;
                let eof = end >= bytes.len();
                now(map(vec![
                    ("base64Encoded", true.into()),
                    ("data", text(part)),
                    ("eof", eof.into()),
                ]))
            }
            "IO.close" => {
                if let Some(h) = p.get("handle").text() {
                    self.streams.remove(h);
                }
                now(empty())
            }
            "Emulation.setDeviceMetricsOverride" => {
                let w = p.get("width").number().unwrap_or(0.0);
                let h = p.get("height").number().unwrap_or(0.0);
                let size = if w <= 0.0 || h <= 0.0 {
                    VIEW
                } else {
                    (w.clamp(1.0, 16384.0) as u32, h.clamp(1.0, 16384.0) as u32)
                };
                self.resize(n, size);
                now(empty())
            }
            "Emulation.clearDeviceMetricsOverride" => {
                self.resize(n, VIEW);
                now(empty())
            }
            "Runtime.evaluate" => {
                self.world_of(n, p.get("contextId").number())?;
                let code = p.get("expression").text().unwrap_or("");
                let by_value = p.get("returnByValue").flag().unwrap_or(false);
                let wait = p.get("awaitPromise").flag().unwrap_or(false);
                self.script(
                    n,
                    &format!(
                        "evaluate({},{by_value},{wait})",
                        Json::Text(code.to_string())
                    ),
                )
            }
            "Runtime.callFunctionOn" => {
                if p.get("objectId").text().is_none() {
                    self.world_of(n, p.get("executionContextId").number())?;
                }
                let f = p.get("functionDeclaration").text().unwrap_or("");
                let me = match p.get("objectId").text() {
                    Some(o) => Json::Text(o.to_string()),
                    None => Json::Null,
                };
                let args = match p.get("arguments") {
                    Json::List(l) => Json::List(l.clone()),
                    _ => Json::List(vec![]),
                };
                let by_value = p.get("returnByValue").flag().unwrap_or(false);
                let wait = p.get("awaitPromise").flag().unwrap_or(false);
                self.script(
                    n,
                    &format!(
                        "call({},{me},{args},{by_value},{wait})",
                        Json::Text(f.to_string())
                    ),
                )
            }
            "Runtime.getProperties" => {
                let o = p.get("objectId").text().unwrap_or("");
                Ok(Outcome::Now(self.shim(
                    n,
                    &format!("properties({})", Json::Text(o.into())),
                )?))
            }
            "Runtime.releaseObject" => {
                let o = p.get("objectId").text().unwrap_or("");
                let _ = self.shim(n, &format!("release({})", Json::Text(o.into())));
                now(empty())
            }
            "Runtime.releaseObjectGroup" => now(empty()),
            "Runtime.addBinding" => {
                let name = p.get("name").text().unwrap_or("").to_string();
                if name.is_empty() {
                    return Err(wrong("A binding needs a name"));
                }
                if !self.pages[i].bindings.contains(&name) {
                    self.pages[i].bindings.push(name.clone());
                }
                let _ = self.shim(n, &format!("bind({})", Json::Text(name)));
                now(empty())
            }
            "Runtime.removeBinding" => {
                let name = p.get("name").text().unwrap_or("");
                self.pages[i].bindings.retain(|b| b != name);
                now(empty())
            }
            "DOM.describeNode" => {
                let o = self.object(n, p)?;
                let frame = self.pages[i].id.clone();
                Ok(Outcome::Now(self.shim(
                    n,
                    &format!("node({},{})", Json::Text(o), Json::Text(frame)),
                )?))
            }
            "DOM.resolveNode" => {
                let o = self.object(n, p)?;
                let j = self.shim(n, &format!("byNumber({o})"))?;
                now(j)
            }
            "DOM.getDocument" => {
                let d = self.shim(n, "evaluate('document',false,false)")?;
                let o = d
                    .at(&["result", "objectId"])
                    .text()
                    .unwrap_or("")
                    .to_string();
                let frame = self.pages[i].id.clone();
                let j = self.shim(n, &format!("node({},{})", Json::Text(o), Json::Text(frame)))?;
                now(map(vec![("root", j.get("node").clone())]))
            }
            "DOM.getContentQuads" => {
                let o = self.object(n, p)?;
                let j = self.shim(n, &format!("quads({})", Json::Text(o)))?;
                now(j)
            }
            "DOM.getBoxModel" => {
                let o = self.object(n, p)?;
                let j = self.shim(n, &format!("box({})", Json::Text(o)))?;
                now(j)
            }
            "DOM.scrollIntoViewIfNeeded" => {
                let o = self.object(n, p)?;
                self.shim(n, &format!("show({})", Json::Text(o)))?;
                now(empty())
            }
            "Input.dispatchMouseEvent" => {
                self.mouse(n, p);
                now(empty())
            }
            "Input.dispatchKeyEvent" => {
                self.key(n, p);
                now(empty())
            }
            "Input.insertText" => {
                let t = p.get("text").text().unwrap_or("").to_string();
                if !t.is_empty() {
                    self.pages[i].app.key(Key::Char(t), Mods::default());
                }
                now(empty())
            }
            "Network.getCookies" | "Storage.getCookies" => {
                now(map(vec![("cookies", Json::List(vec![]))]))
            }
            "Page.enable"
            | "Page.disable"
            | "Page.setLifecycleEventsEnabled"
            | "Page.setBypassCSP"
            | "Page.setInterceptFileChooserDialog"
            | "Page.setInputVisualization"
            | "Page.bringToFront"
            | "Page.setRPHRegistrationMode"
            | "Page.setWebLifecycleState"
            | "Page.handleJavaScriptDialog"
            | "Page.setFontFamilies"
            | "Page.setFontSizes"
            | "Page.setDownloadBehavior"
            | "Page.addCompilationCache"
            | "Runtime.disable"
            | "Runtime.setCustomObjectFormatterEnabled"
            | "Runtime.setAsyncCallStackDepth"
            | "Runtime.discardConsoleEntries"
            | "Network.enable"
            | "Network.disable"
            | "Network.setCacheDisabled"
            | "Network.setBypassServiceWorker"
            | "Network.setExtraHTTPHeaders"
            | "Network.setUserAgentOverride"
            | "Network.emulateNetworkConditions"
            | "Network.emulateNetworkConditionsByRule"
            | "Network.overrideNetworkState"
            | "Network.setBlockedURLs"
            | "Network.clearBrowserCookies"
            | "Network.clearBrowserCache"
            | "Fetch.disable"
            | "Performance.enable"
            | "Performance.disable"
            | "Log.enable"
            | "Log.disable"
            | "Log.startViolationsReport"
            | "Audits.enable"
            | "Security.enable"
            | "Security.setIgnoreCertificateErrors"
            | "Inspector.enable"
            | "ServiceWorker.enable"
            | "DOM.enable"
            | "DOM.disable"
            | "CSS.enable"
            | "CSS.disable"
            | "Debugger.enable"
            | "Debugger.disable"
            | "Debugger.setSkipAllPauses"
            | "Debugger.setAsyncCallStackDepth"
            | "Profiler.enable"
            | "Profiler.disable"
            | "HeapProfiler.enable"
            | "HeapProfiler.disable"
            | "HeapProfiler.collectGarbage"
            | "Accessibility.enable"
            | "Accessibility.disable"
            | "Emulation.setTouchEmulationEnabled"
            | "Emulation.setFocusEmulationEnabled"
            | "Emulation.setEmulatedMedia"
            | "Emulation.setEmulatedVisionDeficiency"
            | "Emulation.setDefaultBackgroundColorOverride"
            | "Emulation.setScrollbarsHidden"
            | "Emulation.setCPUThrottlingRate"
            | "Emulation.setIdleOverride"
            | "Emulation.clearIdleOverride"
            | "Emulation.setLocaleOverride"
            | "Emulation.setTimezoneOverride"
            | "Emulation.setGeolocationOverride"
            | "Emulation.clearGeolocationOverride"
            | "Emulation.setUserAgentOverride"
            | "Emulation.setAutoDarkModeOverride"
            | "Input.setIgnoreInputEvents"
            | "Input.setInterceptDrags"
            | "Target.setAutoAttach" => now(empty()),
            "Performance.getMetrics" => now(map(vec![("metrics", Json::List(vec![]))])),
            _ => Err(Wrong(-32601, format!("'{method}' wasn't found"))),
        }
    }

    /// The context of a world in page `n`, made if it isn't there.
    fn world(&mut self, n: u64, name: &str) -> i64 {
        let Some(i) = self.page_index(n) else {
            return 0;
        };
        if let Some(w) = self.pages[i].worlds.iter().find(|w| w.name == name) {
            return w.context;
        }
        let context = self.new_id() as i64;
        self.pages[i].worlds.push(World {
            name: name.to_string(),
            context,
        });
        let w = World {
            name: name.to_string(),
            context,
        };
        let c = self.context(i, &w);
        self.page_event(
            n,
            "Runtime.executionContextCreated",
            map(vec![("context", c)]),
        );
        context
    }

    /// The object a DOM call names: by `objectId`, or by `backendNodeId`
    /// or `nodeId`, which are the same numbers here.
    fn object(&self, _n: u64, p: &Json) -> Result<String, Wrong> {
        if let Some(o) = p.get("objectId").text() {
            return Ok(o.to_string());
        }
        for k in ["backendNodeId", "nodeId"] {
            if let Some(v) = p.get(k).number() {
                return Ok((v as u64).to_string());
            }
        }
        Err(wrong(
            "Either nodeId, backendNodeId or objectId must be specified",
        ))
    }

    fn resize(&mut self, n: u64, size: (u32, u32)) {
        let fetcher = self.fetcher.clone();
        if let Some(pg) = self.page(n) {
            pg.size = size;
            pg.app.set_size(size.0 as f32, size.1 as f32);
            headless::settle(&mut pg.app, &fetcher);
        }
    }

    fn mouse(&mut self, n: u64, p: &Json) {
        let Some(pg) = self.page(n) else { return };
        let x = p.get("x").number().unwrap_or(0.0) as f32;
        let y = p.get("y").number().unwrap_or(0.0) as f32;
        let r = pg.app.page_rect();
        let zoom = pg.app.zoom_percent() as f32 / 100.0;
        let (wx, wy) = (r.x + x * zoom, r.y + y * zoom);
        match p.get("type").text().unwrap_or("") {
            "mouseMoved" => pg.app.mouse_move(wx, wy),
            "mousePressed" => {
                pg.app.mouse_move(wx, wy);
                pg.app.mouse_down(wx, wy);
            }
            "mouseReleased" => {
                pg.app.mouse_move(wx, wy);
                pg.app.mouse_up();
            }
            "mouseWheel" => {
                pg.app.mouse_move(wx, wy);
                let dx = p.get("deltaX").number().unwrap_or(0.0) as f32;
                let dy = p.get("deltaY").number().unwrap_or(0.0) as f32;
                pg.app.wheel_both(dx, dy);
            }
            _ => {}
        }
    }

    fn key(&mut self, n: u64, p: &Json) {
        let kind = p.get("type").text().unwrap_or("");
        if kind != "keyDown" && kind != "rawKeyDown" {
            return;
        }
        let bits = p.get("modifiers").number().unwrap_or(0.0) as u32;
        let mods = Mods {
            alt: bits & 1 != 0,
            ctrl: bits & 2 != 0,
            meta: bits & 4 != 0,
            shift: bits & 8 != 0,
        };
        let name = p.get("key").text().unwrap_or("");
        let typed = p.get("text").text().unwrap_or("");
        let key = match name {
            "Enter" => Key::Enter,
            "Tab" => Key::Tab,
            "Backspace" => Key::Backspace,
            "Delete" => Key::Delete,
            "Escape" => Key::Escape,
            "ArrowLeft" => Key::Left,
            "ArrowRight" => Key::Right,
            "ArrowUp" => Key::Up,
            "ArrowDown" => Key::Down,
            "Home" => Key::Home,
            "End" => Key::End,
            "PageUp" => Key::PageUp,
            "PageDown" => Key::PageDown,
            " " => Key::Space,
            _ if !typed.is_empty() && !typed.starts_with(|c: char| c.is_control()) => {
                Key::Char(typed.to_string())
            }
            k if k.chars().count() == 1 && (mods.ctrl || mods.meta || mods.alt) => {
                Key::Char(k.to_string())
            }
            _ => return,
        };
        if let Some(pg) = self.page(n) {
            pg.app.key(key, mods);
        }
    }

    fn screenshot(&mut self, n: u64, p: &Json) -> Answer {
        let format = p.get("format").text().unwrap_or("png");
        if format != "png" {
            return Err(wrong(format!(
                "CoGgg writes screenshots as PNG only, not {format}"
            )));
        }
        // With no clip, past the view means the whole page, as Puppeteer
        // asks for a full page.
        let whole = p.get("clip").is_null() && p.get("captureBeyondViewport").flag() == Some(true);
        let clip = if whole {
            let m = self.shim(n, "metrics()")?;
            let size = m.get("cssContentSize");
            map(vec![
                ("x", num(0)),
                ("y", num(0)),
                (
                    "width",
                    num(size.get("width").number().unwrap_or(VIEW.0 as f64)),
                ),
                (
                    "height",
                    num(size.get("height").number().unwrap_or(VIEW.1 as f64)),
                ),
            ])
        } else {
            p.get("clip").clone()
        };
        let fetcher = self.fetcher.clone();
        let scrolled = self.shim(n, "scrolled()").ok();
        let pg = self.page(n).ok_or_else(|| wrong("No target"))?;
        let (vw, vh) = pg.size;
        let (sx, sy) = scrolled
            .map(|s| {
                let l = s.list();
                (
                    l.first().and_then(Json::number).unwrap_or(0.0) as f32,
                    l.get(1).and_then(Json::number).unwrap_or(0.0) as f32,
                )
            })
            .unwrap_or((0.0, 0.0));
        let canvas = if clip.is_null() {
            headless::frame(&mut pg.app, vw, vh)
        } else {
            let x = clip.get("x").number().unwrap_or(0.0) as f32;
            let y = clip.get("y").number().unwrap_or(0.0) as f32;
            let w = clip.get("width").number().unwrap_or(vw as f64) as f32;
            let h = clip.get("height").number().unwrap_or(vh as f64) as f32;
            let (vx, vy) = (x - sx, y - sy);
            let inside =
                vx >= 0.0 && vy >= 0.0 && vx + w <= vw as f32 + 0.5 && vy + h <= vh as f32 + 0.5;
            let (canvas, at) = if inside {
                (headless::frame(&mut pg.app, vw, vh), (vx, vy))
            } else {
                // Past the view: the view is made as tall as the page down
                // to the bottom of the clip, from the top.
                let tall = ((y + h).ceil() as u32).clamp(vh, 16384);
                let wide = ((x + w).ceil() as u32).clamp(vw, 16384);
                pg.app.set_size(wide as f32, tall as f32);
                headless::settle(&mut pg.app, &fetcher);
                let _ = pg.app.eval_script("scrollTo(0,0)");
                let c = headless::frame(&mut pg.app, wide, tall);
                pg.app.set_size(vw as f32, vh as f32);
                let _ = pg.app.eval_script(&format!("scrollTo({sx},{sy})"));
                headless::settle(&mut pg.app, &fetcher);
                (c, (x, y))
            };
            let rect = tiny_skia::IntRect::from_xywh(
                at.0.max(0.0).round() as i32,
                at.1.max(0.0).round() as i32,
                w.max(1.0).round() as u32,
                h.max(1.0).round() as u32,
            );
            let cut = rect.and_then(|r| canvas.pixmap.clone_rect(r));
            let png = match cut {
                Some(c) => c.encode_png(),
                None => canvas.pixmap.encode_png(),
            }
            .map_err(|e| wrong(e.to_string()))?;
            return now(map(vec![(
                "data",
                text(coggg_browser::socket::base64(&png)),
            )]));
        };
        let png = canvas
            .pixmap
            .encode_png()
            .map_err(|e| wrong(e.to_string()))?;
        now(map(vec![(
            "data",
            text(coggg_browser::socket::base64(&png)),
        )]))
    }

    fn pdf(&mut self, n: u64, p: &Json) -> Answer {
        let fetcher = self.fetcher.clone();
        let pg = self.page(n).ok_or_else(|| wrong("No target"))?;
        let mut paper = pg.app.page_paper();
        let inch = 96.0;
        let prefer_css = p.get("preferCSSPageSize").flag().unwrap_or(false);
        if !prefer_css {
            let w = p.get("paperWidth").number().unwrap_or(8.5) as f32;
            let h = p.get("paperHeight").number().unwrap_or(11.0) as f32;
            let (w, h) = if p.get("landscape").flag().unwrap_or(false) {
                (h, w)
            } else {
                (w, h)
            };
            paper.width = w * inch;
            paper.height = h * inch;
            let m = |k: &str| p.get(k).number().unwrap_or(0.4) as f32 * inch;
            paper.margins = [
                m("marginTop"),
                m("marginRight"),
                m("marginBottom"),
                m("marginLeft"),
            ];
        }
        paper.scale = p.get("scale").number().unwrap_or(1.0).clamp(0.1, 2.0) as f32;
        paper.backgrounds = p.get("printBackground").flag().unwrap_or(false);
        if let Some(r) = p.get("pageRanges").text().filter(|r| !r.trim().is_empty()) {
            let first = r.split(',').next().unwrap_or("").trim();
            let (a, b) = first.split_once('-').unwrap_or((first, first));
            if let (Ok(a), Ok(b)) = (a.trim().parse(), b.trim().parse()) {
                paper.range = Some((a, b));
            }
        }
        let pdf = pg
            .app
            .print_pdf(&paper)
            .ok_or_else(|| wrong("There is no page to print"))?;
        headless::settle(&mut pg.app, &fetcher);
        if p.get("transferMode").text() == Some("ReturnAsStream") {
            let h = format!("{}", self.new_id());
            self.streams.insert(h.clone(), (pdf, 0));
            return now(map(vec![("data", text("")), ("stream", text(h))]));
        }
        now(map(vec![(
            "data",
            text(coggg_browser::socket::base64(&pdf)),
        )]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_take_what_puppeteer_asks_for() {
        let browser = Json::parse(r#"[{"type":"page","exclude":true},{}]"#).unwrap();
        assert!(Cdp::takes(&browser, "tab"));
        assert!(!Cdp::takes(&browser, "page"));
        let tab = Json::parse("[{}]").unwrap();
        assert!(Cdp::takes(&tab, "page"));
        // With no filter, as Playwright asks: pages, not tabs.
        assert!(Cdp::takes(&Json::Null, "page"));
        assert!(!Cdp::takes(&Json::Null, "tab"));
    }

    #[test]
    fn frames_go_both_ways() {
        let mut wire = Vec::new();
        // A masked frame, as a client sends.
        let body = b"{\"id\":1}";
        let mask = [1u8, 2, 3, 4];
        wire.push(0x81);
        wire.push(0x80 | body.len() as u8);
        wire.extend_from_slice(&mask);
        wire.extend(body.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        let (fin, op, got) = read_frame(&mut &wire[..]).unwrap();
        assert!(fin);
        assert_eq!(op, 1);
        assert_eq!(got, body);
    }

    #[test]
    fn json_version_names_the_browser_socket() {
        let s = Shown {
            browser: "abc".into(),
            port: 9333,
            origins: Vec::new(),
            pages: vec![("P1".into(), "T".into(), "about:blank".into())],
        };
        let (status, v) = json_page(&s, "/json/version");
        assert_eq!(status, "200 OK");
        let v = Json::parse(&v).unwrap();
        assert_eq!(
            v.get("webSocketDebuggerUrl").text(),
            Some("ws://127.0.0.1:9333/devtools/browser/abc")
        );
        let (_, l) = json_page(&s, "/json/list");
        let l = Json::parse(&l).unwrap();
        assert_eq!(l.list()[0].get("id").text(), Some("P1"));
    }
}
