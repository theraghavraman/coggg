//! Pages that are programs (2.3): what they hear of typing, clicking and
//! moving about, and what they keep. Against a local server on 127.0.0.1.

use cognet_browser::{Fetcher, NavRequest};
use cognet_shell::app::{BrowserApp, Button, Key, Mods};
use cognet_shell::headless;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

const LOG: &str = "var l = []; const $ = i => document.getElementById(i);
    const hear = (el, ...types) => { for (const t of types) el.addEventListener(t, e =>
        l.push(t + (e.key ? ':' + e.key : '') + (e.target.value !== undefined ? '=' + e.target.value : ''))); };";

fn body(path: &str) -> String {
    match path {
        "/keys" => format!(
            "<form onsubmit='l.push(\"submit\"); return false'><input id=i value=x></form><input id=j>
             <script>{LOG} hear($('i'), 'focus', 'keydown', 'keypress', 'input', 'keyup', 'change', 'blur');
             $('j').addEventListener('keydown', e => {{ if (e.key === 'Enter') $('j').value = ''; }});</script>"
        ),
        "/clicks" => format!(
            "<p id=p style='width:200px;height:50px'>words</p><label id=la for=c>label</label><input type=checkbox id=c>
             <script>{LOG} for (const t of ['mousedown', 'mouseup', 'click', 'dblclick', 'change'])
                document.addEventListener(t, e => l.push(t + ' ' + e.target.id));</script>"
        ),
        "/focus" => "<input id=a value=one><input id=b value=two><p id=p tabindex=0>p</p>
             <script>const $ = i => document.getElementById(i); var n = 0;
             $('a').addEventListener('blur', () => { n++; $('b').focus(); });
             $('b').addEventListener('blur', () => { n++; $('a').focus(); });</script>"
            .into(),
        "/route" => format!(
            "<title>r</title><p id=p>start</p><a id=x href='#two'>two</a><div style='height:3000px'></div><p id=two>2</p>
             <script>{LOG} const show = () => $('p').textContent = location.pathname + location.hash + ' ' + JSON.stringify(history.state);
             addEventListener('popstate', e => {{ l.push('pop' + JSON.stringify(e.state)); show(); }});
             addEventListener('hashchange', e => l.push('hash' + new URL(e.newURL).hash));
             const go = (n) => {{ history.pushState({{n}}, '', '/route/' + n); show(); }};</script>"
        ),
        "/measure" => "<style>.w{width:300px}.new{height:33px}</style><div id=d>x</div><span id=s>some words</span>
             <script>var r = []; const d = document.getElementById('d');
             d.className = 'w'; r.push(d.offsetWidth, getComputedStyle(d).width);
             const n = document.createElement('div'); n.className = 'new'; document.body.append(n);
             r.push(n.getBoundingClientRect().height, n.offsetTop > 0); d.style.display = 'none';
             r.push(d.offsetWidth, getComputedStyle(d).display, d.offsetParent === null);
             r.push(document.getElementById('s').offsetWidth > 20);</script>"
            .into(),
        "/loop" => "<div id=d>x</div><script>for (let i = 0; i < 1e9; i++) { document.getElementById('d').style.width = i + 'px';
             window.w = document.getElementById('d').offsetWidth; if (performance.now() > 1e9) break; if (i > 3000) break; }</script>"
            .into(),
        "/hover" => "<style>b{display:none} p:hover b{display:inline}</style><p id=p style='width:300px'>x <b id=b>gone</b></p>
             <script>document.getElementById('b').onclick = () => document.getElementById('p').remove();</script>"
            .into(),
        _ => format!("<title>{path}</title><p id=p>{path}</p><script>const $ = i => document.getElementById(i);</script>"),
    }
}

fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut stream = stream;
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    return;
                }
                let path = line.split(' ').nth(1).unwrap_or("/").to_string();
                let mut header = String::new();
                while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
                    header.clear();
                }
                let body = body(&path);
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    base
}

struct Window {
    app: BrowserApp,
    fetcher: Fetcher,
    base: String,
}

