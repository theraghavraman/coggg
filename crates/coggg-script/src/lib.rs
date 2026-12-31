//! # CoGgg scripts (2.0)
//!
//! Page JavaScript runs in CoGgg's own engine, `coggg-js`, one per tab. The
//! DOM, events, timers, `location`, storage and the rest of the web API
//! surface are CoGgg's own: a JavaScript prelude ([`PRELUDE`]) builds them
//! on a small set of native functions (`__c_*`) that read and change the
//! engine's [`Document`] directly. Nothing here can touch files, the
//! network or other tabs: a script can only change its own page, ask for a
//! navigation, and ask for more scripts to be loaded, which the shell
//! decides about.
//!
//! The document is lent to the context for the length of each entry point
//! ([`PageScript::run`], [`PageScript::dispatch`], [`PageScript::run_timers`])
//! and handed back with an [`Outcome`] saying what happened (whether the tree
//! changed, a navigation, alerts, console output, errors).

macro_rules! native {
    ($ctx:expr, $name:literal, $len:expr, $f:expr) => {
        let g = $ctx.global;
        $ctx.add_fn(g, $name, $len, $f);
    };
}

mod agent;
mod bytes;
mod canvas;
mod carets;
mod film;
mod geometry;
mod keys;
mod modules;
mod motion;
mod rendered;
mod shadows;
mod webgl;
mod worlds;

use coggg_engine::css::selector::{parse_selector_list, Selector};
use coggg_engine::css::supports_condition;
use coggg_engine::dom::{Document, ElementData, Inline, NodeData, NodeId, Ns, FRAGMENT_TAG};
use coggg_engine::html::Context;
use coggg_engine::style::{accepts, computed_by_name, format_px, knows_property, Probe, Styles};
use coggg_engine::top::Change;
use coggg_js::heap::{Args, State, P};
use coggg_js::stack;
use coggg_js::value::Value;
use coggg_js::vm::{Halt, ReadScript, Res};
use modules::{Modules, PageHost, Progress};
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use agent::{Agent, Lent, Near, NearBy};
pub use canvas::Looks;
pub use carets::{Letters, Marked};
pub use coggg_canvas::png;
pub use coggg_js::vm::Vm;
pub use geometry::{Geometry, Measure};
pub use worlds::is_world;

/// The JavaScript side of the web API.
pub const PRELUDE: &str = include_str!("prelude.js");
/// Streams, what talks to servers, XPath, observers and the like: each makes
/// a function that the prelude calls and takes away.
const PARTS: [&str; 24] = [
    include_str!("streams.js"),
    include_str!("net.js"),
    include_str!("xpath.js"),
    include_str!("more.js"),
    include_str!("dom.js"),
    include_str!("standards.js"),
    include_str!("shadow.js"),
    include_str!("motion.js"),
    include_str!("canvas.js"),
    include_str!("media.js"),
    include_str!("captions.js"),
    include_str!("pieces.js"),
    include_str!("edit.js"),
    include_str!("workers.js"),
    include_str!("idb.js"),
    include_str!("credentials.js"),
    include_str!("webaudio.js"),
    include_str!("webrtc.js"),
    include_str!("windows.js"),
    include_str!("service.js"),
    include_str!("webgl.js"),
    include_str!("extension.js"),
    include_str!("measure.js"),
    include_str!("svg.js"),
];
const PRELUDE_NAME: &str = "internal:prelude";

const REFUSED: &str =
    "warning: a script was not run: the site's security policy (CSP) doesn't allow it";

const STOPPED: &str = "The page's scripts took too long or too much memory and were stopped";

/// Longest a page's scripts may work while the page loads, all together,
/// before they are stopped (2.2).
pub const LOAD_TIME_LIMIT: Duration = Duration::from_secs(10);
/// Longest one event, timer or network reply may work (2.2).
pub const EVENT_TIME_LIMIT: Duration = Duration::from_secs(4);

/// Asked when a page's scripts have had their time, with the moment it was up:
/// until when they may go on, if they may.
pub type More = fn(Instant) -> Option<Instant>;

static MORE: std::sync::OnceLock<More> = std::sync::OnceLock::new();

/// Let `more` decide what becomes of scripts that have had their time. If
/// nobody does, they are stopped.
pub fn set_more(more: More) {
    let _ = MORE.set(more);
}

/// How much longer a page's WebAssembly may go on: a program in another
/// language, such as a whole Python, can need a while to begin.
const WASM_TIME: Duration = Duration::from_secs(20);

/// Most memory one run of a page's scripts may add, when the program uses
/// [`CountingAllocator`], unless [`set_memory`] said something else.
pub const SCRIPT_MEMORY: usize = 1536 * 1024 * 1024;

static MEMORY: AtomicUsize = AtomicUsize::new(SCRIPT_MEMORY);

/// Let one run of a page's scripts add so many bytes at most.
pub fn set_memory(most: usize) {
    MEMORY.store(most, Ordering::Relaxed);
}

static ALLOCATED: AtomicUsize = AtomicUsize::new(0);

/// How much memory the program uses, if it counts that.
pub fn allocated() -> usize {
    (ALLOCATED.load(Ordering::Relaxed) as isize).max(0) as usize
}

/// The engine's allocator, counting what is in use so that a page script
/// can be stopped before it uses up the computer's memory.
pub struct CountingAllocator;

/// Each thread counts for itself and adds that up now and then: this is asked
/// for memory all the time.
const COUNT_TOGETHER: isize = 1 << 16;

fn count(bytes: isize) {
    thread_local! {
        static MINE: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    }
    let add = |n: isize| {
        // Taking away is adding the other way round.
        ALLOCATED.fetch_add(n as usize, Ordering::Relaxed);
    };
    let done = MINE.try_with(|mine| {
        let n = mine.get() + bytes;
        if n.abs() < COUNT_TOGETHER {
            mine.set(n);
        } else {
            mine.set(0);
            add(n);
        }
    });
    if done.is_err() {
        add(bytes);
    }
}

use coggg_js::alloc::Quick;

// SAFETY: every call goes to another allocator unchanged; only a counter is
// kept beside it.
unsafe impl std::alloc::GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 {
        count(l.size() as isize);
        Quick.alloc(l)
    }
    unsafe fn alloc_zeroed(&self, l: std::alloc::Layout) -> *mut u8 {
        count(l.size() as isize);
        Quick.alloc_zeroed(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: std::alloc::Layout) {
        count(-(l.size() as isize));
        Quick.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: std::alloc::Layout, new: usize) -> *mut u8 {
        count(new as isize - l.size() as isize);
        Quick.realloc(p, l, new)
    }
}

/// Stack page scripts run on (memory is only used as it is needed).
const SCRIPT_STACK: usize = 64 * 1024 * 1024;
/// The part of it kept for work that can't check how much is left.
const STACK_RESERVE: usize = 24 * 1024 * 1024;

/// Deepest element nesting a script may leave behind (the HTML parser's own
/// limit is a little lower).
pub const MAX_SCRIPT_TREE_DEPTH: usize = coggg_engine::html::MAX_DEPTH + 40;

/// A script to run: inline text, or text fetched from `url`.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptSource {
    /// Its element, `document.currentScript` while it runs.
    pub node: Option<NodeId>,
    pub url: Option<String>,
    pub text: String,
}

/// A `<script type="module">`.
#[derive(Clone, Debug, PartialEq)]
pub struct ModuleSource {
    pub node: NodeId,
    /// `src`, for the host to fetch; without one, `text` is the module.
    pub src: Option<String>,
    pub text: String,
}

/// The modules in a page, and what their names mean.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageModules {
    /// The address that others in the page count from.
    pub base: String,
    /// The text of `<script type="importmap">`.
    pub import_map: Option<String>,
    pub list: Vec<ModuleSource>,
}

/// What the page sees of the world while a script runs.
#[derive(Clone, Debug, Default)]
pub struct Env {
    /// The origin the page counts as; its address may be another's
    /// (`about:srcdoc`).
    pub origin: String,
    /// The user has just done something here, so the page may open a tab.
    pub by_hand: bool,
    /// The page's own scripts don't run: only the browser's do.
    pub mute: bool,
    /// They have done something in a page of its site before, so it may make
    /// a sound.
    pub touched: bool,
    /// It is in a frame that may not fill the screen (no `allowfullscreen`).
    pub no_full: bool,
    /// The page isn't shown: its tab is behind another one.
    pub away: bool,
    pub url: String,
    /// What addresses are counted from, if not `url`.
    pub base: Option<String>,
    /// Window size in CSS px.
    pub viewport: (f32, f32),
    /// Pixels of the screen to one of the page; 0 for not known.
    pub ratio: f64,
    pub scroll_y: f32,
    pub scroll_x: f32,
    /// Where everything was in the last layout.
    pub geometry: Option<Rc<Geometry>>,
    /// Whether the page is still as it was then.
    pub laid_out: bool,
    /// The page changed since `styles`, and maybe its style sheets.
    pub restyle_due: bool,
    pub new_rules: bool,
    /// Lays the page out as it is now, for scripts that ask how large
    /// something is after changing it.
    pub measure: Option<Measure>,
    /// The page's pictures and fonts, for its canvases.
    pub looks: Option<LooksOf>,
    /// How wide its letters are.
    pub letters: Option<Letters>,
    /// The pages around, which its scripts may want to use.
    pub near: Option<NearBy>,
    /// Reads a script at once, for `importScripts`.
    pub load: Option<Load>,
    /// Does what scripts want done in the background.
    pub ask: Option<Now>,
    /// The site's databases.
    pub db: Option<Db>,
    /// `document.cookie` as the page may read it.
    pub cookie: String,
    /// `document.referrer`
    pub referrer: String,
    /// Milliseconds since the page's scripts started.
    pub now_ms: f64,
    /// The element with focus, if any.
    pub focus: Option<NodeId>,
    /// What is selected in the field with the focus, in UTF-16 units; twice
    /// the caret's place if nothing is.
    pub caret: (usize, usize),
    /// Every element's style, from the last layout or, before the first one,
    /// the cascade.
    pub styles: Option<Arc<Styles>>,
    /// `history.state` of the entry shown, as JSON, and `history.length`.
    pub history_state: Option<String>,
    pub history_length: usize,
}

/// [`Looks`] of the page the scripts run for.
#[derive(Clone)]
pub struct LooksOf(pub Rc<dyn Looks>);

impl std::fmt::Debug for LooksOf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LooksOf")
    }
}

type Loads = dyn Fn(&str) -> Result<String, String>;

/// Reads the script at an address, or says why not.
#[derive(Clone)]
pub struct Load(pub Rc<Loads>);

impl std::fmt::Debug for Load {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Load")
    }
}

type Asks = dyn Fn(Ask) -> Option<Ask>;

/// Does an [`Ask`] at once, or gives it back: then it is in [`Outcome::asks`].
#[derive(Clone)]
pub struct Now(pub Rc<Asks>);

impl std::fmt::Debug for Now {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Now")
    }
}

/// An answer, or an error's name and words.
pub type Answer = Result<Vec<Datum>, (String, String)>;
type Dbs = dyn Fn(&str, Vec<Datum>) -> Answer;

/// Does what `idb.js` asks of the site's databases.
#[derive(Clone)]
pub struct Db(pub Rc<Dbs>);

impl std::fmt::Debug for Db {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Db")
    }
}

/// A number nobody else in the program has.
pub fn unique() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(1 << 40);
    LAST.fetch_add(1, Ordering::Relaxed)
}

/// Where the pictures of a film go that a page opened by this number.
pub fn screen_of(film: u64) -> Option<coggg_engine::image::Live> {
    canvas::borrow(film)
}

/// Names and values a site keeps, as `localStorage` has them.
pub type StorageArea = Arc<Mutex<BTreeMap<String, String>>>;

/// Most characters (UTF-8 bytes) one storage area holds.
const MAX_STORAGE: usize = 5_000_000;

/// Most requests a page can make in one go.
const MAX_FETCHES: usize = 1000;

/// Most things for the background in one go.
const MAX_ASKS: usize = 100_000;

/// A network request a page script made (`fetch`, `XMLHttpRequest`).
#[derive(Clone, Debug, PartialEq)]
pub struct FetchCall {
    pub id: u64,
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    /// `credentials: "include"` or `withCredentials`.
    pub include_credentials: bool,
    /// Its `mode`, `redirect`, `credentials` and `cache`.
    pub how: [String; 6],
}

/// The answer to a [`FetchCall`], but for its body.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FetchReply {
    pub status: u16,
    pub status_text: String,
    pub url: String,
    pub content_type: String,
    pub headers: Vec<(String, String)>,
    /// The reply's `type`.
    pub kind: String,
    pub redirected: bool,
}

/// What comes back for a [`FetchCall`]: the head, any number of pieces of
/// the body, and the end. `Failed` is a network error, which the page sees
/// as a rejected promise.
#[derive(Clone, Debug, PartialEq)]
pub enum FetchPart {
    Head(FetchReply),
    Body(Vec<u8>),
    End,
    Failed(String),
}

/// Something handed to or taken from a script.
#[derive(Clone, Debug, PartialEq)]
pub enum Datum {
    None,
    Flag(bool),
    Number(f64),
    Text(String),
    Bytes(Vec<u8>),
}

impl From<&str> for Datum {
    fn from(t: &str) -> Datum {
        Datum::Text(t.into())
    }
}

impl From<String> for Datum {
    fn from(t: String) -> Datum {
        Datum::Text(t)
    }
}

impl From<f64> for Datum {
    fn from(v: f64) -> Datum {
        Datum::Number(v)
    }
}

impl From<Vec<u8>> for Datum {
    fn from(v: Vec<u8>) -> Datum {
        Datum::Bytes(v)
    }
}

impl Datum {
    pub fn text(&self) -> &str {
        match self {
            Datum::Text(t) => t,
            _ => "",
        }
    }

    pub fn number(&self) -> f64 {
        match self {
            Datum::Number(n) => *n,
            _ => 0.0,
        }
    }
}

/// Something a script wants done in the background: a WebSocket, a worker.
/// What comes of it goes to [`PageScript::news`] with the same number.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub id: u64,
    pub kind: String,
    pub values: Vec<Datum>,
}

/// `history.pushState`, `replaceState` or a new `#…`.
#[derive(Clone, Debug, PartialEq)]
pub struct PageMove {
    pub url: String,
    /// A new entry in the history, not a change of the one shown.
    pub push: bool,
    /// Go to the part of the page the address names.
    pub jump: bool,
    /// `history.state` for the entry, as JSON.
    pub state: Option<String>,
}

