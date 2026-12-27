//! WebM and Matroska files: elements in elements, each with an id, a size
//! and its contents. Pictures and sounds are in `Cluster`s; `Cues` say where
//! to find a time.

use crate::data::{Bytes, Data, Read, Stop};
use crate::film::{Clocks, Codec, Film, Format, Kind, Pcm, Sample, Track};

const BAD: Stop = Stop::Broken("a WebM element is wrong");
/// Largest element that is read as a whole.
const MOST: u64 = 64 << 20;

const SEGMENT: u32 = 0x1853_8067;
const SEEK_HEAD: u32 = 0x114d_9b74;
const INFO: u32 = 0x1549_a966;
const TRACKS: u32 = 0x1654_ae6b;
const CUES: u32 = 0x1c53_bb6b;
const CLUSTER: u32 = 0x1f43_b675;
const CHAPTERS: u32 = 0x1043_a770;
const TAGS: u32 = 0x1254_c367;
const ATTACHMENTS: u32 = 0x1941_a469;
const TIMESTAMP: u32 = 0xe7;
const SIMPLE_BLOCK: u32 = 0xa3;
const BLOCK_GROUP: u32 = 0xa0;

/// A number whose first byte says how long it is. `keep`: with the bit that
/// says so, as in ids.
fn number(b: &mut Bytes, keep: bool) -> Option<(u64, bool)> {
    let first = b.u8()?;
    let n = first.leading_zeros();
    if n > 7 {
        return None;
    }
    let mut v = u64::from(first);
    if !keep {
        v &= (1 << (7 - n)) - 1;
    }
    let rest = b.be(n as usize)?;
    let v = v << (8 * n) | rest;
    // All ones: the size isn't known.
    Some((v, !keep && v == (1 << (7 * (n + 1))) - 1))
}

/// The element at `at` of a file: its id, where its contents begin and end.
fn top(d: &Data, at: u64) -> Read<(u32, u64, Option<u64>)> {
    let h = d.peek(at, 12)?;
    let mut b = Bytes::new(&h);
    let (id, _) = number(&mut b, true).ok_or(BAD)?;
    let (size, unknown) = number(&mut b, false).ok_or(BAD)?;
    let begin = at + (h.len() - b.rest.len()) as u64;
    let id = u32::try_from(id).map_err(|_| BAD)?;
    if unknown {
        return Ok((id, begin, None));
    }
    Ok((id, begin, Some(begin.checked_add(size).ok_or(BAD)?)))
}

/// The elements in one that has been read.
fn elements(b: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    let mut b = Bytes::new(b);
    std::iter::from_fn(move || {
        let id = u32::try_from(number(&mut b, true)?.0).ok()?;
        let (size, unknown) = number(&mut b, false)?;
        let len = b.rest.len();
        let len = if unknown {
            len
        } else {
            len.min(usize::try_from(size).ok()?)
        };
        Some((id, b.take(len)?))
    })
}

fn find(b: &[u8], id: u32) -> Option<&[u8]> {
    elements(b).find(|e| e.0 == id).map(|e| e.1)
}

fn whole(b: &[u8]) -> Option<u64> {
    (b.len() <= 8).then(|| b.iter().fold(0, |v, b| v << 8 | u64::from(*b)))
}

fn float(b: &[u8]) -> Option<f64> {
    match b.len() {
        4 => Some(f32::from_be_bytes(b.try_into().ok()?).into()),
        8 => Some(f64::from_be_bytes(b.try_into().ok()?)),
        _ => None,
    }
}

fn text(b: &[u8]) -> String {
    let b = b.split(|c| *c == 0).next().unwrap_or_default();
    String::from_utf8_lossy(b).into_owned()
}

struct Lane {
    number: u64,
    /// How long a sample is, in millionths of a second, if the file says so.
    usual: Option<i64>,
    codec: Codec,
    rate: u32,
    channels: u16,
    /// Sound that a decoder gives before the first moment.
    delay: i64,
}

