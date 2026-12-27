//! A film or sound that a page has open. It loads the file, reads it, and
//! keeps the player in `coggg --media` fed. All that happens on a thread of
//! its own: the film goes on while the page's scripts are busy.
//!
//! What a page asks for is a [`Wish`]. What it hears are letters:
//!
//! * `meta`: length in seconds (or infinite), width, height, whether there
//!   are pictures and sound, and whether scripts may read the pictures
//! * `ready`: how much is there, as `readyState` counts it. This and the
//!   next ones end with the number of seeks there have been.
//! * `loaded`: whether more is being loaded, and the parts that are there
//! * `time`: where it is, whether it moves on, and how many pictures there
//!   have been
//! * `seeked`, `ended`, `duration`, `stalled`
//! * `frame`: a new picture, and its time, if that was asked for
//! * `done`: a piece that a script handed over was taken apart, or removed:
//!   which shelf and request, whether it was good, and what there is now
//! * `size`: from now on the pictures are of another size
//! * `failed`: a code as `MediaError` has it, and why. It is over then.

use super::line::{self, Seat};
use super::{News, Order, Packed, WireTrack};
use crate::mail::{Address, Tick, What, Work};
use coggg_browser::scriptnet::{How, ScriptPart, ScriptRequest, ScriptResponse};
use coggg_browser::wire::Bytes;
use coggg_browser::Fetcher;
use coggg_engine::image::{Live, Pixels};
use coggg_media::data::{Data, Read, Stop};
use coggg_media::film::{Cursor, Film, Kind, Track};
use coggg_media::shelves::{self, Shelf, Shelves, Terms};
use coggg_script::Datum;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use url::Url;

const SECOND: f64 = 1_000_000.0;
/// Bytes that are asked for at once: at first, and later.
const FIRST_PART: u64 = 512 << 10;
const PART: u64 = 2 << 20;
/// What comes this far on in the part being loaded is waited for.
const NEAR: u64 = 1 << 20;
/// How much is loaded ahead, in seconds and bytes.
const AHEAD: f64 = 30.0;
const AHEAD_BYTES: u64 = 64 << 20;
/// What is kept behind the place where the film is, once it is large.
const BEHIND_BYTES: u64 = 32 << 20;
/// Most bytes of a file whose server can't give parts of it.
const MOST_WHOLE: u64 = 512 << 20;
/// How long nothing may come before the page is told.
const STALLED: Duration = Duration::from_secs(3);
const TELL: Duration = Duration::from_millis(250);
/// How often a broken connection is tried again.
const TRIES: u32 = 4;

/// How much to load of a film that isn't played.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// The first picture, and what the file says of itself.
    Metadata,
    /// Enough to begin.
    Auto,
}

pub enum Source {
    Address {
        url: String,
        /// `no-cors`, or `cors` if scripts want to read the pictures.
        mode: String,
        credentials: bool,
        policy: String,
    },
    /// What a script will hand over, piece by piece.
    Pieces,
}

pub struct Start {
    pub home: Address,
    /// Its number in letters.
    pub id: u64,
    pub fetcher: Fetcher,
    pub page: Url,
    pub source: Source,
    pub level: Level,
    /// Where its pictures go, unless it is only to be heard.
    pub screen: Option<Live>,
}

pub enum Wish {
    Play(bool),
    /// In millionths of a second.
    Seek(i64),
    Sound {
        volume: f32,
        speed: f32,
        same_pitch: bool,
    },
    /// Pictures in this size; (0, 0): as they are.
    Size(u32, u32),
    Level(Level),
    /// Tell the page of each picture.
    Frames(bool),
    /// For a film in pieces: there is a shelf for such files, or not any
    /// more.
    Shelf(u32, Option<shelves::Kind>),
    Add(Piece),
    /// Remove what is shown between two times.
    Cut {
        shelf: u32,
        request: f64,
        times: (i64, i64),
        work: Work,
    },
    /// Forget a piece that wasn't complete; files of another kind may follow.
    Reset(u32, Option<shelves::Kind>),
    Lasts(f64),
    /// This was all, or not after all.
    All(bool),
    /// Forget what is long over.
    Tidy(i64),
}

/// A piece of a film, for a shelf.
pub struct Piece {
    pub shelf: u32,
    pub request: f64,
    pub bytes: Vec<u8>,
    pub terms: Terms,
    /// In a sequence: where it begins.
    pub start: Option<i64>,
    /// Somebody waits for the answer.
    pub work: Work,
}

enum Event {
    Wish(Wish),
    News(News),
    Head(u64, Box<ScriptResponse>),
    Body(u64, Vec<u8>),
    /// Why it broke off, if it did.
    End(u64, Option<String>),
    Over,
}

