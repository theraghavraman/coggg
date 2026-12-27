//! Cleans a voice before it is sent: takes out noise that stays the same (a
//! fan, a computer, the line) and what the echo canceller left, and brings
//! the voice to a usual loudness.

use super::echo::BLOCK;
use super::{Reblock, RATE};
use crate::synth::fft::Fft;
use std::collections::VecDeque;

const N: usize = 2 * BLOCK;
const BINS: usize = BLOCK + 1;
/// What is left of noise, at least: a voice in full silence sounds odd.
const NOISE_FLOOR: f32 = 0.1;
const ECHO_FLOOR: f32 = 0.01;
/// Blocks in each part of the search for the quietest moment, and parts.
const PART: usize = 24;
const PARTS: usize = 8;

pub struct Clean {
    fft: Fft,
    window: [f32; N],
    last: [f32; BLOCK],
    tail: [f32; BLOCK],
    /// The loudness of each frequency, smoothed; the least of it in some
    /// parts of time; and the noise that follows from that.
    smooth: [f32; BINS],
    least: VecDeque<[f32; BINS]>,
    noise: [f32; BINS],
    echo: [f32; BINS],
    /// How clean the last block was.
    before: [f32; BINS],
    seen: usize,
    pub takes_noise: bool,
}

impl Default for Clean {
    fn default() -> Self {
        Clean::new()
    }
}

impl Clean {
    pub fn new() -> Clean {
        let w = |i: usize| {
            let a = std::f32::consts::PI * (i as f32 + 0.5) / N as f32;
            a.sin()
        };
        Clean {
            fft: Fft::new(N),
            window: std::array::from_fn(w),
            last: [0.0; BLOCK],
            tail: [0.0; BLOCK],
            smooth: [0.0; BINS],
            least: VecDeque::new(),
            noise: [0.0; BINS],
            echo: [0.0; BINS],
            before: [0.0; BINS],
            seen: 0,
            takes_noise: true,
        }
    }

    /// `rest`: how much echo may be in each frequency, in the size that
    /// [`super::echo::Echo::rest`] has.
    pub fn work(&mut self, v: &[f32; BLOCK], rest: &[f32; BINS]) -> [f32; BLOCK] {
        let (mut re, mut im) = ([0.0; N], [0.0; N]);
        for i in 0..BLOCK {
            re[i] = self.last[i] * self.window[i];
            re[BLOCK + i] = v[i] * self.window[BLOCK + i];
        }
        self.last = *v;
        self.fft.run(&mut re, &mut im);
        let mut power = [0.0f32; BINS];
        for i in 0..BINS {
            power[i] = (re[i] * re[i] + im[i] * im[i]) * 32768.0 * 32768.0;
        }
        self.find_noise(&power);
        for (i, rest) in rest.iter().enumerate() {
            // The canceller works on lifted sound: put its size right.
            let turn = std::f32::consts::PI * i as f32 / BLOCK as f32;
            let lift = 1.0 + 0.81 - 1.8 * turn.cos();
            self.echo[i] = (0.6 * self.echo[i]).max(rest / lift.max(0.02));
        }
        let mut gain = [0.0f32; BINS];
        for i in 0..BINS {
            let noise = if self.takes_noise { self.noise[i] } else { 0.0 };
            let bad = noise + self.echo[i] + 1.0;
            let post = power[i] / bad;
            // Mostly as clean as a moment ago, which keeps it from tinkling.
            let trust = 0.92;
            let prior = trust * self.before[i] / bad + (1.0 - trust) * (post - 1.0).max(0.0);
            let g = prior / (1.0 + prior);
            let floor =
                (NOISE_FLOOR * noise.sqrt() + ECHO_FLOOR * self.echo[i].sqrt() + 1.0) / bad.sqrt();
            let g = g.max(floor.min(1.0));
            self.before[i] = g * g * power[i];
            gain[i] = g;
        }
        for i in 0..BINS {
            let around = |k: usize| gain[k.min(BINS - 1)];
            let g = 0.25 * around(i.saturating_sub(1)) + 0.5 * gain[i] + 0.25 * around(i + 1);
            re[i] *= g;
            im[i] *= g;
            if i > 0 && i < BLOCK {
                (re[N - i], im[N - i]) = (re[i], -im[i]);
            }
        }
        self.fft.back(&mut re, &mut im);
        let out = std::array::from_fn(|i| self.tail[i] + re[i] * self.window[i]);
        self.tail = std::array::from_fn(|i| re[BLOCK + i] * self.window[BLOCK + i]);
        out
    }

