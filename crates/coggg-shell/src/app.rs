//! Browser window state, input handling and drawing, independent of the
//! windowing library so it can be driven headlessly in tests.

pub mod access;
pub mod agent;
pub mod asking;
mod background;
mod beside;
mod editing;
mod extensions;
mod family;
pub mod films;
mod forms;
mod frames;
mod full;
pub(crate) mod guests;
mod keep;
pub mod menu;
pub mod omnibox;
mod paint;
mod printing;
mod remote;
mod room_extensions;
pub mod room_mode;
mod scripting;
pub(crate) mod theme;
pub mod uploads;
mod view;
pub use scripting::{ScriptFetchJob, ScriptFile, ScriptJob, ScriptJobKind};
pub use view::HostCommand;

use crate::canvas::{rgb, rgba, Canvas};
use crate::clipboard::{Clipboard, SharedClipboard};
use crate::mail::Seat;
use crate::panel::{self, PLine, Row};
use crate::textfield::TextField;
use coggg_browser::clients::Behalf;
use coggg_browser::framed::Framed;
use coggg_browser::referrer::Asker;
use coggg_browser::{
    bundled::DEMO_URL, profile, Fetcher, FontRequest, ImageRequest, NavRequest, Navigation, Page,
    PostData,
};
use coggg_engine::find::{find_text, TextMatch};
use coggg_engine::image::ImageStatus;
use coggg_engine::inspect::{BoxInfo, Explanation};
use coggg_engine::style::Property;
use coggg_engine::textmap::{TextOf, TextPos};
use coggg_engine::webfont::FontData;
use coggg_engine::{FontSet, FontSpec, NodeId, Paint, Rect, Rendering, TextMeasurer};
use frames::Whose;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};
use url::Url;

pub const TOOLBAR_H: f32 = 48.0;
/// Height of the tab strip under the toolbar, shown with two or more tabs.
pub const TABSTRIP_H: f32 = 34.0;
/// The page a new tab opens.
pub const NEW_TAB_URL: &str = "coggg://newtab";
/// Most recently closed tabs kept for Reopen Closed Tab.
const MAX_CLOSED_TABS: usize = 20;
/// The floating status pill's height (5.3: there is no status line).
pub const STATUS_H: f32 = 26.0;
pub const SCROLLBAR_W: f32 = 12.0;
const PANEL_W: f32 = 420.0;
const PANEL_HEADER_H: f32 = 36.0;
const SCROLL_STEP: f32 = 48.0;
const DOUBLE_CLICK: Duration = Duration::from_millis(450);
const FIELD_FONT: FontSpec = FontSpec {
    size: 14.0,
    bold: false,
    mono: false,
    italic: false,
    serif: false,
    ..FontSpec::PLAIN
};

/// How wide the microphone's button is.
const MIC_W: f32 = 98.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Back,
    Forward,
    Reload,
    Inspect,
    /// The star: bookmark the page (or remove the bookmark).
    Bookmark,
    /// Open a new tab.
    NewTab,
    /// The main menu.
    Menu,
    /// Of an extension, counted from the right.
    Extension(u8),
    /// A page hears the microphone (5.1): stops it.
    Microphone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Char(String),
    Enter,
    Escape,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Space,
    F5,
    F6,
    F11,
    F12,
    Tab,
    Other,
}

/// A key as `KeyboardEvent.key` names it; `place` helps with those CoGgg
/// itself doesn't use. Empty for what pages aren't told about.
fn key_name(key: &Key, place: &str) -> String {
    match key {
        Key::Char(c) => return c.clone(),
        Key::Enter => "Enter",
        Key::Escape => "Escape",
        Key::Backspace => "Backspace",
        Key::Delete => "Delete",
        Key::Left => "ArrowLeft",
        Key::Right => "ArrowRight",
        Key::Up => "ArrowUp",
        Key::Down => "ArrowDown",
        Key::Home => "Home",
        Key::End => "End",
        Key::PageUp => "PageUp",
        Key::PageDown => "PageDown",
        Key::Space => " ",
        Key::Tab => "Tab",
        Key::F6 => "F6",
        Key::Other => match place {
            "ShiftLeft" | "ShiftRight" => "Shift",
            "ControlLeft" | "ControlRight" => "Control",
            "AltLeft" | "AltRight" => "Alt",
            "MetaLeft" | "MetaRight" => "Meta",
            "Insert" | "F1" | "F2" | "F3" | "F4" | "F6" | "F7" | "F8" | "F9" | "F10" => place,
            _ => "",
        },
        _ => "",
    }
    .into()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// Cmd on macOS (the Super/Windows key elsewhere).
    pub meta: bool,
}

impl Mods {
    /// The shortcut modifier: Cmd on macOS, Ctrl elsewhere. Both are
    /// accepted on every platform.
    pub fn primary(&self) -> bool {
        self.ctrl || self.meta
    }
    /// Word-wise movement: Option on macOS, Ctrl elsewhere.
    pub fn word(&self) -> bool {
        self.alt || self.ctrl
    }
}

/// Which text field has keyboard focus (at most one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Address,
    Find,
}

/// What an editing key did to a field.
enum Edit {
    Changed,
    Moved,
    Enter,
    Escape,
    Ignored,
}

/// A mouse press on the page that may become a click (follow a link) or a
/// drag (select text).
struct PagePress {
    start: (f32, f32),
    anchor: Option<TextPos>,
    link: Option<Result<Url, String>>,
    dragged: bool,
    /// Cmd/Ctrl was held: a link opens in a new background tab.
    new_tab: bool,
    /// The element pressed (the target of the `click` event).
    node: Option<NodeId>,
    /// The second press of a double click: it follows no link.
    double: bool,
    /// It was in this element, which is edited: the mouse marks there.
    edited: Option<NodeId>,
}

/// Mouse movement, in window pixels, before a press counts as a drag.
const DRAG_THRESHOLD: f32 = 4.0;

/// Find-in-page state: the query field and the matches in the current
/// layout, with the active one.
pub struct FindBar {
    pub field: TextField,
    pub matches: Vec<TextMatch>,
    pub current: Option<usize>,
    /// The page these matches belong to (see `BrowserApp::page_serial`).
    page_serial: u64,
}

impl FindBar {
    /// "3 of 12", "No matches", or nothing for an empty query.
    pub fn count_label(&self) -> String {
        if self.field.text.trim().is_empty() {
            String::new()
        } else if self.matches.is_empty() {
            "No matches".into()
        } else {
            format!(
                "{} of {}",
                self.current.map(|c| c + 1).unwrap_or(0),
                self.matches.len()
            )
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorKind {
    Default,
    Pointer,
    Text,
    /// Another the page asked for with `cursor`: its place in
    /// [`coggg_engine::style::visual::CURSORS`].
    Css(u8),
}

impl CursorKind {
    /// As a number, for what goes between processes.
    pub fn code(self) -> u8 {
        match self {
            CursorKind::Default => 0,
            CursorKind::Pointer => 1,
            CursorKind::Text => 2,
            CursorKind::Css(i) => 3u8.saturating_add(i),
        }
    }

    pub fn from_code(c: u8) -> CursorKind {
        match c {
            0 => CursorKind::Default,
            1 => CursorKind::Pointer,
            2 => CursorKind::Text,
            c => CursorKind::Css(c - 3),
        }
    }

    /// Its name in CSS.
    pub fn name(self) -> &'static str {
        use coggg_engine::style::visual::CURSORS;
        match self {
            CursorKind::Default => "default",
            CursorKind::Pointer => "pointer",
            CursorKind::Text => "text",
            CursorKind::Css(i) => CURSORS.get(i as usize).copied().unwrap_or("default"),
        }
    }

    /// What `cursor` says for a box, `None` for `auto`.
    fn of_style(st: &coggg_engine::style::ComputedStyle) -> Option<CursorKind> {
        let i = coggg_engine::style::visual::cursor_of(st)?;
        Some(match coggg_engine::style::visual::CURSORS[i] {
            "default" => CursorKind::Default,
            "pointer" => CursorKind::Pointer,
            "text" => CursorKind::Text,
            _ => CursorKind::Css(i as u8),
        })
    }
}

struct Loading {
    generation: u64,
    request: NavRequest,
    url: Url,
    /// Who asked for it.
    from: Option<Asker>,
    /// What there is of the page so far is shown (4.0), and where it was
    /// put then.
    shown: Option<(f32, f32)>,
}

/// A page load the host should run: its generation, address, whether it is
/// a Reload (which revalidates cached responses) and who asked for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchJob {
    pub generation: u64,
    pub url: Url,
    pub reload: bool,
    /// A form's body to POST.
    pub post: Option<PostData>,
    /// The page whose link, form or script asked for it; `None` when the
    /// user did.
    pub initiator: Option<Asker>,
    /// Set for a page in a frame.
    pub framed: Option<Arc<Framed>>,
    /// The page's text, when the page around it wrote it (`srcdoc`), and
    /// what its links go by.
    pub text: Option<Arc<str>>,
    pub base: Option<Url>,
    /// Then that page's policies count for it too.
    pub csp: Option<Arc<coggg_browser::csp::Csp>>,
}

impl FetchJob {
    /// How to fetch it (see [`coggg_browser::load_page_for`]).
    pub fn options(&self) -> coggg_browser::FetchOptions {
        coggg_browser::FetchOptions {
            reload: self.reload,
            post: self.post.clone(),
            initiator: self.initiator.clone(),
            first_party: self.framed.as_ref().and_then(|f| f.around.first().cloned()),
            framed: self.framed.clone(),
            text: self.text.clone(),
            base: self.base.clone(),
            csp: self.csp.clone(),
            ..Default::default()
        }
    }

    /// The same, for a host that can show the page while it is still
    /// arriving: `show` takes what there is of it, for
    /// [`BrowserApp::show_early`]. A page loaded again stays until the new
    /// one is here.
    pub fn options_with(
        &self,
        show: impl Fn(Page) + Send + Sync + 'static,
    ) -> coggg_browser::FetchOptions {
        let show = coggg_browser::net::ShowEarly(Arc::new(show));
        coggg_browser::FetchOptions {
            early: (!self.reload).then_some(show),
            ..self.options()
        }
    }
}

/// A page's images for the host to load: the page's generation, its
/// address (images are loaded for it, so third-party cookies are blocked)
/// and whether it was a Reload.
#[derive(Clone, Debug)]
pub struct ImageBatch {
    pub generation: u64,
    pub page_url: Url,
    pub reload: bool,
    pub jobs: Vec<ImageRequest>,
    pub behalf: Behalf,
}

/// A font to fetch for a page.
#[derive(Clone, Debug)]
pub struct FontJob {
    pub generation: u64,
    pub page_url: Url,
    pub request: FontRequest,
    pub behalf: Behalf,
}

impl FontJob {
    pub fn load(&self, fetcher: &Fetcher) -> Result<Arc<FontData>, String> {
        let fetcher = &fetcher.on_behalf(&self.behalf);
        coggg_browser::load_font(fetcher, &self.page_url, &self.request.url, false)
    }
}

/// Most times in a row pages may send the user on within a second of being
/// shown.
const MAX_QUICK_MOVES: u32 = 20;

/// Everything that belongs to one tab. The active tab's state lives in
/// [`BrowserApp`]'s own fields; the other tabs' state is kept here and
/// swapped in when they are selected.
/// Scrolling that can be seen.
struct Glide {
    from: f32,
    to: f32,
    /// Where it has got to.
    last: f32,
    begun: f64,
    time: f64,
}

struct TabState {
    /// Tells `sessionStorage` of one tab from another's.
    tab_id: u64,
    window: Rc<Seat>,
    family: Rc<family::Family>,
    frames: Vec<frames::Frame>,
    frame_focus: Option<NodeId>,
    touched_at: Option<Instant>,
    /// The site of the last page the user did something in: its pages may
    /// make a sound.
    touched_site: Option<String>,
    nav: Navigation,
    page: Option<Page>,
    rendering: Option<(f32, Rendering)>,
    address_text: String,
    scroll_y: f32,
    scroll_x: f32,
    selected: Option<NodeId>,
    explanation: Option<Explanation>,
    loading: Option<Loading>,
    pending_fetch: Option<FetchJob>,
    pending_images: Option<(u64, Vec<ImageRequest>, bool)>,
    pending_fonts: Vec<FontJob>,
    page_generation: u64,
    page_serial: u64,
    find: Option<FindBar>,
    scroll_memory: HashMap<(usize, String), (f32, f32)>,
    text_map: Option<TextOf>,
    page_selection: Option<(TextPos, TextPos)>,
    marks: editing::Marks,
    page_caret: Option<TextPos>,
    status_message: Option<String>,
    pending_fragment: Option<String>,
    script: Option<coggg_script::PageScript>,
    worlds: Vec<extensions::World>,
    script_jobs: Vec<ScriptJob>,
    script_fetches: Vec<ScriptFetchJob>,
    /// Those that are waiting or under way, and what stops them.
    script_running: Vec<(u64, Arc<AtomicBool>)>,
    script_clock: Instant,
    script_clock_offset: f64,
    /// When the page's animations last went on, on that clock.
    last_frame: f64,
    /// See [`BrowserApp::away`].
    away: bool,
    /// Pictures the page's scripts have been told about, by `src`; and
    /// whether there may be more to tell.
    told_images: HashMap<NodeId, String>,
    images_news: bool,
    /// What the page's scripts have running beside them.
    crew: Option<Rc<std::cell::RefCell<crate::crew::Crew>>>,
    script_navigations: u32,
    refresh: Option<(Instant, Url)>,
    shown_at: Instant,
    quick_moves: u32,
    /// Scroll position and view size the page's scripts last heard of.
    told: ((f32, f32), f32, f32),
    /// The page is on its way to a part of it.
    glide: Option<Glide>,
    control_focus: Option<forms::ControlFocus>,
    script_focus: Option<NodeId>,
    dropdown: Option<forms::Dropdown>,
    zoom: f32,
    remote: Option<crate::room::host::Remote>,
}

impl TabState {
    fn fresh(zoom: f32, window: Seat) -> TabState {
        TabState {
            zoom,
            tab_id: next_tab_id(),
            window: Rc::new(window),
            family: Default::default(),
            frames: Vec::new(),
            frame_focus: None,
            touched_at: None,
            touched_site: None,
            nav: Navigation::default(),
            page: None,
            rendering: None,
            address_text: String::new(),
            scroll_y: 0.0,
            scroll_x: 0.0,
            selected: None,
            explanation: None,
            loading: None,
            pending_fetch: None,
            pending_images: None,
            pending_fonts: Vec::new(),
            page_generation: 0,
            page_serial: 0,
            find: None,
            scroll_memory: HashMap::new(),
            text_map: None,
            page_selection: None,
            marks: Default::default(),
            page_caret: None,
            script: None,
            worlds: Vec::new(),
            script_jobs: Vec::new(),
            script_fetches: Vec::new(),
            script_running: Vec::new(),
            script_clock: Instant::now(),
            script_clock_offset: 0.0,
            last_frame: 0.0,
            away: false,
            told_images: HashMap::new(),
            images_news: false,
            crew: None,
            script_navigations: 0,
            refresh: None,
            shown_at: Instant::now(),
            quick_moves: 0,
            told: ((0.0, 0.0), 0.0, 0.0),
            glide: None,
            control_focus: None,
            script_focus: None,
            dropdown: None,
            status_message: None,
            pending_fragment: None,
            remote: None,
        }
    }
}

/// What a point in the tab strip is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabHit {
    Tab(usize),
    Close(usize),
    NewTab,
}

/// A number no other tab has.
fn next_tab_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// A number for a page load that no other has, in any tab or frame.
fn next_generation() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// What the places of the frames were worked out from.
type PlaceKey = (u64, (f32, f32), f32, Rect, Rect);

pub struct BrowserApp {
    /// The picture of the page, and how many pixels of it were drawn anew
    /// last time. See [`keep`].
    kept: Option<keep::Kept>,
    pub drawn_parts: u64,
    /// The tab's number among all windows and frames.
    window: Rc<Seat>,
    /// The pages in the page's frames; and, in the app of a frame, what the
    /// page around says. See [`frames`].
    frames: Vec<frames::Frame>,
    family: Rc<family::Family>,
    /// The page while it is lent to scripts, and what these did with it when
    /// they were another page's.
    bench: Option<scripting::Bench>,
    late: Vec<(u64, coggg_script::Outcome)>,
    /// Scripts of extensions beside the page's, and which of them are in
    /// front, where otherwise the page's own are. See [`extensions`].
    worlds: Vec<extensions::World>,
    front: Option<usize>,
    lent_env: Option<coggg_script::Env>,
    /// The extension whose button was pressed, and how large what it shows
    /// is.
    popup_of: Option<String>,
    /// What an extension wants to be allowed, while the user is asked.
    asking: Option<(crate::extensions::Wish, Vec<String>)>,
    /// Extensions that have a panel or a page nobody sees.
    side_of: Option<String>,
    /// What this page is to its extension, if not a tab.
    shown_as: &'static str,
    hidden_of: Vec<(String, NodeId)>,
    /// Such pages, while another tab is looked after.
    carried: Vec<frames::Frame>,
    signing: Vec<beside::Signing>,
    opening: Vec<(crate::extensions::Wish, NodeId)>,
    popup_size: Option<((u64, u64), (f32, f32))>,
    extensions_seen: u64,
    pictures: std::cell::RefCell<HashMap<String, Option<Rc<coggg_engine::image::RgbaImage>>>>,
    within: Option<frames::Within>,
    /// In a frame: its page is in another room.
    guest: Option<Box<guests::Guest>>,
    /// It is the page of a frame in another room itself, and has this number
    /// (3.8).
    is_guest: bool,
    host_tab: u64,
    /// In a room, for the window.
    link: Option<Rc<guests::Link>>,
    /// In the window: the pages in frames that are in another room than the
    /// page around them.
    hosted: Vec<guests::Hosted>,
    frames_placed: Option<PlaceKey>,
    /// Which of them has the keyboard, is under the mouse, and holds it.
    frame_focus: Option<NodeId>,
    frame_hover: Option<NodeId>,
    frame_press: Option<NodeId>,
    /// When the user last did something in the page.
    touched_at: Option<Instant>,
    /// The site of the last page the user did something in: its pages may
    /// make a sound.
    touched_site: Option<String>,
    mail: Arc<crate::mail::Mailbox>,
    pub fonts: Rc<FontSet>,
    /// Pixels of the screen to one of the window.
    pub scale: f32,
    /// The host says when keys are let go (a window does; the headless tools
    /// press them for a moment).
    pub keys_released: bool,
    /// Where the key being handled is on the keyboard, as `KeyboardEvent.code`
    /// names it, and whether it is only held.
    pub key_place: (String, bool),
    /// Mouse buttons that are down over the page: 1 left, 2 right, 4 middle.
    buttons: u8,
    control_press: Option<forms::ControlPress>,
    /// Where the page's scripts were last told the mouse is.
    told_mouse: Option<(f32, f32)>,
    tab_id: u64,
    /// Counts layouts, and where things were in the last one, for scripts.
    layout_serial: u64,
    geometry: Option<(u64, Rc<coggg_script::Geometry>)>,
    /// The last layout a script asked for while it ran.
    measured: Option<(f32, Rendering)>,
    pub nav: Navigation,
    pub page: Option<Page>,
    rendering: Option<(f32, Rendering)>,
    pub address: TextField,
    pub width: f32,
    pub height: f32,
    pub scroll_y: f32,
    pub scroll_x: f32,
    pub inspect: bool,
    pub selected: Option<NodeId>,
    pub explanation: Option<Explanation>,
    panel_lines: Vec<PLine>,
    panel_rows: Vec<Row>,
    panel_height: f32,
    panel_scroll: f32,
    panel_hover: Option<usize>,
    pub hover_node: Option<NodeId>,
    hover_link: Option<String>,
    hover_button: Option<Button>,
    /// The toolbar's button that has the keyboard (F6), if one does.
    pub(crate) bar_focus: Option<Button>,
    pressed_button: Option<Button>,
    mouse: (f32, f32),
    loading: Option<Loading>,
    pending_fetch: Option<FetchJob>,
    generation: u64,
    /// Generation of the page now shown, so late image results for an
    /// earlier page are ignored.
    page_generation: u64,
    pending_images: Option<(u64, Vec<ImageRequest>, bool)>,
    pending_fonts: Vec<FontJob>,
    /// Bumped whenever a different document is shown (including CoGgg's own
    /// error pages), so per-document state such as find results is redone.
    page_serial: u64,
    clipboard: SharedClipboard,
    pub find: Option<FindBar>,
    /// A mouse drag that is selecting text in a field.
    drag: Option<Field>,
    shift_held: bool,
    last_click: Option<(Instant, (f32, f32))>,
    /// Scroll position per history entry, restored on Back/Forward.
    scroll_memory: HashMap<(usize, String), (f32, f32)>,
    /// The page's rendered text with positions, rebuilt with the layout.
    text_map: Option<TextOf>,
    /// Selected page text: (anchor, focus), in either order.
    pub page_selection: Option<(TextPos, TextPos)>,
    page_press: Option<PagePress>,
    /// What is marked, as the page's scripts have it (4.1).
    marks: editing::Marks,
    /// The user marks something just now.
    marking: bool,
    /// Where the last plain click (no drag, no link) landed in the text:
    /// Shift+click extends from here when nothing is selected.
    page_caret: Option<TextPos>,
    /// Cmd+W / Cmd+Q (Ctrl elsewhere) asked to close the window.
    pub quit_requested: bool,
    pub status_message: Option<String>,
    pending_fragment: Option<String>,
    /// One slot per tab, in strip order. The active tab's slot is `None`
    /// (its state is in the fields above).
    tabs: Vec<Option<TabState>>,
    active: usize,
    /// Addresses of recently closed tabs, newest last.
    closed_tabs: Vec<Url>,
    /// Cookies, cache, history and bookmarks (shared with the host's
    /// loaders when it uses a clone of this fetcher).
    pub fetcher: Fetcher,
    /// Cmd (macOS) or Ctrl is held: link clicks open background tabs.
    primary_held: bool,
    hover_tab: Option<TabHit>,
    /// When animations started; `None` shows every animated image's first
    /// frame (headless screenshots are reproducible).
    anim_clock: Option<Instant>,
    /// Milliseconds until a visible animated image shows its next frame,
    /// as of the last draw.
    next_frame_ms: Option<u64>,
    /// When the page was drawn, which `next_frame_ms` counts from.
    drawn_at: Instant,
    /// Something is to be drawn that wasn't there last time.
    news: bool,
    /// The page isn't shown: its tab is behind another one.
    pub(crate) away: bool,
    /// Only animations run that nobody can see, so there are no frames until
    /// this time on the page's clock (and with those who hear of each round,
    /// until that one).
    rest: Option<(f64, f64)>,
    /// The form control with keyboard focus.
    control_focus: Option<forms::ControlFocus>,
    /// An element of another kind that has the focus: a link, or what a
    /// `tabindex` or a script says.
    /// Films' controls, and the sizes of their pictures.
    films: films::Films,
    script_focus: Option<NodeId>,
    /// The scripts have told of a change of focus themselves.
    focus_told: bool,
    /// The last thing pressed was a key, so who has the focus is shown.
    by_keys: bool,
    /// How many events are being told to scripts, one because of another.
    telling: u32,
    script: Option<coggg_script::PageScript>,
    script_jobs: Vec<ScriptJob>,
    script_fetches: Vec<ScriptFetchJob>,
    /// Those that are waiting or under way, and what stops them.
    script_running: Vec<(u64, Arc<AtomicBool>)>,
    script_clock: Instant,
    script_clock_offset: f64,
    /// When the page's animations last went on, on that clock.
    last_frame: f64,
    /// Pictures the page's scripts have been told about, by `src`; and
    /// whether there may be more to tell.
    told_images: HashMap<NodeId, String>,
    images_news: bool,
    /// What the page's scripts have running beside them.
    crew: Option<Rc<std::cell::RefCell<crate::crew::Crew>>>,
    script_navigations: u32,
    refresh: Option<(Instant, Url)>,
    shown_at: Instant,
    /// While a link is followed: what it says of the referrer.
    link_policy: Option<coggg_browser::referrer::Policy>,
    quick_moves: u32,
    /// Scroll position and view size the page's scripts last heard of.
    told: ((f32, f32), f32, f32),
    /// The page is on its way to a part of it.
    glide: Option<Glide>,
    javascript: bool,
    /// An open drop-down list.
    dropdown: Option<forms::Dropdown>,
    /// This tab's zoom (1.0 is 100%).
    zoom: f32,
    menu: Option<menu::PopupMenu>,
    suggestions: Option<omnibox::Suggestions>,
    /// Where on the scroll bar's thumb the mouse holds it.
    scroll_grab: Option<f32>,
    /// The same for the bar along the bottom.
    scroll_grab_x: Option<f32>,
    /// Text an input method is composing.
    preedit: Option<String>,
    host_commands: Vec<HostCommand>,
    /// An element of the page in front fills the screen: no toolbar.
    page_full: bool,
    /// Only the page is shown, for a program that drives the browser
    /// (5.4): no toolbar, tabs, panel or scroll bar.
    page_only: bool,
    /// The window is shown with the graphics card, which puts the picture of
    /// a page in a room in itself (3.7): `draw` leaves its part clear.
    pub gpu_page: bool,
    /// When the user last clicked or typed in the room's page: only then
    /// may it open the dialog for choosing files (3.8).
    room_input_at: Option<std::time::Instant>,
    /// What the window asks the user for a site (5.0).
    pub sheet: Option<Box<asking::Asking>>,
    /// Who may hear the microphone.
    pub hearing: asking::Hearing,
    /// The file input that waits for the files the user chooses.
    picking: Option<NodeId>,
    /// The window asked the room in front to print its page.
    printing_asked: Option<bool>,
    /// What screen readers have been told (3.8).
    pub(crate) access: access::Access,
    /// How deep in frames the page whose parts are worked out is.
    access_depth: usize,
    /// `window.print()` was called; the page prints when its script is done.
    pub(crate) print_later: bool,
    /// Tabs of the last run that can be brought back; `true` marks the one
    /// that was in front.
    last_session: Vec<(Url, bool)>,
    private: bool,
    no_js_forced: bool,
    /// Set in a room's process (3.4): see [`room_mode`].
    room: Option<Box<room_mode::RoomMode>>,
    /// Set in the window when pages run in rooms: see [`crate::room::host`].
    pub rooms: Option<std::rc::Rc<crate::room::host::Rooms>>,
    /// The active tab's page when it is in a room.
    remote: Option<crate::room::host::Remote>,
    /// What the last script run in a room's page came to (tests).
    pub last_eval: Option<String>,
    /// For the next tab that opens in a room: the far window of the page
    /// that opened it; and the tab that it went to.
    pending_opener: Option<u64>,
    opened_tab: Option<u64>,
    room_extensions: room_extensions::RoomExtensions,
}

