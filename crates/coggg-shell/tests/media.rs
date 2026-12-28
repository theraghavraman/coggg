//! `coggg --media`: a process that decodes films and plays them. Where the
//! system has no decoder that CoGgg knows, there is nothing to test.

use coggg_browser::wire::{from_bytes, read_frame, to_bytes, write_frame, Bytes};
use coggg_media::data::Data;
use coggg_media::film::{Cursor, Film};
use coggg_shell::media::{News, Order, Packed};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

const FILM: &[u8] = include_bytes!("../../coggg-media/tests/data/film.mp4");
const SOUND: &[u8] = include_bytes!("../../coggg-media/tests/data/sound.flac");
const PLAIN: &[u8] = include_bytes!("../../coggg-media/tests/data/sound.wav");

/// What a page's process does: it reads the film and feeds the other one.
struct Page {
    child: Child,
    input: ChildStdin,
    news: Receiver<(Instant, News)>,
    d: Data,
    film: Film,
    video: Option<usize>,
    audio: Option<usize>,
    cursor: Cursor,
    turn: u32,
}

impl Drop for Page {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Page {
    fn new(file: &[u8]) -> Page {
        // COGGG_TEST_SOUND=1: with a loudspeaker, at volume 0 where asked.
        let sound = std::env::var_os("COGGG_TEST_SOUND").is_some();
        let mut child = Command::new(env!("CARGO_BIN_EXE_coggg"))
            .args(if sound {
                &["--media"][..]
            } else {
                &["--media", "--no-sound"]
            })
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = child.stdout.take().unwrap();
        let (tx, news) = channel();
        std::thread::spawn(move || {
            while let Ok(Some(b)) = read_frame(&mut output) {
                let n = from_bytes(&b).unwrap();
                if tx.send((Instant::now(), n)).is_err() {
                    break;
                }
            }
        });
        let d = Data::whole(file);
        let mut film = coggg_media::open(&d).unwrap();
        let video = film.tracks.iter().position(|t| t.is_video());
        let audio = film.tracks.iter().position(|t| !t.is_video());
        let all: Vec<usize> = video.into_iter().chain(audio).collect();
        let cursor = film.seek(&d, 0, &all).unwrap();
        let mut p = Page {
            input: child.stdin.take().unwrap(),
            child,
            news,
            d,
            film,
            video,
            audio,
            cursor,
            turn: 0,
        };
        // A program needs a moment to start, which isn't what is measured.
        let hello = p.news.recv_timeout(Duration::from_secs(20)).unwrap();
        let News::Hello { sandbox } = hello.1 else {
            panic!("{hello:?}")
        };
        // Its walls are up, and everything here works within them.
        if cfg!(any(target_os = "macos", target_os = "linux")) {
            assert!(sandbox.contains("self-test passed"), "{sandbox}");
        }
        p.open();
        p
    }

    fn say(&mut self, o: Order) {
        write_frame(&mut self.input, &to_bytes(&o)).unwrap();
    }

    fn open(&mut self) {
        let wire = |t: Option<usize>| t.map(|t| (&self.film.tracks[t]).into());
        let (video, audio) = (wire(self.video), wire(self.audio));
        self.say(Order::Open {
            player: 7,
            video,
            audio,
            size: (0, 0),
        });
    }

    fn play(&mut self, play: bool) {
        self.say(Order::Play { player: 7, play });
    }

    fn seek(&mut self, t: f64) {
        let at = (t * 1e6) as i64;
        let all: Vec<usize> = self.video.into_iter().chain(self.audio).collect();
        self.cursor = self.film.seek(&self.d, at, &all).unwrap();
        self.turn += 1;
        let turn = self.turn;
        self.say(Order::Seek {
            player: 7,
            at,
            turn,
        });
    }

