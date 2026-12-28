//! What ordinary pages need (3.9): scrolling sideways, copy buttons, the
//! right picture for the window, and the rules a site sets for itself.
//! Against a local server on 127.0.0.1.

use coggg_browser::Fetcher;
use coggg_shell::app::{BrowserApp, Key, Mods};
use coggg_shell::clipboard::{Clipboard, MemoryClipboard};
use coggg_shell::headless;
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use url::Url;

/// An answer: its headers (each ending in a line break) and its body.
type Page = (String, Vec<u8>);

fn html(body: &str) -> Page {
    ("Content-Type: text/html\r\n".into(), body.into())
}

struct Site {
    base: String,
    /// Every request, whole, in order.
    asked: Arc<Mutex<Vec<String>>>,
}

impl Site {
    /// Serve `page`, which is given the path and the address of the site.
    fn new(page: impl Fn(&str, &str) -> Option<Page> + Send + Sync + 'static) -> Site {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (page, a, b) = (Arc::new(page), asked.clone(), base.clone());
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let (page, asked, base) = (page.clone(), a.clone(), b.clone());
                std::thread::spawn(move || {
                    let mut s = s;
                    let mut r = BufReader::new(s.try_clone().unwrap());
                    let mut all = String::new();
                    while r.read_line(&mut all).unwrap_or(0) > 0 && !all.ends_with("\r\n\r\n") {}
                    let path = all.split_whitespace().nth(1).unwrap_or("/").to_string();
                    asked.lock().unwrap().push(all);
                    let (status, (head, body)) = match page(&path, &base) {
                        Some(p) => ("200 OK", p),
                        None => ("404 Not Found", Default::default()),
                    };
                    let _ = write!(
                        s,
                        "HTTP/1.1 {status}\r\n{head}Content-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = s.write_all(&body);
                });
            }
        });
        Site { base, asked }
    }

    fn one(body: &'static str) -> Site {
        Site::new(move |path, _| (path == "/").then(|| html(body)))
    }

    fn asked_for(&self, path: &str) -> bool {
        let start = format!("GET {path} ");
        self.asked
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.starts_with(&start))
    }
}

#[derive(Clone, Default)]
struct Clip(Rc<RefCell<MemoryClipboard>>);

impl Clipboard for Clip {
    fn get_text(&mut self) -> Option<String> {
        self.0.borrow_mut().get_text()
    }
    fn set_text(&mut self, text: &str) -> bool {
        self.0.borrow_mut().set_text(text)
    }
}

struct Window {
    app: BrowserApp,
    fetcher: Fetcher,
    clip: Clip,
}

impl Window {
    fn open(site: &Site, path: &str, w: f32, h: f32) -> Window {
        let mut app = BrowserApp::new();
        let clip = Clip::default();
        app.set_clipboard(Box::new(clip.clone()));
        app.set_size(w, h);
        app.navigate_to(Url::parse(&format!("{}{path}", site.base)).unwrap());
        let mut w = Window {
            app,
            fetcher: Fetcher::new(),
            clip,
        };
        w.settle();
        w
    }

    fn settle(&mut self) {
        headless::settle(&mut self.app, &self.fetcher);
    }

    fn js(&mut self, code: &str) -> String {
        let v = self.app.eval_script(code);
        self.settle();
        v
    }

    /// Where the middle of `id` is in the window.
    fn middle(&mut self, id: &str) -> (f32, f32) {
        let at = self.js(&format!(
            "(() => {{ const r = document.getElementById('{id}').getBoundingClientRect(); return (r.left + r.width / 2) + ' ' + (r.top + r.height / 2); }})()"
        ));
        let n: Vec<f32> = at.split(' ').map(|n| n.parse().unwrap()).collect();
        let r = self.app.page_rect();
        (n[0] + r.x, n[1] + r.y)
    }

    fn click(&mut self, id: &str) {
        let (x, y) = self.middle(id);
        self.app.mouse_move(x, y);
        self.app.mouse_down(x, y);
        self.app.mouse_up();
        self.settle();
    }

    fn key(&mut self, key: Key, mods: Mods) {
        self.app.key(key, mods);
        self.settle();
    }

    fn command(&mut self, c: &str) {
        let mods = Mods {
            ctrl: cfg!(not(target_os = "macos")),
            meta: cfg!(target_os = "macos"),
            ..Default::default()
        };
        self.key(Key::Char(c.into()), mods);
    }

    fn copied(&self) -> Option<String> {
        self.clip.0.borrow().text.clone()
    }
}