impl Default for BrowserApp {
    fn default() -> Self {
        Self::new()
    }
}

/// Pages that can be bookmarked: anything but CoGgg's error pages and its
/// own history/bookmarks/new-tab pages.
fn bookmarkable(p: &Page) -> bool {
    let own_page = p.url.scheme() == "coggg" && profile::is_internal(p.url.as_str());
    !p.is_error() && !own_page
}

fn downloaded_note(d: &coggg_browser::downloads::DownloadInfo) -> String {
    let folder = d
        .path
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    format!(
        "Downloaded {} ({}) to {folder}",
        d.file_name,
        coggg_browser::downloads::format_size(d.bytes),
    )
}

fn rect_contains(r: Rect, (x, y): (f32, f32)) -> bool {
    r.contains(x, y)
}

/// Apply an editing key to a text field. Shortcuts follow the platform
/// conventions (Cmd on macOS, Ctrl elsewhere; Option/Ctrl for words;
/// Cmd+arrows for the ends) and only ever affect this field. The clipboard
/// is used only for Copy, Cut and Paste.
fn edit_field(f: &mut TextField, clip: &mut dyn Clipboard, key: &Key, mods: Mods) -> Edit {
    let extend = mods.shift;
    match key {
        Key::Char(c) if mods.primary() => match c.to_ascii_lowercase().as_str() {
            "a" => {
                f.select_all();
                Edit::Moved
            }
            "c" => {
                if let Some(t) = f.selected_text() {
                    clip.set_text(t);
                }
                Edit::Moved
            }
            "x" => match f.cut() {
                Some(t) => {
                    clip.set_text(&t);
                    Edit::Changed
                }
                None => Edit::Moved,
            },
            "v" => match clip.get_text() {
                Some(t) => {
                    f.paste(&t);
                    Edit::Changed
                }
                None => Edit::Moved,
            },
            // Other shortcuts never type into the field.
            _ => Edit::Ignored,
        },
        Key::Char(c) => {
            f.insert(c);
            Edit::Changed
        }
        Key::Space if !mods.primary() => {
            f.insert(" ");
            Edit::Changed
        }
        Key::Enter => Edit::Enter,
        Key::Escape => Edit::Escape,
        Key::Backspace => {
            if mods.meta {
                f.delete_to_start();
            } else if mods.word() {
                f.delete_word_back();
            } else {
                f.backspace();
            }
            Edit::Changed
        }
        Key::Delete => {
            f.delete();
            Edit::Changed
        }
        Key::Left => {
            if mods.meta {
                f.home(extend);
            } else if mods.word() {
                f.word_left(extend);
            } else {
                f.left(extend);
            }
            Edit::Moved
        }
        Key::Right => {
            if mods.meta {
                f.end(extend);
            } else if mods.word() {
                f.word_right(extend);
            } else {
                f.right(extend);
            }
            Edit::Moved
        }
        Key::Home | Key::Up => {
            f.home(extend);
            Edit::Moved
        }
        Key::End | Key::Down => {
            f.end(extend);
            Edit::Moved
        }
        _ => Edit::Ignored,
    }
}

impl BrowserApp {
    pub fn new() -> BrowserApp {
        BrowserApp::with_fetcher(Fetcher::new())
    }

    /// A browser whose history, bookmarks, cookies and cache live in
    /// `fetcher` (use [`Fetcher::with_profile`] to keep them on disk).
    pub fn with_fetcher(fetcher: Fetcher) -> BrowserApp {
        crate::service::Services::attach(&fetcher);
        let no_js_forced = std::env::var_os("COGGG_NO_JS").is_some();
        let settings = fetcher.settings();
        let javascript = settings.javascript && !no_js_forced;
        fetcher.set_scripts_enabled(javascript);
        let window = Rc::new(Seat::new(None, 0, None));
        let zoom = settings.zoom as f32 / 100.0;
        let mut app = BrowserApp::bare(fetcher, javascript, zoom, window);
        app.no_js_forced = no_js_forced;
        crate::extensions::Manager::attach(&app.fetcher, &app.mail);
        app
    }

    fn bare(fetcher: Fetcher, javascript: bool, zoom: f32, window: Rc<Seat>) -> BrowserApp {
        BrowserApp {
            kept: None,
            drawn_parts: 0,
            window,
            family: Default::default(),
            bench: None,
            late: Vec::new(),
            worlds: Vec::new(),
            front: None,
            lent_env: None,
            popup_of: None,
            asking: None,
            side_of: None,
            shown_as: "TAB",
            hidden_of: Vec::new(),
            carried: Vec::new(),
            signing: Vec::new(),
            opening: Vec::new(),
            popup_size: None,
            extensions_seen: 0,
            pictures: Default::default(),
            frames: Vec::new(),
            within: None,
            guest: None,
            is_guest: false,
            host_tab: 0,
            link: None,
            hosted: Vec::new(),
            frames_placed: None,
            frame_focus: None,
            frame_hover: None,
            frame_press: None,
            touched_at: None,
            touched_site: None,
            mail: Default::default(),
            fonts: Rc::new(FontSet::new()),
            scale: 1.0,
            keys_released: false,
            key_place: (String::new(), false),
            buttons: 0,
            control_press: None,
            told_mouse: None,
            layout_serial: 0,
            geometry: None,
            measured: None,
            nav: Navigation::default(),
            page: None,
            rendering: None,
            address: TextField::default(),
            width: 1200.0,
            height: 800.0,
            scroll_y: 0.0,
            scroll_x: 0.0,
            inspect: false,
            selected: None,
            explanation: None,
            panel_lines: Vec::new(),
            panel_rows: Vec::new(),
            panel_height: 0.0,
            panel_scroll: 0.0,
            panel_hover: None,
            hover_node: None,
            hover_link: None,
            hover_button: None,
            bar_focus: None,
            pressed_button: None,
            mouse: (-1.0, -1.0),
            loading: None,
            pending_fetch: None,
            generation: 0,
            page_generation: 0,
            pending_images: None,
            pending_fonts: Vec::new(),
            page_serial: 0,
            clipboard: Default::default(),
            find: None,
            drag: None,
            shift_held: false,
            last_click: None,
            scroll_memory: HashMap::new(),
            text_map: None,
            page_selection: None,
            marks: Default::default(),
            marking: false,
            page_press: None,
            page_caret: None,
            quit_requested: false,
            status_message: None,
            pending_fragment: None,
            tab_id: next_tab_id(),
            tabs: vec![None],
            active: 0,
            closed_tabs: Vec::new(),
            fetcher,
            primary_held: false,
            hover_tab: None,
            anim_clock: None,
            next_frame_ms: None,
            drawn_at: Instant::now(),
            news: false,
            away: false,
            rest: None,
            control_focus: None,
            films: Default::default(),
            script_focus: None,
            focus_told: false,
            by_keys: false,
            telling: 0,
            script: None,
            script_jobs: Vec::new(),
            script_fetches: Vec::new(),
            script_running: Vec::new(),
            script_clock: Instant::now(),
            script_clock_offset: 0.0,
            last_frame: 0.0,
            told_images: HashMap::new(),
            images_news: false,
            crew: None,
            script_navigations: 0,
            refresh: None,
            shown_at: Instant::now(),
            quick_moves: 0,
            link_policy: None,
            told: ((0.0, 0.0), 0.0, 0.0),
            glide: None,
            javascript,
            dropdown: None,
            zoom,
            menu: None,
            suggestions: None,
            scroll_grab: None,
            scroll_grab_x: None,
            preedit: None,
            host_commands: Vec::new(),
            page_full: false,
            page_only: false,
            gpu_page: false,
            room_input_at: None,
            sheet: None,
            hearing: Default::default(),
            picking: None,
            printing_asked: None,
            access: Default::default(),
            access_depth: 0,
            print_later: false,
            last_session: Vec::new(),
            private: false,
            no_js_forced: false,
            room: None,
            rooms: None,
            remote: None,
            last_eval: None,
            pending_opener: None,
            opened_tab: None,
            room_extensions: Default::default(),
        }
    }

    /// Play animated GIFs and WebPs (the window turns this on).
    pub fn enable_animations(&mut self) {
        self.anim_clock = Some(Instant::now());
    }

    /// How long until the screen should be drawn again for an animation or
    /// a download's progress.
    pub fn next_frame_in(&self) -> Option<Duration> {
        // A page that doesn't answer is seen to, whether the window shows or not.
        let minded = self.mind_rooms_in();
        if self.away {
            return minded;
        }
        let since = self.drawn_at.elapsed();
        let left = |ms| Duration::from_millis(ms).saturating_sub(since);
        let frame = self.next_frame_ms.map(left);
        if self.within.is_some() {
            return frame;
        }
        let frame = frame.into_iter().chain(minded).min();
        if self.fetcher.active_downloads().is_empty() {
            return frame;
        }
        let tick = Duration::from_millis(250);
        Some(frame.map_or(tick, |f| f.min(tick)))
    }

    /// Something in the page is other than it was drawn.
    pub(crate) fn changed(&mut self) {
        self.news = true;
        self.rest = None;
    }

    /// Whether anything in the page, or the frames in it, has to be drawn
    /// that wasn't there last time. Asking takes note of it.
    pub fn take_news(&mut self) -> bool {
        let mut news = std::mem::take(&mut self.news);
        for f in &mut self.frames {
            news |= f.app.take_news();
        }
        news
    }

    fn default_zoom(&self) -> f32 {
        self.fetcher.settings().zoom as f32 / 100.0
    }

    // ---------------------------------------------------------------- geometry

    pub fn set_size(&mut self, w: f32, h: f32) {
        self.width = w.max(320.0);
        self.height = h.max(240.0);
        self.clamp_scroll();
        self.relayout_panel();
    }

    /// The window's size in logical pixels.
    pub fn size(&self) -> (f32, f32) {
        (self.width, self.height)
    }

    fn panel_width(&self) -> f32 {
        if self.page_full || self.page_only {
            0.0
        } else if self.inspect {
            PANEL_W.min(self.width * 0.45)
        } else {
            self.side_width()
        }
    }

    /// Height of the toolbar plus the tab strip (shown with 2+ tabs).
    pub fn chrome_height(&self) -> f32 {
        if self.room.is_some() || self.page_full || self.page_only {
            return 0.0;
        }
        if self.tabs.len() > 1 {
            TOOLBAR_H + TABSTRIP_H
        } else {
            TOOLBAR_H
        }
    }

    /// The page viewport in window coordinates (excluding the scrollbar).
    pub fn page_rect(&self) -> Rect {
        if let Some(w) = &self.within {
            let bar = if w.bar { SCROLLBAR_W } else { 0.0 };
            return Rect::new(w.place.x, w.place.y, w.place.width - bar, w.place.height);
        }
        if self.page_full || self.page_only {
            // No scroll bar and no status line either.
            return Rect::new(0.0, 0.0, self.width, self.height);
        }
        let top = self.chrome_height();
        Rect::new(
            0.0,
            top,
            (self.width - self.panel_width() - SCROLLBAR_W).max(100.0),
            self.height - top,
        )
    }

    fn panel_rect(&self) -> Rect {
        let pw = self.panel_width();
        let top = self.chrome_height();
        Rect::new(self.width - pw, top, pw, self.height - top)
    }

    /// Each tab's rectangle in the strip with its close button, and the
    /// strip's "+" button.
    fn tab_rects(&self) -> (Vec<(Rect, Rect)>, Rect) {
        let n = self.tabs.len().max(1);
        let plus_w = 30.0;
        let avail = (self.width - 16.0 - plus_w - 8.0).max(60.0);
        let w = (avail / n as f32).clamp(48.0, 220.0);
        let y = TOOLBAR_H + 3.0;
        let h = TABSTRIP_H - 6.0;
        let rects = (0..n)
            .map(|i| {
                let r = Rect::new(8.0 + i as f32 * w, y, w - 4.0, h);
                let c = Rect::new(r.right() - 22.0, r.y + (h - 18.0) / 2.0, 18.0, 18.0);
                (r, c)
            })
            .collect();
        let plus = Rect::new(8.0 + n as f32 * w, y, plus_w, h);
        (rects, plus)
    }

    /// What a window point is over in the tab strip.
    pub fn tab_hit(&self, p: (f32, f32)) -> Option<TabHit> {
        if self.no_toolbar()
            || self.tabs.len() < 2
            || p.1 < TOOLBAR_H
            || p.1 >= TOOLBAR_H + TABSTRIP_H
        {
            return None;
        }
        let (rects, plus) = self.tab_rects();
        if rect_contains(plus, p) {
            return Some(TabHit::NewTab);
        }
        rects.iter().enumerate().find_map(|(i, (r, c))| {
            if rect_contains(*c, p) && self.tabs.len() > 1 {
                Some(TabHit::Close(i))
            } else if rect_contains(*r, p) {
                Some(TabHit::Tab(i))
            } else {
                None
            }
        })
    }

    pub fn button_rect(&self, b: Button) -> Rect {
        match b {
            Button::Back => Rect::new(8.0, 8.0, 32.0, 32.0),
            Button::Forward => Rect::new(44.0, 8.0, 32.0, 32.0),
            Button::Reload => Rect::new(80.0, 8.0, 32.0, 32.0),
            Button::Menu => Rect::new(self.width - 40.0, 8.0, 32.0, 32.0),
            Button::Inspect => Rect::new(self.width - 76.0, 8.0, 32.0, 32.0),
            Button::Bookmark => Rect::new(self.width - 112.0, 8.0, 32.0, 32.0),
            Button::NewTab => Rect::new(self.width - 148.0, 8.0, 32.0, 32.0),
            Button::Extension(i) => {
                let all = self.extension_buttons();
                all.get(i as usize).map_or(Rect::default(), |b| b.1)
            }
            Button::Microphone if self.is_heard() => {
                Rect::new(self.address_rect().right() + 6.0, 8.0, MIC_W, 32.0)
            }
            Button::Microphone => Rect::default(),
        }
    }

    /// In a room, and in the full screen, the top of the page is where the
    /// toolbar is otherwise: a press there is for the page (5.0).
    fn no_toolbar(&self) -> bool {
        self.room.is_some() || self.page_full || self.page_only
    }

    /// Whether a point is in the address bar.
    fn over_address(&self, (x, y): (f32, f32)) -> bool {
        !self.no_toolbar() && self.address_rect().contains(x, y)
    }

    fn address_rect(&self) -> Rect {
        let more = 36.0 * self.extension_buttons().len() as f32;
        let more = more + if self.is_heard() { MIC_W + 8.0 } else { 0.0 };
        let w = self.width - 122.0 - 156.0 - more;
        Rect::new(122.0, 8.0, w.max(80.0), 32.0)
    }

    // ---------------------------------------------------------------- rendering

    /// Layout and display list for the current viewport width (cached).
    pub fn rendering(&mut self) -> Option<&Rendering> {
        self.catch_up();
        self.choose_pictures();
        let (w, h) = (self.view_rect().width, self.view_rect().height);
        let stale = match (&self.rendering, &self.page) {
            (Some((rw, _)), Some(p)) => {
                (*rw - w).abs() > 0.5 || (p.styled.viewport_height - h).abs() > 0.5
            }
            _ => true,
        };
        if stale {
            self.sync_clock();
            let page = self.page.as_mut()?;
            page.styled.viewport_height = h;
            page.styled.begin();
            let url = page.url.clone();
            let fonts = &*self.fonts;
            // A bug in the engine on this page shows CoGgg's crash page in
            // its place instead of closing the browser.
            let built = coggg_browser::crash::guard("laying out the page", Some(&url), || {
                let r = page.render_to_show(w, fonts);
                let map = TextOf::new(&r.layout);
                (r, map)
            });
            let (r, map) = match built {
                Ok(v) => v,
                Err(c) => {
                    if self.page.as_ref().is_some_and(|p| {
                        matches!(p.error, Some(coggg_browser::NavError::EngineCrash(_)))
                    }) {
                        // The crash page itself failed: show nothing.
                        self.page = None;
                        return None;
                    }
                    self.page_crashed(&c);
                    return self.rendering();
                }
            };
            if self.within.is_some() && self.needs_bar(r.layout.height) {
                return self.rendering();
            }
            // Selection positions are in text, not pixels, so they stay on
            // the same words in the new layout.
            self.text_map = Some(map);
            self.rendering = Some((w, r));
            self.layout_serial += 1;
            self.changed();
            if let Some(sel) = self.selected {
                self.select(Some(sel));
            }
            // Layout changed (resize, image load, new page): find again so
            // highlights match the new boxes.
            self.refresh_find(false);
        }
        if let (Some((_, r)), Some(p)) = (&mut self.rendering, &self.page) {
            if p.styled.scroll_both(r, (self.scroll_x, self.scroll_y)) {
                self.text_map = Some(TextOf::new(&r.layout));
                self.layout_serial += 1;
                self.changed();
            }
        }
        self.rendering.as_ref().map(|(_, r)| r)
    }

