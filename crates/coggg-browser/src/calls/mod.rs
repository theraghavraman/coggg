//! Calls from one browser to another (5.1): the connection under WebRTC.
//!
//! One thread for each `RTCPeerConnection` finds a way to the other side
//! (ICE, with the help of STUN and TURN servers), agrees on keys with it
//! (DTLS), and sends voices (SRTP) and messages (SCTP) that way. The
//! protocols are those of the crate `str0m`; the sockets, the search for this
//! computer's addresses and the relays are here. All of it reads what
//! strangers send, so it is done by `coggg --network`, like every other
//! connection (see [`crate::http::far`]).
//!
//! What two sides offer each other (SDP) is the business of the page's
//! scripts, `webrtc.js` in coggg-script. Voices come and go in their packed
//! form: whoever has the microphone and the loudspeaker packs and unpacks
//! them.

mod line;
mod relay;

use crate::wire::Bytes;
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

/// A server that helps to find a way: `iceServers`.
#[derive(Clone, Debug, PartialEq)]
pub struct Helper {
    pub url: String,
    pub user: String,
    pub word: String,
}
crate::wire_struct!(Helper { url, user, word });

/// What a page wants of its connection.
#[derive(Clone, Debug, PartialEq)]
pub enum CallOrder {
    /// The first one. `shy`: this computer's addresses are not for the page,
    /// which may not use the microphone; it gets made-up names for them.
    Open {
        helpers: Vec<Helper>,
        shy: bool,
        relay_only: bool,
        /// Everything goes over a proxy: only relays over TCP will do, or
        /// the other side would see past it.
        proxied: bool,
        /// Helpers may be on the user's own network, as the page is.
        inside: bool,
    },
    /// Look for ways to be reached. They come as [`CallNews::Way`].
    Look {},
    /// Both sides have agreed: connect.
    Connect {
        controls: bool,
        /// This side begins to agree on keys.
        first: bool,
        user: String,
        word: String,
        /// "sha-256 AB:CD:…"
        print: String,
        /// Numbers of the kinds of packets of voices, and of their extras:
        /// `(number, what)`, see [`EXTRAS`].
        kinds: Vec<(u8, String)>,
        extras: Vec<(u8, String)>,
        messages: bool,
    },
    /// A way to reach the other side, as it says.
    Try {
        way: String,
    },
    /// Both begin to look for a way again, with new names.
    Again {
        user: String,
        word: String,
    },
    /// New names for this side, for that: they come as [`CallNews::Names`].
    Rename {},
    /// A voice goes one way or both. `from`: the packets' numbers of it here
    /// (0: none is sent), `to`: and of the other side's, if it said.
    Voice {
        mid: String,
        from: u32,
        to: Vec<u32>,
    },
    /// A piece of a voice.
    Say {
        mid: String,
        kind: u8,
        time: u32,
        first: bool,
        /// How quiet it is, from 0 to 127.
        level: u8,
        bytes: Bytes,
    },
    /// Voices of `mid` are not wanted any more.
    Hush {
        mid: String,
    },
    /// A new channel for messages. `number`: this side's own for it.
    Channel {
        number: u32,
        label: String,
        protocol: String,
        ordered: bool,
        /// How long, or how often, a message is sent before it is given up.
        long: Option<u16>,
        often: Option<u16>,
        /// Both sides know of it already, by this number.
        known: Option<u16>,
    },
    Send {
        number: u32,
        binary: bool,
        bytes: Bytes,
    },
    Shut {
        number: u32,
    },
    /// Say how it goes ([`CallNews::Counts`]).
    Count {
        ask: u64,
    },
}
crate::wire_enum!(CallOrder {
    Open { helpers, shy, relay_only, proxied, inside },
    Look {},
    Connect { controls, first, user, word, print, kinds, extras, messages },
    Try { way },
    Again { user, word },
    Rename {},
    Voice { mid, from, to },
    Say { mid, kind, time, first, level, bytes },
    Hush { mid },
    Channel { number, label, protocol, ordered, long, often, known },
    Send { number, binary, bytes },
    Shut { number },
    Count { ask },
});

