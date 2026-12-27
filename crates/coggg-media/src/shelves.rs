//! A film that a script puts together (Media Source Extensions): it hands
//! over pieces of files, in any order, and each [`Shelf`] takes them apart
//! and keeps the samples by their time.

use crate::data::{Data, Read, Stop};
use crate::film::{both, joined, Clocks, Codec, Format, Packet, Sample, Track, SECOND};
use std::collections::VecDeque;
use std::ops::Range;
use std::sync::Arc;

/// A gap that is played over, as sounds and pictures rarely end together.
const GAP: i64 = SECOND / 4;

/// The kind of files a shelf takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Mp4,
    WebM,
    /// Sound without anything around it: MP3 and AAC.
    Plain,
}

/// The tracks of a file, and what reads the rest of it.
type File = (Vec<Arc<Track>>, Box<dyn Format>);

/// Pieces of files, one after the other, and how far they were read.
#[derive(Default)]
struct Stream {
    kind: Kind,
    d: Data,
    /// Where new bytes go.
    end: u64,
    /// Where the piece that is read now begins.
    at: u64,
    file: Option<File>,
    clocks: Clocks,
    /// Samples whose bytes haven't come yet.
    waiting: VecDeque<(usize, Sample)>,
}

/// What was found in the stream.
enum Found {
    /// The beginning of a file: its tracks.
    Tracks(Vec<Arc<Track>>, Option<i64>),
    Sample(usize, Sample, Vec<u8>),
}

impl Stream {
    /// Whether another file begins at `at`. What can't be there at all is a
    /// mistake.
    fn begins(&self, at: u64) -> Read<bool> {
        let begins = match self.kind {
            Kind::Plain => return Ok(false),
            Kind::WebM => {
                let h = self.d.get(at, 1)?;
                let h = match h[0] {
                    0x1a | 0x18 | 0x1f | 0x1c | 0x11 | 0x15 | 0x16 | 0x10 | 0x12 | 0x19 => {
                        self.d.get(at, 4)?
                    }
                    _ => h,
                };
                h[..] == [0x1a, 0x45, 0xdf, 0xa3]
            }
            Kind::Mp4 => {
                let h = self.d.get(at, 8)?;
                const KNOWN: &[&[u8]] = &[
                    b"ftyp", b"styp", b"moov", b"moof", b"mdat", b"free", b"skip", b"sidx",
                    b"emsg", b"prft", b"ssix", b"uuid", b"mfra", b"meta", b"wide", b"pdin",
                    b"bloc", b"pssh",
                ];
                if !KNOWN.contains(&&h[4..]) {
                    return Err(Stop::Broken("a piece with something unknown"));
                }
                matches!(&h[4..], b"ftyp" | b"moov")
            }
        };
        if !begins && self.file.is_none() {
            let filler = self.kind == Kind::Mp4
                && matches!(
                    &self.d.get(at + 4, 4)?[..],
                    b"free" | b"skip" | b"styp" | b"sidx"
                );
            if !filler {
                return Err(Stop::Broken("a piece without the beginning of its file"));
            }
        }
        Ok(begins)
    }

    /// Whether a piece has begun and isn't over.
    fn is_partial(&self) -> bool {
        self.at < self.end || !self.waiting.is_empty()
    }

    fn open(&mut self, out: &mut Vec<Found>) -> Read<()> {
        // The beginning of a file ends where the bytes do, so far.
        let mut head = Data::new();
        let there = self.d.until(self.at);
        head.put(0, &self.d.get(self.at, (there - self.at) as usize)?);
        let film = match crate::open(&head) {
            Err(Stop::Need(_)) => {
                head.size = Some(there - self.at);
                let film = crate::open(&head);
                // It isn't all there: that is no mistake yet.
                film.map_err(|_| Stop::Need(there..there + 1))?
            }
            film => film?,
        };
        let long = film.duration(&head).map(|d| (d * SECOND as f64) as i64);
        let (tracks, format, next) = film.into_parts();
        let tracks: Vec<Arc<Track>> = tracks.into_iter().map(Arc::new).collect();
        // The format counts from the beginning of its file.
        let mut rest = Data::new();
        rest.put(0, &self.d.get(self.at, (there - self.at) as usize)?);
        (self.d, self.end, self.at) = (rest, there - self.at, next);
        self.clocks = vec![0; tracks.len()];
        self.file = Some((tracks.clone(), format));
        out.push(Found::Tracks(tracks, long));
        Ok(())
    }

