//! What elements do for scripts and for people (3.0): fields that check
//! themselves, tables, ranges, style sheets, dialogs and popovers. The
//! `.txt` files in `data/pages` are what Chrome says to the same scripts.

use cognet_browser::Fetcher;
use cognet_shell::app::BrowserApp;
use cognet_shell::headless;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

/// A server that has one page for every address.
fn serve(page: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8";
            let _ = write!(
                &stream,
                "{head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
                page.len()
            );
        }
    });
    base
}

struct Tab {
    app: BrowserApp,
    fetcher: Fetcher,
}

fn open(page: &'static str) -> Tab {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(800.0, 600.0);
    headless::type_address(&mut app, &fetcher, &serve(page));
    Tab { app, fetcher }
}

impl Tab {
    fn eval(&mut self, code: &str) -> String {
        self.app.eval_script(code)
    }

    /// Click in the middle of an element, as a person would.
    fn click(&mut self, id: &str) {
        let at = self.eval(&format!(
            "(() => {{ const r = document.getElementById('{id}').getBoundingClientRect(); return (r.x + r.width / 2) + ',' + (r.y + r.height / 2); }})()"
        ));
        let (x, y) = at.split_once(',').expect("a place");
        self.click_at(x.parse().unwrap(), y.parse().unwrap());
    }

    fn click_at(&mut self, x: f32, y: f32) {
        let page = self.app.page_rect();
        headless::click(&mut self.app, &self.fetcher, page.x + x, page.y + y);
        headless::wait(&mut self.app, &self.fetcher, 50.0);
    }

    fn press(&mut self, key: &str) {
        headless::press_key(&mut self.app, &self.fetcher, key).unwrap();
        headless::wait(&mut self.app, &self.fetcher, 50.0);
    }
}

/// Run the script and compare what it says line by line.
fn as_in_chrome(script: &str, want: &str) {
    let mut tab = open("<!doctype html><title>t</title><p id=p>x</p><script></script>");
    tab.eval(&format!(
        "globalThis.answer = ''; (async () => {{ {script}\n }})().then(v => answer = String(v), e => answer = 'threw ' + e.stack); 0"
    ));
    let mut got = String::new();
    for _ in 0..100 {
        headless::settle(&mut tab.app, &tab.fetcher);
        headless::wait(&mut tab.app, &tab.fetcher, 100.0);
        got = tab.eval("answer");
        if !got.is_empty() {
            break;
        }
    }
    let got: Vec<&str> = got.lines().collect();
    let want: Vec<&str> = want.lines().collect();
    for (g, w) in got.iter().zip(&want) {
        assert_eq!(g, w);
    }
    assert_eq!(got.len(), want.len(), "{got:?}");
}

macro_rules! pages {
    ($($test:ident $file:literal;)*) => {
        $(#[test]
        fn $test() {
            as_in_chrome(
                include_str!(concat!("data/pages/", $file, ".js")),
                include_str!(concat!("data/pages/", $file, ".txt")),
            );
        })*
    };
}

pages! {
    documents_and_events "page";
    fields_tables_and_ranges "elements";
    inner_text "inner-text";
    style_sheets "style-sheets";
}

#[test]
fn a_modal_dialog_keeps_the_page_behind_it_out_of_reach() {
    let mut t = open(
        "<!doctype html><button id=open>open</button><button id=behind>behind</button>
        <dialog id=d><button id=inside>ok</button></dialog><script>
        const log = []; const on = (e, k, f) => e.addEventListener(k, f);
        on(document.getElementById('open'), 'click', () => d.showModal());
        on(behind, 'click', () => log.push('behind')); on(inside, 'click', () => log.push('inside'));
        on(d, 'click', e => log.push('dialog ' + (e.target === d)));
        on(d, 'cancel', () => log.push('cancel')); on(d, 'close', () => log.push('close'));</script>",
    );
    t.click("behind");
    t.click("open");
    assert_eq!(t.eval("d.open + ' ' + d.matches(':modal')"), "true true");
    t.click("behind");
    t.click("inside");
    let want = "behind,dialog true,inside,dialog false";
    assert_eq!(t.eval("log.join()"), want);
    t.press("Escape");
    assert_eq!(t.eval("d.open + ' ' + log.slice(4)"), "false cancel,close");
    t.click("behind");
    assert_eq!(t.eval("log.at(-1)"), "behind");
}

#[test]
fn popovers_need_no_script() {
    let mut t = open(
        "<!doctype html><button id=b popovertarget=p>menu</button><p id=text>text</p>
        <div id=p popover>In it <button id=c commandfor=d command=show-modal>more</button></div>
        <dialog id=d>Hello <button id=e commandfor=d command=close>close</button></dialog>",
    );
    let open = |t: &mut Tab| t.eval("p.matches(':popover-open') + ' ' + d.open");
    assert_eq!(open(&mut t), "false false");
    t.click("b");
    assert_eq!(open(&mut t), "true false");
    t.click("b");
    assert_eq!(open(&mut t), "false false");
    t.click("b");
    t.click("text");
    assert_eq!(open(&mut t), "false false", "a click elsewhere closes it");
    t.click("b");
    t.press("Escape");
    assert_eq!(open(&mut t), "false false");
    t.click("b");
    t.click("c");
    assert_eq!(open(&mut t), "false true");
    t.click("e");
    assert_eq!(open(&mut t), "false false");
}

#[test]
fn a_form_is_checked_before_scripts_hear_of_it() {
    let mut t = open(
        "<!doctype html><style>input:invalid { color: rgb(1, 2, 3) }</style><form id=f>
        <input id=a required><input id=n type=number value=1 step=2 name=n><button id=b name=go value=1>send</button></form><script>
        const log = []; f.addEventListener('submit', e => { e.preventDefault(); log.push('submit ' + e.submitter.id); });
        f.addEventListener('invalid', e => log.push('invalid ' + e.target.id), true);</script>",
    );
    t.click("b");
    assert_eq!(t.eval("log.join()"), "invalid a");
    assert_eq!(t.eval("document.activeElement.id"), "a");
    assert_eq!(t.eval("getComputedStyle(a).color"), "rgb(1, 2, 3)");
    headless::type_text(&mut t.app, &t.fetcher, "x");
    assert_eq!(t.eval("getComputedStyle(a).color"), "rgb(0, 0, 0)");
    // Steps are counted from the value the field came with.
    t.eval("n.value = 3");
    t.click("b");
    assert_eq!(t.eval("log.join()"), "invalid a,submit b");
    t.eval("n.value = 4");
    t.click("b");
    assert_eq!(t.eval("log.at(-1)"), "invalid n");
}
