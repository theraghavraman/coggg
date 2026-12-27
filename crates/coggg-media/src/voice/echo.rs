//! Takes the loudspeaker out of what the microphone hears, so that the other
//! side of a call doesn't hear itself.
//!
//! The way from the loudspeaker to the microphone (through the system, the
//! air, and off the walls) is learned as a filter of 40 parts of 256 moments,
//! 213 thousandths of a second in all, in the frequencies: a "multidelay
//! block frequency domain adaptive filter". How fast it learns follows from
//! how much echo is thought to be left (after J.-M. Valin, "On Adjusting the
//! Learning Rate in Frequency Domain Echo Cancellation With Double-Talk"): it
//! hardly learns while the person here speaks. A second filter that is only
//! replaced by the learning one when that has proved better keeps what works.

use crate::synth::fft::Fft;

pub const BLOCK: usize = 256;
const N: usize = 2 * BLOCK;
const BINS: usize = BLOCK + 1;
const PARTS: usize = 40;
/// Lifts the high frequencies while learning, which are weak in voices.
const LIFT: f32 = 0.9;

#[derive(Clone)]
struct Spectrum {
    re: [f32; BINS],
    im: [f32; BINS],
}

impl Spectrum {
    const NONE: Spectrum = Spectrum {
        re: [0.0; BINS],
        im: [0.0; BINS],
    };

    fn of(fft: &Fft, v: &[f32; N]) -> Spectrum {
        let (mut re, mut im) = (*v, [0.0; N]);
        fft.run(&mut re, &mut im);
        let mut s = Spectrum::NONE;
        s.re.copy_from_slice(&re[..BINS]);
        s.im.copy_from_slice(&im[..BINS]);
        s
    }

    fn back(&self, fft: &Fft) -> [f32; N] {
        let (mut re, mut im) = ([0.0; N], [0.0; N]);
        for i in 0..BINS {
            (re[i], im[i]) = (self.re[i], self.im[i]);
            if i > 0 && i < BLOCK {
                (re[N - i], im[N - i]) = (self.re[i], -self.im[i]);
            }
        }
        fft.back(&mut re, &mut im);
        re
    }

    fn power(&self) -> [f32; BINS] {
        std::array::from_fn(|i| self.re[i] * self.re[i] + self.im[i] * self.im[i])
    }
}

