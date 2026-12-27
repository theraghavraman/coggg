//! Formats that are one sound from beginning to end: MP3, AAC (ADTS), WAV
//! and FLAC.

use crate::data::{Bits, Bytes, Data, Read, Stop};
use crate::film::{micros, Clocks, Codec, Film, Format, Kind, Pcm, Sample, Track};
use crate::mp4::AAC_RATES;

/// How far to look for the next frame where one should have begun.
const SEARCH: usize = 1 << 16;

pub fn sound(codec: Codec, config: Vec<u8>, rate: u32, channels: u16) -> Track {
    Track {
        id: 1,
        kind: Kind::Audio { rate, channels },
        codec,
        config,
        language: String::new(),
        label: String::new(),
        prefix: Vec::new(),
    }
}

/// Where the sound begins after ID3 tags, which may hold pictures.
pub fn after_tags(d: &Data) -> Read<u64> {
    let mut at = 0u64;
    for _ in 0..8 {
        let h = d.peek(at, 10)?;
        if h.len() < 10 || &h[..3] != b"ID3" {
            break;
        }
        let size = h[6..10]
            .iter()
            .fold(0u64, |v, b| v << 7 | u64::from(b & 127));
        at += 10 + size + if h[5] & 0x10 != 0 { 10 } else { 0 };
    }
    Ok(at)
}

/// The place for time `t`, found by looking at a few: `probe` finds the first
/// part at or after a place, and its time. Never one after `t`, but `first`.
pub fn hunt(
    first: u64,
    end: u64,
    long: i64,
    t: i64,
    mut probe: impl FnMut(u64) -> Read<Option<(u64, i64)>>,
) -> Read<u64> {
    let (mut lo, mut hi) = ((first, 0i64), (end, long.max(1)));
    for _ in 0..16 {
        if hi.0.saturating_sub(lo.0) < 1 << 16 || hi.1 <= lo.1 {
            break;
        }
        let part = (t - lo.1).max(0) as f64 / (hi.1 - lo.1) as f64;
        // A little sooner than it seems, as what is found is later.
        let guess = lo.0 as f64 + (hi.0 - lo.0) as f64 * part.min(1.0);
        let guess = (guess as u64).saturating_sub(1 << 15);
        let guess = guess.clamp(lo.0 + 1, hi.0 - 1);
        match probe(guess)? {
            Some((at, time)) if time <= t && at > lo.0 => {
                // Near enough.
                let near = t - time < crate::film::SECOND;
                lo = (at, time);
                if near {
                    break;
                }
            }
            Some((_, time)) if time > t => hi = (guess, time),
            _ => hi.0 = guess,
        }
    }
    Ok(lo.0)
}

// -------------------------------------------------------------------- MP3

#[derive(Clone, Copy, Debug, PartialEq)]
struct Mp3Frame {
    size: u32,
    /// Values for each channel.
    long: u32,
    rate: u32,
    channels: u16,
    /// Bits a second.
    speed: u32,
    /// Bytes before the sound begins, where a `Xing` header would be.
    side: usize,
}