/// What an entry point did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// Network requests the page made, to run and answer with
    /// [`PageScript::fetch_parts`].
    pub fetches: Vec<FetchCall>,
    /// Those whose answers it no longer wants.
    pub aborted: Vec<u64>,
    /// Things to do in the background, in order.
    pub asks: Vec<Ask>,
    /// The document tree or attributes changed: restyle and lay out again.
    pub mutated: bool,
    /// Its style sheets changed too.
    pub new_rules: bool,
    /// It is as it was when [`Env::measure`] was last used.
    pub laid_out: bool,
    /// `localStorage` has changed.
    pub stored: bool,
    /// Something was drawn on a canvas: show the page again.
    pub painted: bool,
    /// Animations have changed.
    pub moved: bool,
    /// `<img>` elements whose `src` was set: load them, and tell them when
    /// they are here, even if the picture already was.
    pub images: Vec<NodeId>,
    /// `location` was set: (address as written, replace).
    pub navigate: Option<(String, bool)>,
    pub reload: bool,
    /// `history.back()` (-1) / `forward()` (+1).
    pub history: Option<i32>,
    /// The page changed its address without being left, in order.
    pub moves: Vec<PageMove>,
    pub alerts: Vec<String>,
    pub console: Vec<String>,
    pub errors: Vec<String>,
    /// For [`PageScript::dispatch`]: the page called `preventDefault()`.
    pub default_prevented: bool,
    /// Cookies the page set through `document.cookie`.
    pub set_cookies: Vec<String>,
    /// External scripts the page added (`<script src>` inserted by script):
    /// the element and its `src`.
    pub load_scripts: Vec<(NodeId, String)>,
    /// Module files to fetch; hand them to [`PageScript::module_arrived`].
    pub load_modules: Vec<String>,
    /// `<script type="module">` elements that ran, or failed.
    pub modules_done: Vec<(NodeId, bool)>,
    /// `window.scrollTo` / `scrollIntoView`: document y to scroll to.
    pub scroll_to: Option<f32>,
    /// And the document x.
    pub scroll_to_x: Option<f32>,
    /// `element.focus()`; `Some(None)` for `blur()`.
    pub focus: Option<Option<NodeId>>,
    /// `element.click()` on a link or submit button: run its default action.
    pub activate: Vec<NodeId>,
    /// Submit buttons whose form the script has already sent a `submit`
    /// event to, and that nobody cancelled: send the form, with the button.
    pub sent_by: Vec<NodeId>,
    /// Where a script put the caret of a field, or what it selected there,
    /// in UTF-16 units.
    pub caret: Option<(NodeId, usize, usize)>,
    /// What is marked in the page now, if that is something else (4.1).
    pub marked: Option<Marked>,
    /// HTML that goes to the clipboard along with `copy`.
    pub copy_html: Option<String>,
    /// The text that is marked, asked for by a copy (4.1).
    pub copy_text: Option<String>,
    /// The text of an input method that isn't finished: from where to where.
    pub composing: Option<Marked>,
    /// An element began to fill the screen (`true`), or none does any more.
    pub fullscreen: Option<bool>,
    /// `window.print()` was called while somebody clicked or pressed a key.
    pub print: bool,
    /// Text the page put on the clipboard while somebody clicked or pressed
    /// a key.
    pub copy: Option<String>,
    /// A file input wants the dialog for choosing files (`showPicker`).
    pub pick_files: Option<NodeId>,
}

/// Why a page's scripts want to know when it is drawn (see
/// [`PageScript::frame_wish`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameWish {
    /// They wait for the next frame.
    pub next: bool,
    /// They hold animations that go on by themselves.
    pub motion: bool,
    /// They listen for each new round of an animation.
    pub rounds: bool,
}

impl Outcome {
    /// Whether the page looks as it did before: what else there is leaves no
    /// mark on it.
    pub fn looks_the_same(&self) -> bool {
        let Outcome {
            fetches: _,
            aborted: _,
            asks,
            mutated,
            new_rules,
            laid_out: _,
            stored: _,
            painted,
            moved,
            images,
            navigate,
            reload,
            history,
            moves,
            alerts,
            console: _,
            errors: _,
            default_prevented: _,
            set_cookies: _,
            load_scripts,
            load_modules: _,
            modules_done,
            scroll_to,
            scroll_to_x,
            focus,
            activate,
            sent_by,
            caret,
            marked,
            copy_html: _,
            copy_text: _,
            composing,
            fullscreen,
            print,
            copy: _,
            pick_files,
        } = self;
        let flags = [mutated, new_rules, painted, moved, reload, print];
        !flags.into_iter().any(|f| *f)
            && asks.is_empty()
            && images.is_empty()
            && moves.is_empty()
            && alerts.is_empty()
            && load_scripts.is_empty()
            && modules_done.is_empty()
            && activate.is_empty()
            && sent_by.is_empty()
            && (navigate, history, focus, caret) == (&None, &None, &None, &None)
            && (marked, composing, fullscreen) == (&None, &None, &None)
            && (scroll_to, scroll_to_x, pick_files) == (&None, &None, &None)
    }

    fn merge(&mut self, o: Outcome) {
        // The last to change the page says whether it is laid out.
        if o.mutated {
            self.laid_out = o.laid_out;
        }
        self.mutated |= o.mutated;
        self.new_rules |= o.new_rules;
        self.painted |= o.painted;
        self.moved |= o.moved;
        self.stored |= o.stored;
        self.images.extend(o.images);
        self.fetches.extend(o.fetches);
        self.aborted.extend(o.aborted);
        self.asks.extend(o.asks);
        if o.navigate.is_some() {
            self.navigate = o.navigate;
        }
        self.reload |= o.reload;
        if o.history.is_some() {
            self.history = o.history;
        }
        self.moves.extend(o.moves);
        self.alerts.extend(o.alerts);
        self.console.extend(o.console);
        self.errors.extend(o.errors);
        self.default_prevented |= o.default_prevented;
        self.set_cookies.extend(o.set_cookies);
        self.load_scripts.extend(o.load_scripts);
        self.load_modules.extend(o.load_modules);
        self.modules_done.extend(o.modules_done);
        if o.scroll_to.is_some() {
            self.scroll_to = o.scroll_to;
        }
        if o.scroll_to_x.is_some() {
            self.scroll_to_x = o.scroll_to_x;
        }
        if o.focus.is_some() {
            self.focus = o.focus;
        }
        self.activate.extend(o.activate);
        self.sent_by.extend(o.sent_by);
        if o.caret.is_some() {
            self.caret = o.caret;
        }
        if o.pick_files.is_some() {
            self.pick_files = o.pick_files;
        }
        if o.fullscreen.is_some() {
            self.fullscreen = o.fullscreen;
        }
        self.print |= o.print;
        if o.copy.is_some() {
            self.copy = o.copy;
            self.copy_html = o.copy_html;
        }
        if o.composing.is_some() {
            self.composing = o.composing;
        }
        if o.marked.is_some() {
            self.marked = o.marked;
        }
    }
}

/// Keyboard and pointer details of an event the shell dispatches.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EventInit {
    pub key: String,
    /// Where the key is on the keyboard, as `code` names it, if known; and
    /// whether it is being held.
    pub code: String,
    pub repeat: bool,
    /// The mouse button it is about, and all that are down (1 left, 2 right,
    /// 4 middle).
    pub button: u8,
    pub buttons: u8,
    /// How far the wheel turned, or the mouse moved.
    pub delta: (f32, f32),
    /// How many clicks in a row.
    pub detail: u8,
    pub client_x: f32,
    pub client_y: f32,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
}

impl EventInit {
    fn mods(&self) -> f64 {
        let bit = |on: bool, n: u32| (on as u32) << n;
        (bit(self.shift, 0) | bit(self.ctrl, 1) | bit(self.alt, 2) | bit(self.meta, 3)) as f64
    }
}

struct Host {
    /// Whose page this is, when it is borrowed: see [`agent`].
    owner: Option<Box<PageScript>>,
    /// The window the page is in; whether the page is here now, not with
    /// another of its worlds, and whether it was lent here.
    page: u64,
    here: bool,
    owns: bool,
    doc: Document,
    env: Env,
    /// When this turn of the page's scripts began, at `env.now_ms`.
    begun: Instant,
    out: Outcome,
    /// Inline `<script>` elements inserted by script, to run next.
    pending_inline: VecDeque<(NodeId, String)>,
    /// The script running, for `document.currentScript`.
    current: Option<NodeId>,
    /// Modules inserted by script.
    pending_modules: Vec<ModuleSource>,
    /// A style sheet came or changed, so `env.styles` lacks its rules.
    new_rules: bool,
    /// `env.styles` are of before the page changed.
    stale: bool,
    /// Another number after every change.
    version: u64,
    /// Works out styles once the page has changed.
    probe: Option<Probe>,
    storage: [StorageArea; 2],
    /// Canvases and pictures.
    store: canvas::Store,
    /// Whose the `blob:` addresses are that it makes.
    objects: u64,
    /// How long scripts have waited for layouts, and may.
    measuring: (Duration, Duration),
    /// The lines of text looked at last.
    lines: carets::Kept,
}

impl Host {
    /// The document changed.
    fn changed(&mut self) {
        self.out.mutated = true;
        self.stale = true;
        self.version = unique();
        self.env.laid_out = false;
    }

    /// Style sheets come or go with what is under `id`.
    fn sheets_under(&mut self, id: NodeId) {
        if !self.new_rules {
            let is_sheet = |n: NodeId| matches!(self.doc.tag(n), Some("style" | "link"));
            self.new_rules = self.doc.whole(id).into_iter().any(is_sheet);
        }
    }

    /// Where things are now. Once this has taken too long (a script that
    /// changes and measures in a loop), where they were.
    fn geometry(&mut self) -> Option<&Rc<Geometry>> {
        let (spent, most) = self.measuring;
        // Scripts that may work for longer may measure for longer.
        let most = most.max(self.begun.elapsed() / 5);
        if !self.env.laid_out && spent < most {
            if let Some(measure) = self.env.measure.clone() {
                let begun = Instant::now();
                match measure.0(&mut self.doc) {
                    Some(g) => {
                        self.env.styles = Some(g.styles.clone());
                        self.probe = None;
                        self.out.new_rules |= self.new_rules;
                        self.new_rules = false;
                        self.stale = false;
                        self.env.geometry = Some(Rc::new(g));
                        self.env.laid_out = true;
                    }
                    None => self.env.measure = None,
                }
                self.measuring.0 += begun.elapsed();
            }
        }
        self.env.geometry.as_ref()
    }
}

/// Why a native function can't do what it was asked.
enum Wrong {
    Type(String),
    Plain(String),
}

type Does<T> = Result<T, Wrong>;

fn host<R>(vm: &mut Vm, f: impl FnOnce(&mut Host) -> Does<R>) -> Res<R> {
    let mut made = 0;
    let r = if agent::fetch(vm.realm) {
        agent::with(vm.realm, |host| {
            let before = host.doc.nodes.len();
            let r = f(host);
            made = host.doc.nodes.len().saturating_sub(before);
            r
        })
    } else {
        None
    };
    let r = r.unwrap_or_else(|| Err(type_err("the page is not available")));
    // One call can make a great many nodes: that is work, and memory, and
    // the script has to be stopped when it is too much.
    if made > 0 {
        vm.tick((made as u32).saturating_mul(16))?;
    }
    match r {
        Ok(v) => Ok(v),
        Err(Wrong::Type(m)) => vm.type_error(&m),
        Err(Wrong::Plain(m)) => vm.throw(P::Error, &m),
    }
}

fn type_err(msg: &str) -> Wrong {
    Wrong::Type(msg.to_string())
}

fn arg_str(vm: &mut Vm, a: Args, i: usize) -> Res<String> {
    let v = vm.arg(a, i);
    Ok(vm.to_str(&v)?.to_rust())
}

/// The first three arguments as numbers; -1 for what is none.
fn numbers(vm: &Vm, a: Args) -> [f64; 3] {
    [0, 1, 2].map(|i| vm.arg(a, i).num().unwrap_or(-1.0))
}

/// Scripts among the nodes made since there were `before` of them came with
/// `innerHTML` and the like: they never run, as in other browsers.
fn never_run(doc: &mut Document, before: usize) {
    for n in (before..doc.nodes.len()).map(NodeId) {
        if doc.tag(n) == Some("script") {
            doc.scripts_run.insert(n);
        }
    }
}

/// The languages of elements, by the numbers that `__c_space` has for them.
const SPACES: [Ns; 3] = [Ns::Html, Ns::Svg, Ns::MathMl];

/// What HTML that a script puts into `id` is read as the content of. The
/// top of a tree of its own takes anything, as a `<template>` does.
fn context_in(doc: &Document, id: NodeId) -> Context {
    let id = doc.host_of(id).unwrap_or(id);
    let name = |tag: &str| ElementData {
        tag: tag.into(),
        attrs: Vec::new(),
        ns: Ns::Html,
    };
    let element = match doc.element(id) {
        Some(e) if e.tag == FRAGMENT_TAG => name("template"),
        Some(e) => e.clone(),
        None => name("body"),
    };
    let mut up = Some(id);
    while up.is_some_and(|n| doc.tag(n) != Some("form")) {
        up = up.and_then(|n| doc.parent(n));
    }
    Context {
        element,
        quirks: doc.quirks_mode(),
        in_form: up.is_some(),
    }
}

fn arg_id(h: &Host, n: [f64; 3], i: usize) -> Does<NodeId> {
    let v = n[i];
    if v < 0.0 || v.fract() != 0.0 || (v as usize) >= h.doc.nodes.len() {
        return Err(type_err("not a node"));
    }
    Ok(NodeId(v as usize))
}

fn s(v: &str) -> Value {
    Value::from(v)
}

fn array(vm: &mut Vm, values: Vec<Value>) -> Value {
    Value::Obj(vm.new_array(values))
}

fn changes_array(vm: &mut Vm, changes: &[Change]) -> Value {
    let one = |c: &Change| [Value::from(c.node.0), Value::from(c.open), c.dialog.into()];
    array(vm, changes.iter().flat_map(one).collect())
}

fn ids_array(vm: &mut Vm, ids: &[NodeId]) -> Value {
    array(vm, ids.iter().map(|id| Value::from(id.0)).collect())
}

fn strings_array(vm: &mut Vm, v: &[String]) -> Value {
    array(vm, v.iter().map(|x| s(x)).collect())
}

fn parse_sel(vm: &mut Vm, sel: &str) -> Res<Vec<Selector>> {
    match parse_selector_list(sel) {
        Some(all) => Ok(all),
        None => vm.syntax_error(&format!("'{sel}' is not a valid selector")),
    }
}

fn visible_children(doc: &Document, id: NodeId) -> Vec<NodeId> {
    doc.node(id)
        .children
        .iter()
        .copied()
        .filter(|&c| !doc.is_generated(c))
        .collect()
}

fn matching(doc: &mut Document, root: NodeId, sels: &[Selector], first: bool) -> Vec<NodeId> {
    let mut out = Vec::new();
    // From the document itself, `:scope` is the root element.
    doc.scope = Some(root).filter(|r| doc.element(*r).is_some());
    for n in doc.descendants(root).into_iter().skip(1) {
        if doc.element(n).is_none() || doc.is_generated(n) {
            continue;
        }
        if sels.iter().any(|s| s.matches(doc, n)) {
            out.push(n);
            if first {
                break;
            }
        }
    }
    doc.scope = None;
    out
}

/// Whether `id` is in the document (not detached).
fn connected(doc: &Document, id: NodeId) -> bool {
    doc.is_attached(id)
}

