use super::param::Change;
use super::*;

const RATE: f32 = 48000.0;

fn run(g: &mut Graph, blocks: usize) -> Vec<Vec<f32>> {
    let mut all: Vec<Vec<f32>> = Vec::new();
    for _ in 0..blocks {
        let b = g.work();
        all.resize(b.0.len(), Vec::new());
        all.iter_mut().zip(&b.0).for_each(|(a, b)| a.extend(b));
    }
    all
}

fn rms(v: &[f32]) -> f32 {
    (v.iter().map(|v| v * v).sum::<f32>() / v.len() as f32).sqrt()
}

fn osc(g: &mut Graph, id: u32, wave: &str, f: f32) {
    let mut o = Oscillator::new(Wave::named(wave).unwrap());
    o.when.start = Some(0.0);
    g.add(id, Kind::Oscillator(o));
    g.node(id).unwrap().params[0].set(f, 0.0);
}

fn constant(g: &mut Graph, id: u32, v: f32, start: f64, stop: Option<f64>) {
    let when = When {
        start: Some(start),
        stop,
        over: false,
    };
    g.add(id, Kind::Constant(when));
    g.node(id).unwrap().params[0].set(v, 0.0);
}

#[test]
fn a_tone_through_a_gain() {
    let mut g = Graph::new(RATE, 2);
    osc(&mut g, 2, "sine", 1000.0);
    g.add(3, Kind::Gain);
    g.node(3).unwrap().params[0].set(0.5, 0.0);
    g.connect(2, 0, 3, 0);
    g.connect(3, 0, DESTINATION, 0);
    let l = run(&mut g, 100);
    assert_eq!(l.len(), 2);
    for (i, v) in l[0].iter().enumerate() {
        let want = 0.5 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / RATE).sin();
        assert!((v - want).abs() < 0.002, "{i}: {v} not {want}");
    }
    assert_eq!(l[0], l[1]);
}

#[test]
fn waves_have_no_overtones_above_half_the_rate() {
    for name in ["square", "sawtooth", "triangle"] {
        let mut g = Graph::new(RATE, 1);
        osc(&mut g, 2, name, 9000.0);
        g.connect(2, 0, DESTINATION, 0);
        let l = run(&mut g, 32);
        // 9000 Hz has room for two overtones only; an alias would be at
        // 3000 (45000 - 48000).
        let part = |f: f32| {
            let t = |i: usize| 2.0 * std::f32::consts::PI * f * i as f32 / RATE;
            let (a, b) = l[0].iter().enumerate().fold((0.0, 0.0), |(a, b), (i, v)| {
                (a + v * t(i).cos(), b + v * t(i).sin())
            });
            f32::hypot(a, b) / l[0].len() as f32
        };
        assert!(
            part(9000.0) > 0.2 && part(3000.0) < 0.005,
            "{name} {}",
            part(3000.0)
        );
    }
}

#[test]
fn sources_begin_and_end_on_time() {
    let mut g = Graph::new(1000.0, 1);
    constant(&mut g, 2, 1.0, 0.1, Some(0.3));
    let sound = Sound {
        rate: 500.0,
        channels: vec![vec![0.0, 1.0, 2.0, 3.0]],
    };
    let mut s = Source {
        sound: Some(Arc::new(sound)),
        ..Default::default()
    };
    s.when.start = Some(0.4);
    g.add(3, Kind::Source(s));
    g.connect(2, 0, DESTINATION, 0);
    g.connect(3, 0, DESTINATION, 0);
    let l = &run(&mut g, 5)[0];
    assert_eq!((l[99], l[100], l[299], l[300]), (0.0, 1.0, 1.0, 0.0));
    // Half as fast as the context: values in between.
    assert_eq!(&l[400..408], &[0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 1.5]);
    assert_eq!(l[408], 0.0);
    assert_eq!(g.ended, [2, 3]);
}

#[test]
fn a_loop_goes_round() {
    let mut g = Graph::new(1000.0, 1);
    let sound = Sound {
        rate: 1000.0,
        channels: vec![(0..10).map(|i| i as f32).collect()],
    };
    let mut s = Source {
        sound: Some(Arc::new(sound)),
        looped: true,
        from: 0.002,
        to: 0.005,
        offset: 0.001,
        ..Default::default()
    };
    s.when.start = Some(0.0);
    g.add(2, Kind::Source(s));
    g.connect(2, 0, DESTINATION, 0);
    let l = &run(&mut g, 1)[0];
    assert_eq!(&l[..9], &[1.0, 2.0, 3.0, 4.0, 2.0, 3.0, 4.0, 2.0, 3.0]);
}

