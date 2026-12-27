//! Films and sounds (3.6).
//!
//! The page's process reads the files ([`coggg_media`]) and keeps the state
//! that scripts see. The packed pictures and sounds go to a process of their
//! own, `coggg --media`, one for each room that plays something: only it uses
//! the system's decoders, which are large and written in C. It plays the
//! sound, takes the time from it, and sends each picture when it is due.
//!
//! * [`line`] is the way there and back, through the window if need be.
//! * [`player`] is what decodes ahead and keeps the time, for one film.
//! * [`reel`] loads and reads a film for a page, and feeds its player.
//! * [`process`] is `coggg --media`: it passes messages to players.

pub mod line;
pub mod player;
pub mod process;
pub mod reel;
pub mod sound;

use coggg_browser::wire::Bytes;
use coggg_browser::{wire_enum, wire_struct};
use coggg_media::film::{Codec, Kind, Pcm, Track};

/// A track as it travels.
#[derive(Clone, Debug, PartialEq)]
pub struct WireTrack {
    pub codec: u8,
    /// For plain sound: how it is written down, and its bits.
    pub plain: (u8, u8),
    /// Width, height and turn; or values a second, channels and 0.
    pub shape: (u32, u32, u32),
    pub video: bool,
    pub config: Bytes,
}
wire_struct!(WireTrack {
    codec,
    plain,
    shape,
    video,
    config
});

pub(crate) const CODECS: [Codec; 10] = [
    Codec::H264,
    Codec::H265,
    Codec::Vp8,
    Codec::Vp9,
    Codec::Av1,
    Codec::Aac,
    Codec::Mp3,
    Codec::Opus,
    Codec::Vorbis,
    Codec::Flac,
];

impl From<&Track> for WireTrack {
    fn from(t: &Track) -> WireTrack {
        let plain = match t.codec {
            Codec::Pcm(Pcm::Whole(b)) => (1, b),
            Codec::Pcm(Pcm::Big(b)) => (2, b),
            Codec::Pcm(Pcm::Float(b)) => (3, b),
            Codec::Pcm(Pcm::ALaw) => (4, 8),
            Codec::Pcm(Pcm::MuLaw) => (5, 8),
            _ => (0, 0),
        };
        let codec = CODECS.iter().position(|c| *c == t.codec);
        let (video, shape) = match t.kind {
            Kind::Video {
                width,
                height,
                turned,
            } => (true, (width, height, turned.into())),
            Kind::Audio { rate, channels } => (false, (rate, channels.into(), 0)),
        };
        WireTrack {
            codec: codec.map_or(255, |c| c as u8),
            plain,
            shape,
            video,
            config: Bytes(t.config.clone()),
        }
    }
}

impl WireTrack {
    /// `None` if it makes no sense.
    pub fn track(self) -> Option<Track> {
        let codec = match self.plain {
            (0, _) => *CODECS.get(usize::from(self.codec))?,
            (1, b @ (8 | 16 | 24 | 32)) => Codec::Pcm(Pcm::Whole(b)),
            (2, b @ (8 | 16 | 24 | 32)) => Codec::Pcm(Pcm::Big(b)),
            (3, b @ (32 | 64)) => Codec::Pcm(Pcm::Float(b)),
            (4, _) => Codec::Pcm(Pcm::ALaw),
            (5, _) => Codec::Pcm(Pcm::MuLaw),
            _ => return None,
        };
        let (a, b, c) = self.shape;
        let kind = if self.video {
            let fine = (1..=16384).contains(&a) && (1..=16384).contains(&b);
            fine.then_some(Kind::Video {
                width: a,
                height: b,
                turned: (c % 360) as u16,
            })?
        } else {
            let fine = (1000..=768_000).contains(&a) && (1..=64).contains(&b);
            fine.then_some(Kind::Audio {
                rate: a,
                channels: b as u16,
            })?
        };
        Some(Track {
            id: 1,
            kind,
            codec,
            config: self.config.0,
            language: String::new(),
            label: String::new(),
            prefix: Vec::new(),
        })
    }
}