    fn content_height(&mut self) -> f32 {
        self.rendering().map(|r| r.layout.height).unwrap_or(0.0)
    }

    pub fn max_scroll(&mut self) -> f32 {
        (self.content_height() - self.view_rect().height).max(0.0)
    }

    fn clamp_scroll(&mut self) {
        let m = self.max_scroll();
        self.scroll_y = self.scroll_y.clamp(0.0, m);
        let m = self.max_scroll_x();
        self.scroll_x = self.scroll_x.clamp(0.0, m);
    }

    /// How far the page can be moved to the left, to see what is right of
    /// the window.
    pub fn max_scroll_x(&mut self) -> f32 {
        if self.within.as_ref().is_some_and(|w| !w.bars) {
            return 0.0;
        }
        let width = self.rendering().map_or(0.0, |r| r.layout.width);
        (width - self.view_rect().width).max(0.0)
    }

    pub fn scroll_across(&mut self, dx: f32) {
        self.scroll_x += dx;
        self.clamp_scroll();
    }

    pub fn scroll_by(&mut self, dy: f32) {
        self.scroll_y += dy;
        self.clamp_scroll();
    }

    /// Window point → document point, if inside the page viewport.
    fn to_doc(&self, (x, y): (f32, f32)) -> Option<(f32, f32)> {
        let pr = self.page_rect();
        if pr.contains(x, y) {
            Some((
                (x - pr.x) / self.zoom + self.scroll_x,
                (y - pr.y) / self.zoom + self.scroll_y,
            ))
        } else {
            None
        }
    }

    pub fn hit(&mut self, window_point: (f32, f32)) -> Option<NodeId> {
        let (dx, dy) = self.to_doc(window_point)?;
        let scroll = (self.scroll_x, self.scroll_y);
        let r = self.rendering()?;
        coggg_engine::hit::hit_test_at(&r.layout, (dx, dy), scroll)
    }

    // ---------------------------------------------------------------- navigation

    /// Start loading the bundled demo.
    pub fn open_start_page(&mut self) {
        let url = Url::parse(DEMO_URL).expect("demo url");
        self.request(NavRequest::Go(url));
    }

    pub fn request(&mut self, req: NavRequest) {
        self.quick_moves = 0;
        self.request_with(req, None, None);
    }

    /// Start a navigation; `post` sends a form's body as a POST and
    /// `initiator` is the page that asked, if one did.
    fn request_with(&mut self, req: NavRequest, post: Option<PostData>, initiator: Option<Asker>) {
        let target = self.nav.target(&req);
        if self.guest_navigation(&req, target.as_ref(), &post, &initiator) {
            return;
        }
        if self.room_navigation(&req, target.as_ref(), &post, &initiator) {
            return;
        }
        if self.remote_navigation(&req, target.as_ref(), &post, &initiator) {
            return;
        }
        let Some(url) = target else {
            return;
        };
        self.remember_scroll();
        self.blur_control();
        if post.is_none() && self.same_document(&req, &url) {
            return self.navigate_within_page(req, url);
        }
        self.stop_asking();
        self.generation = next_generation();
        self.status_message = None;
        let reload = req == NavRequest::Reload;
        self.loading = Some(Loading {
            generation: self.generation,
            request: req,
            url: url.clone(),
            from: initiator.clone(),
            shown: None,
        });
        self.pending_fetch = Some(FetchJob {
            generation: self.generation,
            url: url.clone(),
            reload,
            post,
            initiator,
            framed: self.framed(),
            text: None,
            base: None,
            csp: None,
        });
        if !self.address.focused {
            self.address.set_text(url.as_str());
        }
    }

    pub fn navigate_to(&mut self, url: Url) {
        self.request(NavRequest::Go(url));
    }

    /// The page shown sends the user on by itself, from a script or with
    /// `<meta http-equiv="refresh">`. With `Replace`, Back doesn't return to
    /// it, only to be sent on again.
    fn moved_by_page(&mut self, go: NavRequest) {
        // Pages that send each other round and round.
        if self.shown_at.elapsed() < Duration::from_secs(1) {
            self.quick_moves += 1;
        } else {
            self.quick_moves = 0;
        }
        if self.quick_moves > MAX_QUICK_MOVES {
            self.status_message = Some("Stopped: the page keeps sending you to another one".into());
            return;
        }
        let from = self.initiator();
        self.request_with(go, None, from);
    }

    /// Note where the page shown wants to go by itself, and when.
    fn plan_refresh(&mut self) {
        self.refresh = None;
        self.shown_at = Instant::now();
        let Some(page) = self.page.as_ref().filter(|p| !p.is_error()) else {
            return;
        };
        let Some((wait, target)) = coggg_browser::meta_refresh(&page.styled.doc) else {
            return;
        };
        let url = match target {
            Some(t) => match page.base_url().join(&t) {
                Ok(u) => u,
                Err(_) => return,
            },
            None => page.url.clone(),
        };
        if coggg_browser::net::check_reach(&page.url, &url).is_err()
            || !matches!(
                url.scheme(),
                "http" | "https" | "coggg" | coggg_browser::extensions::SCHEME | "file"
            )
        {
            self.status_message = Some(format!(
                "Blocked: the page tried to open a \"{}:\" address",
                url.scheme()
            ));
            return;
        }
        self.refresh = Some((self.shown_at + wait, url));
    }

    /// Follow the page's own redirect once it is due.
    pub(crate) fn follow_refresh(&mut self) {
        if self.loading.is_some() || self.refresh_in() != Some(Duration::ZERO) {
            return;
        }
        if let Some((_, url)) = self.refresh.take() {
            let same = self.page.as_ref().is_some_and(|p| p.url == url);
            self.moved_by_page(if same {
                NavRequest::Reload
            } else {
                NavRequest::Replace(url)
            });
        }
    }

    /// How long until the page's own redirect.
    pub(crate) fn refresh_in(&self) -> Option<Duration> {
        let (at, _) = self.refresh.as_ref()?;
        Some(at.saturating_duration_since(Instant::now()))
    }

    /// Go where the page shown asked to: a link, a form or a script.
    fn navigate_from_page(&mut self, url: Url, post: Option<PostData>) {
        let from = self.initiator();
        self.request_with(NavRequest::Go(url), post, from);
    }

    /// The page shown, when it is a website or a file: requests it starts
    /// are not the user's own. CoGgg's own pages (bookmarks, history) only
    /// list what the user chose.
    fn initiator(&self) -> Option<Asker> {
        let page = self.page.as_ref().filter(|p| p.url.scheme() != "coggg")?;
        Some(Asker {
            url: page.url.clone(),
            policy: self.link_policy.unwrap_or_else(|| page.referrer_policy()),
        })
    }

    /// Follow a link or send a form of the page: `node` may have a word to
    /// say on what the server is told of the page.
    pub(crate) fn go_from(&mut self, node: NodeId, url: Url, post: Option<PostData>, to: &str) {
        self.link_policy = self.page.as_ref().and_then(|p| {
            let doc = &p.styled.doc;
            let mut at = Some(node);
            while let Some(n) = at.filter(|n| !matches!(doc.tag(*n), Some("a" | "area" | "form"))) {
                at = doc.parent(n);
            }
            let e = doc.element(at?)?;
            Some(coggg_browser::referrer::of_element(e, p.referrer_policy()))
        });
        self.go(url, post, to);
        self.link_policy = None;
    }

    /// Image loads the host should run off the event thread for the page
    /// just shown: (page generation, requests).
    pub fn take_image_jobs(&mut self) -> Option<(u64, Vec<ImageRequest>)> {
        self.take_image_batch().map(|b| (b.generation, b.jobs))
    }

    /// The next font to fetch, for any tab.
    pub fn take_font_job(&mut self) -> Option<FontJob> {
        self.take_from(&mut |app| app.pending_fonts.pop(), &mut |t| {
            t.pending_fonts.pop()
        })
    }

    /// The pages around, in the app of a frame.
    pub(crate) fn framed(&self) -> Option<Arc<Framed>> {
        self.within.as_ref().map(|w| w.framed.clone())
    }

    /// Whose requests the page's are.
    pub(crate) fn behalf(&self) -> Behalf {
        Behalf {
            framed: self.framed(),
            client: self.page.as_ref().and_then(|p| p.client.clone()),
            policy: self
                .page
                .as_ref()
                .map(Page::referrer_policy)
                .unwrap_or_default(),
            csp: self.page.as_ref().and_then(|p| p.csp.clone()),
        }
    }

    /// The next piece of work of any page: this one, those in its frames,
    /// and those in the other tabs.
    fn take_from<T>(
        &mut self,
        app: &mut dyn FnMut(&mut BrowserApp) -> Option<T>,
        tab: &mut dyn FnMut(&mut TabState) -> Option<T>,
    ) -> Option<T> {
        if let Some(x) = app(self) {
            return Some(x);
        }
        for f in self.frames.iter_mut() {
            if let Some(x) = f.app.take_from(app, tab) {
                return Some(x);
            }
        }
        for t in self.tabs.iter_mut().flatten() {
            if let Some(x) = tab(t) {
                return Some(x);
            }
            for f in t.frames.iter_mut() {
                if let Some(x) = f.app.take_from(app, tab) {
                    return Some(x);
                }
            }
        }
        None
    }

    /// Ask for the fonts the page's text needs and doesn't have.
    pub(crate) fn plan_fonts(&mut self) {
        let behalf = self.behalf();
        let Some(page) = self.page.as_mut() else {
            return;
        };
        for request in page.font_requests() {
            self.pending_fonts.push(FontJob {
                generation: self.page_generation,
                page_url: page.url.clone(),
                request,
                behalf: behalf.clone(),
            });
        }
    }

    /// A font arrived, or couldn't be used: lay the page out again with it.
    pub fn finish_font(&mut self, job: &FontJob, font: Result<Arc<FontData>, String>) {
        if job.generation != self.page_generation {
            self.elsewhere(Whose::Page(job.generation), |app| {
                app.finish_font(job, font)
            });
            return;
        }
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let use_it = font.is_ok();
        page.set_font(&job.request, font);
        if use_it {
            self.rendering = None;
            self.clamp_scroll();
        } else {
            // The next address in the list, if there is one.
            self.plan_fonts();
        }
    }

    /// The next page's images to load, from any tab.
    pub fn take_image_batch(&mut self) -> Option<ImageBatch> {
        let batch = |p: &Option<Page>, all: (u64, Vec<ImageRequest>, bool), framed| {
            let client = p.as_ref().and_then(|p| p.client.clone());
            let policy = p.as_ref().map(Page::referrer_policy).unwrap_or_default();
            let csp = p.as_ref().and_then(|p| p.csp.clone());
            let (generation, jobs, reload) = all;
            Some(ImageBatch {
                generation,
                page_url: p.as_ref()?.url.clone(),
                reload,
                jobs,
                behalf: Behalf {
                    framed,
                    client,
                    policy,
                    csp,
                },
            })
        };
        self.take_from(
            &mut |app| {
                let all = app.pending_images.take()?;
                batch(&app.page, all, app.framed())
            },
            &mut |t| {
                let all = t.pending_images.take()?;
                batch(&t.page, all, None)
            },
        )
    }

    /// Generations of the pages shown in every tab: image work for any
    /// other generation is stale and can be abandoned.
    pub fn live_generations(&self) -> Vec<u64> {
        let mut v = vec![self.page_generation];
        let mut add = |app: &BrowserApp| v.push(app.page_generation);
        frames::every_app(&self.frames, &mut add);
        for t in self.tabs.iter().flatten() {
            frames::every_app(&t.frames, &mut add);
        }
        v.extend(self.tabs.iter().flatten().map(|t| t.page_generation));
        v
    }

    /// An image finished loading or failed. Results for a page that is no
    /// longer shown are dropped. Styles are kept; layout and paint are
    /// redone with the new intrinsic size, and the inspector selection is
    /// re-explained from the new layout.
    pub fn finish_image(&mut self, page_generation: u64, url: &Url, status: ImageStatus) {
        if page_generation != self.page_generation {
            // It may belong to a tab in the background, or to a frame.
            self.elsewhere(Whose::Page(page_generation), |app| {
                app.finish_image(page_generation, url, status)
            });
            return;
        }
        let Some(page) = self.page.as_mut() else {
            return;
        };
        page.set_image_status(url, status);
        // The next `rendering()` re-lays out and re-explains the selection.
        self.rendering = None;
        self.clamp_scroll();
        // `onload` and `onerror` of the images that show it.
        self.tell_images();
    }

    /// The fetch the host should perform next (generation, url).
    pub fn take_fetch(&mut self) -> Option<(u64, Url)> {
        self.take_fetch_job().map(|j| (j.generation, j.url))
    }

    /// The next page load to run, from any tab.
    pub fn take_fetch_job(&mut self) -> Option<FetchJob> {
        self.take_from(&mut |app| app.pending_fetch.take(), &mut |t| {
            t.pending_fetch.take()
        })
    }

    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    pub fn stop(&mut self) {
        if self.guest_command(crate::room::command::STOP) {
            return;
        }
        if self.loading.is_none() && self.images_pending() > 0 {
            self.stop_images();
            return;
        }
        let was = self.loading.take();
        if was.is_some_and(|l| l.shown.is_some()) {
            // What there is of it is the page now.
            self.note_page();
        }
        self.pending_fetch = None;
        for f in self.frames.iter_mut() {
            f.app.loading = None;
            f.app.pending_fetch = None;
            f.app.guest_command(crate::room::command::STOP);
        }
        for d in self.fetcher.active_downloads() {
            d.cancel();
        }
        if let Some(p) = &self.page {
            let u = p.url.to_string();
            self.address.set_text(&u);
        }
        self.status_message = Some("Stopped".into());
    }

    /// A fetch finished. Stale generations (stopped or superseded) are
    /// dropped.
    pub fn finish_load(&mut self, generation: u64, mut page: Page) {
        let active_match = self
            .loading
            .as_ref()
            .is_some_and(|l| l.generation == generation);
        if !active_match {
            // You went on to another page while it was arriving.
            let saved = page.download.as_ref().map(downloaded_note);
            // Or a tab in the background, or a frame, finished loading.
            let found = self.elsewhere(Whose::Load(generation), |app| {
                app.finish_load(generation, page)
            });
            if !found && saved.is_some() {
                self.status_message = saved;
            }
            return;
        }
        if self.room_redirected(&page) {
            return;
        }
        let shown = self.loading.as_ref().and_then(|l| l.shown);
        let broken = page.error.as_ref();
        let broken = broken.filter(|e| !matches!(e, coggg_browser::NavError::EngineCrash(_)));
        if let (Some(_), Some(e)) = (shown, broken) {
            // The rest of it won't come. What there is stays.
            self.status_message = Some(format!("Only part of the page arrived: {}", e.title()));
            self.loading = None;
            self.note_page();
            return;
        }
        // A link that turned out to be a file: it was saved to the
        // downloads folder. Stay on the page and say so in the status bar.
        let showing_page = self
            .page
            .as_ref()
            .is_some_and(|p| p.url.as_str() != "coggg://newtab" && !p.is_error())
            || self.within.is_some();
        if let (Some(d), true) = (&page.download, showing_page) {
            self.status_message = Some(downloaded_note(d));
            self.loading = None;
            if let Some(p) = &self.page {
                if !self.address.focused {
                    let u = p.url.to_string();
                    self.address.set_text(&u);
                }
            }
            return;
        }
        self.page_generation = generation;
        let reload = self
            .loading
            .as_ref()
            .is_some_and(|l| l.request == NavRequest::Reload);
        let view = self.view_of_pictures();
        if page.view != view {
            page.view = view;
            if coggg_browser::images::has_choices(&page) {
                let (images, requests) = coggg_browser::images::plan_images(&page);
                page.images = images;
                page.image_requests = requests;
            }
        }
        let jobs = std::mem::take(&mut page.image_requests);
        self.pending_images = (!jobs.is_empty()).then_some((generation, jobs, reload));
        let loading = self.loading.take().unwrap();
        // The user reads on where they are, if they have begun to.
        let reading = shown.is_some_and(|at| at != (self.scroll_x, self.scroll_y));
        let keep_scroll = loading.request == NavRequest::Reload || reading;
        let restore = matches!(loading.request, NavRequest::Back | NavRequest::Forward);
        let restore = restore && !reading;
        let mut focus = None;
        if shown.is_some() {
            focus = self.carry_on(&mut page);
        } else {
            self.nav.commit(&loading.request, &page);
        }
        self.page_serial += 1;
        self.clear_page_selection();
        let fragment = page.url.fragment().filter(|_| !reading);
        self.pending_fragment = fragment.map(str::to_string);
        if !self.address.focused {
            self.address.set_text(page.url.as_str());
        }
        if !page.redirects.is_empty() {
            self.status_message = Some(format!(
                "Redirected from {} to {}",
                page.requested, page.url
            ));
        }
        // 2.0.1: say when slow style sheets or scripts were left out.
        if let Some(note) = &page.pending_note {
            self.status_message = Some(note.clone());
        }
        self.page = Some(page);
        self.note_page();
        self.drop_frames();
        if let Some(w) = self.within.as_mut() {
            w.bar = false;
        }
        self.control_focus = focus;
        self.script_focus = None;
        self.dropdown = None;
        self.geometry = None;
        self.rendering = None;
        self.selected = None;
        self.explanation = None;
        self.hover_node = None;
        self.hover_link = None;
        self.relayout_panel();
        if !keep_scroll {
            self.scroll_y = 0.0;
            self.scroll_x = 0.0;
        }
        if restore {
            if let Some(at) = self.scroll_memory.get(&self.history_key()) {
                (self.scroll_x, self.scroll_y) = *at;
            }
        }
        self.apply_fragment(false);
        self.clamp_scroll();
        if self
            .page
            .as_ref()
            .is_some_and(|p| p.url.scheme() == "coggg" && p.url.host_str() == Some("settings"))
        {
            self.settings_changed();
        }
        self.pending_fonts.clear();
        self.plan_fonts();
        self.plan_refresh();
        self.sync_frames();
        self.start_page_scripts();
        self.tell_frames();
        self.note_empty_page();
    }

    /// What pages choose their pictures by.
    fn view_of_pictures(&self) -> coggg_engine::choice::View {
        let r = self.view_rect();
        coggg_engine::choice::View {
            width: r.width,
            height: r.height,
            ratio: self.scale * self.zoom,
        }
    }

    /// The page shown is one the user has been to.
    fn note_page(&self) {
        let Some(page) = self.page.as_ref().filter(|p| !p.is_error()) else {
            return;
        };
        if self.within.is_none() {
            let mut profile = self.fetcher.profile();
            profile.record_visit(page.url.as_str(), &page.title, profile::now());
        }
    }

    /// A longer copy of the page shown takes its place: what the user did in
    /// it stays. Returns the control being typed in.
    fn carry_on(&mut self, page: &mut Page) -> Option<forms::ControlFocus> {
        let was = self.page.as_ref()?;
        // Perhaps they went to one of its headings.
        page.url = was.url.clone();
        let doc = &mut page.styled.doc;
        was.form_defaults.carry(&was.styled.doc, doc);
        let focus = self.control_focus.take()?;
        let named = |d: &coggg_engine::Document| {
            let e = d.element(focus.node)?;
            Some((e.tag.to_string(), e.attr("name").map(str::to_string)))
        };
        let same = doc.nodes.len() > focus.node.0 && named(doc) == named(&was.styled.doc);
        same.then_some(focus)
    }

    /// Show what there is of a page that is still arriving (4.0): `page` has
    /// no scripts and no pictures yet. [`BrowserApp::finish_load`] puts the
    /// whole page in its place.
    pub fn show_early(&mut self, generation: u64, mut page: Page) {
        let active = self.loading.as_ref();
        if !active.is_some_and(|l| l.generation == generation) {
            self.elsewhere(Whose::Load(generation), |app| {
                app.show_early(generation, page)
            });
            return;
        }
        let Some(mut loading) = self.loading.take() else {
            return;
        };
        page.view = self.view_of_pictures();
        let at = (self.scroll_x, self.scroll_y);
        let reading = loading.shown.is_some_and(|was| was != at);
        let mut focus = None;
        if loading.shown.is_some() {
            focus = self.carry_on(&mut page);
        } else {
            // The page before it ends here.
            self.clear_page();
            self.crew = None;
            self.drop_films();
            self.pending_fonts.clear();
            self.page_generation = generation;
            self.nav.commit(&loading.request, &page);
            if !self.address.focused {
                self.address.set_text(page.url.as_str());
            }
        }
        self.page_serial += 1;
        self.clear_page_selection();
        let fragment = page.url.fragment().filter(|_| !reading);
        self.pending_fragment = fragment.map(str::to_string);
        self.page = Some(page);
        self.control_focus = focus;
        self.dropdown = None;
        self.geometry = None;
        self.rendering = None;
        self.selected = None;
        self.explanation = None;
        self.hover_node = None;
        self.hover_link = None;
        self.relayout_panel();
        if !reading {
            if matches!(loading.request, NavRequest::Back | NavRequest::Forward) {
                if let Some(at) = self.scroll_memory.get(&self.history_key()) {
                    (self.scroll_x, self.scroll_y) = *at;
                }
            }
            self.apply_fragment(false);
        }
        self.clamp_scroll();
        loading.shown = Some(match reading {
            // Never where they are now.
            true => (f32::NAN, f32::NAN),
            false => (self.scroll_x, self.scroll_y),
        });
        self.loading = Some(loading);
    }

    /// The engine hit a bug while showing or using the current page. The
    /// page is replaced by CoGgg's crash page (same address, so Reload
    /// tries again); other tabs, history and the window are untouched.
    pub fn page_crashed(&mut self, crash: &coggg_browser::crash::Crash) {
        self.changed();
        let url = self
            .page
            .as_ref()
            .map(|p| p.url.clone())
            .or_else(|| self.nav.history.current().cloned())
            .unwrap_or_else(|| Url::parse("coggg://newtab/").expect("static url"));
        self.clear_page();
        self.page = Some(coggg_browser::crash::crash_page(&url, crash));
        self.status_message = Some("CoGgg stopped this page after an engine error".into());
        self.relayout_panel();
    }

