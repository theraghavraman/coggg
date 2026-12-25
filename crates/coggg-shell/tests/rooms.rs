//! Pages in rooms of their own (3.4): one process per site, driven by the
//! window over pipes. These tests start real `coggg --room` processes.

use coggg_browser::Fetcher;
use coggg_shell::app::BrowserApp;
use coggg_shell::headless;
use coggg_shell::room::host::Rooms;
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
        env!("CARGO_BIN_EXE_coggg").into(),
        fetcher.clone(),
        Arc::new(|| {}),
    );
    rooms.sandbox = std::env::var_os("COGGG_TEST_NO_SANDBOX").is_none();
    app.rooms = Some(Rc::new(rooms));
    (app, fetcher)
}

/// Let the window take in what the rooms say until `done`, or ten seconds.
fn wait(app: &mut BrowserApp, f: &Fetcher, done: impl Fn(&BrowserApp) -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(10);
    let mut canvas = coggg_shell::canvas::Canvas::new(900, 600, 1.0);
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
    serve_with_body(move |path, _| f(path))
}

/// Like [`serve`], with what a request sends: `f(path, body)`.
fn serve_with_body(
    f: impl Fn(&str, &str) -> (String, String) + Send + Sync + 'static,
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
                let length = head
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())?
                    })
                    .unwrap_or(0);
                let mut sent = vec![0u8; length.min(1 << 20)];
                let _ = s.read_exact(&mut sent);
                let sent = String::from_utf8_lossy(&sent).into_owned();
                log.lock().unwrap().push(head.clone());
                let (kind, body) = f(&path, &sent);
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
    let dir = std::env::temp_dir().join(format!("coggg-room-{}", std::process::id()));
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
    if cfg!(target_os = "linux") && rooms.sandbox {
        assert!(
            list[0].3.contains("self-test passed"),
            "the sandbox: {}",
            list[0].3
        );
    }
    // coggg://processes lists the room, in the window's own process.
    app.note_processes();
    app.open_tab(Url::parse("coggg://processes").unwrap());
    assert!(app.remote_room().is_none());
    headless::settle(&mut app, &f);
    let text = app.eval_script("document.body.textContent");
    assert!(text.contains("Files on this computer"), "{text}");
    assert!(text.contains(&list[0].2.to_string()), "{text}");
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
    app.press(coggg_shell::app::Button::Back);
    assert!(
        wait(&mut app, &f, |a| a
            .remote_page()
            .is_some_and(|p| p.1 == "A" && !p.2)),
        "back to A: {:?}",
        app.remote_page()
    );
    assert_eq!(app.nav.history.index(), Some(0));
    // And forward to B.
    app.press(coggg_shell::app::Button::Forward);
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
        &coggg_shell::room::ToRoom::Command {
            what: coggg_shell::room::command::CRASH,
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

/// Click in the room's part of the window.
fn click(app: &mut BrowserApp, x: f32, y: f32) {
    let top = app.chrome_height();
    app.mouse_move(x, top + y);
    app.mouse_down(x, top + y);
    app.mouse_up();
}

fn title_is(want: &str) -> impl Fn(&BrowserApp) -> bool + '_ {
    move |a| a.remote_page().is_some_and(|p| p.1 == want && !p.2)
}

#[test]
fn a_redirect_to_another_site_moves_the_tab() {
    let (b_port, _) = serve(|_| html("<title>B</title>B"));
    let (a_port, _) = serve(move |path| {
        if path == "/go" {
            (
                format!("redirect:http://localhost:{b_port}/landed"),
                String::new(),
            )
        } else {
            html("<title>A</title><body style='margin:0'><a href='/go' style='display:block;height:300px'>go</a>")
        }
    });
    let (mut app, f) = window();
    app.navigate_to(Url::parse(&format!("http://127.0.0.1:{a_port}/")).unwrap());
    assert!(wait(&mut app, &f, title_is("A")));
    let room_a = app.remote_room().unwrap();
    click(&mut app, 50.0, 50.0);
    assert!(
        wait(&mut app, &f, title_is("B")),
        "B after the redirect: {:?}",
        app.remote_page()
    );
    assert_ne!(app.remote_room(), Some(room_a), "B is in another process");
    let url = app.remote_page().unwrap().0.unwrap();
    assert_eq!(url.as_str(), format!("http://localhost:{b_port}/landed"));
    assert_eq!(app.nav.history.entries().len(), 2);
    app.press(coggg_shell::app::Button::Back);
    assert!(
        wait(&mut app, &f, title_is("A")),
        "back: {:?}",
        app.remote_page()
    );
}