/// Inserting a `<script>` runs it (inline now, `src` once loaded).
fn note_inserted_scripts(h: &mut Host, id: NodeId) {
    if !connected(&h.doc, id) {
        return;
    }
    for n in h.doc.whole(id) {
        match h.doc.tag(n) {
            Some("script") => {}
            Some("style" | "link") => {
                h.new_rules = true;
                continue;
            }
            _ => continue,
        }
        let el = h.doc.element(n).unwrap();
        let module = is_module(el.attr("type"));
        if h.doc.scripts_run.contains(&n) || !(module || runnable_type(el.attr("type"))) {
            continue;
        }
        if !module && el.attr("nomodule").is_some() {
            continue;
        }
        let src = el.attr("src").map(str::to_string);
        // An empty one waits for its text.
        if src.is_none() && h.doc.text_content(n).trim().is_empty() {
            continue;
        }
        h.doc.scripts_run.insert(n);
        if src.is_none() && !h.doc.may_use(Inline::Script, n, &h.doc.text_content(n)) {
            h.out.console.push(REFUSED.into());
            continue;
        }
        if module {
            let text = h.doc.text_content(n);
            h.pending_modules.push(ModuleSource { node: n, src, text });
            continue;
        }
        match src {
            Some(src) => h.out.load_scripts.push((n, src)),
            None => {
                let text = h.doc.text_content(n);
                h.pending_inline.push_back((n, text));
            }
        }
    }
}

/// `<script type="module">`.
pub fn is_module(t: Option<&str>) -> bool {
    t.is_some_and(|t| t.trim().eq_ignore_ascii_case("module"))
}

/// Classic scripts only: no modules, no data blocks.
pub fn runnable_type(t: Option<&str>) -> bool {
    match t.map(|t| t.trim().to_ascii_lowercase()) {
        None => true,
        Some(t) => matches!(
            t.as_str(),
            "" | "text/javascript"
                | "application/javascript"
                | "text/ecmascript"
                | "application/ecmascript"
                | "application/x-javascript"
                | "text/jscript"
        ),
    }
}

