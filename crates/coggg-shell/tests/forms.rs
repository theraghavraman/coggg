//! Forms in the shell (CoGgg 0.9): clicking, typing, Tab, ticking boxes,
//! the drop-down list, required fields and submitting, driven headlessly
//! against the bundled forms demo and its echo page.

use coggg_browser::{bundled::FORMS_DEMO_URL, Fetcher};
use coggg_shell::app::{BrowserApp, Key, Mods};
use coggg_shell::headless;
use url::Url;

fn app() -> (BrowserApp, Fetcher) {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(1000.0, 1400.0);
    app.navigate_to(Url::parse(FORMS_DEMO_URL).unwrap());
    headless::settle(&mut app, &fetcher);
    (app, fetcher)
}

/// Window point at the middle of an element.
fn center(app: &mut BrowserApp, id: &str) -> (f32, f32) {
    let node = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id(id)
        .unwrap_or_else(|| panic!("#{id}"));
    center_of(app, node)
}

fn center_of(app: &mut BrowserApp, node: coggg_engine::NodeId) -> (f32, f32) {
    let pr = app.page_rect();
    let scroll = app.scroll_y;
    let r = app.rendering().unwrap();
    let b = match r.layout.find(node) {
        Some(b) => b.dims.border_box(),
        None => r.layout.inline_rects(node)[0],
    };
    (
        pr.x + b.x + b.width / 2.0,
        pr.y + b.y - scroll + b.height / 2.0,
    )
}

fn click(app: &mut BrowserApp, f: &Fetcher, id: &str) {
    let (x, y) = center(app, id);
    headless::click(app, f, x, y);
}

fn value(app: &BrowserApp, id: &str) -> String {
    let doc = &app.page.as_ref().unwrap().styled.doc;
    coggg_engine::forms::value(doc, doc.get_element_by_id(id).unwrap())
}

fn checked(app: &BrowserApp, id: &str) -> bool {
    let doc = &app.page.as_ref().unwrap().styled.doc;
    coggg_engine::forms::is_checked(doc, doc.get_element_by_id(id).unwrap())
}

fn sent(app: &BrowserApp) -> String {
    let doc = &app.page.as_ref().unwrap().styled.doc;
    doc.text_content(doc.get_element_by_id("sent").unwrap())
}

#[test]
fn typing_and_tab_then_enter_submits_with_get() {
    let (mut app, f) = app();
    let doc_q = |app: &BrowserApp| {
        let d = &app.page.as_ref().unwrap().styled.doc;
        d.descendants(d.root())
            .into_iter()
            .find(|&n| d.element(n).and_then(|e| e.attr("name")) == Some("q"))
            .unwrap()
    };
    // Tab goes through the links before the first field, and then there.
    for _ in 0..20 {
        headless::press_key(&mut app, &f, "Tab").unwrap();
        if app.focused_control().is_some() {
            break;
        }
    }
    assert_eq!(app.focused_control(), Some(doc_q(&app)));
    headless::type_text(&mut app, &f, "cats & dogs");
    headless::press_key(&mut app, &f, "Backspace").unwrap();
    headless::type_text(&mut app, &f, "s");
    headless::press_key(&mut app, &f, "Enter").unwrap();
    let url = app.page.as_ref().unwrap().url.to_string();
    assert_eq!(url, "coggg://demo/echo?q=cats+%26+dogs");
    assert!(sent(&app).contains("cats & dogs"));
}

#[test]
fn required_field_stops_the_submit_until_filled() {
    let (mut app, f) = app();
    let submit = {
        let d = &app.page.as_ref().unwrap().styled.doc;
        d.descendants(d.root())
            .into_iter()
            .find(|&n| d.element(n).and_then(|e| e.attr("value")) == Some("Create account"))
            .unwrap()
    };
    let press_submit = |app: &mut BrowserApp, f: &Fetcher| {
        let (x, y) = center_of(app, submit);
        headless::click(app, f, x, y);
    };
    press_submit(&mut app, &f);
    assert_eq!(app.status_text(), "Please fill out this field.");
    assert_eq!(
        app.focused_control(),
        app.page
            .as_ref()
            .unwrap()
            .styled
            .doc
            .get_element_by_id("name")
    );
    headless::type_text(&mut app, &f, "Ada");
    // Untick the newsletter by its label, tick the rules box itself,
    // choose Phone.
    click(&mut app, &f, "terms");
    assert!(checked(&app, "terms"));
    let phone = {
        let d = &app.page.as_ref().unwrap().styled.doc;
        d.descendants(d.root())
            .into_iter()
            .find(|&n| d.element(n).and_then(|e| e.attr("value")) == Some("phone"))
            .unwrap()
    };
    let (x, y) = center_of(&mut app, phone);
    headless::click(&mut app, &f, x, y);
    // The drop-down: open it, go down one (to Team) and choose.
    click(&mut app, &f, "plan");
    headless::press_key(&mut app, &f, "Down").unwrap();
    headless::press_key(&mut app, &f, "Enter").unwrap();
    assert_eq!(value(&app, "plan"), "team");
    click(&mut app, &f, "bio");
    headless::type_text(&mut app, &f, "one");
    headless::press_key(&mut app, &f, "Enter").unwrap();
    headless::type_text(&mut app, &f, "two");
    assert_eq!(value(&app, "bio"), "one\ntwo");
    press_submit(&mut app, &f);
    let page = app.page.as_ref().unwrap();
    assert_eq!(page.url.as_str(), "coggg://demo/echo");
    assert_eq!(page.title, "Form received (POST)");
    let s = sent(&app);
    for want in ["Ada", "team", "phone", "terms", "one\ntwo", "demo"] {
        assert!(s.contains(want), "{want} missing from {s:?}");
    }
}

#[test]
fn reset_restores_the_page_state_and_clicks_outside_blur() {
    let (mut app, f) = app();
    click(&mut app, &f, "email");
    app.key(
        Key::Char("a".into()),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    headless::type_text(&mut app, &f, "new@example.com");
    assert_eq!(value(&app, "email"), "new@example.com");
    click(&mut app, &f, "terms");
    let reset = {
        let d = &app.page.as_ref().unwrap().styled.doc;
        d.descendants(d.root())
            .into_iter()
            .find(|&n| d.element(n).and_then(|e| e.attr("type")) == Some("reset"))
            .unwrap()
    };
    let (x, y) = center_of(&mut app, reset);
    headless::click(&mut app, &f, x, y);
    assert_eq!(value(&app, "email"), "ada@example.com");
    assert!(!checked(&app, "terms"));
    // A click on plain page background drops focus.
    headless::click(&mut app, &f, 950.0, 600.0);
    assert_eq!(app.focused_control(), None);
}
