//! Warnings about dangerous sites (5.0), with pages in rooms and without.

use coggg_browser::Fetcher;
use coggg_shell::app::BrowserApp;
use coggg_shell::canvas::Canvas;
use coggg_shell::headless;
use coggg_shell::room::host::Rooms;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use url::Url;

type Hits = Arc<Mutex<Vec<String>>>;

/// Pages, and a list that has `bad.localhost` on it.
fn serve() -> (u16, Hits) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let hits = Hits::default();
    let seen = hits.clone();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut b = [0; 4096];
            let n = s.read(&mut b).unwrap_or(0);
            let head = String::from_utf8_lossy(&b[..n]).into_owned();
            let path = head.split(' ').nth(1).unwrap_or("").to_string();
            let host = head.to_ascii_lowercase();
            let host = host.split("host: ").nth(1).unwrap_or("");
            let host = host.split(':').next().unwrap_or("").to_string();
            seen.lock().unwrap().push(format!("{host}{path}"));
            let (kind, body) = match path.as_str() {
                "/list.txt" => ("text/plain", "0.0.0.0 bad.localhost\n".to_string()),
                "/go" => ("redirect", format!("http://bad.localhost:{port}/")),
                "/link" => (
                    "text/html",
                    format!("<title>link</title><body style=margin:0><a href='http://bad.localhost:{port}/' style='display:block;height:200px'>x</a><img src='http://bad.localhost:{port}/a.png'>"),
                ),
                _ => ("text/html", format!("<title>at {host}</title>")),
            };
            let _ = if kind == "redirect" {
                write!(s, "HTTP/1.1 302 Go\r\nLocation: {body}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            } else {
                write!(s, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
            };
        }
    });
    (port, hits)
}

fn until(app: &mut BrowserApp, f: &Fetcher, title: &str) {
    let mut canvas = Canvas::new(900, 600, 1.0);
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        app.room_news();
        headless::settle(app, f);
        app.draw(&mut canvas);
        if app.tab_info(app.active_tab()).0 == title {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("not {title:?} but {:?}", app.tab_info(app.active_tab()));
}

fn all_of_it(rooms: bool) {
    let dir = std::env::temp_dir().join(format!("coggg-safe-{rooms}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (port, hits) = serve();
    let u = |s: &str| Url::parse(&s.replace("PORT", &port.to_string())).unwrap();
    let f = Fetcher::with_profile(&dir);
    let mut app = BrowserApp::with_fetcher(f.clone());
    app.set_size(900.0, 600.0);
    if rooms {
        let exe = env!("CARGO_BIN_EXE_coggg").into();
        app.rooms = Some(Rc::new(Rooms::new(exe, f.clone(), Arc::new(|| {}))));
    }
    let mut s = f.settings();
    s.set("dangers", u("http://localhost:PORT/list.txt").as_str())
        .unwrap();
    f.set_settings(s);
    // The list comes in the background.
    app.navigate_to(u("http://ok.localhost:PORT/"));
    until(&mut app, &f, "at ok.localhost");
    let end = Instant::now() + Duration::from_secs(5);
    while !dir.join("dangerous.txt").exists() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(50));
    // Typed, by a redirect, and by a link.
    app.navigate_to(u("http://bad.localhost:PORT/"));
    until(&mut app, &f, "Warning");
    app.navigate_to(u("http://ok.localhost:PORT/go"));
    until(&mut app, &f, "Warning");
    app.navigate_to(u("http://ok.localhost:PORT/link"));
    until(&mut app, &f, "link");
    app.mouse_move(100.0, 150.0);
    app.mouse_down(100.0, 150.0);
    app.mouse_up();
    until(&mut app, &f, "Warning");
    let asked = |h: &str| hits.lock().unwrap().iter().any(|x| x.starts_with(h));
    assert!(!asked("bad.localhost"), "{hits:?}");
    // The user goes on all the same.
    let doc = &app.page.as_ref().unwrap().styled.doc;
    let b = doc.get_element_by_id("open").unwrap();
    let r = app.rendering().unwrap();
    let r = match r.layout.find(b) {
        Some(b) => b.dims.border_box(),
        None => r.layout.inline_rects(b)[0],
    };
    let (x, y) = (r.x + 5.0, r.y + 5.0 + app.chrome_height());
    app.mouse_move(x, y);
    app.mouse_down(x, y);
    app.mouse_up();
    until(&mut app, &f, "at bad.localhost");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_listed_site_is_not_opened_unasked() {
    all_of_it(false);
}

#[test]
fn a_listed_site_is_not_opened_unasked_from_a_room() {
    all_of_it(true);
}
