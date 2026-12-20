//! v0.5 page text selection and copy, driven through the real UI state
//! headlessly with an in-memory clipboard.

use cognet_browser::{bundled, load_page, Fetcher};
use cognet_shell::app::{BrowserApp, Field, Key, Mods, TOOLBAR_H};
use cognet_shell::clipboard::{Clipboard, MemoryClipboard};
use cognet_shell::headless;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;
use url::Url;

#[derive(Clone, Default)]
struct SharedClipboard(Rc<RefCell<MemoryClipboard>>);

impl Clipboard for SharedClipboard {
    fn get_text(&mut self) -> Option<String> {
        self.0.borrow_mut().get_text()
    }
    fn set_text(&mut self, text: &str) -> bool {
        self.0.borrow_mut().set_text(text)
    }
}

impl SharedClipboard {
    fn text(&self) -> Option<String> {
        self.0.borrow().text.clone()
    }
}

const CMD: Mods = Mods {
    ctrl: false,
    alt: false,
    shift: false,
    meta: true,
};

fn ch(s: &str) -> Key {
    Key::Char(s.into())
}

fn demo(w: f32, h: f32) -> (BrowserApp, Fetcher, SharedClipboard) {
    let fetcher = Fetcher::new();
    let clip = SharedClipboard::default();
    let mut app = BrowserApp::new();
    app.set_clipboard(Box::new(clip.clone()));
    app.set_size(w, h);
    app.navigate_to(Url::parse(bundled::SELECT_DEMO_URL).unwrap());
    headless::settle(&mut app, &fetcher);
    (app, fetcher, clip)
}

/// Document rect of the inline text of element `id` (first line).
fn text_rect(app: &mut BrowserApp, id: &str) -> cognet_engine::Rect {
    let node = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id(id)
        .unwrap();
    let r = app.rendering().unwrap();
    match r.layout.find(node) {
        Some(b) => b.lines[0].fragments[0].rect,
        None => r.layout.inline_rects(node)[0],
    }
}

/// Window point for a document point, scrolling it into view first.
fn win(app: &mut BrowserApp, x: f32, y: f32) -> (f32, f32) {
    let h = app.page_rect().height;
    if y < app.scroll_y + 20.0 || y > app.scroll_y + h - 20.0 {
        app.scroll_y = (y - 150.0).max(0.0);
        app.scroll_by(0.0);
    }
    (x, y - app.scroll_y + TOOLBAR_H)
}

fn pause() {
    // Keep separate clicks from counting as a double-click.
    std::thread::sleep(Duration::from_millis(500));
}

#[test]
fn drag_selects_across_formatting_and_cmd_c_copies_it() {
    let (mut app, f, clip) = demo(1100.0, 900.0);
    let r = text_rect(&mut app, "p-format");
    // From before "across" (10 chars in) to the end of the line.
    let from = win(&mut app, r.x + 10.0 * 8.0 + 2.0, r.y + r.height / 2.0);
    let to = (r.x + 2000.0, from.1);
    headless::drag(&mut app, &f, from, to);
    let t = app.page_selection_text().expect("selection");
    assert!(
        t.contains("bold, emphasis, inline code and a link to the guide"),
        "{t:?}"
    );
    assert!(!t.contains('\n'), "one line: {t:?}");
    // Nothing navigated, though the drag crossed a link.
    assert_eq!(
        app.page.as_ref().unwrap().url.as_str(),
        bundled::SELECT_DEMO_URL
    );
    assert_eq!(app.focused_field(), None);
    app.key(ch("c"), CMD);
    assert_eq!(clip.text().as_deref(), Some(t.as_str()));
    // Highlights are drawn: one or more rects on the paragraph's line.
    let rects = app.page_selection_rects();
    assert!(!rects.is_empty());
    assert!(rects.iter().all(|q| (q.y - r.y).abs() < 30.0));
}

#[test]
fn dragging_across_paragraphs_and_a_code_block_keeps_their_breaks() {
    let (mut app, f, clip) = demo(1100.0, 900.0);
    app.select_all_page();
    app.key(ch("c"), CMD);
    let t = clip.text().unwrap();
    assert!(t.contains("line of text.\n\nA second paragraph"), "{t:?}");
    assert!(
        t.contains("def greet(name):\n    if name:\n        return"),
        "{t:?}"
    );
    assert!(t.contains("Visible start, then visible end."), "{t:?}");
    assert!(!t.contains("screen reader label") && !t.contains("never shown"));
    // A real drag over the whole wrapped paragraph joins its lines.
    let r = text_rect(&mut app, "p-wrap");
    let from = win(&mut app, r.x - 5.0, r.y + 2.0);
    let node = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id("p-wrap")
        .unwrap();
    let last = app
        .rendering()
        .unwrap()
        .layout
        .find(node)
        .unwrap()
        .lines
        .last()
        .unwrap()
        .rect;
    let to = (
        last.right() + 50.0,
        last.y + last.height / 2.0 - app.scroll_y + TOOLBAR_H,
    );
    headless::drag(&mut app, &f, from, to);
    assert_eq!(
        app.page_selection_text().unwrap(),
        "This paragraph is kept narrow so it wraps over several lines. Copied text joins the lines back with single spaces, exactly as the paragraph was written."
    );
}