#[test]
fn filters_let_through_what_they_should() {
    let level = |how: &str, f: f32| {
        let mut g = Graph::new(RATE, 1);
        osc(&mut g, 2, "sine", f);
        let mut k = Filter::default();
        k.how = FILTERS.iter().position(|n| *n == how).unwrap();
        g.add(3, Kind::Filter(k));
        g.node(3).unwrap().params[0].set(1000.0, 0.0);
        g.node(3).unwrap().params[3].set(12.0, 0.0);
        g.connect(2, 0, 3, 0);
        g.connect(3, 0, DESTINATION, 0);
        let heard = rms(&run(&mut g, 200)[0][12800..]) * 2f32.sqrt();
        // The same by its own account.
        let n = g.node(3).unwrap();
        let Kind::Filter(k) = &n.kind else { panic!() };
        let said = k.answers(&n.params, RATE, f).0;
        assert!(
            (heard - said).abs() < 0.02 * said.max(0.1),
            "{how} {f}: {heard} {said}"
        );
        heard
    };
    assert!(level("lowpass", 100.0) > 0.97 && level("lowpass", 8000.0) < 0.03);
    assert!(level("highpass", 8000.0) > 0.97 && level("highpass", 100.0) < 0.03);
    assert!(level("bandpass", 1000.0) > 0.97 && level("bandpass", 60.0) < 0.1);
    assert!(level("notch", 1000.0) < 0.03 && level("notch", 60.0) > 0.97);
    assert!((level("lowshelf", 50.0) - 3.98).abs() < 0.1);
    assert!((level("highshelf", 15000.0) - 3.98).abs() < 0.1);
    assert!((level("peaking", 1000.0) - 3.98).abs() < 0.1);
    assert!((level("allpass", 3000.0) - 1.0).abs() < 0.02);
}

#[test]
fn an_echo_in_a_ring() {
    let mut g = Graph::new(1000.0, 1);
    constant(&mut g, 2, 1.0, 0.0, Some(0.001));
    g.add(3, Kind::Delay(Delay::new(1.0, 1000.0)));
    g.node(3).unwrap().params[0].set(0.2, 0.0);
    g.add(4, Kind::Gain);
    g.node(4).unwrap().params[0].set(0.5, 0.0);
    g.connect(2, 0, 3, 0);
    g.connect(3, 0, 4, 0);
    g.connect(4, 0, 3, 0);
    g.connect(3, 0, DESTINATION, 0);
    let l = &run(&mut g, 6)[0];
    let heard: Vec<(usize, f32)> = l
        .iter()
        .copied()
        .enumerate()
        .filter(|v| v.1 != 0.0)
        .collect();
    assert_eq!(heard, [(200, 1.0), (400, 0.5), (600, 0.25)]);
    // Without a delay nothing goes round, and nothing hangs.
    g.add(5, Kind::Gain);
    g.connect(2, 0, 5, 0);
    g.connect(5, 0, 5, 0);
    run(&mut g, 1);
    // A delay that isn't in a ring may be as short as one likes.
    let mut g = Graph::new(1000.0, 1);
    constant(&mut g, 2, 1.0, 0.01, Some(0.011));
    g.add(3, Kind::Delay(Delay::new(1.0, 1000.0)));
    g.node(3).unwrap().params[0].set(0.003, 0.0);
    g.connect(2, 0, 3, 0);
    g.connect(3, 0, DESTINATION, 0);
    assert_eq!(run(&mut g, 1)[0][13], 1.0);
}

#[test]
fn to_the_sides_and_around() {
    let heard = |kind: Kind, set: &[(usize, f32)]| {
        let mut g = Graph::new(RATE, 2);
        constant(&mut g, 2, 1.0, 0.0, None);
        g.add(3, kind);
        for (i, v) in set {
            g.node(3).unwrap().params[*i].set(*v, 0.0);
        }
        g.connect(2, 0, 3, 0);
        g.connect(3, 0, DESTINATION, 0);
        let l = run(&mut g, 2);
        (
            (l[0][200] * 100.0).round() / 100.0,
            (l[1][200] * 100.0).round() / 100.0,
        )
    };
    assert_eq!(heard(Kind::Pan, &[(0, 0.0)]), (0.71, 0.71));
    assert_eq!(heard(Kind::Pan, &[(0, -1.0)]), (1.0, 0.0));
    let p = || Kind::Panner(Panner::default());
    assert_eq!(heard(p(), &[(0, 1.0)]), (0.0, 1.0));
    assert_eq!(heard(p(), &[(0, -2.0)]), (0.5, 0.0));
    assert_eq!(heard(p(), &[(2, -4.0)]), (0.18, 0.18));
    assert_eq!(heard(p(), &[(2, 1.0)]), (0.71, 0.71));
}

#[test]
fn convolving_is_adding_up_echoes() {
    let mut g = Graph::new(RATE, 1);
    let mut answer = vec![0.0; 1000];
    (answer[0], answer[130], answer[999]) = (1.0, 0.5, -0.25);
    let s = Sound {
        rate: RATE,
        channels: vec![answer],
    };
    g.add(3, Kind::Convolver(Some(Convolver::new(&s, false))));
    constant(&mut g, 2, 1.0, 0.0, Some(1.0 / f64::from(RATE)));
    g.connect(2, 0, 3, 0);
    g.connect(3, 0, DESTINATION, 0);
    let l = &run(&mut g, 10)[0];
    for (i, v) in l.iter().enumerate() {
        let want = match i {
            0 => 1.0,
            130 => 0.5,
            999 => -0.25,
            _ => 0.0,
        };
        assert!((v - want).abs() < 1e-5, "{i}: {v}");
    }
}