fn register_natives(vm: &mut Vm) {
    native!(vm, "__c_nodeType", 1, |vm, a| {
        let n = numbers(vm, a);
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            Ok(Value::from(match &h.doc.node(id).data {
                NodeData::Element(_) => 1,
                NodeData::Text(_) => 3,
                NodeData::Comment(_) => 8,
                NodeData::Document => 9,
                NodeData::Doctype(_) => 10,
            }))
        })
    });
    native!(vm, "__c_tag", 1, |vm, a| {
        let n = numbers(vm, a);
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            Ok(match h.doc.tag(id) {
                Some(t) => s(t),
                None => Value::Null,
            })
        })
    });
    native!(vm, "__c_space", 2, |vm, a| {
        // space(node): 0 for HTML, 1 for SVG, 2 for MathML.
        // space(node, one of these): that's what it is.
        let n = numbers(vm, a);
        let new = vm.arg(a, 1).num();
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            if let Some(new) = new {
                h.doc.set_ns(id, SPACES[(new as usize).min(2)]);
            }
            let ns = h.doc.element(id).map(|e| e.ns);
            let place = SPACES.iter().position(|s| Some(*s) == ns);
            Ok(Value::from(place.unwrap_or(0) as f64))
        })
    });
    native!(vm, "__c_parent", 1, |vm, a| {
        let n = numbers(vm, a);
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            Ok(Value::from(h.doc.parent(id).map_or(-1.0, |p| p.0 as f64)))
        })
    });
    native!(vm, "__c_children", 1, |vm, a| {
        let n = numbers(vm, a);
        let ids = host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            Ok(visible_children(&h.doc, id))
        })?;
        Ok(ids_array(vm, &ids))
    });
    native!(vm, "__c_near", 2, |vm, a| {
        let n = numbers(vm, a);
        // near(node, which): 0 its first child, 1 the last, 2 the next
        // sibling, 3 the previous one; 4 more for elements only.
        let which = vm.arg(a, 1).num().unwrap_or(0.0) as usize;
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            let doc = &h.doc;
            let fits =
                |c: &NodeId| (which < 4 || doc.element(*c).is_some()) && !doc.is_generated(*c);
            let all = |n: NodeId| doc.node(n).children.iter().copied();
            let found = match which % 4 {
                0 => all(id).find(fits),
                1 => all(id).rev().find(fits),
                way => doc.parent(id).and_then(|p| {
                    if way == 2 {
                        all(p).skip_while(|c| *c != id).skip(1).find(fits)
                    } else {
                        all(p).rev().skip_while(|c| *c != id).skip(1).find(fits)
                    }
                }),
            };
            Ok(Value::from(found.map_or(-1.0, |n| n.0 as f64)))
        })
    });
    native!(vm, "__c_text", 1, |vm, a| {
        let n = numbers(vm, a);
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            Ok(match &h.doc.node(id).data {
                NodeData::Text(t) | NodeData::Comment(t) => s(t),
                NodeData::Document | NodeData::Doctype(_) => Value::Null,
                NodeData::Element(_) => s(&h.doc.text_content(id)),
            })
        })
    });
    native!(vm, "__c_doctype", 1, |vm, a| {
        let n = numbers(vm, a);
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            Ok(match &h.doc.node(id).data {
                NodeData::Doctype(d) => s(d),
                _ => Value::Null,
            })
        })
    });
    native!(vm, "__c_innerText", 1, |vm, a| {
        let n = numbers(vm, a);
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            h.geometry();
            let shown = h.env.styles.clone().and_then(|styles| {
                let (doc, stale) = (&h.doc, h.stale);
                rendered::text(doc, id, |id| {
                    doc.element(id)?;
                    if let Some(style) = styles.get(id).filter(|_| !stale) {
                        return Some(style.into());
                    }
                    let probe = h.probe.get_or_insert_with(|| Probe::new(&styles));
                    let node = probe.node(doc, id, h.version);
                    node.map(|n| rendered::Look::from(&*n.computed))
                })
            });
            Ok(s(&shown.unwrap_or_else(|| h.doc.text_content(id))))
        })
    });
    native!(vm, "__c_setText", 2, |vm, a| {
        let n = numbers(vm, a);
        let text = arg_str(vm, a, 1)?;
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            match h.doc.element(id).is_some() {
                true => h.doc.set_text_children(id, &text),
                false => h.doc.set_text(id, &text),
            }
            let up = h.doc.parent(id).filter(|_| h.doc.element(id).is_none());
            if h.doc.tag(up.unwrap_or(id)) == Some("style") {
                h.new_rules = true;
            }
            h.changed();
            Ok(Value::Undefined)
        })
    });
    native!(vm, "__c_getAttr", 2, |vm, a| {
        let n = numbers(vm, a);
        let name = arg_str(vm, a, 1)?.to_ascii_lowercase();
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            Ok(match h.doc.element(id).and_then(|e| e.attr(&name)) {
                Some(v) => s(v),
                None => Value::Null,
            })
        })
    });
    native!(vm, "__c_setAttr", 3, |vm, a| {
        let n = numbers(vm, a);
        let name = arg_str(vm, a, 1)?.to_ascii_lowercase();
        let value = arg_str(vm, a, 2)?;
        if name.is_empty() || name.contains(|c: char| c.is_whitespace() || c == '=' || c == '>') {
            return vm.throw(P::Error, &format!("'{name}' is not a valid attribute name"));
        }
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            let old = h
                .doc
                .element(id)
                .and_then(|e| e.attr(&name))
                .map(str::to_string);
            let poster = name == "poster" && h.doc.tag(id) == Some("video");
            if poster && connected(&h.doc, id) {
                h.out.images.push(id);
            }
            if matches!(name.as_str(), "src" | "srcset") && h.doc.tag(id) == Some("img") {
                h.out.images.push(id);
                if !connected(&h.doc, id) {
                    // Nothing the page shows changes.
                    h.doc.set_attr(id, &name, &value);
                    if !h.doc.loose_images.contains(&id) {
                        h.doc.loose_images.push(id);
                    }
                    return Ok(Value::Undefined);
                }
            }
            if old.as_deref() != Some(value.as_str()) {
                h.doc.set_attr(id, &name, &value);
                h.new_rules |= matches!(h.doc.tag(id), Some("style" | "link"));
                h.changed();
            }
            Ok(Value::Undefined)
        })
    });
    native!(vm, "__c_removeAttr", 2, |vm, a| {
        let n = numbers(vm, a);
        let name = arg_str(vm, a, 1)?.to_ascii_lowercase();
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            if h.doc.element(id).and_then(|e| e.attr(&name)).is_some() {
                h.doc.remove_attr(id, &name);
                h.new_rules |= matches!(h.doc.tag(id), Some("style" | "link"));
                h.changed();
            }
            Ok(Value::Undefined)
        })
    });
    native!(vm, "__c_attrNames", 1, |vm, a| {
        let n = numbers(vm, a);
        let names = host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            Ok(h.doc
                .element(id)
                .map(|e| e.attrs.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>())
                .unwrap_or_default())
        })?;
        Ok(strings_array(vm, &names))
    });
    native!(vm, "__c_create", 1, |vm, a| {
        let tag = arg_str(vm, a, 0)?;
        if let Some(d) = tag.strip_prefix("!doctype ") {
            let data = NodeData::Doctype(d.to_string());
            return host(vm, |h| Ok(Value::from(h.doc.create(data).0 as f64)));
        }
        let tag = tag.to_ascii_lowercase();
        if tag.is_empty() || tag.starts_with(':') || tag.contains(char::is_whitespace) {
            return vm.throw(P::Error, &format!("'{tag}' is not a valid tag name"));
        }
        host(vm, |h| {
            let id = h.doc.create(NodeData::Element(ElementData {
                tag,
                attrs: Vec::new(),
                ns: Ns::Html,
            }));
            Ok(Value::from(id.0 as f64))
        })
    });
    native!(vm, "__c_createText", 2, |vm, a| {
        let text = arg_str(vm, a, 0)?;
        let comment = vm.arg(a, 1).truthy();
        host(vm, |h| {
            let id = h.doc.create(if comment {
                NodeData::Comment(text)
            } else {
                NodeData::Text(text)
            });
            Ok(Value::from(id.0 as f64))
        })
    });
    native!(vm, "__c_insert", 3, |vm, a| {
        let n = numbers(vm, a);
        host(vm, |h| {
            // insert(parent, child, before | -1)
            let parent = arg_id(h, n, 0)?;
            let child = arg_id(h, n, 1)?;
            if h.doc.contains(child, parent) {
                return Err(Wrong::Plain(
                    "HierarchyRequestError: the new child contains the parent".into(),
                ));
            }
            if matches!(
                h.doc.node(parent).data,
                NodeData::Text(_) | NodeData::Comment(_)
            ) {
                return Err(type_err(
                    "HierarchyRequestError: text nodes have no children",
                ));
            }
            h.doc.detach(child);
            let before = n[2];
            if before >= 0.0 && (before as usize) < h.doc.nodes.len() {
                let b = NodeId(before as usize);
                if h.doc.parent(b) != Some(parent) {
                    return Err(type_err("NotFoundError: the reference node is not a child"));
                }
                h.doc.insert_before(parent, child, b);
            } else {
                // Keep a generated ::after last.
                let after = h
                    .doc
                    .node(parent)
                    .children
                    .iter()
                    .copied()
                    .find(|&c| h.doc.generated_pseudo(c) == Some("after"));
                match after {
                    Some(g) => h.doc.insert_before(parent, child, g),
                    None => h.doc.append(parent, child),
                }
            }
            h.changed();
            note_inserted_scripts(h, child);
            // Scripts in it run before the call returns (see `runInserted`).
            Ok(Value::from(!h.pending_inline.is_empty()))
        })
    });
    native!(vm, "__c_runNext", 0, |vm, _| {
        // Run the next inserted script; null once there are none.
        let next = host(vm, |h| {
            let next = h.pending_inline.pop_front();
            Ok(next.map(|(n, text)| (h.current.replace(n), text)))
        })?;
        let Some((before, text)) = next else {
            return Ok(Value::Null);
        };
        // Those that extensions put into the page are the page's.
        let r = match worlds::main_realm(vm) {
            Some(realm) => vm.in_realm(realm, |vm| vm.run_script(&text, "")),
            None => vm.run_script(&text, ""),
        };
        host(vm, |h| {
            h.current = before;
            Ok(())
        })?;
        r.map(|_| Value::from(true))
    });
    native!(vm, "__c_scrollTop", 1, |vm, a| {
        let n = numbers(vm, a);
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            Ok(Value::from(
                h.doc.scroll.get(&id).copied().unwrap_or(0.0) as f64
            ))
        })
    });
    native!(vm, "__c_setScrollTop", 2, |vm, a| {
        let n = numbers(vm, a);
        let v = vm.arg(a, 1);
        let v = vm.to_number(&v)?;
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            let most = h.geometry().and_then(|g| g.scroll_max.get(&id).copied());
            let to = if v.is_nan() { 0.0 } else { v.max(0.0) as f32 };
            // Without a layout it reads back as set, until there is one.
            h.doc.scroll.insert(id, to.min(most.unwrap_or(f32::MAX)));
            h.changed();
            Ok(Value::Undefined)
        })
    });
    native!(vm, "__c_scrollLeft", 1, |vm, a| {
        let n = numbers(vm, a);
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            Ok(Value::from(
                h.doc.scroll_x.get(&id).copied().unwrap_or(0.0) as f64
            ))
        })
    });
    native!(vm, "__c_scrollRange", 1, |vm, a| {
        // How far it scrolls to the left (0 or less), to the right and down.
        let n = numbers(vm, a);
        let r = host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            // Without a layout nobody knows.
            let Some(g) = h.geometry() else {
                return Ok([f32::NAN; 3]);
            };
            if let (Some(&(min, max)), Some(&down)) =
                (g.scroll_across.get(&id), g.scroll_max.get(&id))
            {
                return Ok([min, max, down]);
            }
            // A box that does not scroll is as big as what is in it.
            let (min, max, down) = g.layout.reach(&g.styles, id).unwrap_or_default();
            Ok([min, max, down])
        })?;
        Ok(array(vm, r.map(|v| Value::from(v as f64)).to_vec()))
    });
    native!(vm, "__c_stuck", 1, |vm, a| {
        // Whether `position: sticky` has moved the box from its place.
        let n = numbers(vm, a);
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            let moved = h
                .geometry()
                .and_then(|g| g.layout.find(id).map(|b| b.stuck));
            Ok(Value::from(
                moved.is_some_and(|(x, y)| x != 0.0 || y != 0.0),
            ))
        })
    });
    native!(vm, "__c_holder", 2, |vm, a| {
        // The next element around this one that boxes are placed against:
        // absolutely positioned ones, or (2) fixed ones. The body counts
        // unless it is for fixed ones, and (1) tables and their cells do.
        let n = numbers(vm, a);
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            let Some(g) = h.geometry() else {
                return Ok(Value::from(-1.0));
            };
            let styles = g.styles.clone();
            let mut at = h.doc.flat_parent(id);
            while let Some(p) = at {
                let holds = styles
                    .get(p)
                    .is_some_and(|s| s.holds_fixed() || n[1] != 2.0 && s.is_positioned());
                let tag = h.doc.tag(p);
                let named = n[1] != 2.0 && tag == Some("body")
                    || n[1] == 1.0 && matches!(tag, Some("td" | "th" | "table"));
                if holds || named {
                    return Ok(Value::from(p.0 as f64));
                }
                at = h.doc.flat_parent(p);
            }
            Ok(Value::from(-1.0))
        })
    });
    native!(vm, "__c_scrolledIn", 2, |vm, a| {
        // How far an element is moved by boxes that are scrolled around it,
        // up to another element.
        let n = numbers(vm, a);
        let by = host(vm, |h| {
            let (id, last) = (arg_id(h, n, 0)?, n[1]);
            let mut by = (0.0, 0.0);
            let still = |m: &std::collections::HashMap<_, f32>| m.values().all(|v| *v == 0.0);
            if still(&h.doc.scroll) && still(&h.doc.scroll_x) {
                return Ok(by);
            }
            let Some(styles) = h.geometry().map(|g| g.styles.clone()) else {
                return Ok(by);
            };
            let mut inner = styles.get(id).map(|s| s.position);
            let mut at = h.doc.flat_parent(id);
            while let Some(p) = at {
                use coggg_engine::style::Position;
                let st = styles.get(p);
                let holds = |s: &coggg_engine::style::ComputedStyle| match inner {
                    Some(Position::Fixed) => s.holds_fixed(),
                    Some(Position::Absolute) => s.is_positioned() || s.holds_fixed(),
                    _ => true,
                };
                if st.is_some_and(holds) {
                    let of = |m: &std::collections::HashMap<_, f32>| m.get(&p).copied();
                    by.0 += of(&h.doc.scroll_x).unwrap_or(0.0);
                    by.1 += of(&h.doc.scroll).unwrap_or(0.0);
                    inner = st.map(|s| s.position);
                }
                if p.0 as f64 == last {
                    break;
                }
                at = h.doc.flat_parent(p);
            }
            Ok(by)
        })?;
        let by = [by.0, by.1].map(|v: f32| Value::from(v as f64));
        Ok(array(vm, by.to_vec()))
    });
    native!(vm, "__c_hits", 2, |vm, a| {
        // All elements at a point of the window, the one on top first.
        let n = numbers(vm, a);
        let all = host(vm, |h| {
            let (x, y) = (n[0] as f32, n[1] as f32);
            let (w, height) = h.env.viewport;
            if !(0.0..=w).contains(&x) || !(0.0..=height).contains(&y) {
                return Ok(Vec::new());
            }
            let scroll = (h.env.scroll_x, h.env.scroll_y);
            let Some(l) = h.geometry().map(|g| g.layout.clone()) else {
                return Ok(Vec::new());
            };
            let hits = coggg_engine::hit::hit_all(&l, (x + scroll.0, y + scroll.1), scroll);
            Ok(hits
                .into_iter()
                .map(|id| h.doc.reachable(id).0 as f64)
                .collect())
        })?;
        Ok(array(vm, all.into_iter().map(Value::from).collect()))
    });
    native!(vm, "__c_setScrollLeft", 2, |vm, a| {
        let n = numbers(vm, a);
        let v = vm.arg(a, 1);
        let v = vm.to_number(&v)?;
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            let across = h.geometry().and_then(|g| g.scroll_across.get(&id).copied());
            let to = if v.is_nan() { 0.0 } else { v as f32 };
            let to = match across {
                Some((min, max)) => to.clamp(min, max),
                None => to,
            };
            h.doc.scroll_x.insert(id, to);
            h.changed();
            Ok(Value::Undefined)
        })
    });
    native!(vm, "__c_detach", 1, |vm, a| {
        let n = numbers(vm, a);
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            if h.doc.parent(id).is_some() {
                h.sheets_under(id);
                h.doc.detach(id);
                h.changed();
            }
            Ok(Value::Undefined)
        })
    });
    native!(vm, "__c_clone", 2, |vm, a| {
        let n = numbers(vm, a);
        let deep = vm.arg(a, 1).truthy();
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            Ok(Value::from(h.doc.duplicate(id, deep).0 as f64))
        })
    });
    native!(vm, "__c_qs", 2, |vm, a| {
        let n = numbers(vm, a);
        let sel = arg_str(vm, a, 1)?;
        let sels = parse_sel(vm, &sel)?;
        host(vm, |h| {
            let root = arg_id(h, n, 0)?;
            let found = matching(&mut h.doc, root, &sels, true);
            Ok(Value::from(found.first().map_or(-1.0, |n| n.0 as f64)))
        })
    });
    native!(vm, "__c_qsa", 2, |vm, a| {
        let n = numbers(vm, a);
        let sel = arg_str(vm, a, 1)?;
        let sels = parse_sel(vm, &sel)?;
        let ids = host(vm, |h| {
            let root = arg_id(h, n, 0)?;
            Ok(matching(&mut h.doc, root, &sels, false))
        })?;
        Ok(ids_array(vm, &ids))
    });
    native!(vm, "__c_matches", 2, |vm, a| {
        let n = numbers(vm, a);
        let sel = arg_str(vm, a, 1)?;
        let sels = parse_sel(vm, &sel)?;
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            h.doc.scope = Some(id);
            let fits = h.doc.element(id).is_some() && sels.iter().any(|s| s.matches(&h.doc, id));
            h.doc.scope = None;
            Ok(Value::from(fits))
        })
    });
    native!(vm, "__c_byId", 1, |vm, a| {
        let want = arg_str(vm, a, 0)?;
        host(vm, |h| {
            let mut todo = vec![h.doc.root()];
            while let Some(n) = todo.pop() {
                if h.doc.element(n).and_then(|e| e.id()) == Some(want.as_str()) {
                    return Ok(Value::from(n.0 as f64));
                }
                todo.extend(h.doc.node(n).children.iter().rev());
            }
            Ok(Value::from(-1.0))
        })
    });
    native!(vm, "__c_newDoc", 2, |vm, a| {
        // newDoc(text, xml): a document apart from the page. For XML, what
        // comes back is a list: the document, then each element and its
        // name; or what is wrong with the text.
        let text = arg_str(vm, a, 0)?;
        let xml = vm.arg(a, 1).truthy();
        let (doc, names) = if xml {
            match coggg_engine::html::xml::parse(&text) {
                Ok(x) => (x.doc, x.names),
                Err(e) => return Ok(s(&e)),
            }
        } else {
            (coggg_engine::html::parse(&text), Vec::new())
        };
        let first = host(vm, |h| {
            // In the same order, after all there are: each number goes up
            // by as much.
            let first = h.doc.nodes.len();
            h.doc.absorb(doc);
            never_run(&mut h.doc, first);
            Ok(first)
        })?;
        let mut list = vec![Value::from(first as f64)];
        for (n, name) in names {
            list.extend([Value::from((n.0 + first) as f64), s(&name)]);
        }
        Ok(array(vm, list))
    });
    native!(vm, "__c_content", 1, |vm, a| {
        // The fragment with what is in a <template>.
        let n = numbers(vm, a);
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            Ok(Value::from(h.doc.content_of(id).0 as f64))
        })
    });
    native!(vm, "__c_innerHTML", 2, |vm, a| {
        let n = numbers(vm, a);
        let outer = vm.arg(a, 1).truthy();
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            Ok(s(&if outer {
                h.doc.outer_html(id)
            } else {
                h.doc.inner_html(id)
            }))
        })
    });
    native!(vm, "__c_setInnerHTML", 3, |vm, a| {
        let n = numbers(vm, a);
        let html = arg_str(vm, a, 1)?;
        let may_run = vm.arg(a, 2).truthy();
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            h.sheets_under(id);
            for c in visible_children(&h.doc, id) {
                h.doc.detach(c);
            }
            let context = context_in(&h.doc, id);
            let (frag, kids) = coggg_engine::html::parse_inside(&html, context);
            let before = h.doc.nodes.len();
            for k in kids {
                let copy = h.doc.import(&frag, k);
                h.doc.append(id, copy);
            }
            coggg_engine::validity::note_first_values(&mut h.doc, before);
            if !may_run {
                never_run(&mut h.doc, before);
            }
            h.sheets_under(id);
            h.changed();
            Ok(Value::Undefined)
        })
    });
    native!(vm, "__c_insertHTML", 3, |vm, a| {
        let n = numbers(vm, a);
        // insertAdjacentHTML: where = 0 beforebegin, 1 afterbegin, 2 beforeend, 3 afterend
        let html = arg_str(vm, a, 2)?;
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            let wh = n[1] as i32;
            let parent = match wh {
                0 | 3 => match h.doc.parent(id) {
                    Some(p) => p,
                    None => return Ok(Value::Undefined),
                },
                _ => id,
            };
            // Next to the head or the body it is as in the body.
            let whole = h.doc.tag(parent) == Some("html");
            let context = context_in(&h.doc, if whole { h.doc.root() } else { parent });
            let (frag, kids) = coggg_engine::html::parse_inside(&html, context);
            let reference: Option<NodeId> = match wh {
                0 => Some(id),
                1 => visible_children(&h.doc, id).first().copied(),
                3 => {
                    let sibs = h.doc.node(parent).children.clone();
                    sibs.iter()
                        .position(|&c| c == id)
                        .and_then(|i| sibs.get(i + 1).copied())
                }
                _ => None,
            };
            let before = h.doc.nodes.len();
            for k in kids {
                let copy = h.doc.import(&frag, k);
                match reference {
                    Some(r) => h.doc.insert_before(parent, copy, r),
                    None => h.doc.append(parent, copy),
                }
            }
            never_run(&mut h.doc, before);
            coggg_engine::validity::note_first_values(&mut h.doc, before);
            for n in (before..h.doc.nodes.len()).map(NodeId) {
                h.new_rules |= matches!(h.doc.tag(n), Some("style" | "link"));
            }
            h.changed();
            Ok(Value::Undefined)
        })
    });
    native!(vm, "__c_docIds", 0, |vm, _| {
        let ids = host(vm, |h| {
            let d = &h.doc;
            let html = d.document_element();
            let head = html.and_then(|x| {
                d.node(x)
                    .children
                    .iter()
                    .copied()
                    .find(|&c| d.tag(c) == Some("head"))
            });
            Ok([Some(d.root()), html, head, d.body()]
                .iter()
                .map(|o| o.map_or(-1.0, |n| n.0 as f64))
                .collect::<Vec<_>>())
        })?;
        Ok(array(vm, ids.into_iter().map(Value::from).collect()))
    });
    native!(vm, "__c_rect", 1, |vm, a| {
        let n = numbers(vm, a);
        let r = host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            let (sx, sy) = (h.env.scroll_x, h.env.scroll_y);
            let Some(g) = h.geometry() else {
                return Ok(None);
            };
            // What is fixed to the window is at home there, the rest on the
            // page.
            let (up, down, left, right) = match g.fixed.contains(&id) {
                true => (0.0, sy, 0.0, sx),
                false => (sy, 0.0, sx, 0.0),
            };
            // Then where it was laid out, on the page.
            let there = g.rects.get(&id).copied();
            let laid = g.laid.get(&id).copied().or(there);
            let (styles, layout) = (g.styles.clone(), g.layout.clone());
            // One with nothing in it has no box, but a place.
            let there = there.or_else(|| {
                let r = layout.empty_rect(&h.doc, &styles, id)?;
                Some([r.x, r.y, r.width, r.height])
            });
            Ok(there.zip(laid.or(there)).map(|(r, l)| {
                let seen = [r[0] - left, r[1] - up, r[2], r[3]];
                let laid = [l[1] + down, l[0] + right, l[2], l[3]];
                [seen, laid].concat()
            }))
        })?;
        Ok(match r {
            Some(r) => array(vm, r.into_iter().map(|v| Value::from(v as f64)).collect()),
            None => Value::Null,
        })
    });
    native!(vm, "__c_rects", 1, |vm, a| {
        // Each part of an element in lines of text: x, y, width, height.
        let n = numbers(vm, a);
        let r = host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            let (sx, sy) = (h.env.scroll_x, h.env.scroll_y);
            let Some(g) = h.geometry() else {
                return Ok(Vec::new());
            };
            let (left, up) = match g.fixed.contains(&id) {
                true => (0.0, 0.0),
                false => (sx, sy),
            };
            let layout = g.layout.clone();
            let mut all = Vec::new();
            if layout.find(id).is_none() {
                for r in layout.inline_rects(id) {
                    let r = layout.seen(&h.doc, id, r);
                    all.extend([r.x - left, r.y - up, r.width, r.height]);
                }
            }
            Ok(all)
        })?;
        Ok(array(
            vm,
            r.into_iter().map(|v| Value::from(v as f64)).collect(),
        ))
    });
    native!(vm, "__c_at", 2, |vm, a| {
        // The element at a point of the window.
        let n = numbers(vm, a);
        host(vm, |h| {
            let (x, y) = (n[0] as f32, n[1] as f32);
            let (w, height) = h.env.viewport;
            if !(0.0..=w).contains(&x) || !(0.0..=height).contains(&y) {
                return Ok(Value::from(-1.0));
            }
            let scroll = (h.env.scroll_x, h.env.scroll_y);
            let layout = h.geometry().map(|g| g.layout.clone());
            let hit = layout.and_then(|l| {
                let at = (x + scroll.0, y + scroll.1);
                coggg_engine::hit::hit_test_at(&l, at, scroll)
            });
            Ok(Value::from(
                hit.map_or(-1.0, |id| h.doc.reachable(id).0 as f64),
            ))
        })
    });
    native!(vm, "__c_open", 3, |vm, a| {
        // open(element, what, button): dialogs and popovers. Gives what
        // opened and closed: element, whether open, whether a dialog, ...
        let n = numbers(vm, a);
        let what = arg_str(vm, a, 1)?;
        let changes = host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            let changes = match what.as_str() {
                "popover" => {
                    let by = arg_id(h, n, 2).ok();
                    h.doc.show_popover(id, by)
                }
                "hide" => h.doc.hide_popover(id),
                "dialog" => h.doc.show_dialog(id, false),
                "modal" => h.doc.show_dialog(id, true),
                "close" => h.doc.close_dialog(id),
                "press" => match h.doc.press_button(id) {
                    Some(c) => c,
                    None => return Ok(None),
                },
                "is" => {
                    let open = h.doc.is_popover_open(id);
                    return Ok(open.then(Vec::new));
                }
                _ => return Ok(None),
            };
            if !changes.is_empty() {
                h.changed();
            }
            Ok(Some(changes))
        })?;
        Ok(match changes {
            Some(c) => changes_array(vm, &c),
            None => Value::Null,
        })
    });
    native!(vm, "__c_full", 1, |vm, a| {
        // full(element): it fills the screen; full(-1): nothing does.
        let n = numbers(vm, a);
        host(vm, |h| {
            let node = if n[0] < 0.0 {
                None
            } else {
                Some(arg_id(h, n, 0)?)
            };
            if h.doc.set_full(node) {
                h.changed();
                h.out.fullscreen = Some(node.is_some());
            }
            Ok(Value::Undefined)
        })
    });
    native!(vm, "__c_files", 1, |vm, a| {
        // The files chosen for a file input: token, name, size, type, when
        // changed and path in a folder, for each.
        let n = numbers(vm, a);
        let files = host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            Ok(h.doc.picked.get(&id).cloned().unwrap_or_default())
        })?;
        let values = files
            .iter()
            .flat_map(|f| {
                [
                    Value::from(f.token as f64),
                    s(&f.name),
                    Value::from(f.size as f64),
                    s(&f.mime),
                    Value::from(f.modified as f64),
                    s(&f.relative),
                ]
            })
            .collect();
        Ok(array(vm, values))
    });
    native!(vm, "__c_pick", 1, |vm, a| {
        let n = numbers(vm, a);
        host(vm, |h| {
            h.out.pick_files = Some(arg_id(h, n, 0)?);
            Ok(Value::Undefined)
        })
    });
    native!(vm, "__c_validity", 1, |vm, a| {
        // Whether it is checked at all, what is wrong with it, a message,
        // and where its steps are counted from.
        let n = numbers(vm, a);
        let (all, message, base) = host(vm, |h| {
            use coggg_engine::validity;
            let id = arg_id(h, n, 0)?;
            let on = validity::applies(&h.doc, id);
            let v = validity::check(&h.doc, id);
            let all = [
                on,
                v.value_missing,
                v.type_mismatch,
                v.pattern_mismatch,
                v.range_underflow,
                v.range_overflow,
                v.step_mismatch,
                v.custom,
            ];
            let base = validity::step_base(&h.doc, id);
            Ok((all, validity::message(&h.doc, id, v), base))
        })?;
        let mut all: Vec<Value> = all.into_iter().map(Value::from).collect();
        all.push(s(&message));
        all.push(base.map_or(Value::Null, Value::from));
        Ok(array(vm, all))
    });
    native!(vm, "__c_setError", 2, |vm, a| {
        let n = numbers(vm, a);
        let text = arg_str(vm, a, 1)?;
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            let old = if text.is_empty() {
                h.doc.custom_errors.remove(&id)
            } else {
                h.doc.custom_errors.insert(id, text.clone())
            };
            if old.unwrap_or_default() != text {
                h.changed();
            }
            Ok(Value::Undefined)
        })
    });
    native!(vm, "__c_switched", 3, |vm, a| {
        // switched(tick box or choice, "checked" or "selected"): is it on?
        // switched(it, …, whether) turns it on or off.
        let n = numbers(vm, a);
        let name = arg_str(vm, a, 1)?;
        let set = vm.arg(a, 2);
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            let was = h.doc.is_on(id, &name);
            if !matches!(set, Value::Undefined) {
                h.doc.switch(id, &name, set.truthy());
                if set.truthy() != was {
                    h.changed();
                }
            }
            Ok(Value::from(was))
        })
    });
    native!(vm, "__c_mixed", 2, |vm, a| {
        // mixed(tick box): is it neither on nor off? mixed(it, whether)
        let n = numbers(vm, a);
        let set = vm.arg(a, 1);
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            let was = h.doc.indeterminate.contains(&id);
            if !matches!(set, Value::Undefined) && set.truthy() != was {
                if was {
                    h.doc.indeterminate.remove(&id);
                } else {
                    h.doc.indeterminate.insert(id);
                }
                h.changed();
            }
            Ok(Value::from(was))
        })
    });
    native!(vm, "__c_sheetOff", 2, |vm, a| {
        // sheetOff(<style> or <link>): is it off? sheetOff(it, whether)
        let n = numbers(vm, a);
        let set = vm.arg(a, 1);
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            let was = h.doc.sheets_off.contains(&id);
            if !matches!(set, Value::Undefined) && set.truthy() != was {
                if was {
                    h.doc.sheets_off.remove(&id);
                } else {
                    h.doc.sheets_off.insert(id);
                }
                h.new_rules = true;
                h.changed();
            }
            Ok(Value::from(was))
        })
    });
    native!(vm, "__c_number", 3, |vm, a| {
        // number(kind, text): a field's text as a number, or null.
        // number(kind, step, true): how far apart allowed values are.
        use coggg_engine::validity;
        let kind = arg_str(vm, a, 0)?;
        let text = arg_str(vm, a, 1)?;
        let n = if vm.arg(a, 2).truthy() {
            validity::step(&kind, Some(&text))
        } else {
            validity::number(&kind, &text)
        };
        Ok(n.map_or(Value::Null, Value::from))
    });
    // Whether the page's policy lets a script be made of a text: of an
    // attribute's, or of any.
    native!(vm, "__c_allowed", 1, |vm, a| {
        let text = vm.arg(a, 0);
        let text = match text {
            Value::Undefined => None,
            _ => Some(arg_str(vm, a, 0)?),
        };
        host(vm, |h| {
            let Some(g) = &h.doc.guard else {
                return Ok(Value::from(true));
            };
            let may = match &text {
                Some(t) => g.inline(Inline::ScriptAttribute, "", t),
                None => g.eval(),
            };
            if !may && h.out.console.len() < 500 {
                h.out.console.push(REFUSED.into());
            }
            Ok(Value::from(may))
        })
    });
    native!(vm, "__c_env", 1, |vm, a| {
        let key = arg_str(vm, a, 0)?;
        host(vm, |h| {
            Ok(match key.as_str() {
                "url" => s(&h.env.url),
                "origin" => s(&h.env.origin),
                "byHand" => Value::from(h.env.by_hand),
                "mute" => Value::from(h.env.mute),
                "agent" => s(coggg_engine::identity::USER_AGENT),
                "platform" => s(coggg_engine::identity::PLATFORM),
                "touched" => Value::from(h.env.touched),
                "noFull" => Value::from(h.env.no_full),
                "away" => Value::from(h.env.away),
                "framed" => Value::from(h.doc.framed),
                "filmed" => Value::from(h.doc.filmed),
                "base" => h.env.base.as_deref().map_or(Value::Null, s),
                "script" => Value::from(h.current.map_or(-1.0, |n| n.0 as f64)),
                "width" => Value::from(h.env.viewport.0 as f64),
                "height" => Value::from(h.env.viewport.1 as f64),
                "ratio" => Value::from(if h.env.ratio > 0.0 { h.env.ratio } else { 1.0 }),
                "scrollY" => Value::from(h.env.scroll_y as f64),
                "scrollX" => Value::from(h.env.scroll_x as f64),
                "pageWidth" => Value::from(h.geometry().map_or(0.0, |g| g.width as f64)),
                "cookie" => s(&h.env.cookie),
                "referrer" => s(&h.env.referrer),
                "quirks" => Value::from(h.doc.quirks_mode()),
                "xhtml" => Value::from(h.doc.xhtml),
                // The time of the last frame, which animations go by.
                "frame" => Value::from(h.doc.motion.lock().now),
                "now" => Value::from(h.env.now_ms + h.begun.elapsed().as_secs_f64() * 1e3),
                "pageHeight" => Value::from(h.geometry().map_or(0.0, |g| g.height as f64)),
                "laidOut" => Value::from(h.geometry().is_some()),
                "focus" => Value::from(h.env.focus.map_or(-1.0, |n| n.0 as f64)),
                "caretStart" => Value::from(h.env.caret.0 as f64),
                "caretEnd" => Value::from(h.env.caret.1 as f64),
                "state" => s(h.env.history_state.as_deref().unwrap_or("null")),
                "historyLength" => Value::from(h.env.history_length.max(1) as f64),
                _ => Value::Undefined,
            })
        })
    });
    native!(vm, "__c_media", 1, |vm, a| {
        let q = coggg_engine::css::parse_media_query_list(&arg_str(vm, a, 0)?);
        host(vm, |h| {
            let width = h.env.viewport.0;
            Ok(Value::from(q.iter().any(|q| q.matches(width))))
        })
    });
    native!(vm, "__c_supports", 2, |vm, a| {
        // supports(property, ""): is it a property at all?
        // supports(property, value), supports("", condition): `@supports`.
        let name = arg_str(vm, a, 0)?.to_ascii_lowercase();
        let value = arg_str(vm, a, 1)?;
        Ok(Value::from(if name.is_empty() {
            supports_condition(&value) == Some(true)
        } else if name.starts_with("--") || name.len() > 60 {
            name.starts_with("--")
        } else {
            // `accepts` takes it that `display` falls back to something.
            let shown = |v: &str| supports_condition(&format!("(display: {v})")) == Some(true);
            match name.as_str() {
                _ if value.is_empty() => knows_property(&name),
                "display" => shown(&value),
                _ => accepts(&name, value.trim_end_matches("!important").trim()),
            }
        }))
    });
    native!(vm, "__c_style", 2, |vm, a| {
        // style(what, declarations, name, value, important): declarations as
        // `element.style` has them.
        use coggg_engine::css::written::Block;
        let what = arg_str(vm, a, 0)?;
        let text = arg_str(vm, a, 1)?;
        if what == "set" {
            let (name, value) = (arg_str(vm, a, 2)?, arg_str(vm, a, 3)?);
            let set = Block::with(&text, &name, &value, vm.arg(a, 4).truthy());
            return Ok(set.map_or(Value::Null, |t| s(&t)));
        }
        let b = Block::parse(&text);
        Ok(match what.as_str() {
            "text" => s(&b.text()),
            "names" => strings_array(vm, &b.names()),
            "get" => {
                let name = arg_str(vm, a, 2)?;
                s(&b.get(&name))
            }
            _ => {
                let name = arg_str(vm, a, 2)?;
                Value::from(b.important(&name))
            }
        })
    });
    native!(vm, "__c_computed", 2, |vm, a| {
        let n = numbers(vm, a);
        let name = arg_str(vm, a, 1)?;
        host(vm, |h| {
            let id = arg_id(h, n, 0)?;
            // The size in pixels, for what is on the page.
            let rect = match name.as_str() {
                "width" | "height" | "transform" | "transform-origin" | "perspective-origin" => h
                    .geometry()
                    .and_then(|g| g.laid.get(&id).or(g.rects.get(&id)).copied()),
                _ if h.new_rules => {
                    h.geometry();
                    None
                }
                _ => None,
            };
            // A grid's tracks as they came out.
            let grid = match name.starts_with("grid-template-") {
                true => h.geometry().and_then(|g| g.layout.tracks.get(&id).cloned()),
                false => None,
            };
            let Some(styles) = h.env.styles.clone() else {
                return Ok(Value::Null);
            };
            let old = styles.get(id).filter(|_| !h.stale);
            if name.starts_with("--") {
                let node = match h.stale {
                    false => styles.node(id).map(|n| n.custom.clone()),
                    true => {
                        let probe = h.probe.get_or_insert_with(|| Probe::new(&styles));
                        let node = probe.node(&h.doc, id, h.version);
                        node.map(|n| n.custom.clone())
                    }
                };
                let v = node.and_then(|c| c.get(&name).cloned());
                return Ok(s(v.unwrap_or_default().trim()));
            }
            let fresh;
            let style = match old {
                Some(style) => style,
                None => {
                    let probe = h.probe.get_or_insert_with(|| Probe::new(&styles));
                    fresh = probe.node(&h.doc, id, h.version);
                    match &fresh {
                        Some(node) => &node.computed,
                        None => return Ok(Value::Null),
                    }
                }
            };
            if let "grid-template-columns" | "grid-template-rows" = name.as_str() {
                let used = grid.map(|(c, r)| if name.ends_with("columns") { c } else { r });
                if let Some(t) = used {
                    return Ok(s(&t));
                }
            }
            if matches!(
                name.as_str(),
                "transform" | "transform-origin" | "perspective-origin"
            ) {
                let size = rect.map(|r| (r[2], r[3]));
                return Ok(s(&coggg_engine::style::used_transform(&name, style, size)));
            }
            if let Some(r) = rect {
                let wide = name == "width";
                let border = style.used_border();
                let pad = |i: usize| style.padding[i].resolve_size(r[2]).unwrap_or(0.0);
                let (a, b) = if wide { (1, 3) } else { (0, 2) };
                let all = if wide { r[2] } else { r[3] };
                let edges = border[a] + border[b] + pad(a) + pad(b);
                let used = if style.border_box { all } else { all - edges };
                return Ok(s(&format_px(used.max(0.0))));
            }
            Ok(computed_by_name(&name, style).map_or(Value::Null, |v| s(&v)))
        })
    });
    native!(vm, "__c_store", 4, |vm, a| {
        // store(what, area, name, value)
        let what = arg_str(vm, a, 0)?;
        let session = arg_str(vm, a, 1)? == "session";
        let area = host(vm, |h| Ok(h.storage[session as usize].clone()))?;
        let mut area = area.lock().unwrap_or_else(|e| e.into_inner());
        if what == "keys" {
            let keys: Vec<String> = area.keys().cloned().collect();
            drop(area);
            return Ok(strings_array(vm, &keys));
        }
        let name = arg_str(vm, a, 2)?;
        let mut stored = false;
        let answer = match what.as_str() {
            "get" => area.get(&name).map_or(Value::Null, |v| s(v)),
            "set" => {
                let value = arg_str(vm, a, 3)?;
                let others = area.iter().filter(|(k, _)| **k != name);
                let used: usize = others.map(|(k, v)| k.len() + v.len()).sum();
                let fits = used + name.len() + value.len() <= MAX_STORAGE;
                if fits && area.get(&name) != Some(&value) {
                    area.insert(name, value);
                    stored = !session;
                }
                Value::from(fits)
            }
            "remove" => {
                stored = area.remove(&name).is_some() && !session;
                Value::Undefined
            }
            _ => {
                stored = !area.is_empty() && !session;
                area.clear();
                Value::Undefined
            }
        };
        drop(area);
        if stored {
            host(vm, |h| {
                h.out.stored = true;
                Ok(())
            })?;
        }
        Ok(answer)
    });
    native!(vm, "__c_fetch", 6, |vm, a| {
        // fetch(id, url, method, [k, v, k, v…], body | null)
        let id = vm.arg(a, 0).num().unwrap_or(0.0) as u64;
        let url = arg_str(vm, a, 1)?;
        let method = arg_str(vm, a, 2)?;
        let mut headers = Vec::new();
        if let Value::Obj(o) = vm.arg(a, 3) {
            let len = vm.length_of(o)?.min(200) as u32;
            for i in (0..len.saturating_sub(1)).step_by(2) {
                let (k, v) = (vm.get(o, i)?, vm.get(o, i + 1)?);
                headers.push((vm.to_str(&k)?.to_rust(), vm.to_str(&v)?.to_rust()));
            }
        }
        let body = match vm.arg(a, 4) {
            v if v.is_nullish() => None,
            v => Some(vm.source_bytes(&v).unwrap_or_default()),
        };
        let include_credentials = vm.arg(a, 5).truthy();
        let mut how = [const { String::new() }; 6];
        for (i, h) in how.iter_mut().enumerate() {
            if !vm.arg(a, 6 + i).is_nullish() {
                *h = arg_str(vm, a, 6 + i)?;
            }
        }
        host(vm, |h| {
            if h.out.fetches.len() >= MAX_FETCHES {
                return Err(type_err("too many requests at once"));
            }
            h.out.fetches.push(FetchCall {
                id,
                url,
                method,
                headers,
                body,
                include_credentials,
                how,
            });
            Ok(Value::Undefined)
        })
    });
    native!(vm, "__c_ask", 2, |vm, a| {
        let kind = arg_str(vm, a, 0)?;
        let id = vm.arg(a, 1).num().unwrap_or(0.0) as u64;
        let mut values = Vec::new();
        for v in vm.args_from(a, 2) {
            values.push(keys::datum(vm, &v)?);
        }
        // Most is done at once: a worker may tell how far it is while it
        // goes on.
        let mut ask = Ask { id, kind, values };
        let now = host(vm, |h| Ok(h.env.ask.clone()))?;
        if let Some(now) = now {
            match (now.0)(ask) {
                Some(left) => ask = left,
                None => return Ok(Value::Undefined),
            }
        }
        host(vm, |h| {
            if h.out.asks.len() >= MAX_ASKS {
                return Err(type_err("too much at once"));
            }
            h.out.asks.push(ask);
            Ok(Value::Undefined)
        })
    });
    // What promises wait for, now.
    native!(vm, "__c_drain", 0, |vm, _a| {
        vm.run_jobs()?;
        Ok(Value::Undefined)
    });
    // The global object of another window, if that is to be used here.
    native!(vm, "__c_window", 1, |vm, a| {
        let n = vm.arg(a, 0).num().unwrap_or(0.0) as u64;
        Ok(agent::window(vm, n).unwrap_or(Value::Undefined))
    });
    native!(vm, "__c_unique", 0, |_vm, _a| Ok(Value::from(
        unique() as f64
    )));
    native!(vm, "__c_load", 1, |vm, a| {
        let url = arg_str(vm, a, 0)?;
        let load = host(vm, |h| Ok(h.env.load.clone()))?;
        Ok(match load.map(|l| (l.0)(&url)) {
            Some(Ok(text)) => array(vm, vec![s(&text)]),
            Some(Err(e)) => s(&e),
            None => s("only workers can do that"),
        })
    });
    native!(vm, "__c_runText", 2, |vm, a| {
        let (text, url) = (arg_str(vm, a, 0)?, arg_str(vm, a, 1)?);
        vm.run_script(&text, &url)
    });
    native!(vm, "__c_abort", 1, |vm, a| {
        let id = vm.arg(a, 0).num().unwrap_or(0.0) as u64;
        host(vm, |h| {
            h.out.fetches.retain(|f| f.id != id);
            h.out.aborted.push(id);
            Ok(Value::Undefined)
        })
    });
    native!(vm, "__c_handlers", 0, |vm, _a| {
        let names = host(vm, |h| {
            let mut names = std::collections::BTreeSet::new();
            for n in &h.doc.nodes {
                if let NodeData::Element(e) = &n.data {
                    let on = e.attrs.iter().filter(|(k, _)| k.starts_with("on"));
                    names.extend(on.map(|(k, _)| k.clone()));
                }
            }
            Ok(names.into_iter().collect::<Vec<String>>())
        })?;
        Ok(strings_array(vm, &names))
    });
    bytes::install(vm);
    canvas::install(vm);
    film::install(vm);
    motion::install(vm);
    shadows::install(vm);
    carets::install(vm);
    webgl::install(vm);
    worlds::install(vm);
    keys::install(vm);
    native!(vm, "__c_out", 3, |vm, a| {
        // Requests from the page to the shell.
        let kind = arg_str(vm, a, 0)?;
        let v = arg_str(vm, a, 1)?;
        let flag = vm.arg(a, 2).truthy();
        let num = vm.arg(a, 1).num();
        host(vm, |h| {
            match kind.as_str() {
                "log" => {
                    if h.out.console.len() < 500 {
                        h.out.console.push(v.chars().take(2000).collect());
                    }
                }
                "error" => {
                    if h.out.errors.len() < 200 {
                        h.out.errors.push(v.chars().take(2000).collect());
                    }
                }
                "alert" => h.out.alerts.push(v.chars().take(500).collect()),
                "print" => h.out.print = true,
                // The shell looks again whether somebody did something.
                "copy" => (h.out.copy, h.out.copy_html) = (Some(v), None),
                "copyText" => h.out.copy_text = Some(v),
                "composing" => h.out.composing = Some(carets::read_marked(&v)),
                "copyHtml" => h.out.copy_html = Some(v),
                "marked" => h.out.marked = Some(carets::read_marked(&v)),
                "design" => {
                    h.doc.set_design(v == "on");
                    h.changed();
                }
                "navigate" => h.out.navigate = Some((v, flag)),
                "reload" => h.out.reload = true,
                "history" => h.out.history = num.map(|n| n as i32),
                // The address, then the state as JSON.
                "replace" | "push" | "hash" | "hash-replace" if h.out.moves.len() < 1000 => {
                    let (url, state) = v.split_once('\n').unwrap_or((&v, "null"));
                    let push = matches!(kind.as_str(), "push" | "hash");
                    h.out.moves.push(PageMove {
                        url: url.to_string(),
                        push,
                        jump: kind.starts_with("hash"),
                        state: Some(state.to_string()).filter(|s| s != "null"),
                    });
                    h.env.url = url.to_string();
                    h.env.history_state = Some(state.to_string());
                    h.env.history_length += push as usize;
                }
                "cookie" => {
                    h.out.set_cookies.push(v.clone());
                    // Visible to the page right away (name=value only).
                    let pair = v.split(';').next().unwrap_or("").trim().to_string();
                    if let Some((name, _)) = pair.split_once('=') {
                        let mut parts: Vec<String> = h
                            .env
                            .cookie
                            .split("; ")
                            .filter(|c| !c.is_empty() && !c.starts_with(&format!("{name}=")))
                            .map(str::to_string)
                            .collect();
                        parts.push(pair);
                        h.env.cookie = parts.join("; ");
                    }
                }
                "scroll" => {
                    let Some(y) = num.filter(|n| n.is_finite()) else {
                        return Ok(Value::Undefined);
                    };
                    h.out.scroll_to = Some(y as f32);
                    let most = h.env.geometry.as_ref().map_or(f32::MAX, |g| g.height);
                    let most = (most - h.env.viewport.1).max(0.0);
                    h.env.scroll_y = (y as f32).clamp(0.0, most);
                }
                "scrollAcross" => {
                    let Some(x) = num.filter(|n| n.is_finite()) else {
                        return Ok(Value::Undefined);
                    };
                    h.out.scroll_to_x = Some(x as f32);
                    let most = h.env.geometry.as_ref().map_or(f32::MAX, |g| g.width);
                    let most = (most - h.env.viewport.0).max(0.0);
                    h.env.scroll_x = (x as f32).clamp(0.0, most);
                }
                "focus" => {
                    let node = num.filter(|n| *n >= 0.0).map(|n| NodeId(n as usize));
                    h.out.focus = Some(node);
                    h.env.focus = node;
                    if h.doc.state.focus != node {
                        h.doc.state.focus = node;
                        h.changed();
                    }
                }
                "caret" => {
                    let mut n = v.split(' ').filter_map(|n| n.parse::<usize>().ok());
                    if let (Some(node), Some(a), Some(b)) = (n.next(), n.next(), n.next()) {
                        h.out.caret = Some((NodeId(node), a, b));
                        h.env.caret = (a, b);
                    }
                }
                "define" if h.doc.custom_elements.len() < 10_000 => {
                    h.doc.custom_elements.insert(v.to_ascii_lowercase());
                    h.changed();
                }
                "activate" => {
                    if let Some(n) = num.filter(|n| *n >= 0.0) {
                        if h.out.activate.len() < 1000 {
                            h.out.activate.push(NodeId(n as usize));
                        }
                    }
                }
                "sent-by" => {
                    if let Some(n) = num.filter(|n| *n >= 0.0) {
                        if h.out.sent_by.len() < 1000 {
                            h.out.sent_by.push(NodeId(n as usize));
                        }
                    }
                }
                _ => {}
            }
            Ok(Value::Undefined)
        })
    });
}

