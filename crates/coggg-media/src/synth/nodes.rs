//! The kinds of nodes, and what each does with a block.

use super::fft::Fft;
use super::param::Param;
use super::{Block, Bus, Mode, Sound, World, BLOCK, MOST_CHANNELS};
use std::collections::VecDeque;
use std::f32::consts::PI;
use std::sync::{Arc, OnceLock};

const ANY: f32 = f32::MAX;

pub enum Kind {
    /// The destination.
    Through,
    /// Where the listener is: its params only.
    Listener,
    Gain,
    Oscillator(Oscillator),
    Constant(When),
    Source(Source),
    Filter(Filter),
    Iir(Iir),
    Delay(Delay),
    /// Between two loudspeakers.
    Pan,
    /// Somewhere around the listener.
    Panner(Panner),
    Compressor(Compressor),
    Shaper(Option<Arc<Vec<f32>>>),
    Convolver(Option<Convolver>),
    Splitter(usize),
    Merger(usize),
    Analyser(Analyser),
    Script(Script),
    /// Plays what comes through a pipe from elsewhere (5.1): a track's sound,
    /// while the track is on.
    Ear(crate::voice::pipe::Ear, Arc<std::sync::atomic::AtomicBool>),
    /// Puts what it gets into a pipe.
    Mouth(Arc<crate::voice::pipe::Pipe>, f64),
}

/// When a source begins and ends.
#[derive(Clone, Copy, Debug, Default)]
pub struct When {
    pub start: Option<f64>,
    pub stop: Option<f64>,
    pub over: bool,
}

impl When {
    /// The moments of this block it sounds in; and whether it is over then.
    fn part(&self, w: &World) -> (usize, usize, bool) {
        let Some(start) = self.start.filter(|_| !self.over) else {
            return (0, 0, false);
        };
        let at = |t: f64| (t * f64::from(w.rate) - w.done as f64 - 1e-6).ceil();
        let from = at(start).clamp(0.0, BLOCK as f64) as usize;
        let to = self.stop.map_or(f64::MAX, |s| at(s.max(start)));
        let end = to.clamp(0.0, BLOCK as f64) as usize;
        (from.min(end), end, to <= BLOCK as f64)
    }
}

/// One turn of an oscillator, for each number of overtones that the rate has
/// room for.
#[derive(Debug)]
pub struct Wave(Vec<Vec<f32>>);

const TURN: usize = 4096;

impl Wave {
    /// From the parts of its overtones; the first ones are ignored.
    pub fn new(cos: &[f32], sin: &[f32], normalize: bool) -> Wave {
        let fft = Fft::new(TURN);
        let mut most = TURN / 2 - 1;
        let mut all = Vec::new();
        let mut k = 1.0;
        while most >= 1 {
            let (mut re, mut im) = (vec![0.0; TURN], vec![0.0; TURN]);
            // a·cos + b·sin is the real part of (a - ib)·e^(iφ).
            for n in 1..cos.len().min(sin.len()).min(most + 1) {
                (re[n], im[n]) = (cos[n], -sin[n]);
            }
            im.iter_mut().for_each(|v| *v = -*v);
            fft.run(&mut re, &mut im);
            // Run forward on the conjugate: its real part is the same.
            if all.is_empty() && normalize {
                let top = re.iter().fold(0.0f32, |m, v| m.max(v.abs()));
                k = if top > 0.0 { 1.0 / top } else { 1.0 };
            }
            re.iter_mut().for_each(|v| *v *= k);
            re.push(re[0]);
            all.push(re);
            most /= 2;
        }
        Wave(all)
    }

    /// `sine`, `square`, `sawtooth` or `triangle`.
    pub fn named(name: &str) -> Option<Arc<Wave>> {
        static KNOWN: [OnceLock<Arc<Wave>>; 4] = [const { OnceLock::new() }; 4];
        let i = ["sine", "square", "sawtooth", "triangle"]
            .iter()
            .position(|n| *n == name)?;
        let one = |n: usize| {
            let x = n as f32 * PI;
            let odd = n % 2 == 1;
            match i {
                0 => (n == 1) as u8 as f32,
                1 => {
                    if odd {
                        4.0 / x
                    } else {
                        0.0
                    }
                }
                2 => {
                    if odd {
                        2.0 / x
                    } else {
                        -2.0 / x
                    }
                }
                _ => 8.0 * (x / 2.0).sin() / (x * x),
            }
        };
        let make = || {
            let sin: Vec<f32> = (0..TURN / 2)
                .map(|n| if n == 0 { 0.0 } else { one(n) })
                .collect();
            Arc::new(Wave::new(&vec![0.0; TURN / 2], &sin, true))
        };
        Some(KNOWN[i].get_or_init(make).clone())
    }

    fn table(&self, frequency: f32, rate: f32) -> &[f32] {
        // Overtones up to half the rate.
        let room = rate / 2.0 / frequency.abs().max(1.0);
        let mut i = 0;
        let mut most = (TURN / 2 - 1) as f32;
        while most > room && i + 1 < self.0.len() {
            most = (most / 2.0).floor();
            i += 1;
        }
        &self.0[i]
    }
}

