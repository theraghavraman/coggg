//! One loudspeaker for all sounds of the process, where the system's own is
//! opened once (Linux, Windows): CoGgg mixes the sounds itself, at 48 kHz in
//! two channels, and knows from the loudspeaker's clock how much of each
//! was heard. It is opened before the sandbox closes, which may let no new
//! connection to the sound system be made afterwards.

use super::Speaker;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

/// What the loudspeaker plays: everything is mixed to this.
pub const RATE: u32 = 48_000;
/// How far ahead of what is heard the mixer stays, in moments.
const AHEAD: u64 = RATE as u64 * 6 / 100;
/// Closer than this it doesn't wait for a sound that comes piece by piece.
const SOON: u64 = RATE as u64 * 25 / 1000;
/// Such a sound got its last piece less than this ago.
const FRESH: Duration = Duration::from_millis(60);
/// Moments in each part the mixer gives.
const STEP: usize = RATE as usize / 100;

/// The system's loudspeaker, opened for two channels at 48 kHz.
pub trait Output: Send + Sync {
    /// Moments that have been heard since it was opened.
    fn heard(&self) -> u64;
    /// Play these after those given before, which follow each other without
    /// a gap: `at` is where they begin.
    fn give(&self, values: &[[f32; 2]], at: u64) -> Result<(), String>;
    /// Play, or rest when there is nothing to play.
    fn play(&self, on: bool);
}

pub struct Mixer {
    out: Box<dyn Output>,
    voices: Mutex<Vec<Weak<Mutex<Voice>>>>,
    started: OnceLock<()>,
    /// Moments the loudspeaker was given before the first sound.
    before: u64,
}

#[derive(Default)]
struct Voice {
    /// Values for the loudspeaker: two channels at 48 kHz.
    values: VecDeque<[f32; 2]>,
    /// Moments of the sound itself that each of them stands for.
    each: f64,
    paused: bool,
    volume: f32,
    speed: f32,
    /// When it last got more.
    fed: Option<Instant>,
    /// Where the next value is taken, between the first two.
    at: f32,
    /// Moments of the sound given, and taken by the mixer.
    given: f64,
    taken: f64,
    /// When the mixer had given what moment of the loudspeaker, how much of
    /// this sound had been taken.
    log: VecDeque<(u64, f64)>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Mixer {
    pub fn new(out: Box<dyn Output>, before: u64) -> Mixer {
        Mixer {
            out,
            before,
            voices: Mutex::new(Vec::new()),
            started: OnceLock::new(),
        }
    }

    /// A loudspeaker of its own for a sound of `rate` and `channels`.
    pub fn speaker(&'static self, rate: u32, channels: u16) -> Box<dyn Speaker> {
        self.started.get_or_init(|| {
            let _ = std::thread::Builder::new()
                .name("loudspeaker".into())
                .spawn(move || self.run());
        });
        let rate = rate.max(1);
        let voice = Arc::new(Mutex::new(Voice::new(rate)));
        lock(&self.voices).push(Arc::downgrade(&voice));
        Box::new(Loudspeaker {
            mixer: self,
            voice,
            rate,
            channels: usize::from(channels.max(1)),
            tail: Vec::new(),
            at: 0.0,
        })
    }

    fn run(&self) {
        let mut written = self.before;
        let mut playing = false;
        loop {
            std::thread::sleep(Duration::from_millis(5));
            let voices: Vec<_> = {
                let mut v = lock(&self.voices);
                v.retain(|w| w.strong_count() > 0);
                v.iter().filter_map(Weak::upgrade).collect()
            };
            let active = voices.iter().any(|v| {
                let v = lock(v);
                !v.paused && !v.values.is_empty()
            });
            // Nothing to play, and what was given is heard: the loudspeaker
            // rests.
            let wants = active || (playing && written > self.out.heard());
            if wants != playing {
                playing = wants;
                self.out.play(wants);
            }
            if !playing {
                continue;
            }
            let heard = self.out.heard();
            while active && written < heard + AHEAD {
                // A sound of now (a call, a script's) is only a little ahead
                // itself: silence in place of its next piece would be heard.
                if written > heard + SOON && voices.iter().any(|v| lock(v).is_awaited()) {
                    break;
                }
                let mut mix = vec![[0f32; 2]; STEP];
                for v in &voices {
                    lock(v).mix(&mut mix, written + STEP as u64);
                }
                for m in &mut mix {
                    *m = m.map(|v| v.clamp(-1.0, 1.0));
                }
                if self.out.give(&mix, written).is_err() {
                    break;
                }
                written += STEP as u64;
            }
            // What the voices took before what is heard now isn't needed.
            for v in &voices {
                let mut v = lock(v);
                while v.log.len() > 2 && v.log[1].0 <= heard {
                    v.log.pop_front();
                }
            }
        }
    }
}

impl Voice {
    fn new(rate: u32) -> Voice {
        Voice {
            each: f64::from(rate) / f64::from(RATE),
            paused: true,
            volume: 1.0,
            speed: 1.0,
            ..Default::default()
        }
    }

