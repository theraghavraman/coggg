//! The update check (Cognet 2.0) against a local stand-in for GitHub
//! Releases. Nothing is asked until the page's "Check now" link is opened.

use cognet_browser::{load_page, Fetcher};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use url::Url;

#[test]
fn the_update_page_checks_only_when_asked() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            count.fetch_add(1, Ordering::SeqCst);
            let mut r = BufReader::new(s.try_clone().unwrap());
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let body = br#"{"html_url":"https://example.invalid/x","tag_name":"v99.0.0"}"#;
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = s.write_all(head.as_bytes());
            let _ = s.write_all(body);
        }
    });
    std::env::set_var(
        "COGNET_UPDATE_URL",
        format!("http://127.0.0.1:{port}/repos/x/releases/latest"),
    );
    let f = Fetcher::new();
    let text = |u: &str| {
        let p = load_page(&f, &Url::parse(u).unwrap());
        let d = &p.styled.doc;
        d.text_content(d.root())
    };
    let first = text("cognet://update");
    assert!(first.contains("Check now"), "{first}");
    assert!(first.contains(env!("CARGO_PKG_VERSION")));
    assert_eq!(
        asked.load(Ordering::SeqCst),
        0,
        "opening the page asks nothing"
    );

    let checked = text("cognet://update?check=1");
    assert!(checked.contains("Cognet 99.0.0 is available"), "{checked}");
    assert!(checked.contains("doesn't download or install"));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}
