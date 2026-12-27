//! Ogg files: pages with parts of packets. Of the sounds in it the first one
//! that CoGgg knows is played: Opus, Vorbis or FLAC.

use crate::data::{Bytes, Data, Read, Stop};
use crate::film::{micros, Clocks, Codec, Film, Format, Sample};
use crate::plain::{flac_frame, hunt, sound, stream_info};
use std::collections::HashMap;

const BAD: Stop = Stop::Broken("an Ogg page is wrong");

/// Parts of the file that make a packet.
type Pieces = Vec<(u64, u32)>;

struct Page {
    /// Where the next one begins.
    end: u64,
    /// The last value that ends on it, or -1.
    granule: i64,
    serial: u32,
    /// Goes on with a packet of the page before; begins, ends a sound.
    goes_on: bool,
    begins: bool,
    ends: bool,
    /// Its packets, and whether the last one goes on on the next page.
    packets: Vec<(u64, u32)>,
    open: bool,
}

fn page(d: &Data, at: u64) -> Read<Page> {
    let h = d.get(at, 27)?;
    if &h[..5] != b"OggS\0" {
        return Err(BAD);
    }
    let mut b = Bytes::new(&h[6..]);
    let granule = b.le(8).ok_or(BAD)? as i64;
    let serial = b.le(4).ok_or(BAD)? as u32;
    let sizes = d.get(at + 27, h[26].into())?;
    let mut p = at + 27 + sizes.len() as u64;
    let (mut packets, mut size) = (Vec::new(), 0u32);
    for s in &sizes {
        size += u32::from(*s);
        if *s < 255 {
            packets.push((p, size));
            p += u64::from(size);
            size = 0;
        }
    }
    let open = sizes.last() == Some(&255);
    if open {
        packets.push((p, size));
        p += u64::from(size);
    }
    Ok(Page {
        end: p,
        granule,
        serial,
        goes_on: h[5] & 1 != 0,
        begins: h[5] & 2 != 0,
        ends: h[5] & 4 != 0,
        packets,
        open,
    })
}

/// Vorbis' headers, each after its length.
pub fn headers(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in parts {
        out.extend((p.len() as u32).to_be_bytes());
        out.extend(*p);
    }
    out
}

/// Values (48,000 a second) of a packet of Opus.
pub fn opus_length(b: &[u8]) -> Option<i64> {
    let toc = *b.first()?;
    let one = match toc >> 3 {
        k @ 0..=11 => [480, 960, 1920, 2880][usize::from(k & 3)],
        k @ 12..=15 => [480, 960][usize::from(k & 1)],
        k => [120, 240, 480, 960][usize::from(k & 3)],
    };
    let n = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => i64::from(b.get(1)? & 63),
    };
    Some(one * n)
}

/// What says how long a packet of Vorbis is: the sizes of its two kinds of
/// blocks, and which one each mode has.
#[derive(Clone)]
struct Vorbis {
    sizes: [i64; 2],
    modes: Vec<bool>,
}

fn vorbis(first: &[u8], setup: &[u8]) -> Option<Vorbis> {
    let b = *first.get(28)?;
    let sizes = [1 << (b & 15), 1 << (b >> 4)];
    // The modes are the last thing in the setup, before a bit that is set:
    // 41 bits each, read backwards, of which most are 0.
    let bit = |i: usize| -> Option<u32> { Some(u32::from(*setup.get(i / 8)? >> (i % 8) & 1)) };
    let mut end = setup.len() * 8;
    while end > 0 && bit(end - 1)? == 0 {
        end -= 1;
    }
    let mut p = end.checked_sub(1)?;
    let read = |at: usize, n: usize| -> Option<u32> {
        (0..n).try_fold(0, |v, i| Some(v | bit(at + i)? << i))
    };
    let (mut modes, mut best) = (Vec::new(), None);
    while p >= 41 + 48 && modes.len() < 64 {
        let m = p - 41;
        // Window and transform types are 0; there are 64 mappings at most.
        if read(m + 1, 32)? != 0 || read(m + 33, 8)? > 63 {
            break;
        }
        modes.push(read(m, 1)? == 1);
        p = m;
        // Before the first one is their number less one.
        if read(p.checked_sub(6)?, 6)? as usize + 1 == modes.len() {
            best = Some(modes.len());
        }
    }
    modes.truncate(best?);
    modes.reverse();
    Some(Vorbis { sizes, modes })
}

impl Vorbis {
    /// The size of the block in a packet.
    fn block(&self, b: &[u8]) -> Option<i64> {
        let v = *b.first()?;
        if v & 1 != 0 {
            return None;
        }
        let bits = usize::BITS - (self.modes.len() - 1).leading_zeros();
        let mode = usize::from(v >> 1) & ((1usize << bits) - 1);
        self.modes.get(mode).map(|m| self.sizes[usize::from(*m)])
    }
}