    fn read(&mut self, out: &mut Vec<Found>) -> Read<()> {
        loop {
            while let Some((t, s)) = self.waiting.front() {
                let Some((_, format)) = &self.file else { break };
                let bytes = format.bytes(&self.d, s)?;
                out.push(Found::Sample(*t, *s, bytes));
                self.waiting.pop_front();
            }
            let begins = self.begins(self.at)?;
            if self.file.is_none() || begins {
                self.open(out)?;
                continue;
            }
            let Some((_, format)) = &mut self.file else {
                return Ok(());
            };
            let mut found = Vec::new();
            let mut clocks = self.clocks.clone();
            let next = format.scan(&self.d, self.at, &mut clocks, &mut found)?;
            // There may always come more, whatever the file says.
            let next = next.ok_or(Stop::Broken("a piece without samples"))?;
            if next < self.at || next == self.at && found.is_empty() {
                return Err(Stop::Broken("a part leads back"));
            }
            (self.at, self.clocks) = (next, clocks);
            // Pictures and sounds of the same time go together.
            found.sort_by_key(|f| f.1.dts);
            self.waiting.extend(found);
        }
    }

    /// Give up what has been read.
    fn tidy(&mut self) {
        let first = self.waiting.iter().map(|w| w.1.at).min();
        let from = first.unwrap_or(self.at).min(self.at);
        if from > 1 << 20 {
            self.d.keep(from, u64::MAX);
        }
    }

    /// What wasn't complete is forgotten; what comes next is a new piece.
    fn abort(&mut self) {
        self.waiting.clear();
        self.at = self.end;
        self.d.keep(self.end, self.end);
    }
}

struct Stored {
    sample: Sample,
    bytes: Vec<u8>,
    track: Arc<Track>,
}

/// The samples of one track, in the order they are decoded.
#[derive(Default)]
struct Row {
    video: bool,
    all: Vec<Stored>,
    /// Of the piece that is added now: when its last sample is decoded, how
    /// long that is, and where all of them end.
    last: Option<(i64, i64)>,
    highest: Option<i64>,
    /// Nothing is of use before the next sample that needs no others.
    needs_key: bool,
    /// What is being played while others have taken its place.
    rest: VecDeque<Stored>,
    /// When the sample that was given last is decoded.
    given: Option<i64>,
}

/// How the times of what is added are changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Terms {
    /// Added to all times, in millionths of a second.
    pub offset: i64,
    /// Only what lies between these is kept.
    pub window: (i64, i64),
    /// Pieces go one after the other, whatever their times are.
    pub sequence: bool,
}

/// One `SourceBuffer`.
#[derive(Default)]
pub struct Shelf {
    stream: Stream,
    /// The first track with pictures and the first with sound.
    rows: Vec<Row>,
    /// Which of the file's tracks go where.
    places: Vec<Option<usize>>,
    pub duration: Option<i64>,
    /// Its tracks are known.
    pub begun: bool,
    /// What the system can unpack.
    can: Option<fn(Codec) -> bool>,
    /// In a sequence: where the next piece goes, and the last one ended.
    start: Option<i64>,
    ended: i64,
}

impl Shelf {
    pub fn new(kind: Kind, can: fn(Codec) -> bool) -> Shelf {
        let mut s = Shelf {
            can: Some(can),
            ..Shelf::default()
        };
        s.stream.kind = kind;
        s
    }