#[test]
fn a_form_posts_to_its_own_site_and_to_another() {
    let (b_port, _) = serve_with_body(|_, body| html(&format!("<title>B got {body}</title>")));
    let (a_port, _) = serve_with_body(move |path, body| {
        if path == "/same" {
            return html(&format!("<title>A got {body}</title>"));
        }
        let action = if path == "/other" {
            format!("http://localhost:{b_port}/post")
        } else {
            "/same".into()
        };
        html(&format!(
            "<title>Form</title><body style='margin:0'><form method=post action='{action}'>\
             <input type=hidden name=word value=tea>\
             <button style='display:block;width:300px;height:200px'>Send</button></form>"
        ))
    });
    let (mut app, f) = window();
    app.navigate_to(Url::parse(&format!("http://127.0.0.1:{a_port}/")).unwrap());
    assert!(wait(&mut app, &f, title_is("Form")));
    click(&mut app, 50.0, 50.0);
    assert!(
        wait(&mut app, &f, title_is("A got word=tea")),
        "same site: {:?}",
        app.remote_page()
    );
    app.navigate_to(Url::parse(&format!("http://127.0.0.1:{a_port}/other")).unwrap());
    assert!(wait(&mut app, &f, title_is("Form")));
    let room_a = app.remote_room().unwrap();
    click(&mut app, 50.0, 50.0);
    assert!(
        wait(&mut app, &f, title_is("B got word=tea")),
        "other site: {:?}",
        app.remote_page()
    );
    assert_ne!(app.remote_room(), Some(room_a));
}

#[test]
fn cookies_and_storage_outlive_the_room_and_stay_with_their_site() {
    let (b_port, _) = serve(|_| {
        html("<title>B</title><script>document.title = 'B sees [' + document.cookie + '][' + localStorage.length + ']'</script>")
    });
    let (a_port, seen) = serve(|path| {
        if path == "/set" {
            html("<title>set</title><script>document.cookie = 'tea=green'; localStorage.setItem('cup', 'blue'); document.title = 'set done'</script>")
        } else {
            html("<title>A</title><script>document.title = 'A sees [' + document.cookie + '][' + localStorage.getItem('cup') + ']'</script>")
        }
    });
    let (mut app, f) = window();
    app.navigate_to(Url::parse(&format!("http://127.0.0.1:{a_port}/set")).unwrap());
    assert!(wait(&mut app, &f, title_is("set done")));
    let room_a = app.remote_room().unwrap();
    app.navigate_to(Url::parse(&format!("http://localhost:{b_port}/")).unwrap());
    assert!(
        wait(&mut app, &f, title_is("B sees [][0]")),
        "B sees nothing of A: {:?}",
        app.remote_page()
    );
    let rooms = app.rooms.clone().unwrap();
    assert!(
        rooms.list().iter().all(|r| r.0 != room_a),
        "A's room ended when its last page went"
    );
    app.navigate_to(Url::parse(&format!("http://127.0.0.1:{a_port}/read")).unwrap());
    assert!(
        wait(&mut app, &f, title_is("A sees [tea=green][blue]")),
        "a new room for A sees what A kept: {:?}",
        app.remote_page()
    );
    // And the cookie went out with the request, from the window.
    let log = seen.lock().unwrap();
    assert!(log
        .iter()
        .any(|h| h.starts_with("GET /read") && h.contains("tea=green")));
}

#[test]
fn window_open_and_post_message_between_sites() {
    let (b_port, _) = serve(|_| {
        html(
            "<title>B</title><script>\
              onmessage = e => { document.title = 'B got ' + e.data + ' from ' + e.origin };\
              opener.postMessage('ping', '*');</script>",
        )
    });
    let (a_port, _) = serve(move |_| {
        html(&format!(
            "<title>A</title><body style='margin:0'>\
             <div id=d style='height:300px' onclick=\"window.open('http://localhost:{b_port}/b')\">open</div><script>\
             onmessage = e => {{ document.title = 'A got ' + e.data + ' from ' + e.origin; e.source.postMessage('pong', 'http://localhost:{b_port}') }};\
             </script>"
        ))
    });
    let (mut app, f) = window();
    app.navigate_to(Url::parse(&format!("http://127.0.0.1:{a_port}/")).unwrap());
    assert!(wait(&mut app, &f, title_is("A")));
    let room_a = app.remote_room().unwrap();
    click(&mut app, 50.0, 50.0);
    let b_said = format!("B got pong from http://127.0.0.1:{a_port}");
    assert!(
        wait(&mut app, &f, title_is(&b_said)),
        "B heard back from A: {:?}; A: {:?}",
        app.remote_page(),
        app.tab_info(0)
    );
    assert_eq!(app.tab_count(), 2);
    assert_ne!(app.remote_room(), Some(room_a), "B is in another process");
    app.select_tab(0);
    let a_said = format!("A got ping from http://localhost:{b_port}");
    assert!(
        wait(&mut app, &f, title_is(&a_said)),
        "A heard from B: {:?}",
        app.remote_page()
    );
}

