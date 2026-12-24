//! Pages in rooms of their own (3.4): one process per site, driven by the
//! window over pipes. These tests start real `cognet --room` processes.

use cognet_browser::Fetcher;
use cognet_shell::app::BrowserApp;
use cognet_shell::headless;
use cognet_shell::room::host::Rooms;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use url::Url;

fn window() -> (BrowserApp, Fetcher) {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(900.0, 600.0);
    let mut rooms = Rooms::new(
        env!("CARGO_BIN_EXE_cognet").into(),
        fetcher.clone(),
        Arc::new(|| {}),
    );
    rooms.sandbox = std::env::var_os("COGNET_TEST_NO_SANDBOX").is_none();
    app.rooms = Some(Rc::new(rooms));
    (app, fetcher)
}

/// Let the window take in what the rooms say until `done`, or ten seconds.
fn wait(app: &mut BrowserApp, f: &Fetcher, done: impl Fn(&BrowserApp) -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(10);
    let mut canvas = cognet_shell::canvas::Canvas::new(900, 600, 1.0);
    while Instant::now() < until {
        app.room_news();
        headless::settle(app, f);
        app.draw(&mut canvas);
        if done(app) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

/// A server for test pages: `f(path) -> (content type, body)`.
fn serve(
    f: impl Fn(&str) -> (String, String) + Send + Sync + 'static,
) -> (u16, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let f = Arc::new(f);
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let f = f.clone();
            let log = log.clone();
            std::thread::spawn(move || {
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
                    head.push(b[0]);
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                log.lock().unwrap().push(head.clone());
                let (kind, body) = f(&path);
                let reply = if let Some(to) = kind.strip_prefix("redirect:") {
                    format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                };
                let _ = s.write_all(reply.as_bytes());
            });
        }
    });
    (port, seen)
}

fn html(body: &str) -> (String, String) {
    ("text/html".into(), body.into())
}

/// The colour of the room's picture at a point below the toolbar.
fn pixel(app: &BrowserApp, x: u32, y: u32) -> Option<[u8; 3]> {
    let (w, _, px) = app.remote_picture()?;
    let i = ((y * w + x) * 4) as usize;
    Some([*px.get(i)?, px[i + 1], px[i + 2]])
}

#[test]
fn a_page_runs_and_draws_in_its_own_process() {
    let dir = std::env::temp_dir().join(format!("cognet-room-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let page = dir.join("red.html");
    std::fs::write(
        &page,
        "<title>Red page</title><body style='margin:0;background:#ff0000'>\
         <script>document.title = 'Red page ' + (1 + 1)</script></body>",
    )
    .unwrap();
    let (mut app, f) = window();
    app.navigate_to(Url::from_file_path(&page).unwrap());
    assert!(app.remote_room().is_some(), "the page went to a room");
    assert!(
        wait(&mut app, &f, |a| a
            .remote_page()
            .is_some_and(|p| p.1 == "Red page 2")
            && pixel(a, 50, 50) == Some([255, 0, 0])),
        "the room ran the script and drew the page: {:?} {:?}",
        app.remote_page(),
        pixel(&app, 50, 50)
    );
    // The window's own process has no page: it only shows the room's picture.
    assert!(app.page.is_none());
    assert_eq!(app.tab_info(0).0, "Red page 2");
    let rooms = app.rooms.clone().unwrap();
    let list = rooms.list();
    eprintln!("rooms: {list:?}, window pid {}", std::process::id());
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].1, "file:");
    assert_ne!(list[0].2, std::process::id(), "another process");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn another_site_goes_to_another_room_and_back_comes_back() {
    let (a_port, _) = serve(|_| {
        html("<title>A</title><a id=go href='LINK' style='display:block;height:300px'>to B</a>")
    });
    let (b_port, _) = serve(|_| html("<title>B</title><p>B page</p>"));
    let a = format!("http://127.0.0.1:{a_port}/");
    let b = format!("http://localhost:{b_port}/b");
    // A's link goes to B (another site: localhost is not 127.0.0.1).
    let (a2_port, _) = {
        let b = b.clone();
        serve(move |_| {
            html(&format!(
                "<title>A</title><body style='margin:0'><a id=go href='{b}' style='display:block;height:300px'>to B</a>"
            ))
        })
    };
    let _ = a;
    let a = format!("http://127.0.0.1:{a2_port}/");
    let (mut app, f) = window();
    app.navigate_to(Url::parse(&a).unwrap());
    assert!(wait(&mut app, &f, |a| a
        .remote_page()
        .is_some_and(|p| p.1 == "A" && !p.2)));
    let room_a = app.remote_room().unwrap();
    // Click the link, in the room's part of the window.
    let top = app.chrome_height();
    app.mouse_move(50.0, top + 50.0);
    app.mouse_down(50.0, top + 50.0);
    app.mouse_up();
    assert!(
        wait(&mut app, &f, |a| a
            .remote_page()
            .is_some_and(|p| p.1 == "B" && !p.2)),
        "B was shown: {:?}",
        app.remote_page()
    );
    let room_b = app.remote_room().unwrap();
    assert_ne!(room_a, room_b, "B has a room of its own");
    assert_eq!(app.nav.history.entries().len(), 2);
    // Back, to A's site, in a room again.
    app.press(cognet_shell::app::Button::Back);
    assert!(
        wait(&mut app, &f, |a| a
            .remote_page()
            .is_some_and(|p| p.1 == "A" && !p.2)),
        "back to A: {:?}",
        app.remote_page()
    );
    assert_eq!(app.nav.history.index(), Some(0));
    // And forward to B.
    app.press(cognet_shell::app::Button::Forward);
    assert!(
        wait(&mut app, &f, |a| a
            .remote_page()
            .is_some_and(|p| p.1 == "B" && !p.2)),
        "forward to B: {:?}",
        app.remote_page()
    );
    assert_eq!(app.nav.history.index(), Some(1));
    let _ = b_port;
}

#[test]
fn a_crashed_room_loses_only_its_own_pages() {
    let (a_port, _) = serve(|_| html("<title>A</title>A"));
    let (b_port, _) = serve(|_| html("<title>B</title>B"));
    let (mut app, f) = window();
    app.navigate_to(Url::parse(&format!("http://127.0.0.1:{a_port}/")).unwrap());
    assert!(wait(&mut app, &f, |a| a
        .remote_page()
        .is_some_and(|p| p.1 == "A")));
    app.open_tab(Url::parse(&format!("http://localhost:{b_port}/")).unwrap());
    assert!(wait(&mut app, &f, |a| a
        .remote_page()
        .is_some_and(|p| p.1 == "B")));
    // B's process dies.
    app.eval_remote("x");
    let rooms = app.rooms.clone().unwrap();
    let room_b = app.remote_room().unwrap();
    rooms.send(
        room_b,
        &cognet_shell::room::ToRoom::Command {
            what: cognet_shell::room::command::CRASH,
            arg: String::new(),
        },
    );
    assert!(
        wait(&mut app, &f, |a| a.remote_room().is_none()),
        "the tab noticed"
    );
    assert!(
        app.page.as_ref().is_some_and(|p| p.is_error()),
        "B's tab says what happened"
    );
    // A goes on.
    app.select_tab(0);
    assert!(app.remote_page().is_some_and(|p| p.1 == "A"));
    assert!(wait(&mut app, &f, |a| {
        a.remote_picture().is_some_and(|p| p.0 > 0)
    }));
    assert_eq!(rooms.list().len(), 1);
}