    fn feed(&mut self, video: bool) {
        let t = if video { self.video } else { self.audio }.unwrap();
        let (mut packets, mut last) = (Vec::new(), false);
        for _ in 0..12 {
            match self.film.next(&self.d, &mut self.cursor, t).unwrap() {
                Some(p) => packets.push(Packed {
                    pts: p.sample.pts,
                    dts: p.sample.dts,
                    length: p.sample.length,
                    key: p.sample.key,
                    bytes: Bytes(p.bytes),
                }),
                None => last = true,
            }
        }
        self.say(Order::Feed {
            player: 7,
            video,
            track: None,
            packets,
            last,
        });
    }

    /// All news until `done` or for so many seconds, fed on the way.
    fn hear(&mut self, long: f64, done: impl Fn(&News) -> bool) -> Vec<(Instant, News)> {
        let until = Instant::now() + Duration::from_secs_f64(long);
        let mut out = Vec::new();
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            let Ok((at, n)) = self.news.recv_timeout(left) else {
                break;
            };
            match &n {
                News::Want { turn, video, .. } if *turn == self.turn => self.feed(*video),
                News::Picture { .. } => self.say(Order::Seen { player: 7 }),
                _ => {}
            }
            let end = done(&n);
            out.push((at, n));
            if end {
                break;
            }
        }
        out
    }
}

fn pictures(l: &[(Instant, News)], turn: u32) -> Vec<(Instant, i64)> {
    let of = |x: &(Instant, News)| match &x.1 {
        News::Picture { pts, turn: t, .. } if *t == turn => Some((x.0, *pts)),
        _ => None,
    };
    l.iter().filter_map(of).collect()
}

fn no_decoder(l: &[(Instant, News)]) -> bool {
    let failed = l.iter().find_map(|x| match &x.1 {
        News::Failed { why, .. } => Some(why.clone()),
        _ => None,
    });
    match failed {
        Some(w) if cfg!(target_os = "macos") => panic!("{w}"),
        f => f.is_some(),
    }
}

const ENDED: fn(&News) -> bool = |n| matches!(n, News::Ended { .. } | News::Failed { .. });

#[test]
fn a_film_is_shown_at_its_pace() {
    let mut p = Page::new(FILM);
    // Before it plays, it shows its first picture and stays there.
    let l = p.hear(3.0, |n| {
        matches!(n, News::Picture { .. } | News::Failed { .. })
    });
    if no_decoder(&l) {
        return;
    }
    let first = pictures(&l, 0);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].1, 0);
    assert!(
        pictures(&p.hear(0.3, |_| false), 0).is_empty(),
        "it is paused"
    );
    p.play(true);
    let begun = Instant::now();
    let l = p.hear(6.0, ENDED);
    let took = begun.elapsed().as_secs_f64();
    assert!((1.9..2.6).contains(&took), "two seconds took {took}");
    assert!(
        matches!(l.last().unwrap().1, News::Ended { .. }),
        "{:?}",
        l.last()
    );
    // 24 pictures, each when it is due, but for a little. A slow computer
    // leaves some out, as the Macs that test this do.
    let l = pictures(&l, 0);
    let least = if cfg!(target_os = "macos") { 16 } else { 22 };
    assert!(l.len() >= least, "{} pictures", l.len());
    assert!(l.windows(2).all(|w| w[0].1 < w[1].1), "{l:?}");
    let late: Vec<f64> = l
        .iter()
        .map(|x| (x.0 - l[0].0).as_secs_f64() - (x.1 - l[0].1) as f64 / 1e6)
        .collect();
    let worst = late.iter().fold(0f64, |a, b| a.max(b.abs()));
    assert!(worst < 0.12, "a picture was {worst} s off: {late:?}");
}

