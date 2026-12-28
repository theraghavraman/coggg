//! Separate processes for pages (3.4).
//!
//! The window runs `coggg --room` once for each site whose pages are open
//! and talks to it over the room's standard input and output. The room runs
//! the pages: their scripts, layout and drawing, and draws everything below
//! the toolbar. It sends back only the strips of its picture that changed.
//! It can't reach the network, the profile, the fonts or the clipboard: it
//! asks the window ([`coggg_browser::broker`]), which checks that each
//! request belongs to the room's site.
//!
//! * [`host`] is the window's side: starting rooms, sending them input,
//!   answering what they ask, and noticing when one ends.
//! * [`child`] is the room's side: `coggg --room`.

pub mod child;
pub mod host;
pub mod sandbox;
pub mod shared;
pub mod watch;

use crate::app::{Key, Mods};
use coggg_browser::broker::{Answer, Ask};
use coggg_browser::referrer::Asker;
use coggg_browser::socket::SocketOrder;
use coggg_browser::wire::{Bytes, Reader, Wire, WireError, WireResult, Writer};
use coggg_browser::{wire_enum, wire_struct};
use url::Url;

/// How a page is to be loaded in a room's tab.
pub mod load {
    /// A new entry in the tab's history.
    pub const GO: u8 = 0;
    /// In place of the page shown.
    pub const REPLACE: u8 = 1;
    /// Back or forward to an entry of another room: the window's history
    /// already points at it.
    pub const HISTORY: u8 = 2;
    pub const RELOAD: u8 = 3;
}

