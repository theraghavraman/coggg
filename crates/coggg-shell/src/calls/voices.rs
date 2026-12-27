//! What is said and heard in a page's process: the microphone's sound is
//! cleaned and put into pipes; what goes to others is packed twenty
//! thousandths of a second at a time, and what comes is unpacked in time.

use super::{line, MicNews};
use coggg_browser::calls::CallOrder;
use coggg_browser::wire::Bytes;
use coggg_media::voice::clean::{Chain, Wants};
use coggg_media::voice::jitter::{How, Jitter, Stats};
use coggg_media::voice::pack::{Packer, TWENTY};
use coggg_media::voice::pipe::{Ear, Moment, Pipe};
use coggg_media::voice::{Reblock, RATE, TEN};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// The room's own sound that is kept to be taken out of the microphone's.
const KEPT: usize = RATE;
/// So much earlier than it is thought to be heard it is looked for: the
/// microphone never hears it before.
const EARLY: i64 = (RATE / 100) as i64;
/// How far a clock may run off before it is set again.
const OFF: i64 = (RATE / 200) as i64;

/// Sound that scripts may pass around: `MediaStreamTrack`.
pub struct Track {
    pub pipe: Arc<Pipe>,
    /// `enabled`: otherwise it is silence.
    pub on: Arc<AtomicBool>,
    /// How loud it is (bits of a float), for `getStats`.
    pub loud: Arc<AtomicU32>,
    pub from: From,
}

#[derive(Clone, Debug, PartialEq)]
pub enum From {
    Microphone(Wants),
    /// Another side of a call: its number and which of its voices.
    Far(u64, String),
    /// Made by a graph (`MediaStreamAudioDestinationNode`).
    Graph,
}

/// Somebody who wants to hear of the microphone: `true` once it is heard,
/// `false` when it is gone, and why.
pub type OnMicrophone = Arc<dyn Fn(bool, &str) + Send + Sync>;

/// Those with the same wishes share one.
struct Mine {
    wants: Wants,
    chain: Chain,
    pipe: Arc<Pipe>,
    loud: Arc<AtomicU32>,
}

#[derive(Default)]
struct Microphone {
    mine: Vec<Mine>,
    /// Tracks of it, by their numbers.
    tracks: HashMap<u64, OnMicrophone>,
    open: bool,
    heard: bool,
    rest: Reblock,
    /// Where in the room's own sound it is.
    place: Place,
}

/// The sum of what the room's loudspeakers play, by the time it is heard.
#[derive(Default)]
struct Own {
    values: VecDeque<f32>,
    /// The number of the first one.
    first: i64,
}

impl Own {
    fn add(&mut self, at: i64, v: impl Iterator<Item = f32>) {
        if self.values.is_empty() {
            self.first = at;
        }
        for (i, v) in v.enumerate() {
            let i = at + i as i64 - self.first;
            if i < 0 {
                continue;
            }
            let i = i as usize;
            if i > self.values.len() + KEPT {
                // Long after everything there is.
                self.values.clear();
                self.first = at + (i as i64 - (at - self.first));
                self.values.push_back(v);
                continue;
            }
            while self.values.len() <= i {
                self.values.push_back(0.0);
            }
            self.values[i] += v;
        }
        while self.values.len() > 2 * KEPT {
            self.values.pop_front();
            self.first += 1;
        }
    }

    fn at(&self, i: i64) -> f32 {
        let i = usize::try_from(i - self.first).ok();
        i.and_then(|i| self.values.get(i)).copied().unwrap_or(0.0)
    }
}

/// A voice that goes to somebody. Scripts have a name of their own for it,
/// since they may have it before both sides agreed on one.
struct Sender {
    line: Arc<line::Line>,
    mid: String,
    how: How,
    kind: u8,
    track: Option<(Ear, Arc<Pipe>, Arc<AtomicBool>)>,
    packer: Packer,
    buf: Vec<f32>,
    time: u32,
    first: bool,
    /// It was hushed with a gentle end, and isn't heard now.
    quiet: bool,
    energy: f64,
    seconds: f64,
}

/// `RTCRtpReceiver.getSynchronizationSources`: who, when, how quiet.
type Spoke = (u32, i64, u8);

struct Receiver {
    /// What packets call it; nothing before both sides agreed.
    mid: String,
    jitter: Jitter,
    pipe: Arc<Pipe>,
    loud: Arc<AtomicU32>,
    kinds: Vec<(u8, How)>,
    last: Option<Spoke>,
}