struct WebM {
    lanes: Vec<Lane>,
    /// Billionths of a second in one of the file's units.
    unit: u64,
    /// Where the contents of the segment begin.
    segment: u64,
    duration: Option<i64>,
    /// Times (millionths of a second) and clusters.
    cues: Vec<(i64, u64)>,
    /// Where the cues are, until they have been read.
    cues_at: Option<u64>,
}

pub fn open(d: &Data) -> Read<Film> {
    let (_, _, end) = top(d, 0)?;
    let mut at = end.ok_or(BAD)?;
    let segment = loop {
        let (id, begin, end) = top(d, at)?;
        if id == SEGMENT {
            break begin;
        }
        at = end.ok_or(BAD)?;
    };
    let mut f = WebM {
        lanes: Vec::new(),
        unit: 1_000_000,
        segment,
        duration: None,
        cues: Vec::new(),
        cues_at: None,
    };
    let mut tracks = Vec::new();
    let mut at = segment;
    let mut long = None;
    loop {
        if d.ends(at) {
            break;
        }
        let (id, begin, end) = top(d, at)?;
        if id == CLUSTER {
            break;
        }
        let end = end.ok_or(BAD)?;
        let read = || match end - begin <= MOST {
            true => d.get(begin, (end - begin) as usize),
            false => Err(BAD),
        };
        match id {
            INFO => {
                let b = read()?;
                f.unit = find(&b, 0x2a_d7b1)
                    .and_then(whole)
                    .filter(|u| *u > 0)
                    .unwrap_or(1_000_000);
                long = find(&b, 0x4489).and_then(float);
            }
            TRACKS => {
                let b = read()?;
                for (_, e) in elements(&b).filter(|e| e.0 == 0xae) {
                    if let Some((t, l)) = one_track(e) {
                        tracks.push(t);
                        f.lanes.push(l);
                    }
                }
            }
            SEEK_HEAD => {
                let b = read()?;
                f.cues_at = elements(&b).filter(|e| e.0 == 0x4dbb).find_map(|(_, e)| {
                    let id = find(e, 0x53ab).and_then(whole)?;
                    let at = find(e, 0x53ac).and_then(whole)?;
                    (id == u64::from(CUES)).then_some(segment.checked_add(at)?)
                });
            }
            CUES => {
                let b = read()?;
                f.read_cues(&b);
            }
            _ => {}
        }
        at = end;
    }
    if tracks.is_empty() {
        return Err(Stop::Broken("a WebM file without a track CoGgg knows"));
    }
    let unit = f.unit as f64;
    let long = long.filter(|l| *l > 0.0 && l.is_finite());
    f.duration = long.map(|l| (l * unit / 1000.0) as i64);
    Ok(Film::new(tracks, Box::new(f), at))
}

