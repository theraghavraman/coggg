//! Typing into the page itself: `contenteditable` (4.1).

use coggg_browser::Fetcher;
use coggg_shell::app::{BrowserApp, Key, Mods};
use coggg_shell::clipboard::{Clipboard, MemoryClipboard};
use coggg_shell::headless;
use std::cell::RefCell;
use std::io::{Read, Write};
use std::rc::Rc;
use url::Url;

#[derive(Clone, Default)]
struct Board(Rc<RefCell<MemoryClipboard>>);

impl Clipboard for Board {
    fn get_text(&mut self) -> Option<String> {
        self.0.borrow_mut().get_text()
    }
    fn set_text(&mut self, text: &str) -> bool {
        self.0.borrow_mut().set_text(text)
    }
    fn get_html(&mut self) -> Option<String> {
        self.0.borrow_mut().get_html()
    }
    fn set_html(&mut self, html: &str, text: &str) -> bool {
        self.0.borrow_mut().set_html(html, text)
    }
}

struct Page {
    app: BrowserApp,
    net: Fetcher,
    board: Board,
}

const PLAIN: Mods = Mods {
    ctrl: false,
    alt: false,
    shift: false,
    meta: false,
};
const SHIFT: Mods = Mods {
    shift: true,
    ..PLAIN
};
const CTRL: Mods = Mods {
    ctrl: true,
    ..PLAIN
};

/// For whole words: Option on macOS.
const WORD: Mods = Mods {
    ctrl: !cfg!(target_os = "macos"),
    alt: cfg!(target_os = "macos"),
    ..PLAIN
};

impl Page {
    fn new(html: &str) -> Page {
        let all: String = url::form_urlencoded::byte_serialize(html.as_bytes()).collect();
        Page::from(&format!(
            "data:text/html;charset=utf-8,{}",
            all.replace('+', "%20")
        ))
    }

    /// The same from a server.
    fn served(html: &str) -> Page {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/", l.local_addr().unwrap());
        let html = html.to_string();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let (mut s, mut b) = (s.unwrap(), [0; 4096]);
                let _ = s.read(&mut b);
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close";
                let n = html.len();
                let _ = write!(s, "{head}\r\nContent-Length: {n}\r\n\r\n{html}");
            }
        });
        Page::from(&address)
    }

    fn from(address: &str) -> Page {
        let net = Fetcher::new();
        let mut app = BrowserApp::with_fetcher(net.clone());
        app.set_size(900.0, 700.0);
        let board = Board::default();
        app.set_clipboard(Box::new(board.clone()));
        app.navigate_to(Url::parse(address).unwrap());
        headless::settle(&mut app, &net);
        Page { app, net, board }
    }

    /// An editor with this in it, with the caret where `|` is (or from `[`
    /// to `]` marked).
    fn edit(html: &str) -> Page {
        let mut p = Page::new(&format!(
            "<!doctype html><body><div id=e contenteditable>{html}</div><p id=after>After</p>"
        ));
        p.put_marks();
        p
    }

    fn put_marks(&mut self) {
        self.js(
            "e.focus(); { const w = document.createTreeWalker(e, 4), at = {};
               for (let n; (n = w.nextNode()); ) for (const c of '[]|') { const i = n.data.indexOf(c); if (i >= 0) { n.data = n.data.replace(c, ''); at[c] = [n, i]; } }
               for (const k in at) if (!at[k][0].data) { const [n] = at[k]; at[k] = [n.parentNode, [...n.parentNode.childNodes].indexOf(n)]; n.remove(); }
               const a = at['['] || at['|'], b = at[']'] || at['|'];
               if (a) getSelection().setBaseAndExtent(...a, ...b); }",
        );
    }

    fn js(&mut self, code: &str) -> String {
        let v = self.app.eval_script(code);
        self.settle();
        v
    }

    fn settle(&mut self) {
        headless::settle(&mut self.app, &self.net);
        let log = &self.app.page.as_ref().unwrap().sheet_log;
        let wrong: Vec<_> = log.iter().filter(|l| l.contains("rror")).collect();
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    fn key(&mut self, key: Key, mods: Mods) -> &mut Self {
        self.app.key(key, mods);
        self.settle();
        self
    }

    fn press(&mut self, key: Key) -> &mut Self {
        self.key(key, PLAIN)
    }

    fn command(&mut self, k: &str) -> &mut Self {
        self.key(Key::Char(k.into()), CTRL)
    }

    /// Command+Shift+Z on macOS, which knows no Ctrl+Y.
    fn redo(&mut self) -> &mut Self {
        if cfg!(target_os = "macos") {
            let mods = Mods {
                meta: true,
                ..SHIFT
            };
            return self.key(Key::Char("Z".into()), mods);
        }
        self.command("y")
    }

    fn type_in(&mut self, text: &str) -> &mut Self {
        for c in text.chars() {
            match c {
                ' ' => self.press(Key::Space),
                '\n' => self.press(Key::Enter),
                c => self.press(Key::Char(c.into())),
            };
        }
        self
    }

    /// What is in the editor, with `|` or `[…]` for what is marked.
    fn html(&mut self) -> String {
        self.js(
            "(() => { const s = getSelection(); if (!s.rangeCount || !e.contains(s.focusNode)) return e.innerHTML;
               const r = s.getRangeAt(0), path = (n) => { const l = []; for (; n !== e; n = n.parentNode) l.unshift([...n.parentNode.childNodes].indexOf(n)); return l; };
               const c = e.cloneNode(true), find = (p) => p.reduce((n, i) => n.childNodes[i], c), q = document.createRange();
               q.setStart(find(path(r.startContainer)), r.startOffset); q.setEnd(find(path(r.endContainer)), r.endOffset);
               const flat = q.collapsed, end = q.cloneRange(); end.collapse(false); end.insertNode(document.createTextNode(flat ? '|' : ']'));
               if (!flat) { q.collapse(true); q.insertNode(document.createTextNode('[')); }
               return c.innerHTML; })()",
        )
    }

    fn at(&mut self, id: &str) -> (f32, f32) {
        let doc = &self.app.page.as_ref().unwrap().styled.doc;
        let node = doc.get_element_by_id(id).unwrap();
        let pr = self.app.page_rect();
        let y = self.app.scroll_y;
        let r = self.app.rendering().unwrap();
        let b = r.layout.find(node).map(|b| b.dims.border_box());
        let b = b.unwrap_or_else(|| r.layout.inline_rects(node)[0]);
        (pr.x + b.x, pr.y + b.y + b.height / 2.0 - y)
    }

    fn click(&mut self, (x, y): (f32, f32)) {
        self.app.mouse_move(x, y);
        self.app.mouse_down(x, y);
        self.app.mouse_up();
        headless::settle(&mut self.app, &self.net);
    }
}

