//! The system's own decoders and loudspeaker. They are large and written in
//! C, and what they are given comes from anywhere: they run only in a process
//! of their own (`coggg --media`), never in a room or the window.

use crate::film::{Codec, Kind, Pcm, Track};

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod mac;
#[cfg(target_os = "macos")]
use mac as platform;

#[cfg(any(target_os = "linux", target_os = "windows", test))]
mod mixer;

mod forms;

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod windows;
#[cfg(target_os = "windows")]
use windows as platform;

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
mod none;
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
use none as platform;

/// A picture of a film: RGBA, row after row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picture {
    pub pts: i64,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Unpacks pictures.
pub trait Pictures {
    /// The next one in the order of decoding. What comes out goes to `out`,
    /// in the same order; `shown` is false for those that others need only.
    fn feed(
        &mut self,
        bytes: &[u8],
        pts: i64,
        shown: bool,
        out: &mut Vec<Picture>,
    ) -> Result<(), String>;

    /// Give pictures of this size from now on; of their own if it is 0 × 0.
    fn scale(&mut self, width: u32, height: u32);

    /// Forget what came before, as after a seek.
    fn reset(&mut self) {}

    /// The earliest picture given that may still come out: none comes out
    /// later that is shown before it. `None` when all that was given is out.
    fn holds(&self) -> Option<i64> {
        None
    }

    /// Nothing more comes: give what is left in `out`.
    fn finish(&mut self, _out: &mut Vec<Picture>) {}
}

/// Unpacks sound to values from -1 to 1, one for each channel in turn.
pub trait Sounds {
    fn feed(&mut self, bytes: &[u8], out: &mut Vec<f32>) -> Result<(), String>;

    fn reset(&mut self) {}
}

/// Plays sound.
pub trait Speaker {
    /// Play these values after those that wait already.
    fn put(&mut self, values: &[f32]);

    /// Moments of sound (values of one channel) that wait to be played.
    fn waiting(&self) -> usize;

    /// Moments that have been heard since the beginning.
    fn heard(&self) -> f64;

    fn pause(&mut self, pause: bool);

    fn volume(&mut self, volume: f32);

    /// How fast to play, at the same pitch or not.
    fn speed(&mut self, speed: f32, same_pitch: bool);

    /// Forget what waits, and count from 0 again. It is paused then.
    fn clear(&mut self);
}

/// Hears what is said (5.1): one channel, 48,000 values a second.
pub trait Microphone {
    /// Add what has come to `out`, after waiting for something for at most
    /// `wait`.
    fn take(&mut self, wait: std::time::Duration, out: &mut Vec<f32>) -> Result<(), String>;
}

/// Open the microphone the system names first. It is heard from now on, so
/// the user has to have said yes before.
pub fn microphone() -> Result<Box<dyn Microphone>, String> {
    if let Some(what) = std::env::var_os("COGGG_FAKE_MICROPHONE") {
        return Ok(Box::new(Fake::new(&what)?));
    }
    platform::microphone()
}

/// A microphone for tests: it hears a file (values of 32 bits, over and over)
/// or, for "tone:440", a tone.
struct Fake {
    values: Vec<f32>,
    given: usize,
    since: std::time::Instant,
}

impl Fake {
    fn new(what: &std::ffi::OsStr) -> Result<Fake, String> {
        let tone = what.to_str().and_then(|s| s.strip_prefix("tone:"));
        let values = match tone {
            Some(hz) => {
                // A whole second, so that it has no seam.
                let hz: u16 = hz.parse().map_err(|_| "not a number".to_string())?;
                let turn = std::f32::consts::TAU * f32::from(hz) / 48_000.0;
                (0..48_000).map(|i| 0.3 * (turn * i as f32).sin()).collect()
            }
            None => {
                let b = std::fs::read(what).map_err(|e| e.to_string())?;
                let one = |c: &[u8; 4]| f32::from_le_bytes(*c);
                b.as_chunks().0.iter().map(one).collect::<Vec<f32>>()
            }
        };
        if values.is_empty() {
            return Err("an empty file".into());
        }
        Ok(Fake {
            values,
            given: 0,
            since: std::time::Instant::now(),
        })
    }
}

impl Microphone for Fake {
    fn take(&mut self, wait: std::time::Duration, out: &mut Vec<f32>) -> Result<(), String> {
        let due = |f: &Fake| (f.since.elapsed().as_micros() as usize * 48 / 1000) / 480 * 480;
        if due(self) <= self.given {
            std::thread::sleep(wait.min(std::time::Duration::from_millis(5)));
        }
        while self.given < due(self) {
            out.push(self.values[self.given % self.values.len()]);
            self.given += 1;
        }
        Ok(())
    }
}

/// Let the system look at what it wants to know once and can't later, behind
/// the walls of a sandbox.
pub fn prepare() {
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    platform::prepare();
}

/// What the system lacks to play films, if it lacks something CoGgg can
/// name.
pub fn missing() -> Option<&'static str> {
    #[cfg(target_os = "linux")]
    return platform::missing();
    #[cfg(not(target_os = "linux"))]
    None
}

/// Whether the system can unpack this. `config`: as in [`Track::config`],
/// or empty if it isn't known.
pub fn can(codec: Codec, config: &[u8]) -> bool {
    match codec {
        Codec::Pcm(_) | Codec::Vorbis => true,
        c => platform::can(c, config),
    }
}

pub fn pictures(track: &Track) -> Result<Box<dyn Pictures>, String> {
    match track.kind {
        Kind::Video { .. } => platform::pictures(track),
        Kind::Audio { .. } => Err("not a track with pictures".into()),
    }
}