fn one_track(e: &[u8]) -> Option<(Track, Lane)> {
    let number = find(e, 0xd7).and_then(whole)?;
    let id = text(find(e, 0x86)?);
    let private = find(e, 0x63a2).unwrap_or_default();
    let (mut rate, mut channels, mut bits) = (8000, 1, 0);
    let kind = match find(e, 0x83).and_then(whole)? {
        1 => {
            let v = find(e, 0xe0)?;
            let side = |id| find(v, id).and_then(whole).map(|n| n.min(1 << 16) as u32);
            Kind::Video {
                width: side(0xb0)?,
                height: side(0xba)?,
                turned: 0,
            }
        }
        2 => {
            let a = find(e, 0xe1)?;
            let hz = |id| find(a, id).and_then(float).map(|r| r as u32);
            rate = hz(0x78b5).or(hz(0xb5)).unwrap_or(8000);
            channels = find(a, 0x9f).and_then(whole).unwrap_or(1).min(64) as u16;
            bits = find(a, 0x6264).and_then(whole).unwrap_or(16) as u8;
            Kind::Audio { rate, channels }
        }
        _ => return None,
    };
    let codec = match id.as_str() {
        "V_VP8" => Codec::Vp8,
        "V_VP9" => Codec::Vp9,
        "V_AV1" => Codec::Av1,
        "V_MPEG4/ISO/AVC" => Codec::H264,
        "V_MPEGH/ISO/HEVC" => Codec::H265,
        "A_OPUS" => Codec::Opus,
        "A_VORBIS" => Codec::Vorbis,
        "A_AAC" => Codec::Aac,
        "A_MPEG/L3" => Codec::Mp3,
        "A_FLAC" => Codec::Flac,
        "A_PCM/INT/LIT" => Codec::Pcm(Pcm::Whole(bits)),
        "A_PCM/FLOAT/IEEE" => Codec::Pcm(Pcm::Float(bits)),
        _ => return None,
    };
    let config = match codec {
        Codec::Vorbis => laced_headers(private)?,
        // "fLaC", then blocks: the first is STREAMINFO.
        Codec::Flac => private.get(8..42)?.to_vec(),
        _ => private.to_vec(),
    };
    // Each sample may have lost the same few bytes at its beginning.
    let mut prefix = Vec::new();
    if let Some(all) = find(e, 0x6d80) {
        let (_, one) = elements(all).find(|e| e.0 == 0x6240)?;
        let how = find(one, 0x5034)?;
        if find(how, 0x4254).and_then(whole) != Some(3) {
            return None;
        }
        prefix = find(how, 0x4255).unwrap_or_default().to_vec();
    }
    let usual = find(e, 0x23_e383).and_then(whole);
    let track = Track {
        id: number.min(u64::from(u32::MAX)) as u32,
        kind,
        codec,
        config,
        language: find(e, 0x22_b59c)
            .map(text)
            .filter(|l| l != "und")
            .unwrap_or_default(),
        label: find(e, 0x536e).map(text).unwrap_or_default(),
        prefix,
    };
    let lane = Lane {
        number,
        usual: usual.map(|u| (u / 1000).min(1 << 40) as i64),
        codec,
        rate,
        channels,
        delay: find(e, 0x56aa).and_then(whole).unwrap_or(0).min(1 << 40) as i64 / 1000,
    };
    Some((track, lane))
}

/// Vorbis' three headers behind each other, each after its length.
fn laced_headers(b: &[u8]) -> Option<Vec<u8>> {
    let mut b = Bytes::new(b);
    if b.u8()? != 2 {
        return None;
    }
    let mut sizes = [0usize; 2];
    for s in &mut sizes {
        loop {
            let v = b.u8()?;
            *s += usize::from(v);
            if v < 255 {
                break;
            }
        }
    }
    let parts = [b.take(sizes[0])?, b.take(sizes[1])?, b.rest];
    Some(crate::ogg::headers(&parts))
}

impl WebM {
    fn time(&self, units: i64) -> i64 {
        let t = i128::from(units) * i128::from(self.unit) / 1000;
        t.clamp(-(1 << 60), 1 << 60) as i64
    }

    fn read_cues(&mut self, b: &[u8]) {
        for (_, e) in elements(b).filter(|e| e.0 == 0xbb) {
            let t = find(e, 0xb3).and_then(whole);
            let at = find(e, 0xb7).and_then(|p| find(p, 0xf1)).and_then(whole);
            if let (Some(t), Some(at)) = (t, at) {
                let at = self.segment.saturating_add(at);
                self.cues.push((self.time(t.min(1 << 60) as i64), at));
            }
        }
        self.cues.sort_unstable();
        self.cues.dedup();
        self.cues_at = None;
    }