#[track_caller]
fn turns(from: &str, how: impl FnOnce(&mut Page), to: &str) {
    let mut p = Page::edit(from);
    how(&mut p);
    assert_eq!(p.html(), to);
}

#[test]
fn letters_go_where_the_caret_is() {
    turns(
        "<p>Hel|o</p>",
        |p| {
            p.type_in("l");
        },
        "<p>Hell|o</p>",
    );
    turns(
        "",
        |p| {
            p.type_in("Hi you");
        },
        "Hi you|",
    );
    turns(
        "<p>|<br></p>",
        |p| {
            p.type_in("a");
        },
        "<p>a|</p>",
    );
    turns(
        "<p>one [two] three</p>",
        |p| {
            p.type_in("2");
        },
        "<p>one 2| three</p>",
    );
    turns(
        "<p>a<b>b|</b>c</p>",
        |p| {
            p.type_in("x");
        },
        "<p>a<b>bx|</b>c</p>",
    );
}

#[test]
fn text_in_place_of_other_text_looks_as_that_began() {
    turns(
        "[one <b>two]</b>",
        |p| {
            p.type_in("x");
        },
        "x|",
    );
    turns(
        "<p><b>[one</b> two]</p>",
        |p| {
            p.type_in("x");
        },
        "<p><b>x|</b></p>",
    );
}

#[test]
fn spaces_are_seen() {
    turns(
        "<p>a|</p>",
        |p| {
            p.type_in("  b");
        },
        "<p>a &nbsp;b|</p>",
    );
    turns(
        "<p>a|</p>",
        |p| {
            p.type_in(" ");
        },
        "<p>a&nbsp;|</p>",
    );
    turns(
        "<p>a|</p>",
        |p| {
            p.type_in(" b c");
        },
        "<p>a b c|</p>",
    );
    turns(
        "<p>|a</p>",
        |p| {
            p.type_in(" ");
        },
        "<p>&nbsp;|a</p>",
    );
    turns(
        "<pre>a|b</pre>",
        |p| {
            p.type_in("  ");
        },
        "<pre>a  |b</pre>",
    );
}

#[test]
fn a_click_puts_the_caret_there() {
    let mut p = Page::edit("<p><span id=a>One</span> two <span id=b>three</span></p><p>four</p>");
    let at = p.at("b");
    p.click(at);
    p.type_in("X");
    assert_eq!(
        p.html(),
        "<p><span id=\"a\">One</span> two X|<span id=\"b\">three</span></p><p>four</p>"
    );
    // The page after it can't be typed into.
    let at = p.at("after");
    p.click(at);
    p.type_in("Y");
    assert!(!p.js("document.body.innerHTML").contains('Y'));
    assert_eq!(p.js("document.activeElement === document.body"), "true");
}

#[test]
fn the_mouse_marks_text() {
    let mut p = Page::edit("<p>one <span id=a>two</span> <span id=b>three</span></p>");
    let (a, b) = (p.at("a"), p.at("b"));
    p.app.mouse_move(a.0, a.1);
    p.app.mouse_down(a.0, a.1);
    p.app.mouse_move(b.0, b.1);
    p.app.mouse_up();
    assert_eq!(p.js("String(getSelection())"), "two ");
    assert!(!p.app.page_marks().0.is_empty());
    p.press(Key::Backspace);
    assert_eq!(p.js("e.textContent"), "one three");
}

