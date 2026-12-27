//! An element that fills the screen (3.6): only after a click or a key,
//! and the window leaves its toolbar out until Escape.

use coggg_browser::Fetcher;
use coggg_shell::app::BrowserApp;
use coggg_shell::app::HostCommand;
use coggg_shell::headless;
use std::io::{Read, Write};
use std::net::TcpListener;

const PAGE: &str = r#"<!DOCTYPE html><style>body { margin: 0 } #box { width: 100px; height: 50px; background: blue }
#box:fullscreen { background: red }</style>
<div id=box></div><button id=go style="position:absolute; top:200px; left:0; width:100px; height:40px">Go</button>
<script>
const seen = [];
for (const t of ["fullscreenchange", "fullscreenerror"]) document.addEventListener(t, (e) => seen.push(t + ":" + e.target.id));
go.onclick = () => box.requestFullscreen().then(() => seen.push("done"), (e) => seen.push(e.name));
</script>"#;

fn page(html: &str) -> (BrowserApp, Fetcher) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/", l.local_addr().unwrap());
    let html = html.to_string();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
                head.push(b[0]);
            }
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{html}",
                html.len()
            );
        }
    });
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(800.0, 600.0);
    headless::type_address(&mut app, &fetcher, &base);
    (app, fetcher)
}

fn eval(app: &mut BrowserApp, f: &Fetcher, code: &str) -> String {
    let r = app.eval_script(code);
    headless::settle(app, f);
    r
}

fn commands(app: &mut BrowserApp) -> Vec<String> {
    std::iter::from_fn(|| app.take_host_command())
        .map(|c| format!("{c:?}"))
        .collect()
}

#[test]
fn only_a_click_lets_an_element_fill_the_screen() {
    let (mut app, f) = page(PAGE);
    let top = app.chrome_height();
    assert!(top > 0.0);
    // A script alone may not, once what was done last is a while ago.
    std::thread::sleep(std::time::Duration::from_millis(5100));
    eval(
        &mut app,
        &f,
        "box.requestFullscreen().catch((e) => seen.push(e.name)); 0",
    );
    assert_eq!(
        eval(&mut app, &f, "seen.join()"),
        "fullscreenerror:box,TypeError"
    );
    assert_eq!(
        eval(&mut app, &f, "String(document.fullscreenElement)"),
        "null"
    );
    assert!(commands(&mut app).is_empty());
    // A click may.
    eval(&mut app, &f, "seen.length = 0");
    headless::click(&mut app, &f, 50.0, top + 220.0);
    assert_eq!(
        eval(&mut app, &f, "seen.join()"),
        "fullscreenchange:box,done"
    );
    assert_eq!(
        eval(
            &mut app,
            &f,
            "[document.fullscreenElement.id, document.fullscreen, box.matches(':fullscreen'), \
             document.webkitFullscreenElement === box].join()"
        ),
        "box,true,true,true"
    );
    assert_eq!(commands(&mut app), ["PageFullscreen(true)"]);
    // No toolbar, and the element covers all of the window.
    assert_eq!(app.chrome_height(), 0.0);
    let c = headless::frame(&mut app, 800, 600);
    assert_eq!(
        eval(
            &mut app,
            &f,
            "const r = box.getBoundingClientRect(); [r.x, r.y, r.width, r.height].join()"
        ),
        "0,0,800,600"
    );
    let p = c.pixmap.pixel(700, 20).unwrap();
    assert_eq!(
        [p.red(), p.green(), p.blue()],
        [255, 0, 0],
        "the red box fills it"
    );
    // Escape ends it, and the page isn't told of the key.
    eval(
        &mut app,
        &f,
        "seen.length = 0; document.onkeydown = () => seen.push('key')",
    );
    headless::press_key(&mut app, &f, "Escape").unwrap();
    assert_eq!(eval(&mut app, &f, "seen.join()"), "fullscreenchange:box");
    assert_eq!(
        eval(&mut app, &f, "String(document.fullscreenElement)"),
        "null"
    );
    assert_eq!(commands(&mut app), ["PageFullscreen(false)"]);
    assert_eq!(app.chrome_height(), top);
}

#[test]
fn the_page_ends_it_itself() {
    let (mut app, f) = page(PAGE);
    let top = app.chrome_height();
    headless::click(&mut app, &f, 50.0, top + 220.0);
    assert_eq!(commands(&mut app), ["PageFullscreen(true)"]);
    eval(
        &mut app,
        &f,
        "seen.length = 0; document.exitFullscreen().then(() => seen.push('out'))",
    );
    assert_eq!(
        eval(&mut app, &f, "seen.join()"),
        "fullscreenchange:box,out"
    );
    assert_eq!(commands(&mut app), ["PageFullscreen(false)"]);
    // Nothing to end.
    eval(
        &mut app,
        &f,
        "seen.length = 0; document.exitFullscreen().catch((e) => seen.push(e.name))",
    );
    assert_eq!(eval(&mut app, &f, "seen.join()"), "TypeError");
    // F11 while an element fills the screen ends that too.
    headless::click(&mut app, &f, 50.0, top + 220.0);
    commands(&mut app);
    app.key(coggg_shell::app::Key::F11, Default::default());
    headless::settle(&mut app, &f);
    assert_eq!(
        eval(&mut app, &f, "String(document.fullscreenElement)"),
        "null"
    );
    assert_eq!(commands(&mut app), ["PageFullscreen(false)"]);
    // A page that takes the element away takes the full screen with it.
    headless::click(&mut app, &f, 50.0, top + 220.0);
    commands(&mut app);
    eval(
        &mut app,
        &f,
        "box.remove(); String(document.fullscreenElement)",
    );
    headless::frame(&mut app, 800, 600);
    assert_eq!(app.chrome_height(), top);
    assert_eq!(commands(&mut app), ["PageFullscreen(false)"]);
}

#[test]
fn what_pages_ask_about_it() {
    let (mut app, f) = page(PAGE);
    assert_eq!(
        eval(
            &mut app,
            &f,
            "[document.fullscreenEnabled, typeof document.onfullscreenchange, \
              typeof Element.prototype.webkitRequestFullscreen, document.fullscreen].join()"
        ),
        "true,object,function,false"
    );
    let _ = HostCommand::ToggleFullscreen;
}