#[test]
fn extensions_work_beside_pages_in_rooms() {
    let dir = std::env::temp_dir().join(format!("coggg-room-ext-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let files = [
        (
            "manifest.json",
            r#"{ "manifest_version": 3, "name": "Room test", "version": "1",
                "permissions": ["scripting", "storage", "contextMenus"],
                "host_permissions": ["http://localhost/*"],
                "background": { "service_worker": "bg.js" },
                "content_scripts": [{ "matches": ["http://localhost/*"], "js": ["content.js"], "css": ["style.css"] }] }"#,
        ),
        ("style.css", "body { background: rgb(0, 255, 0) !important }"),
        (
            "content.js",
            "chrome.runtime.sendMessage({ host: location.host }, (r) => {
               document.title = 'answer ' + r.back;
               chrome.runtime.sendMessage({ run: true });
             });",
        ),
        (
            "bg.js",
            "chrome.runtime.onInstalled.addListener(() => {
               chrome.contextMenus.create({ id: 'tell', title: 'Tell the page', contexts: ['page'] });
             });
             chrome.contextMenus.onClicked.addListener((info, tab) => {
               chrome.scripting.executeScript({ target: { tabId: tab.id }, files: ['clicked.js'] });
             });
             chrome.runtime.onMessage.addListener((m, sender, reply) => {
               if (m.run) {
                 chrome.scripting.executeScript({ target: { tabId: sender.tab.id }, files: ['inject.js'] });
                 chrome.scripting.insertCSS({ target: { tabId: sender.tab.id }, css: 'body { background: rgb(0, 0, 255) !important }' });
                 return;
               }
               reply({ back: 'from the background for ' + new URL(sender.url).hostname + ' in tab ' + (sender.tab.id > 0) });
             });",
        ),
        ("inject.js", "document.title = 'injected after ' + document.title;"),
        ("clicked.js", "document.title = 'clicked';"),
    ];
    for (n, t) in files {
        std::fs::write(dir.join(n), t).unwrap();
    }
    let (port, _) = serve(|_| html("<title>Page</title><body style='margin:0;height:400px'>x"));
    let (mut app, f) = window();
    f.extensions().add(dir.to_str().unwrap()).unwrap();
    app.navigate_to(Url::parse(&format!("http://localhost:{port}/")).unwrap());
    assert!(app.remote_room().is_some());
    let want = "injected after answer from the background for localhost in tab true";
    assert!(
        wait(&mut app, &f, title_is(want)),
        "the content script ran in the room and talked to the background: {:?}",
        app.remote_page()
    );
    assert!(
        wait(&mut app, &f, |a| pixel(a, 300, 100) == Some([0, 0, 255])),
        "insertCSS reached the room: {:?}",
        pixel(&app, 300, 100)
    );
    // The extension's entry in the page's right-click menu.
    let top = app.chrome_height();
    app.context_menu(300.0, top + 100.0);
    assert!(
        wait(&mut app, &f, |a| a.menu().is_some_and(|m| m
            .items
            .iter()
            .any(|i| i.label == "Tell the page"))),
        "the menu has the extension's entry"
    );
    let item = app
        .menu()
        .unwrap()
        .items
        .iter()
        .find(|i| i.label == "Tell the page")
        .and_then(|i| i.command.clone())
        .unwrap();
    app.close_menu();
    app.run_command(item);
    assert!(
        wait(&mut app, &f, title_is("clicked")),
        "the click reached the background and back: {:?}",
        app.remote_page()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// What uBlock Origin Lite leans on: rules that block requests, and scripts
/// for pages that an extension registers while it runs.
#[test]
fn blocking_rules_and_registered_scripts_reach_rooms() {
    let dir = std::env::temp_dir().join(format!("coggg-room-rules-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let files = [
        (
            "manifest.json",
            r#"{ "manifest_version": 3, "name": "Rules", "version": "1",
                "permissions": ["declarativeNetRequest", "scripting"],
                "host_permissions": ["http://localhost/*"],
                "background": { "service_worker": "bg.js" },
                "declarative_net_request": { "rule_resources": [{ "id": "r", "enabled": true, "path": "rules.json" }] } }"#,
        ),
        (
            "rules.json",
            r#"[{ "id": 1, "priority": 1, "action": { "type": "block" },
                  "condition": { "urlFilter": "blocked.js", "resourceTypes": ["script"] } }]"#,
        ),
        (
            "bg.js",
            "chrome.scripting.registerContentScripts([{ id: 'dyn', matches: ['http://localhost/*'], js: ['dyn.js'], runAt: 'document_end' }]);",
        ),
        ("dyn.js", "document.title = 'registered ' + (document.documentElement.dataset.ran || 'none');"),
    ];
    for (n, t) in files {
        std::fs::write(dir.join(n), t).unwrap();
    }
    let (port, seen) = serve(|path| {
        match path {
        "/blocked.js" => (
            "text/javascript".into(),
            "document.documentElement.dataset.ran = 'blocked';".into(),
        ),
        "/ok.js" => (
            "text/javascript".into(),
            "document.documentElement.dataset.ran = (document.documentElement.dataset.ran || '') + 'ok';".into(),
        ),
        _ => html("<title>Page</title><script src=/blocked.js></script><script src=/ok.js></script>"),
    }
    });
    let (mut app, f) = window();
    f.extensions().add(dir.to_str().unwrap()).unwrap();
    // The background script registers its script for pages.
    let registered = |f: &Fetcher| !f.extensions().list()[0].far_state().0.is_empty();
    let until = Instant::now() + Duration::from_secs(10);
    while !registered(&f) && Instant::now() < until {
        headless::settle(&mut app, &f);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(registered(&f), "the script was registered");
    app.navigate_to(Url::parse(&format!("http://localhost:{port}/")).unwrap());
    assert!(app.remote_room().is_some());
    assert!(
        wait(&mut app, &f, title_is("registered ok")),
        "the registered script ran in the room, after the page's: {:?}",
        app.remote_page()
    );
    let asked = seen.lock().unwrap();
    assert!(asked.iter().any(|h| h.starts_with("GET /ok.js")));
    assert!(
        !asked.iter().any(|h| h.starts_with("GET /blocked.js")),
        "the rule blocked the request in the window"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// How fast a room's pictures reach the window: a box that moves on every
/// frame, and a page that changes all over. Prints what it measured.
#[test]
fn drawing_speed() {
    let (port, _) = serve(|path| {
        match path {
        "/all" => html(
            "<title>All</title><body style='margin:0'><div id=d style='width:100%;height:600px'></div><script>
             let n = 0; function f() { n++; d.style.background = n % 2 ? 'rgb(200,0,0)' : 'rgb(0,0,200)'; requestAnimationFrame(f) } f();
             </script>",
        ),
        _ => html(
            "<title>Box</title><body style='margin:0'><div id=d style='position:absolute;top:100px;width:40px;height:40px;background:red'></div><script>
             let n = 0; function f() { n++; d.style.left = (n % 400) + 'px'; requestAnimationFrame(f) } f();
             </script>",
        ),
    }
    });
    for (path, name) in [("/", "a moving box"), ("/all", "the whole page")] {
        let (mut app, f) = window();
        app.navigate_to(Url::parse(&format!("http://127.0.0.1:{port}{path}")).unwrap());
        assert!(wait(&mut app, &f, |a| a
            .remote_counts()
            .is_some_and(|c| c.0 > 3)));
        let (p0, b0) = app.remote_counts().unwrap();
        let start = Instant::now();
        let mut canvas = coggg_shell::canvas::Canvas::new(900, 600, 1.0);
        while start.elapsed() < Duration::from_secs(3) {
            app.room_news();
            headless::settle(&mut app, &f);
            app.draw(&mut canvas);
            std::thread::sleep(Duration::from_millis(1));
        }
        let (p1, b1) = app.remote_counts().unwrap();
        let secs = start.elapsed().as_secs_f64();
        let pictures = (p1 - p0) as f64 / secs;
        let kb = (b1 - b0) as f64 / (p1 - p0).max(1) as f64 / 1024.0;
        eprintln!(
            "drawing speed, {name} at 900 x 600: {pictures:.0} pictures a second, {kb:.0} KB each"
        );
        assert!(pictures > 5.0, "{name}: {pictures} pictures a second");
    }
}

/// Pages that try to hang, crash or exhaust the browser, each in a room:
/// the window must go on answering. Slow, so only on request:
/// `cargo test --release -p coggg-shell --test rooms hostile -- --ignored --nocapture`.
#[test]
#[ignore]
fn hostile_pages_leave_the_window_free() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/hostile-pages");
    let mut pages: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "html"))
        .collect();
    pages.sort();
    let (mut app, f) = window();
    let mut canvas = coggg_shell::canvas::Canvas::new(900, 600, 1.0);
    let mut worst_of_all = Duration::ZERO;
    for page in &pages {
        app.open_tab(Url::from_file_path(page).unwrap());
        let tab = app.tab_count() - 1;
        let start = Instant::now();
        let mut worst = Duration::ZERO;
        while start.elapsed() < Duration::from_secs(4) {
            let t = Instant::now();
            app.room_news();
            headless::settle(&mut app, &f);
            app.draw(&mut canvas);
            worst = worst.max(t.elapsed());
            std::thread::sleep(Duration::from_millis(5));
        }
        let shown = app.remote_page().map(|p| p.1).unwrap_or_default();
        eprintln!(
            "{:<28} longest wait of the window {:>4} ms; page: {}",
            page.file_stem().unwrap().to_string_lossy(),
            worst.as_millis(),
            shown.chars().take(60).collect::<String>()
        );
        worst_of_all = worst_of_all.max(worst);
        app.close_tab(tab);
    }
    eprintln!(
        "{} pages; the window waited at most {} ms",
        pages.len(),
        worst_of_all.as_millis()
    );
    // The window still shows a page of its own at once, and a room's.
    let (port, _) = serve(|_| html("<title>Fine</title>fine"));
    app.navigate_to(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
    assert!(wait(&mut app, &f, title_is("Fine")));
    assert!(
        worst_of_all < Duration::from_millis(500),
        "{worst_of_all:?}"
    );
}