/// What the window tells a room.
#[derive(Clone, Debug, PartialEq)]
pub enum ToRoom {
    /// The first message: the room's site, and how it should behave.
    Hello {
        site: String,
        width: f32,
        height: f32,
        scale: f32,
        javascript: bool,
        zoom: f32,
        /// Start the sandbox (off for tests that need to look inside).
        sandbox: bool,
        /// The window keeps what sites keep on disk (not in a private
        /// window).
        keeps: bool,
    },
    /// Load a page in tab `tab`, opening the tab in the room first if it
    /// isn't there.
    Load {
        tab: u64,
        url: Url,
        kind: u8,
        post: Option<coggg_browser::net::WirePost>,
        initiator: Option<Asker>,
        /// The window's number for the window whose page opened this tab,
        /// if one did (0 if not).
        opener: u64,
    },
    /// Draw tab `tab` from now on.
    Show {
        tab: u64,
    },
    Close {
        tab: u64,
    },
    Size {
        width: f32,
        height: f32,
        scale: f32,
    },
    /// The mouse, in the room's own coordinates. `what`: see [`mouse`].
    Mouse {
        what: u8,
        x: f32,
        y: f32,
        mods: WireMods,
    },
    Wheel {
        dx: f32,
        dy: f32,
    },
    Key {
        key: WireKey,
        mods: WireMods,
        place: String,
        held: bool,
        up: bool,
    },
    /// Text an input method composes, and text it is done with.
    Preedit {
        text: Option<String>,
    },
    Commit {
        text: String,
    },
    /// A command from the toolbar, a menu or a shortcut: see [`command`].
    Command {
        what: u8,
        arg: String,
    },
    /// The entry of a menu the room asked the window to show.
    Picked {
        menu: u64,
        item: u32,
    },
    /// What `coggg --media` says to the room's films:
    /// [`crate::media::News`]. The window doesn't look into it.
    Film {
        news: Bytes,
    },
    /// What `coggg --graphics` says to the room's 3D canvases:
    /// [`crate::graphics::News`], as it is.
    Pictures {
        news: Bytes,
    },
    /// News of the room's call `call`: a `CallNews` as it is (5.1).
    Call {
        call: u64,
        news: Bytes,
    },
    /// What `coggg --microphone` says: [`crate::calls::MicNews`].
    Microphone {
        news: Bytes,
    },
    /// The picture sent as [`FromRoom::Shown`] with this number was looked
    /// at: its memory is free again.
    Seen {
        turn: u64,
    },
    /// The window has the keyboard, or lost it.
    Focus {
        on: bool,
    },
    /// Answers to what the room asked; `last` for the last of a stream.
    Answer {
        id: u64,
        answer: Answer,
    },
    /// Draw everything again (after the window lost its copy).
    Redraw {},
    /// Whether the room still answers: it says [`FromRoom::Here`] with the
    /// same number when it comes to it.
    Knock {
        turn: u64,
    },
    /// The room's pages that the user sees now: tabs and frames of other
    /// rooms' pages.
    Front {
        tabs: Vec<u64>,
    },
    /// The user stops the scripts that keep the room busy.
    Halt {},
    Bye {},
    /// The window's tab `tab` shows the room's tab `room_tab` (one a page
    /// of the room opened).
    Adopt {
        tab: u64,
        room_tab: u64,
    },
    /// A `postMessage` from a page of another room: for the window
    /// `window`, or the top window of tab `tab` when that is 0. `from` is
    /// the window's number for the window it came from.
    Word {
        tab: u64,
        window: u64,
        from: u64,
        origin: String,
        meant: String,
        values: Vec<WireDatum>,
    },
    /// The room's window `window` (one its page opened) stands for the
    /// window's far window `far` from now on.
    Far {
        window: u64,
        far: u64,
    },
    /// The extensions that are switched on: `(id, scripts, more)` (see
    /// `Extension::far_state`), and the entries they put in menus:
    /// `(extension, id, what it says)` as JSON.
    Extensions {
        list: Vec<(String, Vec<String>, Vec<String>)>,
        menus: Vec<(String, String, String)>,
    },
    /// Word for the extension scripts of the room's page `page`.
    Letter {
        page: u64,
        id: u64,
        kind: String,
        values: Vec<WireDatum>,
    },
    /// The page of a frame in a page of another room: `tab` is the window's
    /// number for it.
    Guest {
        tab: u64,
        url: Url,
        replace: bool,
        post: Option<coggg_browser::net::WirePost>,
        initiator: Option<Asker>,
        /// The pages around it, the nearest first.
        around: Vec<Url>,
        /// See `May::bits`, and whether it may have a scroll bar.
        may: u8,
        bars: bool,
        /// The window's numbers for `parent` and `top`.
        parent: u64,
        top: u64,
        name: String,
        /// The tab it is in, for `sessionStorage`.
        session: u64,
        size: Spot,
    },
    /// Where the frame is now and how large.
    GuestSpot {
        tab: u64,
        size: Spot,
    },
    /// A message like those for the page shown (a [`ToRoom`] itself), for the
    /// page in a frame.
    GuestInput {
        tab: u64,
        what: Bytes,
    },
    /// Word of the page in the room's own frame `frame`, which another room
    /// has.
    FrameNews {
        frame: u64,
        what: FrameNews,
    },
    /// Another page for the room's window `window`: one of another room said
    /// so, and it may.
    Go {
        window: u64,
        url: Url,
        replace: bool,
        post: Option<coggg_browser::net::WirePost>,
        initiator: Option<Asker>,
    },
    /// What was said at the other end of a port that is in another room.
    PortWord {
        port: u64,
        values: Vec<WireDatum>,
    },
    /// An extension's background asks for something in one of the room's
    /// tabs (`css` or `execute`); `granted`: the user let it use the tab.
    Wish {
        id: u64,
        tab: u64,
        ext: String,
        what: String,
        args: String,
        granted: bool,
    },
    /// Tab `tab` isn't shown any more, and none of the room is until the
    /// next `Show`.
    Hide {
        tab: u64,
    },
}

wire_enum!(ToRoom {
    Hello { site, width, height, scale, javascript, zoom, sandbox, keeps },
    Load { tab, url, kind, post, initiator, opener },
    Show { tab },
    Close { tab },
    Size { width, height, scale },
    Mouse { what, x, y, mods },
    Wheel { dx, dy },
    Key { key, mods, place, held, up },
    Preedit { text },
    Commit { text },
    Command { what, arg },
    Picked { menu, item },
    Film { news },
    Pictures { news },
    Call { call, news },
    Microphone { news },
    Seen { turn },
    Focus { on },
    Answer { id, answer },
    Redraw {},
    Knock { turn },
    Front { tabs },
    Halt {},
    Bye {},
    Adopt { tab, room_tab },
    Word { tab, window, from, origin, meant, values },
    Far { window, far },
    Extensions { list, menus },
    Letter { page, id, kind, values },
    Guest { tab, url, replace, post, initiator, around, may, bars, parent, top, name, session, size },
    GuestSpot { tab, size },
    GuestInput { tab, what },
    FrameNews { frame, what },
    PortWord { port, values },
    Go { window, url, replace, post, initiator },
    Wish { id, tab, ext, what, args, granted },
    Hide { tab },
});

