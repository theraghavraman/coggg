//! MP4 and QuickTime files (ISO 14496-12): boxes in boxes. A film is either
//! listed as a whole in `moov`, or comes in fragments, each listed in the
//! `moof` before it.

use crate::data::{Bits, Bytes, Data, Read, Stop};
use crate::film::{micros, Clocks, Codec, Film, Format, Kind, Pcm, Sample, Track};

/// Largest `moov` or `moof` that is read.
const MOST_INDEX: u64 = 128 << 20;
const MOST_SAMPLES: usize = 16_000_000;

type Name = [u8; 4];

const BAD: Stop = Stop::Broken("an MP4 table is wrong");

/// The box at `at` of a file: its name, where its contents begin, where it ends.
fn top(d: &Data, at: u64) -> Read<(Name, u64, Option<u64>)> {
    let h = d.peek(at, 16)?;
    let mut b = Bytes::new(&h);
    let (Some(size), Some(name)) = (b.u32(), b.take(4)) else {
        return Err(Stop::Broken("the file ends within a box"));
    };
    let name = [name[0], name[1], name[2], name[3]];
    let (head, size) = match size {
        0 => return Ok((name, at + 8, d.size)),
        1 => (16, b.u64().ok_or(BAD)?),
        n => (8, u64::from(n)),
    };
    let end = at.checked_add(size).filter(|_| size >= head).ok_or(BAD)?;
    Ok((name, at + head, Some(end)))
}

/// The boxes in a box that has been read.
fn boxes(b: &[u8]) -> impl Iterator<Item = (Name, &[u8])> {
    let mut b = Bytes::new(b);
    std::iter::from_fn(move || {
        let size = b.u32()?;
        let name = b.take(4)?;
        let name = [name[0], name[1], name[2], name[3]];
        let len = match size {
            0 => b.rest.len(),
            1 => usize::try_from(b.u64()?.checked_sub(16)?).ok()?,
            n => (n as usize).checked_sub(8)?,
        };
        // The last one may say that it is longer than it is.
        let len = len.min(b.rest.len());
        Some((name, b.take(len)?))
    })
}

fn inside<'a>(b: &'a [u8], path: &[&Name]) -> Option<&'a [u8]> {
    path.iter()
        .try_fold(b, |b, n| boxes(b).find(|x| x.0 == **n).map(|x| x.1))
}

/// Version and flags, and what is after them.
fn full(b: &[u8]) -> Option<(u8, u32, Bytes<'_>)> {
    let mut b = Bytes::new(b);
    Some((b.u8()?, b.be(3)? as u32, b))
}

/// What fragments leave out, for a track.
#[derive(Clone, Copy, Default)]
struct Usual {
    length: u32,
    size: u32,
    flags: u32,
}

struct Lane {
    id: u32,
    scale: u32,
    /// Added to all times, in millionths of a second, after this many of the
    /// track's own units have been taken away.
    later: i64,
    from: i64,
    usual: Usual,
}

impl Lane {
    fn time(&self, t: i64) -> i64 {
        micros(t.saturating_sub(self.from), self.scale) + self.later
    }

    fn sample(&self, at: u64, size: u32, dts: i64, shift: i64, length: u32, key: bool) -> Sample {
        let end = self.time(dts.saturating_add(shift).saturating_add(length.into()));
        let pts = self.time(dts.saturating_add(shift));
        Sample {
            at,
            size,
            pts,
            dts: self.time(dts),
            length: end - pts,
            key,
        }
    }
}

struct Mp4 {
    lanes: Vec<Lane>,
    duration: Option<i64>,
    /// The samples that `moov` lists, until they are asked for.
    listed: Vec<(usize, Sample)>,
    /// Where `moov` ends: fragments follow. `None` if there are none.
    fragments: Option<u64>,
    /// Beginnings of fragments: time and place, from `sidx`.
    index: Vec<(i64, u64)>,
}

