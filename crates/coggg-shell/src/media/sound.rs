//! Sound that a page's scripts make (5.0): what `webaudio.js` asks of a
//! graph ([`coggg_media::synth`]), the thread that works it out a little
//! ahead, and the way from there to `coggg --media`, which has the
//! loudspeaker.
//!
//! The graph is behind a lock. A script holds it for the moment a change
//! takes, the thread for one block (3 thousandths of a second of sound).

use super::line;
use super::{News, Order, Packed, WireTrack};
use crate::calls::{tracks, voices};
use crate::mail::Address;
use coggg_browser::wire::Bytes;
use coggg_media::data::Data;
use coggg_media::synth::param::Change;
use coggg_media::synth::*;
use coggg_script::{Answer, Datum};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Sound that waits at the loudspeaker, in seconds: more than the mixer
/// takes at a time.
const AHEAD: f64 = 0.08;
/// Moments sent at once.
const PIECE: usize = 4 * BLOCK;
const MOST_TUNES: usize = 16;
/// Longest sound worked out at once: an hour for one channel.
const MOST_MOMENTS: u64 = 48_000 * 3600;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct State {
    graph: Graph,
    runs: bool,
    over: bool,
}

struct Shared {
    state: Mutex<State>,
    news: Condvar,
    /// Moments the loudspeaker has played, by its own account (as bits), and
    /// whether it says anything at all.
    heard: AtomicU64,
    speaks: AtomicBool,
    /// When it said so.
    said: Mutex<Option<Instant>>,
}

/// One `AudioContext`.
struct Tune {
    shared: Arc<Shared>,
    sounds: HashMap<u32, Arc<Sound>>,
    /// An `OfflineAudioContext`: how many moments it is for.
    length: Option<u64>,
    channels: usize,
}

impl Drop for Tune {
    fn drop(&mut self) {
        lock(&self.shared.state).over = true;
        self.shared.news.notify_all();
    }
}

/// All of a page's.
#[derive(Default)]
pub struct Tunes(HashMap<u64, Tune>);

fn floats(b: &[u8]) -> Vec<f32> {
    let one = |c: &[u8; 4]| f32::from_ne_bytes(*c);
    b.as_chunks::<4>().0.iter().map(one).collect()
}

fn bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

fn bytes_of(d: Option<&Datum>) -> &[u8] {
    match d {
        Some(Datum::Bytes(b)) => b,
        _ => &[],
    }
}

type Refused = (String, String);

fn no<T>(name: &str, why: &str) -> Result<T, Refused> {
    Err((name.into(), why.into()))
}