#[derive(Default)]
struct Studio {
    microphone: Microphone,
    senders: HashMap<(u64, String), Sender>,
    receivers: HashMap<(u64, String), Receiver>,
    runs: bool,
}

static STUDIO: Mutex<Option<Studio>> = Mutex::new(None);
static OWN: Mutex<Option<Own>> = Mutex::new(None);
static NEWS: Condvar = Condvar::new();

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn since() -> Instant {
    static BEGUN: OnceLock<Instant> = OnceLock::new();
    *BEGUN.get_or_init(Instant::now)
}

/// The number of the moment that is now.
fn now() -> i64 {
    (since().elapsed().as_secs_f64() * RATE as f64) as i64
}

fn loudness(v: &[f32]) -> f32 {
    v.iter().fold(0.0f32, |m, v| m.max(v.abs())).min(1.0)
}

/// How quiet, as packets say it: 0 is the loudest, 127 silence.
fn quietness(v: &[f32]) -> u8 {
    let e = v.iter().map(|v| v * v).sum::<f32>() / v.len().max(1) as f32;
    (-10.0 * e.max(1e-13).log10()).clamp(0.0, 127.0) as u8
}

// ---------------------------------------------------------- the microphone

/// A new track of the microphone, with the number `id`.
pub fn microphone(id: u64, wants: Wants, tell: OnMicrophone) -> Track {
    let mut guard = lock(&STUDIO);
    let s = guard.get_or_insert_with(Default::default);
    let m = &mut s.microphone;
    let i = m.mine.iter().position(|x| x.wants == wants);
    let i = i.unwrap_or_else(|| {
        m.mine.push(Mine {
            wants,
            chain: Chain::new(wants),
            pipe: Arc::default(),
            loud: Arc::default(),
        });
        m.mine.len() - 1
    });
    let track = Track {
        pipe: m.mine[i].pipe.clone(),
        on: Arc::new(AtomicBool::new(true)),
        loud: m.mine[i].loud.clone(),
        from: From::Microphone(wants),
    };
    let heard = m.heard;
    m.tracks.insert(id, tell.clone());
    let open = std::mem::replace(&mut m.open, true);
    // What follows may come back here.
    drop(guard);
    if !open {
        line::microphone(true);
    } else if heard {
        tell(true, "");
    }
    track
}

/// Whether a page here hears the microphone.
pub fn has_microphone() -> bool {
    lock(&STUDIO).as_ref().is_some_and(|s| s.microphone.open)
}

/// Another track of the microphone that is open.
pub fn microphone_copy(id: u64, tell: OnMicrophone) {
    if let Some(s) = lock(&STUDIO).as_mut() {
        s.microphone.tracks.insert(id, tell);
    }
}

/// A track of it isn't needed any more. After the last one it is closed.
pub fn microphone_done(id: u64) {
    let close = {
        let mut s = lock(&STUDIO);
        let Some(s) = s.as_mut() else { return };
        let m = &mut s.microphone;
        let last = m.tracks.remove(&id).is_some() && m.tracks.is_empty() && m.open;
        if last {
            *m = Microphone::default();
        }
        last
    };
    if close {
        line::microphone(false);
    }
}

/// `coggg --microphone` says something.
pub fn microphone_news(n: MicNews) {
    match n {
        MicNews::Hello { .. } | MicNews::Silent {} => {}
        MicNews::Failed { why } => microphone_over(&why),
        MicNews::Gone {} => microphone_over("the microphone is gone"),
        MicNews::Heard { sound } => {
            let one = |c: &[u8; 4]| f32::from_ne_bytes(*c);
            let v: Vec<f32> = sound.0.as_chunks().0.iter().map(one).collect();
            heard(&v);
        }
    }
}

fn microphone_over(why: &str) {
    let all: Vec<OnMicrophone> = {
        let mut s = lock(&STUDIO);
        let Some(s) = s.as_mut() else { return };
        for m in &s.microphone.mine {
            m.pipe.finish();
        }
        let m = std::mem::take(&mut s.microphone);
        m.tracks.into_values().collect()
    };
    all.iter().for_each(|f| f(false, why));
}