/// One tab's scripting context.
pub struct PageScript {
    agent: Rc<Agent>,
    realm: u32,
    /// Everything the page logged, newest last (kept short).
    pub console: Vec<String>,
    /// Uncaught errors, newest last.
    pub errors: Vec<String>,
    /// When the page's scripts must be done, while the page loads.
    deadline: Option<Instant>,
    load_limit: Duration,
    event_limit: Duration,
    stopped: bool,
    /// Its scripts have run before.
    begun: bool,
    modules: Rc<Modules>,
    /// The page's modules still to run, in order, and those that scripts
    /// inserted, which run as they come: address and element.
    queue: VecDeque<(String, NodeId)>,
    loose: Vec<(String, NodeId)>,
    /// The page's own scripts and modules that wait for one that was written.
    kept: Option<(Vec<ScriptSource>, Vec<ModuleSource>)>,
    /// Inline modules seen so far.
    inline: usize,
    /// `DOMContentLoaded` and `load` wait for the page's modules.
    loading: bool,
    /// `load` also waits for the page's pictures; and it is their turn.
    hold: bool,
    held: bool,
    storage: RefCell<[StorageArea; 2]>,
    /// The lines of text looked at last.
    lines: carets::Kept,
    store: canvas::Store,
    /// Whose the `blob:` addresses are that it makes.
    objects: u64,
}

