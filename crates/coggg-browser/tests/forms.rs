//! Form submission over HTTP (CoGgg 0.9): a POST with its body, the
//! redirect after it becoming a GET, and POSTs never coming from the cache.

use coggg_browser::{load_page_opts, Fetcher, PostData};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use url::Url;

/// (method, path, content type, body)
type Seen = Arc<Mutex<Vec<(String, String, Option<String>, String)>>>;

fn respond(mut stream: TcpStream, seen: Seen) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("/").to_string();
    let (mut len, mut ctype) = (0usize, None);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
            break;
        }
        let (k, v) = line.split_once(':').unwrap_or(("", ""));
        match k.to_ascii_lowercase().as_str() {
            "content-length" => len = v.trim().parse().unwrap_or(0),
            "content-type" => ctype = Some(v.trim().to_string()),
            _ => {}
        }
    }
    let mut body = vec![0u8; len];
    let _ = reader.read_exact(&mut body);
    let body = String::from_utf8_lossy(&body).into_owned();
    seen.lock()
        .unwrap()
        .push((method.clone(), path.clone(), ctype, body.clone()));
    let (status, extra, page) = match (method.as_str(), path.as_str()) {
        ("POST", "/submit") => ("303 See Other", "Location: /thanks\r\n", String::new()),
        ("POST", "/keep") => (
            "307 Temporary Redirect",
            "Location: /kept\r\n",
            String::new(),
        ),
        ("POST", "/kept") => ("200 OK", "", format!("<title>kept {body}</title>")),
        (_, "/thanks") => (
            "200 OK",
            "Cache-Control: max-age=600\r\n",
            "<title>Thanks</title>".to_string(),
        ),
        (m, _) => ("200 OK", "", format!("<title>{m}</title>")),
    };
    let resp = format!(
        "HTTP/1.1 {status}\r\n{extra}Content-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
    let _ = stream.write_all(resp.as_bytes());
}

fn server() -> (u16, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Seen = Default::default();
    let s2 = seen.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let log = s2.clone();
            thread::spawn(move || respond(stream, log));
        }
    });
    (port, seen)
}

fn form(body: &str) -> Option<PostData> {
    Some(PostData {
        content_type: "application/x-www-form-urlencoded".into(),
        body: body.as_bytes().to_vec(),
        uploads: Vec::new(),
    })
}

#[test]
fn post_then_see_other_becomes_a_get() {
    let (port, seen) = server();
    let f = Fetcher::new();
    let url = Url::parse(&format!("http://127.0.0.1:{port}/submit")).unwrap();
    let page = load_page_opts(&f, &url, false, form("name=Ada&x=1"));
    assert_eq!(page.title, "Thanks");
    assert_eq!(page.url.path(), "/thanks");
    let log = seen.lock().unwrap().clone();
    assert_eq!(log[0].0, "POST");
    assert_eq!(
        log[0].2.as_deref(),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(log[0].3, "name=Ada&x=1");
    assert_eq!((log[1].0.as_str(), log[1].1.as_str()), ("GET", "/thanks"));
}

#[test]
fn temporary_redirect_repeats_the_post() {
    let (port, seen) = server();
    let f = Fetcher::new();
    let url = Url::parse(&format!("http://127.0.0.1:{port}/keep")).unwrap();
    let page = load_page_opts(&f, &url, false, form("a=1"));
    assert_eq!(page.title, "kept a=1");
    assert_eq!(seen.lock().unwrap()[1].0, "POST");
}

#[test]
fn posts_skip_the_cache() {
    let (port, seen) = server();
    let f = Fetcher::new();
    let thanks = Url::parse(&format!("http://127.0.0.1:{port}/thanks")).unwrap();
    load_page_opts(&f, &thanks, false, None);
    load_page_opts(&f, &thanks, false, None); // fresh: from the cache
    assert_eq!(seen.lock().unwrap().len(), 1);
    let page = load_page_opts(&f, &thanks, false, form("b=2"));
    assert_eq!(page.title, "Thanks");
    assert_eq!(seen.lock().unwrap().len(), 2, "the POST went to the server");
}

#[test]
fn bundled_echo_shows_what_was_sent() {
    let f = Fetcher::new();
    let url = Url::parse("coggg://demo/echo").unwrap();
    let page = load_page_opts(&f, &url, false, form("who=me&msg=hi+there"));
    let doc = &page.styled.doc;
    let sent = doc.text_content(doc.get_element_by_id("sent").unwrap());
    assert!(sent.contains("who") && sent.contains("hi there"), "{sent}");
    assert_eq!(page.title, "Form received (POST)");
}