/// How it goes with a connection.
pub mod state {
    pub const NEW: u8 = 0;
    pub const CHECKING: u8 = 1;
    /// There is a way.
    pub const CONNECTED: u8 = 2;
    pub const COMPLETED: u8 = 3;
    pub const DISCONNECTED: u8 = 4;
    pub const FAILED: u8 = 5;
    pub const CLOSED: u8 = 6;
}

/// What a page hears of its connection.
#[derive(Clone, Debug, PartialEq)]
pub enum CallNews {
    /// This side's names, and the print of its key.
    Names {
        user: String,
        word: String,
        print: String,
    },
    /// A way to reach this side: an `a=candidate` without the `a=`.
    Way {
        way: String,
        url: String,
    },
    /// There are no more.
    AllWays {},
    /// See [`state`].
    State {
        state: u8,
    },
    /// Keys are agreed on: voices and messages may go.
    Ready {},
    Voice {
        mid: String,
        kind: u8,
        number: i64,
        time: i64,
        from: u32,
        /// How quiet it is, from 0 to 127; 255 if it wasn't said.
        level: u8,
        bytes: Bytes,
    },
    /// The other side made a channel. `number`: this side's own for it.
    Channel {
        number: u32,
        label: String,
        protocol: String,
        ordered: bool,
        long: Option<u16>,
        often: Option<u16>,
        id: u16,
    },
    /// A channel can be used.
    Open {
        number: u32,
        id: u16,
    },
    Message {
        number: u32,
        binary: bool,
        bytes: Bytes,
    },
    /// So many bytes were taken from what waited to be sent.
    Sent {
        number: u32,
        bytes: u64,
    },
    Shut {
        number: u32,
    },
    /// The other side has ended it.
    Over {},
    Counts {
        ask: u64,
        numbers: Vec<(String, f64)>,
        words: Vec<(String, String)>,
    },
    /// It can't go on.
    Failed {
        why: String,
    },
}
crate::wire_enum!(CallNews {
    Names { user, word, print },
    Way { way, url },
    AllWays {},
    State { state },
    Ready {},
    Voice { mid, kind, number, time, from, level, bytes },
    Channel { number, label, protocol, ordered, long, often, id },
    Open { number, id },
    Message { number, binary, bytes },
    Sent { number, bytes },
    Shut { number },
    Over {},
    Counts { ask, numbers, words },
    Failed { why },
});

/// The extras of a packet that CoGgg knows, by the ends of their names.
pub const EXTRAS: &[&str] = &["sdes:mid", "ssrc-audio-level"];

/// The largest message this side takes, and the largest it sends.
pub const MOST_MESSAGE: usize = 256 << 10;
pub const MOST_SENT: usize = 64 << 10;

pub type Tell = Arc<dyn Fn(CallNews) + Send + Sync>;

/// A connection. It ends when this is dropped.
pub struct Call(Way);

enum Way {
    Here(Sender<line::Event>),
    Far(crate::http::far::FarCall),
}

impl Call {
    /// In the network's process if there is one, otherwise here.
    pub fn new(tell: Tell) -> Option<Call> {
        match crate::http::far::call(&tell) {
            Some(far) => far.map(|f| Call(Way::Far(f))),
            None => Call::here(tell),
        }
    }

    pub(crate) fn here(tell: Tell) -> Option<Call> {
        let (tx, rx) = channel();
        let back = tx.clone();
        let work = move || line::run(rx, back, tell);
        let thread = std::thread::Builder::new().name("call".into());
        thread.spawn(work).ok()?;
        Some(Call(Way::Here(tx)))
    }

    pub fn order(&self, o: CallOrder) {
        match &self.0 {
            Way::Here(tx) => {
                let _ = tx.send(line::Event::Order(o));
            }
            Way::Far(f) => f.order(o),
        }
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        if let Way::Here(tx) = &self.0 {
            let _ = tx.send(line::Event::End);
        }
    }
}

/// Whether what the page does goes over a proxy. CoGgg's own pages only talk
/// to themselves.
pub fn proxied(page: Option<&url::Url>) -> bool {
    if page.is_some_and(|p| p.scheme() == "coggg") {
        return false;
    }
    let host = page.and_then(|p| p.host_str()).unwrap_or("");
    crate::http::proxy(true, host).is_some()
}
