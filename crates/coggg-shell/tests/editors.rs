//! Three editors that others wrote, used as a person would: with the mouse,
//! the keyboard, an input method and the clipboard. They aren't part of
//! CoGgg: `scripts/get-editors.sh FOLDER` fetches and builds them, and
//! `COGGG_EDITORS=FOLDER cargo test --test editors` tries them. Without the
//! folder there is nothing to do here.

use coggg_browser::Fetcher;
use coggg_shell::app::{BrowserApp, Key, Mods};
use coggg_shell::headless;
use url::Url;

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
const BOTH: Mods = Mods {
    ctrl: true,
    ..SHIFT
};

struct Page {
    app: BrowserApp,
    net: Fetcher,
    name: &'static str,
}

impl Page {
    fn open(name: &'static str) -> Option<Page> {
        let folder = std::env::var("COGGG_EDITORS").ok()?;
        let path = std::path::Path::new(&folder).join(format!("{name}.html"));
        let net = Fetcher::new();
        let mut app = BrowserApp::with_fetcher(net.clone());
        app.set_size(900.0, 700.0);
        app.navigate_to(Url::from_file_path(path.canonicalize().ok()?).unwrap());
        headless::settle(&mut app, &net);
        let mut p = Page { app, net, name };
        p.rest();
        Some(p)
    }

    fn rest(&mut self) {
        headless::settle(&mut self.app, &self.net);
        headless::wait(&mut self.app, &self.net, 30.0);
        let log = &self.app.page.as_ref().unwrap().sheet_log;
        let wrong: Vec<_> = log.iter().filter(|l| l.contains("rror")).collect();
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// What is done now is undone by itself.
    fn later(&mut self) {
        std::thread::sleep(std::time::Duration::from_millis(1100));
        self.rest();
    }

    fn js(&mut self, code: &str) -> String {
        self.app.eval_script(code)
    }

    fn key(&mut self, key: Key, mods: Mods) {
        self.app.key(key, mods);
        self.rest();
    }

    fn command(&mut self, k: &str) {
        self.key(Key::Char(k.into()), CTRL);
    }

    fn write(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                ' ' => self.key(Key::Space, PLAIN),
                '\n' => self.key(Key::Enter, PLAIN),
                c => self.key(Key::Char(c.into()), PLAIN),
            };
        }
    }

    /// Mark the last `n` letters before the caret.
    fn mark(&mut self, n: usize) {
        for _ in 0..n {
            self.key(Key::Left, SHIFT);
        }
    }

    fn click(&mut self, find: &str, across: f32, down: f32) {
        let r = self.js(&format!(
            "(() => {{ const r = document.querySelector('{find}').getBoundingClientRect(); return [r.left + r.width * {across}, r.top + r.height * {down}].join(); }})()"
        ));
        let at: Vec<f32> = r.split(',').map(|v| v.parse().unwrap()).collect();
        let pr = self.app.page_rect();
        let (x, y) = (pr.x + at[0], pr.y + at[1]);
        self.app.mouse_move(x, y);
        self.app.mouse_down(x, y);
        self.app.mouse_up();
        self.rest();
    }

    #[track_caller]
    fn holds(&mut self, what: &str) {
        self.rest();
        let v = self.js("model()");
        if std::env::var("COGGG_EDITORS_SHOW").is_ok() {
            let shown = self.js("(document.querySelector('.ql-editor, .ProseMirror, trix-editor, [contenteditable]')).innerHTML");
            println!("{}: {v}\n    wanted {what}\n    shown {shown}", self.name);
            return;
        }
        assert_eq!(v, what, "{}", self.name);
    }

    fn picture(&mut self) {
        if let Ok(to) = std::env::var("COGGG_EDITORS_SHOW") {
            let c = headless::frame(&mut self.app, 900, 700);
            let to = format!("{to}/{}.png", self.name);
            c.pixmap.save_png(std::path::Path::new(&to)).unwrap();
        }
    }
}