#[test]
fn a_compressor_makes_loud_sounds_less_loud() {
    let level = |k: f32| {
        let mut g = Graph::new(RATE, 1);
        osc(&mut g, 2, "sine", 440.0);
        g.add(3, Kind::Gain);
        g.node(3).unwrap().params[0].set(k, 0.0);
        g.add(4, Kind::Compressor(Compressor::default()));
        g.connect(2, 0, 3, 0);
        g.connect(3, 0, 4, 0);
        g.connect(4, 0, DESTINATION, 0);
        let l = rms(&run(&mut g, 400)[0][38400..]);
        let Kind::Compressor(c) = &g.node(4).unwrap().kind else {
            panic!()
        };
        (l, c.reduction)
    };
    let ((quiet, a), (loud, b)) = (level(0.01), level(1.0));
    assert!(
        loud / quiet < 40.0 && loud / quiet > 3.0,
        "{}",
        loud / quiet
    );
    assert!(a.abs() < 0.1 && b < -5.0, "{a} {b}");
}

#[test]
fn an_analyser_finds_the_tone() {
    let mut g = Graph::new(RATE, 1);
    osc(&mut g, 2, "sine", 3000.0);
    g.add(3, Kind::Analyser(Analyser::default()));
    g.connect(2, 0, 3, 0);
    run(&mut g, 40);
    let done = g.done;
    let Kind::Analyser(a) = &mut g.node(3).unwrap().kind else {
        panic!()
    };
    let s = a.spectrum(2048, 0.0, done);
    let top = (0..s.len()).max_by(|a, b| s[*a].total_cmp(&s[*b])).unwrap();
    assert_eq!(top, 128);
    assert!((s[top] - -13.6).abs() < 0.5, "{}", s[top]);
    assert_eq!(a.moments(256).len(), 256);
}

#[test]
fn a_param_hears_a_node() {
    let mut g = Graph::new(1000.0, 1);
    constant(&mut g, 2, 1.0, 0.0, None);
    constant(&mut g, 4, 0.25, 0.0, None);
    g.add(3, Kind::Gain);
    let p = &mut g.node(3).unwrap().params[0];
    p.set(0.0, 0.0);
    p.add(0.128, Change::Linear(1.28), 0.0);
    g.connect_param(4, 0, 3, 0);
    g.connect(2, 0, 3, 0);
    g.connect(3, 0, DESTINATION, 0);
    let l = &run(&mut g, 1)[0];
    assert!((l[50] - 0.75).abs() < 1e-4, "{}", l[50]);
    g.disconnect(4, None, Some(3), Some((true, 0)));
    assert!((run(&mut g, 1)[0][5] - 1.28).abs() < 1e-4);
}

#[test]
fn what_scripts_let_go_of_goes_when_it_is_over() {
    let mut g = Graph::new(1000.0, 1);
    for i in 0..50 {
        let (a, b) = (10 + 2 * i, 11 + 2 * i);
        constant(&mut g, a, 0.01, 0.0, Some(0.5));
        g.add(b, Kind::Gain);
        g.connect(a, 0, b, 0);
        g.connect(b, 0, DESTINATION, 0);
        g.let_go(a);
        g.let_go(b);
    }
    assert!((run(&mut g, 1)[0][0] - 0.5).abs() < 1e-4);
    assert_eq!(g.len(), 102);
    run(&mut g, 200);
    assert_eq!(g.len(), 2);
}

#[test]
fn another_rate() {
    let tone = |rate: f32| -> Vec<f32> {
        let n = (rate * 0.1) as usize;
        (0..n)
            .map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / rate).sin())
            .collect()
    };
    let s = Arc::new(Sound {
        rate: 44100.0,
        channels: vec![tone(44100.0)],
    });
    let o = s.at_rate(48000.0);
    let want = tone(48000.0);
    assert_eq!(o.len(), want.len());
    let both = o.channels[0].iter().zip(&want).enumerate();
    for (i, (a, b)) in both.take(want.len() - 100).skip(100) {
        assert!((a - b).abs() < 0.002, "{i}");
    }
}

/// How long a second of music with 200 nodes takes.
#[test]
#[ignore = "a measurement"]
fn how_fast() {
    let mut g = Graph::new(RATE, 2);
    for i in 0..50 {
        osc(&mut g, 100 + i, "sawtooth", 100.0 + i as f32 * 20.0);
        g.add(200 + i, Kind::Filter(Filter::default()));
        g.add(300 + i, Kind::Gain);
        g.add(400 + i, Kind::Pan);
        for k in 1..4 {
            g.connect(k * 100 + i, 0, (k + 1) * 100 + i, 0);
        }
        g.connect(400 + i, 0, DESTINATION, 0);
    }
    let t = std::time::Instant::now();
    run(&mut g, 375);
    eprintln!("one second takes {:?}", t.elapsed());
}