/// Holds a film open. It ends when this is dropped.
pub struct Reel(Sender<Event>);

impl Drop for Reel {
    fn drop(&mut self) {
        let _ = self.0.send(Event::Over);
    }
}

impl Reel {
    pub fn open(start: Start) -> std::io::Result<Reel> {
        let (tx, rx) = channel();
        let film = Projection::new(start, tx.clone());
        let thread = std::thread::Builder::new().name("film".into());
        thread.spawn(move || film.run(rx))?;
        Ok(Reel(tx))
    }

    pub fn wish(&self, w: Wish) {
        let _ = self.0.send(Event::Wish(w));
    }
}

/// A part of the file on its way.
struct Load {
    number: u64,
    /// Where its next byte belongs, and where it ends if that is known.
    at: u64,
    end: Option<u64>,
    /// Bytes that have come.
    got: u64,
    stop: Arc<AtomicBool>,
}

/// The film as its thread has it.
struct Projection {
    s: Start,
    tx: Sender<Event>,
    data: Data,
    film: Option<Film>,
    /// The tracks that are played.
    video: Option<usize>,
    audio: Option<usize>,
    cursor: Option<Cursor>,
    /// Instead of a file: the pieces a script has handed over; whether they
    /// are read from the right place; and how each track is packed now.
    shelves: Option<Shelves>,
    placed: bool,
    packed: [Option<Arc<Track>>; 2],
    /// Pictures from a time on are of another size.
    sizes: Vec<(i64, (u32, u32))>,
    /// Its number with `coggg --media`, while it has a player there.
    player: Option<(u64, Seat)>,
    /// Counts the seeks.
    turn: u32,
    /// Where it is, in millionths of a second.
    at: i64,
    play: bool,
    sound: (f32, f32, bool),
    size: (u32, u32),
    frames: bool,
    /// The player wants more pictures, more sound.
    wants: [bool; 2],
    /// Something was given to the player since the last seek.
    fed: bool,
    /// The picture for where it is has come.
    shown: bool,
    /// Pictures that have been shown.
    pictures: u64,
    load: Option<Load>,
    loads: u64,
    /// Whether the server gives parts of the file.
    parts: Option<bool>,
    clean: bool,
    tries: u32,
    /// Not to be tried again before this.
    pause: Option<Instant>,
    /// The end of the file was looked at, as its format wants it.
    wished: bool,
    came: Instant,
    /// When loading began, and seconds of the film that have come since.
    begun: Instant,
    told: Told,
    /// Headless runs wait while there is one of these.
    work: Option<Work>,
    tick: Option<Tick>,
    over: bool,
}

/// What the page knows.
#[derive(Default)]
struct Told {
    meta: bool,
    duration: Option<f64>,
    ready: u8,
    seeked: bool,
    loading: Option<bool>,
    stalled: bool,
    when: Option<Instant>,
    bytes: u64,
}

impl Projection {
    fn new(s: Start, tx: Sender<Event>) -> Projection {
        let now = Instant::now();
        let pieces = matches!(s.source, Source::Pieces);
        Projection {
            // A script may never hand over anything.
            work: (!pieces).then(|| s.home.mail.work()),
            shelves: pieces.then(Shelves::default),
            placed: false,
            packed: [None, None],
            sizes: Vec::new(),
            tick: None,
            tx,
            data: Data::new(),
            film: None,
            video: None,
            audio: None,
            cursor: None,
            player: None,
            turn: 0,
            at: 0,
            play: false,
            sound: (1.0, 1.0, true),
            size: (0, 0),
            frames: false,
            wants: [false; 2],
            fed: false,
            shown: false,
            pictures: 0,
            load: None,
            loads: 0,
            parts: None,
            clean: true,
            tries: 0,
            pause: None,
            wished: false,
            came: now,
            begun: now,
            told: Told {
                seeked: true,
                ..Told::default()
            },
            over: false,
            s,
        }
    }

    fn tell(&self, kind: &'static str, values: Vec<Datum>) {
        self.s.home.tell(self.s.id, kind, values);
    }

