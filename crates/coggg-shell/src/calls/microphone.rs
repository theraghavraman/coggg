//! `coggg --microphone`: opens the microphone, goes behind its walls, and
//! writes what it hears on its standard output until its standard input
//! ends.

use super::MicNews;
use coggg_browser::wire::{to_bytes, write_frame, Bytes};
use coggg_media::system;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// After so many moments of nothing at all it says so.
const NOTHING: usize = 4 * 48_000;

pub fn run() -> i32 {
    let say = |n: &MicNews| write_frame(&mut std::io::stdout().lock(), &to_bytes(n)).is_ok();
    // The system's own question, if it has one, comes with this.
    let ear = system::microphone();
    let sandbox = match std::env::args().any(|a| a == "--no-sandbox") {
        true => "no sandbox (asked for)".into(),
        false => crate::room::sandbox::enter_microphone(),
    };
    say(&MicNews::Hello { sandbox });
    let mut ear = match ear {
        Ok(e) => e,
        Err(why) => {
            say(&MicNews::Failed { why });
            return 1;
        }
    };
    let over = Arc::new(AtomicBool::new(false));
    let end = over.clone();
    let wait = move || {
        let mut b = [0; 64];
        while matches!(std::io::stdin().lock().read(&mut b), Ok(1..)) {}
        end.store(true, Ordering::Relaxed);
    };
    let t = std::thread::Builder::new().name("orders".into());
    if t.spawn(wait).is_err() {
        return 1;
    }
    let (mut heard, mut nothing) = (Vec::new(), 0);
    while !over.load(Ordering::Relaxed) {
        heard.clear();
        if let Err(why) = ear.take(Duration::from_millis(20), &mut heard) {
            say(&MicNews::Failed { why });
            return 1;
        }
        if heard.is_empty() {
            continue;
        }
        // A real microphone hisses a little; only zeros come from one that
        // is kept back.
        if heard.iter().all(|v| *v == 0.0) {
            let before = nothing;
            nothing += heard.len();
            if before < NOTHING && nothing >= NOTHING {
                say(&MicNews::Silent {});
            }
        } else {
            nothing = 0;
        }
        let sound = Bytes(heard.iter().flat_map(|v| v.to_ne_bytes()).collect());
        if !say(&MicNews::Heard { sound }) {
            return 0;
        }
    }
    0
}