#[test]
fn a_double_click_marks_a_word() {
    let mut p = Page::edit("<p>one <span id=a>two</span> three</p>");
    let a = p.at("a");
    let a = (a.0 + 5.0, a.1);
    p.click(a);
    p.click(a);
    assert_eq!(p.js("String(getSelection())"), "two");
    p.type_in("2");
    assert_eq!(p.js("e.textContent"), "one 2 three");
}

#[test]
fn arrows_move_the_caret() {
    turns(
        "<p>one</p><p>t|wo</p>",
        |p| {
            p.press(Key::Left).press(Key::Left).type_in("X");
        },
        "<p>oneX|</p><p>two</p>",
    );
    turns(
        "<p>one two thr|ee</p>",
        |p| {
            p.key(Key::Left, WORD).key(Key::Left, WORD).type_in("X");
        },
        "<p>one X|two three</p>",
    );
    turns(
        "<p>one</p><p>two|</p>",
        |p| {
            p.press(Key::Up).type_in("X");
        },
        "<p>oneX|</p><p>two</p>",
    );
    turns(
        "<p>one t|wo</p>",
        |p| {
            p.press(Key::Home).type_in("X").press(Key::End).type_in("Y");
        },
        "<p>Xone twoY|</p>",
    );
    turns(
        "<p>one t|wo</p>",
        |p| {
            p.key(Key::Right, SHIFT).key(Key::Right, SHIFT);
        },
        "<p>one t[wo]</p>",
    );
    turns(
        "<p>one</p><p>two|</p>",
        |p| {
            p.command("a").type_in("x");
        },
        "<p>x|</p>",
    );
}

#[test]
fn enter_begins_a_paragraph() {
    turns(
        "<p>one|two</p>",
        |p| {
            p.press(Key::Enter);
        },
        "<p>one</p><p>|two</p>",
    );
    turns(
        "<p>one|</p>",
        |p| {
            p.type_in("\nx");
        },
        "<p>one</p><p>x|</p>",
    );
    turns(
        "<p>|one</p>",
        |p| {
            p.type_in("\n");
        },
        "<p><br></p><p>|one</p>",
    );
    turns(
        "<h2>one|</h2>",
        |p| {
            p.type_in("\nx");
        },
        "<h2>one</h2><div>x|</div>",
    );
    turns(
        "one|two",
        |p| {
            p.type_in("\n");
        },
        "one<div>|two</div>",
    );
    turns(
        "",
        |p| {
            p.type_in("a\nb\nc");
        },
        "a<div>b</div><div>c|</div>",
    );
    turns(
        "<p>a <b>b|c</b> d</p>",
        |p| {
            p.type_in("\n");
        },
        "<p>a <b>b</b></p><p><b>|c</b> d</p>",
    );
    turns(
        "<p>one|two</p>",
        |p| {
            p.key(Key::Enter, SHIFT);
        },
        "<p>one<br>|two</p>",
    );
    turns(
        "<p>one|</p>",
        |p| {
            p.key(Key::Enter, SHIFT).type_in("x");
        },
        "<p>one<br>x|</p>",
    );
}

#[test]
fn enter_in_a_list() {
    turns(
        "<ul><li>one|</li></ul>",
        |p| {
            p.type_in("\ntwo");
        },
        "<ul><li>one</li><li>two|</li></ul>",
    );
    turns(
        "<ul><li>one|</li></ul>",
        |p| {
            p.type_in("\n\nx");
        },
        "<ul><li>one</li></ul><div>x|</div>",
    );
    turns(
        "<ul><li>a</li><li>|<br></li><li>b</li></ul>",
        |p| {
            p.type_in("\nx");
        },
        "<ul><li>a</li></ul><div>x|</div><ul><li>b</li></ul>",
    );
}

#[test]
fn backspace_and_delete() {
    turns(
        "<p>abc|</p>",
        |p| {
            p.press(Key::Backspace);
        },
        "<p>ab|</p>",
    );
    turns(
        "<p>a|</p>",
        |p| {
            p.press(Key::Backspace);
        },
        "<p>|<br></p>",
    );
    turns(
        "<p>one</p><p>|two</p>",
        |p| {
            p.press(Key::Backspace);
        },
        "<p>one|two</p>",
    );
    turns(
        "<p>one|</p><p>two</p>",
        |p| {
            p.press(Key::Delete);
        },
        "<p>one|two</p>",
    );
    turns(
        "<p>one</p><p>|<br></p>",
        |p| {
            p.press(Key::Backspace);
        },
        "<p>one|</p>",
    );
    turns(
        "<p>o[ne</p><p>mid</p><p>tw]o</p>",
        |p| {
            p.press(Key::Backspace);
        },
        "<p>o|o</p>",
    );
    turns(
        "<p>one two|</p>",
        |p| {
            p.key(Key::Backspace, WORD);
        },
        "<p>one&nbsp;|</p>",
    );
    turns(
        "<p>a<img alt=x>|b</p>",
        |p| {
            p.press(Key::Backspace);
        },
        "<p>a|b</p>",
    );
    // An emoji goes as a whole, a Hindi letter sign by sign.
    turns(
        "<p>a👩‍👩‍👧|</p>",
        |p| {
            p.press(Key::Backspace);
        },
        "<p>a|</p>",
    );
    turns(
        "<p>कि|</p>",
        |p| {
            p.press(Key::Backspace);
        },
        "<p>क|</p>",
    );
    turns(
        "<ul><li>a</li><li>|b</li></ul>",
        |p| {
            p.press(Key::Backspace);
        },
        "<ul><li>a|b</li></ul>",
    );
    turns(
        "<ul><li>|a</li><li>b</li></ul>",
        |p| {
            p.press(Key::Backspace);
        },
        "<div>|a</div><ul><li>b</li></ul>",
    );
}