pub struct Oscillator {
    pub when: When,
    pub wave: Arc<Wave>,
    turn: f64,
}

impl Oscillator {
    pub fn new(wave: Arc<Wave>) -> Oscillator {
        Oscillator {
            when: When::default(),
            wave,
            turn: 0.0,
        }
    }
}

#[derive(Default)]
pub struct Source {
    pub when: When,
    pub sound: Option<Arc<Sound>>,
    pub looped: bool,
    pub from: f64,
    pub to: f64,
    /// Where it begins, and how much of it is played, in seconds.
    pub offset: f64,
    pub length: Option<f64>,
    pub(super) at: Option<f64>,
    pub(super) played: f64,
}

/// `BiquadFilterNode.type`, in the order of the standard.
pub const FILTERS: [&str; 8] = [
    "lowpass",
    "highpass",
    "bandpass",
    "lowshelf",
    "highshelf",
    "peaking",
    "notch",
    "allpass",
];

#[derive(Default)]
pub struct Filter {
    pub how: usize,
    past: Vec<[f32; 4]>,
}

/// The factors of a filter: b0, b1, b2, a1, a2.
fn factors(how: usize, f: f32, q: f32, gain: f32, rate: f32) -> [f32; 5] {
    let f = f64::from((f / (rate / 2.0)).clamp(0.0, 1.0));
    let (q, gain) = (f64::from(q), f64::from(gain));
    let w = std::f64::consts::PI * f;
    let (s, c) = w.sin_cos();
    let a = 10f64.powf(gain / 40.0);
    let wide = s / (2.0 * q);
    let db = s / (2.0 * 10f64.powf(q / 20.0));
    let shelf = s / 2.0 * 2f64.sqrt();
    let root = 2.0 * shelf * a.sqrt();
    let one = |k: f64| [k, 0.0, 0.0, 1.0, 0.0, 0.0];
    let [b0, b1, b2, a0, a1, a2] = match how {
        0 if f >= 1.0 => one(1.0),
        0 if f <= 0.0 => one(0.0),
        0 => [
            (1.0 - c) / 2.0,
            1.0 - c,
            (1.0 - c) / 2.0,
            1.0 + db,
            -2.0 * c,
            1.0 - db,
        ],
        1 if f >= 1.0 => one(0.0),
        1 if f <= 0.0 => one(1.0),
        1 => [
            (1.0 + c) / 2.0,
            -1.0 - c,
            (1.0 + c) / 2.0,
            1.0 + db,
            -2.0 * c,
            1.0 - db,
        ],
        2 if f <= 0.0 || f >= 1.0 => one(0.0),
        2 if q <= 0.0 => one(1.0),
        2 => [wide, 0.0, -wide, 1.0 + wide, -2.0 * c, 1.0 - wide],
        3 if f >= 1.0 => one(a * a),
        3 if f <= 0.0 => one(1.0),
        3 => [
            a * ((a + 1.0) - (a - 1.0) * c + root),
            2.0 * a * ((a - 1.0) - (a + 1.0) * c),
            a * ((a + 1.0) - (a - 1.0) * c - root),
            (a + 1.0) + (a - 1.0) * c + root,
            -2.0 * ((a - 1.0) + (a + 1.0) * c),
            (a + 1.0) + (a - 1.0) * c - root,
        ],
        4 if f >= 1.0 => one(1.0),
        4 if f <= 0.0 => one(a * a),
        4 => [
            a * ((a + 1.0) + (a - 1.0) * c + root),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * c),
            a * ((a + 1.0) + (a - 1.0) * c - root),
            (a + 1.0) - (a - 1.0) * c + root,
            2.0 * ((a - 1.0) - (a + 1.0) * c),
            (a + 1.0) - (a - 1.0) * c - root,
        ],
        5 if f <= 0.0 || f >= 1.0 => one(1.0),
        5 if q <= 0.0 => one(a * a),
        5 => [
            1.0 + wide * a,
            -2.0 * c,
            1.0 - wide * a,
            1.0 + wide / a,
            -2.0 * c,
            1.0 - wide / a,
        ],
        6 if f <= 0.0 || f >= 1.0 => one(1.0),
        6 if q <= 0.0 => one(0.0),
        6 => [1.0, -2.0 * c, 1.0, 1.0 + wide, -2.0 * c, 1.0 - wide],
        _ if f <= 0.0 || f >= 1.0 => one(1.0),
        _ if q <= 0.0 => one(-1.0),
        _ => [
            1.0 - wide,
            -2.0 * c,
            1.0 + wide,
            1.0 + wide,
            -2.0 * c,
            1.0 - wide,
        ],
    };
    [b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0].map(|v| v as f32)
}

/// What a filter does to a frequency: how much is left, and the turn.
pub fn response(b: &[f64], a: &[f64], turn: f64) -> (f32, f32) {
    let sum = |l: &[f64]| {
        l.iter().enumerate().fold((0.0, 0.0), |(x, y), (i, k)| {
            let (s, c) = (-turn * i as f64).sin_cos();
            (x + k * c, y + k * s)
        })
    };
    let ((x, y), (u, v)) = (sum(b), sum(a));
    let (num, den) = (x.hypot(y), u.hypot(v));
    let phase = y.atan2(x) - v.atan2(u);
    let phase = phase.sin().atan2(phase.cos());
    ((num / den) as f32, phase as f32)
}