impl Drop for PageScript {
    fn drop(&mut self) {
        coggg_engine::objects::forget(self.objects);
        self.agent.move_out(self.realm);
    }
}

impl Default for PageScript {
    fn default() -> Self {
        Self::new()
    }
}

/// The limit in seconds that `COGGG_SCRIPT_SECONDS` asks for: heavy
/// programs, such as a whole Python, need more than an ordinary page.
fn patience() -> Option<Duration> {
    static ASKED: std::sync::OnceLock<Option<Duration>> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| {
        let v = std::env::var("COGGG_SCRIPT_SECONDS").ok()?;
        let v = v.trim().parse::<f64>().ok().filter(|v| *v > 0.0)?;
        Some(Duration::from_secs_f64(v.min(3600.0)))
    })
}

impl PageScript {
    pub fn new() -> PageScript {
        let mut vm = Vm::with_atoms(with_prelude(|p| p.atoms.clone()));
        let modules = match furnish(&mut vm) {
            Ok(m) => m,
            Err(e) => panic!("CoGgg's script prelude failed: {}", describe(&e, &mut vm)),
        };
        vm.temps.clear();
        PageScript::of(Rc::new(Agent::new(vm)), 0, modules)
    }

    /// The scripts of a page that may use the pages of `agent`, and they it.
    /// `vm` is the agent's memory, if it is in use: then the page is `loaded`
    /// already, and another wants to see it.
    pub fn beside(agent: &Rc<Agent>, vm: Option<&mut Vm>) -> Option<PageScript> {
        let loaded = vm.is_some();
        let mut own = None;
        let vm = match vm {
            Some(vm) => vm,
            None => &mut **own.insert(agent.vm.try_borrow_mut().ok()?),
        };
        if agent.dead.get() || vm.stopped.is_some() {
            return None;
        }
        let realm = vm.new_realm();
        let mark = vm.temps.len();
        let modules = vm.in_realm(realm, |vm| {
            let m = furnish(vm)?;
            if loaded {
                call_global(vm, "__coggg_already", &[])?;
            }
            Ok::<_, Halt>(m)
        });
        vm.temps.truncate(mark);
        drop(own);
        Some(PageScript::of(agent.clone(), realm, modules.ok()?))
    }

    pub fn agent(&self) -> &Rc<Agent> {
        &self.agent
    }

    /// The window its page is in.
    pub fn move_in(&self, window: u64) {
        self.agent.move_in(window, self.realm);
    }

    fn of(agent: Rc<Agent>, realm: u32, modules: Rc<Modules>) -> PageScript {
        PageScript {
            agent,
            realm,
            console: Vec::new(),
            errors: Vec::new(),
            deadline: None,
            load_limit: patience().unwrap_or(LOAD_TIME_LIMIT),
            event_limit: patience().unwrap_or(EVENT_TIME_LIMIT),
            stopped: false,
            begun: false,
            modules,
            queue: VecDeque::new(),
            kept: None,
            loose: Vec::new(),
            inline: 0,
            loading: false,
            hold: false,
            held: false,
            storage: Default::default(),
            store: Default::default(),
            lines: Default::default(),
            objects: unique(),
        }
    }

    /// The site's `localStorage` and `sessionStorage`.
    pub fn set_storage(&self, areas: [StorageArea; 2]) {
        *self.storage.borrow_mut() = areas;
    }

    /// Use other time limits (tests).
    pub fn set_time_limits(&mut self, load: Duration, event: Duration) {
        self.load_limit = load;
        self.event_limit = event;
    }

    /// The scripts ran past their time limit and were stopped. Nothing of
    /// this page's runs any more.
    pub fn stopped(&self) -> bool {
        self.stopped || self.agent.dead.get()
    }

    /// Lend `doc` to the context, run `f`, then any inline scripts it
    /// inserted and the promise jobs, and take `doc` back.
    ///
    /// Runs on a stack of its own size on every system, with a limit well
    /// before its end, so deep recursion is an error and not a crash.
    fn enter(
        &mut self,
        doc: &mut Document,
        env: Env,
        f: impl FnOnce(&mut Vm) -> Res<Value>,
    ) -> (Option<Value>, Outcome) {
        stacker::grow(SCRIPT_STACK, || {
            let before = stack::set_room(SCRIPT_STACK - STACK_RESERVE);
            let r = self.enter_on_stack(doc, env, f);
            stack::restore(before);
            r
        })
    }