pub fn sounds(track: &Track) -> Result<Box<dyn Sounds>, String> {
    match (&track.kind, track.codec) {
        (Kind::Audio { .. }, Codec::Pcm(p)) => Ok(Box::new(Plain(p))),
        (Kind::Audio { .. }, Codec::Vorbis) => {
            Ok(Box::new(crate::vorbis::Vorbis::new(&track.config)?))
        }
        (Kind::Audio { .. }, _) => platform::sounds(track),
        _ => Err("not a track with sound".into()),
    }
}

pub fn speaker(rate: u32, channels: u16) -> Result<Box<dyn Speaker>, String> {
    platform::speaker(rate, channels)
}

/// Sound that isn't packed.
struct Plain(Pcm);

impl Sounds for Plain {
    fn feed(&mut self, bytes: &[u8], out: &mut Vec<f32>) -> Result<(), String> {
        let n = self.0.bytes();
        if n == 0 {
            return Err("sound of 0 bits".into());
        }
        out.extend(bytes.chunks_exact(n).map(|b| value(self.0, b)));
        Ok(())
    }
}

pub(crate) fn value(p: Pcm, b: &[u8]) -> f32 {
    // The highest bits of four bytes, with the sign.
    let whole = |b: &mut dyn Iterator<Item = &u8>| {
        let mut v = [0; 4];
        for (v, b) in v.iter_mut().zip(b) {
            *v = *b;
        }
        i32::from_be_bytes(v) as f32 / 2_147_483_648.0
    };
    match p {
        Pcm::Whole(8) => (f32::from(b[0]) - 128.0) / 128.0,
        Pcm::Whole(_) => whole(&mut b.iter().rev()),
        Pcm::Big(_) => whole(&mut b.iter()),
        Pcm::Float(_) => match *b {
            [a, b, c, d] => f32::from_le_bytes([a, b, c, d]),
            [a, b, c, d, e, f, g, h] => f64::from_le_bytes([a, b, c, d, e, f, g, h]) as f32,
            _ => 0.0,
        },
        Pcm::ALaw => {
            let v = b[0] ^ 0x55;
            let (step, low) = (v >> 4 & 7, i32::from(v & 15) << 4 | 8);
            let s = match step {
                0 => low,
                n => (low + 0x100) << (n - 1),
            };
            let s = if v & 128 != 0 { s } else { -s };
            s as f32 / 32768.0
        }
        Pcm::MuLaw => {
            let v = !b[0];
            let s = (((i32::from(v & 15) << 3) + 0x84) << (v >> 4 & 7)) - 0x84;
            let s = if v & 128 != 0 { -s } else { s };
            s as f32 / 32768.0
        }
    }
}

/// Films from phones are often filmed on their side.
#[cfg_attr(
    not(any(target_os = "macos", target_os = "linux", target_os = "windows")),
    allow(dead_code)
)]
fn turn(p: &mut Picture, by: u16) {
    let (w, h) = (p.width as usize, p.height as usize);
    let from = |x: usize, y: usize| match by {
        90 => (y, h - 1 - x),
        180 => (w - 1 - x, h - 1 - y),
        _ => (w - 1 - y, x),
    };
    if !matches!(by, 90 | 180 | 270) {
        return;
    }
    let (nw, nh) = if by == 180 { (w, h) } else { (h, w) };
    let mut out = Vec::with_capacity(p.pixels.len());
    for y in 0..nh {
        for x in 0..nw {
            let (a, b) = from(x, y);
            let i = (b * w + a) * 4;
            out.extend_from_slice(&p.pixels[i..i + 4]);
        }
    }
    (p.width, p.height, p.pixels) = (nw as u32, nh as u32, out);
}

/// An `esds` box for an AudioSpecificConfig, which some decoders want.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn esds(config: &[u8]) -> Vec<u8> {
    let n = config.len().min(100) as u8;
    let config = &config[..n.into()];
    let mut out = vec![0x03, 25 + n - 2, 0, 0, 0, 0x04, 17 + n - 2, 0x40, 0x15];
    out.extend([0; 11]);
    out.extend([0x05, n]);
    out.extend(config);
    out.extend([0x06, 1, 2]);
    out[1] = (out.len() - 2) as u8;
    out[6] = 13 + 2 + n;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_sound_in_all_forms() {
        let near = |p: Pcm, b: &[u8], want: f32| {
            let v = value(p, b);
            assert!((v - want).abs() < 0.01, "{p:?} {b:?}: {v}, not {want}");
        };
        near(Pcm::Whole(8), &[192], 0.5);
        near(Pcm::Whole(16), &[0, 0xc0], -0.5);
        near(Pcm::Big(16), &[0x40, 0], 0.5);
        near(Pcm::Whole(24), &[0, 0, 0x40], 0.5);
        near(Pcm::Whole(32), &[0, 0, 0, 0x80], -1.0);
        near(Pcm::Float(32), &0.25f32.to_le_bytes(), 0.25);
        near(Pcm::Float(64), &(-0.25f64).to_le_bytes(), -0.25);
        // Silence, and the loudest there is.
        near(Pcm::ALaw, &[0xd5], 0.0);
        near(Pcm::ALaw, &[0xaa], 0.98);
        near(Pcm::MuLaw, &[0xff], 0.0);
        near(Pcm::MuLaw, &[0x80], 0.98);
        near(Pcm::MuLaw, &[0x00], -0.98);
    }
}
