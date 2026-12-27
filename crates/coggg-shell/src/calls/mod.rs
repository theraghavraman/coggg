//! Voice calls (5.1).
//!
//! The connection to the other side is made by `coggg --network`
//! ([`coggg_browser::calls`]), and the microphone is opened by a process of
//! its own, `coggg --microphone`, once the user has said yes. The page's
//! process is in the middle: it packs what is said, unpacks what comes, and
//! takes out of the microphone what its own loudspeaker plays.
//!
//! * [`line`] is the way to both processes, through the window if need be.
//! * [`microphone`] is `coggg --microphone`.
//! * [`voices`] is the thread that packs and unpacks.
//! * [`tracks`] is what scripts have: tracks of sound, and connections.

pub mod line;
pub mod microphone;
pub mod tracks;
pub mod voices;

use coggg_browser::wire::Bytes;
use coggg_browser::wire_enum;

/// What `coggg --microphone` says.
#[derive(Clone, Debug, PartialEq)]
pub enum MicNews {
    Hello {
        sandbox: String,
    },
    /// Values of 32 bits, 48,000 a second.
    Heard {
        sound: Bytes,
    },
    /// Nothing but silence for a while: the system may keep the sound back.
    Silent {},
    Failed {
        why: String,
    },
    /// It has ended.
    Gone {},
}
wire_enum!(MicNews {
    Hello { sandbox },
    Heard { sound },
    Silent {},
    Failed { why },
    Gone {},
});
