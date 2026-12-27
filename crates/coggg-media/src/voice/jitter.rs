//! From packets to an even stream. Packets of a voice come at uneven times,
//! in the wrong order, twice or never. They wait here a little, just so long
//! that most of them are there in time: how long follows from how uneven they
//! came in the last seconds. The waiting gets longer or shorter while
//! somebody listens, by a pitch period more or less now and then, which
//! nobody hears. What never comes is made up from what was before it, or
//! taken from the next packet, which may have a small copy.

use super::{RATE, TEN};
use crate::film::Pcm;
use opus_pure::OpusDecoder;
use std::collections::{BTreeMap, VecDeque};

/// How a packet is packed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Opus,
    /// G.711, for telephones: 8000 values a second.
    MuLaw,
    ALaw,
}

impl How {
    /// Moments at 48 kHz for each tick of the packets' clock.
    pub fn tick(self) -> i64 {
        match self {
            How::Opus => 1,
            How::MuLaw | How::ALaw => 6,
        }
    }
}

struct Packet {
    how: How,
    time: i64,
    bytes: Vec<u8>,
}

/// Most packets that wait: a second and more of the smallest ones.
const MOST: usize = 400;
const LEAST_WAIT: f64 = 20.0;
const MOST_WAIT: f64 = 400.0;
/// So long something is made up where nothing comes, in moments.
const MADE_UP: usize = RATE / 8;

pub struct Jitter {
    /// By their numbers, which go on after 65535.
    packets: BTreeMap<i64, Packet>,
    decoder: Option<OpusDecoder>,
    /// Unpacked and not taken yet.
    ready: VecDeque<f32>,
    /// The number and time that come next, once it has begun.
    next: Option<(i64, i64)>,
    /// When each packet came against when it was made, in thousandths of a
    /// second, for the last ones.
    came: VecDeque<f64>,
    /// How long to wait.
    pub wait: f64,
    /// How much waits, smoothed.
    level: f64,
    begun: bool,
    missing: usize,
    /// For a gentle end where nothing comes, and a gentle beginning after.
    fade: f32,
    /// Moments since the last change of speed.
    calm: usize,
    /// The least time any packet took lately.
    pub stats: Stats,
}

/// For `getStats`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub packets: u64,
    pub bytes: u64,
    pub lost: u64,
    pub late: u64,
    /// Moments given in all, and those that were made up.
    pub given: u64,
    pub made_up: u64,
    /// As RTP has it, in seconds.
    pub jitter: f64,
    /// The sum of the squares of all values, times how long they are.
    pub energy: f64,
    pub loud: f32,
}

impl Default for Jitter {
    fn default() -> Self {
        Jitter::new()
    }
}

impl Jitter {
    pub fn new() -> Jitter {
        Jitter {
            packets: BTreeMap::new(),
            decoder: None,
            ready: VecDeque::new(),
            next: None,
            came: VecDeque::new(),
            wait: 40.0,
            level: 0.0,
            begun: false,
            missing: 0,
            fade: 1.0,
            calm: 0,
            stats: Stats::default(),
        }
    }

    /// A packet has come, `now` thousandths of a second after any beginning.
    /// `number` and `time` (in ticks of its clock) go on without end.
    pub fn put(&mut self, how: How, number: i64, time: i64, bytes: Vec<u8>, now: f64) {
        let time = time.wrapping_mul(how.tick());
        self.stats.packets += 1;
        self.stats.bytes += bytes.len() as u64;
        // Far from what was before: the other side has begun anew.
        let far = self
            .next
            .is_some_and(|(n, t)| (number - n).abs() > 3000 || (time - t).abs() > 20 * RATE as i64);
        if far {
            self.packets.clear();
            self.came.clear();
            (self.next, self.begun) = (None, false);
        }
        let took = now - time as f64 / 48.0;
        if let Some(last) = self.came.back() {
            let d = (took - last).abs() / 1000.0;
            self.stats.jitter += (d - self.stats.jitter) / 16.0;
        }
        self.came.push_back(took);
        if self.came.len() > 250 {
            self.came.pop_front();
        }
        self.choose_wait();
        if self.next.is_some_and(|(n, _)| number < n) {
            self.stats.late += 1;
            return;
        }
        if self.packets.len() < MOST {
            self.packets
                .entry(number)
                .or_insert(Packet { how, time, bytes });
        }
    }

