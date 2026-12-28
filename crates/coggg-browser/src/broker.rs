//! What a room asks the window for (3.4).
//!
//! Pages run in rooms: processes of their own, one per site, that may not
//! reach the network, the profile (cookies, cache, site data), the fonts or
//! the clipboard. A room's [`Fetcher`] hands each such request to a
//! [`Broker`], which sends it to the window over a pipe. The window answers
//! with [`serve`], after checking that the request belongs to the room's
//! own site: a room for `https://a.example` never gets `b.example`'s cookies,
//! storage or files, whatever it says.

use crate::cookies::site_of;
use crate::early::{Arrivals, Listener};
use crate::framed::{FrameRules, Framed};
use crate::net::{FetchOptions, Fetcher, NavError, PostData, Step};
use crate::place::Place;
use crate::referrer::{Asker, Policy};
use crate::scriptnet::{How, ScriptPart, ScriptRequest, ScriptResponse};
use crate::socket::{SocketCall, SocketOrder, SocketPart};
use crate::wire::{Bytes, Reader, Wire, WireError, WireResult, Writer};
use crate::{wire_enum, wire_struct};
use std::collections::BTreeMap;
use std::sync::Arc;
use url::Url;

/// The site a page's room is for: the scheme and registrable domain of a web
/// address (`https://example.co.uk`), or `file:` for files on this
/// computer, which share one room. `None` for addresses that stay in the
/// window's own process (CoGgg's pages, extensions' pages) or have no site
/// (`data:`, `about:blank`).
pub fn room_site(url: &Url) -> Option<String> {
    match url.scheme() {
        "http" | "https" => {
            let host = url.host_str()?;
            Some(format!("{}://{}", url.scheme(), site_of(host)))
        }
        "file" => Some("file:".into()),
        _ => None,
    }
}

/// Whether a room for `site` may act for a page at `url`.
pub fn site_owns(site: &str, url: &Url) -> bool {
    room_site(url).as_deref() == Some(site)
}

/// Sends what a room asks to the window and waits for the answer.
pub trait Broker: Send + Sync {
    /// One question, one answer.
    fn ask(&self, ask: Ask) -> Answer;
    /// One question, answers until `each` returns false or the last
    /// ([`Answer::End`], [`Answer::Refused`] …) has come.
    fn stream(&self, ask: Ask, each: &mut dyn FnMut(Answer) -> bool);
    /// A connection: `orders` go out, `each` hears what comes back.
    fn socket(
        &self,
        ask: Ask,
        orders: std::sync::mpsc::Receiver<SocketOrder>,
        each: &(dyn Fn(Answer) + Sync),
    );
}

/// A question from a room.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// One hop of a request for a page, style sheet, script, picture or
    /// font: the window applies extensions' rules, the cache and cookies.
    Hop {
        url: Url,
        limit: u64,
        accept: String,
        opts: Opts,
        origin: String,
        hops: u32,
        /// What led here, for an extension's file.
        from: Option<Url>,
    },
    /// `document.cookie` of a page.
    Cookies {
        url: Url,
        framed: Option<WireFramed>,
    },
    SetCookie {
        url: Url,
        value: String,
        framed: Option<WireFramed>,
    },
    /// The `localStorage` and `sessionStorage` of a page (see
    /// [`Fetcher::site_key`]) in a tab.
    Storage {
        key: String,
        tab: u64,
    },
    /// What one of them holds now. `tab` is set for `sessionStorage`.
    StoragePut {
        key: String,
        tab: Option<u64>,
        all: Vec<(String, String)>,
    },
    /// A request from a page's script (`fetch`, `XMLHttpRequest`).
    ScriptFetch {
        page: Url,
        request: WireRequest,
        framed: Option<WireFramed>,
    },
    /// A WebSocket.
    Socket {
        page: Url,
        url: String,
        protocols: Vec<String>,
        framed: Option<WireFramed>,
    },
    /// The computer's font files, one font of one, and which characters
    /// each of one's fonts has.
    FontList {},
    FontFile {
        path: String,
        index: u32,
    },
    FontCoverage {
        path: String,
    },
    /// The text on the clipboard (only right after the user pastes).
    ClipboardText {},
    SetClipboardText {
        text: String,
        html: Option<String>,
    },
    /// The same as HTML, if it is there in that form.
    ClipboardHtml {},
    /// A file of what a site keeps (see [`crate::sitefiles`]): `op` is
    /// one of [`file_op`].
    Files {
        store: String,
        key: String,
        op: u8,
        name: String,
        at: u64,
        bytes: Bytes,
    },
    /// A file of an extension that is switched on (its scripts run beside
    /// the room's pages).
    ExtensionFile {
        id: String,
        path: String,
    },
    /// Bytes of a file the user chose to upload in a page of the room's
    /// site (3.8).
    Pick {
        token: u64,
        start: u64,
        len: u64,
    },
}

/// Kinds of [`Ask::Files`].
pub mod file_op {
    pub const LIST: u8 = 0;
    pub const READ: u8 = 1;
    pub const REPLACE: u8 = 2;
    pub const APPEND_AT: u8 = 3;
    pub const REMOVE: u8 = 4;
    pub const REMOVE_ALL: u8 = 5;
}

wire_enum!(Ask {
    Hop { url, limit, accept, opts, origin, hops, from },
    Cookies { url, framed },
    SetCookie { url, value, framed },
    Storage { key, tab },
    StoragePut { key, tab, all },
    ScriptFetch { page, request, framed },
    Socket { page, url, protocols, framed },
    FontList {},
    FontFile { path, index },
    FontCoverage { path },
    ClipboardText {},
    SetClipboardText { text, html },
    ClipboardHtml {},
    Files { store, key, op, name, at, bytes },
    ExtensionFile { id, path },
    Pick { token, start, len },
});

