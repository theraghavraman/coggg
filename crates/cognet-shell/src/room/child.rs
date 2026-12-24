//! A room's process: `cognet --room` (3.4). It reads [`ToRoom`] messages on
//! its standard input and writes [`FromRoom`] messages on its standard
//! output, runs the pages of one site and draws them, and asks the window for
//! everything outside the process.

use super::{command, load, mouse, FromRoom, ToRoom};
use crate::app::room_mode::{RoomOut, TabSummary};
use crate::app::{
    BrowserApp, Button, CursorKind, FontJob, Key, Mods, ScriptFetchJob, ScriptFile, ScriptJob,
};
use crate::canvas::Canvas;
use crate::clipboard::{Clipboard, SharedClipboard};
use cognet_browser::broker::{Answer, Ask, Broker};
use cognet_browser::scriptnet::ScriptPart;
use cognet_browser::socket::SocketOrder;
use cognet_browser::wire::{from_bytes, read_frame, to_bytes, write_frame, Bytes};
use cognet_browser::{
    load_page_for, Fetcher, ImageLimits, ImageLoader, NavRequest, Page, PostData,
};
use cognet_engine::image::ImageStatus;
use cognet_engine::webfont::FontData;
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

/// What the room's loop hears.
enum Event {
    Msg(ToRoom),
    Loaded(u64, Box<Page>),
    Script(Box<ScriptJob>, ScriptFile),
    ScriptFetch(Arc<ScriptFetchJob>, Arc<Mutex<Vec<ScriptPart>>>),
    Image(u64, Url, ImageStatus),
    Mail,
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
        Answer::End {} | Answer::Refused { .. } | Answer::Failed { .. } | Answer::Text { .. }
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

impl cognet_engine::text::FontSource for Fonts {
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
    fn read(&self, path: &Path) -> Option<Vec<u8>> {
        match self.0.ask(Ask::FontFile {
            path: path.to_string_lossy().into_owned(),
        }) {
            Answer::File { bytes } => Some(bytes.0),
            _ => None,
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
            self.0.ask(Ask::SetClipboardText { text: text.into() }),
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
    cognet_engine::text::set_font_source(Box::new(Fonts(link.clone(), Mutex::new(None))));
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
        std::thread::Builder::new()
            .name("from the window".into())
            .spawn(move || {
                let mut input = std::io::stdin();
                while let Ok(Some(frame)) = read_frame(&mut input) {
                    match from_bytes::<ToRoom>(&frame) {
                        Ok(ToRoom::Answer { id, answer }) => link.deliver(id, answer),
                        Ok(m) => {
                            if tx.send(Event::Msg(m)).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            eprintln!(
                                "cognet room: a message from the window makes no sense ({e})"
                            );
                            break;
                        }
                    }
                }
                link.hang_up();
                let _ = tx.send(Event::Gone);
            })
            .expect("thread");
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
    let mut room = Room::new(
        fetcher,
        &site,
        size,
        javascript,
        out.clone(),
        tx,
        link.clone(),
    );
    out.send(&FromRoom::Ready {
        pid: std::process::id(),
        sandbox: walls,
    });
    room.run(rx);
    0
}

struct Room {
    app: BrowserApp,
    fetcher: Fetcher,
    out: Out,
    tx: Sender<Event>,
    canvas: Canvas,
    size: (f32, f32, f32),
    /// The window's numbers of the tabs, by the app's.
    windows: HashMap<u64, u64>,
    shown: Option<u64>,
    last: Vec<u8>,
    sent: HashMap<u64, FromRoom>,
    live: Arc<Mutex<Vec<u64>>>,
    dirty: bool,
    drawn_at: Instant,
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
            app.mail().set_wake(Box::new(move || {
                let tx = tx.lock().unwrap_or_else(|e| e.into_inner());
                let _ = tx.send(Event::Mail);
            }));
        }
        Room {
            app,
            fetcher,
            out,
            tx,
            canvas,
            size,
            windows: HashMap::new(),
            shown: None,
            last: Vec::new(),
            sent: HashMap::new(),
            live: Default::default(),
            dirty: true,
            drawn_at: Instant::now(),
            link,
        }
    }

