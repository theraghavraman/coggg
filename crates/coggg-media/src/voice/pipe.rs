//! Sound on its way: one maker puts it in, and each listener takes it out at
//! their own pace. Makers and listeners have clocks of their own (a
//! microphone's, a loudspeaker's, the network's), so a listener who falls
//! behind hurries a little, and one who gets too close waits.

use super::{RATE, TEN};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

/// What is kept for those who are late.
const KEPT: usize = RATE / 2;
/// How far behind the newest moment a listener likes to be.
const BEHIND: f64 = (2 * TEN) as f64;

pub type Moment = [f32; 2];

#[derive(Default)]
struct State {
    values: VecDeque<Moment>,
    /// The number of the moment after the last.
    end: u64,
    over: bool,
}

#[derive(Default)]
pub struct Pipe(Mutex<State>);

impl Pipe {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn put(&self, v: impl IntoIterator<Item = Moment>) {
        let mut s = self.state();
        let before = s.values.len();
        s.values.extend(v);
        s.end += (s.values.len() - before) as u64;
        let more = s.values.len().saturating_sub(KEPT);
        s.values.drain(..more);
    }

    /// Nothing more comes.
    pub fn finish(&self) {
        self.state().over = true;
    }

    pub fn is_over(&self) -> bool {
        self.state().over
    }

    /// Moments that ever went in.
    pub fn end(&self) -> u64 {
        self.state().end
    }

    pub fn listen(self: &Arc<Pipe>) -> Ear {
        Ear {
            pipe: self.clone(),
            at: None,
        }
    }
}

/// One who listens.
pub struct Ear {
    pipe: Arc<Pipe>,
    /// The moment that comes next, which may be between two.
    at: Option<f64>,
}

impl Ear {
    pub fn pipe(&self) -> &Arc<Pipe> {
        &self.pipe
    }

    /// The next moments at `rate` a second. Where there are none, silence:
    /// `false` if it was all silence.
    pub fn take(&mut self, out: &mut [Moment], rate: f32) -> bool {
        out.fill([0.0; 2]);
        let mut step = RATE as f64 / f64::from(rate.max(1.0));
        let s = self.pipe.state();
        let (first, end) = (s.end - s.values.len() as u64, s.end as f64);
        let need = out.len() as f64 * step;
        let mut at = match self.at {
            Some(a) => a,
            // Not before there is something to go on with.
            None if end - need - BEHIND < first as f64 => return false,
            None => (end - need - BEHIND).floor(),
        };
        let left = end - at - need;
        if left > BEHIND * 5.0 {
            at = (end - need - BEHIND).floor();
        } else if left > BEHIND * 2.0 {
            step *= 1.005;
        } else if left < BEHIND / 4.0 && at.fract() == 0.0 && left > 0.0 {
            step *= 0.998;
        }
        at = at.max(first as f64);
        let mut any = false;
        for o in out.iter_mut() {
            let (i, t) = (at as u64, at.fract() as f32);
            let get = |i: u64| s.values.get((i - first) as usize);
            let Some(a) = get(i) else {
                // It ran dry: begin anew once there is enough.
                self.at = None;
                return any;
            };
            let b = if t == 0.0 { a } else { get(i + 1).unwrap_or(a) };
            *o = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            any = true;
            at += step;
        }
        // Back to whole moments when the pace is even again.
        if step == 1.0 {
            at = at.round();
        }
        self.at = Some(at);
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(from: usize, n: usize) -> Vec<Moment> {
        (from..from + n).map(|i| [i as f32, -(i as f32)]).collect()
    }

    #[test]
    fn each_listener_gets_all_of_it() {
        let p = Arc::new(Pipe::default());
        let (mut a, mut b) = (p.listen(), p.listen());
        let mut got = [Vec::new(), Vec::new()];
        for i in 0..50 {
            p.put(ramp(i * TEN, TEN));
            for (e, g) in [&mut a, &mut b].into_iter().zip(&mut got) {
                let mut out = [[0.0; 2]; TEN];
                if e.take(&mut out, 48000.0) {
                    g.extend(out);
                }
            }
        }
        assert_eq!(got[0], got[1]);
        assert!(got[0].len() > 40 * TEN);
        // Nothing is missing and nothing comes twice.
        assert!(got[0].windows(2).all(|w| w[1][0] - w[0][0] == 1.0));
    }

    #[test]
    fn clocks_that_differ_stay_together() {
        // A listener that is one in a thousand too slow, or too fast, for a minute.
        for take in [TEN - 1, TEN + 1] {
            let p = Arc::new(Pipe::default());
            let mut e = p.listen();
            let mut gaps = 0;
            for i in 0..6000 {
                p.put(ramp(i * TEN, TEN));
                let mut out = vec![[0.0; 2]; take];
                if !e.take(&mut out, 48000.0) && i > 10 {
                    gaps += 1;
                }
                if let Some(at) = e.at {
                    assert!(p.end() as f64 - at < 6.0 * BEHIND);
                }
            }
            assert!(gaps < 60, "{gaps}");
        }
    }

    #[test]
    fn another_rate() {
        let p = Arc::new(Pipe::default());
        let mut e = p.listen();
        let tone = |i: usize| (i as f32 * 440.0 * std::f32::consts::TAU / 48000.0).sin();
        let mut got = Vec::new();
        for i in 0..100 {
            p.put((i * TEN..(i + 1) * TEN).map(|i| [tone(i); 2]));
            let mut out = [[0.0; 2]; 441];
            if e.take(&mut out, 44100.0) {
                got.extend(out.map(|v| v[0]));
            }
        }
        let ups = got.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        let want = got.len() as f32 / 44100.0 * 440.0;
        assert!((ups as f32 - want).abs() < 3.0, "{ups} {want}");
    }
}