/// An answer from the window.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// A hop's result.
    Done {
        status: u16,
        content_type: String,
        body: Bytes,
        frame_rules: WireRules,
    },
    Redirect {
        location: String,
        status: u16,
        policy: Option<Policy>,
    },
    Downloaded {
        url: String,
        path: String,
        file_name: String,
        bytes: u64,
        content_type: String,
        time: u64,
    },
    /// An extension sends the request somewhere else.
    Go {
        to: Url,
    },
    Failed {
        error: WireNavError,
    },
    Text {
        text: String,
    },
    Texts {
        texts: Vec<String>,
    },
    Pairs {
        local: Vec<(String, String)>,
        session: Vec<(String, String)>,
    },
    File {
        bytes: Bytes,
    },
    /// See [`coggg_engine::fontfile::coverage`].
    Coverage {
        fonts: Vec<(u32, coggg_engine::fontfile::Ranges)>,
    },
    Listing {
        files: Vec<(String, u64)>,
    },
    /// A page began to arrive; [`Answer::Body`]s follow, and then the whole
    /// of it.
    Begins {
        content_type: String,
        frame_rules: WireRules,
    },
    /// Parts of a reply to a script.
    Head {
        response: WireResponse,
    },
    Body {
        bytes: Bytes,
    },
    /// A connection's news.
    Open {
        protocol: String,
    },
    Message {
        text: Option<String>,
        bytes: Bytes,
    },
    Sent {
        bytes: u64,
    },
    Closed {
        code: u16,
        reason: String,
        clean: bool,
        why: String,
    },
    End {},
    Ok {},
    /// The window won't do it: it belongs to another site, or isn't for
    /// rooms at all.
    Refused {
        why: String,
    },
}

wire_enum!(Answer {
    Done { status, content_type, body, frame_rules },
    Redirect { location, status, policy },
    Downloaded { url, path, file_name, bytes, content_type, time },
    Go { to },
    Failed { error },
    Text { text },
    Texts { texts },
    Pairs { local, session },
    File { bytes },
    Coverage { fonts },
    Listing { files },
    Head { response },
    Body { bytes },
    Open { protocol },
    Message { text, bytes },
    Sent { bytes },
    Closed { code, reason, clean, why },
    End {},
    Ok {},
    Refused { why },
    Begins { content_type, frame_rules },
});

/// Ask for a page and tell `to` of it as it arrives.
pub(crate) fn hop_by_parts(link: &dyn Broker, ask: Ask, url: &Url, to: &dyn Arrivals) -> Answer {
    let mut last = refused("the window didn't answer");
    link.stream(ask, &mut |a| {
        match a {
            Answer::Begins {
                content_type,
                frame_rules,
            } => to.begins(url, &content_type, &frame_rules.into()),
            Answer::Body { bytes } => to.more(&bytes.0),
            a => last = a,
        }
        true
    });
    last
}

/// Tells a room of a page's bytes.
struct Parts(std::sync::mpsc::Sender<Answer>);

impl Arrivals for Parts {
    fn begins(&self, _: &Url, content_type: &str, rules: &FrameRules) {
        let _ = self.0.send(Answer::Begins {
            content_type: content_type.to_string(),
            frame_rules: rules.into(),
        });
    }
    fn more(&self, bytes: &[u8]) {
        let _ = self.0.send(Answer::Body {
            bytes: Bytes(bytes.to_vec()),
        });
    }
}

fn refused(why: impl Into<String>) -> Answer {
    Answer::Refused { why: why.into() }
}

// ----- What goes over the pipe for the browser's own types -----

/// [`Framed`] as it travels.
#[derive(Clone, Debug, PartialEq)]
pub struct WireFramed {
    pub around: Vec<Url>,
    pub scripts: bool,
    pub alone: bool,
}
wire_struct!(WireFramed {
    around,
    scripts,
    alone
});

impl From<&Framed> for WireFramed {
    fn from(f: &Framed) -> Self {
        WireFramed {
            around: f.around.clone(),
            scripts: f.scripts,
            alone: f.alone,
        }
    }
}

impl From<WireFramed> for Framed {
    fn from(f: WireFramed) -> Self {
        Framed {
            around: f.around,
            scripts: f.scripts,
            alone: f.alone,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WireRules {
    pub options: Vec<String>,
    pub ancestors: Vec<String>,
    pub policy: Option<Policy>,
    pub csp: Vec<String>,
}
wire_struct!(WireRules {
    options,
    ancestors,
    policy,
    csp
});

impl From<&FrameRules> for WireRules {
    fn from(r: &FrameRules) -> Self {
        WireRules {
            options: r.options.clone(),
            ancestors: r.ancestors.clone(),
            policy: r.policy,
            csp: r.csp.clone(),
        }
    }
}

impl From<WireRules> for FrameRules {
    fn from(r: WireRules) -> Self {
        FrameRules {
            options: r.options,
            ancestors: r.ancestors,
            policy: r.policy,
            csp: r.csp,
        }
    }
}

/// The parts of [`FetchOptions`] the window needs for one hop.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Opts {
    pub first_party: Option<Url>,
    pub initiator: Option<Asker>,
    pub referer: Option<String>,
    pub reload: bool,
    pub post: Option<crate::net::WirePost>,
    pub framed: Option<WireFramed>,
    pub destination: String,
    /// Tell of the page's bytes as they come ([`Answer::Begins`]).
    pub parts: bool,
}
wire_struct!(Opts {
    first_party,
    initiator,
    referer,
    reload,
    post,
    framed,
    destination,
    parts
});

/// The names `destination` may have; anything else is "".
const DESTINATIONS: &[&str] = &[
    "document",
    "iframe",
    "style",
    "script",
    "image",
    "font",
    "worker",
    "sharedworker",
    "serviceworker",
    "manifest",
    "audio",
    "video",
    "track",
    "object",
    "embed",
    "report",
    "xslt",
    "paintworklet",
    "audioworklet",
    "empty",
];

fn destination(d: &str) -> &'static str {
    DESTINATIONS
        .iter()
        .find(|x| **x == d)
        .copied()
        .unwrap_or("")
}

impl Opts {
    pub fn of(o: &FetchOptions) -> Opts {
        Opts {
            first_party: o.first_party.clone(),
            initiator: o.initiator.clone(),
            referer: o.referer.clone(),
            reload: o.reload,
            post: o.post.clone().map(PostData::wire),
            framed: o.framed.as_deref().map(WireFramed::from),
            destination: o.destination.to_string(),
            parts: o.arrivals.is_some(),
        }
    }