fn event_log() -> &'static str {
    "window.log = []; for (const t of ['beforeinput', 'input', 'compositionstart', 'compositionupdate', 'compositionend', 'paste', 'copy', 'cut'])
       e.addEventListener(t, (ev) => log.push([t, ev.inputType, ev.data].filter((v) => v !== undefined && v !== null).join(':')));"
}

#[test]
fn the_page_hears_and_may_refuse() {
    let mut p = Page::edit("<p>one|</p>");
    p.js(event_log());
    p.type_in("a").press(Key::Enter).press(Key::Backspace);
    assert_eq!(
        p.js("log.join(' ')"),
        "beforeinput:insertText:a input:insertText:a beforeinput:insertParagraph input:insertParagraph beforeinput:deleteContentBackward input:deleteContentBackward"
    );
    p.js("e.addEventListener('beforeinput', (ev) => { if (ev.data === 'x') ev.preventDefault(); if (ev.inputType === 'deleteContentBackward') window.range = ev.getTargetRanges().map((r) => r.startOffset + '-' + r.endOffset).join(); })");
    p.type_in("xyx").press(Key::Backspace);
    assert_eq!(p.html(), "<p>onea|</p>");
    assert_eq!(p.js("range"), "4-5");
    // Keys that the page keeps do nothing.
    p.js("e.addEventListener('keydown', (ev) => { if (ev.key === 'k') ev.preventDefault(); })");
    p.type_in("jkl");
    assert_eq!(p.html(), "<p>oneajl|</p>");
}

#[test]
fn undo_and_redo() {
    turns(
        "<p>one|</p>",
        |p| {
            p.type_in("abc").command("z");
        },
        "<p>one|</p>",
    );
    turns(
        "<p>one|</p>",
        |p| {
            p.type_in("abc\nd").command("z").command("z");
            assert_eq!(p.html(), "<p>oneabc|</p>");
            p.redo().redo();
        },
        "<p>oneabc</p><p>d|</p>",
    );
    turns(
        "<p>o[ne</p><p>tw]o</p>",
        |p| {
            p.type_in("x").command("z");
        },
        "<p>o[ne</p><p>tw]o</p>",
    );
    turns(
        "<p>o[n]e</p>",
        |p| {
            p.command("b").command("z");
        },
        "<p>o[n]e</p>",
    );
}

#[test]
fn text_gets_a_look() {
    turns(
        "<p>o[n]e</p>",
        |p| {
            p.command("b");
        },
        "<p>o<b>[n]</b>e</p>",
    );
    turns(
        "<p>o[n]e</p>",
        |p| {
            p.command("b").command("b");
        },
        "<p>o[n]e</p>",
    );
    turns(
        "<p><b>o[n]e</b></p>",
        |p| {
            p.command("b");
        },
        "<p><b>o</b>[n]<b>e</b></p>",
    );
    turns(
        "<p>o[ne</p><p>tw]o</p>",
        |p| {
            p.command("i");
        },
        "<p>o<i>[ne</i></p><p><i>tw]</i>o</p>",
    );
    turns(
        "<p>one|</p>",
        |p| {
            p.command("b").type_in("two").command("b").type_in("x");
        },
        "<p>one<b>two</b>x|</p>",
    );
    turns(
        "<p>o[n]e</p>",
        |p| {
            p.js("document.execCommand('styleWithCSS', false, true); document.execCommand('foreColor', false, 'red')");
        },
        "<p>o<span style=\"color: red;\">[n]</span>e</p>",
    );
    turns(
        "<p>o[n]e</p>",
        |p| {
            assert_eq!(
                p.js("document.execCommand('createLink', false, 'https://a.test/')"),
                "true"
            );
        },
        "<p>o<a href=\"https://a.test/\">[n]</a>e</p>",
    );
    turns(
        "<p>o<b>[n</b><i>]x</i>e</p>",
        |p| {
            assert_eq!(p.js("document.queryCommandState('bold')"), "true");
            p.js("document.execCommand('removeFormat')");
        },
        "<p>o[n]<i>x</i>e</p>",
    );
}

