//! Films and sounds for CoGgg.
//!
//! The first half reads file formats: MP4 (also in fragments), WebM, MP3,
//! AAC, WAV, Ogg and FLAC. It is safe Rust and runs in the room of the page,
//! as a file may come from anywhere. It finds the packed pictures and
//! sounds; unpacking them is up to the system's decoders, but for Vorbis,
//! which few systems know.
#![deny(unsafe_code)]

pub mod data;
pub mod film;
mod mp4;
mod ogg;
mod plain;
pub mod shelves;
pub mod synth;
pub mod system;
pub mod voice;
mod vorbis;
mod webm;

use data::{Data, Read, Stop};
use film::Film;

/// Read the beginning of a film or sound, whatever its format is.
pub fn open(d: &Data) -> Read<Film> {
    let head = d.peek(0, 16)?;
    let is = |at: usize, s: &[u8]| head.get(at..at + s.len()) == Some(s);
    if is(0, &[0x1a, 0x45, 0xdf, 0xa3]) {
        return webm::open(d);
    }
    if is(0, b"OggS") {
        return ogg::open(d);
    }
    if [
        &b"ftyp"[..],
        b"styp",
        b"moov",
        b"moof",
        b"free",
        b"skip",
        b"mdat",
        b"wide",
    ]
    .iter()
    .any(|k| is(4, k))
    {
        return mp4::open(d);
    }
    if (is(0, b"RIFF") || is(0, b"RF64")) && is(8, b"WAVE") {
        return plain::wav(d);
    }
    // MP3, AAC and FLAC may have an ID3 tag before them.
    let at = plain::after_tags(d)?;
    let head = d.peek(at, 4)?;
    if head == b"fLaC" {
        return plain::flac(d, at);
    }
    match head[..] {
        [0xff, b, ..] if b & 0xf6 == 0xf0 => plain::aac(d, at),
        [0xff, b, ..] if b & 0xe0 == 0xe0 => plain::mp3(d, at),
        // Some have a few bytes of nothing before the first frame.
        _ if at > 0 || head.first() == Some(&0) => plain::mp3(d, at),
        _ => Err(Stop::Broken("not a film or sound that CoGgg knows")),
    }
}