    pub fn options(&self) -> FetchOptions {
        FetchOptions {
            first_party: self.first_party.clone(),
            initiator: self.initiator.clone(),
            referer: self.referer.clone(),
            reload: self.reload,
            post: self.post.clone().map(PostData::unwire),
            framed: self.framed.clone().map(|f| Arc::new(f.into())),
            destination: destination(&self.destination),
            ..Default::default()
        }
    }
}

/// [`NavError`] as it travels.
#[derive(Clone, Debug, PartialEq)]
pub struct WireNavError {
    pub kind: u8,
    pub text: String,
    pub status: u16,
}
wire_struct!(WireNavError { kind, text, status });

impl From<&NavError> for WireNavError {
    fn from(e: &NavError) -> Self {
        let (kind, text, status) = match e {
            NavError::InvalidAddress(t) => (0, t.clone(), 0),
            NavError::UnsupportedScheme(t) => (1, t.clone(), 0),
            NavError::Dns(t) => (2, t.clone(), 0),
            NavError::Connection(t) => (3, t.clone(), 0),
            NavError::Tls(t) => (4, t.clone(), 0),
            NavError::Timeout(t) => (5, t.clone(), 0),
            NavError::TooManyRedirects => (6, String::new(), 0),
            NavError::BadRedirect(t) => (7, t.clone(), 0),
            NavError::NotFound(t) => (8, t.clone(), 0),
            NavError::UnsupportedContent(t) => (9, t.clone(), 0),
            NavError::TooLarge => (10, String::new(), 0),
            NavError::Http(s) => (11, String::new(), *s),
            NavError::EngineCrash(t) => (12, t.clone(), 0),
            NavError::Blocked(t) => (13, t.clone(), 0),
            NavError::Other(t) => (14, t.clone(), 0),
            NavError::OtherSite(t) => (15, t.clone(), 0),
        };
        WireNavError { kind, text, status }
    }
}

impl From<WireNavError> for NavError {
    fn from(e: WireNavError) -> Self {
        let t = e.text;
        match e.kind {
            0 => NavError::InvalidAddress(t),
            1 => NavError::UnsupportedScheme(t),
            2 => NavError::Dns(t),
            3 => NavError::Connection(t),
            4 => NavError::Tls(t),
            5 => NavError::Timeout(t),
            6 => NavError::TooManyRedirects,
            7 => NavError::BadRedirect(t),
            8 => NavError::NotFound(t),
            9 => NavError::UnsupportedContent(t),
            10 => NavError::TooLarge,
            11 => NavError::Http(e.status),
            12 => NavError::EngineCrash(t),
            13 => NavError::Blocked(t),
            15 => NavError::OtherSite(t),
            _ => NavError::Other(t),
        }
    }
}

/// [`ScriptRequest`] as it travels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WireRequest {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Bytes>,
    pub include_credentials: bool,
    pub mode: String,
    pub redirect: String,
    pub credentials: String,
    pub cache: String,
    pub destination: String,
    pub referrer: String,
    pub policy: String,
}
wire_struct!(WireRequest {
    url,
    method,
    headers,
    body,
    include_credentials,
    mode,
    redirect,
    credentials,
    cache,
    destination,
    referrer,
    policy
});

impl From<&ScriptRequest> for WireRequest {
    fn from(r: &ScriptRequest) -> Self {
        WireRequest {
            url: r.url.clone(),
            method: r.method.clone(),
            headers: r.headers.clone(),
            body: r.body.clone().map(Bytes),
            include_credentials: r.include_credentials,
            mode: r.how.mode.clone(),
            redirect: r.how.redirect.clone(),
            credentials: r.how.credentials.clone(),
            cache: r.how.cache.clone(),
            destination: r.how.destination.clone(),
            referrer: r.how.referrer.clone(),
            policy: r.how.policy.clone(),
        }
    }
}

impl From<WireRequest> for ScriptRequest {
    fn from(r: WireRequest) -> Self {
        ScriptRequest {
            url: r.url,
            method: r.method,
            headers: r.headers,
            body: r.body.map(|b| b.0),
            include_credentials: r.include_credentials,
            how: How {
                mode: r.mode,
                redirect: r.redirect,
                credentials: r.credentials,
                cache: r.cache,
                destination: r.destination,
                referrer: r.referrer,
                policy: r.policy,
            },
        }
    }
}

/// [`ScriptResponse`] without its body, as it travels.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct WireResponse {
    pub status: u16,
    pub status_text: String,
    pub url: String,
    pub content_type: String,
    pub headers: Vec<(String, String)>,
    pub kind: String,
    pub redirected: bool,
}
wire_struct!(WireResponse {
    status,
    status_text,
    url,
    content_type,
    headers,
    kind,
    redirected
});