#[test]
fn paragraphs_change_their_kind() {
    turns(
        "<p>o|ne</p>",
        |p| {
            p.js("document.execCommand('formatBlock', false, 'h1')");
            assert_eq!(p.js("document.queryCommandValue('formatBlock')"), "h1");
        },
        "<h1>o|ne</h1>",
    );
    turns(
        "<p>o[ne</p><p>tw]o</p><p>three</p>",
        |p| {
            p.js("document.execCommand('insertUnorderedList')");
        },
        "<ul><li>o[ne</li><li>tw]o</li></ul><p>three</p>",
    );
    turns(
        "<ul><li>o[ne</li><li>tw]o</li></ul>",
        |p| {
            p.js("document.execCommand('insertOrderedList')");
        },
        "<ol><li>o[ne</li><li>tw]o</li></ol>",
    );
    turns(
        "<ul><li>o|ne</li><li>two</li></ul>",
        |p| {
            p.js("document.execCommand('insertUnorderedList')");
        },
        "<div>o|ne</div><ul><li>two</li></ul>",
    );
    turns(
        "<ul><li>one</li><li>t|wo</li></ul>",
        |p| {
            p.js("document.execCommand('indent')");
        },
        "<ul><li>one<ul><li>t|wo</li></ul></li></ul>",
    );
    turns(
        "<ul><li>one<ul><li>t|wo</li></ul></li></ul>",
        |p| {
            p.js("document.execCommand('outdent')");
        },
        "<ul><li>one</li><li>t|wo</li></ul>",
    );
    turns(
        "<p>o|ne</p>",
        |p| {
            p.js("document.execCommand('justifyCenter')");
        },
        "<p style=\"text-align: center;\">o|ne</p>",
    );
}

#[test]
fn copy_cut_and_paste() {
    let mut p = Page::edit("<p>one <b>t[wo</b> thr]ee</p><p>end</p>");
    p.command("c");
    assert_eq!(p.board.get_text().as_deref(), Some("wo thr"));
    let html = p.board.get_html().unwrap();
    assert_eq!(html, "<b>wo</b> thr");
    p.command("x");
    assert_eq!(p.html(), "<p>one <b>t|</b>ee</p><p>end</p>");
    p.press(Key::Down).press(Key::End).command("v");
    assert_eq!(p.html(), "<p>one <b>t</b>ee</p><p>end<b>wo</b> thr|</p>");
    p.command("z").command("z");
    assert_eq!(p.html(), "<p>one <b>t[wo</b> thr]ee</p><p>end</p>");

    // Only what text has comes along.
    let mut p = Page::edit("<p>a|b</p>");
    p.js("window.bad = 0");
    p.board.set_html(
        "<style>p{color:red}</style><p class=x style='margin:9px;font-weight:bold' onclick='bad=1'>one<script>bad = 1</script><img src=x onerror='bad=1'></p><p><a href='javascript:bad=1'>two</a></p>",
        "one two",
    );
    p.command("v");
    assert_eq!(p.html(), "<p>aone<img src=\"x\"></p><p><a>two|</a>b</p>");
    assert_eq!(p.js("bad"), "0");
    p.command("z");
    p.board.set_html(
        "<a href='java&#9;script:bad=1'>x</a><svg><a xlink:href=' javascript:bad=1'><set attributeName=href to='javascript:bad=1'/>y</a></svg>",
        "x",
    );
    p.command("v");
    assert!(!p.html().contains("script"), "{}", p.html());
    p.command("z");
    p.board.set_text("one two");
    // Without looks.
    let bare = Mods {
        shift: true,
        ..CTRL
    };
    p.key(Key::Char("V".into()), bare);
    assert_eq!(p.html(), "<p>aone two|b</p>");
    // Lines become paragraphs.
    p.board.set_text("x\ny");
    p.command("v");
    assert_eq!(p.html(), "<p>aone twox</p><p>y|b</p>");
}

#[test]
fn the_text_of_a_page_is_copied_with_its_looks() {
    let mut p = Page::new("<script>1</script><p id=a>one <b>two</b></p><p>three</p>");
    p.command("a").command("c");
    assert_eq!(p.board.get_text().as_deref(), Some("one two\n\nthree"));
    assert!(p.board.get_html().unwrap().contains("<b>two</b>"));
    // Scripts know what is marked.
    assert_eq!(p.js("String(getSelection()).includes('two')"), "true");
    let at = p.at("a");
    p.click(at);
    assert_eq!(p.js("getSelection().isCollapsed"), "true");
    // And what they mark can be copied.
    p.js("getSelection().selectAllChildren(document.querySelector('b'))");
    assert!(!p.app.page_marks().0.is_empty());
    p.command("c");
    assert_eq!(p.board.get_text().as_deref(), Some("two"));
}

#[test]
fn a_press_on_a_tool_leaves_what_is_marked() {
    let mut p = Page::new(
        "<p>one <b id=a>two</b> three</p><button id=b>B</button><p><span id=t style='-webkit-user-select:none'>tool</span></p><p id=o>other</p>
         <script>const said = () => String(getSelection())</script>",
    );
    let a = p.at("a");
    let a = (a.0 + 3.0, a.1);
    p.click(a);
    p.click(a);
    assert_eq!(p.js("said()"), "two");
    for id in ["b", "t"] {
        let at = p.at(id);
        p.click((at.0 + 4.0, at.1));
        assert_eq!(p.js("said()"), "two", "{id}");
        assert_eq!(p.app.page_selection_text().as_deref(), Some("two"));
    }
    let at = p.at("o");
    p.click(at);
    assert_eq!(p.js("said()"), "");
    assert_eq!(p.app.page_selection_text(), None);
}