    /// Take apart what a script hands over. The offset may change where
    /// pieces go one after the other.
    pub fn add(&mut self, bytes: &[u8], terms: &mut Terms) -> Result<(), &'static str> {
        self.stream.d.put(self.stream.end, bytes);
        self.stream.end += bytes.len() as u64;
        let mut found = Vec::new();
        let r = self.stream.read(&mut found);
        self.stream.tidy();
        for f in found {
            match f {
                Found::Tracks(tracks, long) => self.tracks(&tracks, long)?,
                Found::Sample(t, s, bytes) => self.sample(t, s, bytes, terms),
            }
        }
        match r {
            Err(Stop::Broken(why)) => Err(why),
            _ => Ok(()),
        }
    }

    fn tracks(&mut self, tracks: &[Arc<Track>], long: Option<i64>) -> Result<(), &'static str> {
        let first = |video: bool| tracks.iter().position(|t| t.is_video() == video);
        let kinds: Vec<bool> = [true, false]
            .into_iter()
            .filter(|v| first(*v).is_some())
            .collect();
        let known = |t: &Track| self.can.is_none_or(|can| can(t.codec));
        if ![true, false]
            .iter()
            .filter_map(|v| first(*v))
            .all(|t| known(&tracks[t]))
        {
            return Err("there is no decoder for it");
        }
        if self.begun && kinds != self.rows.iter().map(|r| r.video).collect::<Vec<_>>() {
            return Err("it has other tracks than before");
        }
        if !self.begun {
            let row = |video: &bool| Row {
                video: *video,
                needs_key: true,
                ..Row::default()
            };
            self.rows = kinds.iter().map(row).collect();
            self.duration = long;
            self.begun = true;
        }
        self.places = vec![None; tracks.len()];
        for (row, video) in kinds.iter().enumerate() {
            if let Some(t) = first(*video) {
                self.places[t] = Some(row);
            }
        }
        for r in &mut self.rows {
            (r.needs_key, r.last, r.highest) = (true, None, None);
        }
        Ok(())
    }

    fn sample(&mut self, track: usize, mut s: Sample, bytes: Vec<u8>, terms: &mut Terms) {
        let Some(Some(row)) = self.places.get(track).copied() else {
            return;
        };
        let Some((tracks, _)) = &self.stream.file else {
            return;
        };
        let track = tracks[track].clone();
        if terms.sequence {
            if let Some(start) = self.start.take() {
                terms.offset = start - s.pts;
                self.ended = start;
                for r in &mut self.rows {
                    (r.last, r.highest, r.needs_key) = (None, None, true);
                }
            }
        }
        (s.pts, s.dts) = (s.pts + terms.offset, s.dts + terms.offset);
        // A jump in time begins a new group.
        if let Some((dts, long)) = self.rows[row].last {
            if s.dts < dts || s.dts - dts > 2 * long.max(SECOND / 50) + GAP {
                for r in &mut self.rows {
                    (r.last, r.highest, r.needs_key) = (None, None, true);
                }
                if terms.sequence {
                    self.start = Some(self.ended);
                    (s.pts, s.dts) = (s.pts - terms.offset, s.dts - terms.offset);
                    let t = self.places.iter().position(|p| *p == Some(row));
                    return self.sample(t.unwrap_or(0), s, bytes, terms);
                }
            }
        }
        let (end, r) = (s.pts + s.length, &mut self.rows[row]);
        if s.pts < terms.window.0 || end > terms.window.1 {
            r.needs_key = true;
            return;
        }
        if r.needs_key && !s.key {
            return;
        }
        r.needs_key = false;
        // What was there at this time makes room.
        let from = r.highest.filter(|h| *h <= s.pts).unwrap_or(s.pts);
        r.clear(from, end.max(s.pts + 1), false);
        let i = r.all.partition_point(|x| x.sample.dts < s.dts);
        r.last = Some((s.dts, s.length));
        r.highest = Some(r.highest.map_or(end, |h| h.max(end)));
        self.ended = self.ended.max(end);
        let sample = Stored {
            sample: s,
            bytes,
            track,
        };
        r.all.insert(i, sample);
    }

    /// Remove what is shown between two times, and what can't be decoded
    /// without it.
    pub fn remove(&mut self, from: i64, to: i64) {
        for r in &mut self.rows {
            r.clear(from, to, true);
        }
    }

    pub fn abort(&mut self) {
        self.stream.abort();
        for r in &mut self.rows {
            (r.last, r.highest, r.needs_key) = (None, None, true);
        }
    }

    /// Files of another kind follow.
    pub fn other(&mut self, kind: Kind) {
        self.abort();
        self.stream = Stream {
            kind,
            ..Stream::default()
        };
    }

    pub fn is_partial(&self) -> bool {
        self.stream.is_partial()
    }

    /// When the last of it is shown, and when that is over.
    pub fn latest(&self) -> (i64, i64) {
        let all = || self.rows.iter().flat_map(|r| &r.all).map(|s| s.sample);
        let end = all().map(|s| s.pts + s.length).max();
        (all().map(|s| s.pts).max().unwrap_or(0), end.unwrap_or(0))
    }

    /// In a sequence, the next piece begins at `t`.
    pub fn next_at(&mut self, t: Option<i64>) {
        self.start = Some(t.unwrap_or(self.ended));
    }

    /// The times that can be played, without gaps in any of its tracks.
    pub fn buffered(&self) -> Vec<Range<i64>> {
        let mut rows = self.rows.iter().map(Row::buffered);
        let first = rows.next().unwrap_or_default();
        rows.fold(first, |a, b| both(&a, &b))
    }

    pub fn bytes(&self) -> usize {
        let of = |r: &Row| r.all.iter().map(|s| s.bytes.len()).sum::<usize>();
        self.rows.iter().map(of).sum()
    }
}