fn mp3_frame(h: &[u8]) -> Option<Mp3Frame> {
    let mut b = Bits::new(h);
    if b.get(11)? != 0x7ff {
        return None;
    }
    let version = b.get(2)?;
    let layer = b.get(2)?;
    b.get(1)?;
    let (speed, rate, pad) = (b.get(4)? as usize, b.get(2)? as usize, b.get(1)?);
    b.get(1)?;
    let one = b.get(2)? == 3;
    if version == 1 || layer == 0 {
        return None;
    }
    let old = version == 3;
    const SPEEDS: [[u32; 15]; 5] = [
        [
            0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448,
        ],
        [
            0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384,
        ],
        [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ],
        [
            0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256,
        ],
        [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
    ];
    let row = match (old, layer) {
        (true, 3) => 0,
        (true, 2) => 1,
        (true, _) => 2,
        (false, 3) => 3,
        (false, _) => 4,
    };
    let speed = *SPEEDS[row].get(speed).filter(|s| **s > 0)? * 1000;
    let rate = *[44100, 48000, 32000].get(rate)?
        / match version {
            3 => 1,
            2 => 2,
            _ => 4,
        };
    let long = match (layer, old) {
        (3, _) => 384,
        (2, _) | (1, true) => 1152,
        _ => 576,
    };
    let size = match layer {
        3 => (12 * speed / rate + pad) * 4,
        _ => long / 8 * speed / rate + pad,
    };
    Some(Mp3Frame {
        size,
        long,
        rate,
        channels: if one { 1 } else { 2 },
        speed,
        side: match (old, one) {
            (true, false) => 36,
            (true, true) | (false, false) => 21,
            (false, true) => 13,
        },
    })
}

struct Mp3 {
    first: u64,
    like: Mp3Frame,
    /// Frames in all and bytes, from a `Xing` or `Info` header.
    frames: Option<u32>,
    bytes: Option<u32>,
    /// For each hundredth of the time, how many 256ths of the bytes,
    /// counted from `head`, where the header is.
    toc: Option<Vec<u8>>,
    head: u64,
    /// All frames have the same size, but for a byte.
    even: bool,
    /// Values that the encoder put before and after the sound.
    before: u32,
    after: u32,
}

/// The next frame at or after `at` that another like it follows.
fn next_mp3(d: &Data, at: u64, like: Option<&Mp3Frame>) -> Read<Option<(u64, Mp3Frame)>> {
    let same = |f: &Mp3Frame| like.is_none_or(|l| l.rate == f.rate && l.long == f.long);
    let mut p = at;
    while p < at + SEARCH as u64 {
        let h = d.peek(p, 4)?;
        if h.len() < 4 {
            return Ok(None);
        }
        if let Some(f) = mp3_frame(&h).filter(same) {
            let after = d.peek(p + u64::from(f.size), 4)?;
            let last = after.len() < 4 || after.starts_with(b"TAG") || after.starts_with(b"APE");
            // Right where it should be, one frame is enough.
            let next = mp3_frame(&after).is_some_and(|n| n.rate == f.rate);
            if next || last || (p == at && like.is_some()) {
                return Ok(Some((p, f)));
            }
        }
        // Where the next possible beginning is.
        let more = d.peek(p + 1, 4096)?;
        let step = more.iter().position(|b| *b == 0xff);
        p += 1 + step.unwrap_or(more.len()) as u64;
        if more.is_empty() {
            return Ok(None);
        }
    }
    Ok(None)
}

pub fn mp3(d: &Data, at: u64) -> Read<Film> {
    let found = next_mp3(d, at, None)?;
    let (at, like) = found.ok_or(Stop::Broken("not an MP3 file"))?;
    let mut f = Mp3 {
        first: at,
        like,
        frames: None,
        bytes: None,
        toc: None,
        head: at,
        even: true,
        before: 0,
        after: 0,
    };
    let head = d.peek(at, like.size as usize)?;
    if let Some(n) = f.xing(&head) {
        f.first += n;
        // That frame may be larger than those with sound.
        if let Some((_, first)) = next_mp3(d, f.first, None)? {
            f.like = first;
        }
    }
    let track = sound(Codec::Mp3, Vec::new(), like.rate, like.channels);
    let first = f.first;
    Ok(Film::new(vec![track], Box::new(f), first))
}

impl Mp3 {
    /// The first frame may only say things about the others. Returns its size.
    fn xing(&mut self, head: &[u8]) -> Option<u64> {
        let mut b = Bytes::new(head.get(self.like.side..)?);
        let name = b.take(4)?;
        if name != b"Xing" && name != b"Info" {
            return None;
        }
        self.even = name == b"Info";
        let flags = b.u32()?;
        if flags & 1 != 0 {
            self.frames = b.u32().filter(|n| *n > 0);
        }
        if flags & 2 != 0 {
            self.bytes = b.u32().filter(|n| *n > 0);
        }
        if flags & 4 != 0 {
            self.toc = b.take(100).map(<[u8]>::to_vec);
        }
        if flags & 8 != 0 {
            b.u32();
        }
        // What LAME and its like add: how much silence is around the sound.
        if let Some(l) = b.take(24) {
            if l[0].is_ascii_alphabetic() {
                let v = u32::from_be_bytes([0, l[21], l[22], l[23]]);
                // A decoder adds another 529 values.
                (self.before, self.after) = ((v >> 12) + 529, (v & 0xfff).saturating_sub(529));
            }
        }
        Some(self.like.size.into())
    }

    fn time(&self, values: i64) -> i64 {
        micros(values - i64::from(self.before), self.like.rate)
    }
}

impl Format for Mp3 {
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
        let Some((at, f)) = next_mp3(d, at, Some(&self.like))? else {
            return Ok(None);
        };
        // The last one may have been cut off.
        if d.size.is_some_and(|s| at + u64::from(f.size) > s) {
            return Ok(None);
        }
        let begin = clocks[0];
        clocks[0] += i64::from(f.long);
        let pts = self.time(begin);
        let s = Sample {
            at,
            size: f.size,
            pts,
            dts: pts,
            length: self.time(clocks[0]) - pts,
            key: true,
        };
        out.push((0, s));
        Ok(Some(at + u64::from(f.size)))
    }

    fn place(&mut self, d: &Data, t: i64) -> Read<Option<(u64, Clocks)>> {
        let (Some(long), Some(size)) = (self.duration(d), d.size) else {
            return Ok(None);
        };
        // A little sooner: a frame needs what is left of those before it.
        let t = (t - 200_000).max(0);
        let one_frame = i64::from(self.like.long);
        let values = (t as f64 / 1e6 * f64::from(self.like.rate)) as i64;
        let frame = (values + i64::from(self.before)) / one_frame;
        if frame <= 2 {
            return Ok(None);
        }
        let all = self.bytes.map_or(size - self.head.min(size), u64::from) as f64;
        let at = match &self.toc {
            _ if self.even => {
                let f = &self.like;
                let one = f64::from(f.long / 8 * f.speed) / f64::from(f.rate);
                self.first + (frame as f64 * one) as u64 - 2
            }
            Some(toc) => {
                let p = (t as f64 / long.max(1) as f64 * 100.0).min(99.0);
                let (a, i) = (f64::from(toc[p as usize]), p as usize);
                let b = toc.get(i + 1).map_or(256.0, |b| f64::from(*b));
                self.head + ((a + (b - a) * p.fract()) / 256.0 * all) as u64
            }
            None => self.head + (t as f64 / long.max(1) as f64 * all) as u64,
        };
        Ok(Some((at.max(self.first), vec![frame * one_frame])))
    }

    fn duration(&self, d: &Data) -> Option<i64> {
        if let Some(n) = self.frames {
            let values = i64::from(n) * i64::from(self.like.long);
            let sound = values - i64::from(self.before) - i64::from(self.after);
            return Some(micros(sound.max(0), self.like.rate));
        }
        let bytes = d.size?.checked_sub(self.first)?;
        let bits = (bytes * 8).min(1 << 60) as i64;
        Some(micros(bits, self.like.speed))
    }
}