/// The place of a frame in the picture of the page around it, which it has a
/// part of, and how large everything is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub zoom: f32,
    pub scale: f32,
    /// What of the frame can be seen, from its own corner.
    pub seen: (f32, f32, f32, f32),
    /// The page around isn't shown: its tab is behind another one.
    pub away: bool,
}
wire_struct!(Spot {
    x,
    y,
    width,
    height,
    zoom,
    scale,
    seen,
    away
});

impl Spot {
    pub fn seen(&self) -> coggg_engine::layout::Rect {
        let (x, y, w, h) = self.seen;
        coggg_engine::layout::Rect::new(x, y, w, h)
    }
}

/// Of a frame's page in another room, for the page around.
#[derive(Clone, Debug, PartialEq)]
pub enum FrameNews {
    /// Parts of its picture, as in [`FromRoom::Strips`]. Of a very high frame
    /// that is only the part near what can be seen: it begins `top` pixels
    /// below the frame's upper edge.
    Picture {
        top: u32,
        width: u32,
        height: u32,
        strips: Vec<(u32, u32, Bytes)>,
    },
    State {
        loading: bool,
        cursor: u8,
        /// It can scroll further up and down, and go back and forward.
        up: bool,
        down: bool,
        left: bool,
        right: bool,
        back: bool,
        forward: bool,
        /// What has the keyboard there takes text.
        typing: bool,
        /// The address of the link under the mouse.
        link: String,
        origin: String,
    },
    /// It is nowhere any more.
    Gone { why: String },
}
wire_enum!(FrameNews {
    Picture { top, width, height, strips },
    State { loading, cursor, up, down, left, right, back, forward, typing, link, origin },
    Gone { why },
});

/// What a room has to say about a frame of its pages that shows a page of
/// another site.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum FrameAct {
    Load {
        url: Url,
        replace: bool,
        post: Option<coggg_browser::net::WirePost>,
        initiator: Option<Asker>,
        /// The room's own pages around it, the nearest first.
        around: Vec<Url>,
        may: u8,
        bars: bool,
        /// The room's numbers for the frame's window, for that of the page
        /// it is in, and for the top one if that is the room's too (else 0).
        window: u64,
        parent: u64,
        top: u64,
        name: String,
        size: Spot,
    },
    Spot {
        size: Spot,
    },
    /// See [`ToRoom::GuestInput`].
    Input {
        what: Bytes,
    },
    Close {},
}
wire_enum!(FrameAct {
    Load { url, replace, post, initiator, around, may, bars, window, parent, top, name, size },
    Spot { size },
    Input { what },
    Close {},
});

/// Kinds of [`ToRoom::Mouse`].
pub mod mouse {
    pub const MOVE: u8 = 0;
    pub const DOWN: u8 = 1;
    pub const UP: u8 = 2;
    pub const MIDDLE: u8 = 3;
    pub const RIGHT: u8 = 4;
    pub const LEAVE: u8 = 5;
}

