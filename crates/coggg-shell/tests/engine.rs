//! The JavaScript engine that `Cargo.toml` names, at work in a page: scripts,
//! changes to the document, `Intl` and `Temporal`. `scripts/check-engine.sh`
//! runs these with an engine fetched afresh from its repository.

use coggg_browser::Fetcher;
use coggg_shell::app::BrowserApp;
use coggg_shell::headless;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

const PAGE: &str = include_str!("data/engine.html");

/// The page, loaded over HTTP as any other, with its scripts done.
fn open() -> (BrowserApp, Fetcher) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut head = BufReader::new(s.try_clone().unwrap());
            let mut line = String::new();
            while head.read_line(&mut line).unwrap_or(0) > 2 {
                line.clear();
            }
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{PAGE}",
                PAGE.len()
            );
        }
    });
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(800.0, 600.0);
    headless::type_address(&mut app, &fetcher, &base);
    let (_, errors) = app.script_console();
    assert!(errors.is_empty(), "{errors:?}");
    (app, fetcher)
}

fn text(app: &BrowserApp, id: &str) -> String {
    let doc = &app.page.as_ref().unwrap().styled.doc;
    doc.text_content(doc.get_element_by_id(id).unwrap())
}

#[test]
fn scripts_run() {
    let (mut app, _) = open();
    assert_eq!(text(&app, "language"), "2,4,6 3n Point(1, 2) later");
    assert_eq!(app.eval_script("[...'abc'].reverse().join('')"), "cba");
}

#[test]
fn scripts_change_the_document() {
    let (mut app, f) = open();
    assert_eq!(text(&app, "list"), "onetwothree");
    // From the script to the document, its layout and back.
    let tall = |app: &mut BrowserApp| {
        app.eval_script("document.getElementById('list').offsetHeight")
            .parse::<f64>()
            .unwrap()
    };
    let before = tall(&mut app);
    app.eval_script("document.getElementById('more').click()");
    headless::settle(&mut app, &f);
    assert_eq!(text(&app, "list"), "onetwothreefour");
    assert_eq!(text(&app, "seen"), "1 added");
    assert!(tall(&mut app) > before);
}

#[test]
fn intl_formats_for_a_language() {
    let (app, _) = open();
    assert_eq!(text(&app, "number"), "12,34,567.5");
    assert_eq!(text(&app, "money"), "1.234,50\u{a0}€");
    assert_eq!(text(&app, "date"), "27 दिसंबर 2026");
    assert_eq!(text(&app, "sorted"), "a ä z");
}

#[test]
fn temporal_calculates() {
    let (app, _) = open();
    assert_eq!(text(&app, "month"), "2028-02-29");
    // The clocks go forward in between: a day of 23 hours.
    assert_eq!(text(&app, "clocks"), "2026-03-29T12:00:00+02:00 PT23H");
    assert_eq!(text(&app, "span"), "P1Y2M3D");
}