pub fn open(d: &Data) -> Read<Film> {
    let mut at = 0;
    let (moov, end) = loop {
        if d.ends(at) {
            return Err(Stop::Broken("an MP4 file without a list of its tracks"));
        }
        let (name, begin, end) = top(d, at)?;
        match (&name, end) {
            (b"moov", Some(end)) if end - begin <= MOST_INDEX => {
                break (d.get(begin, (end - begin) as usize)?, end);
            }
            (b"moov", _) => return Err(BAD),
            (_, Some(end)) => at = end,
            (_, None) => return Err(Stop::Broken("an MP4 file without a list of its tracks")),
        }
    };
    let (tracks, format) = read(&moov, end).ok_or(BAD)??;
    if tracks.is_empty() {
        return Err(Stop::Broken("an MP4 file without a track CoGgg knows"));
    }
    Ok(Film::new(tracks, Box::new(format), end))
}

fn read(moov: &[u8], end: u64) -> Option<Read<(Vec<Track>, Mp4)>> {
    let (version, _, mut b) = full(inside(moov, &[b"mvhd"])?)?;
    b.take(if version == 1 { 16 } else { 8 })?;
    let scale = b.u32()?;
    let long = b.be(if version == 1 { 8 } else { 4 })?;
    let unknown = [0, u64::from(u32::MAX), u64::MAX].contains(&long);
    let mut duration = (!unknown).then(|| micros(long.min(1 << 60) as i64, scale));
    let mvex = inside(moov, &[b"mvex"]);
    if let Some((v, _, mut b)) = mvex.and_then(|m| full(inside(m, &[b"mehd"])?)) {
        let long = b.be(if v == 1 { 8 } else { 4 })?;
        if long != 0 {
            duration = Some(micros(long.min(1 << 60) as i64, scale));
        }
    }
    let usual = |id: u32| {
        boxes(mvex?).filter(|x| x.0 == *b"trex").find_map(|x| {
            let (_, _, mut b) = full(x.1)?;
            (b.u32()? == id).then_some(())?;
            b.u32()?;
            Some(Usual {
                length: b.u32()?,
                size: b.u32()?,
                flags: b.u32()?,
            })
        })
    };
    let (mut tracks, mut lanes) = (Vec::new(), Vec::new());
    let mut listed: Vec<(usize, Sample)> = Vec::new();
    for (_, trak) in boxes(moov).filter(|x| x.0 == *b"trak") {
        let Some((track, mut lane)) = one_track(trak, scale) else {
            continue;
        };
        lane.usual = usual(lane.id).unwrap_or_default();
        let stbl = inside(trak, &[b"mdia", b"minf", b"stbl"])?;
        match table(stbl, &track, &lane) {
            Some(l) => listed.extend(l.into_iter().map(|s| (tracks.len(), s))),
            None if mvex.is_some() => {}
            None => return Some(Err(BAD)),
        }
        tracks.push(track);
        lanes.push(lane);
    }
    // Fragments say themselves how long they are in all.
    if mvex.is_some() && listed.is_empty() && inside(moov, &[b"mvex", b"mehd"]).is_none() {
        duration = duration.filter(|d| *d > 0);
    }
    let format = Mp4 {
        lanes,
        duration,
        listed,
        fragments: mvex.map(|_| end),
        index: Vec::new(),
    };
    Some(Ok((tracks, format)))
}