    /// The page shown goes, with its scripts and all that was about it.
    pub(crate) fn clear_page(&mut self) {
        self.page = None;
        self.drop_frames();
        self.script = None;
        self.worlds.clear();
        self.front = None;
        self.refresh = None;
        self.script_jobs.clear();
        self.drop_script_fetches();
        self.pending_images = None;
        self.page_serial += 1;
        self.rendering = None;
        self.text_map = None;
        self.clear_page_selection();
        self.selected = None;
        self.explanation = None;
        self.hover_node = None;
        self.hover_link = None;
        self.page_press = None;
        self.control_press = None;
        self.control_focus = None;
        self.dropdown = None;
        self.scroll_y = 0.0;
        self.scroll_x = 0.0;
    }

    /// A link to a `#fragment` of the page already shown (or Back/Forward
    /// between such entries) moves within the page instead of reloading.
    fn same_document(&self, req: &NavRequest, url: &Url) -> bool {
        let Some(page) = &self.page else { return false };
        if page.is_error() || *req == NavRequest::Reload {
            return false;
        }
        let strip = |u: &Url| {
            let mut u = u.clone();
            u.set_fragment(None);
            u
        };
        match req {
            NavRequest::Go(_) | NavRequest::Replace(_) => {
                strip(&page.url) == strip(url) && url.fragment().is_some()
            }
            // Entries the page itself made.
            NavRequest::Back => self.nav.history.same_page(-1),
            _ => self.nav.history.same_page(1),
        }
    }

    fn navigate_within_page(&mut self, req: NavRequest, url: Url) {
        // This replaces any load still in progress, as in other browsers;
        // not that of the page itself.
        if self.loading.as_ref().is_none_or(|l| l.shown.is_none()) {
            self.loading = None;
            self.pending_fetch = None;
        }
        self.status_message = None;
        let restore = matches!(req, NavRequest::Back | NavRequest::Forward);
        let from = match self.page.as_mut() {
            Some(page) => std::mem::replace(&mut page.url, url.clone()),
            None => return,
        };
        self.nav.commit_within(&req, url.clone());
        if !self.address.focused {
            self.address.set_text(url.as_str());
        }
        match self.scroll_memory.get(&self.history_key()) {
            Some(at) if restore => (self.scroll_x, self.scroll_y) = *at,
            _ => {
                if url.fragment().is_none() {
                    self.scroll_y = 0.0;
                    self.scroll_x = 0.0;
                }
                self.pending_fragment = url.fragment().map(str::to_string);
                self.apply_fragment(true);
            }
        }
        self.clamp_scroll();
        self.script_moved(from.as_str());
    }

    fn history_key(&self) -> (usize, String) {
        (
            self.nav.history.index().unwrap_or(0),
            self.nav
                .history
                .current()
                .map(|u| u.to_string())
                .unwrap_or_default(),
        )
    }

    /// Save the scroll position of the page now shown under its history
    /// entry, so Back/Forward can return to it.
    fn remember_scroll(&mut self) {
        if self.page.is_some() && self.nav.history.index().is_some() {
            let k = self.history_key();
            self.scroll_memory.insert(k, (self.scroll_x, self.scroll_y));
        }
    }

    /// Go to the part of the page that its address names. `within`: only the
    /// part is new, not the page.
    fn apply_fragment(&mut self, within: bool) {
        let Some(frag) = self.pending_fragment.take() else {
            return;
        };
        let Some(page) = &self.page else { return };
        let doc = &page.styled.doc;
        let target = doc.get_element_by_id(&frag).or_else(|| {
            doc.find_shown("a")
                .into_iter()
                .find(|&a| doc.element(a).and_then(|e| e.attr("name")) == Some(frag.as_str()))
        });
        let Some(target) = target else {
            if frag.is_empty() || frag.eq_ignore_ascii_case("top") {
                self.scroll_y = 0.0;
            }
            return;
        };
        let Some(r) = self.rendering() else { return };
        let (layout, styles) = (r.layout.clone(), r.styles.clone());
        let Some(page) = &self.page else { return };
        let doc = &page.styled.doc;
        let place = (layout.find(target).map(|b| b.dims.border_box()))
            .or_else(|| layout.inline_rects(target).first().copied())
            .or_else(|| layout.empty_rect(doc, &styles, target));
        let Some(place) = place else { return };
        let root = doc.find_first("html").and_then(|n| styles.get(n));
        let height = self.view_rect().height;
        // Pages with a bar that stays at the top keep room for it.
        let px = |t: Option<&str>| match t.unwrap_or("0px") {
            t if t.ends_with('%') => {
                t[..t.len() - 1].parse::<f32>().unwrap_or(0.0) * height / 100.0
            }
            t => t.trim_end_matches("px").parse().unwrap_or(0.0),
        };
        let own = styles.get(target);
        let above = px(own.and_then(|s| s.drawn_text(Property::ScrollMarginTop)))
            + px(root.and_then(|s| s.drawn_text(Property::ScrollPaddingTop)));
        let smooth = root.is_some_and(|s| s.drawn_text(Property::ScrollBehavior) == Some("smooth"));
        let y = place.y - above;
        // A page that is new begins there; within one, the way can be seen.
        if smooth && within {
            let most = (layout.height - height).max(0.0);
            self.glide_to(y.clamp(0.0, most));
        } else {
            self.scroll_y = y;
        }
    }

    /// Scroll there, a bit with every frame.
    fn glide_to(&mut self, y: f32) {
        let far = (y - self.scroll_y).abs();
        if far < 1.0 {
            return;
        }
        self.glide = Some(Glide {
            from: self.scroll_y,
            last: self.scroll_y,
            to: y,
            begun: self.script_now_ms(),
            time: (200.0 + 12.0 * far.sqrt()).min(700.0) as f64,
        });
    }

    /// The next bit of the way. Whoever scrolls meanwhile has the page.
    pub(crate) fn glide_on(&mut self, now: f64) {
        let Some(mut g) = self.glide.take() else {
            return;
        };
        if (self.scroll_y - g.last).abs() > 0.6 {
            return;
        }
        let t = (((now - g.begun) / g.time) as f32).clamp(0.0, 1.0);
        let k = match t {
            t if t < 0.5 => 4.0 * t * t * t,
            t => 1.0 - (2.0 - 2.0 * t).powi(3) / 2.0,
        };
        self.scroll_y = g.from + (g.to - g.from) * k;
        self.clamp_scroll();
        self.changed();
        if t < 1.0 {
            g.last = self.scroll_y;
            self.glide = Some(g);
        }
    }

    fn go_address(&mut self) {
        self.suggestions = None;
        if self.extension_word() {
            return;
        }
        match self.fetcher.settings().resolve_input(&self.address.text) {
            Ok(url) => {
                self.address.blur();
                self.address.set_text(url.as_str());
                self.navigate_to(url);
            }
            Err(e) => {
                // Show the problem as an error page so it is impossible to miss.
                let shown = Url::parse(&format!(
                    "coggg://error/?input={}",
                    url::form_urlencoded::byte_serialize(self.address.text.as_bytes())
                        .collect::<String>()
                ))
                .unwrap_or_else(|_| Url::parse("coggg://error/").unwrap());
                let page = coggg_browser::error_page(&shown, &e);
                // Typing a bad address replaces whatever was loading, so a
                // late result can't cover this error page.
                self.loading = None;
                self.pending_fetch = None;
                self.pending_images = None;
                self.generation = next_generation();
                self.page_generation = self.generation;
                self.page_serial += 1;
                self.clear_page_selection();
                self.page = Some(page);
                self.drop_frames();
                self.rendering = None;
                self.selected = None;
                self.explanation = None;
                self.scroll_y = 0.0;
                self.scroll_x = 0.0;
                self.status_message = Some(e.to_string());
                self.relayout_panel();
            }
        }
    }

    // ---------------------------------------------------------------- tabs

    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    pub fn active_tab(&self) -> usize {
        self.active
    }

    /// Title and loading state of tab `i`, for the tab strip.
    pub fn tab_info(&self, i: usize) -> (String, bool) {
        let remote = if i == self.active {
            self.remote.as_ref()
        } else {
            self.tabs
                .get(i)
                .and_then(|t| t.as_ref())
                .and_then(|t| t.remote.as_ref())
        };
        if let Some(r) = remote {
            let title = match (&r.url, r.title.trim()) {
                (_, t) if !t.is_empty() => t.to_string(),
                (Some(u), _) => u.to_string(),
                (None, _) => "Loading…".into(),
            };
            return (title, r.loading);
        }
        let (page, loading) = if i == self.active {
            (self.page.as_ref(), self.loading.is_some())
        } else {
            match self.tabs.get(i).and_then(|t| t.as_ref()) {
                Some(t) => (t.page.as_ref(), t.loading.is_some()),
                None => (None, false),
            }
        };
        let title = match page {
            Some(p) if !p.title.trim().is_empty() => p.title.clone(),
            Some(p) => p.url.to_string(),
            None if loading => "Loading…".into(),
            None => "New tab".into(),
        };
        (title, loading)
    }

    fn tab_where(&self, f: impl Fn(&TabState) -> bool) -> Option<usize> {
        self.tabs.iter().position(|t| t.as_ref().is_some_and(&f))
    }

    /// Move the active tab's state out of the app's fields.
    fn stash(&mut self) -> TabState {
        self.stop_asking();
        self.own_scripts();
        let (carried, own) = std::mem::take(&mut self.frames)
            .into_iter()
            .partition(|f| frames::is_special(f.node));
        (self.carried, self.frames) = (carried, own);
        self.frame_focus = self.frame_focus.filter(|n| !frames::is_special(*n));
        TabState {
            tab_id: self.tab_id,
            window: self.window.clone(),
            family: self.family.clone(),
            frames: std::mem::take(&mut self.frames),
            frame_focus: self.frame_focus.take(),
            touched_at: self.touched_at,
            touched_site: self.touched_site.take(),
            nav: std::mem::take(&mut self.nav),
            page: self.page.take(),
            rendering: self.rendering.take(),
            address_text: if self.address.focused {
                self.address.text.clone()
            } else {
                self.page
                    .as_ref()
                    .map(|_| self.address.text.clone())
                    .unwrap_or_else(|| self.address.text.clone())
            },
            scroll_y: self.scroll_y,
            scroll_x: self.scroll_x,
            selected: self.selected.take(),
            explanation: self.explanation.take(),
            loading: self.loading.take(),
            pending_fetch: self.pending_fetch.take(),
            pending_images: self.pending_images.take(),
            pending_fonts: std::mem::take(&mut self.pending_fonts),
            page_generation: self.page_generation,
            page_serial: self.page_serial,
            find: self.find.take(),
            scroll_memory: std::mem::take(&mut self.scroll_memory),
            text_map: self.text_map.take(),
            page_selection: self.page_selection.take(),
            marks: std::mem::take(&mut self.marks),
            page_caret: self.page_caret.take(),
            status_message: self.status_message.take(),
            pending_fragment: self.pending_fragment.take(),
            script: self.script.take(),
            worlds: std::mem::take(&mut self.worlds),
            script_jobs: std::mem::take(&mut self.script_jobs),
            script_fetches: std::mem::take(&mut self.script_fetches),
            script_running: std::mem::take(&mut self.script_running),
            script_clock: self.script_clock,
            script_clock_offset: self.script_clock_offset,
            last_frame: self.last_frame,
            away: self.away,
            told_images: std::mem::take(&mut self.told_images),
            images_news: self.images_news,
            crew: self.crew.take(),
            script_navigations: self.script_navigations,
            refresh: self.refresh.take(),
            shown_at: self.shown_at,
            quick_moves: self.quick_moves,
            told: self.told,
            glide: self.glide.take(),
            control_focus: self.control_focus.take(),
            script_focus: self.script_focus.take(),
            dropdown: self.dropdown.take(),
            zoom: self.zoom,
            remote: self.remote.take(),
        }
    }

    /// Make `t` the state shown in the app's fields.
    fn unstash(&mut self, t: TabState) {
        self.changed();
        self.tab_id = t.tab_id;
        self.remote = t.remote;
        self.window = t.window;
        self.family = t.family;
        self.frames = t.frames;
        self.frames.append(&mut self.carried);
        self.frames_placed = None;
        self.frame_focus = t.frame_focus;
        self.frame_hover = None;
        self.frame_press = None;
        self.touched_at = t.touched_at;
        self.touched_site = t.touched_site;
        self.layout_serial += 1;
        self.geometry = None;
        self.nav = t.nav;
        self.page = t.page;
        self.rendering = t.rendering;
        self.address.set_text(&t.address_text);
        self.scroll_y = t.scroll_y;
        self.scroll_x = t.scroll_x;
        self.selected = t.selected;
        self.explanation = t.explanation;
        self.loading = t.loading;
        self.pending_fetch = t.pending_fetch;
        self.pending_images = t.pending_images;
        self.pending_fonts = t.pending_fonts;
        self.page_generation = t.page_generation;
        self.page_serial = t.page_serial;
        self.find = t.find;
        self.scroll_memory = t.scroll_memory;
        self.text_map = t.text_map;
        self.page_selection = t.page_selection;
        self.marks = t.marks;
        self.page_caret = t.page_caret;
        self.status_message = t.status_message;
        self.pending_fragment = t.pending_fragment;
        self.script = t.script;
        self.worlds = t.worlds;
        self.front = None;
        self.script_jobs = t.script_jobs;
        self.script_fetches = t.script_fetches;
        self.script_running = t.script_running;
        self.script_clock = t.script_clock;
        self.script_clock_offset = t.script_clock_offset;
        self.last_frame = t.last_frame;
        self.away = t.away;
        self.told_images = t.told_images;
        self.images_news = t.images_news;
        self.crew = t.crew;
        self.script_navigations = t.script_navigations;
        self.refresh = t.refresh;
        self.shown_at = t.shown_at;
        self.quick_moves = t.quick_moves;
        self.told = t.told;
        self.glide = t.glide;
        self.control_focus = t.control_focus;
        self.script_focus = t.script_focus;
        self.dropdown = t.dropdown;
        self.zoom = t.zoom;
        self.scroll_grab = None;
        self.scroll_grab_x = None;
        self.page_press = None;
        self.control_press = None;
        self.hover_node = None;
        self.hover_link = None;
        self.drag = None;
    }

    /// Run `f` with tab `i` temporarily in the app's fields (to finish a
    /// load or an image for a tab in the background).
    fn with_tab<R>(&mut self, i: usize, f: impl FnOnce(&mut BrowserApp) -> R) -> R {
        if i == self.active {
            return f(self);
        }
        let focused = self.address.focused;
        let typed = self.address.text.clone();
        let current = self.stash();
        let mut other = self.tabs[i].take().expect("background tab state");
        // Its first page comes while another tab is in front.
        other.away |= other.page.is_none();
        self.unstash(other);
        self.address.focused = false;
        let r = f(self);
        self.catch_up();
        let other = self.stash();
        self.tabs[i] = Some(other);
        self.unstash(current);
        self.address.set_text(&typed);
        self.address.focused = focused;
        r
    }

    /// Show tab `i`.
    pub fn select_tab(&mut self, i: usize) {
        if i == self.active || i >= self.tabs.len() {
            return;
        }
        if self.page_full {
            self.leave_page_full();
        }
        self.remember_scroll();
        self.suggestions = None;
        self.menu = None;
        self.close_popup();
        let away = self.away;
        let current = self.stash();
        self.tabs[self.active] = Some(current);
        let next = self.tabs[i].take().expect("tab state");
        self.active = i;
        self.address.blur();
        self.unstash(next);
        self.come_to_front(away);
        if let Some(p) = &self.page {
            if self.loading.is_none() {
                let u = p.url.to_string();
                self.address.set_text(&u);
            }
        }
        if let Some(u) = self.remote.as_ref().and_then(|r| r.url.clone()) {
            self.address.set_text(u.as_str());
        }
        self.remote_shown();
        self.relayout_panel();
        self.clamp_scroll();
    }

    /// The active tab's page is the one that is shown, unless all are `away`,
    /// and those in the other tabs hear that they aren't.
    pub(crate) fn come_to_front(&mut self, away: bool) {
        self.set_away(away);
        for i in 0..self.tabs.len() {
            let shown = |t: &TabState| !t.away && t.page.is_some();
            if self.tabs[i].as_ref().is_some_and(shown) {
                self.with_tab(i, |app| app.set_away(true));
            }
        }
    }

    /// Select the next (`1`) or previous (`-1`) tab, wrapping around.
    pub fn cycle_tab(&mut self, delta: i32) {
        let n = self.tabs.len() as i32;
        if n < 2 {
            return;
        }
        let i = (self.active as i32 + delta).rem_euclid(n) as usize;
        self.select_tab(i);
    }

    /// Open a tab next to the active one and show it, loading `url`.
    pub fn open_tab(&mut self, url: Url) {
        if self.room_open_tab(&url, false, None, None) {
            return;
        }
        self.remember_scroll();
        let current = self.stash();
        self.tabs[self.active] = Some(current);
        let at = self.active + 1;
        self.tabs.insert(at, None);
        self.active = at;
        self.address.blur();
        self.unstash(TabState::fresh(
            self.default_zoom(),
            Seat::new(None, 0, None),
        ));
        self.come_to_front(false);
        self.navigate_to(url);
        self.relayout_panel();
    }

    /// Cmd+T / Ctrl+T: a new tab with the address bar ready for typing.
    pub fn open_new_tab(&mut self) {
        self.open_tab(Url::parse(NEW_TAB_URL).expect("new tab url"));
        self.address.set_text("");
        self.focus_address();
    }

    /// Open one of CoGgg's own pages (history, bookmarks) in a new tab,
    /// or reload it if the active tab already shows it.
    pub fn open_internal(&mut self, address: &str) {
        if self.room_open_internal(address) {
            return;
        }
        let Ok(url) = Url::parse(address) else { return };
        if self.page.as_ref().is_some_and(|p| p.url == url) {
            return self.request(NavRequest::Reload);
        }
        self.open_tab(url);
    }

    /// Cmd/Ctrl+click or middle-click on a link: open it in a new tab
    /// behind the active one.
    pub fn open_in_background(&mut self, url: Url) {
        let from = self.initiator();
        self.open_behind(url, None, from);
    }

    fn open_behind(&mut self, url: Url, post: Option<PostData>, from: Option<Asker>) {
        self.open_for_page(frames::Opening {
            url,
            post,
            from,
            front: false,
            window: None,
            name: String::new(),
        });
    }