fn heard(v: &[f32]) {
    let mut first = Vec::new();
    {
        let mut s = lock(&STUDIO);
        let Some(s) = s.as_mut().filter(|s| s.microphone.open) else {
            return;
        };
        let m = &mut s.microphone;
        if !m.heard {
            m.heard = true;
            first.extend(m.tracks.values().cloned());
        }
        m.rest.put(v);
        // The last of these is of now, as far as can be known.
        let end = m.place.next(now() - v.len() as i64, v.len() as i64) + v.len() as i64;
        let mut next = end - m.rest.len() as i64;
        while let Some(near) = m.rest.take::<TEN>() {
            let at = next;
            next += TEN as i64;
            let far: Vec<f32> = match lock(&OWN).as_ref() {
                Some(o) => (0..TEN as i64).map(|i| o.at(at + i + EARLY)).collect(),
                None => vec![0.0; TEN],
            };
            for x in &mut m.mine {
                let mut near = near;
                x.chain.work(&mut near, &far);
                x.loud.store(loudness(&near).to_bits(), Ordering::Relaxed);
                x.pipe.put(near.iter().map(|v| [*v; 2]));
            }
        }
    }
    first.iter().for_each(|f| f(true, ""));
}

/// Where in the room's own sound something is that comes piece by piece: what
/// a player gives, or what the microphone heard. When a piece is heard is
/// only known roughly, a little different each time, and it must not be put a
/// little too early or late: that would be another echo each time. So the
/// pieces follow each other without a gap, from a place that is right for
/// most of them.
#[derive(Default)]
pub struct Place {
    /// Moments so far, and when the first of them was.
    given: i64,
    begin: Option<i64>,
    /// What the last pieces would have said of that.
    said: VecDeque<i64>,
}

/// So many pieces are asked: about a second.
const ASKED: usize = 64;

impl Place {
    /// Where the next piece of `n` moments goes, which is of about `due`.
    fn next(&mut self, due: i64, n: i64) -> i64 {
        self.said.push_back(due - self.given);
        if self.said.len() > ASKED {
            self.said.pop_front();
        }
        let mut l: Vec<i64> = self.said.iter().copied().collect();
        l.sort_unstable();
        // It stays where it is as long as some of them say so.
        let few = l.len() / 7;
        let said = l[few] - OFF..=l[l.len() - 1 - few] + OFF;
        let begin = match self.begin {
            Some(b) if said.contains(&b) => b,
            _ => l[l.len() / 2],
        };
        self.begin = Some(begin);
        let at = begin + self.given;
        self.given += n;
        at
    }
}

/// The room plays this: `when` is how long until the first moment is heard.
pub fn plays(place: &mut Place, when: f64, rate: f32, both: &[Moment]) {
    let step = f64::from(rate) / RATE as f64;
    let n = (both.len() as f64 / step).round() as usize;
    let due = now() + (when * RATE as f64) as i64;
    let from = place.next(due, n as i64);
    // Only while somebody could hear it.
    if !lock(&STUDIO).as_ref().is_some_and(|s| s.microphone.open) {
        return;
    }
    let mono = |m: &Moment| (m[0] + m[1]) / 2.0;
    let mut o = lock(&OWN);
    let o = o.get_or_insert_with(Default::default);
    if n == both.len() {
        o.add(from, both.iter().map(mono));
    } else {
        o.add(
            from,
            (0..n).map(|i| {
                let x = i as f64 * step;
                let a = both.get(x as usize).map_or(0.0, mono);
                let b = both.get(x as usize + 1).map_or(a, mono);
                a + (b - a) * x.fract() as f32
            }),
        );
    }
}

// --------------------------------------------------------------- the others

/// A voice from somebody may come: a track of it.
pub fn expect(call: u64, name: &str) -> Track {
    let mut s = lock(&STUDIO);
    let s = s.get_or_insert_with(Default::default);
    let r = s
        .receivers
        .entry((call, name.to_string()))
        .or_insert_with(|| Receiver {
            mid: String::new(),
            jitter: Jitter::new(),
            pipe: Arc::default(),
            loud: Arc::default(),
            kinds: Vec::new(),
            last: None,
        });
    Track {
        pipe: r.pipe.clone(),
        on: Arc::new(AtomicBool::new(true)),
        loud: r.loud.clone(),
        from: From::Far(call, name.to_string()),
    }
}