fn one_track(trak: &[u8], movie_scale: u32) -> Option<(Track, Lane)> {
    let (v, _, mut b) = full(inside(trak, &[b"tkhd"])?)?;
    b.take(if v == 1 { 16 } else { 8 })?;
    let id = b.u32()?;
    b.take(4 + if v == 1 { 8 } else { 4 } + 16)?;
    let matrix: Vec<i32> = (0..9)
        .map(|_| b.u32().map(|v| v as i32))
        .collect::<Option<_>>()?;
    let mdia = inside(trak, &[b"mdia"])?;
    let (v, _, mut b) = full(inside(mdia, &[b"mdhd"])?)?;
    b.take(if v == 1 { 16 } else { 8 })?;
    let scale = b.u32().filter(|s| *s > 0)?;
    b.take(if v == 1 { 8 } else { 4 })?;
    let l = b.u16()?;
    let language: String = [10, 5, 0]
        .iter()
        .map(|s| ((l >> s & 31) as u8 + 0x60) as char)
        .collect();
    let handler = inside(mdia, &[b"hdlr"])?.get(8..12)?;
    let entries = inside(mdia, &[b"minf", b"stbl", b"stsd"])?.get(8..)?;
    let (name, entry) = boxes(entries).next()?;
    let (kind, codec, config) = match handler {
        b"vide" => video(&name, entry, &matrix)?,
        b"soun" => audio(&name, entry)?,
        _ => return None,
    };
    // An edit list says where the film begins in the track: after what a
    // decoder needs first, or later than the other tracks.
    let (mut from, mut later) = (0, 0);
    if let Some((v, _, mut b)) = inside(trak, &[b"edts", b"elst"]).and_then(full) {
        let n = if v == 1 { 8 } else { 4 };
        for _ in 0..b.u32()?.min(16) {
            let length = b.be(n)?;
            let begin = b.be(n)?;
            let begin = if v == 1 {
                begin as i64
            } else {
                i64::from(begin as u32 as i32)
            };
            b.take(4)?;
            if begin >= 0 {
                from = begin;
                break;
            }
            later += micros(length.min(1 << 60) as i64, movie_scale);
        }
    }
    let track = Track {
        id,
        kind,
        codec,
        config,
        language: if language == "und" || !language.is_ascii() {
            String::new()
        } else {
            language
        },
        label: String::new(),
        prefix: Vec::new(),
    };
    let lane = Lane {
        id,
        scale,
        later,
        from,
        usual: Usual::default(),
    };
    Some((track, lane))
}

fn video(name: &Name, entry: &[u8], matrix: &[i32]) -> Option<(Kind, Codec, Vec<u8>)> {
    let mut b = Bytes::new(entry);
    b.take(24)?;
    let (width, height) = (b.u16()?.into(), b.u16()?.into());
    b.take(50)?;
    let (codec, config) = match name {
        b"avc1" | b"avc3" => (Codec::H264, b"avcC"),
        b"hvc1" | b"hev1" => (Codec::H265, b"hvcC"),
        b"vp08" => (Codec::Vp8, b"vpcC"),
        b"vp09" => (Codec::Vp9, b"vpcC"),
        b"av01" => (Codec::Av1, b"av1C"),
        _ => return None,
    };
    let config = inside(b.rest, &[config]).unwrap_or_default().to_vec();
    if config.is_empty() && matches!(codec, Codec::H264 | Codec::H265) {
        return None;
    }
    const ONE: i32 = 1 << 16;
    let turned = match (matrix[0], matrix[1], matrix[3], matrix[4]) {
        (0, ONE, b, 0) if b == -ONE => 90,
        (a, 0, 0, d) if a == -ONE && d == -ONE => 180,
        (0, b, ONE, 0) if b == -ONE => 270,
        _ => 0,
    };
    let kind = Kind::Video {
        width,
        height,
        turned,
    };
    Some((kind, codec, config))
}