#[test]
fn prosemirror() {
    let Some(mut p) = Page::open("pm") else {
        return;
    };
    p.holds(r#"doc(paragraph("First paragraph"))"#);
    p.click(".ProseMirror p", 0.9, 0.5);
    p.write(" and more");
    p.holds(r#"doc(paragraph("First paragraph and more"))"#);
    p.write("\nSecond");
    p.holds(r#"doc(paragraph("First paragraph and more"), paragraph("Second"))"#);
    p.mark(3);
    p.command("b");
    p.holds(r#"doc(paragraph("First paragraph and more"), paragraph("Sec", strong("ond")))"#);
    p.key(Key::Right, PLAIN);
    p.write("\n- one\ntwo\n\nend");
    p.holds(r#"doc(paragraph("First paragraph and more"), paragraph("Sec", strong("ond")), bullet_list(list_item(paragraph("one")), list_item(paragraph("two"))), paragraph("end"))"#);
    // An empty paragraph after a list becomes an item of it, then a part of
    // the one before.
    for _ in 0..6 {
        p.key(Key::Backspace, PLAIN);
    }
    p.holds(r#"doc(paragraph("First paragraph and more"), paragraph("Sec", strong("ond")), bullet_list(list_item(paragraph("one")), list_item(paragraph("two"))))"#);
    for t in ["न", "नम", "नमस्ते"] {
        p.app.set_preedit(Some(t.into()));
        p.rest();
    }
    p.app.set_preedit(Some(String::new()));
    p.app.text_input("नमस्ते");
    p.write("!");
    p.holds(r#"doc(paragraph("First paragraph and more"), paragraph("Sec", strong("ond")), bullet_list(list_item(paragraph("one")), list_item(paragraph("twoनमस्ते!"))))"#);
    p.key(Key::Home, CTRL);
    p.key(Key::End, BOTH);
    p.command("c");
    p.key(Key::Right, PLAIN);
    p.later();
    p.command("v");
    p.picture();
    p.holds(r#"doc(paragraph("First paragraph and more"), paragraph("Sec", strong("ond")), bullet_list(list_item(paragraph("one")), list_item(paragraph("twoनमस्ते!First paragraph and more"), paragraph("Sec", strong("ond")), bullet_list(list_item(paragraph("one")), list_item(paragraph("twoनमस्ते!"))))))"#);
    p.command("z");
    p.holds(r#"doc(paragraph("First paragraph and more"), paragraph("Sec", strong("ond")), bullet_list(list_item(paragraph("one")), list_item(paragraph("twoनमस्ते!"))))"#);
}

#[test]
fn quill() {
    let Some(mut p) = Page::open("quill") else {
        return;
    };
    p.holds("<p>First paragraph</p>");
    p.click(".ql-editor p", 0.9, 0.5);
    p.write(" and more");
    p.holds("<p>First paragraph and more</p>");
    p.write("\nSecond");
    p.mark(3);
    p.command("b");
    p.holds("<p>First paragraph and more</p><p>Sec<strong>ond</strong></p>");
    p.key(Key::Right, PLAIN);
    p.command("b");
    p.write("\n");
    p.click(".ql-list[value=bullet]", 0.5, 0.5);
    p.write("one\ntwo\n\nend");
    p.holds("<p>First paragraph and more</p><p>Sec<strong>ond</strong></p><ul><li>one</li><li>two</li></ul><p>end</p>");
    for _ in 0..4 {
        p.key(Key::Backspace, PLAIN);
    }
    p.holds("<p>First paragraph and more</p><p>Sec<strong>ond</strong></p><ul><li>one</li><li>two</li></ul>");
    for t in ["न", "नम", "नमस्ते"] {
        p.app.set_preedit(Some(t.into()));
        p.rest();
    }
    p.app.set_preedit(Some(String::new()));
    p.app.text_input("नमस्ते");
    p.write("!");
    p.holds("<p>First paragraph and more</p><p>Sec<strong>ond</strong></p><ul><li>one</li><li>twoनमस्ते!</li></ul>");
    p.command("a");
    p.command("c");
    p.key(Key::Right, PLAIN);
    p.write("\n\n");
    p.later();
    p.command("v");
    p.picture();
    p.holds("<p>First paragraph and more</p><p>Sec<strong>ond</strong></p><ul><li>one</li><li>twoनमस्ते!</li></ul><p>First paragraph and more</p><p>Sec<strong>ond</strong></p><ul><li>one</li><li>twoनमस्ते!</li></ul><p></p>");
    p.command("z");
    p.holds("<p>First paragraph and more</p><p>Sec<strong>ond</strong></p><ul><li>one</li><li>twoनमस्ते!</li></ul><p></p>");
}

#[test]
fn lexical() {
    let Some(mut p) = Page::open("lex") else {
        return;
    };
    p.click("#editor", 0.5, 0.5);
    p.write("First paragraph and more\nSecond");
    p.holds("<p>First paragraph and more</p><p>Second</p>");
    p.mark(3);
    p.command("b");
    p.holds("<p>First paragraph and more</p><p>Sec<b><strong>ond</strong></b></p>");
    p.key(Key::Right, PLAIN);
    p.click("#bold", 0.5, 0.5);
    p.write("\n");
    p.click("#list", 0.5, 0.5);
    p.write("one\ntwo\n\nend");
    p.holds("<p>First paragraph and more</p><p>Sec<b><strong>ond</strong></b></p><ul><li>one</li><li>two</li></ul><p>end</p>");
    for _ in 0..4 {
        p.key(Key::Backspace, PLAIN);
    }
    p.holds("<p>First paragraph and more</p><p>Sec<b><strong>ond</strong></b></p><ul><li>one</li><li>two</li></ul>");
    for t in ["न", "नम", "नमस्ते"] {
        p.app.set_preedit(Some(t.into()));
        p.rest();
    }
    p.app.set_preedit(Some(String::new()));
    p.app.text_input("नमस्ते");
    p.write("!");
    p.holds("<p>First paragraph and more</p><p>Sec<b><strong>ond</strong></b></p><ul><li>one</li><li>twoनमस्ते!</li></ul>");
    p.command("a");
    p.command("c");
    p.key(Key::Right, PLAIN);
    p.write("\n\n");
    p.later();
    p.command("v");
    p.picture();
    p.holds("<p>First paragraph and more</p><p>Sec<b><strong>ond</strong></b></p><ul><li>one</li><li>twoनमस्ते!</li></ul><p>First paragraph and more</p><p>Sec<b><strong>ond</strong></b></p><ul><li>one</li><li>twoनमस्ते!</li></ul>");
    p.command("z");
    p.holds("<p>First paragraph and more</p><p>Sec<b><strong>ond</strong></b></p><ul><li>one</li><li>twoनमस्ते!</li></ul><p><br></p>");
}

#[test]
fn trix() {
    let Some(mut p) = Page::open("trix") else {
        return;
    };
    p.click("trix-editor", 0.9, 0.3);
    p.write(" and more\nSecond");
    p.holds("<div>First paragraph and more<br>Second</div>");
    p.mark(3);
    p.command("b");
    p.holds("<div>First paragraph and more<br>Sec<strong>ond</strong></div>");
    p.key(Key::Right, PLAIN);
    p.write("x");
    p.key(Key::Backspace, PLAIN);
    p.holds("<div>First paragraph and more<br>Sec<strong>ond</strong></div>");
    p.command("z");
    p.picture();
}

/// How long a letter takes in a long text of these editors.
#[test]
#[ignore]
fn speed() {
    for (name, fill) in [
        ("pm", "{ const {schema, tr} = view.state, l = []; for (let i = 0; i < 1000; i++) l.push(schema.nodes.paragraph.create(null, schema.text('Paragraph ' + i + ' with words that go on for a while, as they do.'))); view.dispatch(tr.insert(0, l)); view.focus(); } 0"),
        ("quill", "quill.setText('A paragraph with words that go on for a while, as they do.\\n'.repeat(1000)); quill.setSelection(30, 0); 0"),
    ] {
        let Some(mut p) = Page::open(name) else {
            return;
        };
        p.js(fill);
        p.rest();
        let mut all = Vec::new();
        for _ in 0..9 {
            let t = std::time::Instant::now();
            p.app.key(Key::Char("x".into()), PLAIN);
            headless::settle(&mut p.app, &p.net);
            p.app.rendering();
            let _ = p.app.page_marks();
            all.push(t.elapsed());
        }
        all.sort();
        println!("{name}: a letter {:.1?}", all[4]);
    }
}
