//! Page JavaScript in the shell (Cognet 2.0), driven like a user would.

use cognet_browser::Fetcher;
use cognet_shell::app::BrowserApp;
use cognet_shell::headless;

fn open(addr: &str) -> (BrowserApp, Fetcher) {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(1000.0, 1400.0);
    headless::type_address(&mut app, &fetcher, addr);
    (app, fetcher)
}

/// Window point at the centre of the element with `id`.
fn center(app: &mut BrowserApp, id: &str) -> (f32, f32) {
    let node = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id(id)
        .unwrap_or_else(|| panic!("no #{id}"));
    let pr = app.page_rect();
    let r = app.rendering().unwrap();
    let b = match r.layout.find(node) {
        Some(b) => b.dims.border_box(),
        None => r.layout.inline_rects(node)[0],
    };
    (pr.x + b.x + b.width / 2.0, pr.y + b.y + b.height / 2.0)
}

fn text(app: &BrowserApp, id: &str) -> String {
    let doc = &app.page.as_ref().unwrap().styled.doc;
    doc.text_content(doc.get_element_by_id(id).unwrap())
}

#[test]
fn clicks_run_page_handlers() {
    let (mut app, f) = open("cognet://demo/script.html");
    assert!(app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id("nojs")
        .is_none());
    let (x, y) = center(&mut app, "plus");
    headless::click(&mut app, &f, x, y);
    headless::click(&mut app, &f, x, y);
    assert_eq!(text(&app, "count"), "2");
    let (x, y) = center(&mut app, "minus");
    headless::click(&mut app, &f, x, y);
    assert_eq!(text(&app, "count"), "1");
}

#[test]
fn a_script_can_handle_a_form_and_cancel_its_submission() {
    let (mut app, f) = open("cognet://demo/script.html");
    let (x, y) = center(&mut app, "todo-text");
    headless::click(&mut app, &f, x, y);
    headless::type_text(&mut app, &f, "buy milk");
    headless::press_key(&mut app, &f, "Enter").unwrap();
    assert_eq!(
        app.page.as_ref().unwrap().url.as_str(),
        "cognet://demo/script.html",
        "the script's preventDefault keeps the page"
    );
    assert_eq!(text(&app, "todos"), "buy milk");
    assert!(text(&app, "todo-count").starts_with("1 of 1"));
    // A bad email is stopped with a message.
    let (x, y) = center(&mut app, "email");
    headless::click(&mut app, &f, x, y);
    headless::type_text(&mut app, &f, "not-an-email");
    let (x, y) = center(&mut app, "send");
    headless::click(&mut app, &f, x, y);
    assert_eq!(
        app.page.as_ref().unwrap().url.as_str(),
        "cognet://demo/script.html"
    );
    assert!(text(&app, "msg").contains("doesn't look like"));
}

#[test]
fn timers_advance_and_scripts_can_be_turned_off() {
    let (mut app, _f) = open("cognet://demo/script.html");
    app.advance_script_clock(1000.0);
    app.advance_script_clock(1000.0);
    assert_eq!(text(&app, "clock"), "2");

    let fetcher = Fetcher::new();
    let mut off = BrowserApp::with_fetcher(fetcher.clone());
    off.set_javascript(false);
    off.set_size(1000.0, 800.0);
    headless::type_address(&mut off, &fetcher, "cognet://demo/script.html");
    assert!(off
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id("nojs")
        .is_some());
}

#[test]
fn eval_and_title_changes() {
    let (mut app, f) = open("cognet://demo/script.html");
    assert_eq!(app.eval_script("document.title = 'Renamed'; 1 + 1"), "2");
    headless::settle(&mut app, &f);
    assert_eq!(app.window_title(), "Renamed - Cognet");
    // A script error is kept, not fatal.
    app.eval_script("throw new Error('oops')");
    let (_, errors) = app.script_console();
    assert!(errors.iter().any(|e| e.contains("oops")), "{errors:?}");
}

#[test]
fn fetch_reads_bundled_data() {
    let (mut app, f) = open("cognet://demo/script.html");
    let (x, y) = center(&mut app, "load");
    headless::click(&mut app, &f, x, y);
    assert_eq!(
        text(&app, "features"),
        "inspectorJavaScriptdownloadscrash safety"
    );
}