fn audio(name: &Name, entry: &[u8]) -> Option<(Kind, Codec, Vec<u8>)> {
    let mut b = Bytes::new(entry);
    b.take(8)?;
    let version = b.u16()?;
    b.take(6)?;
    let (mut channels, bits) = (b.u16()?, b.u16()?);
    b.take(4)?;
    let mut rate = b.u32()? >> 16;
    match version {
        1 => drop(b.take(16)?),
        2 => {
            b.take(4)?;
            rate = f64::from_bits(b.u64()?) as u32;
            channels = b.u32()?.min(64) as u16;
            b.take(20)?;
        }
        _ => {}
    }
    // QuickTime puts it one level deeper.
    let find = |n: &Name| inside(b.rest, &[n]).or_else(|| inside(b.rest, &[b"wave", n]));
    let (codec, config) = match name {
        b"mp4a" => {
            let (kind, config) = descriptor(find(b"esds")?.get(4..)?)?;
            match kind {
                0x40 | 0x66..=0x68 => {
                    let (r, c) = aac_config(&config)?;
                    (rate, channels) = (r, c.unwrap_or(channels));
                    (Codec::Aac, config)
                }
                0x69 | 0x6b => (Codec::Mp3, Vec::new()),
                _ => return None,
            }
        }
        b".mp3" => (Codec::Mp3, Vec::new()),
        b"Opus" => {
            let d = find(b"dOps")?;
            let mut b = Bytes::new(d);
            b.u8()?;
            let count = b.u8()?;
            let (skip, input, gain) = (b.u16()?, b.u32()?, b.u16()?);
            // The same as an `OpusHead`, whose numbers are the other way
            // round.
            let mut head = b"OpusHead\x01".to_vec();
            head.push(count);
            head.extend(skip.to_le_bytes());
            head.extend(input.to_le_bytes());
            head.extend(gain.to_le_bytes());
            head.extend(b.rest);
            (rate, channels) = (48000, count.into());
            (Codec::Opus, head)
        }
        b"fLaC" => {
            let info = find(b"dfLa")?.get(8..42)?.to_vec();
            (rate, channels) = crate::plain::stream_info(&info)?;
            (Codec::Flac, info)
        }
        b"sowt" => (Codec::Pcm(Pcm::Whole(bits as u8)), Vec::new()),
        b"twos" => (Codec::Pcm(Pcm::Big(bits as u8)), Vec::new()),
        b"alaw" => (Codec::Pcm(Pcm::ALaw), Vec::new()),
        b"ulaw" => (Codec::Pcm(Pcm::MuLaw), Vec::new()),
        _ => return None,
    };
    let kind = Kind::Audio { rate, channels };
    (rate > 0 && channels > 0).then_some((kind, codec, config))
}

/// What kind of sound an `esds` describes, and its AudioSpecificConfig.
fn descriptor(b: &[u8]) -> Option<(u8, Vec<u8>)> {
    fn next<'a>(b: &mut Bytes<'a>) -> Option<(u8, Bytes<'a>)> {
        let tag = b.u8()?;
        let mut len = 0usize;
        for _ in 0..4 {
            let v = b.u8()?;
            len = len << 7 | usize::from(v & 127);
            if v & 128 == 0 {
                break;
            }
        }
        let len = len.min(b.rest.len());
        Some((tag, Bytes::new(b.take(len)?)))
    }
    let (tag, mut es) = next(&mut Bytes::new(b))?;
    if tag != 3 {
        return None;
    }
    es.take(2)?;
    let flags = es.u8()?;
    if flags & 0x80 != 0 {
        es.take(2)?;
    }
    if flags & 0x40 != 0 {
        let n = es.u8()?;
        es.take(n.into())?;
    }
    if flags & 0x20 != 0 {
        es.take(2)?;
    }
    let (tag, mut config) = next(&mut es)?;
    if tag != 4 {
        return None;
    }
    let kind = config.u8()?;
    config.take(12)?;
    let special = next(&mut config).filter(|x| x.0 == 5);
    Some((kind, special.map_or(Vec::new(), |x| x.1.rest.to_vec())))
}

pub const AAC_RATES: [u32; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];