    /// Its next piece isn't there yet, but will be soon.
    fn is_awaited(&self) -> bool {
        let enough = (STEP as f32 * self.speed.clamp(0.25, 4.0)) as usize + 2;
        !self.paused && self.values.len() < enough && self.fed.is_some_and(|t| t.elapsed() < FRESH)
    }

    /// Add what this voice has for the mixer's next moments, which end at
    /// moment `end` of the loudspeaker.
    fn mix(&mut self, mix: &mut [[f32; 2]], end: u64) {
        if self.paused {
            self.log.push_back((end, self.taken));
            return;
        }
        let (speed, volume) = (self.speed.clamp(0.25, 4.0), self.volume);
        let mut i = 0;
        while i < mix.len() {
            if speed == 1.0 && self.at == 0.0 {
                let Some([l, r]) = self.values.pop_front() else {
                    break;
                };
                mix[i] = [mix[i][0] + l * volume, mix[i][1] + r * volume];
                self.taken += self.each;
            } else {
                // Faster or slower: between two values. The pitch changes.
                let (Some(a), Some(b)) = (self.values.front(), self.values.get(1)) else {
                    break;
                };
                let t = self.at;
                let f = |c: usize| (a[c] + (b[c] - a[c]) * t) * volume;
                mix[i] = [mix[i][0] + f(0), mix[i][1] + f(1)];
                self.at += speed;
                while self.at >= 1.0 && !self.values.is_empty() {
                    self.values.pop_front();
                    self.taken += self.each;
                    self.at -= 1.0;
                }
            }
            i += 1;
        }
        // Where the mixer gave silence for this voice, nothing was heard of
        // it: the log says so as the moment its part ended.
        let at = end - (mix.len() - i) as u64;
        self.log.push_back((at, self.taken));
        if i < mix.len() {
            self.log.push_back((end, self.taken));
        }
    }
}

struct Loudspeaker {
    mixer: &'static Mixer,
    voice: Arc<Mutex<Voice>>,
    rate: u32,
    channels: usize,
    /// What is between two calls of `put` for the resampler: the last
    /// moments, and where the next one is between them.
    tail: Vec<[f32; 2]>,
    at: f64,
}

/// Two channels of any number of them: front left and right, the middle in
/// both, the rest a little in both.
fn stereo(m: &[f32]) -> [f32; 2] {
    match *m {
        [v] => [v, v],
        [l, r] => [l, r],
        [l, r, c, ..] => {
            let rest: f32 = m[3..].iter().sum::<f32>() * 0.35;
            [l + c * 0.7 + rest, r + c * 0.7 + rest]
        }
        [] => [0.0, 0.0],
    }
}

/// Catmull-Rom: between `b` and `c`, at `t` from 0 to 1.
fn between(a: f32, b: f32, c: f32, d: f32, t: f32) -> f32 {
    let t2 = t * t;
    0.5 * ((2.0 * b)
        + (-a + c) * t
        + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2
        + (-a + 3.0 * b - 3.0 * c + d) * t2 * t)
}

/// Sound from `rate` to [`RATE`], with what is left over for next time.
pub(crate) fn resample(
    values: &[f32],
    channels: usize,
    rate: u32,
    tail: &mut Vec<[f32; 2]>,
    at: &mut f64,
) -> Vec<[f32; 2]> {
    let mut m: Vec<[f32; 2]> = std::mem::take(tail);
    if m.is_empty() {
        m.push([0.0; 2]);
    }
    m.extend(values.chunks_exact(channels.max(1)).map(stereo));
    let step = f64::from(rate) / f64::from(RATE);
    let mut out = Vec::with_capacity(((m.len() as f64) / step) as usize + 1);
    // `at` counts from the second of `m`, as the first is before it.
    let mut a = *at;
    while a + 3.0 < m.len() as f64 {
        let i = a.floor() as usize;
        let t = (a - i as f64) as f32;
        let f = |c: usize| between(m[i][c], m[i + 1][c], m[i + 2][c], m[i + 3][c], t);
        out.push([f(0), f(1)]);
        a += step;
    }
    // Keep what the next ones are made of.
    let keep = (a.floor() as usize).min(m.len());
    *at = a - keep as f64;
    *tail = m[keep..].to_vec();
    out
}

impl Speaker for Loudspeaker {
    fn put(&mut self, values: &[f32]) {
        let n = (values.len() / self.channels) as f64;
        if n == 0.0 {
            return;
        }
        let out = resample(
            values,
            self.channels,
            self.rate,
            &mut self.tail,
            &mut self.at,
        );
        let mut v = lock(&self.voice);
        v.given += n;
        v.values.extend(out);
        v.fed = Some(Instant::now());
    }