struct Ogg {
    serial: u32,
    codec: Codec,
    rate: u32,
    /// Values before the first moment.
    skip: i64,
    vorbis: Option<Vorbis>,
    flac_block: u32,
    first: u64,
    /// By the page they go on at: packets that have begun before it.
    open: HashMap<u64, Pieces>,
    /// Packets on several pages, by where they begin.
    split: HashMap<u64, Pieces>,
    /// By the page: the value that its first packet begins with, once the
    /// page before has been read.
    clock_at: HashMap<u64, i64>,
    /// The last value of the file.
    last: Option<i64>,
}

pub fn open(d: &Data) -> Read<Film> {
    // Each sound begins with a page of its own.
    let mut at = 0;
    let mut found = None;
    while let Ok(p) = page(d, at) {
        if !p.begins {
            break;
        }
        if let (None, Some((a, n))) = (&found, p.packets.first()) {
            let b = d.get(*a, *n as usize)?;
            let codec = match &b {
                b if b.starts_with(b"OpusHead") => Some((Codec::Opus, 2)),
                b if b.starts_with(b"\x01vorbis") => Some((Codec::Vorbis, 3)),
                b if b.starts_with(b"\x7fFLAC") => Some((Codec::Flac, 0)),
                _ => None,
            };
            found = codec.map(|(c, n)| (c, n, p.serial, b));
        }
        at = p.end;
    }
    // Why it stopped: not all of the page may be there yet.
    if let Err(Stop::Need(r)) = page(d, at) {
        return Err(Stop::Need(r));
    }
    let (codec, mut heads, serial, first) =
        found.ok_or(Stop::Broken("an Ogg file without a sound CoGgg knows"))?;
    if codec == Codec::Flac {
        let n = first.get(7..9).ok_or(BAD)?;
        heads = 1 + usize::from(u16::from_be_bytes([n[0], n[1]]));
    }
    // The other headers. The sound begins on a page after them.
    let mut all = vec![first];
    let mut part: Option<Vec<u8>> = None;
    while all.len() < heads {
        let p = page(d, at)?;
        at = p.end;
        if p.serial != serial {
            continue;
        }
        let n = p.packets.len();
        for (i, (a, size)) in p.packets.iter().enumerate() {
            let mut b = part.take().unwrap_or_default();
            b.extend(d.get(*a, *size as usize)?);
            if i + 1 == n && p.open {
                part = Some(b);
            } else {
                all.push(b);
            }
        }
        if all.iter().map(Vec::len).sum::<usize>() > 32 << 20 {
            return Err(BAD);
        }
    }
    let one = &all[0];
    let (mut skip, mut vorbis_, mut flac_block) = (0, None, 0);
    let (config, rate, channels) = match codec {
        Codec::Opus => {
            let n = one.get(9..12).ok_or(BAD)?;
            skip = i64::from(u16::from_le_bytes([n[1], n[2]]));
            (one.clone(), 48000, n[0].into())
        }
        Codec::Vorbis => {
            let n = one.get(11..16).ok_or(BAD)?;
            let rate = u32::from_le_bytes([n[1], n[2], n[3], n[4]]);
            vorbis_ = Some(vorbis(one, &all[2]).ok_or(BAD)?);
            let parts: Vec<&[u8]> = all[..3].iter().map(Vec::as_slice).collect();
            (headers(&parts), rate, n[0].into())
        }
        _ => {
            let info = one.get(17..51).ok_or(BAD)?.to_vec();
            let (rate, channels) = stream_info(&info).ok_or(BAD)?;
            let n = |i: usize| u32::from(u16::from_be_bytes([info[i], info[i + 1]]));
            flac_block = if n(0) == n(2) { n(2) } else { 0 };
            (info, rate, channels)
        }
    };
    if rate == 0 || channels == 0 {
        return Err(BAD);
    }
    let f = Ogg {
        serial,
        codec,
        rate,
        skip,
        vorbis: vorbis_,
        flac_block,
        first: at,
        open: HashMap::new(),
        split: HashMap::new(),
        clock_at: HashMap::new(),
        last: None,
    };
    let track = sound(codec, config, rate, channels);
    Ok(Film::new(vec![track], Box::new(f), at))
}

impl Ogg {
    fn time(&self, value: i64) -> i64 {
        micros(value - self.skip, self.rate)
    }

    fn read(&self, d: &Data, pieces: &Pieces) -> Read<Vec<u8>> {
        let mut out = Vec::new();
        for (at, n) in pieces {
            out.extend(d.get(*at, *n as usize)?);
        }
        Ok(out)
    }

    /// The first page of the sound at or after `at` that says its time.
    fn next(&self, d: &Data, at: u64) -> Read<Option<(u64, i64)>> {
        let mut p = at;
        let end = at + (1 << 18);
        while p < end {
            let b = d.peek(p, 4096 + 4)?;
            if b.len() < 5 {
                return Ok(None);
            }
            let Some(i) = b.windows(5).position(|w| w == b"OggS\0") else {
                p += b.len() as u64 - 4;
                continue;
            };
            p += i as u64;
            match page(d, p) {
                Ok(q) if q.serial == self.serial && q.granule >= 0 => {
                    // What begins after this page is later than that.
                    return Ok(Some((q.end, self.time(q.granule))));
                }
                Ok(q) => p = q.end,
                Err(Stop::Need(r)) => return Err(Stop::Need(r)),
                Err(_) => p += 1,
            }
        }
        Ok(None)
    }
}