/// Both sides agreed on it: what packets call it, and what may be in them.
pub fn bind(call: u64, name: &str, mid: &str, kinds: Vec<(u8, How)>) {
    let mut s = lock(&STUDIO);
    let Some(s) = s.as_mut() else { return };
    if let Some(r) = s.receivers.get_mut(&(call, name.to_string())) {
        r.mid = mid.to_string();
        r.kinds = kinds;
        run(s);
    }
}

/// A piece of it came.
#[allow(clippy::too_many_arguments)]
pub fn came(
    call: u64,
    mid: &str,
    kind: u8,
    number: i64,
    time: i64,
    from: u32,
    level: u8,
    b: Vec<u8>,
) {
    let mut s = lock(&STUDIO);
    let r = s
        .as_mut()
        .and_then(|s| {
            s.receivers
                .iter_mut()
                .find(|(k, r)| k.0 == call && r.mid == mid)
        })
        .map(|r| r.1);
    let Some(r) = r else { return };
    let Some(how) = r.kinds.iter().find(|k| k.0 == kind).map(|k| k.1) else {
        return;
    };
    let now = since().elapsed().as_secs_f64() * 1000.0;
    // Somebody else speaks there now.
    if r.last.is_some_and(|l| l.0 != from) {
        let old = r.jitter.stats;
        r.jitter = Jitter::new();
        r.jitter.stats = old;
    }
    r.last = Some((from, time, level));
    r.jitter.put(how, number, time, b, now);
}

/// What `getStats` says of a voice from somebody, and who spoke last.
pub fn received(call: u64, name: &str) -> Option<(Stats, Option<Spoke>)> {
    let s = lock(&STUDIO);
    let r = s.as_ref()?.receivers.get(&(call, name.to_string()))?;
    Some((r.jitter.stats, r.last))
}

pub fn sent(call: u64, name: &str) -> Option<(f64, f64)> {
    let s = lock(&STUDIO);
    let r = s.as_ref()?.senders.get(&(call, name.to_string()))?;
    Some((r.energy, r.seconds))
}

/// Send `track` (or nothing) as `mid` from now on.
#[allow(clippy::too_many_arguments)]
pub fn send(
    call: u64,
    line: &Arc<line::Line>,
    name: &str,
    mid: &str,
    kind: u8,
    how: How,
    track: Option<&Track>,
) {
    let mut s = lock(&STUDIO);
    let s = s.get_or_insert_with(Default::default);
    let x = s
        .senders
        .entry((call, name.to_string()))
        .or_insert_with(|| Sender {
            line: line.clone(),
            mid: mid.to_string(),
            how,
            kind,
            track: None,
            packer: Packer::default(),
            buf: Vec::new(),
            time: now() as u32,
            first: true,
            quiet: false,
            energy: 0.0,
            seconds: 0.0,
        });
    x.mid = mid.to_string();
    let same = match (&x.track, track) {
        (Some((_, p, on)), Some(t)) => Arc::ptr_eq(p, &t.pipe) && Arc::ptr_eq(on, &t.on),
        (None, None) => true,
        _ => false,
    };
    if same && (x.kind, x.how) == (kind, how) {
        return;
    }
    (x.kind, x.how) = (kind, how);
    x.track = track.map(|t| (t.pipe.listen(), t.pipe.clone(), t.on.clone()));
    x.first = true;
    x.buf.clear();
    run(s);
}

/// A call, or one of its voices, is over.
pub fn hush(call: u64, name: Option<&str>) {
    let mut s = lock(&STUDIO);
    let Some(s) = s.as_mut() else { return };
    let its = |k: &(u64, String)| k.0 == call && name.is_none_or(|n| n == k.1);
    s.senders.retain(|k, _| !its(k));
    s.receivers.retain(|k, r| {
        if its(k) {
            r.pipe.finish();
        }
        !its(k)
    });
}

fn run(s: &mut Studio) {
    if !s.runs {
        let t = std::thread::Builder::new().name("voices".into());
        s.runs = t.spawn(work).is_ok();
    } else {
        NEWS.notify_all();
    }
}