/// Kinds of [`ToRoom::Command`].
pub mod command {
    pub const BACK: u8 = 0;
    pub const FORWARD: u8 = 1;
    pub const RELOAD: u8 = 2;
    pub const STOP: u8 = 3;
    pub const FIND: u8 = 4;
    pub const FIND_NEXT: u8 = 5;
    pub const FIND_PREV: u8 = 6;
    pub const ZOOM: u8 = 7;
    pub const INSPECT: u8 = 8;
    pub const SELECT_ALL: u8 = 9;
    pub const COPY: u8 = 10;
    pub const CUT: u8 = 11;
    pub const PASTE: u8 = 12;
    pub const SCRIPTS: u8 = 13;
    /// Run JavaScript in the page and say what came of it (tests).
    pub const EVAL: u8 = 14;
    /// Crash on purpose (tests).
    pub const CRASH: u8 = 15;
    /// Nothing of the page fills the screen any more.
    pub const LEAVE_FULL: u8 = 16;
    /// The files the user chose for the file input that asked (3.8): see
    /// [`crate::app::uploads`]. Empty: they chose none.
    pub const FILES: u8 = 17;
    /// Print the page shown: the room answers with [`FromRoom::Printed`].
    pub const PRINT: u8 = 18;
    /// "1": a screen reader asks, send the page's parts and their changes;
    /// "0": it stopped.
    pub const ACCESS: u8 = 19;
    /// What a screen reader asks the page: "NODE click|focus|value|show
    /// VALUE".
    pub const ACCESS_DO: u8 = 20;
    /// Files dropped on the page: "X Y" where the mouse is, a line break,
    /// and the files as for [`FILES`].
    pub const DROPPED: u8 = 21;
    /// What came of a passkey the page asked for (5.0): its number, an
    /// error's name or nothing, and JSON or the error's words, between tabs.
    pub const PASSKEY: u8 = 22;
    /// The answer to a page that asked for the microphone (5.1), in the same
    /// form.
    pub const MICROPHONE: u8 = 23;
}

/// What a room tells the window.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum FromRoom {
    Ready {
        pid: u32,
        sandbox: String,
    },
    /// The answer to [`ToRoom::Knock`].
    Here {
        turn: u64,
    },
    /// For `coggg --media`, which the window starts for the room: a
    /// [`crate::media::Order`], or nothing when it isn't needed any more.
    Film {
        order: Bytes,
    },
    /// Orders for `coggg --graphics`, which the window starts for the room;
    /// nothing when it isn't needed any more.
    Pictures {
        order: Bytes,
    },
    /// An order for the room's call `call` (a `CallOrder`); nothing ends it
    /// (5.1).
    Call {
        call: u64,
        order: Bytes,
    },
    /// The room wants to hear the microphone, or doesn't any more. It gets
    /// it only after the user has said yes.
    Microphone {
        on: bool,
    },
    /// Parts of the picture of tab `tab`, in screen pixels: each strip is
    /// its first row, its number of rows and their pixels (RGBA, a whole
    /// row each).
    Strips {
        tab: u64,
        width: u32,
        height: u32,
        strips: Vec<(u32, u32, Bytes)>,
    },
    /// The same, but the pixels are in the memory that the room shares with
    /// the window: each strip is its first row, its number of rows and
    /// where they begin there.
    Shown {
        tab: u64,
        width: u32,
        height: u32,
        turn: u64,
        strips: Vec<(u32, u32, u64)>,
    },
    /// What the toolbar and the tab strip show of tab `tab`, and its
    /// history in the room.
    State {
        tab: u64,
        url: Option<Url>,
        title: String,
        loading: bool,
        entries: Vec<Url>,
        index: u32,
        cursor: u8,
        error: bool,
        /// A frame of the page has another page to go back or forward to.
        back: bool,
        forward: bool,
        /// What has the keyboard takes text: where in the room's picture
        /// (left, top, width and height), for input methods.
        typing: Option<(f32, f32, f32, f32)>,
    },
    /// The tab has to go to a page of another site (or one of the window's
    /// own pages): the window moves it.
    Navigate {
        tab: u64,
        url: Url,
        replace: bool,
        post: Option<coggg_browser::net::WirePost>,
        initiator: Option<Asker>,
    },
    /// Back or forward past what the room has.
    HistoryStep {
        tab: u64,
        step: i32,
    },
    /// A link or script opens a new tab.
    OpenTab {
        tab: u64,
        url: Url,
        background: bool,
        initiator: Option<Asker>,
        /// The room's window for it that the opening page holds, and the
        /// window of that page (0 if none).
        opened: u64,
        opener: u64,
    },
    /// Show a menu (a right click) at a point of the room; the window
    /// answers with [`ToRoom::Picked`].
    Menu {
        /// The tab, or the page in a frame of another room.
        tab: u64,
        menu: u64,
        x: f32,
        y: f32,
        items: Vec<(String, String, bool)>,
        link: Option<Url>,
        selection: String,
    },
    /// Something for the window to do: see [`order`].
    Order {
        what: u8,
        arg: String,
    },
    /// The page shown as a PDF, for the window to save (3.8).
    Printed {
        pdf: Bytes,
    },
    /// What changed in the shown page's parts, for screen readers (3.8).
    Access {
        tab: u64,
        news: crate::app::access::AccessNews,
    },
    Ask {
        id: u64,
        ask: Ask,
    },
    /// What a page's connection sends.
    SocketOrder {
        id: u64,
        order: SocketOrder,
    },
    /// The answer to an `EVAL` command.
    Evaluated {
        tab: u64,
        value: String,
    },
    /// A `postMessage` for the window's far window `far`.
    Word {
        far: u64,
        from: u64,
        origin: String,
        meant: String,
        values: Vec<WireDatum>,
    },
    /// An extension's script beside the room's page `page` asks something
    /// (see `crate::extensions::FarCall`).
    ExtAsk {
        ext: String,
        tab: u64,
        frame: u64,
        url: String,
        page: u64,
        what: String,
        id: u64,
        kind: String,
        values: Vec<WireDatum>,
    },
    ExtGone {
        page: u64,
    },
    MenuClick {
        ext: String,
        tab: u64,
        info: String,
    },
    /// The answer to [`ToRoom::Wish`]: JSON, or why not.
    WishDone {
        id: u64,
        ok: bool,
        value: String,
    },
    /// About the frame `frame` (the room's number) in a page of tab `tab`.
    Frame {
        tab: u64,
        frame: u64,
        act: FrameAct,
    },
    /// Said at a port whose other end is in another room; nothing: closed.
    PortWord {
        port: u64,
        values: Vec<WireDatum>,
    },
    /// Of the page in a frame of another room, whose window here is `window`.
    GuestIs {
        tab: u64,
        window: u64,
        what: FrameNews,
    },
    /// Another page for the far window `far`, says the page in `tab`.
    GoFar {
        tab: u64,
        far: u64,
        url: Url,
        replace: bool,
        post: Option<coggg_browser::net::WirePost>,
        initiator: Option<Asker>,
    },
}

