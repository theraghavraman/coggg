//! `CompressionStream` and `DecompressionStream`: bytes packed or unpacked a
//! piece at a time, as they come.

use flate2::write::{DeflateEncoder, GzDecoder, GzEncoder, ZlibEncoder};
use flate2::{Compression, Decompress, FlushDecompress, Status};
use std::io::Write;

/// Most bytes taken at once: what comes out can be a thousand times as much.
pub const MAX_PIECE: usize = 64 * 1024;

const DAMAGED: &str = "the packed data is damaged";
const SHORT: &str = "the packed data ends too early";
const JUNK: &str = "something follows the packed data";

pub struct Packed(Way);

enum Way {
    Gzip(GzEncoder<Vec<u8>>),
    Zlib(ZlibEncoder<Vec<u8>>),
    Bare(DeflateEncoder<Vec<u8>>),
    FromGzip(Box<GzDecoder<Vec<u8>>>),
    /// The others, and whether their end has come.
    From(Decompress, bool),
}

impl Packed {
    /// `gzip`, `deflate` (with zlib's frame) or `deflate-raw`.
    pub fn new(format: &str, unpack: bool) -> Option<Packed> {
        let (out, how) = (Vec::new(), Compression::default());
        Some(Packed(match (format, unpack) {
            ("gzip", false) => Way::Gzip(GzEncoder::new(out, how)),
            ("deflate", false) => Way::Zlib(ZlibEncoder::new(out, how)),
            ("deflate-raw", false) => Way::Bare(DeflateEncoder::new(out, how)),
            ("gzip", true) => Way::FromGzip(Box::new(GzDecoder::new(out))),
            ("deflate", true) => Way::From(Decompress::new(true), false),
            ("deflate-raw", true) => Way::From(Decompress::new(false), false),
            _ => return None,
        }))
    }

    /// Take a piece of at most [`MAX_PIECE`] bytes; what comes out so far.
    pub fn give(&mut self, b: &[u8]) -> Result<Vec<u8>, &'static str> {
        if b.len() > MAX_PIECE {
            return Err("the piece is too large");
        }
        fn put(w: &mut dyn Write, b: &[u8]) -> Result<(), &'static str> {
            w.write_all(b).map_err(|e| match e.kind() {
                std::io::ErrorKind::WriteZero => JUNK,
                _ => DAMAGED,
            })
        }
        match &mut self.0 {
            Way::Gzip(w) => put(w, b)?,
            Way::Zlib(w) => put(w, b)?,
            Way::Bare(w) => put(w, b)?,
            Way::FromGzip(w) => put(w, b)?,
            Way::From(d, over) => return unpack(d, over, b),
        }
        Ok(self.take())
    }

    /// Nothing more comes: the rest.
    pub fn end(&mut self) -> Result<Vec<u8>, &'static str> {
        match &mut self.0 {
            Way::Gzip(w) => w.try_finish().map_err(|_| DAMAGED)?,
            Way::Zlib(w) => w.try_finish().map_err(|_| DAMAGED)?,
            Way::Bare(w) => w.try_finish().map_err(|_| DAMAGED)?,
            Way::FromGzip(w) => w.try_finish().map_err(|e| match e.kind() {
                std::io::ErrorKind::UnexpectedEof => SHORT,
                _ => DAMAGED,
            })?,
            Way::From(_, over) => return if *over { Ok(Vec::new()) } else { Err(SHORT) },
        }
        Ok(self.take())
    }

    fn take(&mut self) -> Vec<u8> {
        std::mem::take(match &mut self.0 {
            Way::Gzip(w) => w.get_mut(),
            Way::Zlib(w) => w.get_mut(),
            Way::Bare(w) => w.get_mut(),
            Way::FromGzip(w) => w.get_mut(),
            Way::From(..) => return Vec::new(),
        })
    }
}

fn unpack(d: &mut Decompress, over: &mut bool, b: &[u8]) -> Result<Vec<u8>, &'static str> {
    let mut out = Vec::with_capacity(b.len() * 4 + 256);
    let mut at = 0;
    loop {
        if *over {
            return if at < b.len() { Err(JUNK) } else { Ok(out) };
        }
        let before = (d.total_in(), d.total_out());
        let how = FlushDecompress::None;
        let status = d.decompress_vec(&b[at..], &mut out, how);
        at += (d.total_in() - before.0) as usize;
        *over = status.map_err(|_| DAMAGED)? == Status::StreamEnd;
        if *over {
            continue;
        }
        if out.len() == out.capacity() {
            out.reserve(out.len());
        } else if at == b.len() || (d.total_in(), d.total_out()) == before {
            return Ok(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(p: &mut Packed, b: &[u8], piece: usize) -> Result<Vec<u8>, &'static str> {
        let mut out = Vec::new();
        for c in b.chunks(piece) {
            out.extend(p.give(c)?);
        }
        out.extend(p.end()?);
        Ok(out)
    }

    #[test]
    fn there_and_back_in_pieces_of_any_size() {
        let mut text = vec![0; 500_000];
        for (i, b) in text.iter_mut().enumerate().take(200_000) {
            *b = (i * i / 7 % 251) as u8;
        }
        for format in ["gzip", "deflate", "deflate-raw"] {
            for b in [&text[..], b"", b"a"] {
                let mut p = Packed::new(format, false).unwrap();
                let packed = all(&mut p, b, 5000).unwrap();
                for piece in [1, 7, MAX_PIECE] {
                    let mut p = Packed::new(format, true).unwrap();
                    assert!(
                        all(&mut p, &packed, piece).unwrap() == b,
                        "{format} {piece}"
                    );
                    // Too short, and something after it.
                    let mut p = Packed::new(format, true).unwrap();
                    let short = &packed[..packed.len() - 1];
                    assert!(all(&mut p, short, piece).is_err(), "{format} {piece}");
                    let long = [&packed[..], b"xyz"].concat();
                    let mut p = Packed::new(format, true).unwrap();
                    assert_eq!(all(&mut p, &long, piece), Err(JUNK), "{format} {piece}");
                }
            }
        }
        assert!(Packed::new("zip", true).is_none());
        let mut p = Packed::new("deflate", true).unwrap();
        assert_eq!(p.give(b"no such thing"), Err(DAMAGED));
        assert!(p.give(&vec![0; MAX_PIECE + 1]).is_err());
    }
}