// ------------------------------------------------------- scrolling sideways

const WIDE: &str = "<!doctype html><style>body{margin:0} #w{width:2000px;height:3000px}
 #b{width:200px;height:60px;overflow-x:auto} #c{width:900px;height:40px}
 #h{width:200px;height:60px;overflow:hidden}</style>
 <div id=b><div id=c>x</div></div><div id=h><div id=i style='width:900px'>x</div></div><div id=w></div>";

#[test]
fn a_wide_page_goes_sideways() {
    let site = Site::one(WIDE);
    let mut w = Window::open(&site, "/", 800.0, 600.0);
    // The bar for up and down takes a part of the window.
    let most = 2000.0
        - w.js("document.documentElement.clientWidth")
            .parse::<f32>()
            .unwrap();
    assert_eq!(w.app.max_scroll_x(), most);
    w.app.mouse_move(400.0, 500.0);
    w.app.wheel_both(90.0, 0.0);
    w.settle();
    assert_eq!(w.app.scroll_x, 90.0);
    assert_eq!(
        w.js("scrollX + ' ' + pageXOffset + ' ' + scrollY"),
        "90 90 0"
    );
    // The keys, and as far as it goes.
    w.key(Key::Right, Mods::default());
    assert!(w.app.scroll_x > 90.0);
    w.js("scrollTo(5000, 40)");
    assert_eq!((w.app.scroll_x, w.app.scroll_y), (most, 40.0));
    w.js("scrollBy({ left: -200 })");
    assert_eq!((w.app.scroll_x, w.app.scroll_y), (most - 200.0, 40.0));
    assert_eq!(
        w.js("document.getElementById('w').getBoundingClientRect().left"),
        (200.0 - most).to_string()
    );
    w.key(Key::Left, Mods::default());
    assert!(w.app.scroll_x < 1000.0);
    // Shift turns the wheel.
    w.js("scrollTo(0, 0)");
    w.app.mouse_move(400.0, 500.0);
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    w.app.set_modifiers(shift);
    w.app.wheel(50.0);
    w.settle();
    assert_eq!((w.app.scroll_x, w.app.scroll_y), (50.0, 0.0));
}

#[test]
fn a_box_goes_sideways_and_the_page_takes_the_rest() {
    let site = Site::one(WIDE);
    let mut w = Window::open(&site, "/", 800.0, 600.0);
    let (x, y) = w.middle("b");
    w.app.mouse_move(x, y);
    w.app.wheel_both(100.0, 0.0);
    w.settle();
    assert_eq!(w.js("document.getElementById('b').scrollLeft"), "100");
    assert_eq!(w.app.scroll_x, 0.0);
    assert_eq!(
        w.js("const b = document.getElementById('b'); b.scrollLeft = 1e6; b.scrollLeft + ' ' + b.scrollWidth + ' ' + b.clientWidth"),
        "700 900 200"
    );
    w.app.mouse_move(x, y);
    w.app.wheel_both(100.0, 0.0);
    w.settle();
    assert_eq!(w.app.scroll_x, 100.0);
    // What is cut off moves for scripts only.
    w.js("scrollTo(0, 0)");
    let (x, y) = w.middle("h");
    w.app.mouse_move(x, y);
    w.app.wheel_both(30.0, 0.0);
    w.settle();
    assert_eq!(w.js("document.getElementById('h').scrollLeft"), "0");
    assert_eq!(
        w.js("document.getElementById('h').scrollLeft = 70; document.getElementById('i').getBoundingClientRect().left + scrollX"),
        "-70"
    );
}

#[test]
fn a_click_lands_where_the_page_was_moved_to() {
    let site = Site::one(
        "<style>body{margin:0}</style><div style='width:3000px;height:50px'></div>
         <button id=b style='position:absolute;left:2000px;top:100px;width:80px;height:30px' onclick='document.title=\"hit\"'>B</button>
         <p id=s style='position:sticky;left:0;width:50px;margin:0'>s</p>",
    );
    let mut w = Window::open(&site, "/", 800.0, 600.0);
    w.js("document.getElementById('b').scrollIntoView({ inline: 'start' })");
    assert!(w.app.scroll_x > 1500.0, "{}", w.app.scroll_x);
    w.click("b");
    assert_eq!(w.js("document.title"), "hit");
}