    /// The samples of a block whose contents begin at `at` of the file.
    fn block(
        &self,
        b: &[u8],
        at: u64,
        cluster: i64,
        group: Option<(bool, Option<i64>)>,
        out: &mut Vec<(usize, Sample)>,
    ) -> Option<()> {
        let mut r = Bytes::new(b);
        let (number, _) = number(&mut r, false)?;
        let shift = r.u16()? as i16;
        let flags = r.u8()?;
        let Some(track) = self.lanes.iter().position(|l| l.number == number) else {
            return Some(());
        };
        let lane = &self.lanes[track];
        let key = group.map_or(flags & 0x80 != 0, |g| g.0);
        // Several samples in one block.
        let mut sizes: Vec<usize> = Vec::new();
        let lacing = flags >> 1 & 3;
        if lacing != 0 {
            let n = usize::from(r.u8()?);
            match lacing {
                1 => {
                    for _ in 0..n {
                        let mut s = 0;
                        loop {
                            let v = r.u8()?;
                            s += usize::from(v);
                            if v < 255 {
                                break;
                            }
                        }
                        sizes.push(s);
                    }
                }
                3 => {
                    let mut s = 0i64;
                    for i in 0..n {
                        let before = r.rest.len();
                        let (v, _) = self::number(&mut r, false)?;
                        let long = before - r.rest.len();
                        // The first as it is, then how much larger it gets.
                        s = match i {
                            0 => v as i64,
                            _ => s + v as i64 - ((1i64 << (7 * long - 1)) - 1),
                        };
                        sizes.push(usize::try_from(s).ok()?);
                    }
                }
                _ => sizes = vec![r.rest.len() / (n + 1); n],
            }
        }
        let known: usize = sizes.iter().try_fold(0usize, |a, b| a.checked_add(*b))?;
        sizes.push(r.rest.len().checked_sub(known)?);
        let n = sizes.len() as i64;
        let mut p = at + (b.len() - r.rest.len()) as u64;
        let mut pts = self.time(cluster.saturating_add(shift.into())) - lane.delay;
        for size in sizes {
            let bytes = r.take(size)?;
            let own = group.and_then(|g| g.1).map(|l| self.time(l) / n);
            let length = own
                .filter(|l| *l > 0)
                .or(lane.usual)
                .or_else(|| self.sound_length(lane, bytes))
                .unwrap_or(0);
            out.push((
                track,
                Sample {
                    at: p,
                    size: size as u32,
                    pts,
                    dts: pts,
                    length,
                    key: key || lane.channels > 0 && lane.is_sound(),
                },
            ));
            p += size as u64;
            pts += length;
        }
        Some(())
    }

    fn sound_length(&self, lane: &Lane, b: &[u8]) -> Option<i64> {
        let rate = i64::from(lane.rate.max(1));
        match lane.codec {
            Codec::Opus => crate::ogg::opus_length(b).map(|n| n * 1000 / 48),
            Codec::Aac => Some(1_024_000_000 / rate),
            Codec::Mp3 => Some(1_152_000_000 / rate),
            Codec::Pcm(p) => {
                let one = (p.bytes() * usize::from(lane.channels)).max(1);
                Some((b.len() / one) as i64 * 1_000_000 / rate)
            }
            _ => None,
        }
    }
}

impl Lane {
    fn is_sound(&self) -> bool {
        !matches!(
            self.codec,
            Codec::Vp8 | Codec::Vp9 | Codec::Av1 | Codec::H264 | Codec::H265
        )
    }
}

/// Lengths that the file doesn't say: until the next sample.
fn fill(out: &mut [(usize, Sample)], tracks: usize) {
    for t in 0..tracks {
        let l: Vec<usize> = (0..out.len()).filter(|i| out[*i].0 == t).collect();
        let mut times: Vec<i64> = l.iter().map(|i| out[*i].1.pts).collect();
        times.sort_unstable();
        let mut usual = 0;
        for &i in &l {
            let s = &mut out[i].1;
            if s.length > 0 {
                usual = s.length;
                continue;
            }
            let k = times.partition_point(|t| *t <= s.pts);
            match times.get(k) {
                Some(t) => {
                    s.length = t - s.pts;
                    usual = s.length;
                }
                None => s.length = usual,
            }
        }
    }
}