impl Tunes {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// What `webaudio.js` asks: the context's number comes first.
    pub fn ask(&mut self, what: &str, v: &[Datum], home: &Address) -> Answer {
        let n = |i: usize| v.get(i).map_or(0.0, Datum::number);
        let u = |i: usize| n(i).max(0.0) as usize;
        let some = |i: usize| match v.get(i) {
            Some(Datum::Number(n)) => Some(*n),
            _ => None,
        };
        let on = |i: usize| v.get(i) == Some(&Datum::Flag(true));
        let text = |i: usize| v.get(i).map_or("", Datum::text);
        let id = u(0) as u64;
        if what == "open" {
            return self.open(id, n(1) as f32, u(2), some(3).map(|n| n as u64), home);
        }
        if what == "unpack" {
            unpack(id, bytes_of(v.get(1)).to_vec(), n(2) as f32, home.clone());
            return Ok(Vec::new());
        }
        let Some(t) = self.0.get_mut(&id) else {
            return no("InvalidStateError", "The context is closed");
        };
        if what == "close" {
            self.0.remove(&id);
            return Ok(Vec::new());
        }
        if what == "render" {
            t.render(id, home.clone());
            return Ok(Vec::new());
        }
        let node = u(1) as u32;
        // Sounds are large: they are put together before anybody waits.
        if what == "sound" {
            let all = floats(bytes_of(v.get(4)));
            let len = all.len() / u(3).max(1);
            let channels = match len {
                0 => Vec::new(),
                l => all.chunks_exact(l).map(<[f32]>::to_vec).collect(),
            };
            let sound = Sound {
                rate: n(2) as f32,
                channels,
            };
            t.sounds.insert(node, Arc::new(sound));
            return Ok(Vec::new());
        }
        if what == "forget" {
            t.sounds.remove(&node);
            return Ok(Vec::new());
        }
        let sound = |i: usize| t.sounds.get(&(u(i) as u32)).cloned();
        let answer = if what == "put" && text(2) == "answer" {
            sound(3).map(|s| Convolver::new(&s, on(4)))
        } else {
            None
        };
        let mut s = lock(&t.shared.state);
        let g = &mut s.graph;
        let now = g.now();
        let rate = g.rate;
        match what {
            "time" => return Ok(vec![now.into()]),
            "run" => {
                s.runs = on(1);
                drop(s);
                t.shared.news.notify_all();
            }
            "add" => {
                let kind = match text(2) {
                    "gain" => Kind::Gain,
                    "oscillator" => match Wave::named("sine") {
                        Some(w) => Kind::Oscillator(Oscillator::new(w)),
                        None => return Ok(Vec::new()),
                    },
                    "constant" => Kind::Constant(When::default()),
                    "source" => Kind::Source(Source::default()),
                    "filter" => Kind::Filter(Filter::default()),
                    "iir" => {
                        let wide = |i: usize| -> Vec<f64> {
                            let one = |c: &[u8; 8]| f64::from_ne_bytes(*c);
                            bytes_of(v.get(i))
                                .as_chunks::<8>()
                                .0
                                .iter()
                                .map(one)
                                .collect()
                        };
                        Kind::Iir(Iir::new(&wide(3), &wide(4)))
                    }
                    "delay" => Kind::Delay(Delay::new(n(3).clamp(0.0, 180.0), rate)),
                    "pan" => Kind::Pan,
                    "panner" => Kind::Panner(Panner::default()),
                    "compressor" => Kind::Compressor(Compressor::default()),
                    "shaper" => Kind::Shaper(None),
                    "convolver" => Kind::Convolver(None),
                    "splitter" => Kind::Splitter(u(3)),
                    "merger" => Kind::Merger(u(3)),
                    "analyser" => Kind::Analyser(Analyser::default()),
                    "script" => Kind::Script(Script::new(u(3), u(4).min(32), u(5).min(32))),
                    // A track plays here, or what comes here is a track (5.1).
                    "ear" => match tracks::track(u(3) as u64) {
                        Some(t) => Kind::Ear(t.pipe.listen(), t.on.clone()),
                        None => return Ok(Vec::new()),
                    },
                    "mouth" => {
                        let (id, pipe) = tracks::made();
                        if !g.add(node, Kind::Mouth(pipe, 0.0)) {
                            return no("NotSupportedError", "There are too many nodes");
                        }
                        return Ok(vec![(id as f64).into()]);
                    }
                    _ => return no("NotSupportedError", "There is no such node"),
                };
                if !g.add(node, kind) {
                    return no("NotSupportedError", "There are too many nodes");
                }
            }
            "gone" => g.let_go(node),
            "link" if on(5) => g.connect_param(node, u(2), u(3) as u32, u(4)),
            "link" => g.connect(node, u(2), u(3) as u32, u(4)),
            "cut" => {
                let to = some(3).map(|n| n as u32);
                let end = some(4).map(|i| (on(5), i as usize));
                g.disconnect(node, some(2).map(|n| n as usize), to, end);
            }
            "mixing" => {
                if let Some(x) = g.node(node) {
                    x.channels = u(2).clamp(1, MOST_CHANNELS);
                    x.mode = match text(3) {
                        "max" => Mode::Max,
                        "clamped-max" => Mode::Clamped,
                        _ => Mode::Explicit,
                    };
                    x.discrete = text(4) == "discrete";
                }
            }
            "start" | "stop" => {
                let at = n(2).max(now);
                let Some(x) = g.node(node) else {
                    return Ok(Vec::new());
                };
                let when = match &mut x.kind {
                    Kind::Oscillator(o) => &mut o.when,
                    Kind::Constant(w) => w,
                    Kind::Source(s) => {
                        if what == "start" {
                            (s.offset, s.length) = (n(3), some(4));
                        }
                        &mut s.when
                    }
                    _ => return Ok(Vec::new()),
                };
                match what {
                    "start" => when.start = Some(at),
                    _ => when.stop = Some(at),
                }
            }
            "put" => {
                let Some(x) = g.node(node) else {
                    return Ok(Vec::new());
                };
                match (&mut x.kind, text(2)) {
                    (Kind::Oscillator(o), "wave") => {
                        if let Some(w) = Wave::named(text(3)) {
                            o.wave = w;
                        }
                    }
                    (Kind::Oscillator(o), "parts") => {
                        let (a, b) = (floats(bytes_of(v.get(3))), floats(bytes_of(v.get(4))));
                        o.wave = Arc::new(Wave::new(&a, &b, on(5)));
                    }
                    (Kind::Source(s), "sound") => s.sound = sound(3),
                    (Kind::Source(s), "loop") => {
                        (s.looped, s.from, s.to) = (on(3), n(4), n(5));
                    }
                    (Kind::Filter(f), "type") => {
                        f.how = FILTERS.iter().position(|k| *k == text(3)).unwrap_or(0);
                    }
                    (Kind::Shaper(c), "curve") => {
                        let l = floats(bytes_of(v.get(3)));
                        *c = (!l.is_empty()).then(|| Arc::new(l));
                    }
                    (Kind::Convolver(c), "answer") => *c = answer,
                    (Kind::Panner(p), "model") => {
                        p.model = match text(3) {
                            "linear" => 0,
                            "exponential" => 2,
                            _ => 1,
                        };
                        let f = |i: usize| n(i) as f32;
                        (p.reference, p.far, p.rolloff) = (f(4), f(5), f(6));
                        p.cone = (f(7), f(8), f(9));
                    }
                    _ => {}
                }
            }
            "value" | "set" | "change" | "cancel" | "hold" => {
                let Some(p) = g.node(node).and_then(|x| x.params.get_mut(u(2))) else {
                    return Ok(Vec::new());
                };
                let (x, at) = (n(3) as f32, n(4));
                match what {
                    "set" => p.set(x, now),
                    "cancel" => p.cancel(n(3)),
                    "hold" => p.hold(n(3).max(now)),
                    "change" => {
                        let how = match text(5) {
                            "set" => Change::Set(x),
                            "linear" => Change::Linear(x),
                            "exponential" => Change::Exponential(x),
                            "target" => Change::Target(x, n(6)),
                            _ => Change::Curve(floats(bytes_of(v.get(7))), n(6)),
                        };
                        let long = match &how {
                            Change::Curve(_, d) => *d,
                            _ => 0.0,
                        };
                        if p.overlaps(at.max(now), long) && (long > 0.0 || p.in_curve(at.max(now)))
                        {
                            return no("NotSupportedError", "Another change is in the way");
                        }
                        p.add(at, how, now);
                    }
                    _ => {}
                }
                return Ok(vec![f64::from(p.now()).into()]);
            }
            "coarse" => {
                if let Some(p) = g.node(node).and_then(|x| x.params.get_mut(u(2))) {
                    p.coarse = on(3);
                }
            }
            "moments" | "spectrum" | "reduction" | "answers" => {
                let done = g.done;
                let Some(x) = g.node(node) else {
                    return Ok(Vec::new());
                };
                let params = &x.params;
                return Ok(vec![match &mut x.kind {
                    Kind::Analyser(a) if what == "moments" => Datum::Bytes(bytes(&a.moments(u(2)))),
                    Kind::Analyser(a) => Datum::Bytes(bytes(&a.spectrum(u(2), n(3) as f32, done))),
                    Kind::Compressor(c) => f64::from(c.reduction).into(),
                    Kind::Filter(f) => {
                        let one = |v: &f32| f.answers(params, rate, *v);
                        let all: Vec<_> = floats(bytes_of(v.get(2))).iter().map(one).collect();
                        let (a, b): (Vec<f32>, Vec<f32>) = all.into_iter().unzip();
                        Datum::Bytes(bytes(&[a, b].concat()))
                    }
                    Kind::Iir(f) => {
                        let turn = |v: f32| 2.0 * std::f64::consts::PI * f64::from(v / rate);
                        let one = |v: &f32| response(&f.b, &f.a, turn(*v));
                        let all: Vec<_> = floats(bytes_of(v.get(2))).iter().map(one).collect();
                        let (a, b): (Vec<f32>, Vec<f32>) = all.into_iter().unzip();
                        Datum::Bytes(bytes(&[a, b].concat()))
                    }
                    _ => Datum::None,
                }]);
            }
            // What a ScriptProcessorNode's script made.
            "made" => {
                if let Some(Kind::Script(k)) = g.node(node).map(|x| &mut x.kind) {
                    let all = floats(bytes_of(v.get(2)));
                    let size = k.size;
                    k.give(all.chunks_exact(size).map(<[f32]>::to_vec).collect());
                }
            }
            _ => {}
        }
        Ok(Vec::new())
    }