#[test]
fn focused_fields_keep_their_own_clipboard_behavior() {
    let (mut app, _, clip) = demo(1100.0, 900.0);
    app.select_all_page();
    assert!(app.page_selection_text().is_some());
    // Address bar focused: Cmd+C copies the address, not the page.
    app.key(ch("l"), CMD);
    app.key(ch("c"), CMD);
    assert_eq!(clip.text().as_deref(), Some(bundled::SELECT_DEMO_URL));
    // Cmd+A selects the field's text, not the page.
    app.key(Key::Escape, Mods::default());
    // Find field focused: Cmd+C copies the selected query.
    headless::find(&mut app, "lantern-free query");
    assert_eq!(app.focused_field(), Some(Field::Find));
    app.key(ch("a"), CMD);
    app.key(ch("c"), CMD);
    assert_eq!(clip.text().as_deref(), Some("lantern-free query"));
    // Esc returns focus to the page: Cmd+C copies the page selection again.
    app.key(Key::Escape, Mods::default());
    assert_eq!(app.focused_field(), None);
    app.key(ch("c"), CMD);
    assert!(clip.text().unwrap().starts_with("Select and copy"));
}

#[test]
fn a_click_on_a_link_navigates_and_a_click_elsewhere_clears() {
    let (mut app, f, _) = demo(1100.0, 900.0);
    app.select_all_page();
    // Click on plain text: the selection goes, nothing navigates.
    let r = text_rect(&mut app, "p-second");
    let p = win(&mut app, r.x + 20.0, r.y + 5.0);
    headless::click(&mut app, &f, p.0, p.1);
    assert!(app.page_selection.is_none());
    assert_eq!(
        app.page.as_ref().unwrap().url.as_str(),
        bundled::SELECT_DEMO_URL
    );
    pause();
    // Click on the link: navigates on release.
    let l = text_rect(&mut app, "link");
    let p = win(&mut app, l.x + 10.0, l.y + 5.0);
    app.mouse_move(p.0, p.1);
    app.mouse_down(p.0, p.1);
    assert_eq!(app.take_fetch(), None, "nothing happens on press");
    app.mouse_up();
    headless::settle(&mut app, &f);
    assert_eq!(app.page.as_ref().unwrap().url.path(), "/guide/about.html");
}

#[test]
fn a_drag_that_starts_on_a_link_selects_instead_of_navigating() {
    let (mut app, f, _) = demo(1100.0, 900.0);
    let l = text_rect(&mut app, "link");
    let from = win(&mut app, l.x + 2.0, l.y + 5.0);
    headless::drag(&mut app, &f, from, (from.0 + 60.0, from.1));
    assert_eq!(
        app.page.as_ref().unwrap().url.as_str(),
        bundled::SELECT_DEMO_URL
    );
    let t = app.page_selection_text().unwrap();
    assert!(t.starts_with("a link"), "{t:?}");
}