#[test]
fn hindi_is_put_together_in_the_page() {
    let mut p = Page::edit("<p>one |</p>");
    p.js(event_log());
    for t in ["न", "नम", "नमस्ते"] {
        p.app.set_preedit(Some(t.into()));
        p.settle();
    }
    assert_eq!(p.html(), "<p>one नमस्ते|</p>");
    p.app.set_preedit(Some(String::new()));
    p.app.text_input("नमस्ते");
    p.settle();
    p.type_in("!");
    assert_eq!(p.html(), "<p>one नमस्ते!|</p>");
    let log = p.js("log.join(' ')");
    assert!(log.starts_with("compositionstart: compositionupdate:न beforeinput:insertCompositionText:न input:insertCompositionText:न "), "{log}");
    assert!(
        log.ends_with("compositionend:नमस्ते beforeinput:insertText:! input:insertText:!"),
        "{log}"
    );
    p.command("z").command("z");
    assert_eq!(p.html(), "<p>one |</p>");
    // Text that is given up leaves nothing.
    p.app.set_preedit(Some("क".into()));
    p.app.set_preedit(Some(String::new()));
    p.app.set_preedit(None);
    p.settle();
    p.type_in("x");
    assert_eq!(p.html(), "<p>one x|</p>");
    // A finished word without any before it.
    p.app.text_input("é");
    p.settle();
    assert_eq!(p.html(), "<p>one xé|</p>");
}

#[test]
fn only_text_where_only_text_is_wanted() {
    let mut p = Page::new(
        "<!doctype html><div id=e contenteditable=plaintext-only style='white-space:pre-wrap'>a|</div>",
    );
    p.put_marks();
    p.type_in("b\nc").command("a").command("b");
    assert_eq!(p.html(), "[ab\nc]");
    p.board.set_html("<b>x</b>", "x");
    p.command("v");
    assert_eq!(p.html(), "x|");
    assert_eq!(
        p.js("e.isContentEditable + e.contentEditable"),
        "trueplaintext-only"
    );
}

#[test]
fn styles_know_what_can_be_edited() {
    let mut p = Page::new(
        "<style>p{color:red} p:read-write{color:blue}</style><div id=d><p id=a>one</p></div><script>const c = () => getComputedStyle(a).color.replace(/[^0-9,]/g, '')</script>",
    );
    assert_eq!(p.js("c()"), "255,0,0");
    p.js("d.contentEditable = 'plaintext-only'");
    assert_eq!(p.js("c() + a.matches(':read-write')"), "0,0,255true");
    p.js("d.contentEditable = 'inherit'");
    assert_eq!(
        p.js("c() + d.hasAttribute('contenteditable')"),
        "255,0,0false"
    );
    p.js("document.designMode = 'on'");
    assert_eq!(p.js("c()"), "0,0,255");
}

#[test]
fn a_screen_reader_finds_the_text_field() {
    use coggg_engine::access::Role;
    let mut p = Page::edit("<h2>Head</h2><p>text</p>");
    let doc = &p.app.page.as_ref().unwrap().styled.doc.clone();
    let r = p.app.rendering().unwrap();
    let tree = coggg_engine::access::build(doc, &r.styles, &r.layout);
    let field = tree
        .nodes
        .values()
        .find(|n| n.role == Role::MultilineTextInput);
    let field = field.unwrap();
    assert_eq!((field.children.len(), &field.value), (2, &None));
}

#[test]
fn the_whole_page_can_be_edited() {
    let mut p = Page::new("<body><p id=a>one</p><script>document.designMode = 'on'</script>");
    let (x, y) = p.at("a");
    p.click((x + 300.0, y));
    p.type_in("X");
    assert_eq!(p.js("a.textContent + document.designMode"), "oneXon");
}

#[test]
fn a_page_without_scripts_can_be_edited() {
    let net = Fetcher::new();
    let mut p = Page::new("<div id=e contenteditable><p id=a>one</p></div>");
    let _ = net;
    let (x, y) = p.at("a");
    p.click((x + 300.0, y));
    p.type_in(" two");
    let doc = &p.app.page.as_ref().unwrap().styled.doc;
    let e = doc.get_element_by_id("e").unwrap();
    assert_eq!(doc.text_content(e), "one two");
}

#[test]
fn the_caret_is_seen_and_followed() {
    let mut p = Page::edit("<div id=s style='height:60px;overflow:auto'><p>one|</p></div>");
    let (marked, caret) = p.app.page_marks();
    assert!(marked.is_empty());
    let caret = caret.unwrap();
    let (x, y) = p.at("s");
    assert!(caret.x > x + 10.0 && caret.x < x + 60.0, "{caret:?}");
    assert!((caret.y - y).abs() < 40.0);
    assert_eq!(p.app.text_area(), Some(caret));
    p.type_in("\n\n\n\n\n\n\nx");
    assert!(p.js("s.scrollTop").parse::<f32>().unwrap() > 50.0);
    let caret = p.app.page_marks().1.unwrap();
    assert!(caret.y < y + 60.0, "{caret:?}");
    // A field takes the caret away.
    p.js("const i = document.createElement('input'); document.body.append(i); i.focus()");
    assert_eq!(p.app.page_marks().1, None);
}