    /// Close tab `i`; closing the last tab closes the window.
    pub fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if self.tabs.len() == 1 {
            self.quit_requested = true;
            return;
        }
        let url = if i == self.active {
            self.page.as_ref().map(|p| p.url.clone())
        } else {
            self.tabs[i]
                .as_ref()
                .and_then(|t| t.page.as_ref())
                .map(|p| p.url.clone())
        };
        let url = url.or_else(|| {
            let r = if i == self.active {
                self.remote.as_ref()
            } else {
                self.tabs[i].as_ref().and_then(|t| t.remote.as_ref())
            };
            r.and_then(|r| r.url.clone())
        });
        if let Some(u) = url {
            self.closed_tabs.push(u);
            if self.closed_tabs.len() > MAX_CLOSED_TABS {
                self.closed_tabs.remove(0);
            }
        }
        // Its room lets it go.
        if let Some(rooms) = self.rooms.clone() {
            let (id, r) = if i == self.active {
                (self.tab_id, self.remote.take())
            } else {
                let t = self.tabs[i].as_mut();
                (
                    t.as_ref().map_or(0, |t| t.tab_id),
                    t.and_then(|t| t.remote.take()),
                )
            };
            if let Some(r) = r {
                self.end_hosted_of(&rooms, r.room, id);
                rooms.remove_tab(r.room, id);
            }
        }
        if i == self.active {
            self.tabs.remove(i);
            let next = i.min(self.tabs.len() - 1);
            let state = self.tabs[next].take().expect("tab state");
            self.active = next;
            self.address.blur();
            let away = self.away;
            self.unstash(state);
            self.come_to_front(away);
            if let Some(p) = &self.page {
                if self.loading.is_none() {
                    let u = p.url.to_string();
                    self.address.set_text(&u);
                }
            }
            if let Some(u) = self.remote.as_ref().and_then(|r| r.url.clone()) {
                self.address.set_text(u.as_str());
            }
            self.remote_shown();
            self.relayout_panel();
        } else {
            self.tabs.remove(i);
            if i < self.active {
                self.active -= 1;
            }
        }
        self.hover_tab = None;
        self.clamp_scroll();
    }

    /// Cmd+Shift+T / Ctrl+Shift+T: reopen the most recently closed tab.
    pub fn reopen_closed_tab(&mut self) {
        if let Some(u) = self.closed_tabs.pop() {
            self.open_tab(u);
        }
    }

    /// Track the modifier keys (Cmd/Ctrl+click opens a background tab;
    /// Shift+click extends a selection).
    pub fn set_modifiers(&mut self, mods: Mods) {
        self.primary_held = mods.primary();
        self.shift_held = mods.shift;
    }

    /// Middle button: close a tab in the strip, or open a link in a new
    /// background tab.
    pub fn middle_click(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        match self.tab_hit((x, y)) {
            Some(TabHit::Tab(i)) | Some(TabHit::Close(i)) => return self.close_tab(i),
            Some(TabHit::NewTab) => return self.open_new_tab(),
            None => {}
        }
        if self.remote_mouse(crate::room::mouse::MIDDLE, x, y)
            || self.guest_mouse(crate::room::mouse::MIDDLE, x, y)
        {
            return;
        }
        if self.inspect {
            return;
        }
        self.touch();
        if let Some(n) = self.frame_at((x, y)) {
            self.with_frame(n, |app| app.middle_click(x, y));
            return;
        }
        let Some(node) = self.hit((x, y)) else { return };
        if self.other_button(node, 1, "auxclick") {
            return;
        }
        match self.page.as_ref().and_then(|p| p.link_target(node)) {
            Some(Ok(url)) => self.open_in_background(url),
            Some(Err(msg)) => self.status_message = Some(msg),
            None => {}
        }
    }

    /// A press of the middle (1) or right (2) button on the page, for its
    /// scripts: whether they cancel what it does.
    pub(crate) fn other_button(&mut self, node: NodeId, button: u8, last: &str) -> bool {
        if self.script.is_none() {
            return false;
        }
        let mut init = self.mouse_init(self.mouse);
        init.button = button;
        let bit = if button == 2 { 2 } else { 4 };
        let held = init.buttons;
        init.buttons = held | bit;
        self.script_event(node, "mousedown", init.clone());
        // The menu opens at the press, except on Windows.
        let kept = self.script_event(node, last, init.clone());
        init.buttons = held;
        self.script_event(node, "mouseup", init);
        kept
    }

    // ---------------------------------------------------------------- profile

    /// Whether the page shown is bookmarked.
    pub fn is_bookmarked(&self) -> bool {
        match &self.page {
            Some(p) if bookmarkable(p) => self.fetcher.profile().is_bookmarked(p.url.as_str()),
            _ => false,
        }
    }

    /// Cmd+D / Ctrl+D or the star: bookmark the page, or remove its
    /// bookmark.
    pub fn toggle_bookmark(&mut self) {
        let Some(p) = self.page.as_ref().filter(|p| bookmarkable(p)) else {
            return;
        };
        let on = self
            .fetcher
            .profile()
            .toggle_bookmark(p.url.as_str(), &p.title, profile::now());
        self.status_message = Some(if on {
            format!("Bookmarked \"{}\"", p.title)
        } else {
            format!("Removed the bookmark for \"{}\"", p.title)
        });
    }

    /// Say something in the status bar.
    pub fn set_status(&mut self, text: &str) {
        self.status_message = Some(text.to_string());
    }

    /// Cmd+Shift+Backspace / Ctrl+Shift+Backspace: forget history,
    /// cookies and the cache (bookmarks stay).
    pub fn clear_browsing_data(&mut self) {
        self.fetcher.clear_browsing_data();
        self.restart_rooms();
        self.status_message = Some("Cleared history, cookies and the cache".into());
    }

    // ---------------------------------------------------------------- inspector

    pub fn set_inspect(&mut self, on: bool) {
        self.inspect = on;
        if !on {
            self.selected = None;
            self.explanation = None;
        }
        self.panel_scroll = 0.0;
        self.relayout_panel();
        self.clamp_scroll();
    }

    /// Turn on Inspect mode and select the element with this id (headless
    /// `--select`). Returns false if there is no such element.
    /// The middle, in the window, of the first element shown that `selector`
    /// matches; the page is scrolled to it.
    pub fn point_of(&mut self, selector: &str) -> Option<(f32, f32)> {
        let wanted = coggg_engine::css::selector::parse_selector_list(selector)?;
        self.sync_dynamic_state();
        let doc = &self.page.as_ref()?.styled.doc;
        let found: Vec<NodeId> = (doc.live_nodes().into_iter())
            .filter(|n| doc.element(*n).is_some() && wanted.iter().any(|s| s.matches(doc, *n)))
            .collect();
        let layout = &self.rendering()?.layout;
        let shown = found.into_iter().find_map(|n| {
            let part = || layout.inline_rects(n).first().copied();
            let r = layout.find(n).map(|b| b.dims.border_box()).or_else(part);
            r.filter(|r| r.width > 0.0 && r.height > 0.0)
        })?;
        let (x, y) = (shown.x + shown.width / 2.0, shown.y + shown.height / 2.0);
        let view = self.view_rect();
        if y < self.scroll_y || y > self.scroll_y + view.height {
            self.scroll_y = y - view.height / 2.0;
            self.clamp_scroll();
        }
        if x < self.scroll_x || x > self.scroll_x + view.width {
            self.scroll_x = x - view.width / 2.0;
            self.clamp_scroll();
        }
        let page = self.page_rect();
        Some((
            page.x + (x - self.scroll_x) * self.zoom,
            page.y + (y - self.scroll_y) * self.zoom,
        ))
    }

    pub fn select_by_id(&mut self, id: &str) -> bool {
        if !self.inspect {
            self.set_inspect(true);
        }
        let node = self
            .page
            .as_ref()
            .and_then(|p| p.styled.doc.get_element_by_id(id));
        if node.is_none() {
            return false;
        }
        self.rendering();
        self.select(node);
        self.selected.is_some()
    }

    pub fn select(&mut self, node: Option<NodeId>) {
        self.selected = node;
        self.explanation = None;
        if let (Some(n), Some(page), Some((_, r))) = (node, &self.page, &self.rendering) {
            self.explanation = page.styled.explain(r, n);
            self.selected = self.explanation.as_ref().map(|e| e.node);
        }
        self.panel_scroll = 0.0;
        self.relayout_panel();
    }

    fn relayout_panel(&mut self) {
        if !self.inspect {
            self.panel_lines.clear();
            self.panel_rows.clear();
            return;
        }
        self.panel_lines = match &self.explanation {
            Some(e) => panel::build_lines(e),
            None => panel::empty_lines(),
        };
        let w = self.panel_rect().width - 28.0;
        let (rows, h) = panel::layout_rows(&self.panel_lines, w, &self.fonts);
        self.panel_rows = rows;
        self.panel_height = h;
    }

    fn panel_content_rect(&self) -> Rect {
        let pr = self.panel_rect();
        Rect::new(
            pr.x + 14.0,
            pr.y + PANEL_HEADER_H + 6.0,
            pr.width - 28.0,
            pr.height - PANEL_HEADER_H - 6.0,
        )
    }

    fn panel_line_at(&self, (x, y): (f32, f32)) -> Option<usize> {
        let area = self.panel_content_rect();
        if !area.contains(x, y) {
            return None;
        }
        let ly = y - area.y + self.panel_scroll;
        self.panel_rows
            .iter()
            .find(|r| ly >= r.y && ly < r.y + r.h)
            .map(|r| r.line)
    }

    // ---------------------------------------------------------------- input

    fn button_at(&self, p: (f32, f32)) -> Option<Button> {
        if self.no_toolbar() {
            return None;
        }
        [
            Button::Back,
            Button::Forward,
            Button::Reload,
            Button::Inspect,
            Button::Bookmark,
            Button::NewTab,
            Button::Menu,
            Button::Microphone,
        ]
        .into_iter()
        .find(|&b| rect_contains(self.button_rect(b), p))
        .or_else(|| {
            let all = self.extension_buttons();
            let i = all.iter().position(|b| rect_contains(b.1, p));
            i.map(|i| Button::Extension(i as u8))
        })
    }

    fn button_enabled(&self, b: Button) -> bool {
        match b {
            Button::Back => self.nav.history.can_go_back() || self.frame_goes(true),
            Button::Forward => self.nav.history.can_go_forward() || self.frame_goes(false),
            Button::Reload => {
                self.page.is_some() || self.loading.is_some() || self.remote.is_some()
            }
            Button::Inspect | Button::NewTab | Button::Menu | Button::Extension(_) => true,
            Button::Microphone => self.is_heard(),
            Button::Bookmark => {
                self.page.as_ref().is_some_and(bookmarkable)
                    || self
                        .remote
                        .as_ref()
                        .is_some_and(|r| r.url.is_some() && !r.error)
            }
        }
    }

    pub fn press(&mut self, b: Button) {
        if !self.button_enabled(b) {
            return;
        }
        match b {
            Button::Back | Button::Forward => {
                let back = b == Button::Back;
                if self.remote.is_some() && self.frame_goes(back) {
                    let what = match back {
                        true => crate::room::command::BACK,
                        false => crate::room::command::FORWARD,
                    };
                    self.remote_command(what, "");
                    return;
                }
                if let Some(n) = self.frame_to_go(back) {
                    // What a frame showed before comes first.
                    if let Some(f) = self.frames.iter_mut().find(|f| f.node == n) {
                        f.app.press(b);
                    }
                    return;
                }
                self.request(if back {
                    NavRequest::Back
                } else {
                    NavRequest::Forward
                })
            }
            Button::Reload if self.remote.as_ref().is_some_and(|r| r.loading) => {
                self.remote_command(crate::room::command::STOP, "");
            }
            Button::Inspect if self.remote.is_some() => {
                self.remote_command(crate::room::command::INSPECT, "");
            }
            Button::Reload => {
                if self.loading.is_some() {
                    self.stop();
                } else {
                    self.request(NavRequest::Reload);
                }
            }
            Button::Inspect => {
                let on = !self.inspect;
                self.set_inspect(on);
            }
            Button::Bookmark => self.toggle_bookmark(),
            Button::NewTab => self.open_new_tab(),
            Button::Menu => self.toggle_main_menu(),
            Button::Extension(i) => self.press_extension(i as usize),
            Button::Microphone => self.stop_hearing(),
        }
    }

    pub fn mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        if self.menu.is_some() {
            self.menu_hover(x, y);
            self.hover_link = None;
            self.hover_button = None;
            return;
        }
        if self.scroll_grab.is_some() || self.scroll_grab_x.is_some() {
            return self.scroll_bars_drag(x, y);
        }
        if self.suggestions.is_some() && self.drag.is_none() && self.suggestions_hover(x, y) {
            self.hover_link = None;
            self.hover_button = None;
            return;
        }
        let over_popup = self.popup_rect().is_some_and(|r| r.contains(x, y));
        if !over_popup && self.drag.is_none() && self.remote_mouse(crate::room::mouse::MOVE, x, y) {
            self.hover_link = None;
            self.hover_button = None;
            self.hover_tab = None;
            return;
        }
        if self.dropdown.is_some() {
            self.dropdown_hover(x / self.zoom, y / self.zoom);
        }
        match self.drag {
            Some(Field::Address) => {
                let ar = self.address_rect();
                let idx = field_index_at(&self.fonts, &self.address, ar, x);
                self.address.set_cursor(idx, true);
                return;
            }
            Some(Field::Find) => {
                let (fr, ..) = self.find_bar_parts();
                let fonts = &*self.fonts;
                if let Some(b) = self.find.as_mut() {
                    let idx = field_index_at(fonts, &b.field, fr, x);
                    b.field.set_cursor(idx, true);
                }
                return;
            }
            None => {}
        }
        self.page_move(x, y);
    }

    /// The mouse moved over the page.
    pub(crate) fn page_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        if self.guest_mouse(crate::room::mouse::MOVE, x, y) {
            return;
        }
        if let Some(n) = self.frame_press {
            // It has the mouse until the button is let go.
            self.with_frame(n, |app| app.page_move(x, y));
            return;
        }
        if self.within.is_some() {
            if self.scroll_grab.is_some() || self.scroll_grab_x.is_some() {
                return self.scroll_bars_drag(x, y);
            }
            if self.dropdown.is_some() {
                self.dropdown_hover(x / self.zoom, y / self.zoom);
            }
        }
        if self.film_mouse() {
            return;
        }
        let held = self.page_press.is_some() || self.control_press.is_some();
        let over = if held { None } else { self.frame_at((x, y)) };
        // What is in a frame is the business of the page there.
        if over.is_none() || over != self.frame_hover {
            self.tell_move();
        }
        self.hover_frame(over);
        if let Some(press) = self.page_press.as_mut() {
            let moved = (x - press.start.0).abs().max((y - press.start.1).abs());
            if press.dragged || moved >= DRAG_THRESHOLD {
                press.dragged = true;
                let anchor = press.anchor;
                // Dragging past the top or bottom of the page scrolls it.
                let pr = self.page_rect();
                if y < pr.y {
                    self.scroll_by(-(pr.y - y).min(40.0));
                } else if y > pr.bottom() {
                    self.scroll_by((y - pr.bottom()).min(40.0));
                }
                if x < pr.x {
                    self.scroll_across(-(pr.x - x).min(40.0));
                } else if x > pr.right() {
                    self.scroll_across((x - pr.right()).min(40.0));
                }
                let cy = y.clamp(pr.y, pr.bottom() - 1.0);
                let cx = x.clamp(pr.x, pr.right() - 1.0);
                let doc = (
                    (cx - pr.x) / self.zoom + self.scroll_x,
                    (cy - pr.y) / self.zoom + self.scroll_y,
                );
                self.rendering();
                let edited = self.page_press.as_ref().and_then(|p| p.edited);
                if self.script.is_some() {
                    let told = self.page_press.as_ref().is_some_and(|p| p.anchor.is_some());
                    if edited.is_some() || told {
                        self.mark_at((cx, cy), editing::How::Extend, edited);
                    }
                }
                if edited.is_some() {
                    self.hover_link = None;
                    return;
                }
                let focus = self
                    .text_map
                    .as_ref()
                    .and_then(|m| m.position_at(doc.0, doc.1, &*self.fonts));
                if let (Some(a), Some(f)) = (anchor, focus) {
                    self.page_selection = Some((a, f));
                }
                self.hover_link = None;
                return;
            }
        }
        if self.within.is_none() {
            self.hover_button = self.button_at((x, y));
            self.hover_tab = self.tab_hit((x, y));
        }
        self.panel_hover = self.panel_line_at((x, y)).filter(|&l| {
            self.panel_lines
                .get(l)
                .is_some_and(|pl| pl.action.is_some())
        });
        // The find bar covers the page: nothing under it is hovered.
        let over_find_bar = self.find.is_some() && self.find_bar_rect().contains(x, y);
        let node = if over_find_bar {
            None
        } else {
            self.hit((x, y))
        };
        self.hover_node = node;
        self.hover_link = None;
        if let (Some(n), Some(page)) = (node, &self.page) {
            match page.link_target(n) {
                Some(Ok(u)) => self.hover_link = Some(u.to_string()),
                Some(Err(e)) => self.hover_link = Some(e),
                None => {}
            }
        }
        if let Some(n) = over {
            self.hover_link = self
                .with_frame(n, |app| {
                    app.page_move(x, y);
                    app.hover_link.clone()
                })
                .flatten();
        }
    }

    /// The element the page's scripts are told the mouse is over.
    pub(crate) fn pointed_at(&mut self) -> Option<NodeId> {
        let (x, y) = self.mouse;
        if self.inspect || !self.page_rect().contains(x, y) {
            return None;
        }
        if self.find.is_some() && self.find_bar_rect().contains(x, y) {
            return None;
        }
        let hit = self.hit((x, y));
        let doc = &self.page.as_ref()?.styled.doc;
        // What is behind a modal dialog can't be reached.
        hit.map(|n| doc.reachable(n)).or(doc.document_element())
    }

    /// Tell the page's scripts where the mouse is, if any of them listens.
    pub(crate) fn tell_move(&mut self) {
        const KINDS: &str = "pointermove mousemove pointerover mouseover pointerout mouseout pointerenter mouseenter pointerleave mouseleave";
        if self.script.is_none() || !self.script_wants(KINDS) {
            return;
        }
        let node = self.pointed_at();
        if node.is_none() && self.told_mouse.is_none() {
            return;
        }
        let mut init = self.mouse_init(self.mouse);
        let was = self.told_mouse.unwrap_or(self.mouse);
        init.delta = (self.mouse.0 - was.0, self.mouse.1 - was.1);
        self.told_mouse = node.map(|_| self.mouse);
        self.script_pointer(node, init);
    }

    /// A mouse button holds something: the scroll bar, a selection.
    pub fn is_dragging(&self) -> bool {
        self.frame_press.is_some()
            || self.scroll_grab.is_some()
            || self.scroll_grab_x.is_some()
            || self.page_press.is_some()
            || self.control_press.is_some()
            || self.drag.is_some()
    }

    pub fn mouse_position(&self) -> (f32, f32) {
        self.mouse
    }

    pub fn cursor(&self) -> CursorKind {
        if let Some(g) = &self.guest {
            return CursorKind::from_code(g.cursor);
        }
        if let Some(r) = &self.remote {
            if self.menu.is_none() && self.over_room(self.mouse.0, self.mouse.1) {
                return CursorKind::from_code(r.cursor);
            }
        }
        let over_find_field =
            self.find.is_some() && rect_contains(self.find_bar_parts().0, self.mouse);
        let over_find_button = self.find.is_some() && {
            let (_, p, n, c) = self.find_bar_parts();
            [p, n, c].iter().any(|r| rect_contains(*r, self.mouse))
        };
        if self.menu.is_some() || self.scroll_grab.is_some() || self.scroll_grab_x.is_some() {
            return CursorKind::Default;
        }
        if self
            .suggestions
            .as_ref()
            .is_some_and(|s| s.picked.is_some())
            && self.mouse.1 > TOOLBAR_H - 4.0
        {
            return CursorKind::Pointer;
        }
        let dragging_text = self.page_press.as_ref().is_some_and(|p| p.dragged);
        let over_address = self.within.is_none() && self.over_address(self.mouse);
        // What the page asks for, over the page only.
        let asked = (!self.inspect && self.hover_node.is_some())
            .then_some(self.rendering.as_ref())
            .flatten()
            .and_then(|(_, r)| r.styles.get(self.hover_node?))
            .and_then(CursorKind::of_style);
        if over_address || over_find_field || dragging_text {
            CursorKind::Text
        } else if let Some(k) = asked.filter(|_| {
            !over_find_button
                && self.panel_hover.is_none()
                && self.hover_button.is_none()
                && self.hover_tab.is_none()
        }) {
            k
        } else if over_find_button
            || (self.hover_link.is_some() && !self.inspect)
            || self.panel_hover.is_some()
            || self.hover_button.is_some_and(|b| self.button_enabled(b))
            || self.hover_tab.is_some()
        {
            CursorKind::Pointer
        } else if let Some(f) = (self.frames.iter()).find(|f| Some(f.node) == self.frame_hover) {
            f.app.cursor()
        } else if !self.inspect
            && (self.over_page_text(self.mouse)
                || self.hover_node.is_some_and(|n| self.edited_at(n).is_some()))
        {
            CursorKind::Text
        } else {
            CursorKind::Default
        }
    }

    fn over_page_text(&self, p: (f32, f32)) -> bool {
        match (self.to_doc(p), &self.text_map) {
            (Some((x, y)), Some(m)) => m.over_text(x, y),
            _ => false,
        }
    }

    pub fn mouse_down(&mut self, x: f32, y: f32) {
        self.bar_focus = None;
        self.mouse = (x, y);
        self.pressed_button = None;
        if self.menu_press(x, y) || self.suggestions_press(x, y) || self.asking_press(x, y) {
            return;
        }
        // Anywhere else closes what an extension shows; its own button does
        // that by itself.
        let own = matches!(self.button_at((x, y)), Some(Button::Extension(_)));
        if !own && self.popup_rect().is_some_and(|r| !r.contains(x, y)) {
            self.close_popup();
        }
        if self.side_press(x, y) {
            return;
        }
        let over_popup = self.popup_rect().is_some_and(|r| r.contains(x, y));
        if !over_popup && self.remote_mouse(crate::room::mouse::DOWN, x, y) {
            self.suggestions = None;
            return;
        }
        self.suggestions = None;
        // The list over the page may cover the toolbar.
        if self.dropdown.is_some() && self.dropdown_press(x / self.zoom, y / self.zoom) {
            return;
        }
        if let Some(hit) = self.tab_hit((x, y)) {
            match hit {
                TabHit::Tab(i) => self.select_tab(i),
                TabHit::Close(i) => self.close_tab(i),
                TabHit::NewTab => self.open_new_tab(),
            }
            return;
        }
        if let Some(b) = self.button_at((x, y)) {
            self.address.blur();
            self.pressed_button = Some(b);
            self.press(b);
            return;
        }
        let double = self.is_double((x, y));
        let ar = self.address_rect();
        if self.over_address((x, y)) {
            if let Some(b) = self.find.as_mut() {
                b.field.blur();
            }
            if self.address.focused {
                let idx = field_index_at(&self.fonts, &self.address, ar, x);
                if double {
                    self.address.select_word_at(idx);
                } else {
                    self.address.set_cursor(idx, self.shift_held);
                    self.drag = Some(Field::Address);
                }
            } else {
                self.focus_address();
            }
            return;
        }
        if self.find.is_some() && self.find_bar_rect().contains(x, y) {
            self.blur_address();
            let (field, prev, next, close) = self.find_bar_parts();
            if close.contains(x, y) {
                self.close_find();
            } else if prev.contains(x, y) {
                self.find_step(false);
            } else if next.contains(x, y) {
                self.find_step(true);
            } else {
                let shift = self.shift_held;
                let fonts = &*self.fonts;
                let b = self.find.as_mut().unwrap();
                if !b.field.focused {
                    b.field.focus_select_all();
                } else if field.contains(x, y) || x < field.x {
                    let idx = field_index_at(fonts, &b.field, field, x);
                    if double {
                        b.field.select_word_at(idx);
                    } else {
                        b.field.set_cursor(idx, shift);
                        self.drag = Some(Field::Find);
                    }
                }
            }
            return;
        }
        self.page_down(x, y, double);
    }

    /// Whether a press here is the second one of a double click.
    pub(crate) fn is_double(&mut self, at: (f32, f32)) -> bool {
        let was = self.last_click.replace((Instant::now(), at));
        was.is_some_and(|(t, (x, y))| {
            t.elapsed() < DOUBLE_CLICK && (x - at.0).abs() < 4.0 && (y - at.1).abs() < 4.0
        })
    }

    /// A press on the page, the second in a row if `double`.
    pub(crate) fn page_down(&mut self, x: f32, y: f32, double: bool) {
        self.by_keys = false;
        self.mouse = (x, y);
        self.touch();
        if self.guest_mouse(crate::room::mouse::DOWN, x, y) {
            return;
        }
        if self.within.is_some()
            && self.dropdown.is_some()
            && self.dropdown_press(x / self.zoom, y / self.zoom)
        {
            return;
        }
        if self.scroll_bar_press(x, y) {
            return;
        }
        self.blur_address();
        // A click on the page takes the keyboard back from the find field
        // (the bar stays open, like other browsers).
        if let Some(b) = self.find.as_mut() {
            b.field.blur();
        }
        if self.inspect && self.panel_rect().contains(x, y) {
            if let Some(l) = self.panel_line_at((x, y)) {
                if let Some(target) = self.panel_lines.get(l).and_then(|pl| pl.action) {
                    self.select(Some(target));
                }
            }
            return;
        }
        if self.inspect {
            // Inspect mode: a click selects the element, as before.
            if let Some(node) = self.hit((x, y)) {
                self.select(Some(node));
            }
            return;
        }
        if let Some(n) = self.frame_at((x, y)) {
            self.page_selection = None;
            self.focus_frame(Some(n));
            self.frame_press = Some(n);
            let mods = (self.primary_held, self.shift_held);
            self.with_frame(n, |app| {
                (app.primary_held, app.shift_held) = mods;
                app.page_down(x, y, double);
            });
            return;
        }
        let Some((dx, dy)) = self.to_doc((x, y)) else {
            return;
        };
        self.rendering();
        let new_tab = self.primary_held;
        // What is behind a modal dialog can't be reached.
        let node = self.pointed_at();
        self.buttons |= 1;
        if let Some(n) = node {
            let mut init = self.mouse_init((x, y));
            init.detail = 1 + double as u8;
            // A script may keep the press for itself: no focus, no selection.
            if self.script_event(n, "mousedown", init) {
                self.page_press = Some(PagePress {
                    start: (x, y),
                    anchor: None,
                    link: self.page.as_ref().and_then(|p| p.link_target(n)),
                    dragged: false,
                    new_tab,
                    node: Some(n),
                    double,
                    edited: None,
                });
                return;
            }
            self.focus_frame(None);
            let away = self.page.as_mut().map(|p| p.styled.doc.click_away(Some(n)));
            self.opened(&away.unwrap_or_default());
            if self.click_on_control(n, dx, dy) {
                return;
            }
            if let Some(host) = self.edited_at(n) {
                return self.press_edited((x, y), n, host, double);
            }
            if self.press_film(n, dx, dy) {
                // Scripts hear of the click all the same.
                self.page_press = Some(PagePress {
                    start: (x, y),
                    anchor: None,
                    link: None,
                    dragged: false,
                    new_tab: false,
                    node: Some(n),
                    double: false,
                    edited: None,
                });
                return;
            }
        } else {
            self.focus_frame(None);
            self.blur_control();
        }
        let link = node.and_then(|n| self.page.as_ref().and_then(|p| p.link_target(n)));
        let kept = node.is_some_and(|n| self.unmarkable(n));
        if kept {
            // What is marked elsewhere stays as it is.
            self.page_press = Some(PagePress {
                start: (x, y),
                anchor: None,
                link,
                dragged: false,
                new_tab,
                node,
                double,
                edited: None,
            });
            return;
        }
        let pos = self
            .text_map
            .as_ref()
            .and_then(|m| m.position_at(dx, dy, &*self.fonts));
        if double {
            // Double-click selects a word (and never follows a link).
            let word = pos.and_then(|p| self.text_map.as_ref().and_then(|m| m.word_at(p)));
            self.page_selection = word;
            self.mark_at((x, y), editing::How::Word, None);
            self.page_press = Some(PagePress {
                start: (x, y),
                anchor: None,
                link: None,
                dragged: false,
                new_tab: false,
                node,
                double: true,
                edited: None,
            });
            return;
        }
        if self.shift_held {
            // Extend the selection, or from the last plain click if nothing
            // is selected, as other browsers do.
            let anchor = self.page_selection.map(|(a, _)| a).or(self.page_caret);
            if let (Some(a), Some(p)) = (anchor, pos) {
                self.page_selection = Some((a, p));
                self.mark_at((x, y), editing::How::Extend, None);
                self.page_press = Some(PagePress {
                    start: (x, y),
                    anchor: Some(a),
                    link: None,
                    dragged: true,
                    new_tab: false,
                    node: None,
                    double: false,
                    edited: None,
                });
                return;
            }
        }
        // A new press drops the old selection; whether this is a click or
        // a drag is decided when the mouse moves or is released.
        self.page_selection = None;
        self.page_caret = None;
        self.mark_at((x, y), editing::How::Put, None);
        self.page_press = Some(PagePress {
            start: (x, y),
            anchor: pos,
            link,
            dragged: false,
            new_tab,
            node,
            double: false,
            edited: None,
        });
    }

    /// What scripts are told about a press at `at` in the window.
    pub(crate) fn mouse_init(&self, at: (f32, f32)) -> coggg_script::EventInit {
        let pr = self.page_rect();
        coggg_script::EventInit {
            client_x: (at.0 - pr.x) / self.zoom,
            client_y: (at.1 - pr.y) / self.zoom,
            ctrl: self.primary_held,
            shift: self.shift_held,
            buttons: self.buttons,
            detail: 1,
            ..Default::default()
        }
    }

    /// Release the mouse button: ends a text-selection drag, or completes a
    /// click, which follows a link if the press started on one.
    pub fn mouse_up(&mut self) {
        let (x, y) = self.mouse;
        if self.remote_mouse(crate::room::mouse::UP, x, y)
            || self.guest_mouse(crate::room::mouse::UP, x, y)
        {
            return;
        }
        self.drag = None;
        self.scroll_grab = None;
        self.scroll_grab_x = None;
        self.buttons = 0;
        if let Some(n) = self.frame_press.take() {
            self.with_frame(n, |app| app.mouse_up());
            return;
        }
        if let Some(c) = self.control_press.take() {
            return self.release_control(c);
        }
        self.release_film();
        let Some(press) = self.page_press.take() else {
            return;
        };
        // The page's scripts see the click first and may cancel the link.
        if let Some(n) = press.node.filter(|_| self.script.is_some()) {
            let here = if press.dragged {
                self.mouse
            } else {
                press.start
            };
            let mut init = self.mouse_init(here);
            init.detail = 1 + press.double as u8;
            let up = if press.dragged {
                self.pointed_at()
            } else {
                Some(n)
            };
            if let Some(up) = up {
                self.script_event(up, "mouseup", init.clone());
            }
            // What both the press and the release are in was clicked.
            let clicked = up.and_then(|up| {
                let doc = &self.page.as_ref()?.styled.doc;
                let mut at = Some(n);
                while let Some(a) = at {
                    if doc.element(a).is_some() && doc.contains(a, up) {
                        return Some(a);
                    }
                    at = doc.parent(a);
                }
                None
            });
            let edited = press.edited.is_some();
            let selected = press.dragged && (self.page_selection.is_some() || edited);
            let mut kept = false;
            if let Some(c) = clicked.filter(|_| !selected) {
                kept = self.script_event(c, "click", init.clone());
                if press.double {
                    self.script_event(c, "dblclick", init);
                }
            }
            if kept || press.double || edited {
                return;
            }
        }
        if press.dragged {
            return;
        }
        match press.link {
            Some(Ok(url)) if press.new_tab => self.open_in_background(url),
            Some(Ok(url)) => {
                let target = press.node.map(|n| self.link_goes(n));
                match press.node {
                    Some(n) => self.go_from(n, url, None, &target.unwrap_or_default()),
                    None => self.go(url, None, ""),
                }
            }
            Some(Err(msg)) => self.status_message = Some(msg),
            None => {
                self.page_caret = press.anchor;
                if let Some(n) = press.node {
                    self.toggle_details(n);
                }
            }
        }
    }

    /// The `target` of the link that `node` is in.
    pub(crate) fn link_goes(&self, node: NodeId) -> String {
        let doc = self.page.as_ref().map(|p| &p.styled.doc);
        let target = doc.and_then(|doc| {
            let (link, _) = coggg_engine::hit::link_at(doc, node)?;
            let own = doc.element(link)?.attr("target").map(str::to_string);
            own.or_else(|| doc.base_target())
        });
        target.unwrap_or_default()
    }

    /// A click on `node` opens or closes the `<details>` it is the summary
    /// of, if it is one.
    pub(crate) fn toggle_details(&mut self, node: NodeId) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let doc = &mut page.styled.doc;
        let mut cur = Some(node);
        let details = loop {
            let Some(n) = cur else { return };
            let up = doc.parent(n);
            match up {
                Some(d) if doc.tag(d) == Some("details") && doc.first_summary(d) == Some(n) => {
                    break d
                }
                _ => cur = up,
            }
        };
        let name = |doc: &coggg_engine::Document, n| {
            doc.element(n)
                .and_then(|e| e.attr("name"))
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        if doc
            .element(details)
            .is_some_and(|e| e.attr("open").is_some())
        {
            doc.remove_attr(details, "open");
        } else {
            // One of several with the same name closes the others.
            if let Some(group) = name(doc, details) {
                for other in doc.find_all("details") {
                    if other != details && name(doc, other).as_ref() == Some(&group) {
                        doc.remove_attr(other, "open");
                    }
                }
            }
            doc.set_attr(details, "open", "");
        }
        self.page_changed(true);
        self.script_event(details, "toggle", coggg_script::EventInit::default());
    }

    fn clear_page_selection(&mut self) {
        self.page_selection = None;
        self.page_press = None;
        self.control_press = None;
        self.page_caret = None;
    }

    /// The selected page text as it would be copied, if any.
    pub fn page_selection_text(&self) -> Option<String> {
        let (a, b) = self.page_selection?;
        let t = self.text_map.as_ref()?.text(a, b);
        (!t.is_empty()).then_some(t)
    }

    /// Select all of the page's text (Cmd+A with the page focused).
    pub fn select_all_page(&mut self) {
        self.rendering();
        self.page_selection = self.text_map.as_ref().and_then(|m| m.all());
        self.mark_all();
    }

    /// Highlight rectangles of the page selection, in document coordinates.
    pub fn page_selection_rects(&self) -> Vec<Rect> {
        match (self.page_selection, &self.text_map) {
            (Some((a, b)), Some(m)) => m.rects(a, b, &*self.fonts),
            _ => Vec::new(),
        }
    }

    /// The window tells the app whether Shift is held, so a click can
    /// extend a selection.
    pub fn set_shift_held(&mut self, held: bool) {
        self.shift_held = held;
    }

    pub fn wheel(&mut self, dy: f32) {
        self.wheel_both(0.0, dy);
    }

    /// The wheel or two fingers on a touchpad: to the right and down when
    /// positive. A wheel with Shift goes across.
    pub fn wheel_both(&mut self, dx: f32, dy: f32) {
        let (dx, dy) = match self.shift_held && dx == 0.0 {
            true => (dy, 0.0),
            false => (dx, dy),
        };
        self.menu = None;
        if self.primary_held && self.remote.is_some() {
            self.zoom_step(if dy < 0.0 { 1 } else { -1 });
            return;
        }
        if self.remote_wheel(dx, dy) {
            return;
        }
        self.wheel_page((dx, dy));
    }

    /// The wheel turned: whether it did anything.
    fn wheel_page(&mut self, (dx, dy): (f32, f32)) -> bool {
        if let Some(took) = self.guest_wheel(dx, dy) {
            return took;
        }
        let (page_dx, page_dy) = (dx / self.zoom, dy / self.zoom);
        if self.primary_held && self.within.is_none() {
            self.zoom_step(if dy < 0.0 { 1 } else { -1 });
            return true;
        }
        let was = (self.scroll_x, self.scroll_y);
        if let Some(n) = self.frame_at(self.mouse) {
            if self.with_frame(n, |app| app.wheel_page((dx, dy))) == Some(true) {
                return true;
            }
        }
        if self.inspect && self.panel_rect().contains(self.mouse.0, self.mouse.1) {
            let max = (self.panel_height - self.panel_content_rect().height).max(0.0);
            self.panel_scroll = (self.panel_scroll + dy).clamp(0.0, max);
        } else if self.script_wheel(page_dx, page_dy) {
            return true;
        } else {
            // Each way on its own: a table may go across while the page
            // goes down.
            let mut boxes = false;
            if page_dx != 0.0 {
                match self.scroll_box_across(page_dx) {
                    true => boxes = true,
                    false => self.scroll_across(page_dx),
                }
            }
            if page_dy != 0.0 {
                match self.scroll_box(page_dy) {
                    true => boxes = true,
                    false => self.scroll_by(page_dy),
                }
            }
            if boxes {
                return true;
            }
        }
        let (x, y) = self.mouse;
        if self.within.is_some() {
            self.page_move(x, y);
        } else {
            self.mouse_move(x, y);
        }
        (self.scroll_x, self.scroll_y) != was
    }

    /// The wheel turned over the page: whether a script keeps it to itself.
    fn script_wheel(&mut self, dx: f32, dy: f32) -> bool {
        if self.script.is_none() || !self.script_wants("wheel mousewheel") {
            return false;
        }
        let Some(n) = self.pointed_at() else {
            return false;
        };
        let mut init = self.mouse_init(self.mouse);
        init.delta = (dx, dy);
        init.detail = 0;
        self.script_event(n, "wheel", init)
    }

    /// Scroll the scrolling box (`overflow: auto` or `scroll`) under the
    /// mouse, if there is one that can still move that way.
    fn scroll_box(&mut self, dy: f32) -> bool {
        let Some((x, y)) = self.to_doc(self.mouse) else {
            return false;
        };
        let Some(r) = self.rendering() else {
            return false;
        };
        let Some(node) = coggg_engine::hit::scroller_at(&r.layout, x, y, dy) else {
            return false;
        };
        let (offset, max) = r
            .layout
            .scrollers
            .iter()
            .find(|s| s.node == node)
            .map(|s| (s.offset, s.max))
            .unwrap_or((0.0, 0.0));
        let Some(page) = self.page.as_mut() else {
            return false;
        };
        page.styled
            .doc
            .scroll
            .insert(node, (offset + dy).clamp(0.0, max));
        self.rendering = None;
        true
    }

    /// The same from side to side.
    fn scroll_box_across(&mut self, dx: f32) -> bool {
        let Some((x, y)) = self.to_doc(self.mouse) else {
            return false;
        };
        let Some(r) = self.rendering() else {
            return false;
        };
        let Some(node) = coggg_engine::hit::scroller_across(&r.layout, x, y, dx) else {
            return false;
        };
        let at = (r.layout.scrollers.iter())
            .find(|s| s.node == node)
            .map_or(0.0, |s| (s.offset_x + dx).clamp(s.min_x, s.max_x));
        let Some(page) = self.page.as_mut() else {
            return false;
        };
        page.styled.doc.scroll_x.insert(node, at);
        self.rendering = None;
        true
    }

    /// The field that has keyboard focus, if any.
    pub fn focused_field(&self) -> Option<Field> {
        if self.address.focused {
            Some(Field::Address)
        } else if self.find.as_ref().is_some_and(|f| f.field.focused) {
            Some(Field::Find)
        } else {
            None
        }
    }

    /// Use another clipboard (the window passes the system clipboard).
    pub fn set_clipboard(&mut self, clipboard: Box<dyn Clipboard>) {
        self.clipboard = SharedClipboard::new(clipboard);
    }

    /// Give keyboard focus to the address bar (Cmd+L / Ctrl+L or a click).
    pub fn focus_address(&mut self) {
        self.blur_control();
        if let Some(b) = self.find.as_mut() {
            b.field.blur();
        }
        // The new tab page's address says nothing: start empty.
        if self.address.text == NEW_TAB_URL {
            self.address.set_text("");
        }
        self.address.focus_select_all();
    }

    /// Put the address bar back to the current page's address and leave it.
    pub(crate) fn blur_address(&mut self) {
        self.suggestions = None;
        if self.address.focused {
            self.address.blur();
            if let Some(p) = &self.page {
                let u = p.url.to_string();
                self.address.set_text(&u);
            }
        }
    }

    /// Apply an editing key to a focused text field.
    fn edit(&mut self, which: Field, key: &Key, mods: Mods) -> Edit {
        let clip = &mut self.clipboard;
        match which {
            Field::Address => edit_field(&mut self.address, clip, key, mods),
            Field::Find => match self.find.as_mut() {
                Some(b) => edit_field(&mut b.field, clip, key, mods),
                None => Edit::Ignored,
            },
        }
    }

    /// Handle a key press.
    pub fn key(&mut self, key: Key, mods: Mods) {
        if self.guest_key(&key, mods, false) {
            return;
        }
        if self.menu_key(&key) {
            return;
        }
        if self.suggestions_key(&key) || self.asking_key(&key, mods) {
            return;
        }
        if key == Key::Escape && self.popup_of.is_some() {
            return self.close_popup();
        }
        // Escape always gets the page out of the full screen, and the page
        // isn't told of the key.
        if key == Key::Escape && self.remote.is_none() && self.page_is_full() {
            return self.leave_page_full();
        }
        let editing = self.focused_field();
        self.touch();
        let in_frame = self.frame_focus.filter(|_| editing.is_none());
        if self.within.is_some() {
            // The page around has seen to the shortcuts.
            match in_frame {
                Some(n) => self.frame_key(n, key, mods),
                None => self.page_key(key, mods, editing),
            }
            return;
        }
        let in_control = self.focused_app().control_has_text_focus();
        if self.extension_key(&key, mods) {
            return;
        }
        if key == Key::F6 {
            return self.next_region(mods.shift);
        }
        if self.bar_focus.is_some() && self.bar_key(&key, mods) {
            return;
        }
        // Global shortcuts.
        if let Key::Char(c) = &key {
            if mods.primary() {
                match c.to_ascii_lowercase().as_str() {
                    "q" => {
                        self.quit_requested = true;
                        return;
                    }
                    "w" => {
                        let i = self.active;
                        return self.close_tab(i);
                    }
                    "t" if mods.shift => return self.reopen_closed_tab(),
                    "t" => return self.open_new_tab(),
                    "d" => return self.toggle_bookmark(),
                    // In a text it is Redo, except on a Mac.
                    "y" if !in_control || mods.meta => {
                        return self.open_internal("coggg://history")
                    }
                    "n" if mods.shift => return self.run_command(menu::Command::NewPrivateWindow),
                    "n" => return self.open_new_tab(),
                    "j" if mods.shift => return self.open_internal("coggg://downloads"),
                    "," => return self.open_internal("coggg://settings"),
                    "+" | "=" => return self.zoom_step(1),
                    "-" | "_" => return self.zoom_step(-1),
                    "0" => return self.set_zoom_percent(100),
                    // Ctrl+H on Windows and Linux (Cmd+H hides the app on a Mac).
                    "h" if mods.ctrl && !mods.meta => return self.open_internal("coggg://history"),
                    "b" | "o" if mods.shift => return self.open_internal("coggg://bookmarks"),
                    "}" => return self.cycle_tab(1),
                    "{" => return self.cycle_tab(-1),
                    "]" if mods.shift => return self.cycle_tab(1),
                    "[" if mods.shift => return self.cycle_tab(-1),
                    d @ ("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8") => {
                        let i: usize = d.parse().unwrap_or(1);
                        if i <= self.tabs.len() {
                            self.select_tab(i - 1);
                        }
                        return;
                    }
                    "9" => {
                        let last = self.tabs.len() - 1;
                        return self.select_tab(last);
                    }
                    "l" => return self.focus_address(),
                    "f" => return self.open_find(),
                    "p" => return self.print_page(mods.shift),
                    "g" if self.find.is_some() => {
                        return self.find_step(!mods.shift);
                    }
                    "r" => return self.press(Button::Reload),
                    "i" if mods.shift || mods.alt => return self.press(Button::Inspect),
                    "[" => return self.press(Button::Back),
                    "]" => return self.press(Button::Forward),
                    _ => {}
                }
            }
        }
        match key {
            Key::Tab if mods.ctrl => return self.cycle_tab(if mods.shift { -1 } else { 1 }),
            Key::PageDown if mods.ctrl => return self.cycle_tab(1),
            Key::PageUp if mods.ctrl => return self.cycle_tab(-1),
            Key::Backspace | Key::Delete if mods.primary() && mods.shift => {
                self.open_internal("coggg://settings");
                self.status_message =
                    Some("Press \"Clear browsing data\" on this page to confirm".into());
                return;
            }
            Key::F11 => return self.toggle_fullscreen(),
            Key::F5 => return self.press(Button::Reload),
            Key::F12 => return self.press(Button::Inspect),
            // Option/Alt+arrows and Cmd+arrows go Back/Forward only when no
            // field is being edited; in a field they move the caret.
            Key::Left if editing.is_none() && !in_control && (mods.alt || mods.meta) => {
                return self.press(Button::Back)
            }
            Key::Right if editing.is_none() && !in_control && (mods.alt || mods.meta) => {
                return self.press(Button::Forward)
            }
            _ => {}
        }
        if self.remote_key(&key, mods, false) {
            return;
        }
        match in_frame {
            Some(n) => self.frame_key(n, key, mods),
            None => self.page_key(key, mods, editing),
        }
    }

    fn frame_key(&mut self, n: NodeId, key: Key, mods: Mods) {
        let place = self.key_place.clone();
        self.with_frame(n, |app| {
            app.key_place = place;
            app.key(key, mods)
        });
    }

    /// A key for the page, or for the field that has the keyboard.
    fn page_key(&mut self, key: Key, mods: Mods, editing: Option<Field>) {
        self.by_keys = true;
        // Keys on the page (not the address or find field) go to its
        // scripts first; a script can cancel the key's default action.
        if editing.is_none() && self.script.is_some() {
            {
                let name = key_name(&key, &self.key_place.0);
                if !name.is_empty() {
                    let init = coggg_script::EventInit {
                        key: name,
                        code: self.key_place.0.clone(),
                        repeat: self.key_place.1,
                        shift: mods.shift,
                        ctrl: mods.ctrl,
                        alt: mods.alt,
                        meta: mods.meta,
                        ..Default::default()
                    };
                    let types = matches!(key, Key::Char(_) | Key::Space | Key::Enter);
                    let mut kept = self.key_event("keydown", &init);
                    if !kept && types && !mods.ctrl && !mods.meta {
                        kept = self.key_event("keypress", &init);
                    }
                    if !kept {
                        self.key_default(key, mods, None);
                    }
                    if !self.keys_released {
                        self.key_event("keyup", &init);
                    }
                    return;
                }
            }
        }
        self.key_default(key, mods, editing);
    }

    /// A key was let go. Only for hosts that set [`BrowserApp::keys_released`].
    pub fn key_up(&mut self, key: Key, mods: Mods) {
        if self.remote_key(&key, mods, true) || self.guest_key(&key, mods, true) {
            return;
        }
        if let Some(n) = self.frame_focus.filter(|_| self.focused_field().is_none()) {
            let place = self.key_place.clone();
            self.with_frame(n, |app| {
                app.key_place = place;
                app.key_up(key, mods)
            });
            return;
        }
        if self.script.is_none() || self.focused_field().is_some() || self.menu.is_some() {
            return;
        }
        let name = key_name(&key, &self.key_place.0);
        if !name.is_empty() {
            let init = coggg_script::EventInit {
                key: name,
                code: self.key_place.0.clone(),
                shift: mods.shift,
                ctrl: mods.ctrl,
                alt: mods.alt,
                meta: mods.meta,
                ..Default::default()
            };
            self.key_event("keyup", &init);
        }
    }

    /// The window has the keyboard now, or has it no longer.
    pub fn window_focus(&mut self, on: bool) {
        if let Some(n) = self.frame_focus {
            self.with_frame(n, |app| app.window_focus(on));
            return;
        }
        if self.guest_input(crate::room::ToRoom::Focus { on }) {
            return;
        }
        let kind = if on { "focus" } else { "blur" };
        self.window_event(kind);
    }

    /// Tell the page's scripts about a key, wherever the focus is now.
    fn key_event(&mut self, kind: &str, init: &coggg_script::EventInit) -> bool {
        let focus = self.control_focus.as_ref().map(|f| f.node);
        let body = || self.page.as_ref().and_then(|p| p.styled.doc.body());
        match focus.or(self.script_focus).or_else(body) {
            Some(t) => self.script_event(t, kind, init.clone()),
            None => false,
        }
    }

    /// What a key does by itself.
    fn key_default(&mut self, key: Key, mods: Mods, editing: Option<Field>) {
        let listed = self.dropdown.is_some();
        if editing.is_none() && key == Key::Escape && !listed && self.close_topmost() {
            return;
        }
        // With the page focused, Copy and Select All act on the page text;
        // in a field they edit the field (below).
        if let (Key::Char(c), true) = (&key, mods.primary()) {
            if editing.is_none() && (self.edited().is_some() || !self.control_has_text_focus()) {
                match c.to_ascii_lowercase().as_str() {
                    "c" => return self.page_clip("copy", false),
                    "x" if self.script.is_some() => return self.page_clip("cut", false),
                    "v" if self.script.is_some() => return self.page_clip("paste", mods.shift),
                    "a" if self.edited().is_some() => {
                        self.edit_key(&key, mods);
                        return;
                    }
                    "a" => return self.select_all_page(),
                    _ => {}
                }
            }
        }
        if editing.is_none() && self.edit_key(&key, mods) {
            return;
        }
        if editing.is_none() && (self.film_key(&key, mods) || self.control_key(&key, mods)) {
            return;
        }
        match editing {
            Some(Field::Address) => {
                match self.edit(Field::Address, &key, mods) {
                    Edit::Changed => self.update_suggestions(),
                    Edit::Enter => self.go_address(),
                    Edit::Escape => self.blur_address(),
                    _ => {}
                }
                return;
            }
            Some(Field::Find) => {
                match self.edit(Field::Find, &key, mods) {
                    Edit::Changed => self.refresh_find(true),
                    Edit::Enter => self.find_step(!mods.shift),
                    Edit::Escape => self.close_find(),
                    _ => {}
                }
                return;
            }
            None => {}
        }
        let page_h = self.view_rect().height;
        match key {
            Key::Up => self.scroll_by(-SCROLL_STEP),
            Key::Down => self.scroll_by(SCROLL_STEP),
            Key::Left => self.scroll_across(-SCROLL_STEP),
            Key::Right => self.scroll_across(SCROLL_STEP),
            Key::PageUp => self.scroll_by(-(page_h - 40.0)),
            Key::PageDown => self.scroll_by(page_h - 40.0),
            Key::Space if mods.shift => self.scroll_by(-(page_h - 40.0)),
            Key::Space => self.scroll_by(page_h - 40.0),
            Key::Home => self.scroll_y = 0.0,
            Key::End => {
                self.scroll_y = self.max_scroll();
            }
            Key::Backspace if mods.shift => self.ask_press(Button::Forward),
            Key::Backspace => self.ask_press(Button::Back),
            Key::Enter if self.find.is_some() => self.find_step(!mods.shift),
            Key::Escape => {
                if self.loading.is_some() || self.images_pending() > 0 {
                    self.stop();
                } else if self.find.is_some() {
                    self.close_find();
                } else if self.selected.is_some() {
                    self.select(None);
                }
            }
            _ => {}
        }
    }

    /// Press a button of the toolbar, from the page or a frame of it.
    fn ask_press(&mut self, b: Button) {
        match self.within.as_mut() {
            Some(w) => w.up.push(frames::Up::Press(b)),
            None => self.press(b),
        }
    }

    // ---------------------------------------------------------------- find

    /// Open the find bar (Cmd+F / Ctrl+F), or focus it and select its text
    /// if it is already open.
    pub fn open_find(&mut self) {
        if self.remote_command(crate::room::command::FIND, "") {
            return;
        }
        self.blur_address();
        self.blur_control();
        let serial = self.page_serial;
        let bar = self.find.get_or_insert_with(|| FindBar {
            field: TextField::default(),
            matches: Vec::new(),
            current: None,
            page_serial: serial,
        });
        bar.field.focus_select_all();
    }

    /// Close the find bar (Esc), drop its highlights and give the keyboard
    /// back to the page.
    pub fn close_find(&mut self) {
        self.find = None;
    }

    /// Search the current layout again. `query_changed` means the user
    /// edited the query: start from the first match at or below the top of
    /// the view and scroll to it. Otherwise (new layout after a resize or an
    /// image load) keep the same match active and leave the scroll alone; a
    /// different document starts over without scrolling.
    fn refresh_find(&mut self, query_changed: bool) {
        let Some(bar) = self.find.as_ref() else {
            return;
        };
        let Some((_, r)) = self.rendering.as_ref() else {
            return;
        };
        let new_doc = bar.page_serial != self.page_serial;
        let matches = find_text(&r.layout, &*self.fonts, &bar.field.text);
        let current = if matches.is_empty() {
            None
        } else if query_changed || new_doc || bar.current.is_none() {
            let top = self.scroll_y;
            Some(
                matches
                    .iter()
                    .position(|m| m.bounds().bottom() > top)
                    .unwrap_or(0),
            )
        } else {
            bar.current.map(|c| c.min(matches.len() - 1))
        };
        let serial = self.page_serial;
        let bar = self.find.as_mut().unwrap();
        bar.matches = matches;
        bar.current = current;
        bar.page_serial = serial;
        if query_changed {
            self.scroll_to_current_match();
        }
    }

    /// Move to the next (or previous) match, wrapping around, and scroll it
    /// into view.
    pub fn find_step(&mut self, forward: bool) {
        let what = if forward {
            crate::room::command::FIND_NEXT
        } else {
            crate::room::command::FIND_PREV
        };
        if self.remote_command(what, "") {
            return;
        }
        self.rendering();
        let Some(bar) = self.find.as_mut() else {
            return;
        };
        let n = bar.matches.len();
        if n == 0 {
            return;
        }
        bar.current = Some(match (bar.current, forward) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(c), true) => (c + 1) % n,
            (Some(c), false) => (c + n - 1) % n,
        });
        self.scroll_to_current_match();
    }

    fn scroll_to_current_match(&mut self) {
        let Some(b) = self
            .find
            .as_ref()
            .and_then(|f| f.current.map(|c| f.matches[c].bounds()))
        else {
            return;
        };
        let view_h = self.view_rect().height;
        // Keep clear of the find bar at the top of the page area.
        let top = self.scroll_y + 52.0;
        let bottom = self.scroll_y + view_h - 8.0;
        if b.y < top || b.bottom() > bottom {
            self.scroll_y = b.y - view_h / 3.0;
            self.clamp_scroll();
        }
        let view_w = self.view_rect().width;
        if b.x < self.scroll_x || b.right() > self.scroll_x + view_w {
            self.scroll_x = b.x - view_w / 3.0;
            self.clamp_scroll();
        }
    }

    fn find_bar_rect(&self) -> Rect {
        let pr = self.page_rect();
        let w = 380.0f32.min(pr.width - 16.0);
        Rect::new(pr.right() - w - 8.0, pr.y + 8.0, w, 36.0)
    }

    /// Parts of the find bar: (text field, previous, next, close).
    fn find_bar_parts(&self) -> (Rect, Rect, Rect, Rect) {
        let r = self.find_bar_rect();
        let close = Rect::new(r.right() - 32.0, r.y + 4.0, 28.0, 28.0);
        let next = Rect::new(close.x - 30.0, r.y + 4.0, 28.0, 28.0);
        let prev = Rect::new(next.x - 30.0, r.y + 4.0, 28.0, 28.0);
        let field_w = (prev.x - 90.0 - (r.x + 8.0)).max(60.0);
        let field = Rect::new(r.x + 6.0, r.y + 4.0, field_w, 28.0);
        (field, prev, next, close)
    }

    /// Number of the page's images still loading.
    pub fn images_pending(&self) -> usize {
        self.page.as_ref().map(|p| p.images.pending()).unwrap_or(0)
    }

    /// Stop loading the page's remaining images: they show their alt text.
    pub fn stop_images(&mut self) {
        self.pending_images = None;
        // Any result still on its way belongs to an older generation now.
        self.generation = next_generation();
        self.page_generation = self.generation;
        if let Some(p) = self.page.as_mut() {
            for e in p.images.all_mut() {
                if e.status == ImageStatus::Pending {
                    e.status = ImageStatus::Failed("loading was stopped".into());
                }
            }
        }
        self.rendering = None;
        self.images_news = true;
        self.status_message = Some("Stopped loading images".into());
    }

    /// Generation of the page now shown; image work for any other
    /// generation is stale and can be abandoned.
    /// Bring the page's interaction state (`:hover`, `:active`, `:focus`,
    /// `:target`) up to date; restyles only when a selector can see it.
    pub fn sync_dynamic_state(&mut self) {
        let hover_el = if self.inspect { None } else { self.hover_node };
        let held = self.page_press.is_some() || self.control_press.is_some();
        let control = self.control_focus.as_ref().map(|f| f.node);
        let focus = control.or(self.script_focus);
        let shown = control.is_some() || self.by_keys || self.edited().is_some();
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let doc = &page.styled.doc;
        let hover = hover_el.and_then(|n| doc.element_or_parent(n));
        let state = coggg_engine::dom::DynamicState {
            hover,
            active: if held { hover } else { None },
            focus,
            focus_visible: focus.is_some() && shown,
            target: page.url.fragment().map(str::to_string),
            design: doc.state.design,
        };
        if page.styled.doc.state == state {
            return;
        }
        self.sync_clock();
        let Some(page) = self.page.as_mut() else {
            return;
        };
        if page.styled.set_dynamic_state(state) {
            self.rendering = None;
        }
    }

    /// The address of the page shown in the active tab.
    pub fn current_url(&self) -> Option<Url> {
        if let Some(r) = &self.remote {
            return r.url.clone();
        }
        self.page.as_ref().map(|p| p.url.clone())
    }

    pub fn page_generation(&self) -> u64 {
        self.page_generation
    }

    pub fn window_title(&self) -> String {
        if let Some(r) = &self.remote {
            let t = if r.title.is_empty() {
                r.url.as_ref().map(|u| u.to_string()).unwrap_or_default()
            } else {
                r.title.clone()
            };
            return if self.private {
                format!("{t} - CoGgg (private)")
            } else {
                format!("{t} - CoGgg")
            };
        }
        match &self.page {
            Some(p) if self.private => format!("{} - CoGgg (private)", p.title),
            Some(p) => format!("{} - CoGgg", p.title),
            None if self.private => "CoGgg (private)".into(),
            None => "CoGgg".into(),
        }
    }

    pub fn status_text(&self) -> String {
        let downloads = self.fetcher.active_downloads();
        if let Some(l) = self.loading.as_ref().filter(|_| downloads.is_empty()) {
            return format!("Loading {}…", omnibox::display_address(&l.url));
        }
        if let Some(h) = &self.hover_link {
            return h.clone();
        }
        if let Some(Button::Extension(i)) = self.hover_button {
            return self.extension_title(i as usize).unwrap_or_default();
        }
        if let Some(d) = downloads.last() {
            let more = match downloads.len() {
                1 => String::new(),
                n => format!(" and {} more", n - 1),
            };
            let stop = if self.loading.is_some() {
                " · press Esc to stop"
            } else {
                ""
            };
            return format!("Downloading {}{more}{stop}", d.label());
        }
        let pending = self.images_pending();
        if pending > 0 && self.status_message.is_none() {
            return format!("Loading images ({pending} left) · press Esc to stop");
        }
        if let Some(m) = &self.status_message {
            return m.clone();
        }
        match &self.page {
            Some(p) if p.is_error() => format!("Could not load {}", p.url),
            Some(p) if p.url.as_str() == NEW_TAB_URL => String::new(),
            Some(p) => {
                let mut s = omnibox::display_address(&p.url);
                if let Some(code) = p.status {
                    if code != 200 {
                        s.push_str(&format!("  ·  HTTP {code}"));
                    }
                }
                s
            }
            None => String::new(),
        }
    }

    // ---------------------------------------------------------------- drawing

    pub fn draw(&mut self, canvas: &mut Canvas) {
        self.hide_others();
        self.place_frames();
        self.run_page_scripts();
        self.sync_dynamic_state();
        self.check_page_full();
        let (w, h) = canvas.logical_size();
        if (w - self.width).abs() > 0.5 || (h - self.height).abs() > 0.5 {
            self.set_size(w, h);
        }
        canvas.clear(rgb(0xffffff));
        let scale = canvas.scale;
        self.scale = scale;
        canvas.scale = scale * self.zoom;
        if self.remote.is_some() {
            canvas.scale = scale;
            self.draw_remote(canvas);
        } else {
            self.draw_page(canvas);
            canvas.scale = scale;
            self.draw_scroll_bar(canvas);
            self.draw_find_bar(canvas);
        }
        if self.room.is_some() {
            // The window draws the rest.
            if self.inspect {
                self.draw_panel(canvas);
            }
            self.draw_status(canvas);
            self.draw_preedit(canvas);
            return;
        }
        if self.page_full || self.page_only {
            self.draw_popup(canvas);
            self.draw_preedit(canvas);
            self.draw_asking(canvas);
            return;
        }
        self.draw_toolbar(canvas);
        self.draw_tab_strip(canvas);
        if self.inspect && self.remote.is_none() {
            self.draw_panel(canvas);
        }
        self.draw_side(canvas);
        if self.remote.is_none() {
            self.draw_status(canvas);
        }
        self.draw_popup(canvas);
        self.draw_preedit(canvas);
        self.draw_suggestions(canvas);
        self.draw_asking(canvas);
        self.draw_menu(canvas);
        self.draw_tooltip(canvas);
    }

    /// What the toolbar button under the pointer does, and its keys (5.3:
    /// the buttons have icons, not words).
    fn draw_tooltip(&self, canvas: &mut Canvas) {
        if self.menu.is_some() || self.suggestions.is_some() || self.sheet.is_some() {
            return;
        }
        let Some(b) = self.hover_button else { return };
        let mac = cfg!(target_os = "macos");
        let key = |k: &str| {
            if mac {
                format!("⌘{k}")
            } else {
                format!("Ctrl+{k}")
            }
        };
        let text = match b {
            Button::Back => "Back".to_string(),
            Button::Forward => "Forward".to_string(),
            Button::Reload if self.loading.is_some() => "Stop loading  Esc".to_string(),
            Button::Reload => format!("Reload  {}", key("R")),
            Button::NewTab => format!("New tab  {}", key("T")),
            Button::Bookmark if self.is_bookmarked() => "Remove bookmark".to_string(),
            Button::Bookmark => format!("Bookmark this page  {}", key("D")),
            Button::Inspect if self.inspect => "Stop inspecting  F12".to_string(),
            Button::Inspect => "Inspect: click anything to see why  F12".to_string(),
            Button::Menu => "Menu".to_string(),
            _ => return,
        };
        let all = Rect::new(0.0, 0.0, self.width, self.height);
        theme::tooltip(canvas, &self.fonts, &text, self.button_rect(b), all);
    }

    /// Draw the page in its own pixels (the canvas is scaled by the zoom).
    fn draw_page(&mut self, canvas: &mut Canvas) {
        self.place_frames();
        let pr = self.view_rect();
        self.rendering();
        // From here on, what is new is so for the next picture.
        self.news = false;
        let scroll = self.scroll_y;
        // Of a page in a frame, what can be seen of the frame.
        let seen = self.seen_rect();
        let z = self.zoom;
        let window = Rect::new(seen.x / z, seen.y / z, seen.width / z, seen.height / z);
        let Some((rw, r)) = self.rendering.take() else {
            let f = FontSpec {
                size: 15.0,
                bold: false,
                mono: false,
                italic: false,
                serif: false,
                ..FontSpec::PLAIN
            };
            let msg = if self.loading.is_some() {
                "Loading…"
            } else {
                ""
            };
            canvas.draw_text(
                &self.fonts,
                msg,
                pr.x + 20.0,
                pr.y + 40.0,
                f,
                rgb(0x64748b),
                pr,
            );
            return;
        };
        let dl = &r.display;
        let with_bar = Rect::new(pr.x, pr.y, pr.width + SCROLLBAR_W / self.zoom, pr.height);
        if self.within.is_none() {
            canvas.fill_rect(with_bar, dl.canvas, with_bar);
        } else if dl.painted {
            canvas.fill_rect(window, dl.canvas, window);
        }
        // The page of a window moves by whole pixels of the screen.
        let s = canvas.scale;
        let moved = |v: f32| (v * s).round() as i32;
        let steps = (moved(self.scroll_x), moved(scroll));
        let whole = self.within.is_none();
        let (ox, oy) = match whole {
            true => (pr.x - steps.0 as f32 / s, pr.y - steps.1 as f32 / s),
            false => (pr.x - self.scroll_x, pr.y - scroll),
        };
        let mut brush = paint::Brush {
            ox,
            oy,
            window,
            elapsed_ms: self
                .anim_clock
                .map_or(0, |c| c.elapsed().as_millis() as u64),
            next_frame: None,
            stretch: None,
        };
        match whole {
            true => self.draw_flow(canvas, dl, steps, &mut brush),
            false => self.draw_items(canvas, dl, &dl.items, &mut brush),
        }
        // Fixed boxes (2.0) are painted last and don't scroll.
        (brush.ox, brush.oy) = (pr.x, pr.y);
        self.draw_items(canvas, dl, &dl.fixed, &mut brush);
        let next_frame = brush.next_frame;

        let pr = window;
        // Page text selection.
        if let (Some((a, b)), Some(m)) = (self.page_selection, &self.text_map) {
            for rr in m.rects(a, b, &*self.fonts) {
                let rr = Rect::new(rr.x + ox, rr.y + oy, rr.width, rr.height);
                if rr.intersects(&pr) {
                    canvas.fill_rect(rr, rgba(0x3b82f6, 80), pr);
                }
            }
        }

        self.draw_marks(canvas);

        // Find-in-page highlights: every match, the active one stronger.
        // They are in document coordinates, so they move with scrolling.
        if let Some(bar) = &self.find {
            for (i, m) in bar.matches.iter().enumerate() {
                let active = bar.current == Some(i);
                for r in &m.rects {
                    let rr = Rect::new(r.x + ox, r.y + oy, r.width, r.height);
                    if !rr.intersects(&pr) {
                        continue;
                    }
                    if active {
                        canvas.fill_rect(rr, rgba(0xf97316, 150), pr);
                        canvas.stroke_rect(rr, rgb(0xc2410c), 1.0, pr);
                    } else {
                        canvas.fill_rect(rr, rgba(0xfacc15, 120), pr);
                    }
                }
            }
        }

        // Inspect overlays: hover outline, then the selected element.
        if self.inspect {
            if let Some(h) = self.hover_node.filter(|&h| Some(h) != self.selected) {
                let boxes = match r.layout.find(h) {
                    Some(b) => vec![b.dims.border_box()],
                    None => r.layout.inline_rects(h),
                };
                for b in boxes {
                    let rr = Rect::new(b.x + ox, b.y + oy, b.width, b.height);
                    canvas.stroke_rect(rr, rgba(0x2563eb, 200), 1.0, pr);
                }
            }
            if let Some(e) = &self.explanation {
                draw_highlight(canvas, &self.fonts, e, ox, oy, pr);
            }
        }
        self.draw_form_overlay(canvas, &r, ox, oy, pr);
        self.rendering = Some((rw, r));
        let theirs = self.frames.iter().filter_map(|f| {
            // One that can't be seen wasn't drawn, and needn't be.
            let seen = f.app.seen_rect();
            let there = seen.width > 0.0 && seen.height > 0.0;
            f.app.next_frame_in().filter(|_| there)
        });
        let theirs = theirs.map(|d| d.as_millis() as u64);
        self.next_frame_ms = next_frame.into_iter().chain(theirs).min();
        self.drawn_at = Instant::now();
        // It may show something else now, or another part of it.
        self.rest = None;
    }

    fn draw_toolbar(&self, canvas: &mut Canvas) {
        let bar = Rect::new(0.0, 0.0, self.width, TOOLBAR_H);
        theme::frame(canvas, bar, self.private);
        // Under the toolbar: the glow while a page loads, a hairline at rest.
        if self.loading.is_some() {
            let line = Rect::new(0.0, TOOLBAR_H - 3.0, self.width, 3.0);
            theme::glow(canvas, line, 0.0, bar);
        } else if self.tabs.len() < 2 {
            canvas.fill_rect(
                Rect::new(0.0, TOOLBAR_H - 1.0, self.width, 1.0),
                theme::c(theme::pal::line()),
                bar,
            );
        }
        // Back, forward and reload share one pill; the rest share another.
        let back = self.button_rect(Button::Back);
        let reload = self.button_rect(Button::Reload);
        let nav = Rect::new(back.x - 3.0, 6.0, reload.right() - back.x + 6.0, 36.0);
        theme::card(canvas, nav, 18.0, bar);
        let new_tab = self.button_rect(Button::NewTab);
        let menu = self.button_rect(Button::Menu);
        let tools = Rect::new(new_tab.x - 3.0, 6.0, menu.right() - new_tab.x + 6.0, 36.0);
        theme::card(canvas, tools, 18.0, bar);
        let bookmarked = self.is_bookmarked();
        for (b, icon) in [
            (Button::Back, theme::Icon::Back),
            (Button::Forward, theme::Icon::Forward),
            (
                Button::Reload,
                if self.loading.is_some() {
                    theme::Icon::Stop
                } else {
                    theme::Icon::Reload
                },
            ),
            (Button::NewTab, theme::Icon::Plus),
            (
                Button::Bookmark,
                if bookmarked {
                    theme::Icon::StarFilled
                } else {
                    theme::Icon::Star
                },
            ),
            (Button::Inspect, theme::Icon::Inspect),
            (Button::Menu, theme::Icon::Menu),
        ] {
            let r = self.button_rect(b);
            let enabled = self.button_enabled(b);
            let over = enabled && self.hover_button == Some(b);
            let dot = Rect::new(r.x + 2.0, r.y + 2.0, r.width - 4.0, r.height - 4.0);
            // New tab, and Inspect while it is on, glow; the rest get a
            // soft disc under the pointer.
            let lit = b == Button::NewTab || (b == Button::Inspect && self.inspect);
            if lit {
                theme::lift(canvas, dot, 14.0, 8.0, if over { 90 } else { 50 }, bar);
                theme::glow_with(canvas, dot, 14.0, if over { 255 } else { 235 }, bar);
            } else if over {
                canvas.rounded_rect(dot, 14.0, theme::c(theme::pal::soft()), None);
            }
            if self.bar_focus == Some(b) {
                // The keyboard is here: a ring that can be seen.
                theme::focus_ring(canvas, dot, 14.0);
            }
            let color = if !enabled {
                theme::c(theme::pal::ink_off())
            } else if lit {
                rgb(0xffffff)
            } else if b == Button::Bookmark && bookmarked {
                theme::c(theme::pal::star())
            } else if over {
                theme::c(theme::pal::accent())
            } else {
                theme::c(theme::pal::ink())
            };
            theme::icon(canvas, icon, r, 18.0, color, bar);
        }

        self.draw_extension_buttons(canvas, bar);

        // The address bar: a white card; a violet ring while it is typed in.
        let ar = self.address_rect();
        let focused = self.address.focused;
        if focused {
            theme::lift(canvas, ar, 16.0, 16.0, 60, bar);
            canvas.rounded_rect(ar, 16.0, theme::c(theme::pal::card()), None);
            theme::focus_ring(canvas, ar, 16.0);
            draw_field(canvas, &self.fonts, &self.address, ar);
            if self.address.text.is_empty() {
                self.draw_address_hint(canvas, ar);
            }
        } else {
            theme::card(canvas, ar, 16.0, bar);
            if self.over_address(self.mouse) {
                canvas.rounded_rect(ar, 16.0, rgba(theme::pal::soft(), 110), None);
            }
            self.draw_address(canvas, ar);
        }

        // Somebody hears the microphone.
        if self.is_heard() {
            let r = self.button_rect(Button::Microphone);
            let over = self.hover_button == Some(Button::Microphone);
            let ring = self.bar_focus == Some(Button::Microphone);
            let fill = if over { rgb(0xffd1dc) } else { rgb(0xffe4ea) };
            canvas.rounded_rect(r, 16.0, fill, Some(theme::c(theme::pal::danger())));
            if ring {
                theme::focus_ring(canvas, r, 16.0);
            }
            let dot = Rect::new(r.x + 12.0, r.y + 11.0, 10.0, 10.0);
            canvas.rounded_rect(dot, 5.0, theme::c(theme::pal::danger()), None);
            let f = FontSpec {
                size: 13.0,
                bold: true,
                ..FontSpec::PLAIN
            };
            let text = if over { "Stop mic" } else { "Mic is on" };
            canvas.draw_text(
                &self.fonts,
                text,
                r.x + 28.0,
                r.y + 21.0,
                f,
                rgb(0x9f1239),
                bar,
            );
        }
    }

    fn draw_address_hint(&self, canvas: &mut Canvas, ar: Rect) {
        canvas.draw_text(
            &self.fonts,
            "Search or type an address",
            ar.x + 14.0,
            ar.y + 21.0,
            FIELD_FONT,
            theme::c(theme::pal::ink_faint()),
            ar,
        );
        // How to get here from the keyboard.
        let keys = if cfg!(target_os = "macos") {
            "⌘ L"
        } else {
            "Ctrl L"
        };
        theme::chip(
            canvas,
            &self.fonts,
            keys,
            ar.right() - 8.0,
            ar.y + ar.height / 2.0,
            theme::pal::soft(),
            theme::pal::ink_soft(),
            ar,
        );
    }

    /// The address when it isn't being edited: the site's badge and name
    /// first, the rest quieter, and a word on how safe the connection is.
    fn draw_address(&self, canvas: &mut Canvas, ar: Rect) {
        let mid = ar.y + ar.height / 2.0;
        let mut right = ar.right() - 8.0;
        if self.private {
            let r = theme::chip(
                canvas,
                &self.fonts,
                "Private",
                right,
                mid,
                0x2e1065,
                0xffffff,
                ar,
            );
            right = r.x - 6.0;
        }
        let shown = match &self.page {
            Some(p) if self.loading.is_none() => {
                let chip = match (p.url.scheme(), p.is_error()) {
                    ("https", false) => Some(("Secure", theme::LIME, theme::LIME_INK)),
                    ("http", _) => Some(("Not secure", theme::WARN, theme::WARN_INK)),
                    _ => None,
                };
                if let Some((t, bg, fg)) = chip {
                    let r = theme::chip(canvas, &self.fonts, t, right, mid, bg, fg, ar);
                    right = r.x - 6.0;
                }
                omnibox::display_address(&p.url)
            }
            _ => self.address.text.clone(),
        };
        if shown.is_empty() || shown == NEW_TAB_URL {
            return self.draw_address_hint(canvas, ar);
        }
        // Everything but the site's name is quieter.
        let start = shown.find("://").map_or(0, |i| i + 3);
        let end = shown[start..]
            .find(['/', '?', '#'])
            .map_or(shown.len(), |i| start + i);
        let site = shown[start..end].trim_start_matches("www.").to_string();
        let mut x = ar.x + 10.0;
        if !site.is_empty() {
            let b = Rect::new(x, mid - 10.0, 20.0, 20.0);
            theme::badge(canvas, &self.fonts, b, &site, &site, ar);
            x = b.right() + 8.0;
        }
        let shown = omnibox::fit(&self.fonts, &shown, &FIELD_FONT, right - x - 4.0);
        let start = shown.find("://").map_or(0, |i| i + 3);
        let end = shown[start..]
            .find(['/', '?', '#'])
            .map_or(shown.len(), |i| start + i);
        let bold = FontSpec {
            bold: true,
            ..FIELD_FONT
        };
        let mut at = x;
        for (part, font, color) in [
            (&shown[..start], FIELD_FONT, theme::pal::ink_faint()),
            (&shown[start..end], bold, theme::pal::ink()),
            (&shown[end..], FIELD_FONT, theme::pal::ink_faint()),
        ] {
            canvas.draw_text(&self.fonts, part, at, ar.y + 21.0, font, rgb(color), ar);
            at += self.fonts.width(part, &font);
        }
    }

    fn draw_tab_strip(&self, canvas: &mut Canvas) {
        if self.tabs.len() < 2 {
            return;
        }
        let strip = Rect::new(0.0, TOOLBAR_H, self.width, TABSTRIP_H);
        theme::frame(canvas, strip, self.private);
        canvas.fill_rect(
            Rect::new(0.0, strip.bottom() - 1.0, self.width, 1.0),
            theme::c(theme::pal::line()),
            strip,
        );
        let f = FontSpec {
            size: 13.0,
            bold: false,
            mono: false,
            italic: false,
            serif: false,
            ..FontSpec::PLAIN
        };
        let (rects, plus) = self.tab_rects();
        for (i, (r, close)) in rects.iter().enumerate() {
            let active = i == self.active;
            let hovered =
                matches!(self.hover_tab, Some(TabHit::Tab(j)) | Some(TabHit::Close(j)) if j == i);
            if active {
                theme::card(canvas, *r, 12.0, strip);
            } else if hovered {
                canvas.rounded_rect(*r, 12.0, rgba(theme::pal::card(), 150), None);
            }
            let (title, loading) = self.tab_info(i);
            // The site's badge, or a ring while it loads.
            let b = Rect::new(r.x + 8.0, r.y + (r.height - 16.0) / 2.0, 16.0, 16.0);
            if loading {
                canvas.rounded_rect(
                    b,
                    8.0,
                    rgba(theme::pal::accent2(), 40),
                    Some(theme::c(theme::pal::accent2())),
                );
                let d = Rect::new(b.x + 5.0, b.y + 5.0, 6.0, 6.0);
                canvas.rounded_rect(d, 3.0, theme::c(theme::pal::accent2()), None);
            } else {
                theme::badge(canvas, &self.fonts, b, &title, &title, *r);
            }
            let x = b.right() + 7.0;
            let f = FontSpec { bold: active, ..f };
            // The close button shows on the tab you are on and the one the
            // pointer is over; the rest have the room for their titles.
            let with_close = active || hovered;
            let end = if with_close { close.x } else { r.right() - 4.0 };
            let room = end - x - 6.0;
            let mut shown = title.clone();
            if self.fonts.width(&shown, &f) > room {
                let mut chars: Vec<char> = title.chars().collect();
                while !chars.is_empty()
                    && self
                        .fonts
                        .width(&format!("{}…", chars.iter().collect::<String>()), &f)
                        > room
                {
                    chars.pop();
                }
                shown = format!("{}…", chars.iter().collect::<String>());
            }
            let clip = Rect::new(r.x, r.y, (end - r.x).max(0.0), r.height);
            canvas.draw_text(
                &self.fonts,
                &shown,
                x,
                r.y + 18.0,
                f,
                theme::c(if active {
                    theme::pal::ink()
                } else {
                    theme::pal::ink_soft()
                }),
                clip,
            );
            if !with_close {
                continue;
            }
            if self.hover_tab == Some(TabHit::Close(i)) {
                canvas.rounded_rect(*close, 9.0, theme::c(theme::pal::soft_hover()), None);
            }
            theme::icon(
                canvas,
                theme::Icon::Close,
                *close,
                14.0,
                theme::c(theme::pal::ink_soft()),
                *close,
            );
        }
        let pr = Rect::new(plus.x + 2.0, plus.y, plus.height, plus.height);
        let fill = if self.hover_tab == Some(TabHit::NewTab) {
            theme::pal::soft_hover()
        } else {
            theme::pal::soft()
        };
        canvas.rounded_rect(pr, plus.height / 2.0, theme::c(fill), None);
        theme::icon(
            canvas,
            theme::Icon::Plus,
            pr,
            16.0,
            theme::c(theme::pal::accent()),
            strip,
        );
    }

    fn draw_panel(&self, canvas: &mut Canvas) {
        let pr = self.panel_rect();
        canvas.fill_rect(pr, rgb(0xf8fafc), pr);
        canvas.fill_rect(Rect::new(pr.x, pr.y, 1.0, pr.height), rgb(0xcbd5e1), pr);
        let header = Rect::new(pr.x + 1.0, pr.y, pr.width - 1.0, PANEL_HEADER_H);
        theme::frame(canvas, header, false);
        let f = FontSpec {
            size: 14.0,
            bold: true,
            mono: false,
            italic: false,
            serif: false,
            ..FontSpec::PLAIN
        };
        let title = match &self.explanation {
            Some(e) => format!("How CoGgg rendered {}", e.label),
            None => "Inspect".to_string(),
        };
        canvas.draw_text(
            &self.fonts,
            &title,
            pr.x + 14.0,
            pr.y + 23.0,
            f,
            rgb(0x0f172a),
            header,
        );
        let area = self.panel_content_rect();
        panel::draw_rows(
            canvas,
            &self.fonts,
            &self.panel_lines,
            &self.panel_rows,
            area,
            self.panel_scroll,
            self.panel_hover,
        );
        if self.panel_height > area.height {
            let th = (area.height / self.panel_height * area.height).max(24.0);
            let max = self.panel_height - area.height;
            let ty = area.y + (self.panel_scroll / max) * (area.height - th);
            canvas.fill_rect(Rect::new(pr.right() - 7.0, ty, 4.0, th), rgb(0xa3afbf), pr);
        }
    }

    fn draw_find_bar(&self, canvas: &mut Canvas) {
        let Some(bar) = &self.find else { return };
        let r = self.find_bar_rect();
        let all = Rect::new(0.0, 0.0, self.width, self.height);
        theme::card(canvas, r, 14.0, all);
        let (field, prev, next, close) = self.find_bar_parts();
        canvas.rounded_rect(field, 10.0, theme::c(theme::pal::soft()), None);
        if bar.field.focused {
            theme::focus_ring(canvas, field, 10.0);
        }
        if bar.field.text.is_empty() && !bar.field.focused {
            let hint = FontSpec {
                size: 13.0,
                bold: false,
                mono: false,
                italic: false,
                serif: false,
                ..FontSpec::PLAIN
            };
            canvas.draw_text(
                &self.fonts,
                "Find in page",
                field.x + 10.0,
                field.y + 19.0,
                hint,
                theme::c(theme::pal::ink_faint()),
                field,
            );
        }
        draw_field(canvas, &self.fonts, &bar.field, field);
        let label = bar.count_label();
        let lf = FontSpec {
            size: 12.0,
            bold: false,
            mono: false,
            italic: false,
            serif: false,
            ..FontSpec::PLAIN
        };
        let lw = self.fonts.width(&label, &lf);
        let color = if label == "No matches" {
            theme::c(theme::pal::danger())
        } else {
            theme::c(theme::pal::ink_soft())
        };
        canvas.draw_text(
            &self.fonts,
            &label,
            prev.x - 8.0 - lw,
            r.y + 22.0,
            lf,
            color,
            r,
        );
        for (b, glyph) in [
            (prev, theme::Icon::Up),
            (next, theme::Icon::Down),
            (close, theme::Icon::Close),
        ] {
            let over = rect_contains(b, self.mouse);
            if over {
                canvas.rounded_rect(b, 8.0, theme::c(theme::pal::soft()), None);
            }
            let color = theme::c(if over {
                theme::pal::accent()
            } else {
                theme::pal::ink()
            });
            theme::icon(canvas, glyph, b, 16.0, color, b);
        }
    }

    /// What the status says, in a pill that floats over the bottom left of
    /// the page (5.3), and only when it says more than the address bar.
    fn draw_status(&self, canvas: &mut Canvas) {
        let text = self.status_text();
        let quiet = self.hover_link.is_none()
            && self
                .page
                .as_ref()
                .is_some_and(|p| !p.is_error() && text == omnibox::display_address(&p.url));
        if text.is_empty() || quiet {
            return;
        }
        let f = FontSpec {
            size: 12.5,
            bold: false,
            mono: false,
            italic: false,
            serif: false,
            ..FontSpec::PLAIN
        };
        let page = self.page_rect();
        let loading = self.loading.is_some() && self.hover_link.is_none();
        let dot = if loading { 14.0 } else { 0.0 };
        let most = (page.width * 0.6).max(120.0);
        let shown = omnibox::fit(&self.fonts, &text, &f, most - 24.0 - dot);
        let w = self.fonts.width(&shown, &f) + 24.0 + dot;
        let r = Rect::new(page.x + 8.0, page.bottom() - STATUS_H - 8.0, w, STATUS_H);
        let all = Rect::new(0.0, 0.0, self.width, self.height);
        theme::card(canvas, r, STATUS_H / 2.0, all);
        let mut x = r.x + 12.0;
        if loading {
            let d = Rect::new(x, r.y + 9.0, 8.0, 8.0);
            theme::glow(canvas, d, 4.0, all);
            x += dot;
        }
        let color = if self.page.as_ref().is_some_and(|p| p.is_error()) && self.hover_link.is_none()
        {
            theme::c(theme::pal::danger())
        } else {
            theme::c(theme::pal::ink_soft())
        };
        canvas.draw_text(&self.fonts, &shown, x, r.y + 17.5, f, color, r);
    }
}

