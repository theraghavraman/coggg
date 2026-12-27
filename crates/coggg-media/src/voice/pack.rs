//! Packs voices, twenty thousandths of a second at a time: with Opus, or for
//! the few that don't know it with G.711, as telephones do (8000 values a
//! second of 8 bits).

use super::jitter::How;
use super::{RATE, TEN};
use opus_pure::{Application, OpusEncoder};

/// Moments of a packet.
pub const TWENTY: usize = 2 * TEN;

#[derive(Default)]
pub struct Packer(Option<Box<OpusEncoder>>);

impl Packer {
    /// The next [`TWENTY`] moments, packed.
    pub fn pack(&mut self, how: How, v: &[f32]) -> Option<Vec<u8>> {
        if how != How::Opus {
            return Some(telephone(how, v));
        }
        let e = match &mut self.0 {
            Some(e) => e,
            None => {
                let mut e = OpusEncoder::new(RATE as i32, 1, Application::Voip).ok()?;
                e.bitrate_bps = 32_000;
                // Each packet tells a little of the one before.
                e.use_inband_fec = true;
                e.packet_loss_perc = 10;
                self.0.insert(Box::new(e))
            }
        };
        let mut b = [0; 1275];
        let n = e.encode(v, TWENTY, &mut b).ok()?;
        Some(b[..n].to_vec())
    }
}

/// 48,000 values a second to 8000: each new one is the middle of those
/// around it, so that nothing above 4 kHz folds back.
fn slower(v: &[f32]) -> impl Iterator<Item = f32> + '_ {
    const N: i64 = 24;
    let weight = |i: i64| {
        let x = i as f32 * std::f32::consts::PI / 6.0;
        let sinc = if i == 0 {
            1.0
        } else {
            (x * 0.9).sin() / (x * 0.9)
        };
        sinc * (0.5 + 0.5 * (i as f32 * std::f32::consts::PI / (N + 1) as f32).cos())
    };
    let w: Vec<f32> = (-N..=N).map(weight).collect();
    let sum: f32 = w.iter().sum();
    (0..v.len() / 6).map(move |k| {
        let at = |i: i64| v[(k as i64 * 6 + i).clamp(0, v.len() as i64 - 1) as usize];
        (-N..=N).zip(&w).map(|(i, w)| at(i) * w).sum::<f32>() / sum
    })
}

fn mu(v: f32) -> u8 {
    let s = (v.clamp(-1.0, 1.0) * 32767.0) as i32;
    let sign = if s < 0 { 0x80 } else { 0 };
    let m = (s.abs().min(32635)) + 132;
    let e = (31 - (m as u32).leading_zeros() as i32 - 7).clamp(0, 7);
    let low = (m >> (e + 3)) & 15;
    !(sign | (e << 4) | low) as u8
}

fn a(v: f32) -> u8 {
    let s = (v.clamp(-1.0, 1.0) * 32767.0) as i32;
    let sign = if s >= 0 { 0x80 } else { 0 };
    let m = s.abs().min(32767);
    let e = (31 - (m.max(1) as u32).leading_zeros() as i32 - 7).clamp(0, 7);
    let low = if e == 0 { m >> 4 } else { (m >> (e + 3)) & 15 };
    ((sign | (e << 4) | low) ^ 0x55) as u8
}

fn telephone(how: How, v: &[f32]) -> Vec<u8> {
    match how {
        How::ALaw => slower(v).map(a).collect(),
        _ => slower(v).map(mu).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::film::Pcm;
    use crate::system::value;

    #[test]
    fn telephones_understand_it() {
        for i in -100..=100 {
            let v = i as f32 / 101.0;
            for (p, b) in [(Pcm::MuLaw, mu(v)), (Pcm::ALaw, a(v))] {
                let back = value(p, &[b]);
                let near = (v.abs() * 0.04).max(0.002);
                assert!((back - v).abs() <= near, "{p:?} {v}: {back}");
            }
        }
        // A low tone stays, a high one goes.
        for (hz, want) in [(1000.0, 0.5), (3000.0, 0.45), (6000.0, 0.0)] {
            let tone = |i: usize| 0.5 * (i as f32 * hz * std::f32::consts::TAU / 48_000.0).sin();
            let v: Vec<f32> = (0..4800).map(tone).collect();
            let b = telephone(How::MuLaw, &v);
            assert_eq!(b.len(), 800);
            let most = b[50..750]
                .iter()
                .map(|b| value(Pcm::MuLaw, &[*b]).abs())
                .fold(0.0, f32::max);
            assert!((most - want).abs() < 0.08, "{hz}: {most}");
        }
    }
}