    fn enter_on_stack(
        &mut self,
        doc: &mut Document,
        env: Env,
        f: impl FnOnce(&mut Vm) -> Res<Value>,
    ) -> (Option<Value>, Outcome) {
        let agent = self.agent.clone();
        let Ok(mut vm) = agent.vm.try_borrow_mut() else {
            return (None, Outcome::default());
        };
        if agent.busy.replace(true) {
            // The scripts before didn't come to an end.
            agent.dead.set(true);
        }
        if self.stopped() {
            return (None, Outcome::default());
        }
        let vm = &mut *vm;
        agent.tidy(vm);
        *agent.near.borrow_mut() = env.near.clone();
        let until = self
            .deadline
            .unwrap_or_else(|| Instant::now() + self.event_limit);
        vm.limits.until = Some(until);
        vm.limits.more = MORE
            .get()
            .copied()
            .map(|more| Rc::new(move || more(until)) as _);
        vm.limits.wasm = WASM_TIME;
        vm.limits.memory = Some((allocated, allocated() + MEMORY.load(Ordering::Relaxed)));
        let no_eval = doc.guard.as_ref().is_some_and(|g| !g.eval());
        let host = self.at_work(std::mem::take(doc), env);
        agent.turn.set(agent.turn.get() + 1);
        agent::begin(Some(&agent), self.realm, host);
        let first = !std::mem::replace(&mut self.begun, true);
        let (value, mut errors) = vm.in_realm(self.realm, |vm| {
            run_to_the_end(vm, |vm| {
                if first {
                    call_global(vm, "__coggg_here", &[Value::from(!no_eval)])?;
                }
                f(vm)
            })
        });
        // What is marked may have moved along with the page.
        if vm.stopped.is_none() {
            let told = vm.in_realm(self.realm, |vm| {
                call_global(vm, "__coggg_marked", &[]).map_err(|e| describe(&e, vm))
            });
            errors.extend(told.err());
        }
        vm.temps.clear();
        vm.limits.until = None;
        vm.limits.more = None;
        vm.limits.memory = None;
        if vm.stopped.is_some() {
            self.stopped = true;
            errors.retain(|e| e != STOPPED);
            errors.push(STOPPED.into());
        }
        let mut hosts = agent::end();
        let host = hosts.remove(0).1;
        agent::give_back(&agent, vm, hosts);
        let (own, out) = vm.in_realm(self.realm, |vm| self.done(vm, host, errors));
        *doc = own;
        *agent.near.borrow_mut() = None;
        if self.stopped() {
            // Nothing of the page runs again: give its memory back.
            agent.dead.set(true);
            *vm = Vm::new();
        }
        agent.busy.set(false);
        (value, out)
    }

    /// The page as its scripts have it while they run.
    pub(crate) fn at_work(&mut self, doc: Document, env: Env) -> Host {
        let until = self
            .deadline
            .unwrap_or_else(|| Instant::now() + self.event_limit);
        // Scripts that may go on when their time is up may measure then, too.
        let left = until.saturating_duration_since(Instant::now());
        let left = left.max(MORE.get().map_or(Duration::ZERO, |_| self.event_limit));
        let (new_rules, stale) = (env.new_rules, env.restyle_due);
        Host {
            owner: None,
            page: self.agent.page_of(self.realm),
            here: true,
            owns: true,
            doc,
            env,
            begun: Instant::now(),
            out: Outcome::default(),
            pending_inline: VecDeque::new(),
            current: None,
            pending_modules: Vec::new(),
            new_rules,
            stale,
            version: unique(),
            probe: None,
            storage: self.storage.borrow().clone(),
            store: std::mem::take(&mut self.store),
            objects: self.objects,
            lines: std::mem::take(&mut self.lines),
            measuring: (Duration::ZERO, left / 5),
        }
    }

    /// Scripts are done with the page: what they did with it.
    pub(crate) fn done(
        &mut self,
        vm: &mut Vm,
        mut host: Host,
        mut errors: Vec<String>,
    ) -> (Document, Outcome) {
        let mut doc = std::mem::take(&mut host.doc);
        self.store = std::mem::take(&mut host.store);
        self.lines = std::mem::take(&mut host.lines);
        host.out.painted |= self.store.show_all();
        if host.out.mutated && doc.limit_depth(MAX_SCRIPT_TREE_DEPTH) {
            errors.push(
                "The page built elements nested too deeply; the innermost are not shown".into(),
            );
        }
        host.out.errors.extend(errors);
        host.out.new_rules |= host.new_rules;
        host.out.laid_out = host.env.laid_out;
        if !self.stopped() && vm.stopped.is_none() {
            for m in std::mem::take(&mut host.pending_modules) {
                match self.add_module(vm, &m) {
                    Ok(a) => self.loose.push((a, m.node)),
                    Err(e) => host.out.errors.push(e),
                }
            }
            host.out.load_modules.extend(self.modules.take_wanted());
        }
        self.console.extend(host.out.console.iter().cloned());
        self.errors.extend(host.out.errors.iter().cloned());
        let keep = |v: &mut Vec<String>| {
            if v.len() > 500 {
                v.drain(..v.len() - 500);
            }
        };
        keep(&mut self.console);
        keep(&mut self.errors);
        (doc, host.out)
    }

    /// Something with the memory between the runs of scripts.
    fn with_vm<R>(&mut self, f: impl FnOnce(&mut PageScript, &mut Vm) -> R) -> Option<R> {
        let agent = self.agent.clone();
        let mut vm = agent.vm.try_borrow_mut().ok()?;
        if self.stopped() {
            return None;
        }
        let realm = self.realm;
        Some(vm.in_realm(realm, |vm| f(self, vm)))
    }

    /// Run the page's scripts in document order, then fire
    /// `DOMContentLoaded` and `load`.
    pub fn run(&mut self, doc: &mut Document, env: Env, scripts: &[ScriptSource]) -> Outcome {
        let modules = PageModules {
            base: env.url.clone(),
            ..Default::default()
        };
        self.run_page(doc, env, scripts, &modules)
    }

    /// Run the page's scripts in document order, then its modules once their
    /// files are here, then fire `DOMContentLoaded` and `load`.
    pub fn run_page(
        &mut self,
        doc: &mut Document,
        env: Env,
        scripts: &[ScriptSource],
        modules: &PageModules,
    ) -> Outcome {
        self.deadline = Some(Instant::now() + self.load_limit);
        self.modules.set_base(&modules.base);
        self.loading = true;
        let mut total = Outcome::default();
        if let Some(map) = &modules.import_map {
            let mut lines = String::new();
            let (_, out) = self.enter(doc, env.clone(), |vm| {
                let v = call_global(vm, "__coggg_importMap", &[s(map)])?;
                lines = vm.to_str(&v)?.to_rust();
                Ok(v)
            });
            total.merge(out);
            self.modules.set_import_map(&lines);
        }
        if doc.filmed {
            let films = |vm: &mut Vm| call_global(vm, "__coggg_films", &[]);
            total.merge(self.enter(doc, env.clone(), films).1);
        }
        total.merge(self.run_own(doc, env, scripts, &modules.list));
        self.deadline = None;
        total
    }

    /// Run scripts of the page itself, and then its modules. Where one of
    /// them writes a script that is in a file (`document.write`), those that
    /// follow wait for that: see [`PageScript::go_on`].
    fn run_own(
        &mut self,
        doc: &mut Document,
        env: Env,
        scripts: &[ScriptSource],
        modules: &[ModuleSource],
    ) -> Outcome {
        let (done, mut total) = self.run_all(doc, env.clone(), scripts);
        if total.navigate.is_some() {
            return total;
        }
        if let Some(rest) = scripts.get(done..).filter(|r| !r.is_empty()) {
            self.kept = Some((rest.to_vec(), modules.to_vec()));
            return total;
        }
        for m in modules {
            let added = self.with_vm(|s, vm| s.add_module(vm, m));
            match added.unwrap_or(Err(STOPPED.into())) {
                Ok(a) => self.queue.push_back((a, m.node)),
                Err(e) => total.errors.push(e),
            }
        }
        total.load_modules.extend(self.modules.take_wanted());
        total.merge(self.advance(doc, env));
        total
    }

    /// Run the scripts that waited for one that was written, if it has run.
    fn go_on(&mut self, doc: &mut Document, env: Env) -> Outcome {
        let kept = self.kept.is_some() && !self.keeps();
        let Some((scripts, modules)) = self.kept.take_if(|_| kept) else {
            return Outcome::default();
        };
        self.deadline = Some(Instant::now() + self.load_limit);
        let out = self.run_own(doc, env, &scripts, &modules);
        self.deadline = None;
        out
    }

    /// Whether a script that was written is still on its way.
    fn keeps(&mut self) -> bool {
        !self.stopped() && self.ask("__coggg_keeps", &[]).is_ok_and(|v| v.truthy())
    }

    /// Note a module of the page, and return the address it is known by.
    fn add_module(&mut self, vm: &mut Vm, m: &ModuleSource) -> Result<String, String> {
        if let Some(src) = &m.src {
            return self.modules.want_from_page(src);
        }
        self.inline += 1;
        let base = self.modules.base();
        let address = format!("{base}#coggg-inline-{}", self.inline);
        let modules = self.modules.clone();
        // Parsing needs the same room as running.
        stacker::grow(SCRIPT_STACK, || {
            let before = stack::set_room(SCRIPT_STACK - STACK_RESERVE);
            modules.arrived(&address, &base, &m.text, vm);
            stack::restore(before);
        });
        Ok(address)
    }

    /// Run the modules whose files are all here.
    fn advance(&mut self, doc: &mut Document, env: Env) -> Outcome {
        let mut total = Outcome::default();
        let waiting = self.with_vm(|_, vm| !vm.waiting_imports.is_empty());
        if waiting == Some(true) {
            let (_, out) = self.enter(doc, env.clone(), |vm| {
                vm.retry_imports()?;
                Ok(Value::Undefined)
            });
            total.merge(out);
        }
        for (address, node) in std::mem::take(&mut self.loose) {
            if !self.run_module(doc, &env, &address, node, &mut total) {
                self.loose.push((address, node));
            }
        }
        while let Some((address, node)) = self.queue.pop_front() {
            if !self.run_module(doc, &env, &address, node, &mut total) {
                self.queue.push_front((address, node));
                return total;
            }
            if total.navigate.is_some() {
                self.queue.clear();
                self.loading = false;
                return total;
            }
        }
        if self.kept.is_none() && std::mem::take(&mut self.loading) {
            let (_, out) = self.enter(doc, env.clone(), |vm| call_global(vm, "__coggg_ready", &[]));
            total.merge(out);
            self.held = self.hold;
            if !self.held && total.navigate.is_none() {
                let (_, out) = self.enter(doc, env, |vm| call_global(vm, "__coggg_loaded", &[]));
                total.merge(out);
            }
        }
        total
    }

    /// `load` waits until [`PageScript::files_done`]: some of the page's
    /// pictures are still on their way.
    pub fn hold_load(&mut self, on: bool) {
        self.hold = on;
    }

    /// Whether only pictures are missing for `load`.
    pub fn waits_for_files(&self) -> bool {
        self.held && !self.stopped()
    }

    /// All of the page's pictures are here, or won't come.
    pub fn files_done(&mut self, doc: &mut Document, env: Env) -> Outcome {
        self.hold = false;
        if !std::mem::take(&mut self.held) {
            return Outcome::default();
        }
        self.enter(doc, env, |vm| call_global(vm, "__coggg_loaded", &[]))
            .1
    }

    /// Run a module if everything it needs is here. Returns whether it is
    /// done with, for better or worse.
    fn run_module(
        &mut self,
        doc: &mut Document,
        env: &Env,
        address: &str,
        node: NodeId,
        total: &mut Outcome,
    ) -> bool {
        match self.modules.progress(address) {
            Progress::Waiting => return false,
            Progress::Failed(e) => {
                self.errors.push(e.clone());
                total.errors.push(e);
                total.modules_done.push((node, false));
                return true;
            }
            Progress::Ready => {}
        }
        let Some(module) = self.modules.get(address) else {
            return true;
        };
        let (v, out) = self.enter(doc, env.clone(), |vm| {
            let done = vm.run_module(module)?;
            vm.guard(done);
            vm.run_jobs()?;
            match vm.promise_state(done) {
                Some((State::Rejected, e)) => {
                    vm.take_unhandled();
                    Err(Halt::Throw(e))
                }
                _ => Ok(Value::Undefined),
            }
        });
        total.merge(out);
        total.modules_done.push((node, v.is_some()));
        true
    }

    /// A module file from [`Outcome::load_modules`] arrived: the address it
    /// was found at, and its text; or why it didn't.
    pub fn module_arrived(
        &mut self,
        doc: &mut Document,
        env: Env,
        address: &str,
        file: Result<(String, String), String>,
    ) -> Outcome {
        if self.stopped() {
            return Outcome::default();
        }
        self.deadline = Some(Instant::now() + self.load_limit);
        match file {
            Err(e) => self.modules.failed(address, &e),
            Ok((found_at, text)) => {
                self.with_vm(|s, vm| {
                    stacker::grow(SCRIPT_STACK, || {
                        let before = stack::set_room(SCRIPT_STACK - STACK_RESERVE);
                        s.modules.arrived(address, &found_at, &text, vm);
                        stack::restore(before);
                    })
                });
            }
        }
        let mut total = Outcome {
            load_modules: self.modules.take_wanted(),
            ..Default::default()
        };
        total.merge(self.advance(doc, env));
        self.deadline = None;
        total
    }

    fn run_script(&mut self, doc: &mut Document, env: Env, sc: &ScriptSource) -> Outcome {
        let current = |vm: &mut Vm, node| {
            host(vm, |h| {
                h.current = node;
                Ok(())
            })
        };
        let run = |vm: &mut Vm| {
            current(vm, sc.node)?;
            // What it imports counts from its own address.
            let r = vm.run_script(&sc.text, sc.url.as_deref().unwrap_or(""));
            // Nobody but us has the value, or the error, by now.
            let (Ok(v) | Err(Halt::Throw(v))) = &r else {
                return r;
            };
            let held = vm.hold(v.clone());
            let done = call_global(vm, "__coggg_scriptDone", &[]);
            vm.release(held);
            done?;
            current(vm, None)?;
            r
        };
        self.enter(doc, env, run).1
    }

    /// Whether the page's modules are still arriving.
    pub fn waits_for_modules(&self) -> bool {
        self.loading && !self.stopped()
    }

    /// How many of them have run, and what came of it.
    fn run_all(
        &mut self,
        doc: &mut Document,
        env: Env,
        scripts: &[ScriptSource],
    ) -> (usize, Outcome) {
        let mut total = Outcome::default();
        let mut env = env;
        for (i, sc) in scripts.iter().enumerate() {
            let out = self.run_script(doc, env.clone(), sc);
            if let Some(m) = out.moves.last() {
                env.url = m.url.clone();
                env.history_state = m.state.clone();
            }
            let mut out = out;
            if let Some(u) = &sc.url {
                for e in out.errors.iter_mut() {
                    *e = format!("{u}: {e}");
                }
            }
            total.merge(out);
            if total.navigate.is_some() || self.keeps() {
                return (i + 1, total);
            }
        }
        (scripts.len(), total)
    }

    /// Run more scripts later (ones the page inserted with `src`).
    pub fn run_more(&mut self, doc: &mut Document, env: Env, scripts: &[ScriptSource]) -> Outcome {
        let mut total = Outcome::default();
        for sc in scripts {
            let out = self.run_script(doc, env.clone(), sc);
            total.merge(out);
        }
        total
    }

    /// Dispatch a DOM event at `target` (bubbling through its ancestors
    /// to `document` and `window`). `default_prevented` in the result says
    /// whether the shell should skip the default action.
    pub fn dispatch(
        &mut self,
        doc: &mut Document,
        env: Env,
        target: NodeId,
        kind: &str,
        init: &EventInit,
    ) -> Outcome {
        let args = [
            Value::from(target.0 as f64),
            s(kind),
            s(&init.key),
            Value::from(init.client_x as f64),
            Value::from(init.client_y as f64),
            Value::from(init.mods()),
            Value::from(init.button as f64),
            Value::from(init.buttons as f64),
            Value::from(init.delta.0 as f64),
            Value::from(init.delta.1 as f64),
            s(&init.code),
            Value::from(init.repeat),
            Value::from(init.detail as f64),
        ];
        let after = self.kept.is_some().then(|| env.clone());
        let (v, mut out) = self.enter(doc, env, |vm| call_global(vm, "__coggg_dispatch", &args));
        if let Some(env) = after {
            out.merge(self.go_on(doc, env));
        }
        if v.is_some_and(|v| v.truthy()) {
            out.default_prevented = true;
        }
        out
    }