/// Devtools-style box model overlay: margin, border, padding, content.
fn draw_highlight(
    canvas: &mut Canvas,
    fonts: &FontSet,
    e: &Explanation,
    ox: f32,
    oy: f32,
    clip: Rect,
) {
    let shift = |r: Rect| Rect::new(r.x + ox, r.y + oy, r.width, r.height);
    let label_anchor = match &e.box_info {
        BoxInfo::Block(d) => {
            let m = shift(d.margin_box());
            let b = shift(d.border_box());
            let p = shift(d.padding_box());
            let c = shift(d.content);
            canvas.fill_ring(m, b, rgba(0xf6b26b, 110), clip);
            canvas.fill_ring(b, p, rgba(0xffd966, 130), clip);
            canvas.fill_ring(p, c, rgba(0x93c47d, 120), clip);
            canvas.fill_rect(c, rgba(0x6fa8dc, 110), clip);
            canvas.stroke_rect(b, rgba(0x1d4ed8, 230), 1.0, clip);
            Some((
                b,
                format!(
                    "{}  {} × {}",
                    e.label,
                    coggg_engine::style::format_px(b.width),
                    coggg_engine::style::format_px(b.height)
                ),
            ))
        }
        BoxInfo::Inline(rects) => {
            for r in rects {
                let rr = shift(*r);
                canvas.fill_rect(rr, rgba(0x6fa8dc, 120), clip);
                canvas.stroke_rect(rr, rgba(0x1d4ed8, 230), 1.0, clip);
            }
            rects.first().map(|r| {
                (
                    shift(*r),
                    format!("{}  inline, {} line(s)", e.label, rects.len()),
                )
            })
        }
        BoxInfo::NotRendered(_) => None,
    };
    if let Some((anchor, text)) = label_anchor {
        let f = FontSpec {
            size: 12.0,
            bold: true,
            mono: false,
            italic: false,
            serif: false,
            ..FontSpec::PLAIN
        };
        let w = fonts.width(&text, &f) + 12.0;
        let mut y = anchor.y - 24.0;
        if y < clip.y + 2.0 {
            y = (anchor.bottom() + 4.0).min(clip.bottom() - 22.0);
        }
        let x = anchor.x.max(clip.x + 2.0).min(clip.right() - w - 2.0);
        let tag = Rect::new(x, y, w, 20.0);
        canvas.fill_rect(tag, rgb(0x1e293b), clip);
        canvas.draw_text(fonts, &text, x + 6.0, y + 14.5, f, rgb(0xf8fafc), clip);
    }
}

