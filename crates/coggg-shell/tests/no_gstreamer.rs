//! Linux without GStreamer (3.6): films that need it fail with words that
//! say what to install, in the page and on the controls.

#[cfg(target_os = "linux")]
#[test]
fn a_film_says_what_is_missing() {
    use coggg_browser::Fetcher;
    use coggg_shell::app::BrowserApp;
    use coggg_shell::headless;
    use coggg_shell::media::line;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    // SAFETY: before any thread of this test program reads it.
    std::env::set_var("COGGG_NO_GSTREAMER", "1");
    const FILM: &[u8] = include_bytes!("../../coggg-media/tests/data/film.mp4");
    let page =
        "<body style='margin:0'><video id=m controls src=film.mp4 width=400 height=225></video>";
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
                head.push(b[0]);
            }
            let film = String::from_utf8_lossy(&head).contains("film.mp4");
            let (kind, body) = match film {
                true => ("video/mp4", FILM),
                false => ("text/html", page.as_bytes()),
            };
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = s.write_all(body);
        }
    });
    line::program(env!("CARGO_BIN_EXE_coggg").into());
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(800.0, 600.0);
    headless::type_address(&mut app, &fetcher, &base);
    let begun = Instant::now();
    while app.eval_script("String(m.error && m.error.code)") != "4" {
        assert!(begun.elapsed() < Duration::from_secs(20));
        headless::wait(&mut app, &fetcher, 20.0);
    }
    let why = app.eval_script("m.error.message");
    assert!(why.contains("GStreamer"), "{why}");
    assert!(app
        .eval_script("m.canPlayType('video/mp4; codecs=\"avc1.42E01E\"')")
        .is_empty());
    let state = app.film_state(0).unwrap();
    assert!(state.failed && state.why.contains("GStreamer"), "{state:?}");
}