// -------------------------------------------------------------------- AAC

#[derive(Clone, Copy, PartialEq)]
struct AacFrame {
    head: u32,
    size: u32,
    kind: u32,
    rate: u32,
    channels: u32,
    blocks: u32,
}

fn aac_frame(h: &[u8]) -> Option<AacFrame> {
    let mut b = Bits::new(h);
    if b.get(12)? != 0xfff {
        return None;
    }
    b.get(1)?;
    if b.get(2)? != 0 {
        return None;
    }
    let bare = b.get(1)? == 1;
    let kind = b.get(2)?;
    let rate = b.get(4)?;
    b.get(1)?;
    let channels = b.get(3)?;
    b.get(4)?;
    let size = b.get(13)?;
    b.get(11)?;
    let blocks = b.get(2)? + 1;
    let head = if bare { 7 } else { 9 };
    let fine = size > head && (rate as usize) < AAC_RATES.len();
    fine.then_some(AacFrame {
        head,
        size,
        kind,
        rate,
        channels,
        blocks,
    })
}

struct Aac {
    first: u64,
    like: AacFrame,
    /// Bytes and values so far, for a guess at the length.
    seen: (u64, i64),
    ended: Option<i64>,
}

pub fn aac(d: &Data, at: u64) -> Read<Film> {
    let bad = Stop::Broken("not an AAC file");
    let like = aac_frame(&d.peek(at, 7)?).ok_or(bad.clone())?;
    let after = d.peek(at + u64::from(like.size), 7)?;
    if after.len() == 7 && aac_frame(&after).is_none() {
        return Err(bad);
    }
    let config = ((like.kind + 1) << 11 | like.rate << 7 | like.channels << 3) as u16;
    let rate = AAC_RATES[like.rate as usize];
    let channels = match like.channels {
        0 => 2,
        7 => 8,
        n => n as u16,
    };
    let track = sound(Codec::Aac, config.to_be_bytes().to_vec(), rate, channels);
    let f = Aac {
        first: at,
        like,
        seen: (0, 0),
        ended: None,
    };
    Ok(Film::new(vec![track], Box::new(f), at))
}

