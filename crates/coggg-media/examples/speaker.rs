//! Whether the loudspeaker's clock is right: plays a tone at volume 0, at
//! several speeds, and compares what was heard with the time that went by.

use std::time::{Duration, Instant};

fn main() {
    let rate = 44100;
    let mut s = coggg_media::system::speaker(rate, 2).expect("a loudspeaker");
    s.volume(0.0);
    for speed in [1.0f32, 2.0, 0.5, 1.5] {
        s.clear();
        s.speed(speed, true);
        let tone = (0..rate * 6).flat_map(|i| [(i as f32 * 0.05).sin() * 0.1; 2]);
        s.put(&tone.collect::<Vec<f32>>());
        assert_eq!(s.heard(), 0.0);
        s.pause(false);
        let begun = Instant::now();
        let mut last = (0.0, 0.0);
        for i in 1..=8 {
            std::thread::sleep(Duration::from_millis(150));
            let (t, h) = (begun.elapsed().as_secs_f64(), s.heard() / f64::from(rate));
            if i > 1 {
                print!("{:.2} ", (h - last.1) / (t - last.0));
            }
            last = (t, h);
        }
        // Half-way through, how much was taken from what waits: the queue
        // has at most 3 buffers of 1024 moments more than were heard.
        let taken = f64::from(rate * 6) - s.waiting() as f64 - s.heard();
        s.pause(true);
        let at = s.heard();
        std::thread::sleep(Duration::from_millis(200));
        println!(
            "| speed {speed}: {:.3} s heard in {:.3} s; while paused {:.0} moments more; {taken:.0} moments ahead",
            last.1,
            last.0,
            s.heard() - at
        );
    }
    // The speed changes while it plays.
    s.clear();
    s.speed(1.0, true);
    s.put(&vec![0.0; rate as usize * 2 * 8]);
    s.pause(false);
    let mut last = (Instant::now(), 0.0);
    for speed in [1.0f32, 2.0, 1.0, 0.5] {
        s.speed(speed, true);
        std::thread::sleep(Duration::from_millis(250));
        last = (Instant::now(), s.heard());
        std::thread::sleep(Duration::from_millis(500));
        let part = (s.heard() - last.1) / f64::from(rate) / last.0.elapsed().as_secs_f64();
        print!("{speed} -> {part:.2}; ");
    }
    println!("{:?}", last.1 > 0.0);
}