// ------------------------------------------- frames of other sites (3.8)

/// Which processes there are: the site and how many pages each has.
fn processes(app: &BrowserApp) -> Vec<(String, usize)> {
    let list = app.rooms.as_ref().unwrap().list();
    let mut v: Vec<_> = list.into_iter().map(|r| (r.1, r.4)).collect();
    v.sort();
    v
}

/// The page around, with a frame of another site at (50, 40), 300 by 200.
fn around(b_port: u16, more: &str) -> String {
    format!(
        "<title>A</title><body style='margin:0;background:#00ff00;height:3000px'>\
         <iframe id=f name=its src='http://localhost:{b_port}/b' \
         style='position:absolute;left:50px;top:40px;width:300px;height:200px;border:0'></iframe>\
         <script>var heard=[];onmessage=e=>{{heard.push(e.data+'|'+e.origin+'|'+(e.source===f.contentWindow));\
         document.title=heard.join(' ; ')}};{more}</script>"
    )
}

#[test]
fn a_frame_of_another_site_runs_in_that_sites_process() {
    let (b_port, seen) = serve(|p| {
        match p {
        "/b" => html(
            "<body style='margin:0;background:#0000ff'><script>\
             let sees;try{sees=parent.document?'sees it':'nothing'}catch(e){sees=e.name}\
             localStorage.k='1';document.cookie='c=1';\
             parent.postMessage('hello '+sees+' '+(top===parent)+' '+(window!==parent)+' '+name+' '+innerWidth+'x'+innerHeight\
              +' '+document.referrer+' '+Object.keys(localStorage),'*');\
             onmessage=e=>parent.postMessage('got '+e.data+' from '+e.origin+' '+(e.source===parent)+' '+(document.cookie||'no cookie'),e.origin)\
             </script>",
        ),
        _ => html(""),
    }
    });
    let (a_port, _) = serve(move |_| {
        html(&around(
            b_port,
            "f.onload=()=>{let c;try{c=''+f.contentWindow.document}catch(e){c=e.name}\
             f.contentWindow.postMessage('hi '+c+' '+f.contentDocument,'http://localhost:'+f.src.split(':')[2].split('/')[0])}",
        ))
    });
    let (mut app, f) = window();
    let a = format!("http://127.0.0.1:{a_port}");
    app.navigate_to(Url::parse(&a).unwrap());
    let want = format!(
        "hello SecurityError true true its 300x200 {a}/ k|http://localhost:{b_port}|true ; \
         got hi SecurityError null from {a} true no cookie|http://localhost:{b_port}|true"
    );
    assert!(
        wait(&mut app, &f, |app| title_is(&want)(app)
            && pixel(app, 60, 50) == Some([0, 0, 255])),
        "what the two pages said: {:?}, pixel {:?}\n want {want}",
        app.remote_page().map(|p| p.1),
        pixel(&app, 60, 50)
    );
    // Around the frame is the page, in the frame what the other process drew.
    assert_eq!(pixel(&app, 40, 50), Some([0, 255, 0]));
    assert_eq!(pixel(&app, 349, 239), Some([0, 0, 255]));
    assert_eq!(pixel(&app, 351, 239), Some([0, 255, 0]));
    assert_eq!(
        processes(&app),
        [
            ("http://127.0.0.1".into(), 1),
            ("http://localhost".into(), 1)
        ]
    );
    let heads = seen.lock().unwrap().clone();
    let head = heads.iter().find(|h| h.starts_with("GET /b")).unwrap();
    assert!(head.contains(&format!("Referer: {a}/")), "{head}");
    // The page goes: so does the other process.
    app.navigate_to(Url::parse(&format!("{a}/empty")).unwrap());
    app.eval_remote("document.querySelector('iframe').remove()");
    assert!(
        wait(&mut app, &f, |a| processes(a).len() == 1),
        "{:?}",
        processes(&app)
    );
}

