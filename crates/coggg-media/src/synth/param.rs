//! A value of a node that changes with time: `AudioParam`.

use super::{Block, BLOCK};

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Set(f32),
    Linear(f32),
    Exponential(f32),
    /// Towards a value, with a time constant.
    Target(f32, f64),
    /// Through these values, in so many seconds.
    Curve(Vec<f32>, f64),
}

#[derive(Clone, Debug)]
struct Event {
    at: f64,
    how: Change,
    /// For [`Change::Target`]: the value it began with.
    from: Option<f32>,
}

#[derive(Clone, Debug)]
pub struct Param {
    value: f32,
    range: (f32, f32),
    /// One value for each block is enough.
    pub coarse: bool,
    events: Vec<Event>,
    /// Outputs of nodes that are added: node and output.
    pub inputs: Vec<(u32, usize)>,
}

impl Param {
    pub fn new(value: f32, min: f32, max: f32) -> Param {
        Param {
            value,
            range: (min, max),
            coarse: false,
            events: Vec::new(),
            inputs: Vec::new(),
        }
    }

    pub fn coarse(value: f32, min: f32, max: f32) -> Param {
        Param {
            coarse: true,
            ..Param::new(value, min, max)
        }
    }

    pub fn now(&self) -> f32 {
        self.value.clamp(self.range.0, self.range.1)
    }

    /// `param.value = …`
    pub fn set(&mut self, value: f32, now: f64) {
        self.value = value;
        if !self.events.is_empty() {
            self.add(now, Change::Set(value), now);
        }
    }

    pub fn add(&mut self, at: f64, how: Change, now: f64) {
        let at = at.max(now);
        if self.events.is_empty() && matches!(how, Change::Linear(_) | Change::Exponential(_)) {
            // It begins from what the value is now.
            self.events.push(Event {
                at: now,
                how: Change::Set(self.value),
                from: None,
            });
        }
        let i = self.events.partition_point(|e| e.at <= at);
        let new = Event {
            at,
            how,
            from: None,
        };
        // One of the same kind at the same time takes its place.
        let same = |e: &Event| {
            e.at == at && std::mem::discriminant(&e.how) == std::mem::discriminant(&new.how)
        };
        match self.events[..i].iter().rposition(same) {
            Some(k) => self.events[k] = new,
            None => self.events.insert(i, new),
        }
        // What was worked out for later ones may be wrong now.
        let from = i.min(self.events.len() - 1);
        self.events[from..].iter_mut().for_each(|e| e.from = None);
    }

    /// Whether a curve is in the way of something at `at` that takes `len`.
    pub fn overlaps(&self, at: f64, len: f64) -> bool {
        self.events.iter().any(|e| match &e.how {
            Change::Curve(_, d) => at < e.at + d && at + len > e.at || at == e.at,
            _ => len > 0.0 && e.at > at && e.at < at + len,
        })
    }

    pub fn in_curve(&self, at: f64) -> bool {
        self.events.iter().any(|e| match &e.how {
            Change::Curve(_, d) => e.at <= at && at < e.at + d,
            _ => false,
        })
    }

    pub fn cancel(&mut self, at: f64) {
        self.events.retain(|e| match &e.how {
            Change::Curve(_, d) => e.at + d <= at,
            _ => e.at < at,
        });
    }

    /// Stop where it is at `at`.
    pub fn hold(&mut self, at: f64) {
        let value = self.at(at);
        let next = self
            .events
            .iter()
            .find(|e| e.at > at)
            .map(|e| e.how.clone());
        self.events.retain(|e| e.at <= at);
        let how = match next {
            Some(Change::Linear(_)) => Change::Linear(value),
            Some(Change::Exponential(_)) => Change::Exponential(value),
            _ => Change::Set(value),
        };
        if !self.events.is_empty() || matches!(how, Change::Set(_)) {
            self.events.push(Event {
                at,
                how,
                from: None,
            });
        }
    }

    /// The value at a time that isn't before the last one asked for.
    fn at(&mut self, t: f64) -> f32 {
        let n = self.events.partition_point(|e| e.at <= t);
        if n == 0 {
            return self.value;
        }
        for i in 0..n {
            if matches!(self.events[i].how, Change::Target(..)) && self.events[i].from.is_none() {
                let at = self.events[i].at;
                let from = if i == 0 {
                    self.value
                } else {
                    self.after(i - 1, at, false)
                };
                self.events[i].from = Some(from);
            }
        }
        self.after(n - 1, t, true)
    }