/// Values a second and channels that an AudioSpecificConfig comes to.
/// Channels are `None` if they are described further on.
pub fn aac_config(b: &[u8]) -> Option<(u32, Option<u16>)> {
    let mut b = Bits::new(b);
    let kind = |b: &mut Bits| match b.get(5)? {
        31 => Some(32 + b.get(6)?),
        k => Some(k),
    };
    let rate = |b: &mut Bits| match b.get(4)? {
        15 => b.get(24),
        i => AAC_RATES.get(i as usize).copied(),
    };
    let object = kind(&mut b)?;
    let mut hz = rate(&mut b)?;
    let channels = match b.get(4)? {
        0 => None,
        7 => Some(8),
        n => Some(n as u16),
    };
    // HE-AAC says so here: twice the values, and two channels from one.
    let mut two = false;
    if object == 5 || object == 29 {
        hz = rate(&mut b)?;
        two = object == 29;
    }
    let channels = if two {
        channels.map(|c| c.max(2))
    } else {
        channels
    };
    (hz > 0).then_some((hz, channels))
}

/// The samples of a track that is listed as a whole.
fn table(stbl: &[u8], track: &Track, lane: &Lane) -> Option<Vec<Sample>> {
    let list = |n: &Name| full(inside(stbl, &[n])?).map(|x| x.2);
    // Sizes.
    let sizes: Vec<u32> = if let Some(mut b) = list(b"stsz") {
        let (all, n) = (b.u32()?, b.u32()? as usize);
        match all {
            0 => {
                let b = b.take(n.checked_mul(4)?)?;
                b.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|v| u32::from_be_bytes(*v))
                    .collect()
            }
            _ if n > MOST_SAMPLES => return None,
            all => vec![all; n],
        }
    } else {
        let mut b = list(b"stz2")?;
        let bits = b.u32()? & 255;
        let n = b.u32()? as usize;
        let mut bits_of = Bits::new(b.rest);
        if n > b.rest.len().checked_mul(8)? {
            return None;
        }
        (0..n)
            .map(|_| bits_of.get(bits as usize))
            .collect::<Option<_>>()?
    };
    let n = sizes.len();
    // Places: parts of the file with several samples each.
    let chunks: Vec<u64> = match list(b"stco") {
        Some(mut b) => {
            let n = b.u32()? as usize;
            let b = b.take(n.checked_mul(4)?)?;
            b.as_chunks::<4>()
                .0
                .iter()
                .map(|v| u32::from_be_bytes(*v).into())
                .collect()
        }
        None => {
            let mut b = list(b"co64")?;
            let n = b.u32()? as usize;
            let mut b = Bytes::new(b.take(n.checked_mul(8)?)?);
            std::iter::from_fn(|| b.u64()).collect()
        }
    };
    let mut b = list(b"stsc")?;
    let runs = b.u32()? as usize;
    let mut b = Bytes::new(b.take(runs.checked_mul(12)?)?);
    let runs: Vec<(u32, u32)> = std::iter::from_fn(|| {
        let r = (b.u32()?, b.u32()?);
        b.u32()?;
        Some(r)
    })
    .collect();
    let mut at = Vec::with_capacity(n);
    for (i, (first, per)) in runs.iter().enumerate() {
        let end = runs.get(i + 1).map_or(u32::MAX, |r| r.0);
        let from = (*first as usize).checked_sub(1)?;
        let to = (end as usize).checked_sub(1)?.min(chunks.len());
        for c in chunks.get(from..to).unwrap_or_default() {
            let mut p = *c;
            for _ in 0..*per {
                let Some(size) = sizes.get(at.len()) else {
                    break;
                };
                at.push(p);
                p = p.checked_add(u64::from(*size))?;
            }
        }
    }
    // Times. A list may go on for longer than there are samples.
    let mut times = list(b"stts")?;
    let (mut left, mut length) = (0u32, 0u32);
    times.u32()?;
    let mut shifts = list(b"ctts");
    if let Some(s) = &mut shifts {
        s.u32()?;
    }
    let (mut shift_left, mut shift) = (0u32, 0i64);
    let keys = list(b"stss").and_then(|mut b| {
        let n = b.u32()? as usize;
        let mut b = Bytes::new(b.take(n.checked_mul(4)?)?);
        Some(std::iter::from_fn(|| b.u32()).collect::<Vec<u32>>())
    });
    let mut next_key = 0;
    let mut dts = 0i64;
    let mut out = Vec::with_capacity(at.len());
    for (i, at) in at.into_iter().enumerate() {
        while left == 0 {
            match (times.u32(), times.u32()) {
                (Some(a), Some(b)) => (left, length) = (a, b),
                _ => left = u32::MAX,
            }
        }
        left -= 1;
        while let (0, Some(s)) = (shift_left, &mut shifts) {
            match (s.u32(), s.u32()) {
                (Some(a), Some(b)) => (shift_left, shift) = (a, i64::from(b as i32)),
                _ => (shift_left, shift) = (u32::MAX, 0),
            }
        }
        shift_left = shift_left.saturating_sub(1);
        let key = match &keys {
            Some(k) => {
                while k.get(next_key).is_some_and(|k| (*k as usize) < i + 1) {
                    next_key += 1;
                }
                k.get(next_key).is_some_and(|k| *k as usize == i + 1)
            }
            None => true,
        };
        out.push(lane.sample(at, sizes[i], dts, shift, length, key));
        dts = dts.checked_add(length.into())?;
    }
    Some(match (track.codec, &track.kind) {
        (Codec::Pcm(p), Kind::Audio { channels, .. }) => {
            together(out, p.bytes() * usize::from(*channels))
        }
        _ => out,
    })
}

