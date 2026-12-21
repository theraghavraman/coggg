//! Page JavaScript in the shell (Cognet 2.0), driven like a user would.

use cognet_browser::Fetcher;
use cognet_shell::app::BrowserApp;
use cognet_shell::headless;

fn open(addr: &str) -> (BrowserApp, Fetcher) {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(1000.0, 1400.0);
    headless::type_address(&mut app, &fetcher, addr);
    (app, fetcher)
}

/// Window point at the centre of the element with `id`.
fn center(app: &mut BrowserApp, id: &str) -> (f32, f32) {
    let node = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id(id)
        .unwrap_or_else(|| panic!("no #{id}"));
    let pr = app.page_rect();
    let r = app.rendering().unwrap();
    let b = match r.layout.find(node) {
        Some(b) => b.dims.border_box(),
        None => r.layout.inline_rects(node)[0],
    };
    (pr.x + b.x + b.width / 2.0, pr.y + b.y + b.height / 2.0)
}

fn text(app: &BrowserApp, id: &str) -> String {
    let doc = &app.page.as_ref().unwrap().styled.doc;
    doc.text_content(doc.get_element_by_id(id).unwrap())
}

#[test]
fn clicks_run_page_handlers() {
    let (mut app, f) = open("cognet://demo/script.html");
    assert!(app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id("nojs")
        .is_none());
    let (x, y) = center(&mut app, "plus");
    headless::click(&mut app, &f, x, y);
    headless::click(&mut app, &f, x, y);
    assert_eq!(text(&app, "count"), "2");
    let (x, y) = center(&mut app, "minus");
    headless::click(&mut app, &f, x, y);
    assert_eq!(text(&app, "count"), "1");
}

#[test]
fn a_script_can_handle_a_form_and_cancel_its_submission() {
    let (mut app, f) = open("cognet://demo/script.html");
    let (x, y) = center(&mut app, "todo-text");
    headless::click(&mut app, &f, x, y);
    headless::type_text(&mut app, &f, "buy milk");
    headless::press_key(&mut app, &f, "Enter").unwrap();
    assert_eq!(
        app.page.as_ref().unwrap().url.as_str(),
        "cognet://demo/script.html",
        "the script's preventDefault keeps the page"
    );
    assert_eq!(text(&app, "todos"), "buy milk");
    assert!(text(&app, "todo-count").starts_with("1 of 1"));
    // A bad email is stopped with a message.
    let (x, y) = center(&mut app, "email");
    headless::click(&mut app, &f, x, y);
    headless::type_text(&mut app, &f, "not-an-email");
    let (x, y) = center(&mut app, "send");
    headless::click(&mut app, &f, x, y);
    assert_eq!(
        app.page.as_ref().unwrap().url.as_str(),
        "cognet://demo/script.html"
    );
    assert!(text(&app, "msg").contains("doesn't look like"));
}

#[test]
fn timers_advance_and_scripts_can_be_turned_off() {
    let (mut app, _f) = open("cognet://demo/script.html");
    app.advance_script_clock(1000.0);
    app.advance_script_clock(1000.0);
    assert_eq!(text(&app, "clock"), "2");

    let fetcher = Fetcher::new();
    let mut off = BrowserApp::with_fetcher(fetcher.clone());
    off.set_javascript(false);
    off.set_size(1000.0, 800.0);
    headless::type_address(&mut off, &fetcher, "cognet://demo/script.html");
    assert!(off
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id("nojs")
        .is_some());
}

#[test]
fn eval_and_title_changes() {
    let (mut app, f) = open("cognet://demo/script.html");
    assert_eq!(app.eval_script("document.title = 'Renamed'; 1 + 1"), "2");
    headless::settle(&mut app, &f);
    assert_eq!(app.window_title(), "Renamed - Cognet");
    // A script error is kept, not fatal.
    app.eval_script("throw new Error('oops')");
    let (_, errors) = app.script_console();
    assert!(errors.iter().any(|e| e.contains("oops")), "{errors:?}");
}