#[test]
fn mouse_wheel_and_keys_reach_a_frame_of_another_site() {
    let (b_port, _) = serve(|_| {
        html(
            "<body style='margin:0;height:900px;background:#fff'><input id=i style='width:100px;height:30px'>\
             <script>const say=t=>parent.postMessage(t,'*');\
             onclick=e=>say('click '+e.clientX+','+e.clientY+' '+e.target.tagName);\
             i.oninput=()=>say('typed '+i.value);\
             onscroll=()=>say('scrolled '+scrollY);\
             onfocus=()=>say('focus');onblur=()=>say('blur');\
             oncontextmenu=e=>{say('menu');e.preventDefault()}</script>",
        )
    });
    let (a_port, _) = serve(move |_| html(&around(b_port, "")));
    let (mut app, f) = window();
    app.navigate_to(Url::parse(&format!("http://127.0.0.1:{a_port}")).unwrap());
    let has = |t: &str| {
        let t = t.to_string();
        move |a: &BrowserApp| a.remote_page().is_some_and(|p| p.1.contains(&t))
    };
    assert!(wait(&mut app, &f, |a| pixel(a, 200, 200) == Some([255; 3])
        && pixel(a, 40, 50) == Some([0, 255, 0])));
    let top = app.chrome_height();
    click(&mut app, 50.0 + 20.0, 40.0 + 10.0);
    assert!(
        wait(&mut app, &f, has("click 20,10 INPUT")),
        "{:?}",
        app.remote_page()
    );
    assert!(has("focus")(&app));
    for k in ["h", "i"] {
        app.key(coggg_shell::app::Key::Char(k.into()), Default::default());
    }
    assert!(
        wait(&mut app, &f, has("typed hi")),
        "{:?}",
        app.remote_page()
    );
    // The wheel scrolls the frame first, then the page around it.
    app.mouse_move(200.0, top + 150.0);
    app.wheel(120.0);
    assert!(
        wait(&mut app, &f, has("scrolled 120")),
        "{:?}",
        app.remote_page()
    );
    assert_eq!(pixel(&app, 40, 50), Some([0, 255, 0]));
    app.wheel(2000.0);
    assert!(
        wait(&mut app, &f, has("scrolled 700")),
        "{:?}",
        app.remote_page()
    );
    app.wheel(100.0);
    app.eval_remote("scrollY");
    let scrolled = |a: &BrowserApp| {
        pixel(a, 200, 130) == Some([255; 3]) && pixel(a, 200, 150) == Some([0, 255, 0])
    };
    assert!(
        wait(&mut app, &f, scrolled),
        "the page around scrolled: {:?} {:?}",
        pixel(&app, 200, 130),
        pixel(&app, 200, 150)
    );
    // Its own menu, and the keyboard goes back to the page around.
    app.context_menu(200.0, top + 60.0);
    assert!(wait(&mut app, &f, has("menu")), "{:?}", app.remote_page());
    click(&mut app, 500.0, 300.0);
    assert!(wait(&mut app, &f, has("blur")), "{:?}", app.remote_page());
}