impl Row {
    fn buffered(&self) -> Vec<Range<i64>> {
        let each = |s: &Stored| s.sample.pts..s.sample.pts + s.sample.length;
        joined(self.all.iter().map(each).collect())
    }

    fn clear(&mut self, from: i64, to: i64, asked: bool) {
        let hit = |s: &Stored| s.sample.pts >= from && s.sample.pts < to;
        let Some(first) = self.all.iter().position(hit) else {
            return;
        };
        let last = self.all.iter().rposition(hit).unwrap_or(first);
        // The rest of its group needs what is gone.
        let next = self.all[last + 1..].iter().position(|s| s.sample.key);
        let end = next.map_or(self.all.len(), |n| last + 1 + n);
        let gone = self.all.splice(first..end, []);
        // What is being played goes on to where something new can begin.
        let given = self.given.filter(|_| !asked);
        let playing = |s: &Stored| given.is_some_and(|g| s.sample.dts > g);
        let mut kept: VecDeque<Stored> = VecDeque::new();
        let mut on = true;
        for s in gone {
            on &= !(playing(&s) && s.sample.key);
            if on && playing(&s) {
                kept.push_back(s);
            }
        }
        // Only what follows at once on the sample that was given last.
        let near = kept.front().is_some_and(|k| {
            let g = given.unwrap_or(0);
            k.sample.dts - g <= GAP
        });
        if near && self.rest.is_empty() {
            self.rest = kept;
        }
        if asked {
            self.rest.clear();
        }
    }

    /// Go to where `t` can be decoded from.
    fn seek(&mut self, t: i64) -> Read<()> {
        self.rest.clear();
        self.given = None;
        let near = |s: &Stored| s.sample.key && s.sample.pts <= t + GAP;
        let i = self.all.iter().rposition(|s| near(s) && s.sample.pts <= t);
        let i = i.or_else(|| self.all.iter().position(near));
        let found = i.filter(|_| {
            let have = self.buffered();
            have.iter().any(|r| r.start <= t + GAP && r.end > t)
        });
        let i = found.ok_or(Stop::Need(0..1))?;
        // The one before it is taken to have been given.
        self.given = Some(self.all[i].sample.dts - 1);
        Ok(())
    }

    fn next(&mut self, ended: bool) -> Read<Option<&Stored>> {
        let Some(given) = self.given else {
            return Err(Stop::Need(0..1));
        };
        if !self.rest.is_empty() {
            return Ok(self.rest.front());
        }
        let i = self.all.partition_point(|s| s.sample.dts <= given);
        // Something new has come in the middle of what is played: it can be
        // decoded from its next key on.
        let Some(next) = self.all.get(i) else {
            return if ended {
                Ok(None)
            } else {
                Err(Stop::Need(0..1))
            };
        };
        let before = i.checked_sub(1).map(|i| &self.all[i]);
        let gap = |a: &Stored| next.sample.dts - (a.sample.dts + a.sample.length) > GAP;
        let apart = next.sample.dts - given > GAP && before.is_none_or(gap);
        if apart {
            return Err(Stop::Need(0..1));
        }
        Ok(Some(next))
    }
}

