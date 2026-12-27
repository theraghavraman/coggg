//! Films that a script puts together from pieces.

use coggg_media::shelves::{Kind, Shelf, Shelves, Terms};
use std::ops::Range;

const PIECES: &[u8] = include_bytes!("data/pieces.mp4");
const LIVE: &[u8] = include_bytes!("data/live.webm");
const MP3: &[u8] = include_bytes!("data/sound.mp3");
const S: i64 = 1_000_000;

fn terms() -> Terms {
    Terms {
        offset: 0,
        window: (0, i64::MAX),
        sequence: false,
    }
}

fn shelf(kind: Kind) -> Shelf {
    Shelf::new(kind, |_| true)
}

/// The boxes of an MP4 file: name and place.
fn boxes(b: &[u8]) -> Vec<(String, Range<usize>)> {
    let (mut at, mut out) = (0, Vec::new());
    while at + 8 <= b.len() {
        let n = u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as usize;
        let name = String::from_utf8_lossy(&b[at + 4..at + 8]).into_owned();
        out.push((name, at..at + n));
        at += n;
    }
    out
}

/// The beginning of the file, and its pieces (`moof` and `mdat`).
fn parts(b: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
    let all = boxes(b);
    let first = all.iter().find(|x| x.0 == "moof").unwrap().1.start;
    let mut pieces = Vec::new();
    for w in all.windows(2) {
        if w[0].0 == "moof" {
            pieces.push(b[w[0].1.start..w[1].1.end].to_vec());
        }
    }
    (b[..first].to_vec(), pieces)
}

fn near(a: &[Range<i64>], b: &[(f64, f64)]) -> bool {
    let close = |x: i64, y: f64| (x as f64 / 1e6 - y).abs() < 0.2;
    let same = |(x, y): (&Range<i64>, &(f64, f64))| close(x.start, y.0) && close(x.end, y.1);
    a.len() == b.len() && a.iter().zip(b).all(same)
}

fn one(shelf: Shelf) -> Shelves {
    let mut all = Shelves::default();
    all.all.push((1, shelf));
    all.choose();
    all
}

/// All that is given for a track: when each is shown.
fn given(all: &mut Shelves, video: bool) -> Vec<i64> {
    let mut out = Vec::new();
    while let Ok(Some((p, _))) = all.next(video) {
        out.push(p.sample.pts);
    }
    out
}

#[test]
fn bytes_may_come_in_any_lumps() {
    use Kind::{Mp4, WebM};
    for (kind, file, lump) in [
        (Mp4, PIECES, 1),
        (Mp4, PIECES, 1000),
        (WebM, LIVE, 7),
        (WebM, LIVE, 1 << 20),
    ] {
        let mut shelf = shelf(kind);
        for b in file.chunks(lump) {
            shelf.add(b, &mut terms()).unwrap();
        }
        assert!(shelf.begun);
        let have = shelf.buffered();
        assert!(near(&have, &[(0.0, 2.0)]), "{lump}: {have:?}");
        let mut all = one(shelf);
        all.ended = true;
        all.seek(0).unwrap();
        let v = given(&mut all, true);
        assert!(v.len() >= 24, "{lump}: {} pictures", v.len());
        assert!(!given(&mut all, false).is_empty());
    }
}

#[test]
fn pieces_come_in_any_order() {
    let (head, pieces) = parts(PIECES);
    assert!(pieces.len() >= 2, "{} pieces", pieces.len());
    let mut shelf = shelf(Kind::Mp4);
    shelf.add(&head, &mut terms()).unwrap();
    assert!(shelf.begun && shelf.buffered().is_empty());
    // The last one first: there is nothing before it.
    shelf.add(pieces.last().unwrap(), &mut terms()).unwrap();
    let have = shelf.buffered();
    assert_eq!(have.len(), 1);
    assert!(have[0].start > S / 2, "{have:?}");
    let mut all = one(shelf);
    assert!(all.seek(0).is_err());
    let shelf = all.get(1).unwrap();
    for p in &pieces[..pieces.len() - 1] {
        shelf.add(p, &mut terms()).unwrap();
    }
    assert!(near(&all.buffered(), &[(0.0, 2.0)]), "{:?}", all.buffered());
    all.seek(0).unwrap();
    let v = given(&mut all, true);
    let mut sorted = v.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(v.len(), sorted.len());
    // It waits for more until it hears that this is all.
    assert!(all.next(true).is_err());
    all.ended = true;
    assert!(matches!(all.next(true), Ok(None)));
}