impl Filter {
    /// [`response`] with its params as they are now.
    pub fn answers(&self, params: &[Param], rate: f32, frequency: f32) -> (f32, f32) {
        let f = params[0].now() * (params[1].now() / 1200.0).exp2();
        let k = factors(self.how, f, params[2].now(), params[3].now(), rate).map(f64::from);
        if !(0.0..=rate / 2.0).contains(&frequency) {
            return (f32::NAN, f32::NAN);
        }
        let turn = 2.0 * std::f64::consts::PI * f64::from(frequency / rate);
        response(&k[..3], &[1.0, k[3], k[4]], turn)
    }
}

pub struct Iir {
    pub b: Vec<f64>,
    pub a: Vec<f64>,
    past: Vec<Vec<f64>>,
}

impl Iir {
    pub fn new(b: &[f64], a: &[f64]) -> Iir {
        let k = a.first().copied().unwrap_or(1.0);
        let n = b.len().max(a.len());
        let sized = |l: &[f64]| {
            let mut l: Vec<f64> = l.iter().map(|v| v / k).collect();
            l.resize(n, 0.0);
            l
        };
        Iir {
            b: sized(b),
            a: sized(a),
            past: Vec::new(),
        }
    }
}

pub struct Delay {
    line: Vec<Vec<f32>>,
    /// Where the next moment is written.
    at: usize,
    size: usize,
    /// It hears itself: it gives before it takes.
    pub ring: bool,
}

impl Delay {
    pub fn new(most: f64, rate: f32) -> Delay {
        let size = (most * f64::from(rate)) as usize + 2 * BLOCK + 2;
        Delay {
            line: Vec::new(),
            at: 0,
            size,
            ring: false,
        }
    }

    fn take(&mut self, input: &Bus) {
        while self.line.len() < input.0.len() {
            self.line.push(vec![0.0; self.size]);
        }
        let n = self.line.len();
        let input = input.mixed(n, input.0.len() != 1);
        for (l, c) in self.line.iter_mut().zip(&input.0) {
            for (i, v) in c.iter().enumerate() {
                l[(self.at + i) % self.size] = *v;
            }
        }
        self.at = (self.at + BLOCK) % self.size;
    }

    /// What was heard this long ago. In a ring the block that begins now
    /// isn't there yet.
    pub fn give(&self, time: &Block, rate: f32) -> Bus {
        let mut out = Bus::silent(self.line.len());
        let least = if self.ring { BLOCK as f32 } else { 0.0 };
        let base = if self.ring {
            self.at
        } else {
            self.at + self.size - BLOCK
        };
        for (o, l) in out.0.iter_mut().zip(&self.line) {
            for (i, v) in o.iter_mut().enumerate() {
                let back =
                    (time[i] * rate).clamp(least, (self.size - 2 * BLOCK - 2) as f32 + least);
                let whole = back.floor();
                let part = back - whole;
                let j = base + i + 2 * self.size - whole as usize;
                let (a, b) = (l[j % self.size], l[(j - 1) % self.size]);
                *v = a + (b - a) * part;
            }
        }
        out
    }
}

pub struct Panner {
    /// `linear`, `inverse` or `exponential`.
    pub model: usize,
    pub reference: f32,
    pub far: f32,
    pub rolloff: f32,
    /// The inner and the outer angle, and how much is left outside.
    pub cone: (f32, f32, f32),
}

impl Default for Panner {
    fn default() -> Panner {
        Panner {
            model: 1,
            reference: 1.0,
            far: 10000.0,
            rolloff: 1.0,
            cone: (360.0, 360.0, 0.0),
        }
    }
}

type V3 = [f32; 3];
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l > 0.0 {
        a.map(|v| v / l)
    } else {
        a
    }
}