#[test]
fn a_page_that_hides_its_width_stays() {
    let site = Site::one("<style>body{margin:0;overflow-x:hidden}</style><div style='width:3000px;height:2000px'></div>");
    let mut w = Window::open(&site, "/", 800.0, 600.0);
    assert_eq!(w.app.max_scroll_x(), 0.0);
    assert!(w.app.max_scroll() > 1000.0);
    w.app.mouse_move(400.0, 300.0);
    w.app.wheel_both(100.0, 10.0);
    assert_eq!((w.app.scroll_x, w.app.scroll_y), (0.0, 10.0));
}

// --------------------------------------------------------------- one identity

#[test]
fn servers_and_scripts_hear_one_name() {
    let site = Site::one("<p>x");
    let mut w = Window::open(&site, "/", 800.0, 600.0);
    let name = w.js("navigator.userAgent");
    assert!(name.starts_with("Mozilla/5.0 ("), "{name}");
    assert!(name.contains("CoGgg/"), "{name}");
    let asked = site.asked.lock().unwrap()[0].clone();
    let sent = asked.lines().find_map(|l| {
        l.to_ascii_lowercase()
            .starts_with("user-agent:")
            .then(|| l[11..].trim().to_string())
    });
    assert_eq!(sent.as_deref(), Some(name.as_str()));
}

// ------------------------------------------------------------ copy and paste

const COPY: &str = "<button id=new onclick=\"navigator.clipboard.writeText('from the new way').then(() => document.title = 'copied', (e) => document.title = e.name)\">1</button>
 <button id=old onclick=\"const t = document.createElement('textarea'); t.value = 'from the old way'; document.body.append(t); t.select(); document.title = document.execCommand('copy'); t.remove()\">2</button>
 <button id=item onclick=\"navigator.clipboard.write([new ClipboardItem({ 'text/plain': new Blob(['an item']) })]).then(() => document.title = 'item')\">3</button>
 <button id=text onclick=\"getSelection().selectAllChildren(document.getElementById('p')); document.title = document.execCommand('copy')\">4</button>
 <button id=secret onclick=\"document.getElementById('pw').select(); document.title = document.execCommand('copy')\">5</button>
 <button id=read onclick=\"navigator.clipboard.readText().then((t) => document.title = t, (e) => document.title = e.name)\">6</button>
 <p id=p>one <b>line</b></p><input id=pw type=password value=hunter2><input id=f value=start><textarea id=t></textarea>";

#[test]
fn copy_buttons_copy() {
    let site = Site::one(COPY);
    let mut w = Window::open(&site, "/", 800.0, 600.0);
    for (id, title, text) in [
        ("new", "copied", "from the new way"),
        ("old", "true", "from the old way"),
        ("item", "item", "an item"),
        ("text", "true", "one line"),
        // A password stays in its field.
        ("secret", "false", "one line"),
        // And what is on the clipboard is not the page's to read.
        ("read", "NotAllowedError", "one line"),
    ] {
        w.click(id);
        assert_eq!(w.js("document.title"), title, "{id}");
        assert_eq!(w.copied().as_deref(), Some(text), "{id}");
    }
}

#[test]
fn a_page_copies_nothing_by_itself() {
    let site = Site::one("<p id=p>text</p><script>document.title = document.execCommand('copy'); navigator.clipboard.writeText('sly').catch((e) => document.title += e.name)</script>");
    let mut w = Window::open(&site, "/", 800.0, 600.0);
    assert_eq!(w.js("document.title"), "falseNotAllowedError");
    assert_eq!(w.copied(), None);
}

#[test]
fn pages_hear_of_copy_cut_and_paste() {
    let site = Site::one(COPY);
    let mut w = Window::open(&site, "/", 800.0, 600.0);
    w.js("addEventListener('paste', (e) => { document.title = 'pasted ' + e.clipboardData.getData('text'); })");
    w.clip.set_text("two\nlines");
    w.key(Key::Escape, Mods::default());
    w.command("v");
    assert_eq!(w.js("document.title"), "pasted two lines");
    // In a field it is put there too, unless the page does that itself.
    w.click("t");
    w.command("v");
    assert_eq!(w.js("document.getElementById('t').value"), "two\nlines");
    w.js("document.getElementById('f').onpaste = (e) => { e.preventDefault(); e.target.value = 'mine'; }");
    w.click("f");
    w.command("v");
    assert_eq!(w.js("document.getElementById('f').value"), "mine");
    // Its own words for what is copied.
    w.js("document.oncopy = (e) => { e.preventDefault(); e.clipboardData.setData('text/plain', 'its own'); }");
    w.command("a");
    w.command("c");
    assert_eq!(w.copied().as_deref(), Some("its own"));
    w.js("document.oncopy = null");
    w.click("t");
    w.command("a");
    w.command("x");
    assert_eq!(w.copied().as_deref(), Some("two\nlines"));
    assert_eq!(w.js("document.getElementById('t').value"), "");
}