impl Window {
    fn open(path: &str) -> Window {
        let fetcher = Fetcher::new();
        let mut app = BrowserApp::with_fetcher(fetcher.clone());
        app.set_size(1000.0, 700.0);
        let mut w = Window {
            app,
            fetcher,
            base: serve(),
        };
        w.go(path);
        w
    }

    fn go(&mut self, path: &str) {
        let address = format!("{}{path}", self.base);
        headless::type_address(&mut self.app, &self.fetcher, &address);
    }

    fn click(&mut self, selector: &str) {
        let (x, y) = self.app.point_of(selector).expect("something to click");
        headless::click(&mut self.app, &self.fetcher, x, y);
    }

    fn key(&mut self, key: Key) {
        self.app.key(key, Mods::default());
        headless::settle(&mut self.app, &self.fetcher);
    }

    fn eval(&mut self, code: &str) -> String {
        let v = self.app.eval_script(code);
        headless::settle(&mut self.app, &self.fetcher);
        assert_eq!(self.app.script_console().1, Vec::<String>::new(), "{code}");
        v
    }
}

#[test]
fn keys_in_the_order_browsers_have() {
    let mut w = Window::open("/keys");
    w.click("#i");
    headless::type_text(&mut w.app, &w.fetcher, "ab");
    assert_eq!(
        w.eval("l.splice(0).join(' ')"),
        "focus=x keydown:a=x keypress:a=x input=xa keyup:a=xa keydown:b=xa keypress:b=xa input=xab keyup:b=xab"
    );
    w.key(Key::Enter);
    assert_eq!(
        w.eval("l.splice(0).join(' ')"),
        "keydown:Enter=xab keypress:Enter=xab change=xab submit keyup:Enter=xab"
    );
    headless::type_text(&mut w.app, &w.fetcher, "c");
    w.eval("l.length = 0");
    w.click("#j");
    assert_eq!(w.eval("l.splice(0).join(' ')"), "change=xabc blur=xabc");
    // A script that empties the field on Enter empties what is being typed.
    headless::type_text(&mut w.app, &w.fetcher, "one");
    w.key(Key::Enter);
    headless::type_text(&mut w.app, &w.fetcher, "two");
    assert_eq!(w.eval("$('j').value"), "two");
}

#[test]
fn clicks_and_double_clicks() {
    let mut w = Window::open("/clicks");
    w.click("#p");
    w.click("#p");
    assert_eq!(
        w.eval("l.splice(0).join()"),
        "mousedown p,mouseup p,click p,mousedown p,mouseup p,click p,dblclick p"
    );
    w.click("#la");
    assert_eq!(
        w.eval("l.splice(0).join() + $('c').checked"),
        "mousedown la,mouseup la,click la,click c,change ctrue"
    );
}

#[test]
fn fields_that_pass_the_focus_to_each_other_stop() {
    let mut w = Window::open("/focus");
    w.click("#a");
    w.click("#p");
    let n: u32 = w.eval("n").parse().unwrap();
    assert!((1..50).contains(&n), "{n}");
    // The caret starts before the text when a script gives the focus, and
    // goes where the script says.
    let mut w = Window::open("/focus");
    w.eval("$('a').focus()");
    headless::type_text(&mut w.app, &w.fetcher, "<");
    w.eval("$('a').setSelectionRange(1, 3)");
    headless::type_text(&mut w.app, &w.fetcher, "-");
    assert_eq!(w.eval("$('a').value + $('a').selectionStart"), "<-e2");
}