    fn run(mut self, rx: Receiver<Event>) {
        while !self.over {
            let wait = self.go_on();
            let mut next = match rx.recv_timeout(wait) {
                Ok(e) => Some(e),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            while let Some(e) = next {
                self.hear(e);
                next = rx.try_recv().ok();
            }
        }
        self.stop_loading();
        self.leave();
    }

    // ------------------------------------------------------- what is heard

    fn hear(&mut self, e: Event) {
        let of = |l: &Option<Load>, n: u64| l.as_ref().is_some_and(|l| l.number == n);
        match e {
            Event::Over => self.over = true,
            Event::Wish(w) => self.obey(w),
            Event::News(n) => self.news(n),
            Event::Head(n, r) if of(&self.load, n) => self.answered(&r),
            Event::Body(n, b) if of(&self.load, n) => self.arrived(&b),
            Event::End(n, why) if of(&self.load, n) => self.loaded(why),
            _ => {}
        }
    }

    fn obey(&mut self, w: Wish) {
        match w {
            Wish::Play(play) => {
                self.play = play;
                // Headless runs keep to the clock while something plays.
                self.tick = play.then(|| self.s.home.mail.tick());
                self.say(|player| Order::Play { player, play });
            }
            Wish::Seek(at) => {
                // At its very end there is no picture any more.
                let end = self.told.duration.filter(|_| self.video.is_some());
                let end = end.map_or(i64::MAX, |d| ((d - 0.05) * SECOND) as i64);
                (self.at, self.turn) = (at.min(end).max(0), self.turn.wrapping_add(1));
                (self.cursor, self.wants) = (None, [false; 2]);
                (self.shown, self.fed, self.placed) = (false, false, false);
                self.told.seeked = false;
                self.told.ready = self.told.ready.min(1);
                if self.shelves.is_none() {
                    self.work = Some(self.s.home.mail.work());
                }
                let (at, turn) = (self.at, self.turn);
                self.say(|player| Order::Seek { player, at, turn });
            }
            Wish::Sound {
                volume,
                speed,
                same_pitch,
            } => {
                self.sound = (volume, speed, same_pitch);
                self.say_sound();
            }
            Wish::Size(w, h) => {
                self.size = (w, h);
                self.say(|player| Order::Size {
                    player,
                    size: (w, h),
                });
            }
            Wish::Level(l) => self.s.level = l,
            Wish::Frames(on) => self.frames = on,
            Wish::Lasts(d) => self.told.duration = Some(d),
            w => self.piece(w),
        }
    }

    /// What a script does with the pieces of its film.
    fn piece(&mut self, w: Wish) {
        let Some(s) = &mut self.shelves else { return };
        match w {
            Wish::Shelf(n, Some(kind)) => s.all.push((n, Shelf::new(kind, line::can))),
            Wish::Shelf(n, None) => {
                s.all.retain(|s| s.0 != n);
                self.placed = false;
            }
            Wish::Add(mut p) => {
                let good = s.get(p.shelf).is_some_and(|s| {
                    if p.start.is_some() {
                        s.next_at(p.start);
                    }
                    s.add(&p.bytes, &mut p.terms).is_ok()
                });
                self.done(p.shelf, p.request, good, p.terms.offset);
                drop(p.work);
            }
            Wish::Cut {
                shelf,
                request,
                times: (from, to),
                work,
            } => {
                if let Some(s) = s.get(shelf) {
                    s.remove(from, to);
                }
                self.done(shelf, request, true, 0);
                drop(work);
            }
            Wish::Reset(n, other) => {
                if let Some(s) = s.get(n) {
                    match other {
                        Some(kind) => s.other(kind),
                        None => s.abort(),
                    }
                }
            }
            Wish::All(all) => s.ended = all,
            Wish::Tidy(now) => s.tidy(now),
            _ => {}
        }
    }

    fn done(&mut self, n: u32, request: f64, good: bool, offset: i64) {
        let Some(s) = self.shelves.as_mut().and_then(|s| s.get(n)) else {
            return;
        };
        let seconds = |t: i64| t as f64 / SECOND;
        let mut values = vec![
            f64::from(n).into(),
            request.into(),
            Datum::Flag(good),
            (s.bytes() as f64).into(),
            Datum::Flag(s.begun),
            s.duration.map_or(f64::NAN, seconds).into(),
            seconds(offset).into(),
            seconds(s.latest().0).into(),
            seconds(s.latest().1).into(),
            Datum::Flag(s.is_partial()),
        ];
        for r in s.buffered() {
            values.extend([seconds(r.start.max(0)).into(), seconds(r.end).into()]);
        }
        self.tell("done", values);
    }

    fn news(&mut self, n: News) {
        match n {
            News::Time {
                turn, at, moves, ..
            } if turn == self.turn => {
                self.at = at;
                let values = vec![
                    (at as f64 / SECOND).into(),
                    Datum::Flag(moves),
                    f64::from(turn).into(),
                    (self.pictures as f64).into(),
                ];
                self.tell("time", values);
            }
            News::Want { turn, video, .. } if turn == self.turn => {
                self.wants[usize::from(!video)] = true;
            }
            News::Picture {
                turn,
                pts,
                size,
                pixels,
                ..
            } => {
                self.say(|player| Order::Seen { player });
                let (width, height) = size;
                let n = width as usize * height as usize * 4;
                if turn != self.turn || pixels.0.len() != n {
                    return;
                }
                if let Some(s) = &self.s.screen {
                    *s.get() = Pixels {
                        width,
                        height,
                        data: pixels.0,
                    };
                }
                (self.shown, self.pictures) = (true, self.pictures + 1);
                let now = self.sizes.iter().rposition(|s| s.0 <= pts);
                if let Some((_, (w, h))) = now.and_then(|i| self.sizes.drain(..=i).next_back()) {
                    self.tell("size", vec![f64::from(w).into(), f64::from(h).into()]);
                }
                self.s.home.send(self.s.id, What::Painted);
                if self.frames {
                    self.tell("frame", vec![(pts as f64 / SECOND).into()]);
                }
            }
            News::Ended { turn, .. } if turn == self.turn => {
                let at = self.at as f64 / SECOND;
                self.tell("ended", vec![at.into(), f64::from(turn).into()]);
            }
            News::Failed { why, .. } => self.fail(3, &why),
            News::Gone {} => self.fail(3, "the process that plays it has ended"),
            _ => {}
        }
    }

    /// It is over, with a code as `MediaError` has it.
    fn fail(&mut self, code: u8, why: &str) {
        // Something that never began isn't a film at all.
        let code = if self.told.meta { code } else { 4 };
        self.tell("failed", vec![f64::from(code).into(), why.into()]);
        self.over = true;
    }

    // --------------------------------------------------------- the player

    fn say(&self, order: impl FnOnce(u64) -> Order) {
        if let Some((player, _)) = &self.player {
            line::order(&order(*player));
        }
    }

    fn say_sound(&self) {
        let (volume, speed, same_pitch) = self.sound;
        self.say(|player| Order::Sound {
            player,
            volume,
            speed,
            same_pitch,
        });
    }

    /// A player, if there is a place for one and it is of use.
    fn enter(&mut self) {
        // What is only heard needs none before it is played.
        let use_ = self.play || self.video.is_some() && !self.shown;
        if self.player.is_some() || !use_ {
            return;
        }
        let tracks = match (&mut self.shelves, &self.film) {
            (Some(s), _) => {
                self.packed = [true, false].map(|v| s.track(v));
                self.packed.each_ref().map(|t| t.as_deref())
            }
            (_, Some(film)) => [self.video, self.audio].map(|t| t.map(|t| &film.tracks[t])),
            _ => return,
        };
        let tracks = tracks.map(|t| t.map(WireTrack::from));
        let Some(seat) = line::sit() else { return };
        let tx = self.tx.clone();
        let hear = move |n| {
            let _ = tx.send(Event::News(n));
        };
        let player = line::listen(Arc::new(hear));
        let [video, audio] = tracks;
        line::order(&Order::Open {
            player,
            video,
            audio,
            size: self.size,
        });
        self.player = Some((player, seat));
        self.say_sound();
        let (at, turn, play) = (self.at, self.turn, self.play);
        self.say(|player| Order::Seek { player, at, turn });
        self.say(|player| Order::Play { player, play });
        (self.wants, self.cursor, self.placed) = ([false; 2], None, false);
    }

    fn leave(&mut self) {
        if let Some((player, _seat)) = self.player.take() {
            line::close(player);
        }
    }

    // ------------------------------------------------------------- reading

    /// Do what can be done with what is there. When to look again.
    fn go_on(&mut self) -> Duration {
        let need = match self.read() {
            Ok(()) => None,
            Err(Stop::Need(r)) => Some(r.start),
            Err(Stop::Broken(why)) => {
                self.fail(3, why);
                return Duration::ZERO;
            }
        };
        self.load_on(need);
        self.report();
        if self.over {
            return Duration::ZERO;
        }
        // Others wait for a player, and this one shows a picture that stays.
        if !self.play && self.shown && self.told.seeked && line::crowded() {
            self.leave();
        }
        match (&self.load, &self.player) {
            // It may have to wait for one.
            (_, None) if self.play => Duration::from_millis(100),
            (_, None) if self.video.is_some() && !self.shown => Duration::from_millis(100),
            (Some(_), _) => TELL,
            _ if self.pause.is_some_and(|p| p > Instant::now()) => TELL,
            (_, Some(_)) => Duration::from_millis(500),
            _ => Duration::from_secs(3600),
        }
    }

    fn read(&mut self) -> Read<()> {
        if self.shelves.is_some() {
            return self.read_pieces();
        }
        if self.film.is_none() {
            let film = coggg_media::open(&self.data)?;
            let of = |video: bool| {
                let known = |t: &coggg_media::film::Track| {
                    t.is_video() == video && (!video || self.s.screen.is_some())
                };
                let mut all = film.tracks.iter();
                all.position(|t| known(t) && line::can(t.codec))
            };
            (self.video, self.audio) = (of(true), of(false));
            if self.video.is_none() && self.audio.is_none() {
                return Err(Stop::Broken(line::why_not()));
            }
            self.film = Some(film);
        }
        let Some(film) = &mut self.film else {
            return Ok(());
        };
        film.look(&self.data)?;
        if !self.told.meta {
            // Some formats have their length at the end.
            let wish = film.wishes(&self.data).filter(|_| !self.wished);
            if let Some(w) = wish.filter(|_| self.parts != Some(false)) {
                self.wished = true;
                return Err(Stop::Need(w));
            }
            self.tell_meta();
        }
        self.enter();
        let tracks = self.tracks();
        if let (None, Some(film)) = (&self.cursor, &mut self.film) {
            self.cursor = Some(film.seek(&self.data, self.at, &tracks)?);
        }
        let pictures = self.feed(true);
        self.feed(false)?;
        pictures
    }

    fn read_pieces(&mut self) -> Read<()> {
        let Some(s) = &mut self.shelves else {
            return Ok(());
        };
        if !s.begun() {
            return Ok(());
        }
        s.choose();
        let of = |video: bool| s.has(video).then_some(0);
        self.audio = of(false);
        self.video = of(true).filter(|_| self.s.screen.is_some());
        if !self.told.meta {
            self.tell_meta();
        }
        self.enter();
        if let (false, Some(s)) = (self.placed, &mut self.shelves) {
            s.seek(self.at)?;
            self.placed = true;
            // What is there will be shown at once.
            if self.video.is_some() && self.player.is_some() {
                self.work = Some(self.s.home.mail.work());
            }
        }
        let pictures = self.feed_pieces(true);
        self.feed_pieces(false)?;
        pictures
    }

    /// Give the player what it wants of one track, and say so where it is
    /// packed in another way than before.
    fn feed_pieces(&mut self, video: bool) -> Read<()> {
        let i = usize::from(!video);
        if !self.wants[i] || self.player.is_none() {
            return Ok(());
        }
        let Some(s) = &mut self.shelves else {
            return Ok(());
        };
        let mut all: Vec<(Option<Arc<Track>>, Vec<Packed>)> = vec![(None, Vec::new())];
        let (mut long, mut last) = (0, false);
        while long < SECOND as i64 {
            match s.next(video) {
                Ok(Some((p, track))) => {
                    let same = self.packed[i].as_ref().is_some_and(|t| {
                        let like = |a: &Track, b: &Track| {
                            (a.codec, &a.kind, &a.config) == (b.codec, &b.kind, &b.config)
                        };
                        Arc::ptr_eq(t, &track) || like(t, &track)
                    });
                    if !same {
                        if let Kind::Video { width, height, .. } = track.kind {
                            self.sizes.push((p.sample.pts, (width, height)));
                        }
                        self.packed[i] = Some(track.clone());
                        all.push((Some(track), Vec::new()));
                    }
                    long += p.sample.length.max(1);
                    let packet = Packed {
                        pts: p.sample.pts,
                        dts: p.sample.dts,
                        length: p.sample.length,
                        key: p.sample.key,
                        bytes: Bytes(p.bytes),
                    };
                    if let Some((_, l)) = all.last_mut() {
                        l.push(packet);
                    }
                }
                Ok(None) => {
                    last = true;
                    break;
                }
                Err(e) if all.iter().all(|a| a.1.is_empty()) => return Err(e),
                Err(_) => break,
            }
        }
        (self.wants[i], self.fed) = (false, true);
        let n = all.len();
        for (k, (track, packets)) in all.into_iter().enumerate() {
            if packets.is_empty() && !last {
                continue;
            }
            let track = track.map(|t| WireTrack::from(&*t));
            self.say(|player| Order::Feed {
                player,
                video,
                track,
                packets,
                last: last && k + 1 == n,
            });
        }
        Ok(())
    }

    /// The tracks that are played, the one that leads first.
    fn tracks(&self) -> Vec<usize> {
        self.video.into_iter().chain(self.audio).collect()
    }

    /// Give the player what it wants of one track.
    fn feed(&mut self, video: bool) -> Read<()> {
        let i = usize::from(!video);
        let track = if video { self.video } else { self.audio };
        let (Some(track), true) = (track, self.wants[i]) else {
            return Ok(());
        };
        let (Some(film), Some(cursor)) = (&mut self.film, &mut self.cursor) else {
            return Ok(());
        };
        let (mut packets, mut last, mut bytes) = (Vec::new(), false, 0);
        let mut long = 0;
        while long < SECOND as i64 && bytes < 8 << 20 && packets.len() < 1000 {
            match film.next(&self.data, cursor, track) {
                Ok(Some(p)) => {
                    long += p.sample.length;
                    bytes += p.bytes.len();
                    packets.push(Packed {
                        pts: p.sample.pts,
                        dts: p.sample.dts,
                        length: p.sample.length,
                        key: p.sample.key,
                        bytes: Bytes(p.bytes),
                    });
                }
                Ok(None) => {
                    last = true;
                    break;
                }
                // Of a file that is damaged further on, the rest is shown.
                Err(Stop::Broken(_)) if self.fed || !packets.is_empty() => {
                    last = true;
                    break;
                }
                Err(e) if packets.is_empty() => return Err(e),
                Err(_) => break,
            }
        }
        self.wants[i] = false;
        self.fed = true;
        self.say(|player| Order::Feed {
            player,
            video,
            track: None,
            packets,
            last,
        });
        Ok(())
    }

    // ------------------------------------------------------------- loading

    fn stop_loading(&mut self) {
        if let Some(l) = self.load.take() {
            l.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Load what is missing, or what will be of use soon.
    fn load_on(&mut self, need: Option<u64>) {
        if self.pause.is_some_and(|p| p > Instant::now()) || self.shelves.is_some() {
            return;
        }
        let next = need.or_else(|| self.next_ahead());
        let next = next.map(|n| self.data.until(n));
        let Some(next) = next.filter(|n| !self.data.ends(*n)) else {
            return;
        };
        if let Some(l) = &self.load {
            let comes = l.end.is_none_or(|e| next < e) && next >= l.at;
            if self.parts == Some(false) || self.parts.is_none() || comes && next - l.at <= NEAR {
                return;
            }
        }
        self.ask_for(next);
    }

    /// Where to load on ahead of the film, if there isn't enough yet.
    fn next_ahead(&self) -> Option<u64> {
        if !self.play && self.s.level != Level::Auto || self.data.is_whole() {
            return None;
        }
        let (film, cursor) = (self.film.as_ref()?, self.cursor.as_ref()?);
        let at = film.at(cursor, &self.tracks())?;
        let there = self.data.until(at);
        let enough = self.ahead() >= AHEAD || there - at >= AHEAD_BYTES;
        (!enough).then_some(at)
    }

    /// Seconds that are there after the place where it is.
    fn ahead(&self) -> f64 {
        let at = self.at as f64 / SECOND;
        let all = self.buffered().into_iter();
        // What is shown now may begin a little later.
        let mut here = all.filter(|r| r.0 <= at + 0.2 && r.1 > at);
        here.next().map_or(0.0, |r| r.1 - at)
    }

    fn buffered(&self) -> Vec<(f64, f64)> {
        if let Some(s) = &self.shelves {
            let all = s.buffered().into_iter();
            let seconds = |t: i64| t.max(0) as f64 / SECOND;
            return all.map(|r| (seconds(r.start), seconds(r.end))).collect();
        }
        let film = self.film.as_ref();
        film.map_or(Vec::new(), |f| f.buffered(&self.data, &self.tracks()))
    }

    fn ask_for(&mut self, at: u64) {
        self.stop_loading();
        let Source::Address {
            url,
            mode,
            credentials,
            policy,
        } = &self.s.source
        else {
            return;
        };
        self.loads += 1;
        let first = self.film.is_none() && at == 0;
        let len = if first { FIRST_PART } else { PART };
        let mut end = self.data.size.map_or(at + len, |s| s.min(at + len));
        // Not what is there already.
        if let Some(r) = self.data.have().iter().find(|r| r.start > at) {
            end = end.min(r.start);
        }
        let whole = self.parts == Some(false);
        let request = ScriptRequest {
            url: url.clone(),
            method: "GET".into(),
            headers: match whole {
                true => Vec::new(),
                false => vec![("Range".into(), format!("bytes={at}-{}", end - 1))],
            },
            body: None,
            include_credentials: *credentials,
            how: How {
                mode: mode.clone(),
                policy: policy.clone(),
                destination: if self.s.screen.is_some() {
                    "video"
                } else {
                    "audio"
                }
                .into(),
                ..How::default()
            },
        };
        let stop = Arc::new(AtomicBool::new(false));
        self.load = Some(Load {
            number: self.loads,
            at: if whole { 0 } else { at },
            end: (!whole).then_some(end),
            got: 0,
            stop: stop.clone(),
        });
        self.came = Instant::now();
        let (fetcher, page) = (self.s.fetcher.clone(), self.s.page.clone());
        let (tx, number) = (self.tx.clone(), self.loads);
        let run = move || {
            fetcher.script_stream(&page, &request, &mut |part| {
                let e = match part {
                    ScriptPart::Head(r) => Event::Head(number, Box::new(r)),
                    ScriptPart::Body(b) => Event::Body(number, b),
                    ScriptPart::End => Event::End(number, None),
                    ScriptPart::Failed(why) => Event::End(number, Some(why)),
                };
                tx.send(e).is_ok() && !stop.load(Ordering::Relaxed)
            });
            // Whatever happened, it is over; twice does no harm.
            let _ = tx.send(Event::End(number, None));
        };
        let thread = std::thread::Builder::new().name("film loader".into());
        if thread.spawn(run).is_err() {
            self.fail(2, "too many threads");
        }
    }

    fn answered(&mut self, r: &ScriptResponse) {
        let header = |n: &str| {
            let h = r.headers.iter().find(|h| h.0.eq_ignore_ascii_case(n));
            h.map(|h| h.1.trim())
        };
        self.clean &= r.kind != "opaque";
        let Some(l) = &mut self.load else { return };
        match r.status {
            206 => {
                let said = header("content-range").and_then(|v| v.strip_prefix("bytes "));
                let (range, whole) = said.and_then(|v| v.split_once('/')).unwrap_or(("", "*"));
                let from = range.split_once('-').and_then(|r| r.0.trim().parse().ok());
                self.parts = Some(true);
                if let Ok(size) = whole.trim().parse() {
                    self.data.size = Some(size);
                }
                // Without a word on it, it is what was asked for.
                l.at = from.unwrap_or(l.at);
            }
            200..=299 => {
                // All of it, from the beginning.
                (l.at, l.end) = (0, None);
                self.parts = Some(false);
                let packed = header("content-encoding").is_some_and(|e| e != "identity");
                let size = header("content-length").filter(|_| !packed);
                if let Some(size) = size.and_then(|v| v.parse().ok()) {
                    self.data.size = Some(size);
                }
            }
            416 => {
                let whole = header("content-range").and_then(|v| v.strip_prefix("bytes */"));
                let whole = whole.and_then(|v| v.parse().ok());
                self.data.size = Some(whole.unwrap_or(l.at));
                self.stop_loading();
            }
            s => {
                let why = format!("the server says {s}");
                self.fail(2, &why);
            }
        }
    }

    fn arrived(&mut self, bytes: &[u8]) {
        let Some(l) = &mut self.load else { return };
        self.data.put(l.at, bytes);
        l.at += bytes.len() as u64;
        l.got += bytes.len() as u64;
        (self.came, self.told.stalled, self.tries) = (Instant::now(), false, 0);
        if self.parts != Some(false) {
            return self.make_room();
        }
        if self.data.size.is_none() && l.at > MOST_WHOLE / 4 {
            // A radio station: what is over is gone.
            let from = l.at - MOST_WHOLE / 8;
            self.data.keep(from, u64::MAX);
        } else if l.at > MOST_WHOLE {
            self.fail(2, "the file is large, and its server gives no parts of it");
        }
    }

    /// Give up what lies far from where the film is.
    fn make_room(&mut self) {
        let held: u64 = self.data.have().iter().map(|r| r.end - r.start).sum();
        if held < AHEAD_BYTES + 2 * BEHIND_BYTES {
            return;
        }
        let (Some(film), Some(c)) = (&self.film, &self.cursor) else {
            return;
        };
        if let Some(at) = film.at(c, &self.tracks()) {
            let to = self.load.as_ref().map_or(at, |l| l.at.max(at));
            let to = to.min(at + 2 * AHEAD_BYTES).max(at + AHEAD_BYTES);
            self.data.keep(at.saturating_sub(BEHIND_BYTES), to);
        }
    }

    fn loaded(&mut self, why: Option<String>) {
        let Some(l) = self.load.take() else { return };
        match why {
            None if l.end.is_none() || self.data.size.is_none() && l.end != Some(l.at) => {
                // It ends here, whatever was said before.
                self.data.size = Some(l.at);
            }
            None if l.got > 0 => {}
            why => {
                self.tries += 1;
                // One that never answered won't do so later either.
                if self.tries >= TRIES || self.parts.is_none() {
                    let why = why.unwrap_or_else(|| "the server sends nothing".into());
                    return self.fail(2, &why);
                }
                let wait = Duration::from_millis(200 << self.tries);
                self.pause = Some(Instant::now() + wait);
            }
        }
    }

    // ------------------------------------------------- what the page hears

    fn tell_meta(&mut self) {
        let track = match (&mut self.shelves, &self.film) {
            (Some(s), _) => s.track(true),
            (_, Some(f)) => self.video.map(|v| Arc::new(f.tracks[v].clone())),
            _ => return,
        };
        let size = track.map(|t| match t.kind {
            Kind::Video {
                width,
                height,
                turned: 90 | 270,
            } => (height, width),
            Kind::Video { width, height, .. } => (width, height),
            Kind::Audio { .. } => (0, 0),
        });
        let (w, h) = size.unwrap_or_default();
        let film = self.film.as_ref();
        let long = film.and_then(|f| f.duration(&self.data));
        self.told.duration = long.or(self.told.duration);
        let values = vec![
            long.unwrap_or(f64::INFINITY).into(),
            f64::from(w).into(),
            f64::from(h).into(),
            Datum::Flag(self.video.is_some()),
            Datum::Flag(self.audio.is_some()),
            Datum::Flag(self.clean),
        ];
        self.told.meta = true;
        self.tell("meta", values);
    }

    /// How much is there, as `readyState` counts it.
    fn ready(&mut self) -> u8 {
        if !self.told.meta {
            return 0;
        }
        let here = match (self.video, &self.cursor) {
            _ if self.shelves.is_some() => {
                let next = self.shelves.as_mut().is_some_and(|s| s.has_next(false));
                self.placed && (self.shown || self.video.is_none() && next)
            }
            (_, None) => false,
            (Some(_), _) => self.shown,
            (None, Some(c)) => {
                let track = self.audio.unwrap_or(0);
                let next = self.film.as_mut().map(|f| f.peek(&self.data, c, track));
                match next {
                    Some(Ok(Some(s))) => self.data.has(s.at..s.at + u64::from(s.size)),
                    Some(Ok(None)) => true,
                    _ => false,
                }
            }
        };
        if !here {
            return 1;
        }
        let (at, ahead) = (self.at as f64 / SECOND, self.ahead());
        let long = self.told.duration;
        let whole = self.data.is_whole() && self.shelves.is_none();
        if whole || long.is_some_and(|d| at + ahead >= d - 0.2) {
            return 4;
        }
        // It comes faster than it is played.
        let speed = (at + ahead) / self.begun.elapsed().as_secs_f64().max(0.01);
        match ahead {
            a if a >= 5.0 || a >= 1.0 && speed > 1.5 => 4,
            a if a >= 0.1 => 3,
            _ => 2,
        }
    }

    fn report(&mut self) {
        if self.over || !self.told.meta && self.load.is_none() {
            return;
        }
        let pieces = self.shelves.as_ref().map(|s| (s.ended, s.bytes() as u64));
        let long = self.film.as_ref().and_then(|f| f.duration(&self.data));
        if self.told.meta && long.is_some() && long != self.told.duration {
            self.told.duration = long;
            self.tell("duration", long.into_iter().map(Datum::from).collect());
        }
        let ready = self.ready();
        // How much is there comes first: the events that follow go with it.
        let loading = pieces.map_or(self.load.is_some(), |p| !p.0);
        let bytes = self.data.have().iter().map(|r| r.end - r.start).sum();
        let bytes: u64 = pieces.map_or(bytes, |p| p.1);
        let due = self.told.when.is_none_or(|w| w.elapsed() >= TELL);
        let news = bytes != self.told.bytes && due;
        if self.told.loading != Some(loading) || news || ready != self.told.ready {
            self.told.loading = Some(loading);
            (self.told.when, self.told.bytes) = (Some(Instant::now()), bytes);
            let mut values = vec![Datum::Flag(loading), (bytes as f64).into()];
            for (a, b) in self.buffered() {
                values.extend([a.into(), b.into()]);
            }
            self.tell("loaded", values);
        }
        if ready != self.told.ready {
            self.told.ready = ready;
            let turn = f64::from(self.turn);
            self.tell("ready", vec![f64::from(ready).into(), turn.into()]);
        }
        if ready >= 2 {
            if !self.told.seeked {
                self.told.seeked = true;
                self.tell("seeked", vec![f64::from(self.turn).into()]);
            }
            self.work = None;
        }
        if self.load.is_some() && !self.told.stalled && self.came.elapsed() >= STALLED {
            self.told.stalled = true;
            self.tell("stalled", Vec::new());
        }
    }
}
