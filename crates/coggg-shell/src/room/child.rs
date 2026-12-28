//! A room's process: `coggg --room` (3.4). It reads [`ToRoom`] messages on
//! its standard input and writes [`FromRoom`] messages on its standard
//! output, runs the pages of one site and draws them, and asks the window for
//! everything outside the process.

use super::shared::Lane;
use super::watch::{self, End};
use super::{command, load, mouse, FrameNews, FromRoom, Spot, ToRoom};
use crate::app::guests::GuestWish;
use crate::app::room_mode::{RoomOut, TabSummary};
use crate::app::{
    BrowserApp, Button, CursorKind, FontJob, Key, Mods, ScriptFetchJob, ScriptFile, ScriptJob,
};
use crate::canvas::Canvas;
use crate::clipboard::{Clipboard, SharedClipboard};
use crate::mail::Waiting;
use coggg_browser::broker::{Answer, Ask, Broker};
use coggg_browser::referrer::Asker;
use coggg_browser::socket::SocketOrder;
use coggg_browser::wire::{from_bytes, read_frame, to_bytes, write_frame, Bytes};
use coggg_browser::{load_page_for, Fetcher, ImageLimits, ImageLoader, NavRequest, Page, PostData};
use coggg_engine::image::ImageStatus;
use coggg_engine::webfont::FontData;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use url::Url;

/// The kinds of word extensions' scripts get, as the scripts want them.
fn intern(kind: &str) -> Option<&'static str> {
    static ALL: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = all.iter().find(|k| **k == kind) {
        return Some(k);
    }
    if all.len() >= 256 || kind.len() > 64 {
        return None;
    }
    let k: &'static str = Box::leak(kind.to_string().into_boxed_str());
    all.push(k);
    Some(k)
}

/// Parsing and styling recurse into nested elements.
const PAGE_STACK: usize = 64 << 20;

/// Longest a question to the window may take before the page sees an error.
const PATIENCE: Duration = Duration::from_secs(150);

/// How long the room may take to end by itself once the window is gone.
const LAST_ORDERS: Duration = Duration::from_secs(5);

/// Whose scripts can't go on for long now that the window says `m`.
fn whose_end(m: &ToRoom) -> Option<End> {
    match m {
        ToRoom::Halt {} | ToRoom::Bye {} => Some(End::All),
        ToRoom::Load { tab, .. } | ToRoom::Close { tab } | ToRoom::Guest { tab, .. } => {
            Some(End::Of(*tab))
        }
        ToRoom::Command {
            what: command::BACK | command::FORWARD | command::RELOAD | command::STOP,
            ..
        } => Some(End::Shown),
        _ => None,
    }
}

/// What the room's loop hears.
#[allow(clippy::large_enum_variant)]
enum Event {
    Msg(ToRoom),
    Loaded(u64, Box<Page>),
    /// What there is so far of a page that is still arriving.
    Early(u64, Box<Page>),
    Script(Box<ScriptJob>, ScriptFile),
    ScriptFetch(Arc<ScriptFetchJob>, Arc<Mutex<Vec<Waiting>>>),
    Image(u64, Url, ImageStatus),
    Mail,
    /// Something was said to a page in another room.
    Words,
    Font(Box<FontJob>, Result<Arc<FontData>, String>),
    /// The window went away.
    Gone,
}

/// The room's standard output, shared by its threads.
#[derive(Clone)]
struct Out(Arc<Mutex<std::io::Stdout>>);

impl Out {
    fn send(&self, m: &FromRoom) -> bool {
        let bytes = to_bytes(m);
        let mut o = self.0.lock().unwrap_or_else(|e| e.into_inner());
        write_frame(&mut *o, &bytes).is_ok()
    }
}

/// Questions to the window over the pipes: a [`Broker`] for the room's
/// [`Fetcher`].
struct Link {
    out: Out,
    next: AtomicU64,
    waiting: Mutex<HashMap<u64, Sender<Answer>>>,
}