wire_enum!(FromRoom {
    Ready { pid, sandbox },
    Here { turn },
    Film { order },
    Pictures { order },
    Call { call, order },
    Microphone { on },
    Strips { tab, width, height, strips },
    Shown { tab, width, height, turn, strips },
    State { tab, url, title, loading, entries, index, cursor, error, back, forward, typing },
    Navigate { tab, url, replace, post, initiator },
    HistoryStep { tab, step },
    OpenTab { tab, url, background, initiator, opened, opener },
    Menu { tab, menu, x, y, items, link, selection },
    Printed { pdf },
    Access { tab, news },
    Order { what, arg },
    Ask { id, ask },
    SocketOrder { id, order },
    Evaluated { tab, value },
    Word { far, from, origin, meant, values },
    ExtAsk { ext, tab, frame, url, page, what, id, kind, values },
    ExtGone { page },
    MenuClick { ext, tab, info },
    WishDone { id, ok, value },
    Frame { tab, frame, act },
    PortWord { port, values },
    GuestIs { tab, window, what },
    GoFar { tab, far, url, replace, post, initiator },
});

/// Kinds of [`FromRoom::Order`].
pub mod order {
    /// Open one of CoGgg's own pages in a new tab.
    pub const OPEN_INTERNAL: u8 = 0;
    pub const STATUS: u8 = 1;
    /// `1`: an element of the page fills the screen; `0`: none does.
    pub const FULLSCREEN: u8 = 2;
    /// A message from a page to a page of another site (see `postMessage`).
    pub const POST: u8 = 3;
    /// The room no longer wants the answers to the question numbered `arg`.
    pub const CANCEL: u8 = 4;
    /// A file input wants the system's dialog for choosing files (3.8):
    /// `multiple`, `folder` and `accept`, between tabs.
    pub const PICK_FILES: u8 = 5;
    /// The page wants a passkey (5.0): its number, address and JSON,
    /// between tabs.
    pub const PASSKEY: u8 = 6;
    /// A page asks for the microphone (5.1): its number and address.
    pub const MICROPHONE: u8 = 7;
}

/// A script's value as it travels.
#[derive(Clone, Debug, PartialEq)]
pub struct WireDatum(pub coggg_script::Datum);