/// Window x where a field's text starts: the text scrolls left so the
/// caret stays visible.
fn field_text_x(fonts: &FontSet, f: &TextField, r: Rect) -> f32 {
    let caret_x = fonts.width(&f.text[..f.cursor], &FIELD_FONT);
    let shift = (caret_x - (r.width - 20.0) + 8.0).max(0.0);
    r.x + 10.0 - shift
}

/// The caret position closest to window x `x` in a field.
fn field_index_at(fonts: &FontSet, f: &TextField, r: Rect, x: f32) -> usize {
    let rel = x - field_text_x(fonts, f, r);
    let mut best = 0;
    let mut best_d = f32::INFINITY;
    for (i, _) in f
        .text
        .char_indices()
        .chain(std::iter::once((f.text.len(), ' ')))
    {
        let d = (fonts.width(&f.text[..i], &FIELD_FONT) - rel).abs();
        if d < best_d {
            best_d = d;
            best = i;
        }
    }
    best
}

/// Draw a text field's text, selection and caret inside `r`.
fn draw_field(canvas: &mut Canvas, fonts: &FontSet, f: &TextField, r: Rect) {
    let inner = Rect::new(r.x + 10.0, r.y, r.width - 20.0, r.height);
    let tx = field_text_x(fonts, f, r);
    let text_y = r.y + (r.height - 18.0) / 2.0;
    if f.focused {
        if let Some((s, e)) = f.selection() {
            let x0 = fonts.width(&f.text[..s], &FIELD_FONT);
            let x1 = fonts.width(&f.text[..e], &FIELD_FONT);
            canvas.fill_rect(
                Rect::new(tx + x0, text_y, x1 - x0, 18.0),
                theme::c(theme::pal::selection()),
                inner,
            );
        }
    }
    let color = if f.focused {
        theme::c(theme::pal::ink())
    } else {
        theme::c(theme::pal::ink_soft())
    };
    canvas.draw_text(fonts, &f.text, tx, text_y + 14.0, FIELD_FONT, color, inner);
    if f.focused && !f.has_selection() {
        let caret_x = fonts.width(&f.text[..f.cursor], &FIELD_FONT);
        canvas.fill_rect(
            Rect::new(tx + caret_x, text_y, 2.0, 18.0),
            theme::c(theme::pal::accent()),
            inner,
        );
    }
}