impl Panner {
    /// How far to the side it is (-90 to 90 degrees), and how loud.
    fn place(&self, at: V3, faces: V3, l: &[f32; 9]) -> (f32, f32) {
        let ear = [l[0], l[1], l[2]];
        let (front, up) = ([l[3], l[4], l[5]], [l[6], l[7], l[8]]);
        let way = [at[0] - ear[0], at[1] - ear[1], at[2] - ear[2]];
        let distance = dot(way, way).sqrt();
        let mut side = 0.0;
        if distance > 0.0 {
            let way = unit(way);
            let right = unit(cross(front, up));
            let f = unit(front);
            let u = cross(right, f);
            let k = dot(way, u);
            let flat = [way[0] - k * u[0], way[1] - k * u[1], way[2] - k * u[2]];
            if dot(flat, flat) > 1e-12 && dot(right, right) > 0.0 {
                let flat = unit(flat);
                let mut a = dot(flat, right).clamp(-1.0, 1.0).acos().to_degrees();
                if dot(flat, f) < 0.0 {
                    a = 360.0 - a;
                }
                side = if a <= 270.0 { 90.0 - a } else { 450.0 - a };
                // What is behind sounds as if it were in front.
                side = side.clamp(-180.0, 180.0);
                if side < -90.0 {
                    side = -180.0 - side;
                } else if side > 90.0 {
                    side = 180.0 - side;
                }
            }
        }
        let (r, far, k) = (self.reference, self.far, self.rolloff);
        let loud = match self.model {
            0 => {
                let (a, b) = (r.min(far), r.max(far));
                let d = distance.clamp(a, b);
                if a == b {
                    1.0 - k.min(1.0)
                } else {
                    1.0 - k.min(1.0) * (d - a) / (b - a)
                }
            }
            1 if r == 0.0 => 0.0,
            1 => r / (r + k * (distance.max(r) - r)),
            _ if r == 0.0 => 0.0,
            _ => (distance.max(r) / r).powf(-k),
        };
        let (inner, outer, outside) = self.cone;
        let mut cone = 1.0;
        if dot(faces, faces) > 0.0 && (inner < 360.0 || outer < 360.0) && distance > 0.0 {
            let back = unit(way.map(|v| -v));
            let a = dot(back, unit(faces))
                .clamp(-1.0, 1.0)
                .acos()
                .to_degrees()
                .abs();
            let (i, o) = (inner.abs() / 2.0, outer.abs() / 2.0);
            cone = if a <= i {
                1.0
            } else if a >= o {
                outside
            } else {
                let x = (a - i) / (o - i);
                1.0 - x + outside * x
            };
        }
        (side, loud * cone)
    }
}

/// `x` from 0 (left) to 1 (right), for one channel or two.
fn panned(input: &Bus, x: &dyn Fn(usize) -> f32, loud: f32) -> Bus {
    let mut out = Bus::silent(2);
    let (l, r) = out.0.split_at_mut(1);
    let (l, r) = (&mut l[0], &mut r[0]);
    for i in 0..BLOCK {
        let x = x(i);
        if input.0.len() == 1 {
            let (s, c) = (x * PI / 2.0).sin_cos();
            let v = input.0[0][i] * loud;
            (l[i], r[i]) = (v * c, v * s);
        } else {
            let (a, b) = (input.0[0][i] * loud, input.0[1][i] * loud);
            let y = if x <= 0.5 { x * 2.0 } else { x * 2.0 - 1.0 };
            let (s, c) = (y * PI / 2.0).sin_cos();
            (l[i], r[i]) = match x <= 0.5 {
                true => (a + b * c, b * s),
                false => (a * c, b + a * s),
            };
        }
    }
    out
}

#[derive(Default)]
pub struct Compressor {
    /// How much it takes away now, in decibels.
    pub reduction: f32,
    late: Vec<VecDeque<f32>>,
    held: f32,
}

impl Compressor {
    /// What is left of a level, both in decibels.
    fn curve(x: f32, threshold: f32, knee: f32, ratio: f32) -> f32 {
        let over = x - threshold;
        if over <= 0.0 {
            x
        } else if over < knee {
            x + (1.0 / ratio - 1.0) * over * over / (2.0 * knee)
        } else {
            threshold + knee / 2.0 * (1.0 + 1.0 / ratio) + (over - knee) / ratio
        }
    }
}

/// The two halves of a spectrum.
type Spectrum = (Vec<f32>, Vec<f32>);

pub struct Convolver {
    fft: Fft,
    /// The answer in pieces of a block, for each of its channels.
    parts: Vec<Vec<Spectrum>>,
    /// What came in, for each channel: the last blocks, and the end of the
    /// last one.
    past: Vec<(VecDeque<Spectrum>, Vec<f32>)>,
}

impl Convolver {
    pub fn new(s: &Sound, normalize: bool) -> Convolver {
        let mut k = 1.0;
        if normalize && !s.is_empty() {
            let sum: f64 = s
                .channels
                .iter()
                .flatten()
                .map(|v| f64::from(*v) * f64::from(*v))
                .sum();
            let power = (sum / (s.channels.len() * s.len()) as f64).sqrt();
            let power = if power.is_finite() {
                power.max(0.000125)
            } else {
                0.000125
            };
            k = 1.0 / power * 0.00125 * 44100.0 / f64::from(s.rate.max(1.0));
            if s.channels.len() == 4 {
                k *= 0.5;
            }
        }
        let fft = Fft::new(2 * BLOCK);
        let part = |c: &[f32]| {
            let mut re: Vec<f32> = c.iter().map(|v| v * k as f32).collect();
            re.resize(2 * BLOCK, 0.0);
            let mut im = vec![0.0; 2 * BLOCK];
            fft.run(&mut re, &mut im);
            (re, im)
        };
        let parts = s
            .channels
            .iter()
            .map(|c| c.chunks(BLOCK).map(part).collect())
            .collect();
        Convolver {
            fft,
            parts,
            past: Vec::new(),
        }
    }

    /// The input's channel `c` with the answer's channel `a`.
    fn one(&self, c: usize, a: usize) -> Block {
        let (mut re, mut im) = (vec![0.0f32; 2 * BLOCK], vec![0.0f32; 2 * BLOCK]);
        for ((x, y), (u, v)) in self.past[c].0.iter().zip(&self.parts[a]) {
            for i in 0..2 * BLOCK {
                re[i] += x[i] * u[i] - y[i] * v[i];
                im[i] += x[i] * v[i] + y[i] * u[i];
            }
        }
        self.fft.back(&mut re, &mut im);
        let mut out = [0.0; BLOCK];
        out.copy_from_slice(&re[BLOCK..]);
        out
    }