    /// The value at `t`, after the event `i`, on the way to the next one if
    /// `ahead`.
    fn after(&self, i: usize, t: f64, ahead: bool) -> f32 {
        let e = &self.events[i];
        let next = self.events.get(i + 1).filter(|_| ahead);
        let (mut from, mut value) = (e.at, 0.0);
        match &e.how {
            Change::Set(v) | Change::Linear(v) | Change::Exponential(v) => value = *v,
            Change::Target(v, tau) => {
                let start = e.from.unwrap_or(self.value);
                let k = if *tau > 0.0 {
                    (-(t - e.at) / tau).exp()
                } else {
                    0.0
                };
                value = v + (start - v) * k as f32;
                if next.is_some_and(|n| matches!(n.how, Change::Linear(_) | Change::Exponential(_)))
                {
                    value = start;
                } else {
                    return value;
                }
            }
            Change::Curve(l, d) => {
                let last = l.last().copied().unwrap_or(value);
                if t >= e.at + d || l.len() < 2 {
                    (from, value) = (e.at + d, last);
                } else {
                    let k = (t - e.at) / d * (l.len() - 1) as f64;
                    let j = (k as usize).min(l.len() - 2);
                    return l[j] + (l[j + 1] - l[j]) * (k - j as f64) as f32;
                }
            }
        }
        match next.map(|n| (n.at, &n.how)) {
            Some((to, Change::Linear(v))) if to > from => {
                value + (v - value) * ((t - from) / (to - from)) as f32
            }
            Some((to, Change::Exponential(v))) if to > from => {
                if value * v > 0.0 {
                    value * (v / value).powf(((t - from) / (to - from)) as f32)
                } else {
                    value
                }
            }
            _ => value,
        }
    }

    /// The values of a block that begins at `t`; whether they are all the
    /// same. `more` is what comes from connected nodes.
    pub fn fill(&mut self, t: f64, step: f64, more: Option<&Block>, out: &mut Block) -> bool {
        let (min, max) = self.range;
        let mut same = true;
        if self.events.is_empty() || self.coarse {
            self.value = self.at(t);
            *out = [self.value; BLOCK];
        } else {
            for (i, v) in out.iter_mut().enumerate() {
                *v = self.at(t + i as f64 * step);
            }
            self.value = out[BLOCK - 1];
            same = out.iter().all(|v| *v == out[0]);
        }
        if let Some(m) = more {
            if self.coarse {
                *out = [out[0] + m[0]; BLOCK];
            } else {
                out.iter_mut().zip(m).for_each(|(o, m)| *o += m);
                same = false;
            }
        }
        for v in out.iter_mut() {
            *v = if v.is_nan() {
                min.max(0.0)
            } else {
                v.clamp(min, max)
            };
        }
        // What is over isn't needed any more, but for the last.
        let end = t + BLOCK as f64 * step;
        let over = self.events.partition_point(|e| e.at <= end);
        if over > 1 {
            self.events.drain(..over - 1);
        }
        if let [Event {
            how: Change::Set(v),
            at,
            ..
        }] = self.events[..]
        {
            if at <= t {
                self.value = v;
                self.events.clear();
            }
        }
        same
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(p: &mut Param, blocks: usize) -> Vec<f32> {
        let step = 1.0 / 1000.0;
        let mut all = Vec::new();
        for b in 0..blocks {
            let mut out = [0.0; BLOCK];
            p.fill((b * BLOCK) as f64 * step, step, None, &mut out);
            all.extend(out);
        }
        all
    }

    #[test]
    fn ramps_targets_and_curves() {
        let mut p = Param::new(1.0, -10.0, 10.0);
        p.add(0.1, Change::Set(0.0), 0.0);
        p.add(0.2, Change::Linear(2.0), 0.0);
        p.add(0.4, Change::Exponential(8.0), 0.0);
        p.add(0.5, Change::Target(0.0, 0.05), 0.0);
        p.add(0.8, Change::Curve(vec![1.0, 3.0, 1.0], 0.1), 0.0);
        let v = run(&mut p, 8);
        let near = |i: usize, w: f32| assert!((v[i] - w).abs() < 0.02, "{i}: {} not {w}", v[i]);
        near(50, 1.0);
        near(100, 0.0);
        near(150, 1.0);
        near(200, 2.0);
        near(300, 4.0);
        near(400, 8.0);
        near(499, 8.0);
        near(550, 8.0 * (-1.0f32).exp());
        near(850, 3.0);
        near(950, 1.0);
        assert_eq!(p.now(), 1.0);
    }

    #[test]
    fn a_ramp_without_a_beginning_begins_now_and_can_be_held() {
        let mut p = Param::new(0.0, -10.0, 10.0);
        p.add(0.2, Change::Linear(2.0), 0.0);
        p.hold(0.1);
        let v = run(&mut p, 2);
        assert!((v[50] - 0.5).abs() < 0.02 && (v[99] - 1.0).abs() < 0.03);
        assert!((v[200] - 1.0).abs() < 0.01);
        let mut p = Param::new(3.0, 0.0, 10.0);
        p.add(0.1, Change::Set(5.0), 0.0);
        p.cancel(0.05);
        assert_eq!(run(&mut p, 2)[200], 3.0);
        p.set(20.0, 0.3);
        assert_eq!(p.now(), 10.0);
    }
}