/// Plain sound has a sample for each moment: make some thousand one.
fn together(l: Vec<Sample>, bytes: usize) -> Vec<Sample> {
    let mut out: Vec<Sample> = Vec::new();
    for mut s in l {
        // Their sizes are often given as 1.
        if s.size == 1 {
            s.size = bytes as u32;
        }
        match out.last_mut() {
            Some(o) if o.at + u64::from(o.size) == s.at && o.size < 16384 => {
                o.size += s.size;
                o.length = s.pts + s.length - o.pts;
            }
            _ => out.push(s),
        }
    }
    out
}

impl Mp4 {
    /// One `moof`: which samples are in the `mdat` after it.
    fn fragment(
        &self,
        moof: &[u8],
        moof_at: u64,
        clocks: &mut Clocks,
        out: &mut Vec<(usize, Sample)>,
    ) -> Option<()> {
        let mut last_end = moof_at;
        for (_, traf) in boxes(moof).filter(|x| x.0 == *b"traf") {
            let (_, flags, mut b) = full(inside(traf, &[b"tfhd"])?)?;
            let id = b.u32()?;
            let base = if flags & 1 != 0 { Some(b.u64()?) } else { None };
            if flags & 2 != 0 {
                b.u32()?;
            }
            let track = self.lanes.iter().position(|l| l.id == id);
            let mut usual = track.map(|t| self.lanes[t].usual).unwrap_or_default();
            if flags & 8 != 0 {
                usual.length = b.u32()?;
            }
            if flags & 0x10 != 0 {
                usual.size = b.u32()?;
            }
            if flags & 0x20 != 0 {
                usual.flags = b.u32()?;
            }
            // Without a place of its own, it counts from the `moof` or, in
            // old files, goes on where the last track ended.
            let base = match base {
                Some(b) => b,
                None if flags & 0x20000 != 0 => moof_at,
                None => last_end,
            };
            let mut dts = track.map_or(0, |t| clocks[t]);
            if let Some((v, _, mut b)) = inside(traf, &[b"tfdt"]).and_then(full) {
                dts = b.be(if v == 1 { 8 } else { 4 })?.min(1 << 62) as i64;
            }
            let mut at = base;
            for (_, trun) in boxes(traf).filter(|x| x.0 == *b"trun") {
                let (v, flags, mut b) = full(trun)?;
                let n = b.u32()?;
                if flags & 1 != 0 {
                    at = base.checked_add_signed(i64::from(b.u32()? as i32))?;
                }
                let first = if flags & 4 != 0 { Some(b.u32()?) } else { None };
                if n as usize > MOST_SAMPLES || (flags & 0xf00 == 0 && n > 100_000) {
                    return None;
                }
                for i in 0..n {
                    let mut part = |bit: u32, usual: u32| match flags & bit {
                        0 => Some(usual),
                        _ => b.u32(),
                    };
                    let length = part(0x100, usual.length)?;
                    let size = part(0x200, usual.size)?;
                    let mut f = part(0x400, usual.flags)?;
                    if let (0, Some(first)) = (i, first) {
                        f = first;
                    }
                    let shift = part(0x800, 0)?;
                    let shift = match v {
                        0 => i64::from(shift),
                        _ => i64::from(shift as i32),
                    };
                    if let Some(t) = track {
                        let key = f & 0x10000 == 0;
                        let s = self.lanes[t].sample(at, size, dts, shift, length, key);
                        out.push((t, s));
                    }
                    dts = dts.checked_add(length.into())?;
                    at = at.checked_add(size.into())?;
                }
            }
            if let Some(t) = track {
                clocks[t] = dts;
            }
            last_end = at;
        }
        Some(())
    }