    fn run(&mut self, rx: Receiver<Event>) {
        loop {
            let wait = self.next_wake();
            let first = match rx.recv_timeout(wait) {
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
            if events.is_empty() {
                // A timer or the next picture of an animation.
                self.guarded("running the page's timers", |r| r.app.run_page_scripts());
                self.dirty = true;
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
            self.guarded("finishing up", |r| r.after());
        }
    }

    /// Run `f`; a bug in the engine on the page shown replaces that page
    /// with Cognet's crash page, as in the window.
    fn guarded(&mut self, stage: &str, f: impl FnOnce(&mut Room)) {
        let url = self.app.current_url();
        let r = cognet_browser::crash::guard(stage, url.as_ref(), || f(self));
        if let Err(c) = r {
            self.app.page_crashed(&c);
            self.dirty = true;
        }
    }

    fn next_wake(&mut self) -> Duration {
        let a = self.app.next_frame_in();
        let b = self.app.next_script_timer_in();
        let d = match (a, b) {
            (Some(a), Some(b)) => a.min(b),
            (a, b) => a.or(b).unwrap_or(Duration::from_secs(1)),
        };
        if self.dirty {
            return Duration::ZERO;
        }
        d.max(Duration::from_millis(1))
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
        self.windows.get(&app_tab).copied()
    }

    /// Make the shown tab the active one again.
    fn show_again(&mut self) {
        if let Some(i) = self.shown.and_then(|t| self.index_of(t)) {
            self.app.select_tab(i);
        }
    }

    /// True when the room should end.
    fn handle(&mut self, e: Event) -> bool {
        self.dirty = true;
        match e {
            Event::Msg(m) => return self.message(m),
            Event::Loaded(generation, page) => self.app.finish_load(generation, *page),
            Event::Mail => self.app.read_mail(),
            Event::Image(generation, url, status) => {
                self.app.finish_image(generation, &url, status)
            }
            Event::Font(job, font) => self.app.finish_font(&job, font),
            Event::Script(job, text) => self.app.finish_script(&job, text),
            Event::ScriptFetch(job, parts) => {
                let parts = std::mem::take(&mut *parts.lock().unwrap_or_else(|e| e.into_inner()));
                self.app.script_fetch_parts(&job, parts);
            }
            Event::Gone => return true,
        }
        false
    }

    fn message(&mut self, m: ToRoom) -> bool {
        match m {
            ToRoom::Hello { .. } | ToRoom::Answer { .. } => {}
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
                let post = post.map(|(t, b)| PostData {
                    content_type: t,
                    body: b.0,
                });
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
                    0 => match self.index_of(tab).and_then(|i| self.app.tab_window(i)) {
                        Some(w) => w,
                        None => return false,
                    },
                    w => w,
                };
                let mut office = crate::mail::office();
                let stub = office.far_window(from, &origin);
                office.say(to, &meant, stub, values.into_iter().map(|v| v.0).collect());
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
                    use cognet_browser::extensions::Json;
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
                    self.app.mail().put(crate::mail::Letter {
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
                let done = move |r: Result<cognet_browser::extensions::Json, String>| {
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
                let args = cognet_browser::extensions::Json::parse(&args).unwrap_or_default();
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
            }
            ToRoom::Close { tab } => {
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
            ToRoom::Wheel { dy } => self.app.wheel(dy),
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
            ToRoom::Picked { menu, item } => self.app.room_picked(menu, item),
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
            _ => {}
        }
    }

    /// After a round of events: start what the pages asked for, tell the
    /// window what changed, and draw.
    fn after(&mut self) {
        self.app.sync_extensions();
        self.pump();
        for o in self.app.take_room_out() {
            self.hand_over(o);
        }
        for w in crate::mail::take_far_words() {
            self.out.send(&FromRoom::Word {
                far: w.far,
                from: w.from,
                origin: w.origin,
                meant: w.meant,
                values: w.values.into_iter().map(crate::room::WireDatum).collect(),
            });
        }
        self.report();
        if self.dirty {
            self.draw();
        }
    }

    fn hand_over(&mut self, o: RoomOut) {
        let post = |p: Option<PostData>| p.map(|p| (p.content_type, Bytes(p.body)));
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
                menu,
                x,
                y,
                items,
                link,
                selection,
            } => FromRoom::Menu {
                menu,
                x,
                y,
                items,
                link,
                selection,
            },
            RoomOut::Order { what, arg } => FromRoom::Order { what, arg },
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
            };
            if self.sent.get(&tab) != Some(&m) {
                self.out.send(&m);
                self.sent.insert(tab, m);
            }
        }
    }

    /// Draw the shown tab and send the rows that changed.
    fn draw(&mut self) {
        let Some(tab) = self.shown else {
            self.dirty = false;
            return;
        };
        if self.index_of(tab) != Some(self.app.active_tab()) {
            self.show_again();
        }
        // Not more often than the screen can show.
        if self.drawn_at.elapsed() < Duration::from_millis(8) {
            return;
        }
        self.dirty = false;
        self.drawn_at = Instant::now();
        self.app.draw(&mut self.canvas);
        let w = self.canvas.pixmap.width();
        let h = self.canvas.pixmap.height();
        let row = w as usize * 4;
        let now = self.canvas.pixmap.data();
        let same_size = self.last.len() == now.len();
        let mut strips = Vec::new();
        let mut y = 0usize;
        while y < h as usize {
            let changed = |y: usize| {
                !same_size || now[y * row..(y + 1) * row] != self.last[y * row..(y + 1) * row]
            };
            if !changed(y) {
                y += 1;
                continue;
            }
            let start = y;
            while y < h as usize && changed(y) {
                y += 1;
            }
            strips.push((
                start as u32,
                (y - start) as u32,
                Bytes(now[start * row..y * row].to_vec()),
            ));
        }
        if strips.is_empty() {
            return;
        }
        self.last = now.to_vec();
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
        }
        while let Some(job) = self.app.take_fetch_job() {
            let fetcher = self.fetcher.clone();
            let tx = self.tx.clone();
            let _ = std::thread::Builder::new()
                .name("page".into())
                .stack_size(PAGE_STACK)
                .spawn(move || {
                    let page = load_page_for(&fetcher, &job.url, &job.options());
                    let _ = tx.send(Event::Loaded(job.generation, Box::new(page)));
                });
        }
        while let Some(job) = self.app.take_font_job() {
            let fetcher = self.fetcher.clone();
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let font = job.load(&fetcher);
                let _ = tx.send(Event::Font(Box::new(job), font));
            });
        }
        while let Some(job) = self.app.take_script_fetch() {
            let fetcher = self.fetcher.on_behalf(&job.behalf);
            let tx = self.tx.clone();
            let live = self.live.clone();
            std::thread::spawn(move || {
                let job = Arc::new(job);
                let parts: Arc<Mutex<Vec<_>>> = Arc::default();
                fetcher.script_stream(&job.page_url, &job.request, &mut |part| {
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
                });
            });
        }
        while let Some(job) = self.app.take_script_job() {
            let fetcher = self.fetcher.clone();
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let text = BrowserApp::fetch_script_job(&fetcher, &job);
                let _ = tx.send(Event::Script(Box::new(job), text));
            });
        }
        while let Some(batch) = self.app.take_image_batch() {
            let fetcher = self.fetcher.on_behalf(&batch.behalf);
            let tx = self.tx.clone();
            let live = self.live.clone();
            let generation = batch.generation;
            std::thread::spawn(move || {
                let mut loader = ImageLoader::new(fetcher, ImageLimits::default())
                    .for_page(&batch.page_url, batch.reload);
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