#[test]
fn a_page_with_its_own_addresses() {
    let mut w = Window::open("/before");
    w.go("/route");
    w.eval("go(1); go(2)");
    let url = |w: &Window| w.app.current_url().unwrap().path().to_string();
    assert_eq!(url(&w), "/route/2");
    let back = |w: &mut Window, b| {
        w.app.press(b);
        headless::settle(&mut w.app, &w.fetcher);
    };
    back(&mut w, Button::Back);
    assert_eq!(w.eval("$('p').textContent"), "/route/1 {\"n\":1}");
    back(&mut w, Button::Back);
    back(&mut w, Button::Forward);
    assert_eq!(
        w.eval("l.splice(0).join()"),
        "pop{\"n\":1},popnull,pop{\"n\":1}"
    );
    // A link to a part of the page: told, not loaded, and gone to.
    w.click("#x");
    assert_eq!(w.eval("l.splice(0).join()"), "popnull,hash#two");
    assert!(w.app.scroll_y > 1000.0);
    back(&mut w, Button::Back);
    assert_eq!(w.app.scroll_y, 0.0);
    // Loading it again keeps what the page kept with the address.
    w.app.press(Button::Reload);
    headless::settle(&mut w.app, &w.fetcher);
    assert_eq!(w.eval("JSON.stringify(history.state)"), "{\"n\":1}");
    // Beyond the page's first entry is the page before.
    back(&mut w, Button::Back);
    back(&mut w, Button::Back);
    assert_eq!(url(&w), "/before");
}

#[test]
fn what_a_site_keeps_and_forgets() {
    let mut w = Window::open("/one");
    w.eval("localStorage.k = 'v'; sessionStorage.k = 's'; 1");
    w.go("/two");
    assert_eq!(w.eval("localStorage.k + sessionStorage.k"), "vs");
    // Another tab has the one and not the other.
    let url = cognet_browser::parse_address(&format!("{}/three", w.base)).unwrap();
    w.app.open_tab(url);
    headless::settle(&mut w.app, &w.fetcher);
    assert_eq!(w.eval("localStorage.k + sessionStorage.k"), "vundefined");
    w.app.clear_browsing_data();
    assert_eq!(w.eval("localStorage.length"), "0");
}

#[test]
fn sizes_are_right_after_a_change() {
    let mut w = Window::open("/measure");
    assert_eq!(w.eval("r.join()"), "300,300px,33,true,0,none,true,true");
    // One that never stops asking gets old answers instead of being ended.
    let begun = std::time::Instant::now();
    w.go("/loop");
    assert!(!w
        .app
        .script_console()
        .1
        .iter()
        .any(|e| e.contains("too long")));
    assert!(begun.elapsed().as_secs() < 9, "{:?}", begun.elapsed());
}

#[test]
fn what_shows_under_the_mouse_can_be_clicked() {
    let mut w = Window::open("/hover");
    assert_eq!(w.app.point_of("#b"), None);
    let (x, y) = w.app.point_of("#p").unwrap();
    w.app.mouse_move(x, y);
    assert_eq!(
        w.eval("document.getElementById('p').matches(':hover')"),
        "true"
    );
    w.click("#b");
    assert_eq!(w.eval("document.getElementById('p')"), "null");
}

#[test]
fn each_tab_has_its_own_field_in_use() {
    let mut w = Window::open("/keys");
    w.click("#j");
    headless::type_text(&mut w.app, &w.fetcher, "a");
    let url = cognet_browser::parse_address(&format!("{}/keys", w.base)).unwrap();
    w.app.open_tab(url);
    headless::settle(&mut w.app, &w.fetcher);
    headless::type_text(&mut w.app, &w.fetcher, "zz");
    assert_eq!(w.eval("$('j').value + $('i').value"), "x");
    w.app.cycle_tab(-1);
    headless::type_text(&mut w.app, &w.fetcher, "b");
    assert_eq!(w.eval("$('j').value"), "ab");
}

#[test]
fn scripts_cant_fill_the_history_or_leave_the_site() {
    let mut w = Window::open("/one");
    w.eval("for (let i = 0; i < 3000; i++) history.pushState(i, '', '?' + i); 1");
    assert!(w.app.nav.history.entries().len() <= 1000);
    w.app
        .eval_script("history.pushState(0, '', 'http://localhost:1/')");
    assert_eq!(w.app.current_url().unwrap().host_str(), Some("127.0.0.1"));
    let target = w.app.nav.target(&NavRequest::Back).unwrap();
    assert_eq!(target.path(), "/one");
}
