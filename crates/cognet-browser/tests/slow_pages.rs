//! 2.0.1: slow and stalled pages. 2.0.0 fetched a page's style sheets and
//! scripts one after another (scripts even with JavaScript off), waited up
//! to 30 seconds for each, and cut off any response still arriving 30
//! seconds after it started. Everything here runs against a local server
//! on 127.0.0.1.

use cognet_browser::{load_page, Fetcher, NavError, SUBRESOURCE_WAIT};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use url::Url;

struct Server {
    base: String,
    script_hits: Arc<AtomicUsize>,
}

impl Server {
    fn url(&self, path: &str) -> Url {
        Url::parse(&format!("{}{path}", self.base)).unwrap()
    }
}

fn reply(stream: &mut TcpStream, ctype: &str, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn handle(mut stream: TcpStream, script_hits: Arc<AtomicUsize>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
    }
    let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
    match path.as_str() {
        "/stalled-sheet.html" => reply(
            &mut stream,
            "text/html",
            r#"<link rel=stylesheet href="/fast.css"><link rel=stylesheet href="/stall.css">
               <h1 id=h>Main story</h1><p id=p>Text is readable without the slow sheet.</p>"#,
        ),
        "/three-slow.html" => reply(
            &mut stream,
            "text/html",
            r#"<link rel=stylesheet href="/slow1.css"><link rel=stylesheet href="/slow2.css">
               <link rel=stylesheet href="/slow3.css"><p id=p>x</p>"#,
        ),
        "/scripts.html" => reply(
            &mut stream,
            "text/html",
            r#"<script src="/a.js"></script><script src="/b.js"></script><p id=p>x</p>"#,
        ),
        "/fast.css" => reply(&mut stream, "text/css", "#h { color: #ff0000 }"),
        "/slow1.css" | "/slow2.css" | "/slow3.css" => {
            thread::sleep(Duration::from_millis(1000));
            reply(&mut stream, "text/css", "#p { margin-left: 3px }");
        }
        "/a.js" | "/b.js" => {
            script_hits.fetch_add(1, Ordering::SeqCst);
            reply(&mut stream, "application/javascript", "var x = 1;");
        }
        "/stall.css" | "/no-answer" => {
            // Accept the request, never answer.
            thread::sleep(Duration::from_secs(60));
        }
        "/stops-midway" => {
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 100000\r\nConnection: close\r\n\r\n<p>{}",
                "x".repeat(3000)
            );
            let _ = stream.flush();
            thread::sleep(Duration::from_secs(60));
        }
        _ => {
            let _ = write!(
                stream,
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
        }
    }
}

fn server() -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let script_hits = Arc::new(AtomicUsize::new(0));
    let hits = script_hits.clone();
    thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let hits = hits.clone();
            thread::spawn(move || handle(s, hits));
        }
    });
    Server {
        base: format!("http://127.0.0.1:{port}"),
        script_hits,
    }
}

#[test]
fn a_stalled_style_sheet_no_longer_holds_the_page() {
    let srv = server();
    let started = Instant::now();
    let page = load_page(&Fetcher::new(), &srv.url("/stalled-sheet.html"));
    let took = started.elapsed();
    assert!(!page.is_error());
    assert!(
        took < SUBRESOURCE_WAIT + Duration::from_secs(3),
        "page took {took:?}"
    );
    // The main content is there, styled by the sheet that did arrive.
    let h = page.styled.doc.get_element_by_id("h").unwrap();
    assert_eq!(
        page.styled.styles.get(h).unwrap().color,
        cognet_engine::css::values::Color::rgb(255, 0, 0)
    );
    let note = page.pending_note.as_deref().unwrap_or("");
    assert!(
        note.contains("1 style sheet") && note.contains("Reload"),
        "{note}"
    );
    assert!(page
        .sheet_log
        .iter()
        .any(|l| l.contains("stall.css") && l.contains("shown without it")));
    let stalled = page
        .timing
        .resources
        .iter()
        .find(|r| r.address.ends_with("/stall.css"))
        .unwrap();
    assert!(stalled.time.is_none());
}

#[test]
fn style_sheets_are_fetched_together() {
    let srv = server();
    let started = Instant::now();
    let page = load_page(&Fetcher::new(), &srv.url("/three-slow.html"));
    // Three sheets that take a second each: about one second, not three.
    assert!(
        started.elapsed() < Duration::from_millis(2500),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(page.timing.resources.len(), 3);
    assert!(page.timing.resources.iter().all(|r| r.outcome == "loaded"));
}

#[test]
fn scripts_are_not_downloaded_when_javascript_is_off() {
    let srv = server();
    let f = Fetcher::new();
    f.set_scripts_enabled(false);
    let page = load_page(&f, &srv.url("/scripts.html"));
    assert!(page.scripts.is_empty());
    assert_eq!(srv.script_hits.load(Ordering::SeqCst), 0);
    assert!(page
        .sheet_log
        .iter()
        .any(|l| l.contains("Scripts are turned off: 2")));
    f.set_scripts_enabled(true);
    let page = load_page(&f, &srv.url("/scripts.html"));
    assert_eq!(page.scripts.len(), 2);
    assert_eq!(srv.script_hits.load(Ordering::SeqCst), 2);
}

#[test]
fn a_server_that_never_answers_is_a_timeout_not_a_broken_connection() {
    let srv = server();
    let f = Fetcher::new().with_idle_timeout(Duration::from_millis(800));
    let page = load_page(&f, &srv.url("/no-answer"));
    let Some(NavError::Timeout(detail)) = &page.error else {
        panic!("{:?}", page.error);
    };
    assert!(detail.contains("sent no answer"), "{detail}");
    let text = page.styled.doc.text_content(page.styled.doc.root());
    assert!(text.contains("network delay"), "{text}");
    assert!(text.contains("Reload"));
}

#[test]
fn a_page_that_stops_arriving_says_how_much_came() {
    let srv = server();
    let f = Fetcher::new().with_idle_timeout(Duration::from_millis(800));
    let page = load_page(&f, &srv.url("/stops-midway"));
    let Some(NavError::Timeout(detail)) = &page.error else {
        panic!("{:?}", page.error);
    };
    assert!(detail.contains("stopped sending after 3 KB"), "{detail}");
    assert_eq!(
        page.error.as_ref().unwrap().title(),
        "The page took too long to arrive"
    );
}

#[test]
fn engine_failures_read_differently_from_network_delays() {
    let url = Url::parse("https://example.com/a").unwrap();
    let crash = cognet_browser::error_page(&url, &NavError::EngineCrash("bug".into()));
    let text = crash.styled.doc.text_content(crash.styled.doc.root());
    assert!(
        text.contains("problem in Cognet, not with your connection"),
        "{text}"
    );
    let slow = cognet_browser::error_page(&url, &NavError::Timeout("slow".into()));
    let text = slow.styled.doc.text_content(slow.styled.doc.root());
    assert!(text.contains("network delay"));
    assert!(!text.contains("problem in Cognet"));
}

#[test]
fn timing_addresses_leave_out_queries_and_credentials() {
    let u = Url::parse("https://user:secret@example.com/path/a.css?session=abc#frag").unwrap();
    assert_eq!(cognet_browser::redact(&u), "https://example.com/path/a.css");
}