fn work() {
    let mut next = Instant::now();
    let step = Duration::from_millis(10);
    loop {
        let mut orders = Vec::new();
        {
            let mut g = lock(&STUDIO);
            loop {
                match g.as_ref() {
                    Some(s)
                        if s.senders.values().all(|x| x.track.is_none())
                            && s.receivers.values().all(|r| r.mid.is_empty()) =>
                    {
                        g = NEWS.wait(g).unwrap_or_else(|e| e.into_inner());
                        next = Instant::now();
                    }
                    Some(_) => break,
                    None => return,
                }
            }
            let Some(s) = g.as_mut() else { return };
            for r in s.receivers.values_mut().filter(|r| !r.mid.is_empty()) {
                let v = r.jitter.take();
                r.loud.store(loudness(&v).to_bits(), Ordering::Relaxed);
                r.pipe.put(v.iter().map(|v| [*v; 2]));
            }
            for x in s.senders.values_mut() {
                if let Some(o) = x.ten() {
                    orders.push((x.line.clone(), o));
                }
            }
        }
        for (line, o) in orders {
            line.order(o);
        }
        next += step;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else if now - next > step * 20 {
            // The computer slept.
            next = now;
        }
    }
}

impl Sender {
    /// Another ten thousandths of a second.
    fn ten(&mut self) -> Option<CallOrder> {
        self.time = self.time.wrapping_add(TEN as u32);
        let (ear, _, on) = self.track.as_mut()?;
        let mut v = [[0.0; 2]; TEN];
        ear.take(&mut v, RATE as f32);
        let on = on.load(Ordering::Relaxed);
        for (i, m) in v.iter().enumerate() {
            // Not from one moment to the next, which clicks.
            let up = i as f32 / TEN as f32;
            let gain = match (on, self.quiet) {
                (true, false) => 1.0,
                (true, true) => up,
                (false, false) => 1.0 - up,
                (false, true) => 0.0,
            };
            self.buf.push((m[0] + m[1]) / 2.0 * gain);
        }
        self.quiet = !on;
        if self.buf.len() < TWENTY {
            return None;
        }
        let v = std::mem::take(&mut self.buf);
        self.energy += v.iter().map(|v| f64::from(v * v)).sum::<f64>() / RATE as f64;
        self.seconds += TWENTY as f64 / RATE as f64;
        let level = quietness(&v);
        let bytes = self.packer.pack(self.how, &v)?;
        let time = match self.how {
            How::Opus => self.time,
            _ => self.time / 6,
        };
        Some(CallOrder::Say {
            mid: self.mid.clone(),
            kind: self.kind,
            time,
            first: std::mem::take(&mut self.first),
            level,
            bytes: Bytes(bytes),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_that_come_a_little_early_or_late_follow_each_other() {
        let mut p = Place::default();
        // 480 at a time, up to 15 thousandths of a second late or early, and
        // rarely in between.
        let late = |i: i64| (i * 7919) % 1440 - 720;
        let mut at: Vec<i64> = (0..400)
            .map(|i| p.next(5000 + i * 480 + late(i), 480))
            .collect();
        assert!(at[40..].windows(2).all(|w| w[1] - w[0] == 480));
        assert!((at[399] - 5000 - 399 * 480).abs() < 1000, "{}", at[399]);
        // It stood still for a second: soon the rest is where it belongs.
        at = (400..600)
            .map(|i| p.next(53_000 + i * 480 + late(i), 480))
            .collect();
        assert!((at[199] - 53_000 - 599 * 480).abs() < 1000, "{}", at[199]);
        let jumps = at.windows(2).filter(|w| w[1] - w[0] != 480).count();
        assert!(jumps <= 3, "{jumps}");
    }

    #[test]
    fn the_rooms_own_sound_is_added_up_in_its_place() {
        let mut o = Own::default();
        o.add(1000, [1.0; 100].into_iter());
        o.add(1050, [2.0; 100].into_iter());
        assert_eq!(
            [999, 1000, 1049, 1050, 1099, 1100, 1149, 1150].map(|i| o.at(i)),
            [0.0, 1.0, 1.0, 3.0, 3.0, 2.0, 2.0, 0.0]
        );
        // Long after, only the new is there; and it doesn't grow forever.
        o.add(10_000_000, [4.0; 10].into_iter());
        assert_eq!(
            [1000, 10_000_000, 10_000_009].map(|i| o.at(i)),
            [0.0, 4.0, 4.0]
        );
        for i in 0..1000 {
            o.add(10_000_010 + i * 480, [1.0; 480].into_iter());
        }
        assert!(o.values.len() <= 2 * KEPT);
        assert_eq!(o.at(10_000_010 + 999 * 480), 1.0);
    }
}