    /// As long as 99 of 100 packets need, and a little more.
    fn choose_wait(&mut self) {
        let mut all: Vec<f64> = self.came.iter().copied().collect();
        all.sort_by(f64::total_cmp);
        let least = all.first().copied().unwrap_or(0.0);
        let most = all.get(all.len() * 99 / 100).copied().unwrap_or(least);
        let want = (most - least + 10.0).clamp(LEAST_WAIT, MOST_WAIT);
        // Longer at once, shorter slowly.
        self.wait = if want > self.wait {
            want
        } else {
            self.wait + (want - self.wait) * 0.02
        };
    }

    /// How much sound waits, in thousandths of a second.
    fn waiting(&self) -> f64 {
        let ready = self.ready.len() as f64 / 48.0;
        let Some((_, last)) = self.packets.last_key_value() else {
            return ready;
        };
        let from = match self.next {
            Some((_, t)) => t,
            None => self.packets.first_key_value().map_or(0, |p| p.1.time),
        };
        let long = length(last.how, &last.bytes) as i64;
        // Where nobody spoke, nothing was sent: that isn't waiting.
        let packed = (last.time + long - from).min(self.packets.len() as i64 * long.max(1) * 2);
        ready + packed.max(0) as f64 / 48.0
    }

    /// The next ten thousandths of a second.
    pub fn take(&mut self) -> [f32; TEN] {
        let waiting = self.waiting();
        self.level += (waiting - self.level) * 0.1;
        if !self.begun {
            if self.packets.is_empty() || waiting < self.wait.min(MOST_WAIT) {
                return [0.0; TEN];
            }
            self.begun = true;
            self.level = waiting;
            self.next = self.packets.first_key_value().map(|(n, p)| (*n, p.time));
        }
        self.calm += TEN;
        // Somewhat more than needed is looked at when the speed changes.
        let need = if self.calm > RATE / 10 { 3 * TEN } else { TEN };
        while self.ready.len() < need {
            if !self.unpack() {
                break;
            }
        }
        if self.calm > RATE / 10 && self.ready.len() >= 3 * TEN {
            if self.level > self.wait + 25.0 {
                // Far too much: several times in a row.
                let hurry = self.level > self.wait + 120.0;
                if self.change(true) {
                    self.calm = if hurry { RATE / 10 - TEN } else { 0 };
                }
            } else if self.level < self.wait - 15.0
                && self.level < self.wait * 0.7
                && self.change(false)
            {
                self.calm = 0;
            }
        }
        while self.ready.len() < TEN {
            self.make_up();
        }
        let mut out = [0.0; TEN];
        for (o, v) in out.iter_mut().zip(self.ready.drain(..TEN)) {
            *o = if v.is_finite() {
                v.clamp(-1.0, 1.0)
            } else {
                0.0
            };
        }
        let sum: f32 = out.iter().map(|v| v * v).sum();
        self.stats.given += TEN as u64;
        self.stats.energy += f64::from(sum) / RATE as f64;
        self.stats.loud = (sum / TEN as f32).sqrt().max(self.stats.loud * 0.9);
        out
    }

    fn decoder(&mut self) -> Option<&mut OpusDecoder> {
        if self.decoder.is_none() {
            // Two channels are mixed to one.
            self.decoder = OpusDecoder::new(RATE as i32, 1).ok();
        }
        self.decoder.as_mut()
    }