    fn work(&mut self, input: &Bus) -> Bus {
        let n = self.parts.iter().map(Vec::len).max().unwrap_or(0);
        if n == 0 {
            return Bus::default();
        }
        while self.past.len() < input.0.len().max(1) {
            self.past.push((VecDeque::new(), vec![0.0; BLOCK]));
        }
        let input = input.mixed(self.past.len(), false);
        for (c, (blocks, end)) in input.0.iter().zip(&mut self.past) {
            let mut re = [&end[..], c].concat();
            let mut im = vec![0.0; 2 * BLOCK];
            self.fft.run(&mut re, &mut im);
            blocks.push_front((re, im));
            blocks.truncate(n);
            end.copy_from_slice(c);
        }
        let sum = |mut a: Block, b: Block| {
            a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
            a
        };
        let right = self.past.len() - 1;
        Bus(match self.parts.len() {
            1 => (0..self.past.len()).map(|c| self.one(c, 0)).collect(),
            2 | 3 => vec![self.one(0, 0), self.one(right, 1)],
            _ => vec![
                sum(self.one(0, 0), self.one(right, 2)),
                sum(self.one(0, 1), self.one(right, 3)),
            ],
        })
    }
}

pub struct Analyser {
    ring: Vec<f32>,
    at: usize,
    smooth: Vec<f32>,
    /// When the spectrum was worked out last.
    seen: Option<u64>,
}

const LONGEST: usize = 32768;

impl Default for Analyser {
    fn default() -> Analyser {
        Analyser {
            ring: vec![0.0; LONGEST],
            at: 0,
            smooth: Vec::new(),
            seen: None,
        }
    }
}

impl Analyser {
    /// The last `n` moments.
    pub fn moments(&self, n: usize) -> Vec<f32> {
        let n = n.min(LONGEST);
        (0..n)
            .map(|i| self.ring[(self.at + LONGEST - n + i) % LONGEST])
            .collect()
    }

    /// The spectrum of the last `n`, in decibels.
    pub fn spectrum(&mut self, n: usize, smoothing: f32, done: u64) -> Vec<f32> {
        let n = n.clamp(32, LONGEST).next_power_of_two();
        if self.smooth.len() != n / 2 {
            (self.smooth, self.seen) = (vec![0.0; n / 2], None);
        }
        if self.seen != Some(done) {
            self.seen = Some(done);
            let mut re = self.moments(n);
            for (i, v) in re.iter_mut().enumerate() {
                // Blackman's window.
                let x = 2.0 * PI * i as f32 / n as f32;
                *v *= 0.42 - 0.5 * x.cos() + 0.08 * (2.0 * x).cos();
            }
            let mut im = vec![0.0; n];
            Fft::new(n).run(&mut re, &mut im);
            for (i, s) in self.smooth.iter_mut().enumerate() {
                let now = re[i].hypot(im[i]) / n as f32;
                *s = smoothing * *s + (1.0 - smoothing) * now;
                if !s.is_finite() {
                    *s = 0.0;
                }
            }
        }
        self.smooth.iter().map(|v| 20.0 * v.log10()).collect()
    }
}

/// `ScriptProcessorNode`: blocks go out to a script and come back.
pub struct Script {
    pub size: usize,
    pub outputs: usize,
    taken: Vec<Vec<f32>>,
    given: VecDeque<Vec<Vec<f32>>>,
    at: usize,
}

impl Script {
    pub fn new(size: usize, inputs: usize, outputs: usize) -> Script {
        Script {
            size: size.clamp(BLOCK, 16384),
            outputs,
            taken: vec![Vec::new(); inputs],
            given: VecDeque::new(),
            at: 0,
        }
    }

    /// What the script made.
    pub fn give(&mut self, sound: Vec<Vec<f32>>) {
        if self.given.len() < 16 {
            self.given.push_back(sound);
        }
    }
}

impl Kind {
    /// How many inputs and outputs.
    pub(super) fn ends(&self) -> (usize, usize) {
        match self {
            Kind::Listener => (0, 0),
            Kind::Oscillator(_) | Kind::Constant(_) | Kind::Source(_) | Kind::Ear(..) => (0, 1),
            Kind::Mouth(..) => (1, 0),
            Kind::Splitter(n) => (1, (*n).clamp(1, MOST_CHANNELS)),
            Kind::Merger(n) => ((*n).clamp(1, MOST_CHANNELS), 1),
            _ => (1, 1),
        }
    }

    pub(super) fn mixing(&self) -> (usize, Mode, bool) {
        match self {
            Kind::Pan | Kind::Panner(_) | Kind::Compressor(_) | Kind::Convolver(_) => {
                (2, Mode::Clamped, false)
            }
            Kind::Splitter(n) => (*n, Mode::Explicit, true),
            Kind::Merger(_) => (1, Mode::Explicit, false),
            Kind::Script(s) => (s.taken.len().max(1), Mode::Explicit, false),
            Kind::Mouth(..) => (2, Mode::Explicit, false),
            _ => (2, Mode::Max, false),
        }
    }