impl Aac {
    fn rate(&self) -> u32 {
        AAC_RATES[self.like.rate as usize]
    }
}

impl Format for Aac {
    fn scan(
        &mut self,
        d: &Data,
        at: u64,
        clocks: &mut Clocks,
        out: &mut Vec<(usize, Sample)>,
    ) -> Read<Option<u64>> {
        let mut p = at;
        let f = loop {
            let h = d.peek(p, 7)?;
            if h.len() < 7 || p > at + SEARCH as u64 {
                self.ended = (self.seen.1 >= clocks[0]).then_some(clocks[0]);
                return Ok(None);
            }
            match aac_frame(&h).filter(|f| f.rate == self.like.rate) {
                Some(f) => break f,
                None => p += 1,
            }
        };
        if d.size.is_some_and(|s| p + u64::from(f.size) > s) {
            return Ok(None);
        }
        let pts = micros(clocks[0], self.rate());
        clocks[0] += i64::from(f.blocks) * 1024;
        let s = Sample {
            at: p + u64::from(f.head),
            size: f.size - f.head,
            pts,
            dts: pts,
            length: micros(clocks[0], self.rate()) - pts,
            key: true,
        };
        out.push((0, s));
        let next = p + u64::from(f.size);
        if clocks[0] > self.seen.1 {
            self.seen = (next - self.first, clocks[0]);
        }
        Ok(Some(next))
    }

    fn place(&mut self, d: &Data, t: i64) -> Read<Option<(u64, Clocks)>> {
        let (Some(long), Some(size)) = (self.duration(d), d.size) else {
            return Ok(None);
        };
        let part = (t - 200_000).max(0) as f64 / long.max(1) as f64;
        let values = (t - 200_000).max(0) as f64 / 1e6 * f64::from(self.rate());
        let at = self.first + (part * (size - self.first.min(size)) as f64) as u64;
        let clock = values as i64 / 1024 * 1024;
        Ok((clock > 0).then(|| (at, vec![clock])))
    }

    fn duration(&self, d: &Data) -> Option<i64> {
        if let Some(e) = self.ended {
            return Some(micros(e, self.rate()));
        }
        let (bytes, values) = self.seen;
        let all = d.size?.checked_sub(self.first)?;
        let values = values as f64 * all as f64 / bytes.max(1) as f64;
        (bytes > 0).then(|| micros(values as i64, self.rate()))
    }
}

// -------------------------------------------------------------------- WAV

struct Wav {
    begin: u64,
    /// Bytes of sound, if the file says so.
    size: Option<u64>,
    /// Bytes of one value of all channels.
    one: u64,
    rate: u32,
}

pub fn wav(d: &Data) -> Read<Film> {
    let bad = || Stop::Broken("a WAV file that CoGgg can't read");
    let mut at = 12;
    let mut format = None;
    loop {
        let h = d.get(at, 8)?;
        let size = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
        let begin = at + 8;
        match &h[..4] {
            b"fmt " => format = Some(d.get(begin, size.min(64) as usize)?),
            b"data" => {
                let f = format.ok_or_else(bad)?;
                let mut b = Bytes::new(&f);
                let mut read = || {
                    let mut kind = b.le(2)?;
                    let (channels, rate) = (b.le(2)? as u16, b.le(4)? as u32);
                    b.take(6)?;
                    let bits = b.le(2)? as u8;
                    if kind == 0xfffe {
                        b.take(8)?;
                        kind = b.le(2)?;
                    }
                    let pcm = match (kind, bits) {
                        (1, 8 | 16 | 24 | 32) => Pcm::Whole(bits),
                        (3, 32 | 64) => Pcm::Float(bits),
                        (6, 8) => Pcm::ALaw,
                        (7, 8) => Pcm::MuLaw,
                        _ => return None,
                    };
                    let fine = (1..=32).contains(&channels) && (1..=768_000).contains(&rate);
                    fine.then_some((pcm, channels, rate))
                };
                let (pcm, channels, rate) = read().ok_or_else(bad)?;
                let unknown = size == 0 || size == u32::MAX;
                let f = Wav {
                    begin,
                    size: (!unknown).then_some(size.into()),
                    one: pcm.bytes() as u64 * u64::from(channels),
                    rate,
                };
                let track = sound(Codec::Pcm(pcm), Vec::new(), rate, channels);
                return Ok(Film::new(vec![track], Box::new(f), begin));
            }
            _ => {}
        }
        at = begin + u64::from(size) + u64::from(size & 1);
    }
}