    /// Unpack what comes next. `false` if nothing is there for it.
    fn unpack(&mut self) -> bool {
        let Some((number, time)) = self.next else {
            return false;
        };
        let Some((first, p)) = self.packets.first_key_value() else {
            return false;
        };
        let (first, at, how) = (*first, p.time, p.how);
        if first > number {
            // One or more never came, but later ones did.
            let gap = (at - time).clamp(0, RATE as i64 / 4) as usize;
            let lost = (first - number) as u64;
            // It may still come if there is time.
            let there = (self.ready.len() as f64) / 48.0;
            if there >= 10.0 && self.waiting() < self.wait {
                return false;
            }
            self.stats.lost += lost;
            let one = length(how, &p.bytes).max(TEN / 4);
            let bytes = p.bytes.clone();
            let before = gap.saturating_sub(one);
            self.conceal(before);
            // The last of them may have a copy in the packet after it.
            let mut v = vec![0.0; one.max(gap.min(one))];
            let copied = how == How::Opus
                && gap >= one
                && self
                    .decoder()
                    .is_some_and(|d| d.decode_fec(&bytes, one, &mut v).is_ok());
            if copied {
                self.stats.made_up += one as u64;
                self.push(&v);
            } else {
                self.conceal(gap - before);
            }
            self.next = Some((first, at));
            return true;
        }
        let gap = at - time;
        if gap > 0 {
            // Its sender was silent. This was how long, if it is known.
            let there = self.ready.len() as i64;
            let quiet = (gap - self.missing as i64 - there).clamp(0, RATE as i64 / 50);
            self.ready.extend(std::iter::repeat_n(0.0, quiet as usize));
        }
        let Some((_, p)) = self.packets.pop_first() else {
            return false;
        };
        let v = match p.how {
            How::Opus => {
                let mut v = vec![0.0; opus_pure::MAX_PACKET_SAMPLES];
                let n = self
                    .decoder()
                    .and_then(|d| d.decode(&p.bytes, v.len(), &mut v).ok());
                v.truncate(n.unwrap_or(0));
                v
            }
            h => telephone(h, &p.bytes),
        };
        self.missing = 0;
        self.next = Some((first + 1, at + v.len() as i64));
        self.push(&v);
        true
    }

    fn push(&mut self, v: &[f32]) {
        for v in v {
            self.fade = (self.fade + 1.0 / 240.0).min(1.0);
            self.ready.push_back(v * self.fade);
        }
    }

    /// Go on for `n` moments without a packet.
    fn conceal(&mut self, n: usize) {
        self.stats.made_up += n as u64;
        // The decoder makes up whole pieces of 2.5 thousandths of a second.
        let piece = RATE / 400;
        let mut v = vec![0.0; n.div_ceil(piece) * piece];
        for p in v.chunks_mut(2 * TEN) {
            let n = p.len();
            let made = self.decoder.as_mut().and_then(|d| d.decode(&[], n, p).ok());
            if made.is_none() {
                p.fill(0.0);
            }
        }
        v.truncate(n);
        self.push(&v);
    }

    /// Nothing is there at all: go on for a while, ever quieter.
    fn make_up(&mut self) {
        self.missing += TEN;
        if self.missing > MADE_UP {
            // A new beginning when something comes, with its waiting time.
            if self.packets.is_empty() {
                self.begun = false;
                if let Some((n, t)) = self.next {
                    self.next = Some((n, t));
                }
            }
            self.stats.made_up += TEN as u64;
            self.ready.extend([0.0; TEN]);
            self.fade = 0.0;
            return;
        }
        let from = self.ready.len();
        self.conceal(TEN);
        let k = 1.0 - self.missing as f32 / MADE_UP as f32;
        self.ready.range_mut(from..).for_each(|v| *v *= k);
        self.fade = self.fade.min(k);
    }