#[test]
fn ranges_know_where_their_text_is() {
    let mut p = Page::new("<!doctype html><script>1</script><body style='margin:0;font:20px monospace'><p id=a style='margin:0'>one two</p>");
    let v = p.js("const t = a.firstChild, r = document.createRange(), w = (i, j) => { r.setStart(t, i); r.setEnd(t, j); const b = r.getBoundingClientRect(); return [b.left, b.width]; }, all = w(0, 7), two = w(4, 7);
        [Math.abs(two[0] - all[1] * 4 / 7) < 1, Math.abs(two[1] - all[1] * 3 / 7) < 1, all[1] < 200, r.getClientRects().length,
         document.caretRangeFromPoint(two[0] + 1, 10).startOffset, document.caretPositionFromPoint(two[0] + 1, 10).offset].join()");
    assert_eq!(v, "true,true,true,1,4,4");
}

#[test]
fn a_choice_made_is_not_the_one_it_began_with() {
    let mut p = Page::new(
        "<select id=s><option value=1>a<option value=2>b<option id=n selected>n</select><input id=c type=checkbox>",
    );
    assert_eq!(
        p.js("s.options[0].selected = true; [s.selectedIndex, s.value, n.selected, n.defaultSelected, s.querySelectorAll('option[selected]').length, s.querySelector(':checked').value].join()"),
        "0,1,false,true,1,1"
    );
    assert_eq!(
        p.js("document.querySelector('option[selected]').selected = true; c.checked = true; [s.selectedIndex, c.checked, c.hasAttribute('checked'), c.matches(':checked'), c.cloneNode().checked].join()"),
        "2,true,false,true,true"
    );
}

#[test]
fn icons_in_buttons() {
    // Icons that float are in the middle of a button, and one drawing uses a
    // part of another by the page's whole address.
    let mut p = Page::new(
        "<style>button{height:60px;border:0;padding:0} svg{float:left;width:20px;height:20px}</style>
         <button id=b><svg id=i></svg></button><svg style='display:none'><symbol id=k viewBox='0 0 1 1'><path fill=red d='M0 0h1v1h-1z'/></symbol></svg>
         <svg id=u style='float:none;width:20px;height:20px'><use/></svg><script>document.querySelector('use').setAttribute('href', location.href.split('#')[0] + '#k')</script>",
    );
    assert_eq!(
        p.js("i.getBoundingClientRect().top - b.getBoundingClientRect().top"),
        "20"
    );
    let (x, y) = p.at("u");
    let c = headless::frame(&mut p.app, 900, 700);
    let dot = c.pixmap.pixel(x as u32 + 10, y as u32).unwrap();
    assert_eq!((dot.red(), dot.green()), (255, 0));
}

/// Whatever is done to a text, undoing all of it brings back what was there,
/// and redoing it what came of it.
#[test]
fn all_of_it_can_be_undone() {
    let start = [
        "<p>one <b>two</b> three</p><ul><li>a</li><li>b<ul><li>c</li></ul></li></ul><p>four</p>",
        "plain<br>text <i>and <u>more</u></i><div>block</div>tail",
        "<h1>Head</h1><blockquote><p>q1</p><p>q2</p></blockquote><table><tr><td>x</td><td>y</td></tr></table><p><img alt=i> e <a href=x>link</a></p>",
        "<pre>a\nb</pre><ol><li><p>p</p></li></ol>",
        "",
    ];
    let rounds: u32 = std::env::var("EDIT_ROUNDS").map_or(12, |v| v.parse().unwrap());
    let first: u32 = std::env::var("EDIT_FIRST").map_or(0, |v| v.parse().unwrap());
    for round in first..first + rounds {
        let mut p = Page::edit(start[round as usize % start.len()]);
        let mut seed = round.wrapping_mul(2654435761).wrapping_add(12345);
        let mut next = |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % n
        };
        p.js("e.focus(); window.before = e.innerHTML");
        let mut done = Vec::new();
        for _ in 0..14 {
            let (a, b) = (next(1000), next(1000));
            // The caret goes somewhere, or something is marked.
            p.js(&format!(
                "{{ const l = [], w = document.createTreeWalker(e, 5); l.push(e); for (let n; (n = w.nextNode()); ) if (n.nodeType === 3 || !/^(BR|IMG|HR)$/.test(n.nodeName)) l.push(n);
                    const at = (k) => {{ const n = l[k % l.length], m = n.nodeType === 3 ? n.data.length : n.childNodes.length; return [n, (k * 7) % (m + 1)]; }};
                    const x = at({a}), y = {} ? at({b}) : x; getSelection().setBaseAndExtent(...x, ...y); }}",
                next(2)
            ));
            let was = p.js("(() => { const s = getSelection(); return s.anchorNode.nodeName + s.anchorOffset + s.focusNode.nodeName + s.focusOffset; })()");
            const COMMANDS: [&str; 14] = [
                "bold",
                "italic",
                "insertUnorderedList",
                "insertOrderedList",
                "indent",
                "outdent",
                "formatBlock:h2",
                "formatBlock:p",
                "createLink:u",
                "unlink",
                "removeFormat",
                "insertHTML:<p>n1</p><p>n2</p>",
                "insertHTML:<b>k</b>l",
                "insertHorizontalRule",
            ];
            let what = next(20);
            const TEXT: &str = "e.textContent.replace(/\\s/g, '') + getSelection().isCollapsed";
            let text = p.js(TEXT);
            println!("Q {what} at {was} in {}", p.html());
            done.push(format!("{what} at {was}"));
            match what {
                0 => p.type_in("x y"),
                1 => p.press(Key::Enter),
                2 => p.press(Key::Backspace),
                3 => p.press(Key::Delete),
                4 => p.key(Key::Enter, SHIFT),
                5 => p.key(Key::Backspace, WORD),
                n => {
                    let c = COMMANDS[n as usize - 6];
                    let (name, value) = c.split_once(':').unwrap_or((c, ""));
                    let r = p.js(&format!(
                        "try {{ document.execCommand('{name}', false, '{value}') }} catch (e) {{ e.stack }}"
                    ));
                    println!("Q {c}: {r}");
                    assert!(!r.contains("rror"), "round {round}: {r}");
                    &mut p
                }
            };
            // Nothing gets lost on the way, and nothing is where it can't be.
            if (6..=16).contains(&what) || (matches!(what, 1 | 4) && text.ends_with("true")) {
                let now = p.js(TEXT);
                assert_eq!(
                    now.trim_end_matches("false").trim_end_matches("true"),
                    text.trim_end_matches("false").trim_end_matches("true"),
                    "round {round}: {}",
                    p.html()
                );
            }
            let odd = p.js("(e.querySelector('li > li, p p, p div, p ul, p ol, p h2, h2 p, h2 h2, h2 div, h2 ul, ul > p, ol > p, ul > div, ol > div, ul > h2, b > p, i > p, u > p, b > div, i > div, a a') || {}).outerHTML");
            assert_eq!(odd, "undefined", "round {round}: {}", p.html());
        }
        let after = p.js("e.innerHTML");
        let undone = p.js("while (document.queryCommandEnabled('undo')) document.execCommand('undo'); e.innerHTML === before ? 'same' : e.innerHTML");
        assert_eq!(undone, "same", "round {round}: {done:#?}\nafter {after}");
        let again = p.js("while (document.queryCommandEnabled('redo')) document.execCommand('redo'); e.innerHTML");
        assert_eq!(again, after, "round {round}: {done:#?}");
    }
}