/// `sum += a * b`
fn add_product(sum: &mut Spectrum, a: &Spectrum, b: &Spectrum) {
    for i in 0..BINS {
        sum.re[i] += a.re[i] * b.re[i] - a.im[i] * b.im[i];
        sum.im[i] += a.re[i] * b.im[i] + a.im[i] * b.re[i];
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

pub struct Echo {
    fft: Fft,
    /// The loudspeaker's last blocks, the newest at `at`.
    far: Vec<Spectrum>,
    at: usize,
    last_far: [f32; BLOCK],
    /// The filter that learns, and the one that is used.
    learns: Vec<Spectrum>,
    used: Vec<Spectrum>,
    /// Smoothed spectra of what is left and of the echo, and how they go
    /// together: from that comes `leak`, the part of the echo that is left.
    left: [f32; BINS],
    echo: [f32; BINS],
    pey: f32,
    pyy: f32,
    leak: f32,
    /// It has learned something, and how much it has heard.
    learned: bool,
    heard: f32,
    /// Which of the two filters is better, over a short and a long time.
    better: [f32; 2],
    spread: [f32; 2],
    turn: usize,
    lift: [f32; 2],
    drop: f32,
    /// What may be left of the echo, for whoever cleans up afterwards.
    pub rest: [f32; BINS],
}

impl Default for Echo {
    fn default() -> Self {
        Echo::new()
    }
}

impl Echo {
    pub fn new() -> Echo {
        Echo {
            fft: Fft::new(N),
            far: vec![Spectrum::NONE; PARTS],
            at: 0,
            last_far: [0.0; BLOCK],
            learns: vec![Spectrum::NONE; PARTS],
            used: vec![Spectrum::NONE; PARTS],
            left: [0.0; BINS],
            echo: [0.0; BINS],
            pey: 1.0,
            pyy: 1.0,
            leak: 0.0,
            learned: false,
            heard: 0.0,
            better: [0.0; 2],
            spread: [0.0; 2],
            turn: 0,
            lift: [0.0; 2],
            drop: 0.0,
            rest: [0.0; BINS],
        }
    }

    fn through(&self, filter: &[Spectrum]) -> Spectrum {
        let mut y = Spectrum::NONE;
        for (p, w) in filter.iter().enumerate() {
            add_product(&mut y, w, &self.far[(self.at + p) % PARTS]);
        }
        y
    }

    /// `near`: what the microphone heard; `far`: what the loudspeaker played
    /// at that time or a little before. What is left when the echo is gone.
    pub fn work(&mut self, near: &[f32; BLOCK], far: &[f32; BLOCK]) -> [f32; BLOCK] {
        // In the size of 16-bit sound, which the small numbers below are for.
        let mut lift = |v: &[f32; BLOCK], i: usize| -> [f32; BLOCK] {
            v.map(|v| {
                let v = v * 32768.0;
                let o = v - LIFT * self.lift[i];
                self.lift[i] = v;
                o
            })
        };
        let (near, far) = (lift(near, 0), lift(far, 1));

        let mut both = [0.0; N];
        both[..BLOCK].copy_from_slice(&self.last_far);
        both[BLOCK..].copy_from_slice(&far);
        self.last_far = far;
        self.at = (self.at + PARTS - 1) % PARTS;
        self.far[self.at] = Spectrum::of(&self.fft, &both);
        let sxx = dot(&far, &far);

        // Learn from the last block's error, which `learn` left behind.
        let tail = |y: [f32; N]| -> [f32; BLOCK] { std::array::from_fn(|i| y[BLOCK + i]) };
        let by_used = tail(self.through(&self.used).back(&self.fft));
        let by_learning = tail(self.through(&self.learns).back(&self.fft));
        let minus = |y: &[f32; BLOCK]| -> [f32; BLOCK] { std::array::from_fn(|i| near[i] - y[i]) };
        let (mut out, e) = (minus(&by_used), minus(&by_learning));
        let (sff, mut see) = (dot(&out, &out), dot(&e, &e));
        let apart: f32 = by_used
            .iter()
            .zip(&by_learning)
            .map(|(a, b)| (a - b) * (a - b))
            .sum::<f32>()
            + 10.0;

        // Is the learning filter better by now, and is that no accident?
        let gain = sff - see;
        for (i, slow) in [0.4f32, 0.15].into_iter().enumerate() {
            self.better[i] = (1.0 - slow) * self.better[i] + slow * gain;
            self.spread[i] =
                (1.0 - slow) * (1.0 - slow) * self.spread[i] + slow * slow * sff * apart;
        }
        let sure = |g: f32, v: f32, k: f32| g * g.abs() > k * v;
        let mut e = e;
        let mut y = by_learning;
        if sure(gain, sff * apart, 1.0)
            || sure(self.better[0], self.spread[0], 0.5)
            || sure(self.better[1], self.spread[1], 0.25)
        {
            self.used.clone_from(&self.learns);
            (self.better, self.spread) = ([0.0; 2], [0.0; 2]);
            // From one to the other without a step.
            for i in 0..BLOCK {
                let t = i as f32 / BLOCK as f32;
                out[i] = out[i] * (1.0 - t) + e[i] * t;
            }
        } else if sure(-gain, sff * apart, 4.0)
            || sure(-self.better[0], self.spread[0], 4.0)
            || sure(-self.better[1], self.spread[1], 4.0)
        {
            // It went the wrong way: back to what works.
            self.learns.clone_from(&self.used);
            (self.better, self.spread) = ([0.0; 2], [0.0; 2]);
            (e, y, see) = (out, by_used, sff);
        }

        let mut padded = [0.0; N];
        padded[BLOCK..].copy_from_slice(&e);
        let es = Spectrum::of(&self.fft, &padded);
        padded[BLOCK..].copy_from_slice(&y);
        let ys = Spectrum::of(&self.fft, &padded);
        let (ef, yf) = (es.power(), ys.power());
        let syy = dot(&y, &y);
        let sey = dot(&e, &y);

        // How much the error's loudness follows the echo's says how much of
        // the echo is still in it.
        let smooth = BLOCK as f32 / 48_000.0 / 0.4;
        let (mut pey, mut pyy) = (0.0f32, 0.0f32);
        for i in 0..BINS {
            let (de, dy) = (ef[i] - self.left[i], yf[i] - self.echo[i]);
            pey += de * dy;
            pyy += dy * dy;
            self.left[i] += smooth * (ef[i] - self.left[i]);
            self.echo[i] += smooth * (yf[i] - self.echo[i]);
        }
        let pyy = pyy.sqrt();
        let pey = if pyy > 0.0 { pey / pyy } else { 0.0 };
        let base = 2.0 * BLOCK as f32 / 48_000.0;
        let a = (base * syy).min(base * see) / see.max(1.0);
        let a = a.min(0.2);
        self.pey = (1.0 - a) * self.pey + a * pey;
        self.pyy = ((1.0 - a) * self.pyy + a * pyy).max(1.0);
        self.pey = self.pey.clamp(0.005 * self.pyy, self.pyy);
        self.leak = self.pey / self.pyy;

        // The part of what is left that is echo.
        let mut part = (0.0001 * sxx + 3.0 * self.leak * syy) / see.max(1.0);
        part = part.max(sey * sey / (1.0 + see * syy)).min(0.5);
        if !self.learned && self.heard > PARTS as f32 && self.leak * syy > 0.03 * syy {
            self.learned = true;
        }
        let quiet = sxx < BLOCK as f32 * 100.0;
        let mut step = [0.0f32; BINS];
        if self.learned {
            for i in 0..BINS {
                let r = (self.leak * yf[i]).min(0.5 * (ef[i] + 1.0));
                let r = 0.7 * r + 0.3 * part * (ef[i] + 1.0);
                step[i] = 1.5 * r / (ef[i] + 1.0);
            }
        } else if !quiet {
            // At first: by how loud both are.
            let s = (0.25 * sxx).min(0.25 * see) / see.max(1.0);
            step.fill(s * 2.0);
            self.heard += s * 4.0;
        }

        // Each part goes against the error.
        if !quiet {
            // A part that has much of the echo in it learns faster.
            let mut share: [f32; PARTS] =
                std::array::from_fn(|p| (1.0 + self.learns[p].power().iter().sum::<f32>()).sqrt());
            let most = share.iter().fold(1.0f32, |a, b| a.max(*b));
            share.iter_mut().for_each(|s| *s += 0.1 * most);
            let all: f32 = share.iter().sum();
            let mut loud = [1000.0f32; BINS];
            for (p, share) in share.iter_mut().enumerate() {
                *share /= all;
                let x = &self.far[(self.at + p) % PARTS];
                for (i, loud) in loud.iter_mut().enumerate() {
                    *loud += *share * (x.re[i] * x.re[i] + x.im[i] * x.im[i]);
                }
            }
            for (p, share) in share.iter().enumerate() {
                let x = &self.far[(self.at + p) % PARTS];
                let w = &mut self.learns[p];
                let step: [f32; BINS] = std::array::from_fn(|i| step[i] * share / loud[i]);
                for (i, step) in step.iter().enumerate() {
                    w.re[i] += step * (x.re[i] * es.re[i] + x.im[i] * es.im[i]);
                    w.im[i] += step * (x.re[i] * es.im[i] - x.im[i] * es.re[i]);
                }
            }
            // A filter is only as long as a block: what goes beyond is an
            // artefact. One part is put right each time, and the first.
            self.turn = (self.turn + 1) % PARTS;
            for p in [0, self.turn] {
                let mut t = self.learns[p].back(&self.fft);
                t[BLOCK..].fill(0.0);
                self.learns[p] = Spectrum::of(&self.fft, &t);
            }
        }

        // For the cleaning: with the used filter's echo.
        let share = (2.0 * self.leak).min(1.0);
        for (i, yf) in yf.iter().enumerate() {
            self.rest[i] = if self.learned || self.heard > 0.0 {
                share * yf
            } else {
                0.0
            };
        }
        if !out.iter().all(|v| v.is_finite()) || see > 1e18 {
            *self = Echo::new();
            return [0.0; BLOCK];
        }
        out.map(|v| {
            self.drop = v + LIFT * self.drop;
            self.drop / 32768.0
        })
    }
}