// ------------------------------------------------------------ which picture

/// A picture of one colour, as SVG.
fn picture(w: u32, h: u32) -> Page {
    let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}'><rect width='{w}' height='{h}' fill='red'/></svg>");
    ("Content-Type: image/svg+xml\r\n".into(), svg.into())
}

#[test]
fn a_picture_fits_its_window() {
    let site = Site::new(|path, _| {
        match path {
        "/" => Some(html(
            "<style>body{margin:0}</style>
             <img id=a src=/plain.svg sizes='(max-width: 600px) 100vw, 300px' srcset='/300.svg 300w, /900.svg 900w' onload='document.title += \"+\"'>
             <picture><source media='(max-width: 600px)' srcset=/narrow.svg><img id=b src=/wide.svg></picture>
             <img id=c srcset='/half.svg 2x'>",
        )),
        "/300.svg" => Some(picture(300, 100)),
        "/900.svg" => Some(picture(900, 300)),
        "/narrow.svg" => Some(picture(50, 50)),
        "/wide.svg" => Some(picture(200, 50)),
        "/half.svg" => Some(picture(100, 80)),
        "/new.svg" => Some(picture(60, 60)),
        _ => None,
    }
    });
    let mut w = Window::open(&site, "/", 1000.0, 600.0);
    let base = site.base.clone();
    let shown = |w: &mut Window, id: &str| {
        w.js(&format!("(() => {{ const i = document.getElementById('{id}'); return [i.currentSrc, i.naturalWidth, i.offsetWidth, i.offsetHeight].join(' '); }})()"))
            .replace(&base, "")
    };
    assert_eq!(shown(&mut w, "a"), "/300.svg 300 300 100");
    assert_eq!(shown(&mut w, "b"), "/wide.svg 200 200 50");
    assert_eq!(shown(&mut w, "c"), "/half.svg 50 50 40");
    // Only what is shown was asked for.
    for p in ["/plain.svg", "/900.svg", "/narrow.svg"] {
        assert!(!site.asked_for(p), "{p}");
    }
    w.app.set_size(550.0, 600.0);
    w.app.rendering();
    w.settle();
    let width = w.js("innerWidth");
    assert!(shown(&mut w, "a").starts_with("/900.svg "), "{width}");
    assert_eq!(shown(&mut w, "b"), "/narrow.svg 50 50 50");
    // Wide again: the sharper one stays.
    w.app.set_size(1000.0, 600.0);
    w.app.rendering();
    w.settle();
    assert_eq!(shown(&mut w, "a"), "/900.svg 300 300 100");
    assert_eq!(shown(&mut w, "b"), "/wide.svg 200 200 50");
    // A script gives it another; one that isn't in the page loads too.
    w.js("document.getElementById('c').srcset = '/new.svg'");
    assert_eq!(shown(&mut w, "c"), "/new.svg 60 60 60");
    w.js("const i = new Image(); i.onload = () => document.title = 'loose ' + i.naturalWidth; i.srcset = '/half.svg 2x'");
    assert_eq!(w.js("document.title"), "loose 50");
}

// ------------------------------------------------------- a site's own rules

/// A page with a policy of its own.
fn ruled(policy: &str, body: &str) -> Page {
    let head = format!("Content-Type: text/html\r\nContent-Security-Policy: {policy}\r\n");
    (head, body.into())
}

fn script(text: &str) -> Page {
    ("Content-Type: text/javascript\r\n".into(), text.into())
}