#[test]
fn an_editor_in_a_frame() {
    // Many editors edit the whole page of a frame that they write.
    let mut p = Page::served(
        "<iframe id=f style='width:600px;height:200px;border:0'></iframe><script>
         const d = f.contentDocument; d.open(); d.write('<!doctype html><body contenteditable><p>one</p></body>'); d.close();
         const text = () => d.body.innerHTML;</script>",
    );
    let (x, y) = p.at("f");
    p.click((x + 200.0, y - 80.0));
    p.type_in(" two\nthree");
    p.key(Key::Left, SHIFT).command("b");
    assert_eq!(p.js("text()"), "<p>one two</p><p>thre<b>e</b></p>");
    assert_eq!(
        p.js("d.execCommand('italic'); text()"),
        "<p>one two</p><p>thre<b><i>e</i></b></p>"
    );
    p.press(Key::Right);
    let at = p.app.text_area().unwrap();
    assert!(at.x > x + 30.0 && at.y > y - 90.0 && at.y < y, "{at:?}");
}

/// How long a key takes in a long text. Run by hand:
/// `cargo test --release --test editing speed -- --ignored --nocapture`.
#[test]
#[ignore]
fn speed() {
    let text: String = (0..3000)
        .map(|i| format!("<p>Paragraph {i} with <b>some</b> words that go on for a while, as they do in a long text.</p>"))
        .collect();
    let mut p = Page::edit(&text);
    p.js("getSelection().collapse(e.children[5].firstChild, 5); 0");
    let canvas = headless::frame(&mut p.app, 900, 700);
    drop(canvas);
    for (what, key) in [
        ("a letter", Key::Char("x".into())),
        ("Enter", Key::Enter),
        ("Backspace", Key::Backspace),
        ("an arrow", Key::Down),
    ] {
        let mut all = Vec::new();
        for _ in 0..9 {
            let t = std::time::Instant::now();
            p.app.key(key.clone(), PLAIN);
            let a = t.elapsed();
            headless::settle(&mut p.app, &p.net);
            p.app.rendering();
            let _ = p.app.page_marks();
            all.push((t.elapsed(), a));
        }
        all.sort();
        println!("{what}: {:.1?} (the key itself {:.1?})", all[4].0, all[4].1);
    }
}