impl Link {
    fn open(&self) -> (u64, Receiver<Answer>) {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = channel();
        self.waiting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);
        (id, rx)
    }

    fn close(&self, id: u64) {
        self.waiting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
    }

    /// An answer came.
    fn deliver(&self, id: u64, a: Answer) {
        let w = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tx) = w.get(&id) {
            let _ = tx.send(a);
        }
    }

    /// The window is gone: nobody will answer.
    fn hang_up(&self) {
        self.waiting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

fn gone() -> Answer {
    Answer::Refused {
        why: "the window didn't answer".into(),
    }
}

/// The last answer of a stream.
fn ends(a: &Answer) -> bool {
    matches!(
        a,
        Answer::End {}
            | Answer::Refused { .. }
            | Answer::Failed { .. }
            | Answer::Text { .. }
            // Of a page that was told of as it came.
            | Answer::Done { .. }
            | Answer::Redirect { .. }
            | Answer::Downloaded { .. }
            | Answer::Go { .. }
    )
}

impl Broker for Link {
    fn ask(&self, ask: Ask) -> Answer {
        let (id, rx) = self.open();
        if !self.out.send(&FromRoom::Ask { id, ask }) {
            self.close(id);
            return gone();
        }
        let a = rx.recv_timeout(PATIENCE).unwrap_or_else(|_| gone());
        self.close(id);
        a
    }

    fn stream(&self, ask: Ask, each: &mut dyn FnMut(Answer) -> bool) {
        let (id, rx) = self.open();
        if !self.out.send(&FromRoom::Ask { id, ask }) {
            self.close(id);
            each(gone());
            return;
        }
        loop {
            let a = rx.recv_timeout(PATIENCE).unwrap_or_else(|_| gone());
            let last = ends(&a);
            if !each(a) && !last {
                // Nobody wants the rest.
                self.out.send(&FromRoom::Order {
                    what: super::order::CANCEL,
                    arg: id.to_string(),
                });
                break;
            }
            if last {
                break;
            }
        }
        self.close(id);
    }

    fn socket(&self, ask: Ask, orders: Receiver<SocketOrder>, each: &(dyn Fn(Answer) + Sync)) {
        let (id, rx) = self.open();
        if !self.out.send(&FromRoom::Ask { id, ask }) {
            self.close(id);
            return each(gone());
        }
        let out = self.out.clone();
        let done = Arc::new(AtomicBool::new(false));
        let stop = done.clone();
        // What the page sends goes out as it comes.
        std::thread::spawn(move || {
            while let Ok(order) = orders.recv() {
                if stop.load(Ordering::Relaxed) || !out.send(&FromRoom::SocketOrder { id, order }) {
                    break;
                }
            }
        });
        // A connection may stay open for hours: no time limit.
        while let Ok(a) = rx.recv() {
            let last = matches!(a, Answer::Closed { .. } | Answer::Refused { .. });
            each(a);
            if last {
                break;
            }
        }
        done.store(true, Ordering::Relaxed);
        self.close(id);
    }
}

/// The window's fonts, read through the window.
struct Fonts(Arc<Link>, Mutex<Option<Vec<PathBuf>>>);

impl coggg_engine::text::FontSource for Fonts {
    fn list(&self) -> Vec<PathBuf> {
        let mut known = self.1.lock().unwrap_or_else(|e| e.into_inner());
        if known.is_none() {
            let list = match self.0.ask(Ask::FontList {}) {
                Answer::Texts { texts } => texts.into_iter().map(PathBuf::from).collect(),
                _ => Vec::new(),
            };
            *known = Some(list);
        }
        known.clone().unwrap_or_default()
    }
    fn read(&self, path: &Path, index: u32) -> Option<Vec<u8>> {
        match self.0.ask(Ask::FontFile {
            path: path.to_string_lossy().into_owned(),
            index,
        }) {
            Answer::File { bytes } => Some(bytes.0),
            _ => None,
        }
    }
    fn coverage(&self, path: &Path) -> Vec<(u32, coggg_engine::fontfile::Ranges)> {
        match self.0.ask(Ask::FontCoverage {
            path: path.to_string_lossy().into_owned(),
        }) {
            Answer::Coverage { fonts } => fonts,
            _ => Vec::new(),
        }
    }
}

/// The window's clipboard, through the window.
struct RoomClipboard(Arc<Link>);

impl Clipboard for RoomClipboard {
    fn get_text(&mut self) -> Option<String> {
        match self.0.ask(Ask::ClipboardText {}) {
            Answer::Text { text } => Some(text),
            _ => None,
        }
    }
    fn set_text(&mut self, text: &str) -> bool {
        matches!(
            self.0.ask(Ask::SetClipboardText {
                text: text.into(),
                html: None
            }),
            Answer::Ok {}
        )
    }
    fn get_html(&mut self) -> Option<String> {
        match self.0.ask(Ask::ClipboardHtml {}) {
            Answer::Text { text } => Some(text).filter(|t| !t.is_empty()),
            _ => None,
        }
    }
    fn set_html(&mut self, html: &str, text: &str) -> bool {
        matches!(
            self.0.ask(Ask::SetClipboardText {
                text: text.into(),
                html: Some(html.into())
            }),
            Answer::Ok {}
        )
    }
}

/// Run as a room until the window goes away. The process's exit code.
pub fn run() -> i32 {
    let out = Out(Arc::new(Mutex::new(std::io::stdout())));
    let link = Arc::new(Link {
        out: out.clone(),
        next: AtomicU64::new(1),
        waiting: Default::default(),
    });
    // The first message says what the room is for. It is read before any
    // other thread starts, so the sandbox covers every one.
    let mut input = std::io::stdin();
    let hello = loop {
        let frame = match read_frame(&mut input) {
            Ok(Some(f)) => f,
            _ => return 0,
        };
        if let Ok(h @ ToRoom::Hello { .. }) = from_bytes::<ToRoom>(&frame) {
            break h;
        }
    };
    let ToRoom::Hello {
        site,
        width,
        height,
        scale,
        javascript,
        zoom: _,
        sandbox,
        keeps,
    } = hello
    else {
        return 0;
    };
    let size = (width, height, scale);
    // Memory for pictures: for the window, and from the graphics card.
    let mut memory = super::shared::handed().into_iter();
    let lane = memory.next().map(|m| Arc::new(Lane::new(m)));
    if let Some(m) = memory.next() {
        crate::graphics::line::see(m);
    }
    coggg_engine::text::set_font_source(Box::new(Fonts(link.clone(), Mutex::new(None))));
    let fetcher = Fetcher::for_room(link.clone(), &site, keeps);
    let walls = if sandbox {
        super::sandbox::enter()
    } else {
        "off".to_string()
    };
    let (tx, rx) = channel::<Event>();
    // Messages from the window, on a thread of their own: answers go
    // straight to whoever waits for them.
    {
        let link = link.clone();
        let tx = tx.clone();
        let lane = lane.clone();
        std::thread::Builder::new()
            .name("from the window".into())
            .spawn(move || {
                let mut input = std::io::stdin();
                while let Ok(Some(frame)) = read_frame(&mut input) {
                    match from_bytes::<ToRoom>(&frame) {
                        Ok(ToRoom::Answer { id, answer }) => link.deliver(id, answer),
                        Ok(ToRoom::Film { news }) => crate::media::line::heard(&news.0),
                        Ok(ToRoom::Seen { turn }) => {
                            if let Some(l) = &lane {
                                l.free(turn);
                            }
                        }
                        Ok(ToRoom::Pictures { news }) => crate::graphics::line::heard(&news.0),
                        Ok(ToRoom::Call { call, news }) => crate::calls::line::heard(call, &news.0),
                        Ok(ToRoom::Microphone { news }) => {
                            crate::calls::line::microphone_heard(&news.0)
                        }
                        Ok(m) => {
                            // These can't wait until scripts are done.
                            if let ToRoom::Front { tabs } = &m {
                                watch::in_front(tabs.clone());
                            }
                            if let Some(e) = whose_end(&m) {
                                watch::wants(e);
                            }
                            if tx.send(Event::Msg(m)).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            eprintln!("coggg room: a message from the window makes no sense ({e})");
                            break;
                        }
                    }
                }
                link.hang_up();
                watch::wants(End::All);
                let _ = tx.send(Event::Gone);
                // A page that is still at work doesn't outlive the window.
                std::thread::sleep(LAST_ORDERS);
                std::process::exit(0);
            })
            .expect("thread");
    }
    // The process that plays films is started by the window.
    {
        let out = out.clone();
        crate::media::line::go_through(Box::new(move |b| {
            let order = Bytes(b);
            out.send(&FromRoom::Film { order });
        }));
    }
    // So are the connections of calls and the microphone.
    {
        let (one, two) = (out.clone(), out.clone());
        crate::calls::line::go_through(crate::calls::line::Ways {
            call: Box::new(move |call, b| {
                let order = Bytes(b);
                one.send(&FromRoom::Call { call, order });
            }),
            microphone: Box::new(move |on| {
                two.send(&FromRoom::Microphone { on });
            }),
        });
    }
    // And the one that draws 3D canvases with the graphics card.
    {
        let out = out.clone();
        crate::graphics::line::go_through(Box::new(move |b| {
            let order = Bytes(b);
            out.send(&FromRoom::Pictures { order });
        }));
    }
    // What extensions' scripts in the room's pages ask is for the window.
    {
        let out = out.clone();
        crate::extensions::go_far(Box::new(move |c| {
            use crate::extensions::FarCall;
            let m = match c {
                FarCall::Ask {
                    ext,
                    tab,
                    frame,
                    url,
                    page,
                    what,
                    ask,
                } => FromRoom::ExtAsk {
                    ext,
                    tab,
                    frame,
                    url,
                    page,
                    what,
                    id: ask.id,
                    kind: ask.kind,
                    values: ask.values.into_iter().map(super::WireDatum).collect(),
                },
                FarCall::Gone { page } => FromRoom::ExtGone { page },
                FarCall::MenuClick { ext, tab, info } => FromRoom::MenuClick { ext, tab, info },
            };
            out.send(&m);
        }));
    }
    // The user can stop the scripts of the pages here: they may go on.
    coggg_script::set_more(watch::more);
    coggg_script::set_memory(watch::memory());
    let mut room = Room::new(
        fetcher,
        &site,
        size,
        javascript,
        out.clone(),
        tx,
        link.clone(),
    );
    room.lane = lane;
    out.send(&FromRoom::Ready {
        pid: std::process::id(),
        sandbox: walls,
    });
    room.run(rx);
    0
}

/// The page of a frame in a page of another room.
struct Guest {
    id: u64,
    app: BrowserApp,
    spot: Spot,
    canvas: Canvas,
    /// How far below the frame's upper edge the picture begins, in pixels.
    top: u32,
    /// Marks of the rows last sent.
    last: Vec<u64>,
    sent: Option<FrameNews>,
    dirty: bool,
}

/// Not more often than the screen can show.
const PICTURE_EVERY: Duration = Duration::from_millis(8);

/// What is due in so short a time is due now.
const SOON: Duration = Duration::from_micros(500);

/// When the page has something to do by itself.
fn due_in(app: &mut BrowserApp) -> Option<Duration> {
    let all = [app.next_frame_in(), app.next_script_timer_in()];
    all.into_iter().flatten().min()
}

/// How high the picture of a frame is at most, in pixels, unless more of it
/// can be seen.
const HIGHEST: u32 = 4096;

impl Guest {
    /// The part of the frame its picture has: enough for a little scrolling
    /// of the page around. False if nothing of the frame can be seen.
    fn fit(&mut self) -> bool {
        let s = self.spot;
        let (_, y, w, h) = s.seen;
        if w <= 0.0 || h <= 0.0 {
            return false;
        }
        let px = |v: f32| (v * s.scale).round().clamp(1.0, 16384.0) as u32;
        let (width, whole) = (px(s.width), px(s.height));
        let high = whole.min(HIGHEST.max(px(h) + 2));
        let (from, to) = ((y * s.scale) as u32, ((y + h) * s.scale) as u32);
        let has = |top: u32| from >= top && to <= top + high;
        let p = &self.canvas.pixmap;
        if (p.width(), p.height()) != (width, high) || self.canvas.scale != s.scale {
            self.canvas.resize(width, high, s.scale);
            self.last.clear();
        } else if has(self.top) {
            return true;
        }
        let top = from.saturating_sub((high - (to - from).min(high)) / 2);
        let top = top.min(whole - high);
        if top != self.top {
            self.top = top;
            self.last.clear();
        }
        true
    }
}

/// Parts of the rows of `now`, by their first row and how many they are.
fn cut(now: &[u8], strips: Vec<(u32, u32)>, row: usize) -> Vec<(u32, u32, Bytes)> {
    let part = |(y, n): (u32, u32)| {
        let from = y as usize * row;
        (y, n, Bytes(now[from..from + n as usize * row].to_vec()))
    };
    strips.into_iter().map(part).collect()
}

/// A number for a row of pixels. Rows that differ have different ones: by
/// chance they'd be the same once in many years of looking.
fn mark(row: &[u8]) -> u64 {
    const BY: u64 = 0x9e37_79b9_7f4a_7c15;
    let mix = |h: u64, v: u64| {
        let h = (h ^ v).wrapping_mul(BY);
        h ^ h >> 32
    };
    // Four at a time, side by side: the processor does them at once.
    let mut h = [row.len() as u64, 1, 2, 3];
    let (parts, rest) = row.as_chunks::<32>();
    for p in parts {
        for (h, v) in h.iter_mut().zip(p.as_chunks::<8>().0) {
            *h = mix(*h, u64::from_le_bytes(*v));
        }
    }
    let one = rest.iter().fold(0, |h, b| mix(h, u64::from(*b)));
    h.into_iter().fold(one, mix)
}

/// The rows of `now` that are not as they were when `last` was noted, which
/// is brought up to date.
fn changed_rows(now: &[u8], last: &mut Vec<u64>, row: usize) -> Vec<(u32, u32)> {
    let h = now.len() / row;
    if last.len() != h {
        last.clear();
    }
    let mut strips: Vec<(u32, u32)> = Vec::new();
    for (y, r) in now.chunks_exact(row).enumerate() {
        let new = mark(r);
        match last.get_mut(y) {
            Some(old) if *old == new => continue,
            Some(old) => *old = new,
            None => last.push(new),
        }
        match strips.last_mut() {
            Some(s) if s.0 + s.1 == y as u32 => s.1 += 1,
            _ => strips.push((y as u32, 1)),
        }
    }
    strips
}

struct Room {
    app: BrowserApp,
    /// Frames of pages in other rooms (3.8).
    guests: Vec<Guest>,
    fetcher: Fetcher,
    out: Out,
    tx: Sender<Event>,
    canvas: Canvas,
    size: (f32, f32, f32),
    /// The window's numbers of the tabs, by the app's.
    windows: HashMap<u64, u64>,
    shown: Option<u64>,
    /// Another tab of the window is in front of that one.
    hidden: bool,
    /// The tab whose parts were last sent for screen readers.
    access_tab: Option<u64>,
    /// Marks of the rows last sent.
    last: Vec<u64>,
    /// Memory that the window sees too, for pictures.
    lane: Option<Arc<Lane>>,
    sent: HashMap<u64, FromRoom>,
    live: Arc<Mutex<Vec<u64>>>,
    dirty: bool,
    drawn_at: Instant,
    /// A picture was just made. That puts frames in their places, and they
    /// may want their pages then: look for work once more before sleeping.
    again: bool,
    link: Arc<Link>,
}

impl Room {
    fn new(
        fetcher: Fetcher,
        site: &str,
        size: (f32, f32, f32),
        javascript: bool,
        out: Out,
        tx: Sender<Event>,
        link: Arc<Link>,
    ) -> Room {
        let mut app = BrowserApp::with_fetcher(fetcher.clone());
        app.enter_room(site);
        if !javascript {
            app.set_javascript(false);
        }
        app.set_clipboard(Box::new(SharedClipboard::new(Box::new(RoomClipboard(
            link.clone(),
        )))));
        app.enable_animations();
        app.keys_released = true;
        app.set_size(size.0, size.1);
        let canvas = Canvas::new(
            (size.0 * size.2).round().max(1.0) as u32,
            (size.1 * size.2).round().max(1.0) as u32,
            size.2,
        );
        {
            let tx = Mutex::new(tx.clone());
            crate::mail::set_far_wake(Box::new(move || {
                let tx = tx.lock().unwrap_or_else(|e| e.into_inner());
                let _ = tx.send(Event::Words);
            }));
        }
        {
            let tx = Mutex::new(tx.clone());
            app.mail().set_wake(Box::new(move || {
                let tx = tx.lock().unwrap_or_else(|e| e.into_inner());
                let _ = tx.send(Event::Mail);
            }));
        }
        Room {
            app,
            guests: Vec::new(),
            fetcher,
            out,
            tx,
            canvas,
            size,
            windows: HashMap::new(),
            shown: None,
            hidden: false,
            access_tab: None,
            last: Vec::new(),
            lane: None,
            sent: HashMap::new(),
            live: Default::default(),
            dirty: true,
            drawn_at: Instant::now(),
            again: false,
            link,
        }
    }

    fn run(&mut self, rx: Receiver<Event>) {
        loop {
            let wait = self.next_wake();
            // With nothing to do at a time, only an event wakes it.
            let first = match wait {
                Some(d) => rx.recv_timeout(d),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            let first = match first {
                Ok(e) => Some(e),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let mut events: Vec<Event> = first.into_iter().collect();
            while events.len() < 256 {
                match rx.try_recv() {
                    Ok(e) => events.push(e),
                    Err(_) => break,
                }
            }
            for e in events {
                match e {
                    Event::Gone | Event::Msg(ToRoom::Bye {}) => return,
                    e => {
                        let mut stop = false;
                        self.guarded("responding to the window", |r| stop = r.handle(e));
                        if stop {
                            return;
                        }
                    }
                }
            }
            // Timers, and what the pages hear of scrolling and the like. What
            // changes nothing that shows needs no new picture.
            let due = |app: &mut BrowserApp| due_in(app).is_some_and(|d| d < SOON);
            if self.dirty || due(&mut self.app) {
                self.dirty |= self.app.next_frame_in() == Some(Duration::ZERO);
                self.guarded("running the page's timers", |r| r.app.run_page_scripts());
                self.dirty |= self.app.take_news();
            }
            for i in 0..self.guests.len() {
                let g = &mut self.guests[i];
                if g.dirty || due(&mut g.app) {
                    let dirty = g.dirty || g.app.next_frame_in() == Some(Duration::ZERO);
                    self.for_guest(i, |app| app.run_page_scripts());
                    let g = &mut self.guests[i];
                    g.dirty = g.app.take_news() || dirty;
                }
            }
            self.guarded("finishing up", |r| r.after());
        }
    }

    /// Run `f`; a bug in the engine on the page shown replaces that page
    /// with CoGgg's crash page, as in the window.
    fn guarded(&mut self, stage: &str, f: impl FnOnce(&mut Room)) {
        let url = self.app.current_url();
        let r = coggg_browser::crash::guard(stage, url.as_ref(), || f(self));
        if let Err(c) = r {
            self.app.page_crashed(&c);
            self.dirty = true;
        }
    }

    /// The same for the page of a frame of another room.
    fn for_guest(&mut self, i: usize, f: impl FnOnce(&mut BrowserApp)) {
        let Some(g) = self.guests.get_mut(i) else {
            return;
        };
        g.dirty = true;
        let url = g.app.current_url();
        let r =
            coggg_browser::crash::guard(
                "running a page in a frame",
                url.as_ref(),
                || f(&mut g.app),
            );
        if let Err(c) = r {
            g.app.page_crashed(&c);
        }
    }

    fn guest(&self, id: u64) -> Option<usize> {
        self.guests.iter().position(|g| g.id == id)
    }

    /// Something came for the page that `is` says: one in a frame of another
    /// room, or else one of the tabs.
    fn deliver(&mut self, is: impl Fn(&BrowserApp) -> bool, f: impl FnOnce(&mut BrowserApp)) {
        match self.guests.iter().position(|g| is(&g.app)) {
            Some(i) => self.for_guest(i, f),
            None => {
                self.dirty = true;
                f(&mut self.app);
            }
        }
    }

    /// How long to wait for an event, if not for as long as it takes.
    fn next_wake(&mut self) -> Option<Duration> {
        if std::mem::take(&mut self.again) {
            return Some(Duration::ZERO);
        }
        let mut d = due_in(&mut self.app);
        for g in &mut self.guests {
            d = [d, due_in(&mut g.app)].into_iter().flatten().min();
        }
        if self.dirty || self.guests.iter().any(|g| g.dirty) {
            // Once the screen can show it, if no timer is due before.
            let d = d.map(|d| d.max(Duration::from_millis(1)));
            let picture = PICTURE_EVERY.saturating_sub(self.drawn_at.elapsed());
            return Some(d.map_or(picture, |d| d.min(picture)));
        }
        d.map(|d| d.max(Duration::from_millis(1)))
    }

    fn index_of(&self, window_tab: u64) -> Option<usize> {
        let id = self
            .windows
            .iter()
            .find(|(_, w)| **w == window_tab)
            .map(|(a, _)| *a)?;
        self.app.tab_index_of(id)
    }

    fn window_of(&self, app_tab: u64) -> Option<u64> {
        let guest = || self.guest(app_tab).map(|_| app_tab);
        self.windows.get(&app_tab).copied().or_else(guest)
    }

    /// Make the shown tab the active one again.
    fn show_again(&mut self) {
        if let Some(i) = self.shown.and_then(|t| self.index_of(t)) {
            self.app.select_tab(i);
        }
    }

    /// True when the room should end.
    fn handle(&mut self, e: Event) -> bool {
        match e {
            Event::Msg(m) => return self.message(m),
            Event::Loaded(n, page) => {
                crate::tidy::soon();
                self.deliver(|a| a.knows(n), |a| a.finish_load(n, *page));
            }
            Event::Early(n, page) => {
                self.deliver(|a| a.knows(n), |a| a.show_early(n, *page));
            }
            Event::Mail => {
                self.dirty = true;
                self.app.read_mail();
                for i in 0..self.guests.len() {
                    self.for_guest(i, |a| a.read_mail());
                }
            }
            Event::Image(n, url, status) => {
                crate::tidy::soon();
                self.deliver(|a| a.knows(n), |a| a.finish_image(n, &url, status));
            }
            Event::Font(job, font) => {
                let n = job.generation;
                self.deliver(|a| a.knows(n), |a| a.finish_font(&job, font));
            }
            Event::Script(job, text) => {
                crate::tidy::soon();
                let n = job.generation;
                self.deliver(|a| a.knows(n), |a| a.finish_script(&job, text));
            }
            Event::ScriptFetch(job, parts) => {
                let parts = std::mem::take(&mut *parts.lock().unwrap_or_else(|e| e.into_inner()));
                let parts = parts.into_iter().map(|p| p.take()).collect();
                let n = job.generation;
                self.deliver(|a| a.knows(n), |a| a.script_fetch_parts(&job, parts));
            }
            // They go out after each round.
            Event::Words => {}
            Event::Gone => return true,
        }
        false
    }

    /// The page of a frame in a page of another room.
    fn guest_page(
        &mut self,
        id: u64,
        wish: GuestWish,
        url: Url,
        replace: bool,
        post: Option<PostData>,
        initiator: Option<Asker>,
    ) {
        let spot = wish.size;
        let (i, new) = match self.guest(id) {
            Some(i) => {
                self.for_guest(i, |app| app.guest_again(wish));
                (i, false)
            }
            None => {
                let app = self.app.guest_app(id, wish);
                let tx = Mutex::new(self.tx.clone());
                app.mail().set_wake(Box::new(move || {
                    let tx = tx.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = tx.send(Event::Mail);
                }));
                self.guests.push(Guest {
                    id,
                    app,
                    spot,
                    canvas: Canvas::new(1, 1, spot.scale),
                    top: 0,
                    last: Vec::new(),
                    sent: None,
                    dirty: true,
                });
                (self.guests.len() - 1, true)
            }
        };
        self.guests[i].spot = spot;
        let req = match replace && !new {
            true => NavRequest::Replace(url),
            false => NavRequest::Go(url),
        };
        self.for_guest(i, |app| app.load_as(req, post, initiator));
    }

    fn message(&mut self, m: ToRoom) -> bool {
        if let Some(e) = whose_end(&m) {
            watch::has_turn(&e);
        }
        // What is only for a page in a frame leaves the tab as it is.
        self.dirty |= !matches!(
            m,
            ToRoom::Guest { .. }
                | ToRoom::GuestSpot { .. }
                | ToRoom::GuestInput { .. }
                | ToRoom::FrameNews { .. }
                | ToRoom::Go { .. }
                | ToRoom::Letter { .. }
                | ToRoom::Far { .. }
                | ToRoom::Word { .. }
                | ToRoom::PortWord { .. }
                | ToRoom::Extensions { .. }
                | ToRoom::Answer { .. }
                | ToRoom::Knock { .. }
                | ToRoom::Front { .. }
        );
        match m {
            ToRoom::Guest {
                tab,
                url,
                replace,
                post,
                initiator,
                around,
                may,
                bars,
                parent,
                top,
                name,
                session,
                size,
            } => {
                let wish = GuestWish {
                    around,
                    may,
                    bars,
                    parent,
                    top,
                    name,
                    session,
                    size,
                };
                let post = post.map(PostData::unwire);
                self.guest_page(tab, wish, url, replace, post, initiator);
            }
            ToRoom::GuestSpot { tab, size } => {
                if let Some(i) = self.guest(tab) {
                    self.guests[i].spot = size;
                    self.for_guest(i, |app| app.place_guest(size));
                }
            }
            ToRoom::GuestInput { tab, what } => {
                let m = from_bytes::<ToRoom>(&what.0);
                if let (Some(i), Ok(m)) = (self.guest(tab), m) {
                    self.for_guest(i, |app| app.guest_event(m));
                }
            }
            ToRoom::FrameNews { frame, what } => {
                self.deliver(|a| a.has_guest(frame), |a| a.frame_news(frame, what));
            }
            ToRoom::Go {
                window,
                url,
                replace,
                post,
                initiator,
            } => {
                self.deliver(
                    |a| a.has_window(window),
                    |a| a.go_as_told(window, url, replace, post, initiator),
                );
            }
            ToRoom::Hello { .. } | ToRoom::Answer { .. } => {}
            ToRoom::Knock { turn } => {
                self.out.send(&FromRoom::Here { turn });
            }
            // Heard on another thread: this one may have been busy.
            ToRoom::Front { .. } | ToRoom::Halt {} => {}
            ToRoom::Bye {} => return true,
            ToRoom::Load {
                tab,
                url,
                kind,
                post,
                initiator,
                opener,
            } => {
                if kind == load::HISTORY {
                    // A fresh start for the tab in this room: its history
                    // before this page is the window's.
                    if let Some(i) = self.index_of(tab) {
                        self.app.drop_tab(i);
                        self.windows.retain(|_, w| *w != tab);
                    }
                }
                match self.index_of(tab) {
                    Some(i) => self.app.select_tab(i),
                    None => {
                        self.app.fresh_tab();
                        self.app.set_tab_id(tab);
                        self.windows.insert(tab, tab);
                        if opener != 0 {
                            self.app.set_opener(opener);
                        }
                    }
                }
                let req = match kind {
                    load::REPLACE => NavRequest::Replace(url),
                    load::RELOAD => NavRequest::Reload,
                    _ => NavRequest::Go(url),
                };
                let post = post.map(PostData::unwire);
                self.app.load_as(req, post, initiator);
                if self.shown.is_none() {
                    self.shown = Some(tab);
                }
                self.show_again();
            }
            ToRoom::Adopt { tab, room_tab } => {
                self.windows.insert(room_tab, tab);
            }
            ToRoom::Word {
                tab,
                window,
                from,
                origin,
                meant,
                values,
            } => {
                let to = match window {
                    0 => {
                        let guest = self.guest(tab).map(|i| self.guests[i].app.window_number());
                        let own = || self.app.tab_window(self.index_of(tab)?);
                        match guest.or_else(own) {
                            Some(w) => w,
                            None => return false,
                        }
                    }
                    w => w,
                };
                let mut office = crate::mail::office();
                let stub = office.far_window(from, &origin);
                let mut values: Vec<_> = values.into_iter().map(|v| v.0).collect();
                office.take_ports(&mut values);
                office.say(to, &meant, stub, values);
            }
            ToRoom::PortWord { port, values } => {
                let values = values.into_iter().map(|v| v.0).collect();
                crate::mail::office().port_heard(port, values);
            }
            ToRoom::Extensions { list, menus } => {
                let link = self.link.clone();
                let read = Arc::new(move |id: &str, path: &str| {
                    let ask = Ask::ExtensionFile {
                        id: id.into(),
                        path: path.into(),
                    };
                    match link.ask(ask) {
                        Answer::File { bytes } => Some(bytes.0),
                        _ => None,
                    }
                });
                self.fetcher.extensions().set_far(&list, read);
                if let Some(m) = self.app.manager() {
                    use coggg_browser::extensions::Json;
                    let one = |(ext, id, says): (String, String, String)| {
                        Some(crate::extensions::MenuItem {
                            ext,
                            id: Json::parse(&id).ok()?,
                            says: Json::parse(&says).ok()?,
                        })
                    };
                    m.set_far_menus(menus.into_iter().filter_map(one).collect());
                }
            }
            ToRoom::Letter {
                page,
                id,
                kind,
                values,
            } => {
                if let Some(kind) = intern(&kind) {
                    let of = |g: &&Guest| g.app.has_scripts(page);
                    let app = self.guests.iter().find(of).map_or(&self.app, |g| &g.app);
                    app.mail().put(crate::mail::Letter {
                        page,
                        id,
                        what: crate::mail::What::News(
                            kind,
                            values.into_iter().map(|v| v.0).collect(),
                        ),
                    });
                }
            }
            ToRoom::Wish {
                id,
                tab,
                ext,
                what,
                args,
                granted,
            } => {
                let out = self.out.clone();
                let done = move |r: Result<coggg_browser::extensions::Json, String>| {
                    let (ok, value) = match r {
                        Ok(v) => (true, v.to_string()),
                        Err(e) => (false, e),
                    };
                    out.send(&FromRoom::WishDone { id, ok, value });
                };
                let e = self.fetcher.extensions().get(&ext);
                let (Some(e), Some(m)) = (e, self.app.manager()) else {
                    done(Err("The extension is gone.".into()));
                    return false;
                };
                if granted {
                    m.grant(&e, tab);
                }
                let side = Arc::new(crate::extensions::Side {
                    all: m,
                    url: e.base(),
                    ext: e,
                    kind: crate::extensions::Kind::Behind,
                    shown: "",
                    tab: None,
                    frame: 0,
                });
                let args = coggg_browser::extensions::Json::parse(&args).unwrap_or_default();
                let w = crate::extensions::Wish::far(side, what, args, Box::new(done));
                self.app.do_wish(w);
            }
            ToRoom::Far { window, far } => {
                if let Some(w) = crate::mail::office().window_mut(window) {
                    w.far = Some(far);
                }
            }
            ToRoom::Show { tab } => {
                if self.shown != Some(tab) {
                    self.shown = Some(tab);
                    self.last.clear();
                }
                self.show_again();
                self.hidden = false;
                self.app.come_to_front(false);
            }
            ToRoom::Hide { tab } => {
                if self.shown == Some(tab) {
                    self.hidden = true;
                    self.app.set_away(true);
                }
            }
            ToRoom::Close { tab } => {
                if let Some(i) = self.guest(tab) {
                    self.guests.remove(i);
                    return false;
                }
                if let Some(i) = self.index_of(tab) {
                    self.app.drop_tab(i);
                }
                self.windows.retain(|_, w| *w != tab);
                self.sent.remove(&tab);
                if self.shown == Some(tab) {
                    self.shown = None;
                }
                self.show_again();
            }
            ToRoom::Size {
                width,
                height,
                scale,
            } => {
                self.size = (width, height, scale);
                self.app.set_size(width, height);
                self.canvas.resize(
                    (width * scale).round().max(1.0) as u32,
                    (height * scale).round().max(1.0) as u32,
                    scale,
                );
                self.last.clear();
            }
            ToRoom::Mouse { what, x, y, mods } => {
                let mods: Mods = mods.into();
                self.app.set_modifiers(mods);
                match what {
                    mouse::MOVE => self.app.mouse_move(x, y),
                    mouse::DOWN => {
                        self.app.mouse_move(x, y);
                        self.app.mouse_down(x, y)
                    }
                    mouse::UP => self.app.mouse_up(),
                    mouse::MIDDLE => self.app.middle_click(x, y),
                    mouse::RIGHT => self.app.context_menu(x, y),
                    mouse::LEAVE => self.app.mouse_move(-1.0, -1.0),
                    _ => {}
                }
            }
            ToRoom::Wheel { dx, dy } => self.app.wheel_both(dx, dy),
            ToRoom::Key {
                key,
                mods,
                place,
                held,
                up,
            } => {
                let mods: Mods = mods.into();
                self.app.key_place = (place, held);
                self.app.set_modifiers(mods);
                if up {
                    self.app.key_up(key.0, mods);
                } else {
                    self.app.key(key.0, mods);
                }
            }
            ToRoom::Preedit { text } => self.app.set_preedit(text),
            ToRoom::Commit { text } => self.app.text_input(&text),
            ToRoom::Command { what, arg } => self.command(what, &arg),
            ToRoom::Picked { menu, item } => {
                self.app.room_picked(menu, item);
                for i in 0..self.guests.len() {
                    self.for_guest(i, |app| app.room_picked(menu, item));
                }
            }
            // Heard on another thread, where the film is.
            ToRoom::Film { .. }
            | ToRoom::Pictures { .. }
            | ToRoom::Call { .. }
            | ToRoom::Microphone { .. }
            | ToRoom::Seen { .. } => {}
            ToRoom::Focus { on } => self.app.window_focus(on),
            ToRoom::Redraw {} => self.last.clear(),
        }
        false
    }

    fn command(&mut self, what: u8, arg: &str) {
        let primary = |k: &str| {
            (
                Key::Char(k.into()),
                Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            )
        };
        match what {
            command::BACK => self.app.press(Button::Back),
            command::FORWARD => self.app.press(Button::Forward),
            command::RELOAD => self.app.press(Button::Reload),
            command::STOP => self.app.stop(),
            command::FIND => self.app.open_find(),
            command::FIND_NEXT => self.app.find_step(true),
            command::FIND_PREV => self.app.find_step(false),
            command::ZOOM => {
                if let Ok(p) = arg.parse::<u16>() {
                    self.app.set_zoom_percent(p);
                }
            }
            command::INSPECT => self.app.press(Button::Inspect),
            command::SELECT_ALL => {
                let (k, m) = primary("a");
                self.app.key(k, m);
            }
            command::COPY | command::CUT | command::PASTE => {
                let k = match what {
                    command::COPY => "c",
                    command::CUT => "x",
                    _ => "v",
                };
                let (k, m) = primary(k);
                self.app.key(k, m);
            }
            command::SCRIPTS => self.app.set_javascript(arg == "1"),
            command::EVAL => {
                let value = self.app.evaluate(arg);
                let tab = self.shown.unwrap_or(0);
                self.out.send(&FromRoom::Evaluated { tab, value });
            }
            command::CRASH => std::process::abort(),
            command::LEAVE_FULL => self.app.leave_page_full(),
            command::FILES => self.app.files_came(crate::app::uploads::unwire(arg)),
            command::PASSKEY => {
                let mut p = arg.splitn(3, '\t');
                let id = p.next().and_then(|i| i.parse().ok());
                if let (Some(id), Some(name), Some(text)) = (id, p.next(), p.next()) {
                    self.app.passkey_came(id, name, text);
                }
            }
            command::MICROPHONE => {
                let mut p = arg.splitn(3, '\t');
                let id = p.next().and_then(|i| i.parse().ok());
                if let (Some(id), Some(name), Some(text)) = (id, p.next(), p.next()) {
                    self.app.microphone_came(id, name, text);
                }
            }
            command::PRINT => self.app.print_page(false),
            command::ACCESS => {
                self.app.set_accessibility(arg == "1");
                self.dirty = true;
            }
            command::DROPPED => {
                if let Some((at, files)) = arg.split_once('\n') {
                    let mut xy = at.split(' ').filter_map(|v| v.parse::<f32>().ok());
                    if let (Some(x), Some(y)) = (xy.next(), xy.next()) {
                        self.app.mouse_move(x, y);
                        self.app.drop_files(crate::app::uploads::unwire(files));
                    }
                }
            }
            command::ACCESS_DO => {
                let mut parts = arg.splitn(3, ' ');
                let node = parts.next().and_then(|n| n.parse().ok());
                let what = parts.next().unwrap_or("");
                if let Some(node) = node {
                    self.app.access_do(node, what, parts.next().unwrap_or(""));
                }
            }
            _ => {}
        }
    }

    /// After a round of events: start what the pages asked for, tell the
    /// window what changed, and draw.
    fn after(&mut self) {
        self.app.sync_extensions();
        for i in 0..self.guests.len() {
            self.guests[i].app.sync_extensions();
        }
        self.pump();
        for o in self.app.take_room_out() {
            self.hand_over(o);
        }
        for g in &mut self.guests {
            for m in g.app.guest_wants(g.id) {
                self.out.send(&m);
            }
            let (window, what) = g.app.guest_is();
            if g.sent.as_ref() != Some(&what) {
                g.sent = Some(what.clone());
                let tab = g.id;
                self.out.send(&FromRoom::GuestIs { tab, window, what });
            }
        }
        self.send_words();
        self.show_pages();
    }

    /// What pages said to pages in other rooms, and at ports whose other
    /// ends are there.
    fn send_words(&mut self) {
        for w in crate::mail::take_far_words() {
            self.out.send(&FromRoom::Word {
                far: w.far,
                from: w.from,
                origin: w.origin,
                meant: w.meant,
                values: w.values.into_iter().map(crate::room::WireDatum).collect(),
            });
        }
        for (port, values) in crate::mail::take_port_words() {
            let values = values.into_iter().map(crate::room::WireDatum).collect();
            self.out.send(&FromRoom::PortWord { port, values });
        }
    }

    /// The pages' state and pictures.
    fn show_pages(&mut self) {
        self.report();
        self.dirty |= self.app.take_news();
        for g in &mut self.guests {
            g.dirty |= g.app.take_news();
        }
        if (self.dirty || self.guests.iter().any(|g| g.dirty))
            && self.drawn_at.elapsed() >= PICTURE_EVERY
        {
            self.drawn_at = Instant::now();
            self.draw();
            self.draw_guests();
            self.again = true;
        }
    }

    /// Draw the pages in frames of other rooms that can be seen.
    fn draw_guests(&mut self) {
        for i in 0..self.guests.len() {
            let g = &mut self.guests[i];
            if !std::mem::take(&mut g.dirty) || !g.fit() {
                continue;
            }
            let url = g.app.current_url();
            let from = g.top as f32 / g.spot.scale;
            let drawn = coggg_browser::crash::guard("drawing a frame", url.as_ref(), || {
                g.app.draw_as_guest(&mut g.canvas, from)
            });
            if let Err(c) = drawn {
                g.app.page_crashed(&c);
                g.dirty = true;
                continue;
            }
            let p = &g.canvas.pixmap;
            let (width, height) = (p.width(), p.height());
            let strips = changed_rows(p.data(), &mut g.last, width as usize * 4);
            let strips = cut(p.data(), strips, width as usize * 4);
            if !strips.is_empty() {
                self.out.send(&FromRoom::GuestIs {
                    tab: g.id,
                    window: g.app.window_number(),
                    what: FrameNews::Picture {
                        top: g.top,
                        width,
                        height,
                        strips,
                    },
                });
            }
        }
    }

    fn hand_over(&mut self, o: RoomOut) {
        let post = |p: Option<PostData>| p.map(PostData::wire);
        let m = match o {
            RoomOut::Navigate {
                tab,
                url,
                replace,
                post: p,
                initiator,
            } => {
                let Some(tab) = self.window_of(tab) else {
                    return;
                };
                FromRoom::Navigate {
                    tab,
                    url,
                    replace,
                    post: post(p),
                    initiator,
                }
            }
            RoomOut::HistoryStep { tab, step } => {
                let Some(tab) = self.window_of(tab) else {
                    return;
                };
                FromRoom::HistoryStep { tab, step }
            }
            RoomOut::OpenTab {
                tab,
                url,
                background,
                initiator,
                opened,
                opener,
            } => FromRoom::OpenTab {
                tab: self.window_of(tab).unwrap_or(0),
                url,
                background,
                initiator,
                opened,
                opener,
            },
            RoomOut::Menu {
                tab,
                menu,
                x,
                y,
                items,
                link,
                selection,
            } => FromRoom::Menu {
                tab: self.window_of(tab).unwrap_or(0),
                menu,
                x,
                y,
                items,
                link,
                selection,
            },
            RoomOut::Order { what, arg } => FromRoom::Order { what, arg },
            RoomOut::Printed { pdf } => FromRoom::Printed { pdf: Bytes(pdf) },
            RoomOut::Frame { tab, frame, act } => FromRoom::Frame {
                // Of a frame that goes with its tab, that is gone by now.
                tab: self.window_of(tab).unwrap_or(tab),
                frame,
                act,
            },
            RoomOut::Say(m) => m,
        };
        self.out.send(&m);
    }

    /// Tell the window about each tab whose state changed.
    fn report(&mut self) {
        let cursor = match self.app.cursor() {
            CursorKind::Default => 0,
            CursorKind::Pointer => 1,
            CursorKind::Text => 2,
        };
        let active = self.app.active_tab();
        let typing = self.app.text_area().or_else(|| {
            let typing = self.app.page_takes_text();
            typing.then(Default::default)
        });
        let typing = typing.map(|r| (r.x, r.y, r.width, r.height));
        for i in 0..self.app.tab_count() {
            let Some(TabSummary {
                id,
                url,
                title,
                loading,
                entries,
                index,
                error,
            }) = self.app.tab_summary(i)
            else {
                continue;
            };
            let Some(tab) = self.window_of(id) else {
                continue;
            };
            let m = FromRoom::State {
                tab,
                url,
                title,
                loading,
                entries,
                index: index as u32,
                cursor: if i == active { cursor } else { 0 },
                error,
                back: i == active && self.app.frame_goes(true),
                forward: i == active && self.app.frame_goes(false),
                typing: typing.filter(|_| i == active),
            };
            if self.sent.get(&tab) != Some(&m) {
                self.out.send(&m);
                self.sent.insert(tab, m);
            }
        }
    }

    /// Draw the shown tab and send the rows that changed.
    fn draw(&mut self) {
        let Some(tab) = self.shown.filter(|_| self.dirty && !self.hidden) else {
            self.dirty = false;
            return;
        };
        if self.index_of(tab) != Some(self.app.active_tab()) {
            self.show_again();
        }
        self.dirty = false;
        self.app.draw(&mut self.canvas);
        if self.access_tab != Some(tab) {
            // Another tab: all of its parts are news.
            self.access_tab = Some(tab);
            self.app.access.sent_page = None;
        }
        if let Some(news) = self.app.access_news() {
            self.out.send(&FromRoom::Access { tab, news });
        }
        let w = self.canvas.pixmap.width();
        let h = self.canvas.pixmap.height();
        let strips = changed_rows(self.canvas.pixmap.data(), &mut self.last, w as usize * 4);
        if strips.is_empty() {
            return;
        }
        let (now, row) = (self.canvas.pixmap.data(), w as usize * 4);
        let rows: usize = strips.iter().map(|s| s.1 as usize).sum();
        let place = self
            .lane
            .as_ref()
            .and_then(|l| Some((l, l.take(rows * row)?)));
        if let Some((lane, (turn, mut at))) = place {
            let mut shown = Vec::with_capacity(strips.len());
            for (y, n) in strips {
                let from = y as usize * row;
                let part = &now[from..from + n as usize * row];
                lane.memory.write(at, part);
                shown.push((y, n, at));
                at += part.len() as u64;
            }
            self.out.send(&FromRoom::Shown {
                tab,
                width: w,
                height: h,
                turn,
                strips: shown,
            });
            return;
        }
        let strips = cut(now, strips, row);
        self.out.send(&FromRoom::Strips {
            tab,
            width: w,
            height: h,
            strips,
        });
    }

    /// Start background work for what the pages asked to load, as the
    /// window does.
    fn pump(&mut self) {
        if let Ok(mut l) = self.live.lock() {
            *l = self.app.live_generations();
            for g in &self.guests {
                l.extend(g.app.live_generations());
            }
        }
        self.pump_for(None);
        for i in 0..self.guests.len() {
            self.pump_for(Some(i));
        }
    }

    fn pump_for(&mut self, guest: Option<usize>) {
        let app = match guest {
            Some(i) => &mut self.guests[i].app,
            None => &mut self.app,
        };
        while let Some(job) = app.take_fetch_job() {
            let fetcher = self.fetcher.clone();
            let tx = self.tx.clone();
            let _ = std::thread::Builder::new()
                .name("page".into())
                .stack_size(PAGE_STACK)
                .spawn(move || {
                    let (early, n) = (Mutex::new(tx.clone()), job.generation);
                    let opts = job.options_with(move |page| {
                        let early = early.lock().unwrap_or_else(|e| e.into_inner());
                        let _ = early.send(Event::Early(n, Box::new(page)));
                    });
                    let page = load_page_for(&fetcher, &job.url, &opts);
                    let _ = tx.send(Event::Loaded(job.generation, Box::new(page)));
                });
        }
        while let Some(job) = app.take_font_job() {
            let fetcher = self.fetcher.clone();
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let font = job.load(&fetcher);
                let _ = tx.send(Event::Font(Box::new(job), font));
            });
        }
        while let Some(job) = app.take_script_fetch() {
            let fetcher = self.fetcher.on_behalf(&job.behalf);
            let tx = self.tx.clone();
            let live = self.live.clone();
            std::thread::spawn(move || {
                let job = Arc::new(job);
                let parts: Arc<Mutex<Vec<_>>> = Arc::default();
                fetcher.script_stream(&job.page_url, &job.request, &mut |part| {
                    let (part, more) = Waiting::new(part);
                    let first = {
                        let mut parts = parts.lock().unwrap_or_else(|e| e.into_inner());
                        parts.push(part);
                        parts.len() == 1
                    };
                    let live = live.lock().unwrap_or_else(|e| e.into_inner());
                    let wanted =
                        live.contains(&job.generation) && !job.stop.load(Ordering::Relaxed);
                    wanted
                        && (!first
                            || tx
                                .send(Event::ScriptFetch(job.clone(), parts.clone()))
                                .is_ok())
                        && more
                });
            });
        }
        while let Some(job) = app.take_script_job() {
            let fetcher = self.fetcher.clone();
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let text = BrowserApp::fetch_script_job(&fetcher, &job);
                let _ = tx.send(Event::Script(Box::new(job), text));
            });
        }
        while let Some(batch) = app.take_image_batch() {
            let fetcher = self.fetcher.on_behalf(&batch.behalf);
            let tx = self.tx.clone();
            let live = self.live.clone();
            let generation = batch.generation;
            std::thread::spawn(move || {
                let mut loader = ImageLoader::new(fetcher, ImageLimits::default())
                    .for_page(&batch.page_url, batch.reload)
                    .with_policies(&batch.jobs);
                let urls: Vec<Url> = batch.jobs.into_iter().map(|j| j.url).collect();
                let wanted = || {
                    live.lock()
                        .map(|l| l.contains(&generation))
                        .unwrap_or(false)
                };
                loader.load_all(&urls, &wanted, &mut |url, status| {
                    let _ = tx.send(Event::Image(generation, url.clone(), status));
                });
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_that_changed_are_found() {
        let row = 4 * 11;
        let mut now = vec![7u8; row * 6];
        let mut last = Vec::new();
        assert_eq!(changed_rows(&now, &mut last, row), [(0, 6)]);
        assert_eq!(changed_rows(&now, &mut last, row), []);
        now[row + 3] += 1;
        now[2 * row + 43] += 1;
        now[5 * row] = 0;
        assert_eq!(changed_rows(&now, &mut last, row), [(1, 2), (5, 1)]);
        assert_eq!(changed_rows(&now, &mut last, row), []);
        // What changes places is something else.
        now.swap(0, 8);
        now[0] = 1;
        assert_eq!(changed_rows(&now, &mut last, row), [(0, 1)]);
        now.swap(0, 8);
        assert_eq!(changed_rows(&now, &mut last, row), [(0, 1)]);
        // Another size is another picture.
        now.truncate(row * 4);
        assert_eq!(changed_rows(&now, &mut last, row), [(0, 4)]);
        assert_eq!(changed_rows(&now, &mut last, row * 2), [(0, 2)]);
    }
}