    pub(super) fn params(&self, rate: f32) -> Vec<Param> {
        let half = rate / 2.0;
        let detune = || Param::new(0.0, -153_600.0, 153_600.0);
        let free = |v: f32| Param::new(v, -ANY, ANY);
        match self {
            Kind::Gain => vec![free(1.0)],
            Kind::Oscillator(_) => vec![Param::new(440.0, -half, half), detune()],
            Kind::Constant(_) => vec![free(1.0)],
            Kind::Source(_) => vec![Param::coarse(1.0, -ANY, ANY), Param::coarse(0.0, -ANY, ANY)],
            Kind::Filter(_) => vec![
                Param::new(350.0, 0.0, half),
                detune(),
                free(1.0),
                Param::new(0.0, -ANY, 1541.0),
            ],
            Kind::Delay(d) => {
                vec![Param::new(0.0, 0.0, (d.size - 2 * BLOCK - 2) as f32 / rate)]
            }
            Kind::Pan => vec![Param::new(0.0, -1.0, 1.0)],
            Kind::Panner(_) => [0.0, 0.0, 0.0, 1.0, 0.0, 0.0].map(free).to_vec(),
            Kind::Listener => [0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0]
                .map(free)
                .to_vec(),
            Kind::Compressor(_) => vec![
                Param::coarse(-24.0, -100.0, 0.0),
                Param::coarse(30.0, 0.0, 40.0),
                Param::coarse(12.0, 1.0, 20.0),
                Param::coarse(0.003, 0.0, 1.0),
                Param::coarse(0.25, 0.0, 1.0),
            ],
            _ => Vec::new(),
        }
    }

    /// For a source: whether it plays, or will. `None` for others.
    pub(super) fn sounds(&self) -> Option<bool> {
        let when = match self {
            Kind::Oscillator(o) => &o.when,
            Kind::Constant(w) => w,
            Kind::Source(s) => &s.when,
            Kind::Ear(ear, _) => return Some(!ear.pipe().is_over()),
            _ => return None,
        };
        Some(when.start.is_some() && !when.over)
    }

    /// Whether something is heard after what it hears has ended.
    pub(super) fn echoes(&self) -> bool {
        matches!(
            self,
            Kind::Filter(_)
                | Kind::Iir(_)
                | Kind::Delay(_)
                | Kind::Convolver(_)
                | Kind::Compressor(_)
        )
    }