#[test]
fn a_frame_moves_between_sites_and_back() {
    let (b_port, _) = serve(|p| {
        html(&format!(
            "<body style='margin:0;background:#0000ff'>\
             <script>parent.postMessage('B {p} '+history.length,'*');onmessage=e=>{{try{{eval(e.data)}}catch(x){{parent.postMessage(''+x,'*')}}}}</script>"
        ))
    });
    let (a_port, _) = serve(move |p| match p {
        "/in" => html(
            "<body style='margin:0;background:#ff0000'><script>\
             parent.postMessage('A in '+(parent.document.title.length>0),'*')</script>",
        ),
        "/away" => (
            format!("redirect:http://localhost:{b_port}/landed"),
            String::new(),
        ),
        _ => html(&around(b_port, "")),
    });
    let (mut app, f) = window();
    let a = format!("http://127.0.0.1:{a_port}");
    app.navigate_to(Url::parse(&a).unwrap());
    let last = |t: &str| {
        let t = t.to_string();
        move |a: &BrowserApp| {
            a.remote_page()
                .is_some_and(|p| p.1.split(" ; ").last().is_some_and(|l| l.starts_with(&t)))
        }
    };
    let blue = |a: &BrowserApp| pixel(a, 60, 50) == Some([0, 0, 255]);
    let red = |a: &BrowserApp| pixel(a, 60, 50) == Some([255, 0, 0]);
    assert!(
        wait(&mut app, &f, |a| last("B /b")(a) && blue(a)),
        "{:?}",
        app.remote_page()
    );
    // Its page sends the frame to a page of the site around: that is with
    // the page around again, which it can touch.
    app.eval_remote(&format!(
        "f.contentWindow.postMessage(\"location='{a}/in'\",'*')"
    ));
    assert!(
        wait(&mut app, &f, |a| last("A in true")(a) && red(a)),
        "{:?}",
        app.remote_page()
    );
    assert!(wait(&mut app, &f, |a| processes(a).len() == 1));
    // Back: the other site's.
    app.press(coggg_shell::app::Button::Back);
    assert!(
        wait(&mut app, &f, |a| last("B /b")(a) && blue(a)),
        "{:?}",
        app.remote_page()
    );
    // A page of the site around that is redirected to the other one.
    app.eval_remote(&format!("f.src='{a}/away'"));
    assert!(
        wait(&mut app, &f, |a| last("B /landed")(a) && blue(a)),
        "{:?}",
        app.remote_page()
    );
    // The frame's page may send the whole tab away only once the user has
    // done something in it.
    app.eval_remote(&format!(
        "f.contentWindow.postMessage(\"top.location='http://localhost:{b_port}/top'\",'*')"
    ));
    let gone = |a: &BrowserApp| {
        a.remote_page()
            .is_some_and(|p| p.0.is_some_and(|u| u.path() == "/top"))
    };
    let until = Instant::now() + Duration::from_millis(600);
    while Instant::now() < until {
        app.room_news();
        headless::settle(&mut app, &f);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!gone(&app));
    click(&mut app, 60.0, 50.0);
    app.eval_remote(&format!(
        "f.contentWindow.postMessage(\"top.location='http://localhost:{b_port}/top'\",'*')"
    ));
    assert!(wait(&mut app, &f, gone), "{:?}", app.remote_page());
}