    fn waiting(&self) -> usize {
        let v = lock(&self.voice);
        let heard = self.heard_by(&v);
        // The last few moments stay with the resampler until more come.
        if v.values.is_empty() && heard + 0.5 >= v.taken {
            return 0;
        }
        (v.given - heard).max(0.0) as usize
    }

    fn heard(&self) -> f64 {
        let v = lock(&self.voice);
        self.heard_by(&v)
    }

    fn pause(&mut self, pause: bool) {
        lock(&self.voice).paused = pause;
    }

    fn volume(&mut self, volume: f32) {
        lock(&self.voice).volume = volume.clamp(0.0, 1.0);
    }

    fn speed(&mut self, speed: f32, _same_pitch: bool) {
        // The pitch changes with the speed here.
        lock(&self.voice).speed = speed;
    }

    fn clear(&mut self) {
        let mut v = lock(&self.voice);
        *v = Voice {
            volume: v.volume,
            speed: v.speed,
            ..Voice::new(self.rate)
        };
        (self.tail, self.at) = (Vec::new(), 0.0);
    }
}

impl Loudspeaker {
    fn heard_by(&self, v: &Voice) -> f64 {
        let now = self.mixer.out.heard();
        let mut before = (0, 0.0);
        for &(at, taken) in &v.log {
            if at >= now {
                // In between two notes: as far as the loudspeaker is.
                let (a, t) = before;
                if at == a {
                    return taken;
                }
                let part = (now - a) as f64 / (at - a) as f64;
                return t + (taken - t) * part.clamp(0.0, 1.0);
            }
            before = (at, taken);
        }
        before.1.min(v.taken)
    }
}

impl Drop for Loudspeaker {
    fn drop(&mut self) {
        lock(&self.voice).values.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    #[test]
    fn the_resampler_keeps_a_tone() {
        let (mut tail, mut at) = (Vec::new(), 0.0);
        // A slow wave, given in three pieces: twice as many values come out.
        let wave: Vec<f32> = (0..2400).map(|i| (i as f32 * 0.01).sin()).collect();
        let mut out = Vec::new();
        for part in wave.chunks(800) {
            out.extend(resample(part, 1, 24_000, &mut tail, &mut at));
        }
        assert!((4790..=4800).contains(&out.len()), "{}", out.len());
        for (i, v) in out.iter().enumerate().skip(4).take(4700) {
            let want = (i as f32 * 0.005).sin();
            assert!((v[0] - want).abs() < 0.01, "{i}: {} {want}", v[0]);
            assert_eq!(v[0], v[1]);
        }
    }

    #[test]
    fn many_channels_become_two() {
        assert_eq!(stereo(&[0.5]), [0.5, 0.5]);
        assert_eq!(stereo(&[0.1, 0.2]), [0.1, 0.2]);
        let [l, r] = stereo(&[0.1, 0.2, 0.3, 0.0, 0.0, 0.0]);
        assert!((l - 0.31).abs() < 1e-6 && (r - 0.41).abs() < 1e-6);
    }

    /// A loudspeaker that plays by the clock, and keeps nothing.
    struct Clock {
        since: Mutex<Option<(Instant, u64)>>,
        played: AtomicU64,
        on: AtomicBool,
    }

    impl Output for Clock {
        fn heard(&self) -> u64 {
            let s = lock(&self.since);
            match (*s, self.on.load(Ordering::Relaxed)) {
                (Some((t, from)), true) => {
                    from + (t.elapsed().as_secs_f64() * f64::from(RATE)) as u64
                }
                _ => self.played.load(Ordering::Relaxed),
            }
        }
        fn give(&self, _: &[[f32; 2]], _: u64) -> Result<(), String> {
            Ok(())
        }
        fn play(&self, on: bool) {
            let now = self.heard();
            self.played.store(now, Ordering::Relaxed);
            *lock(&self.since) = Some((Instant::now(), now));
            self.on.store(on, Ordering::Relaxed);
        }
    }

    /// Keeps what it is given, and plays by the clock.
    struct Tape(Clock, &'static Mutex<Vec<[f32; 2]>>);

    impl Output for Tape {
        fn heard(&self) -> u64 {
            self.0.heard()
        }
        fn give(&self, v: &[[f32; 2]], _: u64) -> Result<(), String> {
            lock(self.1).extend(v);
            Ok(())
        }
        fn play(&self, on: bool) {
            self.0.play(on)
        }
    }

    #[test]
    fn a_sound_made_just_in_time_has_no_gaps() {
        static TAPE: Mutex<Vec<[f32; 2]>> = Mutex::new(Vec::new());
        static MIXER: OnceLock<Mixer> = OnceLock::new();
        let clock = Clock {
            since: Mutex::new(None),
            played: AtomicU64::new(0),
            on: AtomicBool::new(false),
        };
        let m = MIXER.get_or_init(|| Mixer::new(Box::new(Tape(clock, &TAPE)), 0));
        let mut s = m.speaker(RATE, 2);
        // As scripts' sound comes: never more than 80 thousandths ahead.
        let (mut given, begun) = (0.0, Instant::now());
        s.pause(false);
        while begun.elapsed() < Duration::from_millis(700) {
            while given - s.heard() < f64::from(RATE) * 0.08 {
                s.put(&[0.5; 1024]);
                given += 512.0;
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        let t = lock(&TAPE);
        let a = t.iter().position(|m| m[0] > 0.4).unwrap();
        let b = t.iter().rposition(|m| m[0] > 0.4).unwrap();
        assert!(b - a > 28_000, "{a} {b}");
        let gaps = t[a..b].iter().filter(|m| m[0] < 0.4).count();
        assert!(gaps < 500, "{gaps} of {}", b - a);
    }

    #[test]
    fn what_is_heard_follows_the_clock_and_the_speed() {
        static MIXER: OnceLock<Mixer> = OnceLock::new();
        let m = MIXER.get_or_init(|| {
            Mixer::new(
                Box::new(Clock {
                    since: Mutex::new(None),
                    played: AtomicU64::new(0),
                    on: AtomicBool::new(false),
                }),
                0,
            )
        });
        let mut s = m.speaker(24_000, 1);
        s.put(&vec![0.1; 24_000]);
        assert_eq!(s.heard(), 0.0);
        let begun = Instant::now();
        s.pause(false);
        std::thread::sleep(Duration::from_millis(300));
        let a = s.heard();
        // A busy computer sleeps longer than it was told to.
        let gone = begun.elapsed().as_secs_f64() * 24_000.0;
        assert!((gone - 2_200.0..gone + 2_300.0).contains(&a), "{a} {gone}");
        s.speed(2.0, false);
        std::thread::sleep(Duration::from_millis(300));
        let b = s.heard();
        // Twice as fast, from what was mixed ahead on.
        assert!((b - a) > 9_000.0, "{a} {b}");
        std::thread::sleep(Duration::from_millis(1000));
        assert_eq!(s.waiting(), 0);
        assert!(s.heard() > 23_900.0, "{}", s.heard());
    }
}
