//! What all file formats come to: tracks, and in them samples, each with its
//! place in the file and its time.

use crate::data::{Data, Read, Stop};
use std::collections::BTreeMap;
use std::ops::Range;

/// Times are in millionths of a second.
pub const SECOND: i64 = 1_000_000;

/// How much sooner a sound is read than it is heard after a seek.
const RUN_UP: i64 = 100_000;

/// Most samples a stretch of a file may have: some 40 hours of a film.
const MOST_SAMPLES: usize = 16_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Codec {
    H264,
    H265,
    Vp8,
    Vp9,
    Av1,
    Aac,
    Mp3,
    Opus,
    Vorbis,
    Flac,
    Pcm(Pcm),
}

/// How plain sound is written down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pcm {
    /// Whole numbers of so many bits, the smallest byte first. 8 bits are
    /// without a sign.
    Whole(u8),
    /// The same with the largest byte first.
    Big(u8),
    Float(u8),
    ALaw,
    MuLaw,
}

impl Pcm {
    /// Bytes of one value.
    pub fn bytes(self) -> usize {
        match self {
            Pcm::Whole(b) | Pcm::Big(b) | Pcm::Float(b) => usize::from(b / 8),
            Pcm::ALaw | Pcm::MuLaw => 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Video {
        width: u32,
        height: u32,
        /// Degrees it has to be turned by, to the right.
        turned: u16,
    },
    Audio {
        rate: u32,
        channels: u16,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub id: u32,
    pub kind: Kind,
    pub codec: Codec,
    /// What the decoder has to know first, as the format has it: `avcC`,
    /// `hvcC`, `vpcC`, `av1C`, an AudioSpecificConfig, an `OpusHead`, the
    /// three headers of Vorbis (each after its length in four bytes), or
    /// FLAC's STREAMINFO.
    pub config: Vec<u8>,
    pub language: String,
    pub label: String,
    /// Bytes that were left out at the beginning of each sample.
    pub prefix: Vec<u8>,
}

impl Track {
    pub fn is_video(&self) -> bool {
        matches!(self.kind, Kind::Video { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub at: u64,
    pub size: u32,
    /// When it is shown, and when it is decoded.
    pub pts: i64,
    pub dts: i64,
    pub length: i64,
    /// Can be decoded without the ones before it.
    pub key: bool,
}

/// A sample with its bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct Packet {
    pub track: usize,
    pub sample: Sample,
    pub bytes: Vec<u8>,
}

/// What a format keeps in mind while it reads on: a clock for each track.
pub type Clocks = Vec<i64>;

/// A file format, once the beginning of a file has been read.
pub trait Format: Send {
    /// Read the next part of the file, at `at`. What is in it goes to `out`,
    /// with the number of its track. Returns where the next part is, or
    /// `None` after the last one.
    fn scan(
        &mut self,
        d: &Data,
        at: u64,
        clocks: &mut Clocks,
        out: &mut Vec<(usize, Sample)>,
    ) -> Read<Option<u64>>;

    /// A part of the file to read from for what is shown at `t`: not after
    /// it, and not long before it if that can be known.
    fn place(&mut self, d: &Data, t: i64) -> Read<Option<(u64, Clocks)>>;

    /// How long the film is, if the file says so (or has by now).
    fn duration(&self, d: &Data) -> Option<i64>;

    /// Whether all samples are known without loading more.
    fn has_table(&self) -> bool {
        false
    }

    /// The bytes of a sample.
    fn bytes(&self, d: &Data, s: &Sample) -> Read<Vec<u8>> {
        d.get(s.at, s.size as usize)
    }

    /// Part of the file that would say more about the whole, if it can be
    /// had without what lies before it.
    fn wishes(&self, _: &Data) -> Option<Range<u64>> {
        None
    }
}

/// A part of the file that has been read without a gap.
#[derive(Default)]
struct Stretch {
    /// Where to read on. `None`: the end was reached.
    next: Option<u64>,
    clocks: Clocks,
    /// For each track, in the order they are decoded.
    samples: Vec<Vec<Sample>>,
}

/// A film or sound whose beginning has been read.
pub struct Film {
    pub tracks: Vec<Track>,
    format: Box<dyn Format>,
    stretches: BTreeMap<u64, Stretch>,
    found: Vec<(usize, Sample)>,
}

/// How far a player has read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cursor {
    stretch: u64,
    /// The next sample of each track.
    next: Vec<usize>,
}

impl Film {
    /// `at`: where the first samples are.
    pub(crate) fn new(tracks: Vec<Track>, format: Box<dyn Format>, at: u64) -> Film {
        let mut film = Film {
            tracks,
            format,
            stretches: BTreeMap::new(),
            found: Vec::new(),
        };
        let clocks = vec![0; film.tracks.len()];
        film.begin(at, clocks);
        film
    }

    /// Its tracks, its format, and where its first samples are.
    pub(crate) fn into_parts(self) -> (Vec<Track>, Box<dyn Format>, u64) {
        let at = self.stretches.keys().next().copied().unwrap_or(0);
        (self.tracks, self.format, at)
    }

    fn begin(&mut self, at: u64, clocks: Clocks) {
        let n = self.tracks.len();
        self.stretches.entry(at).or_insert_with(|| Stretch {
            next: Some(at),
            clocks,
            samples: vec![Vec::new(); n],
        });
    }

    pub fn duration(&self, d: &Data) -> Option<f64> {
        let known = self.format.duration(d);
        let read = || {
            // All of it was read: it ends with its last sample.
            let last = self.stretches.values().last()?;
            let ends = last.samples.iter().filter_map(|s| end_of(s)).max();
            ends.filter(|_| last.next.is_none())
        };
        known.or_else(read).map(|t| t as f64 / SECOND as f64)
    }

    /// Read one more part of a stretch. False at its end.
    fn scan(&mut self, d: &Data, from: u64) -> Read<bool> {
        let Some(at) = self.stretches.get(&from).and_then(|s| s.next) else {
            return Ok(false);
        };
        // Where the next stretch begins, that one goes on.
        if at != from && self.stretches.contains_key(&at) {
            let other = self.stretches.remove(&at).unwrap_or_default();
            let s = self.stretches.entry(from).or_default();
            (s.next, s.clocks) = (other.next, other.clocks);
            for (a, b) in s.samples.iter_mut().zip(other.samples) {
                a.extend(b);
            }
            return Ok(true);
        }
        let Some(s) = self.stretches.get_mut(&from) else {
            return Ok(false);
        };
        self.found.clear();
        // A part that isn't there yet must leave no traces.
        let mut clocks = s.clocks.clone();
        let next = self.format.scan(d, at, &mut clocks, &mut self.found)?;
        if next.is_some_and(|n| n < at || n == at && self.found.is_empty()) {
            return Err(Stop::Broken("a part leads back"));
        }
        (s.next, s.clocks) = (next, clocks);
        for (track, sample) in self.found.drain(..) {
            if let Some(l) = s.samples.get_mut(track) {
                if l.len() >= MOST_SAMPLES {
                    return Err(Stop::Broken("too many samples"));
                }
                l.push(sample);
            }
        }
        Ok(true)
    }

    /// Read on through what is loaded.
    pub fn look(&mut self, d: &Data) -> Read<()> {
        let all: Vec<u64> = self.stretches.keys().copied().collect();
        for from in all {
            loop {
                match self.scan(d, from) {
                    Ok(true) => {}
                    Ok(false) | Err(Stop::Need(_)) => break,
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    }

    /// Where to read from to show what is there at `t`, for these tracks.
    /// The first of them leads: the others begin where it does.
    pub fn seek(&mut self, d: &Data, t: i64, tracks: &[usize]) -> Read<Cursor> {
        let t = t.max(0);
        let Some(&lead) = tracks.first() else {
            return Err(Stop::Broken("nothing to play"));
        };
        if let Some(c) = self.within(t, lead) {
            return Ok(c);
        }
        let from = match self.format.place(d, t)? {
            Some((at, clocks)) => {
                self.begin(at, clocks);
                at
            }
            None => match self.stretches.keys().next() {
                Some(k) => *k,
                None => return Err(Stop::Broken("nothing to play")),
            },
        };
        loop {
            // Its stretch may have become part of another.
            if let Some(c) = self.within(t, lead) {
                return Ok(c);
            }
            if !self.scan(d, from)? {
                return self
                    .cursor(from, t, lead)
                    .ok_or(Stop::Broken("nothing to play"));
            }
        }
    }

    /// A cursor in a stretch that is known to have `t`.
    fn within(&self, t: i64, lead: usize) -> Option<Cursor> {
        let (from, _) = self.stretches.iter().find(|(_, s)| {
            let l = &s.samples[lead];
            let first = l.iter().find(|s| s.key);
            let begins = first.is_some_and(|f| f.pts <= t || f.dts <= t);
            begins && end_of(l).is_some_and(|e| e > t)
        })?;
        self.cursor(*from, t, lead)
    }

    /// The last place at or before `t` from which `lead` can be decoded.
    fn cursor(&self, from: u64, t: i64, lead: usize) -> Option<Cursor> {
        let s = self.stretches.get(&from)?;
        let l = s.samples.get(lead)?;
        let after = l.partition_point(|x| x.dts <= t);
        // What is decoded later may be shown sooner, but not by much.
        let near = l[after..].iter().take(32);
        let near = near.take_while(|x| x.dts <= t + SECOND);
        let later = near.enumerate().filter(|(_, x)| x.key && x.pts <= t).last();
        let i = match later {
            Some((i, _)) => after + i,
            None => l[..after]
                .iter()
                .rposition(|x| x.key && x.pts <= t)
                .or_else(|| l.iter().position(|x| x.key))?,
        };
        // A sound needs a run-up: what a decoder gives first isn't right yet.
        let sound = |l: &[Sample], t: i64| {
            let t = t - RUN_UP;
            l.partition_point(|x| x.pts <= t).saturating_sub(1)
        };
        let begin = l[i].pts.min(t);
        let next = s
            .samples
            .iter()
            .enumerate()
            .map(|(k, l)| match self.tracks[k].is_video() {
                true if k == lead => i,
                true => l[..l.partition_point(|x| x.pts <= begin)]
                    .iter()
                    .rposition(|x| x.key)
                    .unwrap_or(0),
                false => sound(l, begin),
            });
        Some(Cursor {
            stretch: from,
            next: next.collect(),
        })
    }

    /// The next sample of `track`, without its bytes. `None` at the end.
    pub fn peek(&mut self, d: &Data, c: &Cursor, track: usize) -> Read<Option<Sample>> {
        loop {
            let s = self.stretches.get(&c.stretch);
            let s = s.ok_or(Stop::Broken("a stretch is gone"))?;
            let i = *c.next.get(track).ok_or(Stop::Broken("no such track"))?;
            if let Some(x) = s.samples[track].get(i) {
                return Ok(Some(*x));
            }
            if !self.scan(d, c.stretch)? {
                return Ok(None);
            }
        }
    }

    /// The next sample of `track`, and on to the one after it.
    pub fn next(&mut self, d: &Data, c: &mut Cursor, track: usize) -> Read<Option<Packet>> {
        let Some(sample) = self.peek(d, c, track)? else {
            return Ok(None);
        };
        let read = self.format.bytes(d, &sample)?;
        c.next[track] += 1;
        let mut bytes = self.tracks[track].prefix.clone();
        bytes.extend(read);
        Ok(Some(Packet {
            track,
            sample,
            bytes,
        }))
    }

    /// Where in the file the player reads on.
    pub fn at(&self, c: &Cursor, tracks: &[usize]) -> Option<u64> {
        let s = self.stretches.get(&c.stretch)?;
        let next = tracks.iter().filter_map(|&t| {
            let l = s.samples.get(t)?;
            l.get(*c.next.get(t)?).map(|x| x.at)
        });
        next.min().or(s.next)
    }

    /// The times that could be played without loading more, in seconds.
    pub fn buffered(&self, d: &Data, tracks: &[usize]) -> Vec<(f64, f64)> {
        let mut out: Option<Vec<Range<i64>>> = None;
        for &t in tracks {
            let mut l: Vec<Range<i64>> = Vec::new();
            for s in self.stretches.values() {
                let Some(s) = s.samples.get(t) else { continue };
                for r in d.have() {
                    l.extend(times(s, r));
                }
            }
            let l = joined(l);
            out = Some(match out {
                None => l,
                Some(o) => both(&o, &l),
            });
        }
        let s = |t: i64| t.max(0) as f64 / SECOND as f64;
        let out = out.unwrap_or_default().into_iter();
        out.map(|r| (s(r.start), s(r.end)))
            .filter(|r| r.0 < r.1)
            .collect()
    }

    /// All samples of a track that are known, for tests.
    pub fn samples(&self, track: usize) -> Vec<Sample> {
        let all = self.stretches.values();
        all.flat_map(|s| s.samples[track].iter().copied()).collect()
    }

    pub fn has_table(&self) -> bool {
        self.format.has_table()
    }

    /// See [`Format::wishes`].
    pub fn wishes(&self, d: &Data) -> Option<Range<u64>> {
        self.format.wishes(d)
    }

    /// Whether the end of the file has been read.
    pub fn is_done(&self) -> bool {
        self.stretches
            .values()
            .last()
            .is_none_or(|s| s.next.is_none())
    }
}

/// When the last of these is over.
fn end_of(l: &[Sample]) -> Option<i64> {
    let last = l.iter().rev().take(32);
    last.map(|s| s.pts + s.length).max()
}

/// The time that the samples within a part of the file fill.
fn times(l: &[Sample], r: &Range<u64>) -> Option<Range<i64>> {
    let a = l.partition_point(|s| s.at < r.start);
    let b = l.partition_point(|s| s.at + u64::from(s.size) <= r.end);
    let l = l.get(a..b).filter(|l| !l.is_empty())?;
    let begin = l.iter().take(32).map(|s| s.pts).min()?;
    Some(begin..end_of(l)?)
}

/// Ranges in order, those that touch as one. A tenth of a second between
/// them is no gap: sounds and pictures rarely end together.
pub fn joined(mut l: Vec<Range<i64>>) -> Vec<Range<i64>> {
    l.sort_by_key(|r| r.start);
    let mut out: Vec<Range<i64>> = Vec::new();
    for r in l {
        match out.last_mut() {
            Some(o) if r.start <= o.end + SECOND / 10 => o.end = o.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// What is in both.
pub fn both(a: &[Range<i64>], b: &[Range<i64>]) -> Vec<Range<i64>> {
    let mut out = Vec::new();
    for x in a {
        for y in b {
            let r = x.start.max(y.start)..x.end.min(y.end);
            if r.start < r.end {
                out.push(r);
            }
        }
    }
    out
}

/// `v` parts of which `per` make a second, in millionths of one.
pub fn micros(v: i64, per: u32) -> i64 {
    let per = i128::from(per.max(1));
    let t = (i128::from(v) * i128::from(SECOND) + per / 2).div_euclid(per);
    t.clamp(i128::from(i64::MIN / 4), i128::from(i64::MAX / 4)) as i64
}