/// A third site on this computer, beside 127.0.0.1 and localhost. macOS
/// answers to one address only of those that begin with 127.
const THIRD: &str = if cfg!(target_os = "macos") {
    "[::1]"
} else {
    "127.0.0.2"
};

#[test]
fn frames_in_frames_and_a_crash_in_one() {
    // A has a frame of B, which has one of A and one of C.
    let ports = Arc::new(Mutex::new((0u16, 0u16)));
    let known = ports.clone();
    let (b_port, _) = serve(move |_| {
        let (a, c) = *known.lock().unwrap();
        html(&format!(
            "<body style='margin:0;background:#0000ff'>\
             <iframe src='http://127.0.0.1:{a}/leaf' style='position:absolute;left:0;top:100px;width:50px;height:50px;border:0'></iframe>\
             <iframe src='http://{THIRD}:{c}/' style='position:absolute;left:100px;top:100px;width:50px;height:50px;border:0'></iframe>\
             <script>onmessage=e=>top.postMessage('B heard '+e.data,'*')</script>"
        ))
    });
    let (a_port, _) = serve(move |p| match p {
        "/leaf" => html(
            "<body style='margin:0;background:#ff0000'><script>\
             parent.postMessage('leaf','*');top.postMessage('leaf to top','*')</script>",
        ),
        _ => html(&around(b_port, "")),
    });
    let c_port = {
        let l = TcpListener::bind(format!("{THIRD}:0")).unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
                    head.push(b[0]);
                }
                let body = "<body style='margin:0;background:#ffff00'>";
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
            }
        });
        port
    };
    *ports.lock().unwrap() = (a_port, c_port);
    let (mut app, f) = window();
    app.navigate_to(Url::parse(&format!("http://127.0.0.1:{a_port}")).unwrap());
    let all = |a: &BrowserApp| {
        pixel(a, 60, 50) == Some([0, 0, 255])
            && pixel(a, 60, 160) == Some([255, 0, 0])
            && pixel(a, 160, 160) == Some([255, 255, 0])
            && a.remote_page().is_some_and(|p| {
                p.1.contains("B heard leaf|") && p.1.contains("leaf to top|http://127.0.0.1")
            })
    };
    assert!(
        wait(&mut app, &f, all),
        "{:?} {:?} {:?} {:?}",
        app.remote_page(),
        pixel(&app, 60, 50),
        pixel(&app, 60, 160),
        pixel(&app, 160, 160)
    );
    assert_eq!(
        processes(&app),
        [
            ("http://127.0.0.1".into(), 2),
            (format!("http://{THIRD}"), 1),
            ("http://localhost".into(), 1)
        ]
    );
    // B's process ends: its frame says so, the page around goes on.
    let b = app.rooms.as_ref().unwrap().list();
    let b = b.iter().find(|r| r.1 == "http://localhost").unwrap().2;
    let _ = std::process::Command::new(if cfg!(windows) { "taskkill" } else { "kill" })
        .args(if cfg!(windows) {
            vec!["/F".into(), "/PID".into(), b.to_string()]
        } else {
            vec!["-9".into(), b.to_string()]
        })
        .status();
    assert!(
        wait(&mut app, &f, |a| pixel(a, 60, 230)
            == Some([0xf1, 0xf5, 0xf9])
            && processes(a) == [("http://127.0.0.1".into(), 1)]),
        "{:?} {:?}",
        pixel(&app, 60, 230),
        processes(&app)
    );
    app.eval_remote("document.title='still here'");
    assert!(wait(&mut app, &f, title_is("still here")));
}