    /// The mouse moved, and is over `target` now.
    pub fn pointer(
        &mut self,
        doc: &mut Document,
        env: Env,
        target: Option<NodeId>,
        init: &EventInit,
    ) -> Outcome {
        let args = [
            Value::from(target.map_or(-1.0, |t| t.0 as f64)),
            Value::from(init.client_x as f64),
            Value::from(init.client_y as f64),
            Value::from(init.mods()),
            Value::from(init.buttons as f64),
            Value::from(init.delta.0 as f64),
            Value::from(init.delta.1 as f64),
        ];
        self.enter(doc, env, |vm| call_global(vm, "__coggg_pointer", &args))
            .1
    }

    /// Whether anything in the page waits for one of these kinds of events
    /// (with spaces between them).
    pub fn wants(&mut self, doc: &mut Document, env: Env, kinds: &str) -> bool {
        if self.stopped() {
            return false;
        }
        let kinds = [s(kinds)];
        let (v, _) = self.enter(doc, env, |vm| call_global(vm, "__coggg_wants", &kinds));
        v.is_some_and(|v| v.truthy())
    }

    /// Run timers that are due at `env.now_ms`.
    pub fn run_timers(&mut self, doc: &mut Document, env: Env) -> Outcome {
        let now = Value::from(env.now_ms);
        self.enter(doc, env, |vm| call_global(vm, "__coggg_runTimers", &[now]))
            .1
    }

    /// What the page's scripts want the next frame for. One that is `away`
    /// isn't drawn.
    pub fn frame_wish(&mut self, away: bool) -> FrameWish {
        let v = match self.stopped() {
            true => None,
            false => self.ask("__coggg_wantsFrame", &[]).ok(),
        };
        let v = v.and_then(|v| v.num()).unwrap_or(0.0) as u8;
        FrameWish {
            next: v & if away { 2 } else { 3 } != 0,
            motion: v & 4 != 0,
            rounds: v & 8 != 0,
        }
    }

    /// The page is shown now, or isn't any more.
    pub fn shown(&mut self, doc: &mut Document, env: Env) -> Outcome {
        self.enter(doc, env, |vm| call_global(vm, "__coggg_away", &[]))
            .1
    }

    /// The page is about to be drawn: animations go on, and
    /// `requestAnimationFrame` has its turn. `doc.motion` has the time.
    pub fn frame(&mut self, doc: &mut Document, env: Env) -> Outcome {
        let (now, notes) = {
            let mut m = doc.motion.lock();
            (m.now, m.take_notices())
        };
        self.enter(doc, env, |vm| {
            let notes = motion::notes(vm, &notes);
            vm.keep(&notes);
            call_global(vm, "__coggg_frame", &[Value::from(now), notes])
        })
        .1
    }

    /// Hand a page what arrived for one of its network requests.
    pub fn fetch_parts(
        &mut self,
        doc: &mut Document,
        env: Env,
        id: u64,
        parts: &[FetchPart],
    ) -> Outcome {
        self.enter(doc, env, |vm| {
            let id = Value::from(id as f64);
            for p in parts {
                let args: Vec<Value> = match p {
                    FetchPart::Head(r) => {
                        let flat = r.headers.iter().flat_map(|(k, v)| [s(k), s(v)]);
                        let flat = flat.collect();
                        let headers = array(vm, flat);
                        vec![
                            id.clone(),
                            s("head"),
                            Value::from(r.status as f64),
                            s(&r.status_text),
                            s(&r.url),
                            s(&r.content_type),
                            headers,
                            s(&r.kind),
                            Value::from(r.redirected),
                        ]
                    }
                    FetchPart::Body(b) => {
                        let b = vm.bytes_value(b)?;
                        vm.keep(&b);
                        vec![id.clone(), s("body"), b]
                    }
                    FetchPart::End => vec![id.clone(), s("end")],
                    FetchPart::Failed(e) => vec![id.clone(), s("failed"), s(e)],
                };
                call_global(vm, "__coggg_fetchPart", &args)?;
            }
            Ok(Value::Undefined)
        })
        .1
    }

    /// Make this a worker, whose scripts have no page. It may work for as
    /// long as it wants, until `cancel` is set.
    pub fn become_worker(
        &mut self,
        env: Env,
        kind: &str,
        name: &str,
        cancel: Arc<AtomicBool>,
    ) -> Outcome {
        const LONG: Duration = Duration::from_secs(1 << 30);
        self.set_time_limits(LONG, LONG);
        self.with_vm(|_, vm| vm.limits.cancel = Some(cancel));
        let args = [s(kind), s(name)];
        let mut doc = Document::new();
        self.enter(&mut doc, env, |vm| call_global(vm, "__coggg_worker", &args))
            .1
    }

    /// Something happened in the background: see [`Ask`].
    pub fn news(
        &mut self,
        doc: &mut Document,
        env: Env,
        id: u64,
        kind: &str,
        values: &[Datum],
    ) -> Outcome {
        self.enter(doc, env, |vm| {
            let mut args = vec![Value::from(id as f64), s(kind)];
            for v in values {
                let v = keys::value(vm, v)?;
                vm.keep(&v);
                args.push(v);
            }
            call_global(vm, "__coggg_news", &args)
        })
        .1
    }

    /// The user does something with the controls of a film.
    /// The element that fills the screen no longer does: Escape, or the
    /// window left the full screen.
    pub fn leave_fullscreen(&mut self, doc: &mut Document, env: Env) -> Outcome {
        self.enter(doc, env, |vm| call_global(vm, "__coggg_unfull", &[]))
            .1
    }

    pub fn film(
        &mut self,
        doc: &mut Document,
        env: Env,
        node: NodeId,
        what: &str,
        value: f64,
    ) -> Outcome {
        self.enter(doc, env, |vm| {
            let args = [Value::from(node.0 as f64), s(what), Value::from(value)];
            call_global(vm, "__coggg_film", &args)
        })
        .1
    }

    /// Ask the prelude something without lending it the page.
    fn ask(&mut self, name: &str, args: &[Value]) -> Res<Value> {
        let r = self.with_vm(|s, vm| {
            vm.limits.until = Some(Instant::now() + s.event_limit);
            let v = call_global(vm, name, args);
            vm.limits.until = None;
            vm.temps.clear();
            s.stopped |= vm.stopped.is_some();
            v
        });
        r.unwrap_or(Err(Halt::Stop))
    }

    /// When the next timer is due (page milliseconds), if any.
    pub fn next_timer(&mut self) -> Option<f64> {
        if self.stopped() {
            return None;
        }
        // A page could replace this function with a slow one.
        let v = self.ask("__coggg_nextTimer", &[]);
        let v = v.ok()?;
        let n = v.num()?;
        (n >= 0.0).then_some(n)
    }

    /// Whether there is more to do at once, not at a time.
    pub fn busy(&mut self) -> bool {
        !self.stopped() && self.ask("__coggg_busy", &[]).is_ok_and(|v| v.truthy())
    }

    /// Whether the page wants to know when the window scrolls (`scroll`)
    /// or changes size (`resize`).
    pub fn window_listens(&mut self, doc: &mut Document, env: Env, kind: &str) -> bool {
        if self.stopped() {
            return false;
        }
        let (v, _) = self.enter(doc, env, |vm| {
            call_global(vm, "__coggg_windowListens", &[s(kind)])
        });
        v.is_some_and(|v| v.truthy())
    }

    /// Boxes in the page were scrolled.
    pub fn scrolled(&mut self, doc: &mut Document, env: Env, boxes: &[NodeId]) -> Outcome {
        self.enter(doc, env, |vm| {
            let ids = boxes.iter().map(|n| Value::from(n.0 as f64)).collect();
            let ids = array(vm, ids);
            vm.keep(&ids);
            call_global(vm, "__coggg_scrolled", &[ids])
        })
        .1
    }

    /// Dispatch `scroll` or `resize` to the window.
    pub fn window_event(&mut self, doc: &mut Document, env: Env, kind: &str) -> Outcome {
        self.enter(doc, env, |vm| {
            call_global(vm, "__coggg_windowEvent", &[s(kind)])
        })
        .1
    }

    /// The address changed within the page: a link to `#…`, Back or Forward.
    /// `env` has the new address and state.
    pub fn moved(&mut self, doc: &mut Document, env: Env, from: &str) -> Outcome {
        self.enter(doc, env, |vm| call_global(vm, "__coggg_moved", &[s(from)]))
            .1
    }

    /// Dialogs and popovers opened or closed.
    pub fn opened(&mut self, doc: &mut Document, env: Env, changes: &[Change]) -> Outcome {
        self.enter(doc, env, |vm| {
            let list = changes_array(vm, changes);
            call_global(vm, "__coggg_opened", &[list])
        })
        .1
    }

    /// Whether `node` itself has a listener or handler for `kind`.
    pub fn listens(&mut self, doc: &mut Document, env: Env, node: NodeId, kind: &str) -> bool {
        if self.stopped() {
            return false;
        }
        let args = [Value::from(node.0 as f64), s(kind)];
        let (v, _) = self.enter(doc, env, |vm| call_global(vm, "__coggg_listens", &args));
        v.is_some_and(|v| v.truthy())
    }

    /// Whether the page registered any listener or inline handler for
    /// `kind` (so the shell can skip dispatching when nobody listens).
    pub fn has_listeners(&mut self) -> bool {
        self.ask("__coggg_hasListeners", &[])
            .map(|v| v.truthy())
            .unwrap_or(true)
    }

    /// Evaluate an expression against the page (for tests and the
    /// headless `--eval` option). Returns its value as text.
    pub fn eval(&mut self, doc: &mut Document, env: Env, code: &str) -> (String, Outcome) {
        let (v, out) = self.enter(doc, env, |vm| vm.run_script(code, ""));
        let text = match v {
            Some(v) => {
                let s = self.with_vm(|_, vm| vm.to_str(&v).map(|s| s.to_rust()));
                s.and_then(|s| s.ok()).unwrap_or_default()
            }
            None => out.errors.last().cloned().unwrap_or_default(),
        };
        (text, out)
    }
}

fn call_global(vm: &mut Vm, name: &str, args: &[Value]) -> Res<Value> {
    let k = vm.atom(name);
    let f = vm.get(vm.global, k)?;
    if !vm.callable(&f) {
        return vm.type_error("prelude function missing");
    }
    vm.call(&f, &Value::Undefined, args)
}

/// The first line of an error.
fn describe(e: &Halt, vm: &mut Vm) -> String {
    let text = match e {
        Halt::Stop => STOPPED.to_string(),
        Halt::Throw(v) => vm.error_text(v),
    };
    let line = text.lines().next().unwrap_or("");
    line.chars().take(500).collect()
}

/// Everything a page's scripts find at the start, in the realm that runs.
fn furnish(vm: &mut Vm) -> Res<Rc<Modules>> {
    let modules: Rc<Modules> = Rc::default();
    vm.set_host(Box::new(PageHost(modules.clone())));
    register_natives(vm);
    let parts = with_prelude(|p| p.parts.clone());
    for part in &parts {
        vm.run_read(part)?;
    }
    Ok(modules)
}

/// The prelude as this thread has read it, for all scripts that begin here.
struct Prelude {
    /// The names it uses, by the numbers the parts know them by.
    atoms: coggg_js::string::Atoms,
    parts: Vec<Rc<ReadScript>>,
}

fn with_prelude<R>(f: impl FnOnce(&Prelude) -> R) -> R {
    thread_local! {
        static READ: std::cell::OnceCell<Prelude> = const { std::cell::OnceCell::new() };
    }
    READ.with(|r| {
        f(r.get_or_init(|| {
            let mut vm = Vm::new();
            let mut parts = Vec::new();
            for text in PARTS.iter().chain([&PRELUDE]) {
                match vm.read_script(text, PRELUDE_NAME) {
                    Ok(p) => parts.push(Rc::new(p)),
                    Err(e) => panic!("CoGgg's script prelude is wrong: {}", describe(&e, &mut vm)),
                }
            }
            Prelude {
                atoms: vm.heap.atoms.clone(),
                parts,
            }
        }))
    })
}

/// Run `f`, and then all that promises have left to do.
fn run_to_the_end(
    vm: &mut Vm,
    f: impl FnOnce(&mut Vm) -> Res<Value>,
) -> (Option<Value>, Vec<String>) {
    let mut errors = Vec::new();
    let value = match f(vm) {
        Ok(v) => Some(v),
        Err(e) => {
            let text = describe(&e, vm);
            let heard = match &e {
                Halt::Throw(v) => tell(vm, "__coggg_uncaught", std::slice::from_ref(v)),
                Halt::Stop => false,
            };
            if !heard {
                errors.push(text);
            }
            None
        }
    };
    let _ = vm.run_jobs();
    // Hearing of one can lead to the next, but not for ever.
    for _ in 0..10 {
        let all = vm.take_unhandled_promises();
        if all.is_empty() {
            break;
        }
        let held: Vec<_> = (all.iter())
            .flat_map(|(p, v)| [vm.hold(Value::Obj(*p)), vm.hold(v.clone())])
            .collect();
        for (p, v) in all {
            let text = describe(&Halt::Throw(v.clone()), vm);
            if !tell(vm, "__coggg_unhandled", &[Value::Obj(p), v]) {
                errors.push(text);
            }
        }
        for h in held {
            vm.release(h);
        }
        let _ = vm.run_jobs();
    }
    (value, errors)
}

/// Tell the page's scripts of an error of theirs: whether they say that it
/// needn't be noted.
fn tell(vm: &mut Vm, name: &str, args: &[Value]) -> bool {
    if vm.stopped.is_some() {
        return false;
    }
    args.iter().for_each(|a| vm.keep(a));
    call_global(vm, name, args).is_ok_and(|v| v.truthy())
}

/// Every classic `<script>` of a document in order: inline text, or the
/// `src` to fetch. Marks them as run.
pub fn collect_scripts(doc: &mut Document) -> Vec<(NodeId, Option<String>, String)> {
    let mut out = Vec::new();
    for n in doc.descendants(doc.root()) {
        let Some(el) = doc.element(n) else { continue };
        if el.tag != "script" || doc.scripts_run.contains(&n) {
            continue;
        }
        if !runnable_type(el.attr("type")) || el.attr("nomodule").is_some() {
            continue;
        }
        let src = el
            .attr("src")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let text = if src.is_some() {
            String::new()
        } else {
            doc.text_content(n)
        };
        out.push((n, src, text));
    }
    for (n, _, _) in &out {
        doc.scripts_run.insert(*n);
    }
    out
}
