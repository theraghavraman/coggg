//! `coggg --network` (5.0): the process that makes the browser's
//! connections, behind walls that leave it the network and nothing else. What
//! it does is in [`coggg_browser::http::far`].

use coggg_browser::http::far;
use std::path::PathBuf;
use std::process::Command;

/// The process itself.
pub fn run() -> i32 {
    // Afterwards these can't be read any more.
    coggg_browser::http::load_certificates();
    let walls = match std::env::args().any(|a| a == "--no-sandbox") {
        true => "no sandbox (asked for)".into(),
        false => crate::room::sandbox::enter_network(),
    };
    far::serve(&mut std::io::stdin().lock(), std::io::stdout(), walls);
    0
}

/// Send all requests through it from now on, started from `exe`; without
/// walls if `open`.
pub fn use_it(exe: PathBuf, open: bool) {
    far::go_far(move || {
        let mut c = Command::new(&exe);
        c.arg("--network");
        if open {
            c.arg("--no-sandbox");
        }
        c
    });
}
