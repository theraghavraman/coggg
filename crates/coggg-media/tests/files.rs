//! Small films and sounds in each format, made with ffmpeg. What is in them
//! according to `ffprobe` is in `data/expected.txt`: file, video or audio,
//! packets, bytes, the first and the last time, and how many are keys.

use coggg_media::data::{Data, Stop};
use coggg_media::film::{Codec, Film, Packet, Sample};

const FILES: &[(&str, &[u8])] = &[
    ("film.mp4", include_bytes!("data/film.mp4")),
    ("pieces.mp4", include_bytes!("data/pieces.mp4")),
    ("film.webm", include_bytes!("data/film.webm")),
    ("live.webm", include_bytes!("data/live.webm")),
    ("sound.mp3", include_bytes!("data/sound.mp3")),
    ("sound.aac", include_bytes!("data/sound.aac")),
    ("sound.flac", include_bytes!("data/sound.flac")),
    ("sound.opus.ogg", include_bytes!("data/sound.opus.ogg")),
    ("sound.vorbis.ogg", include_bytes!("data/sound.vorbis.ogg")),
    ("sound.wav", include_bytes!("data/sound.wav")),
];

fn all(film: &mut Film, d: &Data, track: usize, from: i64) -> Result<Vec<Packet>, Stop> {
    let mut c = film.seek(d, from, &[track])?;
    let mut out = Vec::new();
    while let Some(p) = film.next(d, &mut c, track)? {
        out.push(p);
        assert!(out.len() < 1_000_000, "it goes on for ever");
    }
    Ok(out)
}

fn samples(l: &[Packet]) -> Vec<Sample> {
    l.iter().map(|p| p.sample).collect()
}

#[test]
fn the_same_packets_as_in_ffprobe() {
    let expected = include_str!("data/expected.txt");
    for line in expected.lines() {
        let w: Vec<&str> = line.split(' ').collect();
        let file = FILES.iter().find(|f| f.0 == w[0]).unwrap();
        let d = Data::whole(file.1);
        let mut film = coggg_media::open(&d).unwrap();
        let track = film
            .tracks
            .iter()
            .position(|t| t.is_video() == (w[1] == "v"));
        let l = all(&mut film, &d, track.expect(line), 0).unwrap();
        let bytes: usize = l.iter().map(|p| p.bytes.len()).sum();
        // ffprobe counts the 7 bytes before each part of an AAC file.
        let bytes = bytes
            + if w[0].ends_with("aac") {
                7 * l.len()
            } else {
                0
            };
        let keys = l.iter().filter(|p| p.sample.key).count();
        let found = [l.len(), bytes, keys].map(|n| n.to_string());
        assert_eq!(found, [w[2], w[3], w[6]].map(String::from), "{line}");
        // It gives MP3 files a time that begins before the sound does, and
        // the first packet of Vorbis, which only prepares the next one, too.
        let l = if w[0].contains("vorbis") {
            &l[1..]
        } else {
            &l[..]
        };
        let time = |t: &str| (t.parse::<f64>().unwrap() * 1e6) as i64;
        let (first, last) = (time(w[4]), time(w[5]));
        let first = if w[0].contains("vorbis") { 0 } else { first };
        let long = l.last().unwrap().sample.pts - l[0].sample.pts;
        assert!((long - (last - first)).abs() < 2000, "{line}: {long}");
        if !w[0].ends_with("mp3") {
            assert!(
                (l[0].sample.pts - first).abs() < 1000,
                "{line}: {:?}",
                l[0].sample
            );
        }
    }
}

#[test]
fn all_are_two_seconds_long() {
    for (name, bytes) in FILES {
        let d = Data::whole(bytes);
        let mut film = coggg_media::open(&d).unwrap();
        film.look(&d).unwrap();
        let long = film.duration(&d).unwrap();
        // The times of `pieces` begin a little later.
        let more = if *name == "pieces.mp4" { 0.19 } else { 0.1 };
        assert!((2.0 - 0.01..2.0 + more).contains(&long), "{name}: {long}");
        let tracks: Vec<usize> = (0..film.tracks.len()).collect();
        let b = film.buffered(&d, &tracks);
        assert!(
            b.len() == 1 && b[0].0 < 0.2 && b[0].1 > 1.95,
            "{name}: {b:?}"
        );
    }
}

/// Load only what is asked for, a little at a time.
fn load<T>(d: &mut Data, file: &[u8], mut f: impl FnMut(&Data) -> Result<T, Stop>) -> T {
    for _ in 0..100_000 {
        match f(d) {
            Ok(v) => return v,
            Err(Stop::Need(r)) => {
                assert!(!d.has(r.clone()), "{r:?} is there");
                let from = r.start as usize;
                d.put(r.start, &file[from..(from + 300).min(file.len())]);
            }
            Err(e) => panic!("{e:?}"),
        }
    }
    panic!("it always wants more");
}