impl Format for WebM {
    fn scan(
        &mut self,
        d: &Data,
        at: u64,
        _: &mut Clocks,
        out: &mut Vec<(usize, Sample)>,
    ) -> Read<Option<u64>> {
        if d.ends(at) {
            return Ok(None);
        }
        let (id, begin, end) = top(d, at)?;
        if id != CLUSTER {
            return match end {
                Some(end) if id == CUES && self.cues.is_empty() && end - begin <= MOST => {
                    let b = d.get(begin, (end - begin) as usize)?;
                    self.read_cues(&b);
                    Ok(Some(end))
                }
                Some(end) => Ok(Some(end)),
                // A stream may begin anew.
                None if id == SEGMENT => Ok(Some(begin)),
                None => Err(BAD),
            };
        }
        // A cluster as far as it goes: all of it has to be there.
        let end = match end {
            Some(end) if d.size.is_none_or(|s| end <= s) => {
                if !d.has(begin..end) {
                    return Err(Stop::Need(d.until(begin)..end));
                }
                end
            }
            _ => self.end_of_cluster(d, begin)?,
        };
        let mut p = begin;
        let mut time = 0;
        while p < end {
            let (id, from, to) = top(d, p)?;
            let to = to.filter(|t| *t <= end).unwrap_or(end);
            if to < from {
                break;
            }
            match id {
                TIMESTAMP => {
                    let b = d.get(from, (to - from).min(8) as usize)?;
                    time = whole(&b).unwrap_or(0).min(1 << 60) as i64;
                }
                SIMPLE_BLOCK if to - from <= MOST => {
                    let b = d.get(from, (to - from) as usize)?;
                    self.block(&b, from, time, None, out);
                }
                BLOCK_GROUP if to - from <= MOST => {
                    let b = d.get(from, (to - from) as usize)?;
                    let block = find(&b, 0xa1).unwrap_or_default();
                    let length = find(&b, 0x9b).and_then(whole);
                    let length = length.map(|l| l.min(1 << 40) as i64);
                    let key = find(&b, 0xfb).is_none();
                    let inner = block.as_ptr() as usize - b.as_ptr() as usize;
                    let block_at = from + if block.is_empty() { 0 } else { inner as u64 };
                    self.block(block, block_at, time, Some((key, length)), out);
                }
                _ => {}
            }
            p = to;
        }
        fill(out, self.lanes.len());
        Ok(Some(end))
    }

    fn place(&mut self, d: &Data, t: i64) -> Read<Option<(u64, Clocks)>> {
        if let (true, Some(at)) = (self.cues.is_empty(), self.cues_at) {
            // Cues are often at the end of the file.
            if !d.ends(at) {
                let (id, begin, end) = top(d, at)?;
                match end {
                    Some(end) if id == CUES && end - begin <= MOST => {
                        let b = d.get(begin, (end - begin) as usize)?;
                        self.read_cues(&b);
                    }
                    _ => self.cues_at = None,
                }
            }
        }
        let i = self.cues.partition_point(|c| c.0 <= t);
        let at = i.checked_sub(1).map(|i| self.cues[i].1);
        Ok(at.map(|at| (at, vec![0; self.lanes.len()])))
    }

    fn duration(&self, _: &Data) -> Option<i64> {
        self.duration
    }
}

impl WebM {
    /// Where a cluster ends whose size isn't known: at the next one, or
    /// where the file does.
    fn end_of_cluster(&self, d: &Data, begin: u64) -> Read<u64> {
        let mut p = begin;
        loop {
            if d.ends(p) {
                return Ok(p);
            }
            let (id, _, end) = match top(d, p) {
                // The last few bytes of a file that was cut off.
                Err(Stop::Broken(_)) if d.size.is_some() => return Ok(p),
                r => r?,
            };
            if [
                CLUSTER,
                CUES,
                SEGMENT,
                INFO,
                TRACKS,
                TAGS,
                CHAPTERS,
                ATTACHMENTS,
                SEEK_HEAD,
            ]
            .contains(&id)
            {
                return Ok(p);
            }
            let end = end.ok_or(BAD)?;
            if d.size.is_some_and(|s| end > s) {
                return Ok(p);
            }
            p = end;
        }
    }
}