    fn open(
        &mut self,
        id: u64,
        rate: f32,
        channels: usize,
        length: Option<u64>,
        home: &Address,
    ) -> Answer {
        if self.0.len() >= MOST_TUNES && length.is_none() {
            return no("NotSupportedError", "There are too many audio contexts");
        }
        let rate = if rate > 0.0 {
            rate.clamp(3000.0, 768_000.0)
        } else {
            48000.0
        };
        let channels = channels.clamp(1, MOST_CHANNELS);
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                graph: Graph::new(rate, channels),
                runs: false,
                over: false,
            }),
            news: Condvar::new(),
            heard: AtomicU64::new(0),
            speaks: AtomicBool::new(false),
            said: Mutex::new(None),
        });
        if length.is_none() {
            let (s, home) = (shared.clone(), home.clone());
            let play = move || play(&s, id, rate, &home);
            let made = std::thread::Builder::new().name("sound".into()).spawn(play);
            if made.is_err() {
                return no("NotSupportedError", "There are too many threads");
            }
        }
        let tune = Tune {
            shared,
            sounds: HashMap::new(),
            length,
            channels,
        };
        self.0.insert(id, tune);
        Ok(vec![f64::from(rate).into()])
    }
}

/// Tell the page what happened in the graph.
fn tell(g: &mut Graph, id: u64, home: &Address) {
    if !g.ended.is_empty() {
        let l = g.ended.drain(..).map(|n| f64::from(n).into()).collect();
        home.tell(id, "ended", l);
    }
    for (node, at, taken) in g.scripts.drain(..) {
        let when = at as f64 / f64::from(g.rate);
        let sound = Datum::Bytes(bytes(&taken.concat()));
        home.tell(
            id,
            "script",
            vec![f64::from(node).into(), when.into(), sound],
        );
    }
}