    /// Leave out a period of the voice, or say one twice. `false` where the
    /// voice has none just now.
    fn change(&mut self, shorter: bool) -> bool {
        let v: Vec<f32> = self.ready.iter().take(3 * TEN).copied().collect();
        // Periods of 70 to 400 a second, compared over ten thousandths.
        let power = |v: &[f32]| v.iter().map(|v| v * v).sum::<f32>();
        let a = &v[..TEN];
        let pa = power(a);
        let (mut best, mut at) = (0.0f32, 2 * TEN / 3);
        for lag in (120..=690).step_by(3) {
            let b = &v[lag..lag + TEN];
            let dot: f32 = a.iter().zip(b).map(|(a, b)| a * b).sum();
            let like = dot / (pa * power(b)).sqrt().max(1e-9);
            if like > best {
                (best, at) = (like, lag);
            }
        }
        let quiet = pa / (TEN as f32) < 1e-6;
        if best < 0.7 && !quiet {
            return false;
        }
        let blend = |a: f32, b: f32, i: usize| {
            let t = i as f32 / TEN as f32;
            a * (1.0 - t) + b * t
        };
        let new: Vec<f32> = if shorter {
            // From now to a period later, softly.
            (0..TEN)
                .map(|i| blend(v[i], v[at + i], i))
                .chain(v[at + TEN..].iter().copied())
                .collect()
        } else {
            // This period, then back to its beginning.
            v[..at]
                .iter()
                .copied()
                .chain((0..TEN).map(|i| blend(v[at + i], v[i], i)))
                .chain(v[TEN..].iter().copied())
                .collect()
        };
        self.ready.drain(..v.len());
        for v in new.into_iter().rev() {
            self.ready.push_front(v);
        }
        let by = at as f64 / 48.0;
        self.level += if shorter { -by } else { by };
        true
    }
}

/// How many moments a packet has.
fn length(how: How, bytes: &[u8]) -> usize {
    match how {
        How::Opus => crate::ogg::opus_length(bytes).unwrap_or(960).clamp(0, 5760) as usize,
        _ => bytes.len() * 6,
    }
}