impl Wire for WireDatum {
    fn put(&self, w: &mut Writer) {
        use coggg_script::Datum as D;
        match &self.0 {
            D::None => 0u8.put(w),
            D::Flag(b) => {
                1u8.put(w);
                b.put(w)
            }
            D::Number(n) => {
                2u8.put(w);
                n.put(w)
            }
            D::Text(t) => {
                3u8.put(w);
                t.put(w)
            }
            D::Bytes(b) => {
                4u8.put(w);
                Bytes(b.clone()).put(w)
            }
        }
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        use coggg_script::Datum as D;
        Ok(WireDatum(match r.get::<u8>()? {
            0 => D::None,
            1 => D::Flag(r.get()?),
            2 => D::Number(r.get()?),
            3 => D::Text(r.get()?),
            4 => D::Bytes(r.get::<Bytes>()?.0),
            _ => return Err(WireError("datum".into())),
        }))
    }
}

/// [`Mods`] as they travel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WireMods(pub u8);
impl Wire for WireMods {
    fn put(&self, w: &mut Writer) {
        self.0.put(w)
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        Ok(WireMods(r.get()?))
    }
}

impl From<Mods> for WireMods {
    fn from(m: Mods) -> Self {
        WireMods(m.ctrl as u8 | (m.alt as u8) << 1 | (m.shift as u8) << 2 | (m.meta as u8) << 3)
    }
}

impl From<WireMods> for Mods {
    fn from(m: WireMods) -> Self {
        Mods {
            ctrl: m.0 & 1 != 0,
            alt: m.0 & 2 != 0,
            shift: m.0 & 4 != 0,
            meta: m.0 & 8 != 0,
        }
    }
}

/// [`Key`] as it travels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireKey(pub Key);

const KEYS: &[Key] = &[
    Key::Enter,
    Key::Escape,
    Key::Backspace,
    Key::Delete,
    Key::Left,
    Key::Right,
    Key::Up,
    Key::Down,
    Key::Home,
    Key::End,
    Key::PageUp,
    Key::PageDown,
    Key::Space,
    Key::F5,
    Key::F11,
    Key::F12,
    Key::Tab,
    Key::Other,
    Key::F6,
];

impl Wire for WireKey {
    fn put(&self, w: &mut Writer) {
        match &self.0 {
            Key::Char(c) => {
                w.put(&0u8).put(c);
            }
            k => {
                let i = KEYS.iter().position(|x| x == k).unwrap_or(KEYS.len() - 1);
                w.put(&(i as u8 + 1));
            }
        }
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        match r.get::<u8>()? {
            0 => Ok(WireKey(Key::Char(r.get()?))),
            i => KEYS
                .get(i as usize - 1)
                .cloned()
                .map(WireKey)
                .ok_or_else(|| WireError("key".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coggg_browser::wire::{from_bytes, to_bytes};

    #[test]
    fn messages_travel() {
        let m = ToRoom::Key {
            key: WireKey(Key::Char("é".into())),
            mods: Mods {
                shift: true,
                meta: true,
                ..Mods::default()
            }
            .into(),
            place: "KeyE".into(),
            held: false,
            up: false,
        };
        assert_eq!(from_bytes::<ToRoom>(&to_bytes(&m)).unwrap(), m);
        let m = ToRoom::Key {
            key: WireKey(Key::Tab),
            mods: WireMods(0),
            place: String::new(),
            held: true,
            up: true,
        };
        assert_eq!(from_bytes::<ToRoom>(&to_bytes(&m)).unwrap(), m);
        let m = FromRoom::Strips {
            tab: 3,
            width: 2,
            height: 1,
            strips: vec![(0, 1, Bytes(vec![1; 8]))],
        };
        assert_eq!(from_bytes::<FromRoom>(&to_bytes(&m)).unwrap(), m);
        let back: Mods = WireMods::from(Mods {
            alt: true,
            ..Mods::default()
        })
        .into();
        assert!(back.alt && !back.ctrl);
    }
}

coggg_browser::wire_struct!(AccessNews {
    root,
    focus,
    scroll,
    zoom,
    caret,
    changed
});
use crate::app::access::AccessNews;