/// The thread of one context: works out what is heard soon.
fn play(shared: &Arc<Shared>, id: u64, rate: f32, home: &Address) {
    let far = shared.clone();
    let player = line::listen(Arc::new(move |n| match n {
        News::Heard { moments, .. } => {
            far.heard.store(moments.to_bits(), Ordering::Release);
            far.speaks.store(true, Ordering::Release);
            *lock(&far.said) = Some(Instant::now());
            // Under the lock, so that nobody misses it.
            drop(lock(&far.state));
            far.news.notify_all();
        }
        News::Gone {} | News::Failed { .. } => far.speaks.store(false, Ordering::Release),
        _ => {}
    }));
    let start = || {
        line::order(&Order::Live {
            player,
            rate: rate as u32,
        })
    };
    let mut open = false;
    let mut given = 0u64;
    // How far a loudspeaker would be that says nothing.
    let mut clock: Option<(Instant, u64)> = None;
    // Where the last piece ended in the room's own sound.
    let mut place = voices::Place::default();
    let mut s = lock(&shared.state);
    loop {
        if s.over {
            break;
        }
        if !s.runs {
            (clock, place) = (None, voices::Place::default());
            s = shared.news.wait(s).unwrap_or_else(|e| e.into_inner());
            continue;
        }
        if !open {
            drop(s);
            start();
            open = true;
            s = lock(&shared.state);
            continue;
        }
        let (since, from) = *clock.get_or_insert((Instant::now(), given));
        let heard = if shared.speaks.load(Ordering::Acquire) {
            f64::from_bits(shared.heard.load(Ordering::Acquire))
        } else {
            from as f64 + since.elapsed().as_secs_f64() * f64::from(rate)
        };
        let waits = (given as f64 - heard).max(0.0) / f64::from(rate);
        if waits >= AHEAD {
            let wait = Duration::from_secs_f64((waits - AHEAD + 0.002).min(0.02));
            s = shared
                .news
                .wait_timeout(s, wait)
                .unwrap_or_else(|e| e.into_inner())
                .0;
            continue;
        }
        let mut out = Vec::with_capacity(PIECE * 8);
        for _ in 0..PIECE / BLOCK {
            let b = s.graph.work().mixed(2, false);
            for i in 0..BLOCK {
                for c in &b.0 {
                    let v = if c[i].is_finite() {
                        c[i].clamp(-1.0, 1.0)
                    } else {
                        0.0
                    };
                    out.extend(v.to_ne_bytes());
                }
            }
        }
        tell(&mut s.graph, id, home);
        drop(s);
        let one = |c: &[u8; 4]| f32::from_ne_bytes(*c);
        let both: Vec<[f32; 2]> = {
            let v = out.as_chunks::<4>().0;
            v.as_chunks::<2>()
                .0
                .iter()
                .map(|m| [one(&m[0]), one(&m[1])])
                .collect()
        };
        // It went on since it said how far it is.
        let since = lock(&shared.said).map_or(0.0, |t| t.elapsed().as_secs_f64());
        let waits = match shared.speaks.load(Ordering::Acquire) {
            true => (waits - since.min(0.05)).max(0.0),
            false => waits,
        };
        voices::plays(&mut place, waits, rate, &both);
        given += PIECE as u64;
        line::order(&Order::Pour {
            player,
            sound: Bytes(out),
        });
        s = lock(&shared.state);
    }
    drop(s);
    line::close(player);
}