    pub(super) fn work(&mut self, inputs: &[Bus], p: &[Block], out: &mut [Bus], w: &mut World) {
        let rate = w.rate;
        let silent = Bus::default();
        let input = inputs.first().unwrap_or(&silent);
        match self {
            Kind::Through => out[0] = input.clone(),
            Kind::Listener => {}
            Kind::Gain => {
                out[0] = input.clone();
                for c in &mut out[0].0 {
                    c.iter_mut().zip(&p[0]).for_each(|(v, g)| *v *= g);
                }
            }
            Kind::Constant(when) => {
                let (from, to, over) = when.part(w);
                out[0].0.clear();
                if to > from {
                    let mut b = [0.0; BLOCK];
                    b[from..to].copy_from_slice(&p[0][from..to]);
                    out[0].0.push(b);
                }
                end(when, over, w);
            }
            Kind::Oscillator(o) => {
                let (from, to, over) = o.when.part(w);
                out[0].0.clear();
                if to > from {
                    let mut b = [0.0; BLOCK];
                    let speed = |i: usize| p[0][i] * (p[1][i] / 1200.0).exp2();
                    let mut table = o.wave.table(speed(from), rate);
                    for (i, v) in b.iter_mut().enumerate().take(to).skip(from) {
                        let f = speed(i);
                        if !w.steady && i % 16 == 0 {
                            table = o.wave.table(f, rate);
                        }
                        let x = o.turn as f32 * TURN as f32;
                        let j = (x as usize).min(TURN - 1);
                        *v = table[j] + (table[j + 1] - table[j]) * (x - j as f32);
                        o.turn += f64::from(f / rate);
                        o.turn -= o.turn.floor();
                    }
                    out[0].0.push(b);
                }
                end(&mut o.when, over, w);
            }
            Kind::Source(s) => {
                let (from, to, mut over) = s.when.part(w);
                out[0].0.clear();
                if let (Some(sound), true) = (&s.sound, to > from) {
                    over |= s.play(&sound.clone(), from..to, &mut out[0], p, rate);
                } else if s.sound.is_none() && s.when.start.is_some() && !s.when.over {
                    // Without a sound it is over when it begins.
                    over |= s
                        .when
                        .start
                        .is_some_and(|t| t * f64::from(rate) <= w.done as f64);
                }
                end(&mut s.when, over, w);
            }
            Kind::Filter(f) => {
                let n = input.0.len().max(f.past.len());
                if n == 0 || w.quiet > 400 {
                    f.past.clear();
                    out[0].0.clear();
                    return;
                }
                f.past.resize(input.0.len().max(1), [0.0; 4]);
                let input = input.mixed(f.past.len(), false);
                out[0] = Bus::silent(input.0.len());
                let at = |i: usize| {
                    factors(
                        f.how,
                        p[0][i] * (p[1][i] / 1200.0).exp2(),
                        p[2][i],
                        p[3][i],
                        rate,
                    )
                };
                let fixed = at(0);
                for ((c, o), past) in input.0.iter().zip(&mut out[0].0).zip(&mut f.past) {
                    let [mut x1, mut x2, mut y1, mut y2] = *past;
                    let mut k = fixed;
                    for i in 0..BLOCK {
                        if !w.steady && i > 0 {
                            k = at(i);
                        }
                        let y = k[0] * c[i] + k[1] * x1 + k[2] * x2 - k[3] * y1 - k[4] * y2;
                        // So small that it only slows the processor.
                        let y = if y.abs() < 1e-20 || !y.is_finite() {
                            0.0
                        } else {
                            y
                        };
                        (x2, x1, y2, y1) = (x1, c[i], y1, y);
                        o[i] = y;
                    }
                    *past = [x1, x2, y1, y2];
                }
            }
            Kind::Iir(f) => {
                let n = input.0.len().max(f.past.len());
                if n == 0 || w.quiet > 4000 {
                    f.past.clear();
                    out[0].0.clear();
                    return;
                }
                let order = f.b.len();
                f.past.resize(input.0.len().max(1), vec![0.0; order]);
                let input = input.mixed(f.past.len(), false);
                out[0] = Bus::silent(input.0.len());
                for ((c, o), z) in input.0.iter().zip(&mut out[0].0).zip(&mut f.past) {
                    for (x, y) in c.iter().zip(o) {
                        let x = f64::from(*x);
                        let v = f.b[0] * x + z[0];
                        for i in 1..order {
                            let next = z.get(i).copied().unwrap_or(0.0);
                            z[i - 1] = f.b[i] * x - f.a[i] * v + next;
                        }
                        *y = v as f32;
                    }
                }
            }
            Kind::Delay(d) => {
                d.take(input);
                if !d.ring {
                    out[0] = d.give(&p[0], rate);
                }
            }
            Kind::Pan => {
                out[0] = match input.is_silent() {
                    true => Bus::default(),
                    false => panned(input, &|i| (p[0][i] + 1.0) / 2.0, 1.0),
                };
            }
            Kind::Panner(k) => {
                if input.is_silent() {
                    out[0].0.clear();
                    return;
                }
                let v = |i: usize| p[i][0];
                let (side, loud) = k.place([v(0), v(1), v(2)], [v(3), v(4), v(5)], w.listener);
                out[0] = panned(input, &|_| (side + 90.0) / 180.0, loud);
            }
            Kind::Compressor(c) => c.work(input, p, &mut out[0], w),
            Kind::Shaper(curve) => {
                out[0] = input.clone();
                let Some(l) = curve.as_ref().filter(|l| !l.is_empty()) else {
                    return;
                };
                if out[0].is_silent() {
                    out[0] = Bus::silent(1);
                }
                let last = (l.len() - 1) as f32;
                for v in out[0].0.iter_mut().flatten() {
                    let x = ((v.clamp(-1.0, 1.0) + 1.0) / 2.0 * last).max(0.0);
                    let j = x as usize;
                    let b = l[(j + 1).min(l.len() - 1)];
                    *v = l[j] + (b - l[j]) * (x - j as f32);
                }
            }
            Kind::Convolver(c) => {
                out[0] = match c {
                    Some(c)
                        if w.quiet as usize <= c.parts.iter().map(Vec::len).max().unwrap_or(0) =>
                    {
                        c.work(input)
                    }
                    _ => Bus::default(),
                };
            }
            Kind::Splitter(_) => {
                for (i, o) in out.iter_mut().enumerate() {
                    o.0.clear();
                    o.0.extend(input.0.get(i));
                }
            }
            Kind::Merger(_) => {
                out[0].0.clear();
                if inputs.iter().any(|i| !i.is_silent()) {
                    let one = |i: &Bus| i.0.first().copied().unwrap_or([0.0; BLOCK]);
                    out[0].0.extend(inputs.iter().map(one));
                }
            }
            Kind::Analyser(a) => {
                let one = input.mixed(1, false);
                for v in &one.0[0] {
                    a.ring[a.at] = *v;
                    a.at = (a.at + 1) % LONGEST;
                }
                out[0] = input.clone();
            }
            Kind::Ear(ear, on) => {
                let mut v = [[0.0; 2]; BLOCK];
                let any = ear.take(&mut v, rate) && on.load(std::sync::atomic::Ordering::Relaxed);
                out[0].0.clear();
                if any {
                    // Most voices are the same on both sides.
                    let one = v.iter().all(|m| m[0] == m[1]);
                    for c in 0..if one { 1 } else { 2 } {
                        out[0].0.push(v.map(|m| m[c]));
                    }
                }
            }
            Kind::Mouth(pipe, at) => {
                let b = input.mixed(2, false);
                let get = |x: f64| {
                    let (i, t) = (x as usize, x.fract() as f32);
                    let one = |c: &[f32; BLOCK]| c[i] + (c[(i + 1).min(BLOCK - 1)] - c[i]) * t;
                    [one(&b.0[0]), one(&b.0[1])]
                };
                let step = f64::from(rate) / crate::voice::RATE as f64;
                let from = *at;
                let n = ((BLOCK as f64 - from) / step).ceil().max(0.0) as usize;
                pipe.put((0..n).map(|k| get(from + k as f64 * step)));
                *at = from + n as f64 * step - BLOCK as f64;
            }
            Kind::Script(s) => {
                let input = input.mixed(s.taken.len(), false);
                for (t, c) in s.taken.iter_mut().zip(&input.0) {
                    t.extend(c);
                }
                out[0].0.clear();
                if let Some(g) = s.given.front() {
                    let part = |c: &Vec<f32>| {
                        let mut b = [0.0; BLOCK];
                        if let Some(p) = c.get(s.at..s.at + BLOCK) {
                            b.copy_from_slice(p);
                        }
                        b
                    };
                    out[0].0.extend(g.iter().map(part));
                }
                s.at += BLOCK;
                if s.at >= s.size {
                    s.at = 0;
                    s.given.pop_front();
                    let none = vec![Vec::with_capacity(s.size); s.taken.len()];
                    let taken = std::mem::replace(&mut s.taken, none);
                    w.scripts.push((w.id, w.done + BLOCK as u64, taken));
                }
            }
        }
    }
}