    /// Nobody speaks all the time in all frequencies: the quietest moments
    /// of the last second are noise.
    fn find_noise(&mut self, power: &[f32; BINS]) {
        for (s, p) in self.smooth.iter_mut().zip(power) {
            *s = if self.seen == 0 {
                *p
            } else {
                0.8 * *s + 0.2 * p
            };
        }
        if self.seen.is_multiple_of(PART) {
            self.least.push_back(self.smooth);
            if self.least.len() > PARTS {
                self.least.pop_front();
            }
        }
        self.seen += 1;
        if let Some(l) = self.least.back_mut() {
            for (l, s) in l.iter_mut().zip(&self.smooth) {
                *l = l.min(*s);
            }
        }
        for i in 0..BINS {
            let least = self.least.iter().fold(f32::MAX, |a, l| a.min(l[i]));
            // The least is below the mean.
            let want = least * 1.8;
            let k = if self.seen < 40 { 0.3 } else { 0.05 };
            self.noise[i] += k * (want - self.noise[i]);
        }
    }
}

/// Brings a voice slowly to a usual loudness, and never lets it be cut off.
pub struct Level {
    /// How loud the voice is, as the square of its values.
    voice: f32,
    gain: f32,
    quiet: f32,
}

/// -20 dB below the loudest there is.
const WANTED: f32 = 0.1;
const MOST_GAIN: f32 = 8.0;

impl Default for Level {
    fn default() -> Self {
        Level {
            voice: WANTED * WANTED,
            gain: 1.0,
            quiet: 1e-6,
        }
    }
}

impl Level {
    pub fn work(&mut self, v: &mut [f32]) {
        let n = v.len().max(1) as f32;
        let power = v.iter().map(|v| v * v).sum::<f32>() / n;
        let long = n / RATE as f32;
        // What stays the same isn't a voice.
        self.quiet = if power < self.quiet {
            power.max(1e-9)
        } else {
            self.quiet * (1.0 + 0.5 * long)
        };
        if power > 1e-6 && power > self.quiet * 10.0 {
            let k = if power > self.voice { 0.5 } else { 0.15 };
            self.voice += (power - self.voice) * (long / k).min(1.0);
        }
        let want = (WANTED / self.voice.sqrt().max(1e-5)).clamp(0.3, MOST_GAIN);
        let from = self.gain;
        self.gain += (want - self.gain) * (long / 1.0).min(1.0);
        for (i, v) in v.iter_mut().enumerate() {
            let g = from + (self.gain - from) * i as f32 / n;
            let x = *v * g;
            // Above two thirds it is bent, not cut.
            *v = if x.abs() <= 0.66 {
                x
            } else {
                x.signum() * (0.66 + 0.34 * ((x.abs() - 0.66) / 0.34).tanh())
            };
        }
    }
}

/// What of it is wanted: `echoCancellation`, `noiseSuppression` and
/// `autoGainControl`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wants {
    pub echo: bool,
    pub noise: bool,
    pub level: bool,
}

/// All of it one after the other, for pieces of any length.
pub struct Chain {
    pub wants: Wants,
    near: Reblock,
    far: Reblock,
    done: Reblock,
    echo: super::echo::Echo,
    clean: Clean,
    level: Level,
    /// The last moment that went in and came out of what takes the hum away.
    hum: (f32, f32),
}

impl Chain {
    pub fn new(wants: Wants) -> Chain {
        Chain {
            wants,
            near: Reblock::default(),
            far: Reblock::default(),
            done: Reblock::default(),
            echo: super::echo::Echo::new(),
            clean: Clean::new(),
            level: Level::default(),
            hum: (0.0, 0.0),
        }
    }

    /// As many moments as `near` has come back in it, a block late. `far` is
    /// what the loudspeaker played meanwhile, as long as `near`.
    pub fn work(&mut self, near: &mut [f32], far: &[f32]) {
        if self.wants
            == (Wants {
                echo: false,
                noise: false,
                level: false,
            })
        {
            return;
        }
        // Below 60 Hz there is no voice.
        for v in near.iter_mut() {
            let o = *v - self.hum.0 + 0.992 * self.hum.1;
            self.hum = (*v, o);
            *v = o;
        }
        self.near.put(near);
        self.far.put(far);
        while let (Some(n), Some(f)) = (self.near.take::<BLOCK>(), self.far.take::<BLOCK>()) {
            let mut v = n;
            let mut rest = [0.0; BINS];
            if self.wants.echo {
                v = self.echo.work(&n, &f);
                rest = self.echo.rest;
            }
            if self.wants.echo || self.wants.noise {
                self.clean.takes_noise = self.wants.noise;
                v = self.clean.work(&v, &rest);
            }
            if self.wants.level {
                self.level.work(&mut v);
            }
            self.done.put(&v);
        }
        let short = near.len().saturating_sub(self.done.len());
        near[..short].fill(0.0);
        let n = near.len() - short;
        near[short..].copy_from_slice(&self.done.0[..n]);
        self.done.0.drain(..n);
    }
}