/// G.711 at 48 kHz.
fn telephone(how: How, bytes: &[u8]) -> Vec<f32> {
    let kind = match how {
        How::ALaw => Pcm::ALaw,
        _ => Pcm::MuLaw,
    };
    let one = |b: &u8| crate::system::value(kind, &[*b]);
    let v: Vec<f32> = bytes.iter().map(one).collect();
    let mut out = Vec::with_capacity(v.len() * 6);
    for (i, a) in v.iter().enumerate() {
        let b = v.get(i + 1).unwrap_or(a);
        out.extend((0..6).map(|k| a + (b - a) * k as f32 / 6.0));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::tests::voice;
    use super::*;
    use opus_pure::{Application, OpusEncoder};

    const PIECE: usize = 2 * TEN;

    fn packed(v: &[f32]) -> Vec<Vec<u8>> {
        let mut e = OpusEncoder::new(RATE as i32, 1, Application::Voip).unwrap();
        e.bitrate_bps = 32000;
        e.use_inband_fec = true;
        e.packet_loss_perc = 15;
        v.chunks_exact(PIECE)
            .map(|c| {
                let mut b = [0; 1500];
                let n = e.encode(c, PIECE, &mut b).unwrap();
                b[..n].to_vec()
            })
            .collect()
    }

    struct Dice(u32);
    impl Dice {
        fn roll(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            f64::from(self.0) / f64::from(u32::MAX)
        }
    }

    /// Play a call: each packet takes as long as `takes` says, or never comes.
    fn call(
        v: &[f32],
        mut takes: impl FnMut(usize) -> Option<f64>,
    ) -> (Vec<f32>, Jitter, Vec<f64>) {
        let mut mail: Vec<(f64, usize, Vec<u8>)> = packed(v)
            .into_iter()
            .enumerate()
            .filter_map(|(i, b)| Some((i as f64 * 20.0 + takes(i)?, i, b)))
            .collect();
        mail.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut j = Jitter::new();
        let (mut out, mut waits) = (Vec::new(), Vec::new());
        for k in 0..v.len() / TEN {
            let now = k as f64 * 10.0;
            while mail.last().is_some_and(|m| m.0 <= now) {
                let (at, i, b) = mail.pop().unwrap();
                j.put(How::Opus, i as i64, (i * PIECE) as i64, b, at);
            }
            out.extend(j.take());
            waits.push(j.waiting());
        }
        (out, j, waits)
    }

    fn mean(v: &[f64]) -> f64 {
        v.iter().sum::<f64>() / v.len() as f64
    }

    #[test]
    fn an_even_stream_waits_little() {
        let v = voice(RATE * 8, 4);
        let (_, j, waits) = call(&v, |_| Some(30.0));
        assert!(j.stats.made_up < RATE as u64 / 10, "{:?}", j.stats);
        assert_eq!((j.stats.lost, j.stats.late), (0, 0));
        let w = mean(&waits[400..]);
        assert!(w < 50.0, "{w}");
    }

    #[test]
    fn uneven_packets_make_no_gaps() {
        let v = voice(RATE * 20, 4);
        let mut d = Dice(7);
        let (_, j, waits) = call(&v, |_| Some(30.0 + 80.0 * d.roll() * d.roll()));
        let part = j.stats.made_up as f64 / j.stats.given as f64;
        assert!(part < 0.03, "{part} {:?}", j.stats);
        let w = mean(&waits[400..]);
        assert!(w < 130.0, "{w}");
    }

    #[test]
    fn a_line_that_gets_bad_and_good_again() {
        let v = voice(RATE * 40, 4);
        let mut d = Dice(9);
        let (_, j, waits) = call(&v, |i| {
            let bad = (500..1000).contains(&i);
            Some(if bad { 30.0 + 150.0 * d.roll() } else { 30.0 })
        });
        let part = j.stats.made_up as f64 / j.stats.given as f64;
        assert!(part < 0.04, "{part}");
        let (bad, end) = (mean(&waits[1500..1900]), mean(&waits[3600..]));
        assert!(bad > 80.0 && end < 60.0, "{bad} {end}");
    }

    #[test]
    fn lost_packets_are_made_up() {
        let v = voice(RATE * 12, 4);
        let mut d = Dice(3);
        let mut lost = 0;
        let (out, j, _) = call(&v, |_| {
            let gone = d.roll() < 0.1;
            lost += u64::from(gone);
            (!gone).then_some(30.0)
        });
        assert!(j.stats.lost.abs_diff(lost) <= 3, "{} {lost}", j.stats.lost);
        // As loud as it was, all in all.
        let p = |v: &[f32]| v.iter().map(|v| v * v).sum::<f32>() / v.len() as f32;
        let (a, b) = (p(&v), p(&out));
        assert!(b > a * 0.7 && b < a * 1.3, "{a} {b}");
    }

    #[test]
    fn silence_isnt_sent_and_isnt_waited_for() {
        // Two seconds of a voice, three of nothing, and again.
        let v = voice(RATE * 12, 4);
        let all = packed(&v);
        let mut j = Jitter::new();
        let (mut n, mut waits) = (0, Vec::new());
        for k in 0..1200 {
            let i = k / 2;
            if k % 2 == 0 && i % 250 < 100 && i < all.len() {
                j.put(
                    How::Opus,
                    n,
                    (i * PIECE) as i64,
                    all[i].clone(),
                    k as f64 * 10.0 + 5.0,
                );
                n += 1;
            }
            j.take();
            if i % 250 == 90 {
                waits.push(j.waiting());
            }
        }
        assert_eq!(j.stats.lost, 0);
        assert!(waits.iter().all(|w| *w < 90.0), "{waits:?}");
    }

    #[test]
    fn nonsense_does_no_harm() {
        let mut d = Dice(5);
        let mut j = Jitter::new();
        for k in 0..20_000 {
            let n = (d.roll() * 80.0) as usize;
            let bytes = (0..n).map(|_| (d.roll() * 256.0) as u8).collect();
            let how = [How::Opus, How::Opus, How::MuLaw, How::ALaw][(d.roll() * 4.0) as usize % 4];
            let number = if d.roll() < 0.01 {
                (d.roll() * 1e9) as i64
            } else {
                k / 2
            };
            let time = if d.roll() < 0.05 {
                (d.roll() * 1e12) as i64 - 500_000_000_000
            } else {
                k * 480
            };
            j.put(how, number, time, bytes, d.roll() * 1e6);
            assert!(j.take().iter().all(|v| v.is_finite() && v.abs() <= 1.0));
        }
    }

    #[test]
    fn telephones_sound_right() {
        let mu = telephone(How::MuLaw, &[0xff, 0x80, 0x00]);
        assert!(mu[0].abs() < 0.01 && mu[6] > 0.9 && mu[12] < -0.9);
        assert_eq!(mu.len(), 18);
        let a = telephone(How::ALaw, &[0xd5, 0xaa]);
        assert!(a[0].abs() < 0.01 && a[6] > 0.9, "{a:?}");
    }
}