#[test]
fn a_policy_keeps_slipped_in_scripts_from_running() {
    let site = Site::new(|path, _| {
        match path {
        "/" => Some(ruled(
            "default-src 'self'; script-src 'self' 'nonce-abc'; form-action 'none'",
            "<title>-</title><script>document.title += ' slipped'</script>
             <script nonce=abc>document.title += ' known'; window.known = true</script>
             <script src=/own.js></script>
             <script src=http://localhost:1/other.js></script>
             <button id=b onclick=\"document.title += ' attribute'\">b</button>
             <p id=p style='width:50px'>p</p><style>#p{height:7px}</style>
             <form id=f action=/sent><button id=s>send</button></form>
             <iframe id=i srcdoc='<title>in</title><script>parent.document.title += \" frame\"</script>'></iframe>",
        )),
        "/own.js" => Some(script("document.title += ' own'")),
        "/more.js" => Some(script("document.title += ' more'")),
        "/sent" => Some(html("sent")),
        _ => None,
    }
    });
    let mut w = Window::open(&site, "/", 800.0, 600.0);
    assert_eq!(w.js("document.title"), "- known own");
    w.click("b");
    assert_eq!(w.js("document.title"), "- known own");
    // Styles written into the page, neither.
    assert_ne!(w.js("document.getElementById('p').offsetWidth"), "50");
    assert_ne!(w.js("document.getElementById('p').offsetHeight"), "7");
    // Those a script sets are the script's.
    w.js("document.getElementById('p').style.width = '60px'");
    assert_eq!(w.js("document.getElementById('p').offsetWidth"), "60");
    // What a script brings goes by the same rules.
    w.js("const s = document.createElement('script'); s.textContent = 'document.title += \" made\"'; document.body.append(s)");
    w.js("const t = document.createElement('script'); t.src = '/more.js'; document.body.append(t)");
    assert_eq!(w.js("document.title"), "- known own more");
    w.click("s");
    assert!(!site.asked_for("/sent?"), "the form was sent");
}

#[test]
fn a_policy_forbids_scripts_made_of_text() {
    let tries = "<script nonce=n>
        const l = [];
        const ask = (f) => { try { l.push(f()); } catch (e) { l.push(e.name); } };
        ask(() => eval('1 + 1'));
        ask(() => new Function('return 2')());
        ask(() => (() => {}).constructor('return 3')());
        ask(() => (async () => {}).constructor('return 4') && 4);
        ask(() => (() => {}) instanceof Function);
        setTimeout('window.late = 1', 0);
        document.title = l.join(' ');</script>";
    let site = Site::new(move |path, _| match path {
        "/strict" => Some(ruled("script-src 'nonce-n'", tries)),
        "/loose" => Some(ruled("script-src 'nonce-n' 'unsafe-eval'", tries)),
        _ => None,
    });
    let mut w = Window::open(&site, "/strict", 800.0, 600.0);
    let all = "EvalError EvalError EvalError EvalError true";
    assert_eq!(w.js("document.title"), all);
    assert_eq!(w.js("typeof late"), "undefined");
    let mut w = Window::open(&site, "/loose", 800.0, 600.0);
    assert_eq!(w.js("document.title"), "2 2 3 4 true");
    assert_eq!(w.js("typeof late"), "number");
}

#[test]
fn a_policy_says_where_things_may_come_from() {
    let site = Site::new(|path, base| {
        match path {
        "/" => Some(ruled(
            &format!("img-src {base}/good/; connect-src {base}/data; frame-src 'none'; font-src 'none'"),
            "<title>-</title><img id=a src=/good/a.svg><img id=b src=/bad/b.svg><img id=c src=/good/moved.svg>
             <iframe src=/inside></iframe>
             <style>@font-face{font-family:F;src:url(/f.woff)} p{font-family:F}</style><p>x</p>",
        )),
        "/good/a.svg" => Some(picture(20, 20)),
        "/bad/b.svg" => Some(picture(20, 20)),
        "/data" => Some(("Content-Type: text/plain\r\n".into(), b"data".to_vec())),
        "/inside" => Some(html("inside")),
        _ => None,
    }
    });
    let mut w = Window::open(&site, "/", 800.0, 600.0);
    assert_eq!(w.js("document.getElementById('a').naturalWidth"), "20");
    assert_eq!(w.js("document.getElementById('b').naturalWidth"), "0");
    for p in ["/bad/b.svg", "/inside", "/f.woff"] {
        assert!(!site.asked_for(p), "{p}");
    }
    let ask = |w: &mut Window, u: &str| {
        w.js(&format!("fetch('{u}').then((r) => r.text()).then((t) => document.title = t, (e) => document.title = e.name)"));
        w.js("document.title")
    };
    assert_eq!(ask(&mut w, "/data"), "data");
    assert_eq!(ask(&mut w, "/bad/b.svg"), "TypeError");
    assert!(!site.asked_for("/bad/b.svg"));
}

#[test]
fn a_policy_in_the_page_counts_too() {
    let site = Site::one(
        "<head><title>-</title><meta http-equiv=Content-Security-Policy content=\"script-src 'none'\"></head><script>document.title = 'ran'</script>",
    );
    let w = Window::open(&site, "/", 800.0, 600.0);
    assert_eq!(w.app.page.as_ref().unwrap().title, "-");
}