impl From<&ScriptResponse> for WireResponse {
    fn from(r: &ScriptResponse) -> Self {
        WireResponse {
            status: r.status,
            status_text: r.status_text.clone(),
            url: r.url.clone(),
            content_type: r.content_type.clone(),
            headers: r.headers.clone(),
            kind: r.kind.clone(),
            redirected: r.redirected,
        }
    }
}

impl From<WireResponse> for ScriptResponse {
    fn from(r: WireResponse) -> Self {
        ScriptResponse {
            status: r.status,
            status_text: r.status_text,
            url: r.url,
            content_type: r.content_type,
            headers: r.headers,
            kind: r.kind,
            redirected: r.redirected,
            body: Vec::new(),
        }
    }
}

/// [`SocketPart`] as it comes from the network's process.
impl Wire for SocketPart {
    fn put(&self, w: &mut Writer) {
        match self {
            SocketPart::Open { protocol } => {
                w.put(&0u8).put(protocol);
            }
            SocketPart::Text(t) => {
                w.put(&1u8).put(t);
            }
            SocketPart::Binary(b) => {
                w.put(&2u8).put(&(b.len() as u32)).raw(b);
            }
            SocketPart::Sent(n) => {
                w.put(&3u8).put(n);
            }
            SocketPart::Closed {
                code,
                reason,
                clean,
                why,
            } => {
                w.put(&4u8).put(code).put(reason).put(clean).put(why);
            }
        }
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        Ok(match r.get::<u8>()? {
            0 => SocketPart::Open { protocol: r.get()? },
            1 => SocketPart::Text(r.get()?),
            2 => SocketPart::Binary(r.get::<Bytes>()?.0),
            3 => SocketPart::Sent(r.get()?),
            4 => SocketPart::Closed {
                code: r.get()?,
                reason: r.get()?,
                clean: r.get()?,
                why: r.get()?,
            },
            _ => return Err(WireError("socket part".into())),
        })
    }
}

/// [`SocketOrder`] as it travels.
impl Wire for SocketOrder {
    fn put(&self, w: &mut Writer) {
        match self {
            SocketOrder::Text(t) => {
                w.put(&0u8).put(t);
            }
            SocketOrder::Binary(b) => {
                w.put(&1u8).put(&Bytes(b.clone()));
            }
            SocketOrder::Close(c) => {
                w.put(&2u8).put(c);
            }
        }
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        Ok(match r.get::<u8>()? {
            0 => SocketOrder::Text(r.get()?),
            1 => SocketOrder::Binary(r.get::<Bytes>()?.0),
            2 => SocketOrder::Close(r.get()?),
            _ => return Err(WireError("socket order".into())),
        })
    }
}

impl Answer {
    /// A hop's answer as the step the fetch goes on with.
    pub(crate) fn into_step(self) -> Result<HopResult, NavError> {
        Ok(match self {
            Answer::Done {
                status,
                content_type,
                body,
                frame_rules,
            } => HopResult::Step(Step::Done {
                status,
                content_type,
                body: body.0,
                frame_rules: frame_rules.into(),
            }),
            Answer::Redirect {
                location,
                status,
                policy,
            } => HopResult::Step(Step::Redirect(location, status, policy)),
            Answer::Downloaded {
                url,
                path,
                file_name,
                bytes,
                content_type,
                time,
            } => HopResult::Step(Step::Downloaded(crate::downloads::DownloadInfo {
                url,
                path: path.into(),
                file_name,
                bytes,
                content_type,
                time,
            })),
            Answer::Go { to } => HopResult::Go(to),
            Answer::Failed { error } => return Err(error.into()),
            Answer::Refused { why } => return Err(NavError::Blocked(why)),
            other => return Err(NavError::Other(format!("unexpected answer {other:?}"))),
        })
    }

    fn of_step(step: Result<Step, NavError>) -> Answer {
        match step {
            Ok(Step::Done {
                status,
                content_type,
                body,
                frame_rules,
            }) => Answer::Done {
                status,
                content_type,
                body: Bytes(body),
                frame_rules: (&frame_rules).into(),
            },
            Ok(Step::Redirect(location, status, policy)) => Answer::Redirect {
                location,
                status,
                policy,
            },
            Ok(Step::Downloaded(d)) => Answer::Downloaded {
                url: d.url,
                path: d.path.to_string_lossy().into_owned(),
                file_name: d.file_name,
                bytes: d.bytes,
                content_type: d.content_type,
                time: d.time,
            },
            Err(e) => Answer::Failed { error: (&e).into() },
        }
    }

    pub(crate) fn of_part(p: SocketPart) -> Answer {
        match p {
            SocketPart::Open { protocol } => Answer::Open { protocol },
            SocketPart::Text(t) => Answer::Message {
                text: Some(t),
                bytes: Bytes::default(),
            },
            SocketPart::Binary(b) => Answer::Message {
                text: None,
                bytes: Bytes(b),
            },
            SocketPart::Sent(n) => Answer::Sent { bytes: n as u64 },
            SocketPart::Closed {
                code,
                reason,
                clean,
                why,
            } => Answer::Closed {
                code,
                reason,
                clean,
                why,
            },
        }
    }