impl Format for Ogg {
    fn scan(
        &mut self,
        d: &Data,
        at: u64,
        clocks: &mut Clocks,
        out: &mut Vec<(usize, Sample)>,
    ) -> Read<Option<u64>> {
        if d.ends(at) {
            return Ok(None);
        }
        let p = match page(d, at) {
            Err(Stop::Broken(_)) => return Ok(None),
            p => p?,
        };
        if p.begins && p.serial != self.serial {
            // Another sound after this one.
            return Ok(None);
        }
        let mut before = self.open.get(&at).cloned();
        if p.serial != self.serial {
            if let Some(o) = before {
                self.open.insert(p.end, o);
            }
            return Ok(Some(p.end));
        }
        let mut packets: Vec<Pieces> = Vec::new();
        let n = p.packets.len();
        let mut rest = None;
        for (i, piece) in p.packets.iter().enumerate() {
            let mut whole = match (i, p.goes_on) {
                // Its beginning may have been left out by a seek.
                (0, true) => match before.take() {
                    Some(b) => b,
                    None if p.open && n == 1 => return Ok(Some(p.end)),
                    None => continue,
                },
                _ => Vec::new(),
            };
            whole.push(*piece);
            if i + 1 == n && p.open {
                rest = Some(whole);
            } else {
                packets.push(whole);
            }
        }
        // How long each is. In a Vorbis packet half of each block overlaps
        // with the one before: `clocks` has its size, after its own.
        let mut lengths = Vec::new();
        let mut block = clocks[0];
        for k in &packets {
            let b = self.read(d, k)?;
            lengths.push(match self.codec {
                Codec::Opus => opus_length(&b).unwrap_or(0),
                Codec::Vorbis => {
                    let now = self.vorbis.as_ref().and_then(|v| v.block(&b)).unwrap_or(0);
                    let l = if block > 0 { (block + now) / 4 } else { 0 };
                    block = now;
                    l
                }
                _ => flac_frame(&b, self.flac_block).map_or(0, |f| f.1.into()),
            });
        }
        clocks[0] = block;
        let all: i64 = lengths.iter().sum();
        if p.granule >= 0 {
            self.last = Some(self.last.unwrap_or(0).max(p.granule));
        }
        // The last page of a sound may end within a packet, so it is counted
        // from the beginning there; elsewhere from the end.
        let mut v = match self.clock_at.get(&at) {
            Some(v) => *v,
            // Of a sound with one page only its end is cut off.
            None if p.granule >= 0 && !(p.ends && at == self.first) => p.granule - all,
            None => 0,
        };
        for (k, l) in packets.iter().zip(lengths) {
            let at = k[0].0;
            let end = k.last().map_or(at, |e| e.0 + u64::from(e.1));
            if k.len() > 1 {
                self.split.insert(at, k.clone());
            }
            let mut upto = v + l;
            if p.granule >= 0 {
                upto = upto.min(p.granule.max(v));
            }
            let pts = self.time(v);
            let s = Sample {
                at,
                size: (end - at).min(u64::from(u32::MAX)) as u32,
                pts,
                dts: pts,
                length: self.time(upto) - pts,
                key: true,
            };
            out.push((0, s));
            v += l;
        }
        if let Some(r) = rest {
            self.open.insert(p.end, r);
        }
        self.clock_at.insert(p.end, v);
        Ok(Some(p.end))
    }

    fn place(&mut self, d: &Data, t: i64) -> Read<Option<(u64, Clocks)>> {
        let (Some(size), Some(long)) = (d.size, self.duration(d)) else {
            return Ok(None);
        };
        // Opus needs a little time to find into the sound.
        let t = t - 100_000;
        let at = hunt(self.first, size, long, t, |p| self.next(d, p))?;
        Ok((at > self.first).then(|| (at, vec![0])))
    }

    fn duration(&self, d: &Data) -> Option<i64> {
        // The last page says so.
        let size = d.size?;
        let from = size.saturating_sub(1 << 16);
        let tail = d.get(from, (size - from) as usize).ok()?;
        let mut last = None;
        for i in 0..tail.len().saturating_sub(27) {
            if &tail[i..i + 5] == b"OggS\0" {
                let mut b = Bytes::new(&tail[i + 6..]);
                let granule = b.le(8)? as i64;
                if b.le(4)? as u32 == self.serial && granule >= 0 {
                    last = Some(granule);
                }
            }
        }
        last.or(self.last).map(|g| self.time(g))
    }

    fn bytes(&self, d: &Data, s: &Sample) -> Read<Vec<u8>> {
        match self.split.get(&s.at) {
            Some(p) => self.read(d, p),
            None => d.get(s.at, s.size as usize),
        }
    }

    fn wishes(&self, d: &Data) -> Option<std::ops::Range<u64>> {
        let size = d.size?;
        let from = size.saturating_sub(1 << 16);
        (!d.has(from..size)).then_some(from..size)
    }
}