/// `'self'` is not enough for what a page made itself: a policy names it.
#[test]
fn a_policy_has_to_name_what_a_page_made() {
    for (policy, want) in [
        (
            "connect-src 'self'; script-src 'self' 'nonce-n'",
            "TypeError error",
        ),
        (
            "connect-src blob:; script-src 'self' 'nonce-n' blob:",
            "own load",
        ),
    ] {
        let site = Site::new(move |_, _| {
            Some(ruled(
                policy,
                "<title>-</title><script nonce=n>
                 const at = (t) => URL.createObjectURL(new Blob([t]));
                 (async () => {
                   const got = await fetch(at('own')).then((r) => r.text(), (e) => e.name);
                   const s = document.createElement('script');
                   s.src = at('1');
                   s.onload = s.onerror = (e) => { document.title = got + ' ' + e.type; };
                   document.body.append(s);
                 })();
                 </script>",
            ))
        });
        let w = Window::open(&site, "/", 800.0, 600.0);
        assert_eq!(w.app.page.as_ref().unwrap().title, want, "{policy}");
    }
}

#[test]
fn trusted_scripts_bring_others_in() {
    let site = Site::new(|path, _| {
        match path {
        "/" => Some(ruled(
            "script-src 'nonce-n' 'strict-dynamic'",
            "<title>-</title><script src=/a.js></script>
             <script nonce=n>const s = document.createElement('script'); s.src = '/b.js'; document.head.append(s)</script>
             <script type=module nonce=n src=/m.js></script><script type=module src=/no.js></script>",
        )),
        "/a.js" => Some(script("document.title += ' a'")),
        "/b.js" => Some(script("document.title += ' b'")),
        "/m.js" => Some(script("import './n.js'; document.title += ' m'")),
        "/n.js" => Some(script("document.title += ' n'")),
        "/no.js" => Some(script("document.title += ' no'")),
        _ => None,
    }
    });
    let mut w = Window::open(&site, "/", 800.0, 600.0);
    let t = w.js("document.title");
    let mut ran: Vec<&str> = t.split(' ').skip(1).collect();
    ran.sort();
    assert_eq!(ran, ["b", "m", "n"]);
}

#[test]
fn files_that_were_changed_are_not_used() {
    // printf "document.title += ' good'" | openssl dgst -sha256 -binary | base64
    let site = Site::new(|path, _| {
        match path {
        "/" => Some(html(
            "<title>-</title>
             <script integrity='sha256-LOp9m7hnjiFCXBBt1b/0kWRt37IMXFMwYpHsI+n1W0E=' src=/good.js></script>
             <script integrity='sha256-LOp9m7hnjiFCXBBt1b/0kWRt37IMXFMwYpHsI+n1W0E=' src=/bad.js onerror=\"document.title += ' error'\"></script>
             <link rel=stylesheet integrity='sha256-jlgzHnQrtjR1HiHTdQ/49XzDubDmTaHmXJyBcFUWdC0=' href=/good.css><link rel=stylesheet integrity='sha256-LOp9m7hnjiFCXBBt1b/0kWRt37IMXFMwYpHsI+n1W0E=' href=/bad.css>
             <p id=p>x</p>",
        )),
        "/good.js" => Some(script("document.title += ' good'")),
        "/bad.js" | "/bad.js?2" => Some(script("document.title += ' bad'")),
        "/good.css" => Some(("Content-Type: text/css\r\n".into(), b"#p{width:31px}".to_vec())),
        "/bad.css" => Some(("Content-Type: text/css\r\n".into(), b"#p{height:32px}".to_vec())),
        _ => None,
    }
    });
    let mut w = Window::open(&site, "/", 800.0, 600.0);
    let t = w.js("document.title");
    assert!(t.contains(" good") && !t.contains(" bad"), "{t}");
    let size =
        "const p = document.getElementById('p'); p.offsetWidth + ' ' + (p.offsetHeight == 32)";
    assert_eq!(w.js(size), "31 false");
    // The same for one that a script brings.
    w.js("const s = document.createElement('script'); s.integrity = 'sha256-LOp9m7hnjiFCXBBt1b/0kWRt37IMXFMwYpHsI+n1W0E='; s.src = '/bad.js?2'; s.onerror = () => document.title = 'refused'; document.head.append(s)");
    assert_eq!(w.js("document.title"), "refused");
}