    pub(crate) fn socket_part(self) -> SocketPart {
        match self {
            Answer::Open { protocol } => SocketPart::Open { protocol },
            Answer::Message { text: Some(t), .. } => SocketPart::Text(t),
            Answer::Message { bytes, .. } => SocketPart::Binary(bytes.0),
            Answer::Sent { bytes } => SocketPart::Sent(bytes as usize),
            Answer::Closed {
                code,
                reason,
                clean,
                why,
            } => SocketPart::Closed {
                code,
                reason,
                clean,
                why,
            },
            Answer::Refused { why } => SocketPart::Closed {
                code: 1006,
                reason: String::new(),
                clean: false,
                why,
            },
            other => SocketPart::Closed {
                code: 1006,
                reason: String::new(),
                clean: false,
                why: format!("unexpected answer {other:?}"),
            },
        }
    }

    pub(crate) fn script_part(self) -> ScriptPart {
        match self {
            Answer::Head { response } => ScriptPart::Head(response.into()),
            Answer::Body { bytes } => ScriptPart::Body(bytes.0),
            Answer::End {} => ScriptPart::End,
            Answer::Failed { error } => ScriptPart::Failed(NavError::from(error).to_string()),
            Answer::Text { text } => ScriptPart::Failed(text),
            Answer::Refused { why } => ScriptPart::Failed(why),
            other => ScriptPart::Failed(format!("unexpected answer {other:?}")),
        }
    }
}

/// What a hop came to, in the room.
pub(crate) enum HopResult {
    Step(Step),
    Go(Url),
}

// ----- The window's side -----

/// What the window knows when it answers a room.
pub struct Desk<'a> {
    pub fetcher: &'a Fetcher,
    /// The room's site (see [`room_site`]).
    pub site: &'a str,
    /// The font files the room may read.
    pub fonts: &'a dyn Fn() -> Vec<String>,
    /// The user just pasted into a page of this room.
    pub may_paste: bool,
    pub clipboard: &'a dyn Fn(Option<String>) -> Option<String>,
}

/// Whether a room for `site` may act for a page at `url`, shown in a frame as
/// `framed` says (or not in a frame): the page is of the site. What is
/// around it doesn't count: a frame of another site has a room of its own
/// (3.8).
fn acts_for(site: &str, url: &Url, framed: Option<&WireFramed>) -> bool {
    if room_site(url).is_some() {
        return site_owns(site, url);
    }
    // A page without a site (`data:`, an extension's) is in the room of the
    // page it is in, or has one for itself.
    let around = framed.map_or(&[][..], |f| &f.around);
    site.starts_with("opaque:") || around.iter().any(|a| site_owns(site, a))
}

/// Whether a storage key (see [`Fetcher::site_key`]) belongs to `site`.
fn key_belongs(site: &str, key: &str) -> bool {
    if key.starts_with("file:") {
        return site == "file:";
    }
    // Of a page in a frame it is kept apart for the site around: `X in top`.
    let own = key.split_once(" in ").map_or(key, |(own, _)| own);
    Url::parse(own).is_ok_and(|u| site_owns(site, &u))
}