    /// `sidx`: where fragments begin, and when.
    fn index(&mut self, b: &[u8], end: u64) -> Option<()> {
        let (v, _, mut b) = full(b)?;
        b.u32()?;
        let scale = b.u32()?;
        let n = if v == 0 { 4 } else { 8 };
        let mut t = b.be(n)?.min(1 << 60) as i64;
        let mut at = end.checked_add(b.be(n)?)?;
        b.u16()?;
        for _ in 0..b.u16()? {
            let size = b.u32()?;
            let length = b.u32()?;
            b.u32()?;
            // The highest bit: it leads to another index.
            if size >> 31 == 0 {
                self.index.push((micros(t, scale), at));
            }
            at = at.checked_add(u64::from(size & 0x7fff_ffff))?;
            t = t.checked_add(length.into())?;
        }
        self.index.sort_unstable();
        self.index.dedup();
        let whole = micros(t, scale);
        self.duration = Some(self.duration.unwrap_or(0).max(whole));
        Some(())
    }
}

impl Format for Mp4 {
    fn scan(
        &mut self,
        d: &Data,
        at: u64,
        clocks: &mut Clocks,
        out: &mut Vec<(usize, Sample)>,
    ) -> Read<Option<u64>> {
        // What `moov` lists is known, whether or not more is there.
        if !self.listed.is_empty() {
            out.append(&mut self.listed);
            for (t, s) in out.iter() {
                let lane = &self.lanes[*t];
                let end = (s.dts + s.length - lane.later) as i128 * i128::from(lane.scale);
                clocks[*t] = clocks[*t].max((end / 1_000_000) as i64 + lane.from);
            }
            return Ok(self.fragments);
        }
        if self.fragments.is_none() {
            return Ok(None);
        }
        if d.ends(at) {
            return Ok(None);
        }
        let (name, begin, end) = top(d, at)?;
        let Some(end) = end else { return Ok(None) };
        match &name {
            b"moof" if end - begin <= MOST_INDEX => {
                let moof = d.get(begin, (end - begin) as usize)?;
                self.fragment(&moof, at, clocks, out).ok_or(BAD)?;
            }
            b"sidx" if end - begin <= MOST_INDEX && self.index.is_empty() => {
                let b = d.get(begin, (end - begin) as usize)?;
                self.index(&b, end);
            }
            _ => {}
        }
        Ok(Some(end))
    }

    fn place(&mut self, _: &Data, t: i64) -> Read<Option<(u64, Clocks)>> {
        let i = self.index.partition_point(|x| x.0 <= t);
        let at = i.checked_sub(1).map(|i| self.index[i].1);
        Ok(at.map(|at| (at, vec![0; self.lanes.len()])))
    }

    fn duration(&self, _: &Data) -> Option<i64> {
        self.duration
    }

    fn has_table(&self) -> bool {
        self.fragments.is_none()
    }
}
