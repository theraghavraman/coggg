//! Voices that are made up, and rooms that echo.

use super::clean::*;
use super::*;

/// Something like a voice: a tone with its overtones, that rises and falls
/// and stops between words, and hissing now and then.
pub fn voice(n: usize, seed: u32) -> Vec<f32> {
    let mut r = seed | 1;
    let mut noise = move || {
        r ^= r << 13;
        r ^= r >> 17;
        r ^= r << 5;
        r as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    let (mut phase, mut out) = (0.0f32, Vec::with_capacity(n));
    let (mut left, mut pitch, mut loud, mut hiss, mut at) = (0usize, 120.0, 0.0, false, 0.0f32);
    let formants = [(500.0, 1.0), (1500.0, 0.5), (2500.0, 0.3)];
    let mut shift = 1.0;
    for _ in 0..n {
        if left == 0 {
            left = 3000 + ((noise() + 1.0) * 5000.0) as usize;
            let k = noise();
            loud = if k > 0.4 { 0.0 } else { 0.35 + 0.15 * k };
            hiss = noise() > 0.6;
            pitch = if seed.is_multiple_of(2) { 110.0 } else { 200.0 } + 40.0 * noise();
            shift = 1.0 + 0.3 * noise();
        }
        left -= 1;
        at += (loud - at) * 0.002;
        phase = (phase + pitch / RATE as f32).fract();
        let v = if hiss {
            noise() * 0.25
        } else {
            (1..24)
                .map(|h| {
                    let f = pitch * h as f32;
                    let a: f32 = formants
                        .iter()
                        .map(|(c, k)| k / (1.0 + ((f - c * shift) / 150.0f32).powi(2)))
                        .sum();
                    a * (phase * h as f32 * std::f32::consts::TAU).sin()
                })
                .sum::<f32>()
                // Breath, which every voice has.
                + noise() * 0.12
        };
        out.push(v * at * 0.5);
    }
    out
}

fn power(v: &[f32]) -> f32 {
    v.iter().map(|v| v * v).sum::<f32>() / v.len().max(1) as f32
}

fn db(a: f32) -> f32 {
    10.0 * a.max(1e-12).log10()
}

/// How a small room answers, `late` moments after.
fn room(late: usize, seed: u32) -> Vec<f32> {
    let mut r = seed | 1;
    let mut out = vec![0.0; late + 4800];
    out[late] = 0.6;
    for (i, o) in out[late + 1..].iter_mut().enumerate() {
        r ^= r << 13;
        r ^= r >> 17;
        r ^= r << 5;
        let n = r as f32 / u32::MAX as f32 * 2.0 - 1.0;
        *o = n * 0.12 * (-(i as f32) / 900.0).exp();
    }
    out
}

/// `v` as it is heard through `room`: by overlapping blocks, since both are
/// long.
fn through(v: &[f32], room: &[f32]) -> Vec<f32> {
    let n = 16384;
    let fft = crate::synth::fft::Fft::new(n);
    let step = n - room.len();
    let (mut hr, mut hi) = (room.to_vec(), vec![0.0; n]);
    hr.resize(n, 0.0);
    fft.run(&mut hr, &mut hi);
    let mut out = vec![0.0; v.len() + n];
    for (k, b) in v.chunks(step).enumerate() {
        let (mut re, mut im) = (b.to_vec(), vec![0.0; n]);
        re.resize(n, 0.0);
        fft.run(&mut re, &mut im);
        for i in 0..n {
            let (a, b) = (re[i], im[i]);
            (re[i], im[i]) = (a * hr[i] - b * hi[i], a * hi[i] + b * hr[i]);
        }
        fft.back(&mut re, &mut im);
        for (o, v) in out[k * step..].iter_mut().zip(re) {
            *o += v;
        }
    }
    out.truncate(v.len());
    out
}

fn run(near: &[f32], far: &[f32], wants: Wants) -> Vec<f32> {
    let mut c = Chain::new(wants);
    let mut out = near.to_vec();
    for (n, f) in out.chunks_mut(TEN).zip(far.chunks(TEN)) {
        c.work(n, f);
    }
    out
}

const ECHO: Wants = Wants {
    echo: true,
    noise: false,
    level: false,
};

/// Recorded speech does better than what `voice` makes up: 30 to 50 dB after
/// five seconds (see `how_well`).
#[test]
fn an_echo_goes_away() {
    let n = RATE * 12;
    let far = voice(n, 3);
    for late in [0, 2400, 4000] {
        let echo = through(&far, &room(late, 7));
        let out = run(&echo, &far, ECHO);
        let (a, b) = (power(&echo[n / 2..]), power(&out[n / 2..]));
        assert!(db(a) - db(b) > 18.0, "{late}: {} dB", db(a) - db(b));
        // Soon, too: in the third second it is mostly gone.
        let third = 2 * RATE..3 * RATE;
        let (a, b) = (power(&echo[third.clone()]), power(&out[third]));
        assert!(
            db(a) - db(b) > 10.0,
            "{late}: {} dB at first",
            db(a) - db(b)
        );
    }
}

/// How much of `v` is in `out`, by how alike they are, whatever the delay.
fn alike(v: &[f32], out: &[f32]) -> f32 {
    (0..1600)
        .step_by(4)
        .map(|d| {
            let (a, b) = (&v[..v.len() - d], &out[d..]);
            let dot: f32 = a.iter().zip(b).map(|(a, b)| a * b).sum();
            dot / (power(a) * power(b)).sqrt().max(1e-12) / a.len() as f32
        })
        .fold(0.0, f32::max)
}

#[test]
fn both_may_speak_at_once() {
    let n = RATE * 14;
    let far = voice(n, 3);
    let me: Vec<f32> = voice(n, 10)
        .into_iter()
        .enumerate()
        // The person here says something in the second half.
        .map(|(i, v)| if i > n / 2 { v } else { 0.0 })
        .collect();
    let echo = through(&far, &room(2000, 5));
    let near: Vec<f32> = me.iter().zip(&echo).map(|(a, b)| a + b).collect();
    let out = run(&near, &far, ECHO);
    let late = n / 2 + RATE..n;
    let (dirty, clean) = (
        alike(&me[late.clone()], &near[late.clone()]),
        alike(&me[late.clone()], &out[late.clone()]),
    );
    assert!(clean > 0.9 && clean > dirty, "{dirty} {clean}");
    let loss = db(power(&me[late.clone()])) - db(power(&out[late]));
    assert!(loss.abs() < 3.0, "{loss} dB");
}

#[test]
fn a_room_that_changes_is_learned_again() {
    let n = RATE * 16;
    let far = voice(n, 3);
    let (a, b) = (through(&far, &room(1000, 5)), through(&far, &room(1900, 9)));
    let near: Vec<f32> = (0..n)
        .map(|i| if i < n / 2 { a[i] } else { b[i] })
        .collect();
    let out = run(&near, &far, ECHO);
    let end = n - RATE * 4..n;
    let gone = db(power(&near[end.clone()])) - db(power(&out[end]));
    assert!(gone > 9.0, "{gone} dB");
}

#[test]
fn without_a_loudspeaker_nothing_changes() {
    let me = voice(RATE * 6, 4);
    let out = run(&me, &vec![0.0; me.len()], ECHO);
    let half = me.len() / 2..me.len();
    let same = alike(&me[half.clone()], &out[half]);
    assert!(same > 0.97, "{same}");
}

#[test]
fn noise_goes_and_the_voice_stays() {
    let n = RATE * 10;
    let me = voice(n, 4);
    let mut r = 99u32;
    let near: Vec<f32> = me
        .iter()
        .map(|v| {
            r ^= r << 13;
            r ^= r >> 17;
            r ^= r << 5;
            v + (r as f32 / u32::MAX as f32 - 0.5) * 0.02
        })
        .collect();
    let wants = Wants {
        echo: false,
        noise: true,
        level: false,
    };
    let out = run(&near, &vec![0.0; n], wants);
    // Where nobody speaks.
    let mut quiet = (0.0, 0.0, 0);
    for k in (n / 3..n - 960).step_by(960) {
        if power(&me[k - 1500..k + 960]) < 1e-9 {
            quiet.0 += power(&near[k..k + 960]);
            quiet.1 += power(&out[k..k + 960]);
            quiet.2 += 1;
        }
    }
    assert!(quiet.2 > 20);
    let gone = db(quiet.0) - db(quiet.1);
    assert!(gone > 12.0, "{gone} dB");
    let same = alike(&me[n / 3..], &out[n / 3..]);
    assert!(same > 0.95, "{same}");
}

#[test]
fn a_quiet_voice_gets_louder_and_a_loud_one_isnt_cut() {
    let wants = Wants {
        echo: false,
        noise: false,
        level: true,
    };
    let me = voice(RATE * 12, 4);
    for k in [0.1f32, 4.0] {
        let near: Vec<f32> = me.iter().map(|v| v * k).collect();
        let out = run(&near, &vec![0.0; me.len()], wants);
        let end = me.len() / 2..me.len();
        let (a, b) = (power(&near[end.clone()]).sqrt(), power(&out[end]).sqrt());
        assert!(if k < 1.0 { b > a * 3.0 } else { b < a }, "{k}: {a} {b}");
        assert!(out.iter().all(|v| v.abs() <= 1.0));
    }
}

/// How well it goes, second by second.
#[test]
#[ignore = "a measurement"]
fn how_well() {
    let read = |p: &str| -> Vec<f32> {
        let b = std::fs::read(p).unwrap();
        b.as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect()
    };
    let speech = std::env::var("SPEECH").map(|p| read(&p));
    let n = RATE * 16;
    let made = voice(n, 3);
    for far in [Some(made), speech.ok()].into_iter().flatten() {
        let far: Vec<f32> = far.iter().cycle().take(n).copied().collect();
        for (one, two) in [(1000, 1900), (0, 0), (2400, 2400), (4000, 4000)] {
            let same = if one == two { 7 } else { 9 };
            let (a, b) = (
                through(&far, &room(one, 7)),
                through(&far, &room(two, same)),
            );
            let near: Vec<f32> = (0..n)
                .map(|i| if i < n / 2 { a[i] } else { b[i] })
                .collect();
            let out = run(&near, &far, ECHO);
            for k in (0..n).step_by(RATE) {
                let (a, b) = (power(&near[k..k + RATE]), power(&out[k..k + RATE]));
                print!("{:.0} ", db(a) - db(b));
            }
            println!();
        }
    }
}

/// How long a second of a call takes.
#[test]
#[ignore = "a measurement"]
fn how_fast() {
    let far = voice(RATE * 10, 3);
    let t = std::time::Instant::now();
    run(
        &far,
        &far,
        Wants {
            echo: true,
            noise: true,
            level: true,
        },
    );
    println!("{:?} for each second", t.elapsed() / 10);
}