impl Desk<'_> {
    fn framed_fetcher(&self, framed: Option<WireFramed>) -> Fetcher {
        self.fetcher.framed(framed.map(|f| Arc::new(f.into())))
    }

    /// Answer `ask`, piece by piece for streams, until `out` says stop.
    pub fn serve(&self, ask: Ask, out: &mut dyn FnMut(Answer) -> bool) {
        match ask {
            Ask::Hop {
                url,
                limit,
                accept,
                opts,
                origin,
                hops,
                from,
            } => {
                if !opts.parts {
                    let desk = Hops(self.fetcher, self.site);
                    out(desk.hop(url, limit, &accept, opts, &origin, hops, from, None));
                    return;
                }
                let (tx, rx) = std::sync::mpsc::channel();
                let desk = Hops(self.fetcher, self.site);
                let whole = std::thread::scope(|s| {
                    let hop = s.spawn(|| {
                        let parts = Listener(Arc::new(Parts(tx)));
                        desk.hop(url, limit, &accept, opts, &origin, hops, from, Some(parts))
                    });
                    // Until the last of `tx` is gone. When the room wants no
                    // more, the page still goes into the cache.
                    let mut wanted = true;
                    for part in rx {
                        wanted = wanted && out(part);
                    }
                    let failed = |_| refused("the page could not be read");
                    hop.join().unwrap_or_else(failed)
                });
                out(whole);
            }
            Ask::Cookies { url, framed } => {
                if !acts_for(self.site, &url, framed.as_ref()) {
                    out(refused("another site's cookies"));
                    return;
                }
                let text = self.framed_fetcher(framed).script_cookies(&url);
                out(Answer::Text { text });
            }
            Ask::SetCookie { url, value, framed } => {
                if !acts_for(self.site, &url, framed.as_ref()) {
                    out(refused("another site's cookies"));
                    return;
                }
                self.framed_fetcher(framed).set_script_cookie(&url, &value);
                out(Answer::Ok {});
            }
            Ask::Pick { token, start, len } => {
                let picks = self.fetcher.picks();
                if !picks.belongs(token, self.site) {
                    out(refused("a file that wasn't chosen in this site"));
                    return;
                }
                match picks.read(token, start, len) {
                    Some(bytes) => out(Answer::File {
                        bytes: Bytes(bytes),
                    }),
                    None => out(refused("the file can't be read")),
                };
            }
            Ask::Storage { key, tab } => {
                if !key_belongs(self.site, &key) {
                    out(refused("another site's storage"));
                    return;
                }
                let [local, session] = self.fetcher.storage().of(Some(key), tab);
                let pairs = |a: &crate::sitedata::StorageArea| {
                    let a = a.lock().unwrap_or_else(|e| e.into_inner());
                    a.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
                };
                out(Answer::Pairs {
                    local: pairs(&local),
                    session: pairs(&session),
                });
            }
            Ask::StoragePut { key, tab, all } => {
                if !key_belongs(self.site, &key) {
                    out(refused("another site's storage"));
                    return;
                }
                let [local, session] = self
                    .fetcher
                    .storage()
                    .of(Some(key.clone()), tab.unwrap_or(0));
                let area = if tab.is_some() { session } else { local };
                *area.lock().unwrap_or_else(|e| e.into_inner()) =
                    all.into_iter().collect::<BTreeMap<_, _>>();
                if tab.is_none() {
                    let start = self.fetcher.storage().note_change(key);
                    if start {
                        // The window writes it soon, as for its own pages.
                        self.fetcher.storage().save();
                    }
                }
                out(Answer::Ok {});
            }
            Ask::ScriptFetch {
                page,
                request,
                framed,
            } => {
                if !acts_for(self.site, &page, framed.as_ref()) {
                    out(refused("a request for another site's page"));
                    return;
                }
                let f = self.framed_fetcher(framed);
                let req: ScriptRequest = request.into();
                f.script_stream(&page, &req, &mut |part| {
                    let a = match part {
                        ScriptPart::Head(r) => Answer::Head {
                            response: (&r).into(),
                        },
                        ScriptPart::Body(b) => Answer::Body { bytes: Bytes(b) },
                        ScriptPart::End => Answer::End {},
                        ScriptPart::Failed(e) => Answer::Text { text: e },
                    };
                    out(a)
                });
            }
            Ask::Socket { .. } => {
                // Connections need orders both ways: see [`Desk::socket`].
                out(refused("not a socket"));
            }
            Ask::FontList {} => {
                out(Answer::Texts {
                    texts: (self.fonts)(),
                });
            }
            Ask::FontFile { path, index } => {
                // Only the files the window itself would read.
                if !(self.fonts)().contains(&path) {
                    out(refused("not a font file"));
                    return;
                }
                match coggg_engine::fontfile::font(path.as_ref(), index) {
                    Some(b) => out(Answer::File { bytes: Bytes(b) }),
                    None => out(refused("not a font")),
                };
            }
            Ask::FontCoverage { path } => {
                if !(self.fonts)().contains(&path) {
                    out(refused("not a font file"));
                    return;
                }
                let all = coggg_engine::fontfile::coverage(path.as_ref());
                out(Answer::Coverage { fonts: all });
            }
            Ask::ExtensionFile { id, path } => {
                let e = self.fetcher.extensions().get(&id);
                let _ = match e.and_then(|e| e.file(&path)) {
                    Some(b) => out(Answer::File { bytes: Bytes(b) }),
                    None => out(refused("no such file")),
                };
            }
            Ask::ClipboardHtml {} => {
                out(refused("not here"));
            }
            Ask::ClipboardText {} => {
                if !self.may_paste {
                    out(refused("the user didn't paste"));
                    return;
                }
                let text = (self.clipboard)(None).unwrap_or_default();
                out(Answer::Text { text });
            }
            Ask::SetClipboardText { text, .. } => {
                (self.clipboard)(Some(text));
                out(Answer::Ok {});
            }
            Ask::Files {
                store,
                key,
                op,
                name,
                at,
                bytes,
            } => {
                out(self.files(&store, &key, op, &name, at, &bytes.0));
            }
        }
    }

    /// A file of what the room's site keeps.
    fn files(&self, store: &str, key: &str, op: u8, name: &str, at: u64, bytes: &[u8]) -> Answer {
        use crate::sitefiles::{name_ok, Folder, SiteFiles, STORES};
        let own = key == self.site || key_belongs(self.site, key);
        if !STORES.contains(&store) || !own {
            return refused("another site's files");
        }
        if op != file_op::LIST && op != file_op::REMOVE_ALL && !name_ok(name) {
            return refused("not a name a site's file may have");
        }
        let Some(dir) = self.fetcher.profile_dir() else {
            return refused("nothing is kept on disk");
        };
        let f = Folder(dir.join(store).join(crate::databases::file_name(key)));
        let done = |r: std::io::Result<()>| match r {
            Ok(()) => Answer::Ok {},
            Err(e) => Answer::Text {
                text: e.to_string(),
            },
        };
        match op {
            file_op::LIST => Answer::Listing { files: f.list() },
            file_op::READ => match f.read(name) {
                Some(b) => Answer::File { bytes: Bytes(b) },
                None => refused("no such file"),
            },
            file_op::REPLACE => done(f.replace(name, bytes)),
            file_op::APPEND_AT => done(f.append_at(name, at, bytes)),
            file_op::REMOVE => {
                f.remove(name);
                Answer::Ok {}
            }
            file_op::REMOVE_ALL => {
                f.remove_all();
                Answer::Ok {}
            }
            _ => refused("no such thing to do"),
        }
    }

    /// A connection for a room's page: orders from the room go out, what
    /// comes back goes to `out`.
    pub fn socket(
        &self,
        ask: Ask,
        orders: std::sync::mpsc::Receiver<SocketOrder>,
        out: &(dyn Fn(Answer) + Sync),
    ) {
        let Ask::Socket {
            page,
            url,
            protocols,
            framed,
        } = ask
        else {
            return out(refused("not a socket"));
        };
        if !acts_for(self.site, &page, framed.as_ref()) {
            return out(refused("a connection for another site's page"));
        }
        let f = self.framed_fetcher(framed);
        f.socket(&page, &SocketCall { url, protocols }, orders, &|p| {
            out(Answer::of_part(p))
        });
    }
}

/// The part of a [`Desk`] that a hop needs.
struct Hops<'a>(&'a Fetcher, &'a str);