#[test]
fn ports_lead_from_one_room_to_another() {
    let (b_port, _) = serve(|p| {
        match p {
        "/w.js" => (
            "text/javascript".into(),
            "onmessage=e=>e.ports[0].onmessage=m=>e.ports[0].postMessage('worker of B: '+m.data.n)".into(),
        ),
        _ => html(
            "<script>const w=new Worker('/w.js');onmessage=e=>{const p=e.ports[0];\
             p.onmessage=m=>{if(m.ports.length)w.postMessage('',m.ports);else p.postMessage(m.data*2)};\
             p.postMessage('B has it')}</script>",
        ),
    }
    });
    let (a_port, _) = serve(move |_| {
        html(&around(
            b_port,
            "const l=[],say=t=>{l.push(t);document.title=l.join()};\
             f.onload=()=>{const c=new MessageChannel();c.port1.onmessage=e=>say(e.data);\
             f.contentWindow.postMessage('here',f.src,[c.port2]);c.port1.postMessage(4);\
             const d=new MessageChannel();c.port1.postMessage(0,[d.port1]);\
             d.port2.onmessage=e=>{say(e.data)};d.port2.postMessage({n:7})}",
        ))
    });
    let (mut app, f) = window();
    app.navigate_to(Url::parse(&format!("http://127.0.0.1:{a_port}")).unwrap());
    let want = title_is("B has it,8,worker of B: 7");
    assert!(wait(&mut app, &f, want), "{:?}", app.remote_page());
}