fn end(when: &mut When, over: bool, w: &mut World) {
    if over && !when.over {
        when.over = true;
        w.ended.push(w.id);
    }
}

impl Source {
    /// True if it came to its end.
    fn play(
        &mut self,
        sound: &Sound,
        part: std::ops::Range<usize>,
        out: &mut Bus,
        p: &[Block],
        rate: f32,
    ) -> bool {
        let from = f64::from(sound.rate);
        let n = sound.len() as f64;
        if n == 0.0 {
            return true;
        }
        let speed = f64::from(p[0][0] * (p[1][0] / 1200.0).exp2());
        let step = speed * from / f64::from(rate);
        let (mut a, mut b) = (0.0, n);
        if self.looped && self.from >= 0.0 && self.to > 0.0 && self.from < self.to {
            (a, b) = (self.from * from, (self.to * from).min(n));
            if a >= b {
                (a, b) = (0.0, n);
            }
        }
        let mut at = self.at.unwrap_or_else(|| {
            let end = if self.looped { b } else { n };
            (self.offset.max(0.0) * from).min(end)
        });
        *out = Bus::silent(sound.channels.len());
        let length = self.length.map_or(f64::MAX, |l| l * from);
        let mut over = false;
        for i in part {
            if self.played >= length {
                over = true;
                break;
            }
            if self.looped {
                if at >= b && step >= 0.0 {
                    at = a + (at - b) % (b - a);
                } else if at < a && step < 0.0 {
                    at = b - (a - at) % (b - a);
                }
            } else if at >= n || at < 0.0 {
                over = true;
                break;
            }
            let j = (at as usize).min(sound.len() - 1);
            let k = (at - j as f64) as f32;
            // At the end of a turn comes its beginning.
            let next = match j + 1 {
                m if self.looped && m as f64 >= b => a as usize,
                m => m,
            };
            for (o, c) in out.0.iter_mut().zip(&sound.channels) {
                let y = c
                    .get(next)
                    .copied()
                    .unwrap_or(if k > 0.0 { 0.0 } else { c[j] });
                o[i] = c[j] + (y - c[j]) * k;
            }
            at += step;
            self.played += step.abs();
        }
        self.at = Some(at);
        over
    }
}

impl Compressor {
    fn work(&mut self, input: &Bus, p: &[Block], out: &mut Bus, w: &World) {
        let late = (0.006 * w.rate) as usize;
        if input.is_silent() && w.quiet > (late / BLOCK + 2) as u32 {
            self.late.clear();
            out.0.clear();
            // It lets go while nothing comes.
            self.held *= 0.9;
            self.reduction = self.held;
            return;
        }
        let v = |i: usize| p[i][0];
        let (threshold, knee, ratio) = (v(0), v(1), v(2));
        let slow = |t: f32| (-1.0 / (t.max(0.0001) * w.rate)).exp();
        let (attack, release) = (slow(v(3)), slow(v(4)));
        let full = Self::curve(0.0, threshold, knee, ratio);
        let makeup = 10f32.powf(-full * 0.6 / 20.0);
        while self.late.len() < input.0.len() {
            self.late.push(VecDeque::from(vec![0.0; late]));
        }
        let input = input.mixed(self.late.len(), false);
        *out = Bus::silent(self.late.len());
        for i in 0..BLOCK {
            let top = input.0.iter().fold(0.0f32, |m, c| m.max(c[i].abs()));
            let db = 20.0 * top.max(1e-6).log10();
            let want = Self::curve(db, threshold, knee, ratio) - db;
            let k = if want < self.held { attack } else { release };
            self.held = want + (self.held - want) * k;
            let gain = 10f32.powf(self.held / 20.0) * makeup;
            for ((o, c), l) in out.0.iter_mut().zip(&input.0).zip(&mut self.late) {
                l.push_back(c[i]);
                o[i] = l.pop_front().unwrap_or(0.0) * gain;
            }
        }
        self.reduction = self.held;
    }
}