impl Hops<'_> {
    #[allow(clippy::too_many_arguments)]
    fn hop(
        &self,
        url: Url,
        limit: u64,
        accept: &str,
        opts: Opts,
        origin: &str,
        hops: u32,
        from: Option<Url>,
        arrivals: Option<Listener>,
    ) -> Answer {
        let Hops(fetcher, site) = *self;
        let mut opts = opts.options();
        opts.arrivals = arrivals;
        // Only files chosen in a page of the room's site go with it.
        if let Some(p) = opts.post.as_mut() {
            fetcher.keep_own_uploads(p, site);
        }
        // Whose request is it? A page's own load, of a tab or a frame, or
        // something a page of the room loads (`first_party`). A link to
        // another site moves the tab or the frame to another room first.
        let itself = matches!(opts.destination, "document" | "iframe");
        let page = opts.first_party.as_ref().filter(|_| !itself);
        let page = page.unwrap_or(&url);
        let framed = opts.framed.as_deref().map(WireFramed::from);
        let ok = acts_for(site, page, framed.as_ref());
        // Only a room of files reads files; nobody reads CoGgg's pages.
        let scheme_ok = match url.scheme() {
            "file" => site == "file:",
            "http" | "https" | crate::extensions::SCHEME => true,
            _ => false,
        };
        if !ok || !scheme_ok {
            return refused(format!(
                "A page of {} asked for {}",
                site,
                crate::redact(&url)
            ));
        }
        // No room speaks for another site's page.
        opts.referer = opts.referer.filter(|r| {
            let own = |u: &Url| site_owns(site, u) || Some(u) == opts.first_party.as_ref();
            Url::parse(r).is_ok_and(|u| {
                own(&u)
                    || opts
                        .framed
                        .as_ref()
                        .is_some_and(|f| f.around.iter().any(|a| a.site() == u.site()))
            })
        });
        let f = fetcher.framed(opts.framed.clone());
        let hop = f.one_hop(
            &url,
            limit,
            accept,
            &opts,
            origin,
            hops as usize,
            from.as_ref(),
        );
        match hop {
            Ok(HopResult::Go(to)) => Answer::Go { to },
            Ok(HopResult::Step(s)) => Answer::of_step(Ok(s)),
            Err(e) => Answer::of_step(Err(e)),
        }
    }
}

/// A site's folder of a store, kept by the window for a room.
pub struct RoomFiles {
    pub link: Arc<dyn Broker>,
    pub store: &'static str,
    pub key: String,
}

impl RoomFiles {
    fn ask(&self, op: u8, name: &str, at: u64, bytes: &[u8]) -> Answer {
        self.link.ask(Ask::Files {
            store: self.store.into(),
            key: self.key.clone(),
            op,
            name: name.into(),
            at,
            bytes: Bytes(bytes.to_vec()),
        })
    }
    fn done(a: Answer) -> std::io::Result<()> {
        match a {
            Answer::Ok {} => Ok(()),
            Answer::Text { text } | Answer::Refused { why: text } => {
                Err(std::io::Error::other(text))
            }
            _ => Err(std::io::Error::other("no answer")),
        }
    }
}