impl Wav {
    fn end(&self, d: &Data) -> Option<u64> {
        let said = self.size.map(|s| self.begin + s);
        match (said, d.size) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn time(&self, at: u64) -> i64 {
        micros((at.saturating_sub(self.begin) / self.one) as i64, self.rate)
    }
}

/// Values of plain sound that go together as one sample.
const TOGETHER: u64 = 2048;

impl Format for Wav {
    fn scan(
        &mut self,
        d: &Data,
        at: u64,
        _: &mut Clocks,
        out: &mut Vec<(usize, Sample)>,
    ) -> Read<Option<u64>> {
        let end = self.end(d).unwrap_or(u64::MAX);
        let size = (TOGETHER * self.one).min(end.saturating_sub(at) / self.one * self.one);
        if size == 0 {
            return Ok(None);
        }
        // Unlike in other formats, nothing has to be read to know this; but
        // without an end it would go on for ever.
        if end == u64::MAX && !d.has(at..at + size) {
            return Err(Stop::Need(d.until(at)..at + size));
        }
        let pts = self.time(at);
        let s = Sample {
            at,
            size: size as u32,
            pts,
            dts: pts,
            length: self.time(at + size) - pts,
            key: true,
        };
        out.push((0, s));
        Ok(Some(at + size))
    }

    fn place(&mut self, d: &Data, t: i64) -> Read<Option<(u64, Clocks)>> {
        let values = (t.max(0) as u128 * u128::from(self.rate) / 1_000_000) as u64;
        let at = self.begin + values / TOGETHER * TOGETHER * self.one;
        let inside = self.end(d).is_some_and(|e| at < e);
        Ok(inside.then(|| (at, vec![0])))
    }

    fn duration(&self, d: &Data) -> Option<i64> {
        self.end(d).map(|e| self.time(e))
    }