mod network {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};

    fn respond(mut s: TcpStream, other: u16) {
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut first = String::new();
        if r.read_line(&mut first).is_err() {
            return;
        }
        let mut origin = String::new();
        loop {
            let mut l = String::new();
            if r.read_line(&mut l).unwrap_or(0) == 0 || l == "\r\n" {
                break;
            }
            if l.to_ascii_lowercase().starts_with("origin:") {
                origin = l[7..].trim().to_string();
            }
        }
        let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
        let (ct, extra, body): (&str, String, String) = match path.as_str() {
            "/page.html" => (
                "text/html",
                String::new(),
                format!(
                    r#"<p id=a>-</p><p id=b>-</p><p id=c>-</p><script>
                fetch('/api').then(r => r.json()).then(d => document.getElementById('a').textContent = d.msg);
                fetch('http://127.0.0.1:{other}/open').then(r => r.text()).then(t => document.getElementById('b').textContent = t);
                fetch('http://127.0.0.1:{other}/closed').then(r => r.text(), e => 'blocked').then(t => document.getElementById('c').textContent = t);
                </script>"#
                ),
            ),
            "/api" => (
                "application/json",
                String::new(),
                r#"{"msg":"same origin"}"#.into(),
            ),
            "/open" => (
                "text/plain",
                format!("Access-Control-Allow-Origin: {origin}\r\n"),
                "cors ok".into(),
            ),
            "/closed" => ("text/plain", String::new(), "secret".into()),
            _ => ("text/plain", String::new(), "no route".into()),
        };
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
            body.len()
        );
        let _ = s.write_all(head.as_bytes());
        let _ = s.write_all(body.as_bytes());
    }

    fn server(other: std::sync::Arc<std::sync::atomic::AtomicU16>) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let o = other.load(std::sync::atomic::Ordering::SeqCst);
                std::thread::spawn(move || respond(s, o));
            }
        });
        port
    }

    #[test]
    fn fetch_follows_the_same_origin_rules() {
        use std::sync::atomic::{AtomicU16, Ordering};
        use std::sync::Arc;
        let other = Arc::new(AtomicU16::new(0));
        let a = server(other.clone());
        let b = server(Arc::new(AtomicU16::new(0)));
        other.store(b, Ordering::SeqCst);
        let (app, _f) = open(&format!("http://127.0.0.1:{a}/page.html"));
        assert_eq!(text(&app, "a"), "same origin");
        assert_eq!(
            text(&app, "b"),
            "cors ok",
            "allowed by Access-Control-Allow-Origin"
        );
        assert_eq!(
            text(&app, "c"),
            "blocked",
            "no CORS header: the page can't read it"
        );
    }
}

#[test]
fn the_window_tells_scripts_about_scrolling_and_its_size() {
    let dir = std::env::temp_dir().join(format!("cognet-window-events-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.html");
    std::fs::write(
        &file,
        "<p id=log></p><div style='height:5000px'></div><script>
         const log = document.getElementById('log');
         addEventListener('scroll', () => log.textContent += ' at ' + scrollY);
         document.addEventListener('scroll', () => log.textContent += ' doc');
         onresize = () => log.textContent += ' size ' + innerWidth;
         setTimeout(() => location.href = 'b.html', 100000)</script>",
    )
    .unwrap();
    let (mut app, _f) = open(url::Url::from_file_path(&file).unwrap().as_str());
    app.run_page_scripts();
    assert_eq!(text(&app, "log"), "", "nothing moved yet");
    app.scroll_by(120.0);
    app.run_page_scripts();
    app.run_page_scripts();
    assert_eq!(text(&app, "log").trim(), "doc at 120");
    app.set_size(700.0, 900.0);
    app.run_page_scripts();
    let width = app.view_rect().width.round();
    assert!(text(&app, "log").ends_with(&format!("size {width}")));
    // What a timer asks for is work for the host straight away.
    assert!(!app.has_work());
    app.advance_script_clock(100_001.0);
    app.run_page_scripts();
    assert!(app.has_work());
    let _ = std::fs::remove_dir_all(&dir);
}