impl crate::sitefiles::SiteFiles for RoomFiles {
    fn list(&self) -> Vec<(String, u64)> {
        match self.ask(file_op::LIST, "", 0, &[]) {
            Answer::Listing { files } => files,
            _ => Vec::new(),
        }
    }
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        match self.ask(file_op::READ, name, 0, &[]) {
            Answer::File { bytes } => Some(bytes.0),
            _ => None,
        }
    }
    fn replace(&self, name: &str, bytes: &[u8]) -> std::io::Result<()> {
        Self::done(self.ask(file_op::REPLACE, name, 0, bytes))
    }
    fn append_at(&self, name: &str, at: u64, bytes: &[u8]) -> std::io::Result<()> {
        Self::done(self.ask(file_op::APPEND_AT, name, at, bytes))
    }
    fn remove(&self, name: &str) {
        self.ask(file_op::REMOVE, name, 0, &[]);
    }
    fn remove_all(&self) {
        self.ask(file_op::REMOVE_ALL, "", 0, &[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn sites_of_rooms() {
        assert_eq!(
            room_site(&u("https://www.bbc.co.uk/news")).as_deref(),
            Some("https://bbc.co.uk")
        );
        assert_eq!(
            room_site(&u("http://a.github.io/")).as_deref(),
            Some("http://a.github.io")
        );
        assert_ne!(
            room_site(&u("https://a.github.io/")),
            room_site(&u("https://b.github.io/"))
        );
        assert_eq!(
            room_site(&u("file:///tmp/x.html")).as_deref(),
            Some("file:")
        );
        assert_eq!(room_site(&u("coggg://settings")), None);
        assert_eq!(room_site(&u("data:text/html,x")), None);
    }

    #[test]
    fn storage_keys_belong_to_their_site_only() {
        let s = "https://example.com";
        assert!(key_belongs(s, "https://example.com"));
        assert!(key_belongs(s, "https://www.example.com:8443"));
        assert!(!key_belongs(s, "https://example.org"));
        assert!(!key_belongs(s, "http://example.com"));
        // In a frame on another site: kept apart, but still this one's.
        assert!(key_belongs(s, "https://www.example.com in example.org"));
        // Another site in a frame on this one has a room of its own.
        assert!(!key_belongs(s, "https://ads.example.net in example.com"));
        assert!(key_belongs("file:", "file:/tmp/a.html"));
        assert!(!key_belongs(s, "file:/tmp/a.html"));
    }

    #[test]
    fn asks_and_answers_travel() {
        let a = Ask::Hop {
            url: u("https://a.example/x"),
            limit: 10,
            accept: "*/*".into(),
            opts: Opts {
                first_party: Some(u("https://a.example/")),
                post: Some(("text/plain".into(), Bytes(b"hi".to_vec()), Vec::new())),
                destination: "image".into(),
                ..Default::default()
            },
            origin: "null".into(),
            hops: 1,
            from: None,
        };
        let back: Ask = crate::wire::from_bytes(&crate::wire::to_bytes(&a)).unwrap();
        assert_eq!(back, a);
        let o = match back {
            Ask::Hop { opts, .. } => opts.options(),
            _ => unreachable!(),
        };
        assert_eq!(o.destination, "image");
        assert_eq!(o.post.unwrap().body, b"hi");
        let e = NavError::Http(404);
        let w: WireNavError = (&e).into();
        assert_eq!(NavError::from(w), e);
        let a = Answer::Begins {
            content_type: "text/html".into(),
            frame_rules: WireRules {
                csp: vec!["img-src 'none'".into()],
                ..Default::default()
            },
        };
        let back: Answer = crate::wire::from_bytes(&crate::wire::to_bytes(&a)).unwrap();
        assert_eq!(back, a);
    }

    /// What a room may ask for, whatever it claims: a room for one site
    /// gets nothing of another's (3.4).
    #[test]
    fn a_room_gets_nothing_of_other_sites() {
        let dir = std::env::temp_dir().join(format!("coggg-desk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let f = Fetcher::with_profile(&dir);
        let now = crate::profile::now();
        for (site, cookie) in [
            ("https://bank.example/", "money=1"),
            ("https://a.example/", "mine=1"),
        ] {
            f.cookies()
                .store_from_script(&u(site), cookie, now)
                .unwrap();
        }
        f.storage().of(Some("https://bank.example".into()), 1)[0]
            .lock()
            .unwrap()
            .insert("k".into(), "secret".into());
        let fonts = || vec!["/fonts/a.ttf".to_string()];
        let desk = Desk {
            fetcher: &f,
            site: "https://a.example",
            fonts: &fonts,
            may_paste: false,
            clipboard: &|_| Some("clip".into()),
        };
        let ask = |a: Ask| {
            let mut got = Vec::new();
            desk.serve(a, &mut |x| {
                got.push(x);
                true
            });
            got.pop().unwrap()
        };
        let no = |a: &Answer| matches!(a, Answer::Refused { .. });
        // Its own cookies, and not the bank's.
        assert_eq!(
            ask(Ask::Cookies {
                url: u("https://a.example/x"),
                framed: None
            }),
            Answer::Text {
                text: "mine=1".into()
            }
        );
        assert!(no(&ask(Ask::Cookies {
            url: u("https://bank.example/"),
            framed: None
        })));
        assert!(no(&ask(Ask::SetCookie {
            url: u("https://bank.example/"),
            value: "money=0".into(),
            framed: None
        })));
        // Nor by pretending that it is in a frame on its own page.
        let framed = Some(WireFramed {
            around: vec![u("https://a.example/")],
            scripts: true,
            alone: false,
        });
        assert!(no(&ask(Ask::Cookies {
            url: u("https://bank.example/"),
            framed: framed.clone(),
        })));
        assert!(no(&ask(Ask::Storage {
            key: "https://bank.example in a.example".into(),
            tab: 1
        })));
        // A page without a site of its own is the page's around it.
        let about = |around: &str| Ask::ScriptFetch {
            page: u("data:text/html,x"),
            request: WireRequest::default(),
            framed: Some(WireFramed {
                around: vec![u(around)],
                scripts: true,
                alone: false,
            }),
        };
        assert!(no(&ask(about("https://bank.example/"))));
        assert!(!no(&ask(about("https://a.example/"))));
        // Storage, files of a site, fonts, the clipboard.
        assert!(no(&ask(Ask::Storage {
            key: "https://bank.example".into(),
            tab: 1
        })));
        for (store, key, name) in [
            ("databases", "https://bank.example", "x.db"),
            ("databases", "https://a.example", "../../cookies.txt"),
            ("profile", "https://a.example", "x"),
        ] {
            assert!(
                no(&ask(Ask::Files {
                    store: store.into(),
                    key: key.into(),
                    op: file_op::READ,
                    name: name.into(),
                    at: 0,
                    bytes: Bytes::default(),
                })),
                "{store} {key} {name}"
            );
        }
        assert!(no(&ask(Ask::FontFile {
            path: "/etc/passwd".into(),
            index: 0
        })));
        assert!(no(&ask(Ask::FontCoverage {
            path: "/etc/passwd".into()
        })));
        assert!(no(&ask(Ask::ClipboardText {})));
        // Pages and files: not another site's page, not a file, not
        // CoGgg's own pages, and not for another site's page.
        let hop = |url: &str, first_party: Option<&str>, destination: &str| Ask::Hop {
            url: u(url),
            limit: 1000,
            accept: "*/*".into(),
            opts: Opts {
                first_party: first_party.map(u),
                destination: destination.into(),
                ..Default::default()
            },
            origin: "null".into(),
            hops: 0,
            from: None,
        };
        for a in [
            hop("https://bank.example/", None, "document"),
            hop(
                "https://bank.example/",
                Some("https://a.example/"),
                "iframe",
            ),
            hop("file:///etc/passwd", None, "document"),
            hop("file:///etc/passwd", Some("https://a.example/"), "image"),
            hop("coggg://settings/", None, "document"),
            hop(
                "https://bank.example/x.png",
                Some("https://bank.example/"),
                "image",
            ),
        ] {
            assert!(no(&ask(a.clone())), "{a:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