#[test]
fn a_seek_shows_the_picture_that_is_there() {
    let mut p = Page::new(FILM);
    let l = p.hear(3.0, |n| {
        matches!(n, News::Picture { .. } | News::Failed { .. })
    });
    if no_decoder(&l) {
        return;
    }
    // Between two key pictures: 1.25 s is the time of picture 15.
    for (t, want) in [
        (1.26, 1_250_000),
        (0.5, 500_000),
        (1.95, 1_916_667),
        (0.0, 0),
    ] {
        p.seek(t);
        let turn = p.turn;
        let l = p.hear(
            3.0,
            |n| matches!(n, News::Picture { turn: t, .. } if *t == turn),
        );
        let l = pictures(&l, turn);
        assert_eq!(l.len(), 1, "at {t}");
        assert!((l[0].1 - want).abs() < 2, "at {t}: {l:?}");
    }
    p.seek(1.5);
    p.play(true);
    let begun = Instant::now();
    p.hear(5.0, ENDED);
    let took = begun.elapsed().as_secs_f64();
    assert!((0.4..1.0).contains(&took), "half a second took {took}");
}

#[test]
fn it_waits_for_what_is_missing() {
    let mut p = Page::new(PLAIN);
    p.play(true);
    let time = |l: &[(Instant, News)]| {
        l.iter().rev().find_map(|x| match x.1 {
            News::Time { at, moves, .. } => Some((at, moves)),
            _ => None,
        })
    };
    // Sound of 0.6 seconds, and no more for a while.
    let mut fed = 0;
    let until = Instant::now() + Duration::from_secs_f64(1.4);
    let mut l = Vec::new();
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        let Ok(n) = p.news.recv_timeout(left) else {
            break;
        };
        if matches!(n.1, News::Want { .. }) && fed == 0 {
            fed = 1;
            let mut packets = Vec::new();
            for _ in 0..2 {
                let x = p.film.next(&p.d, &mut p.cursor, 0).unwrap().unwrap();
                packets.push(Packed {
                    pts: x.sample.pts,
                    dts: x.sample.dts,
                    length: x.sample.length,
                    key: true,
                    bytes: Bytes(x.bytes),
                });
            }
            p.say(Order::Feed {
                player: 7,
                video: false,
                track: None,
                packets,
                last: false,
            });
        }
        l.push(n);
    }
    let (at, moves) = time(&l).unwrap();
    assert!(!moves, "it says that it stands still");
    assert!(
        (at - 512_000).abs() < 30_000,
        "at the end of what it has: {at}"
    );
    p.feed(false);
    let l = p.hear(5.0, ENDED);
    assert!(matches!(l.last().unwrap().1, News::Ended { .. }));
}

#[test]
fn half_the_sound_at_twice_the_speed() {
    let mut p = Page::new(PLAIN);
    p.say(Order::Sound {
        player: 7,
        volume: 0.5,
        speed: 2.0,
        same_pitch: true,
    });
    p.play(true);
    let begun = Instant::now();
    p.hear(5.0, ENDED);
    let took = begun.elapsed().as_secs_f64();
    assert!(
        (0.95..1.4).contains(&took),
        "two seconds at twice the speed took {took}"
    );
}

#[test]
fn nonsense_ends_the_process_and_damage_does_not() {
    let mut p = Page::new(SOUND);
    let l = p.hear(0.3, |_| false);
    if no_decoder(&l) {
        return;
    }
    p.play(true);
    p.seek(0.0);
    let turn = p.turn;
    let packets = (0..40)
        .map(|i| Packed {
            pts: i * 10_000,
            dts: i * 10_000,
            length: 10_000,
            key: true,
            bytes: Bytes(vec![i as u8; 100]),
        })
        .collect();
    p.say(Order::Feed {
        player: 7,
        video: false,
        track: None,
        packets,
        last: true,
    });
    let l = p.hear(
        4.0,
        |n| matches!(n, News::Ended { turn: t, .. } if *t == turn),
    );
    assert!(
        matches!(l.last().unwrap().1, News::Ended { .. }),
        "silence instead"
    );
    write_frame(&mut p.input, b"\xff\xff\xff nonsense").unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while p.child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < until, "it goes on after nonsense");
        std::thread::sleep(Duration::from_millis(10));
    }
}
