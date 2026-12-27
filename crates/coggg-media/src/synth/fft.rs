//! A fast Fourier transform for lengths that are powers of two.

use std::f64::consts::PI;

pub struct Fft {
    n: usize,
    turns: Vec<(f32, f32)>,
    swap: Vec<u32>,
}

impl Fft {
    pub fn new(n: usize) -> Fft {
        let n = n.next_power_of_two().max(2);
        let bits = n.trailing_zeros();
        let turn = |k: usize| {
            let a = -2.0 * PI * k as f64 / n as f64;
            (a.cos() as f32, a.sin() as f32)
        };
        Fft {
            n,
            turns: (0..n / 2).map(turn).collect(),
            swap: (0..n as u32)
                .map(|i| i.reverse_bits() >> (32 - bits))
                .collect(),
        }
    }

    /// In place, forward. `re` and `im` are `n` long.
    pub fn run(&self, re: &mut [f32], im: &mut [f32]) {
        let n = self.n;
        let (re, im) = (&mut re[..n], &mut im[..n]);
        for (i, j) in self.swap.iter().enumerate() {
            let j = *j as usize;
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut half = 1;
        while half < n {
            let step = n / (2 * half);
            for from in (0..n).step_by(2 * half) {
                for k in 0..half {
                    let (c, s) = self.turns[k * step];
                    let (a, b) = (from + k, from + k + half);
                    let (x, y) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                    (re[b], im[b]) = (re[a] - x, im[a] - y);
                    (re[a], im[a]) = (re[a] + x, im[a] + y);
                }
            }
            half *= 2;
        }
    }

    /// Backward, divided by `n`.
    pub fn back(&self, re: &mut [f32], im: &mut [f32]) {
        self.run(im, re);
        let k = 1.0 / self.n as f32;
        re.iter_mut().chain(im.iter_mut()).for_each(|v| *v *= k);
    }
}

#[test]
fn there_and_back() {
    for n in [2, 8, 256, 2048] {
        let f = Fft::new(n);
        let was: Vec<f32> = (0..n)
            .map(|i| ((i * 37 % 101) as f32 - 50.0) / 50.0)
            .collect();
        let (mut re, mut im) = (was.clone(), vec![0.0; n]);
        f.run(&mut re, &mut im);
        let sum: f32 = was.iter().sum();
        assert!((re[0] - sum).abs() < 0.01);
        // One bin by the definition.
        let one: f64 = (0..n)
            .map(|i| f64::from(was[i]) * (2.0 * PI * i as f64 / n as f64).cos())
            .sum();
        assert!((f64::from(re[1]) - one).abs() < 0.01);
        f.back(&mut re, &mut im);
        assert!(re.iter().zip(&was).all(|(a, b)| (a - b).abs() < 1e-4));
    }
}