    fn has_table(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------- FLAC

/// Values a second and channels, from a STREAMINFO.
pub fn stream_info(b: &[u8]) -> Option<(u32, u16)> {
    let mut b = Bits::new(b.get(10..34)?);
    let rate = b.get(20)?;
    let channels = b.get(3)? + 1;
    (rate > 0).then_some((rate, channels as u16))
}

struct Flac {
    first: u64,
    rate: u32,
    /// Values in all.
    long: u64,
    /// Values of a frame, if all have the same, and bytes of the largest.
    block: u32,
    largest: usize,
    /// Values and places after `first`.
    seek: Vec<(u64, u64)>,
}

pub fn flac(d: &Data, at: u64) -> Read<Film> {
    let bad = Stop::Broken("not a FLAC file");
    let mut p = at + 4;
    let mut info = Vec::new();
    let mut seek = Vec::new();
    loop {
        let h = d.get(p, 4)?;
        let size = u32::from_be_bytes([0, h[1], h[2], h[3]]);
        match h[0] & 127 {
            0 => info = d.get(p + 4, size.min(34) as usize)?,
            3 => {
                let b = d.get(p + 4, size as usize)?;
                let points = b.as_chunks::<18>().0.iter().filter_map(|c| {
                    let mut b = Bytes::new(c);
                    Some((b.u64()?, b.u64()?))
                });
                seek = points.filter(|s| s.0 != u64::MAX).collect();
            }
            127 => return Err(bad),
            _ => {}
        }
        p += 4 + u64::from(size);
        if h[0] & 128 != 0 {
            break;
        }
    }
    let (rate, channels) = stream_info(&info).ok_or(bad)?;
    let n = |i: usize, k: usize| {
        info[i..i + k]
            .iter()
            .fold(0u64, |v, b| v << 8 | u64::from(*b))
    };
    let (least, most) = (n(0, 2) as u32, n(2, 2) as u32);
    let f = Flac {
        first: p,
        rate,
        long: n(13, 5) & 0xf_ffff_ffff,
        block: if least == most { most } else { 0 },
        largest: n(7, 3) as usize,
        seek,
    };
    let track = sound(Codec::Flac, info, rate, channels);
    Ok(Film::new(vec![track], Box::new(f), p))
}

/// The first value of a frame and how many it has, if one begins here.
/// `block`: values of each frame, where they all have the same.
pub fn flac_frame(b: &[u8], block: u32) -> Option<(u64, u32)> {
    let mut r = Bits::new(b);
    if r.get(15)? != 0x7ffc {
        return None;
    }
    let own = r.get(1)? == 1;
    let (long, rate, channels, bits) = (r.get(4)?, r.get(4)?, r.get(4)?, r.get(3)?);
    if r.get(1)? != 0 || long == 0 || rate == 15 || channels > 10 || bits == 3 {
        return None;
    }
    // Its number, written like a character in UTF-8, but up to 36 bits.
    let mut at = r.used();
    let head = *b.get(at)?;
    let more = head.leading_ones() as usize;
    if more == 1 || more > 7 {
        return None;
    }
    let mut n = u64::from(head) & (0x7fu64 >> more);
    for c in b.get(at + 1..at + more.max(1))? {
        if c & 0xc0 != 0x80 {
            return None;
        }
        n = n << 6 | u64::from(c & 63);
    }
    at += more.max(1);
    let long = match long {
        1 => 192,
        2..=5 => 576 << (long - 2),
        6 => {
            at += 1;
            u32::from(*b.get(at - 1)?) + 1
        }
        7 => {
            at += 2;
            u32::from(u16::from_be_bytes([*b.get(at - 2)?, *b.get(at - 1)?])) + 1
        }
        _ => 256 << (long - 8),
    };
    at += match rate {
        12 => 1,
        13 | 14 => 2,
        _ => 0,
    };
    let crc = b.get(..at)?.iter().fold(0u8, |mut c, b| {
        c ^= b;
        for _ in 0..8 {
            c = if c & 128 != 0 { c << 1 ^ 7 } else { c << 1 };
        }
        c
    });
    if *b.get(at)? != crc {
        return None;
    }
    let first = if own {
        n
    } else {
        n * u64::from(if block > 0 { block } else { long })
    };
    Some((first, long))
}

impl Flac {
    /// The first frame at or after `at`.
    fn next(&self, d: &Data, at: u64, search: usize) -> Read<Option<(u64, u64, u32)>> {
        let mut p = at;
        while p < at + search as u64 {
            let b = d.peek(p, 4096 + 16)?;
            let last = b.len() < 4096 + 16;
            for i in 0..b.len().min(4096) {
                if b[i] == 0xff {
                    if let Some((first, long)) = flac_frame(&b[i..], self.block) {
                        return Ok(Some((p + i as u64, first, long)));
                    }
                }
            }
            if last {
                break;
            }
            p += 4096;
        }
        Ok(None)
    }

    fn time(&self, values: u64) -> i64 {
        micros(values.min(1 << 60) as i64, self.rate)
    }
}

impl Format for Flac {
    fn scan(
        &mut self,
        d: &Data,
        at: u64,
        _: &mut Clocks,
        out: &mut Vec<(usize, Sample)>,
    ) -> Read<Option<u64>> {
        let Some((at, first, long)) = self.next(d, at, SEARCH)? else {
            return Ok(None);
        };
        // It ends where the next one begins.
        let search = self.largest.max(SEARCH) + 4096;
        let mut p = at + 2;
        let end = loop {
            match self.next(d, p, search)? {
                Some((e, f, _)) if f == first + u64::from(long) => break e,
                Some((e, ..)) if e < at + search as u64 => p = e + 1,
                _ => break d.size.unwrap_or(p),
            }
        };
        let pts = self.time(first);
        let s = Sample {
            at,
            size: u32::try_from(end - at).map_err(|_| Stop::Broken("a FLAC frame"))?,
            pts,
            dts: pts,
            length: self.time(first + u64::from(long)) - pts,
            key: true,
        };
        out.push((0, s));
        Ok((!d.ends(end)).then_some(end))
    }

    fn place(&mut self, d: &Data, t: i64) -> Read<Option<(u64, Clocks)>> {
        let values = (t.max(0) as u128 * u128::from(self.rate) / 1_000_000) as u64;
        let i = self.seek.partition_point(|s| s.0 <= values);
        if let Some(i) = i.checked_sub(1) {
            return Ok(Some((self.first + self.seek[i].1, vec![0])));
        }
        let (Some(size), true) = (d.size, self.long > 0) else {
            return Ok(None);
        };
        let long = self.time(self.long);
        let at = hunt(self.first, size, long, t, |p| {
            let f = self.next(d, p, SEARCH)?;
            Ok(f.map(|(at, first, _)| (at, self.time(first))))
        })?;
        Ok(Some((at, vec![0])))
    }

    fn duration(&self, _: &Data) -> Option<i64> {
        (self.long > 0).then(|| self.time(self.long))
    }
}