impl Tune {
    /// Work out all of an `OfflineAudioContext`, as fast as it goes.
    fn render(&self, id: u64, home: Address) {
        let (shared, channels) = (self.shared.clone(), self.channels);
        let length = self.length.unwrap_or(0).min(MOST_MOMENTS / channels as u64);
        let work = move || {
            let mut all: Vec<Vec<f32>> = vec![Vec::with_capacity(length as usize); channels];
            let mut done = 0;
            while done < length {
                let mut s = lock(&shared.state);
                if s.over {
                    return;
                }
                let b = s.graph.work();
                s.graph.scripts.clear();
                tell(&mut s.graph, id, &home);
                drop(s);
                all.iter_mut().zip(&b.0).for_each(|(a, b)| a.extend(b));
                done += BLOCK as u64;
            }
            all.iter_mut().for_each(|a| a.truncate(length as usize));
            home.tell(id, "rendered", vec![Datum::Bytes(bytes(&all.concat()))]);
        };
        let _ = std::thread::Builder::new().name("sound".into()).spawn(work);
    }
}

/// `decodeAudioData`: tells the page the rate, the number of channels and
/// the sound; or why not.
fn unpack(id: u64, file: Vec<u8>, rate: f32, home: Address) {
    let work = move || {
        let said = match unpacked(&file) {
            Ok(s) => {
                let s = Arc::new(s).at_rate(rate);
                let sound = Datum::Bytes(bytes(&s.channels.concat()));
                vec![
                    f64::from(s.rate).into(),
                    (s.channels.len() as f64).into(),
                    sound,
                ]
            }
            Err(why) => vec![why.into()],
        };
        home.tell(id, "unpacked", said);
    };
    let _ = std::thread::Builder::new()
        .name("unpack".into())
        .spawn(work);
}

fn unpacked(file: &[u8]) -> Result<Sound, String> {
    let bad = |_| "The sound can't be read".to_string();
    let data = Data::whole(file);
    let mut film = coggg_media::open(&data).map_err(bad)?;
    while !film.is_done() {
        film.look(&data).map_err(bad)?;
    }
    let track = film.tracks.iter().position(|t| !t.is_video());
    let track = track.ok_or("There is no sound in the file")?;
    let mut at = film.seek(&data, 0, &[track]).map_err(bad)?;
    let mut packets = Vec::new();
    while let Some(p) = film.next(&data, &mut at, track).map_err(bad)? {
        packets.push(Packed {
            pts: p.sample.pts,
            dts: p.sample.dts,
            length: p.sample.length,
            key: p.sample.key,
            bytes: Bytes(p.bytes),
        });
    }
    let long = film.duration(&data).filter(|d| *d > 0.0);
    let t = &film.tracks[track];
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let ask = line::listen(Arc::new(move |n| {
        let _ = lock(&tx).send(n);
    }));
    let said = (|| {
        let mut packets = packets.into_iter().peekable();
        let mut first = Some(WireTrack::from(t));
        while packets.peek().is_some() || first.is_some() {
            // A few megabytes at a time.
            let mut some = Vec::new();
            let mut size = 0;
            while let Some(p) = packets.next_if(|_| size < 4 << 20) {
                size += p.bytes.0.len();
                some.push(p);
            }
            line::order(&Order::Unpack {
                ask,
                track: first.take(),
                packets: some,
                last: packets.peek().is_none(),
            });
        }
        let mut all: Vec<f32> = Vec::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(60)) {
                Ok(News::Unpacked {
                    sound,
                    rate,
                    channels,
                    last,
                    ..
                }) => {
                    all.extend(floats(&sound.0));
                    if last {
                        let n = channels.max(1) as usize;
                        // The last packet may go on after the end.
                        let end =
                            long.map_or(usize::MAX, |s| (s * f64::from(rate)).round() as usize);
                        let one =
                            |c: usize| all.iter().skip(c).step_by(n).take(end).copied().collect();
                        return Ok(Sound {
                            rate: rate as f32,
                            channels: (0..n).map(one).collect(),
                        });
                    }
                }
                Ok(News::Failed { why, .. }) => return Err(why),
                Ok(News::Gone {}) | Err(_) => return Err(line::why_not().to_string()),
                Ok(_) => {}
            }
        }
    })();
    line::close(ask);
    said
}