/// A packet of a track: when it is shown and decoded and how long it lasts,
/// in millionths of a second.
#[derive(Clone, Debug, PartialEq)]
pub struct Packed {
    pub pts: i64,
    pub dts: i64,
    pub length: i64,
    pub key: bool,
    pub bytes: Bytes,
}
wire_struct!(Packed {
    pts,
    dts,
    length,
    key,
    bytes
});

/// What a page's process tells `coggg --media`. `player` is the number it
/// gave to a film.
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    /// Begin to play these tracks. Pictures are wanted in this size.
    Open {
        player: u64,
        video: Option<WireTrack>,
        audio: Option<WireTrack>,
        size: (u32, u32),
    },
    /// The next packets of a track, in the order of decoding. `last`: there
    /// are no more. With `track` they are packed in another way than those
    /// before them.
    Feed {
        player: u64,
        video: bool,
        track: Option<WireTrack>,
        packets: Vec<Packed>,
        last: bool,
    },
    /// Forget everything; go on at `at` with what comes next. `turn` counts
    /// the seeks: news from before has an older one.
    Seek {
        player: u64,
        at: i64,
        turn: u32,
    },
    Play {
        player: u64,
        play: bool,
    },
    Sound {
        player: u64,
        volume: f32,
        speed: f32,
        same_pitch: bool,
    },
    Size {
        player: u64,
        size: (u32, u32),
    },
    /// A picture has arrived: another one may come.
    Seen {
        player: u64,
    },
    Close {
        player: u64,
    },
    /// A loudspeaker for sound that a script makes (5.0): two channels,
    /// played as it comes.
    Live {
        player: u64,
        rate: u32,
    },
    /// Its next moments, as 32-bit numbers, both channels in turn.
    Pour {
        player: u64,
        sound: Bytes,
    },
    /// Unpack a whole sound and send it back (5.0). The first one has the
    /// track.
    Unpack {
        ask: u64,
        track: Option<WireTrack>,
        packets: Vec<Packed>,
        last: bool,
    },
    /// Which of these codecs can be decoded?
    Can {
        ask: u64,
        codec: u8,
        config: Bytes,
    },
}

wire_enum!(Order {
    Open { player, video, audio, size },
    Feed { player, video, track, packets, last },
    Seek { player, at, turn },
    Play { player, play },
    Sound { player, volume, speed, same_pitch },
    Size { player, size },
    Seen { player },
    Close { player },
    Can { ask, codec, config },
    Live { player, rate },
    Pour { player, sound },
    Unpack { ask, track, packets, last },
});

/// What `coggg --media` says.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// The process is there, and this is what its sandbox has in place.
    Hello {
        sandbox: String,
    },
    /// Where the film is, in millionths of a second, and whether it moves
    /// on. When it doesn't although it should, something is missing.
    Time {
        player: u64,
        turn: u32,
        at: i64,
        moves: bool,
    },
    /// More packets of a track are wanted.
    Want {
        player: u64,
        turn: u32,
        video: bool,
    },
    Picture {
        player: u64,
        turn: u32,
        pts: i64,
        size: (u32, u32),
        pixels: Bytes,
    },
    /// Everything has been shown and heard.
    Ended {
        player: u64,
        turn: u32,
    },
    Failed {
        player: u64,
        why: String,
    },
    Answer {
        ask: u64,
        can: bool,
    },
    /// How many moments of a [`Order::Live`] sound have been heard.
    Heard {
        player: u64,
        moments: f64,
    },
    /// More of an unpacked sound: all its channels in turn.
    Unpacked {
        ask: u64,
        rate: u32,
        channels: u32,
        sound: Bytes,
        last: bool,
    },
    /// What the system lacks to play films, such as GStreamer on Linux.
    Missing {
        what: String,
    },
    /// The process has ended, and what it played with it. (Whoever started
    /// it says so.)
    Gone {},
}

wire_enum!(News {
    Hello { sandbox },
    Time { player, turn, at, moves },
    Want { player, turn, video },
    Picture { player, turn, pts, size, pixels },
    Ended { player, turn },
    Failed { player, why },
    Answer { ask, can },
    Missing { what },
    Gone {},
    Heard { player, moments },
    Unpacked { ask, rate, channels, sound, last },
});