#[test]
fn a_file_may_come_in_parts() {
    for (name, bytes) in FILES {
        let whole = Data::whole(bytes);
        let mut film = coggg_media::open(&whole).unwrap();
        let mut d = Data::new();
        d.size = Some(bytes.len() as u64);
        let mut slow = load(&mut d, bytes, coggg_media::open);
        assert_eq!(slow.tracks, film.tracks, "{name}");
        for t in 0..film.tracks.len() {
            let l = all(&mut film, &whole, t, 0).unwrap();
            let mut c = load(&mut d, bytes, |d| slow.seek(d, 0, &[t]));
            let mut found = Vec::new();
            while let Some(p) = load(&mut d, bytes, |d| slow.next(d, &mut c, t)) {
                found.push(p);
            }
            assert_eq!(found, l, "{name}");
        }
    }
}

#[test]
fn seeking_finds_a_place_to_begin() {
    for (name, bytes) in FILES {
        let d = Data::whole(bytes);
        let mut film = coggg_media::open(&d).unwrap();
        for track in 0..film.tracks.len() {
            let l = samples(&all(&mut film, &d, track, 0).unwrap());
            for t in [0, 300_000, 1_000_000, 1_250_000, 1_900_000] {
                // A film of which nothing else has been read.
                let mut film = coggg_media::open(&d).unwrap();
                let s = samples(&all(&mut film, &d, track, t).unwrap());
                let first = s[0];
                assert!(first.key, "{name} at {t}");
                assert!(first.pts <= t.max(l[0].pts), "{name} at {t}: {first:?}");
                // Not much sooner than it has to be.
                let least = if film.tracks[track].is_video() {
                    1_100_000
                } else {
                    700_000
                };
                assert!(t - first.pts < least, "{name} at {t}: {first:?}");
                let i = l.iter().position(|x| x.at == first.at).unwrap();
                assert_eq!(l.len() - i, s.len(), "{name} at {t}");
                // Where a file doesn't say times, they are a good guess.
                for (a, b) in l[i..].iter().zip(&s) {
                    assert_eq!((a.at, a.size), (b.at, b.size), "{name} at {t}");
                    assert!((a.pts - b.pts).abs() < 90_000, "{name} at {t}: {a:?} {b:?}");
                }
            }
        }
    }
}

/// The sound of a track, unpacked.
fn heard(film: &mut Film, d: &Data, t: usize) -> Vec<f32> {
    let mut out = Vec::new();
    let Ok(mut decoder) = coggg_media::system::sounds(&film.tracks[t]) else {
        return out;
    };
    let Ok(mut c) = film.seek(d, 0, &[t]) else {
        return out;
    };
    while let Ok(Some(p)) = film.next(d, &mut c, t) {
        let _ = decoder.feed(&p.bytes, &mut out);
    }
    out
}

#[test]
fn vorbis_sounds_like_what_was_packed() {
    let sound = |name: &str| {
        let (_, bytes) = FILES.iter().find(|f| f.0 == name).unwrap();
        let d = Data::whole(bytes);
        let mut film = coggg_media::open(&d).unwrap();
        let coggg_media::film::Kind::Audio { rate, .. } = film.tracks[0].kind else {
            panic!("no sound");
        };
        (heard(&mut film, &d, 0), f64::from(rate))
    };
    // One has values for two sides, and more of them than the other.
    let ((own, rate), (plain, slow)) = (sound("sound.vorbis.ogg"), sound("sound.wav"));
    let at = |i: usize| {
        let x = i as f64 * rate / slow;
        let (n, k) = (x as usize, x.fract() as f32);
        own[2 * n] * (1.0 - k) + own[2 * n + 2] * k
    };
    let power = |l: &mut dyn Iterator<Item = f32>| l.map(|v| f64::from(v * v)).sum::<f64>();
    let inner = 100..plain.len() - 200;
    let off = power(&mut inner.clone().map(|i| at(i) - plain[i]));
    let all = power(&mut inner.map(|i| plain[i]));
    assert!(off < all / 5.0, "{off} of {all} is different");
}

#[test]
fn damaged_files_do_no_harm() {
    let mut r = 1u64;
    let mut random = |n: usize| {
        r = r
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (r >> 33) as usize % n
    };
    let rounds = if cfg!(debug_assertions) { 150 } else { 3000 };
    for (name, bytes) in FILES {
        for _ in 0..rounds {
            let mut b = bytes.to_vec();
            for _ in 0..1 + random(6) {
                // Most of what can go wrong is at the beginning or the end.
                let i = match random(3) {
                    0 => random(b.len().min(700)),
                    1 => b.len() - 1 - random(b.len().min(1800)),
                    _ => random(b.len()),
                };
                b[i] = [0, 255, 1, 127, 128, random(256) as u8][random(6)];
            }
            if random(4) == 0 {
                b.truncate(1 + random(bytes.len()));
            }
            let d = Data::whole(&b);
            let Ok(mut film) = coggg_media::open(&d) else {
                continue;
            };
            let _ = film.look(&d);
            let _ = (film.duration(&d), film.wishes(&d));
            for t in 0..film.tracks.len() {
                let _ = film.buffered(&d, &[t]);
                if film.tracks[t].codec == Codec::Vorbis {
                    // CoGgg's own decoder has to bear anything too.
                    let _ = heard(&mut film, &d, t);
                }
                for from in [0, 1_500_000] {
                    let begun = std::time::Instant::now();
                    let _ = all(&mut film, &d, t, from);
                    assert!(begun.elapsed().as_secs() < 5, "{name} takes too long");
                }
            }
        }
    }
}