#[test]
fn times_can_be_moved_and_cut() {
    let (head, pieces) = parts(PIECES);
    let mut shelf = shelf(Kind::Mp4);
    shelf.add(&head, &mut terms()).unwrap();
    let mut later = Terms {
        offset: 10 * S,
        ..terms()
    };
    for p in &pieces {
        shelf.add(p, &mut later).unwrap();
    }
    assert!(
        near(&shelf.buffered(), &[(10.0, 12.0)]),
        "{:?}",
        shelf.buffered()
    );
    shelf.remove(0, 11 * S);
    let have = shelf.buffered();
    assert!(have[0].start >= 11 * S - S / 20, "{have:?}");
    shelf.remove(0, i64::MAX);
    assert!(shelf.buffered().is_empty() && shelf.bytes() == 0);
    // Only what is within the window stays.
    let mut window = Terms {
        window: (0, S),
        ..terms()
    };
    for p in &pieces {
        shelf.add(p, &mut window).unwrap();
    }
    let have = shelf.buffered();
    assert!(have.last().unwrap().end <= S, "{have:?}");
}

#[test]
fn one_after_the_other() {
    let mut shelf = shelf(Kind::Plain);
    let mut t = Terms {
        sequence: true,
        ..terms()
    };
    // The same sound three times.
    for _ in 0..3 {
        shelf.next_at(None);
        shelf.add(MP3, &mut t).unwrap();
        shelf.abort();
    }
    let have = shelf.buffered();
    assert_eq!(have.len(), 1, "{have:?}");
    let end = have[0].end as f64 / 1e6;
    assert!((5.5..6.6).contains(&end), "{end}");
}

#[test]
fn what_is_played_goes_on_while_others_take_its_place() {
    let (head, pieces) = parts(PIECES);
    let mut shelf = shelf(Kind::Mp4);
    shelf.add(&head, &mut terms()).unwrap();
    for p in &pieces {
        shelf.add(p, &mut terms()).unwrap();
    }
    let mut all = one(shelf);
    all.ended = true;
    all.seek(0).unwrap();
    let mut seen = Vec::new();
    for i in 0.. {
        if i == 5 {
            // Another quality of the same, as a player would load it.
            let shelf = all.get(1).unwrap();
            shelf.add(&head, &mut terms()).unwrap();
            for p in &pieces {
                shelf.add(p, &mut terms()).unwrap();
            }
        }
        let Some((p, _)) = all.next(true).unwrap() else {
            break;
        };
        seen.push(p.sample.pts);
    }
    let mut once = seen.clone();
    once.sort_unstable();
    let gaps: Vec<i64> = once.windows(2).map(|w| w[1] - w[0]).collect();
    // Nothing is missing, and nothing is left out for long.
    assert!(gaps.iter().all(|g| *g < S / 5), "{gaps:?}");
    assert!(*once.last().unwrap() > 2 * S - S / 5);
}

#[test]
fn nonsense_is_refused() {
    let (head, pieces) = parts(PIECES);
    let no = b"this is no film at all, whatever it says";
    for kind in [Kind::Mp4, Kind::WebM] {
        assert!(shelf(kind).add(no, &mut terms()).is_err());
    }
    // A piece needs the beginning of its file.
    let early = shelf(Kind::Mp4).add(&pieces[0], &mut terms());
    assert!(early.is_err());
    let mut s = shelf(Kind::Mp4);
    s.add(&head, &mut terms()).unwrap();
    assert!(!s.is_partial());
    s.add(&pieces[0][..500], &mut terms()).unwrap();
    assert!(s.is_partial());
    s.abort();
    assert!(!s.is_partial());
    assert!(s.add(&[7; 100], &mut terms()).is_err());
    // What the system can't unpack isn't taken either.
    let mut s = Shelf::new(Kind::Mp4, |_| false);
    assert!(s.add(&head, &mut terms()).is_err());
}