/// All that a script has put together: the film as it is played.
#[derive(Default)]
pub struct Shelves {
    pub all: Vec<(u32, Shelf)>,
    /// The script has said that this is all.
    pub ended: bool,
    /// Which shelf and row have the pictures and the sound.
    video: Option<(usize, usize)>,
    audio: Option<(usize, usize)>,
}

impl Shelves {
    pub fn get(&mut self, n: u32) -> Option<&mut Shelf> {
        self.all.iter_mut().find(|s| s.0 == n).map(|s| &mut s.1)
    }

    /// Whether the tracks of all of them are known by now.
    pub fn begun(&self) -> bool {
        !self.all.is_empty() && self.all.iter().all(|s| s.1.begun)
    }

    /// Look for the tracks that are played: whether they are others.
    pub fn choose(&mut self) -> bool {
        let find = |video: bool| {
            let mut each = self.all.iter().enumerate();
            each.find_map(|(i, s)| {
                let r = s.1.rows.iter().position(|r| r.video == video)?;
                Some((i, r))
            })
        };
        let (v, a) = (find(true), find(false));
        let new = (v, a) != (self.video, self.audio);
        (self.video, self.audio) = (v, a);
        new
    }

    fn row(&mut self, video: bool) -> Option<&mut Row> {
        let (s, r) = if video { self.video } else { self.audio }?;
        self.all.get_mut(s)?.1.rows.get_mut(r)
    }

    /// A track as it is where it would be played now, or as it was first.
    pub fn track(&mut self, video: bool) -> Option<Arc<Track>> {
        let (s, r) = if video { self.video } else { self.audio }?;
        let shelf = &mut self.all.get_mut(s)?.1;
        if let Ok(Some(next)) = shelf.rows.get_mut(r)?.next(false) {
            return Some(next.track.clone());
        }
        let place = shelf.places.iter().position(|p| *p == Some(r))?;
        let (tracks, _) = shelf.stream.file.as_ref()?;
        tracks.get(place).cloned()
    }

    pub fn seek(&mut self, t: i64) -> Read<()> {
        // After the end there is only the end.
        let end = self.buffered().last().map(|r| r.end - 1000);
        let t = end.filter(|_| self.ended).map_or(t, |e| t.min(e));
        // Both at once, or neither.
        for video in [true, false] {
            if let Some(r) = self.row(video) {
                r.seek(t)?;
            }
        }
        Ok(())
    }

    /// The next sample, with the track it is of.
    pub fn next(&mut self, video: bool) -> Read<Option<(Packet, Arc<Track>)>> {
        let ended = self.ended;
        let Some(r) = self.row(video) else {
            return Ok(None);
        };
        let Some(s) = r.next(ended)? else {
            return Ok(None);
        };
        let mut bytes = s.track.prefix.clone();
        bytes.extend(&s.bytes);
        let packet = Packet {
            track: 0,
            sample: s.sample,
            bytes,
        };
        let track = s.track.clone();
        r.given = Some(packet.sample.dts);
        r.rest.pop_front();
        Ok(Some((packet, track)))
    }

    /// Whether something is there to go on with.
    pub fn has_next(&mut self, video: bool) -> bool {
        let ended = self.ended;
        self.row(video).is_none_or(|r| r.next(ended).is_ok())
    }

    pub fn has(&self, video: bool) -> bool {
        if video { self.video } else { self.audio }.is_some()
    }

    pub fn bytes(&self) -> usize {
        self.all.iter().map(|s| s.1.bytes()).sum()
    }

    /// The times that all of them have.
    pub fn buffered(&self) -> Vec<Range<i64>> {
        let mut each: Vec<_> = self.all.iter().map(|s| s.1.buffered()).collect();
        if self.ended {
            // The last parts are taken to be as long as the longest.
            let end = each.iter().filter_map(|r| Some(r.last()?.end)).max();
            for r in &mut each {
                if let (Some(l), Some(e)) = (r.last_mut(), end) {
                    l.end = e;
                }
            }
        }
        let mut each = each.into_iter();
        let first = each.next().unwrap_or_default();
        each.fold(first, |a, b| both(&a, &b))
    }

    /// Forget what is long over.
    pub fn tidy(&mut self, now: i64) {
        let before = now - 10 * SECOND;
        for (_, s) in &mut self.all {
            s.remove(i64::MIN, before);
        }
    }
}