#[test]
fn inspect_mode_still_selects_elements() {
    let (mut app, f, _) = demo(1280.0, 900.0);
    app.set_inspect(true);
    let r = text_rect(&mut app, "p-second");
    let p = win(&mut app, r.x + 20.0, r.y + 5.0);
    headless::click(&mut app, &f, p.0, p.1);
    let e = app.explanation.as_ref().expect("element selected");
    assert_eq!(e.start_tag, r#"<p id="p-second">"#);
    assert!(app.page_selection.is_none());
    // Clicking a link in Inspect mode selects it and doesn't navigate.
    pause();
    let l = text_rect(&mut app, "link");
    let p = win(&mut app, l.x + 10.0, l.y + 5.0);
    headless::click(&mut app, &f, p.0, p.1);
    assert_eq!(
        app.page.as_ref().unwrap().url.as_str(),
        bundled::SELECT_DEMO_URL
    );
    assert!(app
        .explanation
        .as_ref()
        .unwrap()
        .start_tag
        .contains("id=\"link\""));
}

#[test]
fn double_click_selects_a_word_and_shift_click_extends() {
    let (mut app, _, _) = demo(1100.0, 900.0);
    let r = text_rect(&mut app, "p-second");
    // "A second paragraph": double-click in "second".
    let p = win(&mut app, r.x + 4.0 * 8.0, r.y + 5.0);
    app.mouse_down(p.0, p.1);
    app.mouse_up();
    app.mouse_down(p.0, p.1);
    app.mouse_up();
    assert_eq!(app.page_selection_text().as_deref(), Some("second"));
    pause();
    app.set_shift_held(true);
    let q = (app.page_rect().right() - 30.0, p.1);
    app.mouse_down(q.0, q.1);
    app.mouse_up();
    app.set_shift_held(false);
    let t = app.page_selection_text().unwrap();
    assert!(
        t.starts_with("second paragraph") && t.ends_with("between them."),
        "{t:?}"
    );
}

#[test]
fn shift_click_extends_from_a_plain_click() {
    let (mut app, _, _) = demo(1100.0, 900.0);
    let r = text_rect(&mut app, "p-second");
    let end = (app.page_rect().right() - 30.0, r.y + 5.0);

    // Shift+click with no earlier click selects nothing.
    let q = win(&mut app, end.0, end.1);
    app.set_shift_held(true);
    app.mouse_down(q.0, q.1);
    app.mouse_up();
    app.set_shift_held(false);
    assert_eq!(app.page_selection_text(), None);
    pause();

    // A plain click before "A second paragraph" selects nothing by itself...
    let p = win(&mut app, r.x + 1.0, r.y + 5.0);
    app.mouse_down(p.0, p.1);
    app.mouse_up();
    assert_eq!(app.page_selection_text(), None);
    pause();

    // ...and Shift+click then selects from there.
    let q = win(&mut app, end.0, end.1);
    app.set_shift_held(true);
    app.mouse_down(q.0, q.1);
    app.mouse_up();
    app.set_shift_held(false);
    assert_eq!(
        app.page_selection_text().as_deref(),
        Some("A second paragraph: copying both keeps a blank line between them.")
    );
    pause();

    // A second Shift+click keeps the same start.
    let s = text_rect(&mut app, "p-second");
    let mid = win(&mut app, s.x + 4.0 * 8.0, s.y + 5.0);
    app.set_shift_held(true);
    app.mouse_down(mid.0, mid.1);
    app.mouse_up();
    app.set_shift_held(false);
    let t = app.page_selection_text().unwrap();
    assert!(t.starts_with("A s") && t.len() < 12, "{t:?}");
}

#[test]
fn highlights_follow_scroll_resize_and_image_reflow() {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::new();
    app.set_size(1100.0, 700.0);
    app.navigate_to(Url::parse(bundled::SELECT_DEMO_URL).unwrap());
    let (g, u) = app.take_fetch().unwrap();
    app.finish_load(g, load_page(&fetcher, &u));
    // Select "The selection stays" while the photo is still loading.
    let r = text_rect(&mut app, "p-after");
    let from = win(&mut app, r.x - 3.0, r.y + 5.0);
    // Drag by hand: headless::drag would also finish the image loads.
    app.mouse_move(from.0, from.1);
    app.mouse_down(from.0, from.1);
    app.mouse_move(from.0 + 60.0, from.1);
    app.mouse_move(r.x + 19.0 * 8.5, from.1);
    app.mouse_up();
    let text = app.page_selection_text().unwrap();
    assert!(text.starts_with("The selection"), "{text:?}");
    let y0 = app.page_selection_rects()[0].y;
    // The photo arrives and pushes the paragraph down: same text, lower
    // highlight.
    let (ig, jobs) = app.take_image_jobs().unwrap();
    let mut loader = cognet_browser::ImageLoader::new(fetcher.clone(), Default::default());
    for j in jobs {
        let st = loader.load(&j.url);
        app.finish_image(ig, &j.url, st);
    }
    app.rendering();
    assert_eq!(app.page_selection_text().unwrap(), text);
    let y1 = app.page_selection_rects()[0].y;
    assert!(y1 > y0 + 150.0, "{y0} → {y1}");
    // Resize: same text again, highlight on the new boxes.
    app.set_size(600.0, 700.0);
    app.rendering();
    assert_eq!(app.page_selection_text().unwrap(), text);
    let rect = app.page_selection_rects()[0];
    let node = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id("p-after")
        .unwrap();
    let line = app.rendering().unwrap().layout.find(node).unwrap().lines[0].rect;
    assert!((rect.y - line.y).abs() < line.height);
    // Scroll: the highlight is drawn at document y minus the scroll.
    app.scroll_y = (rect.y - 200.0).max(0.0);
    app.scroll_by(0.0);
    let canvas = headless::frame(&mut app, 600, 700);
    let wy = (rect.y - app.scroll_y + TOOLBAR_H + rect.height / 2.0) as u32;
    let wx = (rect.x + 2.0) as u32;
    let px = canvas.pixmap.pixel(wx, wy).unwrap().demultiply();
    // Blue tint over the white card.
    assert!(px.blue() > px.red() + 20, "{px:?} at {wx},{wy}");
}

#[test]
fn navigating_to_another_document_clears_the_selection() {
    let (mut app, f, clip) = demo(1100.0, 900.0);
    app.select_all_page();
    assert!(app.page_selection.is_some());
    headless::type_address(&mut app, &f, "cognet://demo/find.html");
    assert!(app.page_selection.is_none());
    assert!(app.page_selection_rects().is_empty());
    // Back to the demo: still nothing selected there.
    app.press(cognet_shell::app::Button::Back);
    headless::settle(&mut app, &f);
    assert!(app.page_selection.is_none());
    // Cmd+C with nothing selected leaves the clipboard alone.
    app.key(ch("c"), CMD);
    assert_eq!(clip.text(), None);
}

#[test]
fn cmd_w_asks_to_close_the_window() {
    let (mut app, _, _) = demo(800.0, 600.0);
    assert!(!app.quit_requested);
    app.key(ch("w"), CMD);
    assert!(app.quit_requested);
}
