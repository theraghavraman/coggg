//! Pages in a page's frames (3.2).

use coggg_browser::Fetcher;
use coggg_shell::app::{BrowserApp, Key, Mods};
use coggg_shell::headless;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Files = Arc<Vec<(&'static str, String)>>;

/// What was asked for: the path, and the cookies that came along.
type Asked = Arc<Mutex<Vec<(String, String)>>>;

struct Server {
    port: u16,
    asked: Asked,
}

/// Serves files at their names; what comes before an empty line in one that
/// begins with `!` are headers of the answer.
fn server(files: &[(&'static str, &str)]) -> Server {
    let listener = TcpListener::bind("0.0.0.0:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fill = |t: &str| t.replace("PORT", &port.to_string());
    let files: Files = Arc::new(files.iter().map(|(n, t)| (*n, fill(t))).collect());
    let asked = Asked::default();
    let seen = asked.clone();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let (files, asked) = (files.clone(), asked.clone());
            std::thread::spawn(move || serve(s, &files, &asked));
        }
    });
    Server { port, asked: seen }
}

fn serve(mut s: TcpStream, files: &Files, asked: &Asked) {
    let mut head = Vec::new();
    let mut byte = [0; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if s.read(&mut byte).unwrap_or(0) == 0 {
            return;
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap();
    let path = head.split(' ').nth(1).unwrap().to_string();
    let cookie = head.lines().find_map(|l| l.strip_prefix("Cookie: "));
    let cookie = cookie.unwrap_or("").to_string();
    asked.lock().unwrap().push((path.clone(), cookie));
    let bare = path.split('?').next().unwrap();
    let (status, mut extra, mut body) = match files.iter().find(|f| f.0 == bare) {
        Some(f) => ("200 OK", String::new(), f.1.clone()),
        None => ("404 Not Found", String::new(), "nothing here".into()),
    };
    if let Some(t) = body.strip_prefix('!') {
        let (h, b) = t.split_once("\n\n").unwrap();
        extra = h.lines().map(|l| format!("{l}\r\n")).collect();
        body = b.to_string();
    }
    let kind = if bare.ends_with(".js") {
        "text/javascript"
    } else {
        "text/html; charset=utf-8"
    };
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = s.write_all(answer.as_bytes());
}

struct Page {
    app: BrowserApp,
    fetcher: Fetcher,
    server: Server,
}

const PLACE: &str = "<!DOCTYPE html><style>body{margin:0}iframe{border:0;display:block}</style>";

fn open(files: &[(&'static str, &str)]) -> Page {
    let server = server(files);
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(600.0, 500.0);
    let mut p = Page {
        app,
        fetcher,
        server,
    };
    p.go("/");
    p
}

impl Page {
    fn go(&mut self, path: &str) {
        let url = format!("http://127.0.0.1:{}{path}", self.server.port);
        self.app.navigate_to(url.parse().unwrap());
        self.settle();
    }

    fn settle(&mut self) {
        headless::settle(&mut self.app, &self.fetcher);
    }

    fn eval(&mut self, code: &str) -> String {
        let r = self.app.eval_script(code);
        self.settle();
        r
    }

    fn in_frame(&mut self, i: usize, code: &str) -> String {
        let r = self
            .app
            .in_frame(i, |a| a.eval_script(code))
            .expect("a frame");
        self.settle();
        r
    }

    /// Wait until `code` is `want`.
    #[track_caller]
    fn until(&mut self, code: &str, want: &str) {
        let begun = Instant::now();
        loop {
            let got = self.eval(code);
            if got == want {
                return;
            }
            assert!(
                begun.elapsed() < Duration::from_secs(5),
                "{code}: {got:?}, not {want:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
            self.app.advance_script_clock(5.0);
        }
    }

    fn pixel(&mut self, x: u32, y: u32) -> u32 {
        let c = headless::frame(&mut self.app, 600, 500);
        let i = ((y + 48) * 600 + x) as usize;
        let mut all = vec![0u32; 600 * 500];
        c.copy_to_xrgb(&mut all);
        all[i] & 0xff_ffff
    }

    fn click(&mut self, x: f32, y: f32) {
        headless::click(&mut self.app, &self.fetcher, x, y + 48.0);
    }

    fn other(&self) -> String {
        format!("http://localhost:{}", self.server.port)
    }
}

#[test]
fn a_page_in_a_page_is_drawn() {
    let mut p = open(&[
        ("/", &format!("{PLACE}<div style='height:100px;background:#0a0'></div><iframe src=/in width=200 height=150 style='margin-left:50px'></iframe><iframe srcdoc='<body style=background:#00f><p>&amp;amp; me' width=100 height=60></iframe><iframe width=100 height=60></iframe>")),
        ("/in", "<body style='margin:0;background:#f00'><div style='height:40px;width:100%;background:#ff0'></div>"),
    ]);
    assert_eq!(p.app.frame_count(), 3);
    assert_eq!(p.pixel(10, 10), 0x00aa00);
    assert_eq!(p.pixel(55, 105), 0xffff00);
    assert_eq!(p.pixel(249, 145), 0xff0000);
    assert_eq!(p.pixel(251, 145), 0xffffff, "beside it");
    assert_eq!(p.pixel(95, 305), 0x0000ff);
    assert_eq!(p.pixel(50, 330), 0xffffff, "nothing in it");
    assert_eq!(p.in_frame(0, "innerWidth + 'x' + innerHeight"), "200x150");
    assert_eq!(
        p.in_frame(
            1,
            "location.href + ' ' + origin + ' ' + document.body.textContent"
        ),
        format!("about:srcdoc http://127.0.0.1:{} & me", p.server.port)
    );
    // Out of the window at the top, it is cut off there.
    p.eval("document.body.style.height = '2000px'; scrollTo(0, 120)");
    assert_eq!(p.pixel(55, 5), 0xffff00);
    assert_eq!(p.pixel(55, 25), 0xff0000);
}

#[test]
fn what_is_around_shows_through() {
    let mut p = open(&[
        ("/", &format!("{PLACE}<body style='background:#0f0'><div style='width:80px;height:50px;overflow:hidden'><iframe src=/in width=200 height=100></iframe></div>")),
        ("/in", "<body style='margin:0'><div style='height:10px;background:#f00'></div>"),
    ]);
    assert_eq!(p.pixel(5, 5), 0xff0000);
    assert_eq!(p.pixel(5, 30), 0x00ff00, "the page around");
    assert_eq!(p.pixel(100, 5), 0x00ff00, "cut off by overflow");
}

#[test]
fn it_scrolls_by_itself() {
    let mut p = open(&[
        ("/", &format!("{PLACE}<body style='height:3000px'><iframe src=/in width=200 height=100></iframe>")),
        ("/in", "<body style='margin:0;background:#fff'><div style='height:100px;background:#f00'></div><div style='height:100px;background:#00f'></div>"),
    ]);
    p.pixel(0, 0);
    assert_eq!(
        p.in_frame(0, "innerWidth + ' ' + document.documentElement.clientWidth"),
        "188 188",
        "the scroll bar takes room"
    );
    p.app.mouse_move(50.0, 80.0);
    p.app.wheel(60.0);
    assert_eq!(p.in_frame(0, "scrollY"), "60");
    assert_eq!(p.eval("scrollY"), "0");
    assert_eq!(p.pixel(5, 30), 0xff0000);
    assert_eq!(p.pixel(5, 50), 0x0000ff);
    p.app.wheel(60.0);
    assert_eq!(p.in_frame(0, "scrollY"), "100", "that is all there is");
    p.app.wheel(60.0);
    assert_eq!(p.eval("scrollY"), "60", "now the page around goes on");
}

#[test]
fn a_frame_without_scroll_bars_shows_none() {
    let mut p = open(&[
        (
            "/",
            &format!("{PLACE}<iframe src=/in scrolling=no width=200 height=100></iframe>"),
        ),
        (
            "/in",
            "<body style='margin:0;background:#f00'><div style='height:300px;width:400px'></div>",
        ),
    ]);
    // Neither in it nor beside it.
    for (x, y) in [(195, 50), (195, 95), (50, 95)] {
        assert_eq!(p.pixel(x, y), 0xff0000, "{x} {y}");
    }
    assert_eq!(p.pixel(206, 50), 0xffffff);
    assert_eq!(p.in_frame(0, "innerWidth"), "200");
}

const TALKS: &str = "<body><script>
  addEventListener('message', (e) => { e.source.postMessage({ got: e.data, from: e.origin, top: e.source === top, ports: e.ports.length }, e.origin); e.ports[0] && e.ports[0].postMessage('by port'); });
</script>";

#[test]
fn pages_send_each_other_messages() {
    let mut p = open(&[
        ("/", &format!("{PLACE}<iframe id=a src=http://localhost:PORT/in></iframe><iframe name=b src=/in></iframe><script>
          var got = [], f = document.getElementById('a');
          addEventListener('message', (e) => got.push(JSON.stringify(e.data) + ' ' + (e.source === f.contentWindow) + ' ' + e.origin.replace(/:\\d+$/, '') + ' ' + e.isTrusted));
        </script>")),
        ("/in", TALKS),
    ]);
    p.eval("f.contentWindow.postMessage({ a: [1, new Date(5)] }, '*')");
    let port = p.server.port;
    p.until("got.shift()", &format!("{{\"got\":{{\"a\":[1,\"1970-01-01T00:00:00.005Z\"]}},\"from\":\"http://127.0.0.1:{port}\",\"top\":true,\"ports\":0}} true http://localhost true"));
    // Only for whom it is meant.
    p.eval("f.contentWindow.postMessage(1, origin); f.contentWindow.postMessage(2); f.contentWindow.postMessage(3, 'http://localhost:' + location.port + '/any')");
    p.until("got.length", "1");
    assert!(p.eval("got.shift()").starts_with("{\"got\":3,"));
    p.eval("var c = new MessageChannel(); c.port1.onmessage = (e) => got.push(e.data); f.contentWindow.postMessage('p', '*', [c.port2])");
    p.until("got.length", "2");
    assert_eq!(
        p.eval("got.includes('by port') + ' ' + got.some((x) => x.includes('\"ports\":1'))"),
        "true true"
    );
    assert_eq!(
        p.eval("try { f.contentWindow.postMessage(1, 'no address') } catch (e) { e.name }"),
        "SyntaxError"
    );
    assert_eq!(
        p.eval("try { f.contentWindow.postMessage(() => 1, '*') } catch (e) { e.name }"),
        "DataCloneError"
    );
}

#[test]
fn what_a_page_sees_of_other_windows() {
    let mut p = open(&[
        ("/", &format!("{PLACE}<iframe id=a src=http://localhost:PORT/in></iframe><iframe name=b src=/in></iframe>")),
        ("/in", "<p>in<script>1</script>"),
    ]);
    for (code, want) in [
        ("length + ' ' + (frames === window) + (window === parent) + (window === top) + (opener === null) + (frameElement === null)", "2 truetruetruetruetrue"),
        ("w = document.getElementById('a').contentWindow; (w === frames[0]) + ' ' + (window.b === frames[1]) + (frames.b === window[1]) + (window[2] === undefined)", "true truetruetrue"),
        ("[w.closed, w.length, w.parent === window, w.top === window, w.opener === null, w.window === w, w.self === w].join()", "false,0,true,true,true,true,true"),
        ("['document', 'foo', 'localStorage'].map((k) => { try { return w[k]; } catch (e) { return e.name; } }).join()", "SecurityError,SecurityError,SecurityError"),
        ("try { w.foo = 1 } catch (e) { e.name }", "SecurityError"),
        ("try { w.location.href } catch (e) { e.name }", "SecurityError"),
        ("Object.prototype.toString.call(w) + ('postMessage' in w)", "[object Object]true"),
        ("document.getElementById('a').contentDocument === null", "true"),
        ("document.createElement('iframe').contentWindow === null", "true"),
    ] {
        assert_eq!(p.eval(code), want, "{code}");
    }
    assert_eq!(p.in_frame(0, "(parent === top) + ' ' + (parent === window) + ' ' + parent.length + ' ' + (parent.frames[0] === window) + ' ' + self.length"), "true false 2 true 0");
    // One that goes takes its window with it.
    assert_eq!(
        p.eval("document.getElementById('a').remove(); w.closed + ' ' + length"),
        "false 2"
    );
    assert_eq!(
        p.eval("w.closed + ' ' + length + ' ' + (w.parent === null)"),
        "true 1 true"
    );
}

#[test]
fn load_waits_for_the_frames() {
    let mut p = open(&[
        ("/", &format!("{PLACE}<script>var log = []; onload = () => log.push('all'); document.addEventListener('DOMContentLoaded', () => log.push('ready ' + length));</script><iframe onload='log.push(\"one\")' src=/in></iframe><iframe loading=lazy onload='log.push(\"far\")' style='margin-top:9000px' src=/in?far></iframe>")),
        ("/in", "<img src=/none.png>"),
    ]);
    p.until("log.join()", "ready 2,one,all");
    p.pixel(0, 0);
    p.settle();
    assert!(!p
        .server
        .asked
        .lock()
        .unwrap()
        .iter()
        .any(|a| a.0.contains("far")));
    p.eval("scrollTo(0, 9000)");
    p.pixel(0, 0);
    p.until("log.join()", "ready 2,one,all,far");
    // One that a script puts there.
    p.eval("var i = document.createElement('iframe'); i.src = '/in?2'; i.onload = () => log.push('two'); document.body.prepend(i)");
    p.until("log.slice(4).join()", "two");
    p.eval("i.src = '/in?3'");
    p.until("log.slice(4).join()", "two,two");
    p.eval("i.srcdoc = 'x'");
    p.until("log.slice(4).join()", "two,two,two");
}

#[test]
fn the_mouse_and_the_keyboard_reach_it() {
    let mut p = open(&[
        ("/", &format!("{PLACE}<input id=o style='display:block;height:40px;margin:0;border:0;padding:0'><iframe src=/in width=300 height=200></iframe><script>
            var log = []; for (const t of ['click', 'mousedown', 'mousemove', 'mouseover', 'keydown']) document.addEventListener(t, (e) => log.push(t + ' ' + e.target.localName), true);
            for (const t of ['focus', 'blur']) addEventListener(t, () => log.push(t));</script>")),
        ("/in", "<style>body{margin:0}</style><input id=i style='display:block;height:40px;margin:0;border:0;padding:0'><button id=b style='display:block;height:40px;width:100px' onclick='log.push(\"pressed\")'>x</button><script>
            var log = []; document.addEventListener('mousemove', (e) => log.push(e.clientX + ',' + e.clientY)); addEventListener('focus', () => log.push('focus')); addEventListener('blur', () => log.push('blur')); document.addEventListener('mouseleave', () => log.push('left'))</script>"),
    ]);
    p.pixel(0, 0);
    p.click(30.0, 60.0);
    assert_eq!(
        p.in_frame(
            0,
            "log.splice(0).filter((x, i, a) => a.indexOf(x) == i).join()"
        ),
        "30,20,focus"
    );
    assert_eq!(
        p.eval("log.splice(0).join()"),
        "mouseover iframe,mousemove iframe,blur"
    );
    p.app.key(Key::Char("h".into()), Mods::default());
    p.app.key(Key::Char("ü".into()), Mods::default());
    p.settle();
    assert_eq!(p.in_frame(0, "i.value + document.activeElement.id"), "hüi");
    assert_eq!(p.eval("log.splice(0).join() + o.value"), "");
    p.click(30.0, 100.0);
    assert!(p.in_frame(0, "log.splice(0).join()").contains("pressed"));
    // Back to the page around.
    p.click(30.0, 20.0);
    p.app.key(Key::Char("o".into()), Mods::default());
    p.settle();
    assert_eq!(p.eval("o.value + ' ' + log.splice(0).join()"), "o mouseover input,mousemove input,mousedown input,focus,click input,mousemove input,keydown input");
    assert_eq!(
        p.in_frame(0, "log.splice(0).join() + ' ' + i.value"),
        "left,blur hü"
    );
    // Select all and copy act where the keyboard is.
    p.click(30.0, 60.0);
    let primary = if cfg!(target_os = "macos") {
        Mods {
            meta: true,
            ..Mods::default()
        }
    } else {
        Mods {
            ctrl: true,
            ..Mods::default()
        }
    };
    p.app.key(Key::Char("a".into()), primary);
    p.app.key(Key::Char("x".into()), primary);
    p.click(30.0, 20.0);
    p.app.key(Key::Char("v".into()), primary);
    p.settle();
    assert_eq!(p.eval("o.value"), "ohü");
    assert_eq!(p.in_frame(0, "i.value"), "");
}

#[test]
fn links_go_where_they_say() {
    let link = |t: &str, u: &str| {
        format!("<a style='display:block;height:20px' target='{t}' href='{u}'>{t}</a>")
    };
    let inner = format!(
        "<style>body{{margin:0}}</style>{}{}{}{}",
        link("", "/two"),
        link("other", "/two?o"),
        link("_top", "/two?t"),
        link("_blank", "/two?b")
    );
    let mut p = open(&[
        ("/", &format!("{PLACE}<iframe src=/in height=100></iframe><iframe name=other height=100></iframe>")),
        ("/in", &inner),
        ("/two", "<title>two</title>second"),
    ]);
    let port = p.server.port;
    let at = |p: &mut Page, i| {
        p.app
            .in_frame(i, |a| a.eval_script("location.href"))
            .unwrap()
            .replace(&port.to_string(), "")
    };
    p.pixel(0, 0);
    p.click(10.0, 30.0);
    assert_eq!(
        (at(&mut p, 0).as_str(), at(&mut p, 1).as_str()),
        ("http://127.0.0.1:/in", "http://127.0.0.1:/two?o")
    );
    p.click(10.0, 10.0);
    assert_eq!(at(&mut p, 0), "http://127.0.0.1:/two");
    assert_eq!(p.eval("location.pathname"), "/");
    // Back: first in the frame that went on last.
    p.app.press(coggg_shell::app::Button::Back);
    p.settle();
    assert_eq!(
        (at(&mut p, 0).as_str(), at(&mut p, 1).as_str()),
        ("http://127.0.0.1:/in", "http://127.0.0.1:/two?o")
    );
    p.pixel(0, 0);
    p.click(10.0, 70.0);
    assert_eq!((p.app.tab_count(), p.app.active_tab()), (2, 1));
    assert_eq!(p.eval("location.search"), "?b");
    p.app.select_tab(0);
    // Below the strip of tabs.
    p.click(10.0, 50.0 + 34.0);
    assert_eq!(p.eval("location.search"), "?t");
    assert_eq!(p.app.frame_count(), 0);
}

#[test]
fn a_site_can_refuse_to_be_framed() {
    let mut p = open(&[
        ("/", &format!("{PLACE}{}", ["http://localhost:PORT/deny", "/same", "http://localhost:PORT/same", "http://localhost:PORT/csp"].map(|u| format!("<iframe src={u}></iframe>")).concat())),
        ("/deny", "!X-Frame-Options: DENY\n\nsecret"),
        ("/same", "!X-Frame-Options: sameorigin\n\nsecret"),
        ("/csp", "!X-Frame-Options: DENY\nContent-Security-Policy: default-src *; frame-ancestors http://127.0.0.1:PORT\n\nsecret"),
    ]);
    let shown = |p: &mut Page| {
        (0..4)
            .map(|i| {
                p.app
                    .in_frame(i, |a| a.eval_script("document.body.textContent"))
                    .unwrap()
                    .contains("secret")
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(shown(&mut p), [false, true, false, true]);
}

#[test]
fn cookies_stay_at_home() {
    let mut p = open(&[
        ("/", "!Set-Cookie: who=page\n\n<iframe src=/in></iframe><iframe src=http://localhost:PORT/in></iframe>"),
        ("/in", "!Set-Cookie: in=1\n\n<script>document.cookie = 'js=1'; localStorage.x = (localStorage.x || '') + 'v'; fetch('/data', { credentials: 'include' })</script>"),
        ("/data", "!Set-Cookie: data=1\n\nx"),
    ]);
    p.settle();
    let of = |p: &Page, path: &str| {
        let all = p.server.asked.lock().unwrap();
        let mut v: Vec<String> = all
            .iter()
            .filter(|a| a.0 == path)
            .map(|a| a.1.clone())
            .collect();
        v.sort();
        v
    };
    assert_eq!(of(&p, "/in"), ["", "who=page"]);
    assert_eq!(of(&p, "/data"), ["", "who=page; in=1; js=1"]);
    assert_eq!(
        p.in_frame(1, "document.cookie + '|' + localStorage.x"),
        "|v"
    );
    assert_eq!(p.eval("localStorage.x"), "v");
    // The other site in a tab of its own has not heard of any of this.
    let url = format!("{}/", p.other());
    p.app.navigate_to(url.parse().unwrap());
    p.settle();
    assert_eq!(of(&p, "/").last().map(String::as_str), Some(""));
    assert_eq!(
        p.eval("localStorage.x"),
        "vv",
        "its own frames wrote it now"
    );
    assert_eq!(p.eval("localStorage.length"), "1");
}

#[test]
fn a_sandbox_holds() {
    let inner = "<script>top.postMessage(origin + ' ' + (() => { try { localStorage.x = 1; return document.cookie; } catch (e) { return e.name; } })(), '*')</script><noscript>still</noscript><form action=/two><button style='display:block;height:40px;width:90px'>send</button></form><a href=/two target=_top style='display:block;height:30px'>go</a>";
    let mut p = open(&[
        ("/", &format!("{PLACE}<script>var got = []; onmessage = (e) => got.push(e.origin + ' ' + e.data)</script><iframe sandbox src=/in height=150></iframe><iframe sandbox='allow-scripts' src=/in height=150></iframe><iframe sandbox='allow-scripts allow-same-origin allow-forms allow-top-navigation' src=/in></iframe>")),
        ("/in", inner),
        ("/two", "two"),
    ]);
    let port = p.server.port;
    p.until(
        "got.sort().join()",
        &format!("http://127.0.0.1:{port} http://127.0.0.1:{port} ,null null "),
    );
    p.pixel(0, 0);
    let two = |p: &Page| {
        p.server
            .asked
            .lock()
            .unwrap()
            .iter()
            .any(|a| a.0.starts_with("/two"))
    };
    p.click(20.0, 175.0);
    assert!(!two(&p), "no form is sent from the second");
    p.click(20.0, 230.0);
    assert_eq!(
        p.eval("location.pathname"),
        "/",
        "and it can't send the page away"
    );
    p.click(20.0, 325.0);
    assert!(two(&p));
}

#[test]
fn scripts_open_tabs_only_after_a_click() {
    let mut p = open(&[
        ("/", "<body style='margin:0'><button id=b style='display:block;height:40px;width:90px'>x</button><script>var w = 'none', got; b.onclick = () => { w = window.open('/two', 'mine'); }; onmessage = (e) => { got = e.data + (e.source === w); }; var early = window.open('/two');</script>"),
        ("/two", "<script>opener.postMessage('hello from ' + name, '*'); var o = opener</script>"),
    ]);
    assert_eq!(
        (p.app.tab_count(), p.eval("String(early)").as_str()),
        (1, "null")
    );
    p.click(10.0, 10.0);
    assert_eq!((p.app.tab_count(), p.app.active_tab()), (2, 1));
    assert_eq!(p.eval("(o === opener) + name"), "truemine");
    p.app.select_tab(0);
    p.until("got", "hello from minetrue");
    assert_eq!(p.eval("w.closed"), "false");
    p.eval("w.close()");
    assert_eq!(p.app.tab_count(), 1);
    assert_eq!(p.eval("w.closed"), "true");
}

#[test]
fn it_does_not_go_on_for_ever() {
    let mut p = open(&[("/", "<iframe src=/></iframe><iframe src='/?2'></iframe>")]);
    fn count(a: &mut BrowserApp) -> usize {
        (0..a.frame_count())
            .map(|i| 1 + a.in_frame(i, count).unwrap())
            .sum()
    }
    let n = count(&mut p.app);
    assert!((2..600).contains(&n), "{n}");
}

#[test]
fn pages_of_one_site_use_each_other() {
    let mut p = open(&[
        ("/", &format!("{PLACE}<h1>out</h1><iframe id=f src=/in></iframe><iframe id=x src=http://localhost:PORT/in></iframe><iframe id=s sandbox=allow-scripts src=/in></iframe><script>var mine = 'outer', w = f.contentWindow; function hello(x) {{ return mine + x + (this === undefined); }}</script>")),
        ("/in", "<title>inner</title><p id=t>text</p><div id=box style='width:50%;height:20px'></div><script>var mine = 'inner', log = []; function add(a, b) { return a + b; } var Pt = class { constructor(x) { this.x = x; } }; t.addEventListener('ping', (e) => log.push(e.detail));</script>"),
    ]);
    for (code, want) in [
        ("w.mine + ' ' + w.document.title + ' ' + f.contentDocument.getElementById('t').textContent", "inner inner text"),
        ("w.add(2, 3) + ' ' + (new w.Pt(4)).x + ' ' + typeof w.missing", "5 4 undefined"),
        ("(w.document instanceof Document) + ' ' + (w.document instanceof w.Document) + ' ' + (w.Array === Array)", "false true false"),
        ("f.contentDocument.body.insertAdjacentHTML('beforeend', '<b id=n>new</b>'); w.document.querySelector('#n').textContent", "new"),
        ("w.set = { a: 1 }; w.eval('set.a + mine')", "1inner"),
        ("f.contentDocument.getElementById('t').dispatchEvent(new w.CustomEvent('ping', { detail: 7 })); w.log.join()", "7"),
        ("getComputedStyle(f.contentDocument.getElementById('box')).width + ' ' + f.contentDocument.getElementById('box').getBoundingClientRect().height", "142px 20"),
        ("(w.parent === window) + ' ' + (w.frameElement === f) + ' ' + w.document.defaultView.innerWidth + ' ' + w.location.pathname", "true true 300 /in"),
        ("f.contentWindow === w", "true"),
        ("x.contentDocument === null && s.contentDocument === null", "true"),
        ("try { x.contentWindow.mine } catch (e) { e.name }", "SecurityError"),
        ("try { s.contentWindow.document } catch (e) { e.name }", "SecurityError"),
        ("'mine' in w && Object.keys(w).includes('mine') && delete w.set && !('set' in w)", "true"),
    ] {
        assert_eq!(p.eval(code), want, "{code}");
    }
    // The other way round.
    for (code, want) in [
        ("parent.mine + ' ' + parent.hello(1) + ' ' + top.document.querySelector('h1').textContent", "outer outer1false out"),
        ("(frameElement.id) + ' ' + (parent.frames[0] === window) + ' ' + (parent.f.contentWindow.mine)", "f true inner"),
        ("frameElement.style.height = '77px'; parent.document.querySelector('h1').textContent = 'changed'; parent.fromChild = () => mine; 1", "1"),
    ] {
        assert_eq!(p.in_frame(0, code), want, "{code}");
    }
    p.pixel(0, 0);
    assert_eq!(p.in_frame(0, "innerHeight"), "77");
    assert_eq!(
        p.eval("fromChild() + document.querySelector('h1').textContent"),
        "innerchanged"
    );
    assert_eq!(
        p.in_frame(1, "try { parent.mine } catch (e) { e.name }"),
        "SecurityError"
    );
    // One frame by way of the page around.
    p.eval("var g = document.createElement('iframe'); g.src = '/in'; document.body.append(g)");
    assert_eq!(
        p.in_frame(
            0,
            "var o = parent.g.contentWindow; o.mine = 'x'; o.document.title + parent.length"
        ),
        "inner4"
    );
    assert_eq!(p.in_frame(3, "mine"), "x");
    // An element that moves from page to page stays what it is.
    assert_eq!(p.eval("var d = document.createElement('div'); d.id = 'moved'; d.innerHTML = '<i>1</i>2'; var i = d.firstChild, hits = 0; d.addEventListener('click', () => hits++); f.contentDocument.body.append(d); f.contentDocument.getElementById('moved').click(); [hits, d.isConnected, d.ownerDocument === f.contentDocument, d.firstChild === i, d.outerHTML].join()"),
        "1,true,true,true,<div id=\"moved\"><i>1</i>2</div>");
    // A page that goes takes its things out of reach, but not the memory.
    p.eval("var keep = w.add, arr = w.eval('[1,2]'); f.src = '/in?2'");
    p.until("w.location.search", "?2");
    assert_eq!(
        p.eval("keep(1, 1) + ' ' + arr.map((x) => x * 2) + ' ' + w.log.length + ' ' + w.mine"),
        "2 2,4 0 inner"
    );
}

/// Events made in one page are told in another of the same site, and each
/// page keeps the listeners of what is its own.
#[test]
fn events_go_from_one_page_to_another() {
    let mut p = open(&[
        ("/", &format!("{PLACE}<iframe id=f src=/in></iframe><iframe id=x src=http://localhost:PORT/in></iframe><button id=b>b</button><script>var w = f.contentWindow, d, got = [];</script>")),
        ("/in", "<body><button id=t>t</button><input type=checkbox id=c><script>
            var log = [];
            for (const k of ['ping', 'click', 'keydown', 'wheel', 'submit']) addEventListener(k, (e) => log.push(k + ' ' + e.target.id + ' ' + (event === e) + ' ' + e.eventPhase + ' ' + e.composedPath().length + ' ' + (e.view ?? e.key ?? e.deltaY ?? e.detail)));
            t.addEventListener('keydown', (e) => e.preventDefault());
            </script></body>"),
    ]);
    p.eval("d = f.contentDocument; 1");
    for (code, want) in [
        ("d.getElementById('t').dispatchEvent(new CustomEvent('ping', { bubbles: true, detail: 7 })) + ' ' + w.log.pop()", "true ping t true 3 5 7"),
        ("d.getElementById('t').dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, cancelable: true, key: 'Enter' })) + ' ' + w.log.pop()", "false keydown t true 3 5 Enter"),
        ("d.getElementById('t').dispatchEvent(new WheelEvent('wheel', { bubbles: true, deltaY: 4 })); w.log.pop().startsWith('wheel t')", "true"),
        ("var old = document.createEvent('Event'); old.initEvent('submit', true, true); d.getElementById('t').dispatchEvent(old); w.log.pop().startsWith('submit t')", "true"),
        // A click by a script does what clicks do.
        ("var c = d.getElementById('c'); c.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true })); c.checked + ' ' + w.log.pop().slice(0, 7)", "true click c"),
        // The window itself, and the methods of this page used on that one.
        ("w.addEventListener('zip', (e) => got.push(e.type + (e.target === d.defaultView))); w.dispatchEvent(new Event('zip')); w.eval('dispatchEvent(new Event(\"zip\"))'); got.splice(0).join()", "ziptrue,ziptrue"),
        ("const hear = () => got.push('one'); addEventListener.call(d.body, 'one', hear); d.body.dispatchEvent(new Event('one')); removeEventListener.call(d.body, 'one', hear); dispatchEvent.call(d.body, new Event('one')); got.splice(0).join()", "one"),
        ("addEventListener.call(w, 'two', () => got.push('two')); dispatchEvent(new Event('two')); w.dispatchEvent(new Event('two')); got.splice(0).join()", "two"),
        ("(new Event('a') instanceof w.Event) + ' ' + ['', null, {}, { type: 'ping' }].map((v) => { try { d.body.dispatchEvent(v); } catch (e) { return e.name; } })", "false TypeError,TypeError,TypeError,TypeError"),
        ("try { structuredClone(new w.Event('a')) } catch (e) { e.name }", "DataCloneError"),
        // A page of another site hears nothing and says nothing.
        ("[() => x.contentWindow.dispatchEvent(new Event('ping')), () => addEventListener.call(x.contentWindow, 'ping', () => 1), () => dispatchEvent.call(x.contentWindow, new Event('ping')), () => x.contentWindow[Symbol.for('coggg.hearing')]].map((f) => { try { f(); return 'done'; } catch (e) { return e.name; } }).join()", "SecurityError,SecurityError,SecurityError,SecurityError"),
    ] {
        assert_eq!(p.eval(code), want, "{code}");
    }
    let code = "parent.b.addEventListener('click', (e) => parent.got.push(e.type + (e instanceof MouseEvent))); parent.b.dispatchEvent(new MouseEvent('click')); parent.got.join()";
    assert_eq!(p.in_frame(0, code), "clicktrue");
}

#[test]
fn scripts_write_the_page_of_a_frame() {
    let mut p = open(&[
        ("/", &format!("{PLACE}<body><script>
            var log = [], i = document.createElement('iframe'); i.onload = () => log.push('load');
            document.body.appendChild(i);
            var d = i.contentWindow.document, first = d.readyState + d.body.innerHTML + i.contentWindow.location.href;
            d.open(); d.write('<!DOCTYPE html><title>w</title><body style=\"margin:0;background:#0f0\"><p id=q>', 'one</p><script>var seen = q.textContent + (parent.i === frameElement); parent.log.push(\"in\")<\\/script>'); d.write('<p>two</p>'); d.close();
            var j = document.createElement('iframe'); document.body.appendChild(j); j.contentDocument.body.innerHTML = '<b>direct</b>';
            var clean = document.createElement('iframe'); clean.style.display = 'none'; document.body.appendChild(clean); var A = clean.contentWindow.Array; clean.remove();
        </script>")),
    ]);
    assert_eq!(p.eval("first"), "completeabout:blank");
    p.until("log.join()", "load,in,load");
    assert_eq!(p.eval("i.contentWindow.seen + ' ' + i.contentDocument.title + ' ' + i.contentDocument.querySelectorAll('p').length + i.contentDocument.compatMode"), "onetrue w 2CSS1Compat");
    assert_eq!(p.pixel(5, 100), 0x00ff00);
    assert_eq!(p.in_frame(1, "document.body.innerHTML"), "<b>direct</b>");
    assert_eq!(
        p.eval("var a = new A(1, 2); a.push(3); a.join() + (a instanceof Array)"),
        "1,2,3false"
    );
}

#[test]
fn a_family_ends_together() {
    let mut p = open(&[
        (
            "/",
            &format!("{PLACE}<iframe id=f src=/in></iframe><script>var x = 1</script>"),
        ),
        (
            "/in",
            "<script>var y = 2; function endless() { for (;;); }</script>",
        ),
        (
            "/after",
            "<iframe src=/in></iframe><script>var z = 3</script>",
        ),
    ]);
    assert_eq!(p.eval("f.contentWindow.y"), "2");
    p.app
        .in_frame(0, |a| a.set_script_patience(Duration::from_millis(200)));
    p.in_frame(0, "endless()");
    assert_eq!(p.eval("x"), "");
    p.go("/after");
    assert_eq!(p.eval("z + frames[0].y"), "5");
}

#[test]
fn many_frames_come_and_go() {
    let mut p = open(&[
        ("/", "<body><script>var kept = [], n = 0; function turn() { const i = document.createElement('iframe'); document.body.append(i); i.contentWindow.big = new Array(10000).fill(n++); if (n % 10 == 0) kept.push(i.contentWindow.Object); i.remove(); }</script>"),
    ]);
    for _ in 0..60 {
        p.eval("turn()");
    }
    assert_eq!(p.eval("kept.length + ' ' + new (kept[0])().constructor.name + document.querySelectorAll('iframe').length"), "6 Object0");
}

#[test]
fn what_the_head_writes_goes_into_the_body() {
    let mut p = open(&[
        ("/", "<head><script>document.write('<meta name=a><p id=x>text</p>', '<b>more</b>')</script><title>t</title></head><p id=y>own</p>"),
    ]);
    assert_eq!(p.eval("[x.parentNode, y.parentNode, document.querySelector('meta').parentNode].map((e) => e.localName) + document.body.textContent"), "body,body,headtextmoreown");
}

/// A script from a file keeps those written after it waiting, in a frame that
/// a page writes and in the page itself.
#[test]
fn written_scripts_run_in_their_order() {
    let mut p = open(&[
        ("/", "<iframe id=f></iframe><script>var said = []; const at = (t) => URL.createObjectURL(new Blob([t]));</script>"),
        ("/one.js", "class Machine { run() { return part; } } const part = 'one'; parent.said.push('one');"),
        ("/late.js", "said.push('late');"),
        ("/more.js", "said.push('more'); document.write('<script>said.push(\"written\")</script>', '<script src=late.js></script>'); said.push('end');"),
    ]);
    p.eval(
        "const d = f.contentDocument, s = '</' + 'script>';
         d.open();
         d.write('<!DOCTYPE html><title>made</title><body><script>let first = 1;' + s + '<script src=/one.js>' + s + '<script src=/gone.js onerror=\"parent.said.push(event.type)\">' + s);
         d.write('<script src=\"' + at('let two = part + first; parent.said.push(two)') + '\">' + s + '<script>parent.said.push(new Machine().run() + two + document.readyState)' + s + '<p>end');
         d.addEventListener('DOMContentLoaded', () => said.push('loaded'));
         d.close()",
    );
    // What isn't found doesn't keep the others for ever.
    p.until("said.join()", "one,error,one1,oneone1loading,loaded");
    p.eval("said = []; document.write('<script src=/more.js></' + 'script>', '<script>said.push(\"last\")</' + 'script>')");
    p.until("said.join()", "more,written,end,late,last");
}

/// The page's own scripts that follow wait for a script that one of them
/// writes, as they are read after it.
#[test]
fn a_page_uses_a_script_that_it_wrote() {
    let mut p = open(&[
        ("/", "<script>var said = []; addEventListener('DOMContentLoaded', () => said.push('ready')); addEventListener('load', () => said.push('load'));
            document.write('<script src=/lib.js><\\/script><script>said.push(typeof lib)<\\/script>'); import('/mod.js')</script>
            <script>said.push('own ' + typeof lib); document.write('<script src=/gone.js><\\/script>')</script><script src=/own.js></script>
            <script type=module>said.push('module')</script>"),
        ("/lib.js", "var lib = () => {}; said.push('lib');"),
        ("/own.js", "said.push('file ' + typeof lib);"),
        ("/mod.js", "export default 1;"),
    ]);
    p.until(
        "said.join()",
        "lib,function,own function,file function,module,ready,load",
    );
}

/// What is written while the page loads waits as well.
#[test]
fn a_page_writes_a_script_and_what_needs_it() {
    let mut p = open(&[
        ("/", "<script>var said = []; document.write('<script src=/lib.js><\\/script><scr'); document.write('ipt>said.push(typeof lib)<\\/script><p>x')</script>"),
        ("/lib.js", "var lib = () => {}; said.push('lib');"),
    ]);
    p.until(
        "said.join() + document.querySelectorAll('p').length",
        "lib,function1",
    );
}

/// Addresses of what a page made are for its own site alone.
#[test]
fn what_a_page_made_is_for_its_site() {
    const GET: &str = "<script>onmessage = async (e) => parent.postMessage(await fetch(e.data).then((r) => r.text(), (e) => e.name), '*')</script>";
    let mut p = open(&[
        ("/", "<script>var said = {}, u = URL.createObjectURL(new Blob(['secret'])); onmessage = (e) => { said[[...document.querySelectorAll('iframe')].findIndex((f) => f.contentWindow === e.source)] = e.data; }</script>\
            <iframe src=/in></iframe><iframe src=http://localhost:PORT/in></iframe><iframe sandbox=allow-scripts src=/in></iframe>"),
        ("/in", GET),
    ]);
    p.eval(
        "document.querySelectorAll('iframe').forEach((f) => f.contentWindow.postMessage(u, '*'))",
    );
    p.until(
        "JSON.stringify(said)",
        r#"{"0":"secret","1":"TypeError","2":"TypeError"}"#,
    );
    // A page of its own is one that is all in its address.
    p.eval("said = {}; const f = document.createElement('iframe'); f.src = URL.createObjectURL(new Blob(['<script>parent.postMessage(origin, \"*\")</' + 'script>'], { type: 'text/html' })); document.body.append(f)");
    p.until("JSON.stringify(said)", r#"{"3":"null"}"#);
}

#[test]
fn a_gradient_of_the_body_is_the_whole_pages() {
    let mut p = open(&[
        ("/", "<!DOCTYPE html><style>body{margin:20px;background:linear-gradient(90deg,#f00 50%,#00f 50%)}</style><p style='margin:0;height:30px'></p>"),
    ]);
    assert_eq!(p.pixel(5, 5), 0xff0000);
    assert_eq!(p.pixel(5, 400), 0xff0000);
    assert_eq!(p.pixel(580, 400), 0x0000ff);
}

#[test]
fn round_corners_keep_what_is_inside() {
    let mut p = open(&[
        ("/", "<!DOCTYPE html><style>body{margin:0;background:#fff} .r{position:absolute;top:10px;border-radius:30px;overflow:hidden;width:100px;height:100px}</style>\
            <div class=r style='left:10px;background:#ccc'><div style='height:100px;background:#00f'></div></div>\
            <iframe class=r style='left:120px;border:0' srcdoc='<body style=\"background:#080\">'></iframe>\
            <div class=r style='left:230px;border:10px solid #f00;border-radius:30px;width:80px;height:80px'><div class=r style='top:0;left:0;border-radius:0;background:#ff0'></div></div>\
            <canvas id=c class=r width=100 height=100 style='left:340px'></canvas>\
            <script>const g=document.getElementById('c').getContext('2d');g.fillStyle='#f0f';g.fillRect(0,0,100,100)</script>"),
    ]);
    for (left, color) in [(10, 0x0000ff), (120, 0x008800), (340, 0xff00ff)] {
        for (x, y) in [(1, 1), (98, 1), (1, 98), (98, 98)] {
            assert_eq!(p.pixel(left + x, 10 + y), 0xffffff, "{left} {x} {y}");
        }
        for (x, y) in [(50, 0), (0, 50), (99, 50), (50, 99), (12, 12), (87, 87)] {
            assert_eq!(p.pixel(left + x, 10 + y), color, "{left} {x} {y}");
        }
    }
    // Inside the border the corners are rounder by its width.
    assert_eq!(p.pixel(231, 11), 0xffffff);
    assert_eq!(p.pixel(230 + 14, 10 + 14), 0xff0000);
    assert_eq!(p.pixel(230 + 17, 10 + 17), 0xffff00);
    assert_eq!(p.pixel(230 + 50, 10 + 50), 0xffff00);
}
