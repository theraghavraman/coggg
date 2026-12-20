//! v0.4 usability: address bar editing and clipboard, find in page, and
//! navigation edge cases. Everything runs headlessly on the bundled demo
//! with an in-memory clipboard, so it is deterministic and offline.

use cognet_browser::{bundled, load_page, Fetcher};
use cognet_shell::app::{BrowserApp, Button, Field, Key, Mods, TOOLBAR_H};
use cognet_shell::clipboard::{Clipboard, MemoryClipboard};
use cognet_shell::headless;
use std::cell::RefCell;
use std::rc::Rc;
use url::Url;

/// A clipboard the test can look at after the app used it.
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
    fn put(&self, s: &str) {
        self.0.borrow_mut().text = Some(s.to_string());
    }
}

fn app_at(url: &str, w: f32, h: f32) -> (BrowserApp, Fetcher, SharedClipboard) {
    let fetcher = Fetcher::new();
    let clip = SharedClipboard::default();
    let mut app = BrowserApp::new();
    app.set_clipboard(Box::new(clip.clone()));
    app.set_size(w, h);
    app.navigate_to(Url::parse(url).unwrap());
    headless::settle(&mut app, &fetcher);
    (app, fetcher, clip)
}

const CMD: Mods = Mods {
    ctrl: false,
    alt: false,
    shift: false,
    meta: true,
};
const CTRL: Mods = Mods {
    ctrl: true,
    alt: false,
    shift: false,
    meta: false,
};
const SHIFT: Mods = Mods {
    ctrl: false,
    alt: false,
    shift: true,
    meta: false,
};
const ALT: Mods = Mods {
    ctrl: false,
    alt: true,
    shift: false,
    meta: false,
};
const NONE: Mods = Mods {
    ctrl: false,
    alt: false,
    shift: false,
    meta: false,
};

fn ch(s: &str) -> Key {
    Key::Char(s.into())
}

fn with(m: Mods, shift: bool) -> Mods {
    Mods { shift, ..m }
}

// ------------------------------------------------------------ address bar

#[test]
fn cmd_and_ctrl_shortcuts_edit_the_address_bar() {
    for primary in [CMD, CTRL] {
        let (mut app, f, clip) = app_at(bundled::DEMO_URL, 1200.0, 800.0);
        // Cmd+L / Ctrl+L focuses the field with everything selected.
        app.key(ch("l"), primary);
        assert_eq!(app.focused_field(), Some(Field::Address));
        assert!(app.address.all_selected());
        // Copy puts the address on the clipboard and keeps the text.
        app.key(ch("c"), primary);
        assert_eq!(clip.text().as_deref(), Some("cognet://demo/index.html"));
        assert_eq!(app.address.text, "cognet://demo/index.html");
        // Shift+Left x10 selects "index.html"; Cut removes it.
        app.key(Key::Right, NONE);
        for _ in 0..10 {
            app.key(Key::Left, SHIFT);
        }
        assert_eq!(app.address.selected_text(), Some("index.html"));
        app.key(ch("x"), primary);
        assert_eq!(clip.text().as_deref(), Some("index.html"));
        assert_eq!(app.address.text, "cognet://demo/");
        // Typing with the shortcut modifier held never inserts text.
        app.key(ch("q"), primary);
        assert_eq!(app.address.text, "cognet://demo/");
        // Paste puts it back; Cmd+A selects all; Enter navigates.
        app.key(ch("v"), primary);
        assert_eq!(app.address.text, "cognet://demo/index.html");
        app.key(ch("a"), primary);
        assert!(app.address.all_selected());
        app.key(ch("x"), primary);
        assert_eq!(app.address.text, "");
        clip.put("cognet://demo/guide/about.html");
        app.key(ch("v"), primary);
        app.key(Key::Enter, NONE);
        headless::settle(&mut app, &f);
        assert_eq!(
            app.page.as_ref().unwrap().url.as_str(),
            "cognet://demo/guide/about.html"
        );
        assert_eq!(app.focused_field(), None);
    }
}

#[test]
fn pasted_urls_are_trimmed() {
    let (mut app, f, clip) = app_at(bundled::DEMO_URL, 1200.0, 800.0);
    clip.put("\n   cognet://demo/guide/\n   next.html   \t\n");
    app.key(ch("l"), CMD);
    app.key(ch("v"), CMD);
    assert_eq!(app.address.text, "cognet://demo/guide/next.html");
    app.key(Key::Enter, NONE);
    headless::settle(&mut app, &f);
    assert_eq!(app.page.as_ref().unwrap().url.path(), "/guide/next.html");
}

#[test]
fn caret_movement_follows_platform_conventions() {
    let (mut app, _, _) = app_at(bundled::DEMO_URL, 1200.0, 800.0);
    app.key(ch("l"), CMD);
    app.key(Key::Right, NONE); // collapse to the end
    let len = app.address.text.len();
    assert_eq!(app.address.cursor, len);
    // Option+Left: one word back ("html").
    app.key(Key::Left, ALT);
    assert_eq!(&app.address.text[app.address.cursor..], "html");
    // Ctrl+Left does the same on Windows and Linux.
    app.key(Key::Left, CTRL);
    assert_eq!(&app.address.text[app.address.cursor..], "index.html");
    // Cmd+Left / Cmd+Right jump to the ends; Shift extends.
    app.key(Key::Left, CMD);
    assert_eq!(app.address.cursor, 0);
    app.key(Key::Right, with(CMD, true));
    assert!(app.address.all_selected());
    // Option+Shift+Left from the end selects the last word.
    app.key(Key::Right, NONE);
    app.key(Key::Left, with(ALT, true));
    assert_eq!(app.address.selected_text(), Some("html"));
    // Home/End and Up/Down move to the ends too.
    app.key(Key::Home, NONE);
    assert_eq!(app.address.cursor, 0);
    app.key(Key::Down, NONE);
    assert_eq!(app.address.cursor, len);
    // Option+Backspace deletes a word, Cmd+Backspace to the start.
    app.key(Key::Backspace, ALT);
    assert_eq!(app.address.text, "cognet://demo/index.");
    app.key(Key::Left, NONE);
    app.key(Key::Backspace, CMD);
    assert_eq!(app.address.text, ".");
    // Esc puts the page address back and leaves the field.
    app.key(Key::Escape, NONE);
    assert_eq!(app.address.text, "cognet://demo/index.html");
    assert_eq!(app.focused_field(), None);
}

#[test]
fn editing_keys_stay_in_the_field_and_page_keys_stay_out() {
    let (mut app, f, clip) = app_at(bundled::DEMO_URL, 1200.0, 800.0);
    headless::type_address(&mut app, &f, "cognet://demo/guide/about.html");
    assert_eq!(app.nav.history.entries().len(), 2);
    // In the field, Option+Left moves the caret; it doesn't go Back.
    app.key(ch("l"), CMD);
    app.key(Key::Left, ALT);
    headless::settle(&mut app, &f);
    assert_eq!(app.page.as_ref().unwrap().url.path(), "/guide/about.html");
    // Backspace edits; it doesn't go Back either.
    app.key(Key::Backspace, NONE);
    headless::settle(&mut app, &f);
    assert_eq!(app.page.as_ref().unwrap().url.path(), "/guide/about.html");
    app.key(Key::Escape, NONE);
    // With no field focused and nothing selected, Cmd+C leaves the
    // clipboard alone (v0.5: Cmd+A then selects the page text, and Cmd+C
    // copies it). Option+Left goes Back.
    clip.put("untouched");
    app.key(ch("c"), CMD);
    assert_eq!(clip.text().as_deref(), Some("untouched"));
    app.key(ch("a"), CMD);
    assert_eq!(app.focused_field(), None);
    app.key(ch("c"), CMD);
    assert!(
        clip.text().unwrap().starts_with("Guide"),
        "{:?}",
        clip.text()
    );
    clip.put("untouched");
    app.page_selection = None;
    app.key(Key::Left, ALT);
    headless::settle(&mut app, &f);
    assert_eq!(app.page.as_ref().unwrap().url.path(), "/index.html");
    // Cmd+] goes Forward, Cmd+[ Back.
    app.key(ch("]"), CMD);
    headless::settle(&mut app, &f);
    assert_eq!(app.page.as_ref().unwrap().url.path(), "/guide/about.html");
    app.key(ch("["), CMD);
    headless::settle(&mut app, &f);
    assert_eq!(app.page.as_ref().unwrap().url.path(), "/index.html");
    // Selecting text never copies it by itself.
    app.key(ch("l"), CMD);
    assert_eq!(clip.text().as_deref(), Some("untouched"));
}

#[test]
fn mouse_drag_and_double_click_select_in_the_address_bar() {
    let (mut app, _, _) = app_at(bundled::DEMO_URL, 1200.0, 800.0);
    // First click focuses and selects all; the next one places the caret.
    app.mouse_down(140.0, 24.0);
    assert!(app.address.all_selected());
    app.mouse_up();
    std::thread::sleep(std::time::Duration::from_millis(500));
    app.mouse_down(133.0, 24.0);
    assert!(!app.address.has_selection());
    assert_eq!(app.address.cursor, 0);
    // Drag to the right selects.
    app.mouse_move(200.0, 24.0);
    app.mouse_up();
    let sel = app.address.selected_text().unwrap().to_string();
    assert!(sel.starts_with("cognet"), "{sel}");
    // Moving the mouse after release changes nothing.
    app.mouse_move(400.0, 24.0);
    assert_eq!(app.address.selected_text().unwrap(), sel);
    // Double-click selects a word.
    std::thread::sleep(std::time::Duration::from_millis(500));
    app.mouse_down(150.0, 24.0);
    app.mouse_up();
    app.mouse_down(150.0, 24.0);
    app.mouse_up();
    assert_eq!(app.address.selected_text(), Some("cognet"));
}

// ------------------------------------------------------------ find in page

fn count(app: &BrowserApp) -> String {
    app.find.as_ref().unwrap().count_label()
}

#[test]
fn find_opens_counts_and_moves_between_matches() {
    let (mut app, _, _) = app_at(bundled::FIND_DEMO_URL, 1100.0, 700.0);
    app.key(ch("f"), CMD);
    assert_eq!(app.focused_field(), Some(Field::Find));
    assert_eq!(count(&app), "");
    for c in ["l", "a", "n", "t", "e", "r", "n"] {
        app.key(ch(c), NONE);
    }
    // 8 visible matches; the hidden one isn't counted.
    assert_eq!(count(&app), "1 of 8");
    app.key(Key::Enter, NONE);
    assert_eq!(count(&app), "2 of 8");
    app.key(Key::Enter, SHIFT);
    app.key(Key::Enter, SHIFT);
    assert_eq!(count(&app), "8 of 8", "Shift+Enter wraps to the last");
    // The last match is far down: moving to it scrolled the page so it's
    // on screen.
    let bar = app.find.as_ref().unwrap();
    let b = bar.matches[7].bounds();
    let view = app.page_rect().height;
    assert!(app.scroll_y > 0.0);
    assert!(b.y >= app.scroll_y && b.bottom() <= app.scroll_y + view);
    app.key(Key::Enter, NONE);
    assert_eq!(count(&app), "1 of 8", "Enter wraps to the first");
    assert!(app.scroll_y < b.y);
    // Cmd+G / Shift+Cmd+G also step.
    app.key(ch("g"), CMD);
    assert_eq!(count(&app), "2 of 8");
    app.key(ch("g"), with(CMD, true));
    assert_eq!(count(&app), "1 of 8");
    // Editing the query searches again.
    app.key(Key::Backspace, NONE);
    app.key(ch("x"), NONE);
    assert_eq!(count(&app), "No matches");
    // Esc closes search and gives the keyboard back to the page.
    app.key(Key::Escape, NONE);
    assert!(app.find.is_none());
    assert_eq!(app.focused_field(), None);
    let before = app.scroll_y;
    app.key(Key::Down, NONE);
    assert!(app.scroll_y > before, "arrow keys scroll the page again");
}

#[test]
fn highlights_are_drawn_where_the_matches_are() {
    let (mut app, _, _) = app_at(bundled::FIND_DEMO_URL, 1100.0, 900.0);
    headless::find(&mut app, "lantern");
    let canvas = headless::frame(&mut app, 1100, 900);
    let bar = app.find.as_ref().unwrap();
    let active = bar.matches[bar.current.unwrap()].rects[0];
    let px = canvas
        .pixmap
        .pixel(
            (active.x + 1.0) as u32,
            (active.y + TOOLBAR_H - app.scroll_y + 1.0) as u32,
        )
        .unwrap()
        .demultiply();
    // The active match's 1px border is orange-brown.
    assert!(px.red() > 150 && px.blue() < 80, "{px:?}");
}

#[test]
fn find_results_follow_resizes_image_loads_and_new_documents() {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::new();
    app.set_size(1100.0, 700.0);
    app.navigate_to(Url::parse(bundled::FIND_DEMO_URL).unwrap());
    let (g, u) = app.take_fetch().unwrap();
    app.finish_load(g, load_page(&fetcher, &u));
    // Search while the photo is still loading.
    headless::find(&mut app, "lantern");
    // Match 4 is the first one below the photo.
    for _ in 0..3 {
        app.key(Key::Enter, NONE);
    }
    assert_eq!(count(&app), "4 of 8");
    let y_before = app.find.as_ref().unwrap().matches[3].bounds().y;
    // The photo arrives (480×240, no reserved size): the text moves down
    // and the highlights move with it; the same match stays active.
    let (ig, jobs) = app.take_image_jobs().unwrap();
    let mut loader = cognet_browser::ImageLoader::new(fetcher.clone(), Default::default());
    for j in jobs {
        let st = loader.load(&j.url);
        app.finish_image(ig, &j.url, st);
    }
    app.rendering();
    let bar = app.find.as_ref().unwrap();
    assert_eq!(count(&app), "4 of 8");
    assert!(bar.matches[3].bounds().y > y_before + 150.0);
    // A narrower window re-wraps the text; the matches are found again in
    // the new layout.
    let wide_x = app.find.as_ref().unwrap().matches[4].bounds();
    app.set_size(500.0, 700.0);
    app.rendering();
    let narrow_x = app.find.as_ref().unwrap().matches[4].bounds();
    assert_ne!(wide_x, narrow_x);
    assert_eq!(app.find.as_ref().unwrap().matches.len(), 8);
    // A different document: results are recomputed for it.
    app.navigate_to(Url::parse(bundled::DEMO_URL).unwrap());
    headless::settle(&mut app, &fetcher);
    app.rendering();
    let bar = app.find.as_ref().unwrap();
    assert!(bar.matches.len() != 8 || bar.matches.is_empty());
    assert!(bar.matches.iter().all(|m| app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .text_content(m.node)
        .to_lowercase()
        .contains("lantern")));
}

#[test]
fn clicking_the_find_bar_buttons() {
    let (mut app, _, _) = app_at(bundled::FIND_DEMO_URL, 1100.0, 700.0);
    headless::find(&mut app, "lantern");
    let _ = headless::frame(&mut app, 1100, 700);
    // The bar sits at the top right of the page: ▲ ▼ ✕ at its right end.
    let pr = app.page_rect();
    let right = pr.right() - 8.0;
    let y = pr.y + 8.0 + 18.0;
    let close = (right - 18.0, y);
    let next = (right - 48.0, y);
    let prev = (right - 78.0, y);
    app.mouse_down(next.0, next.1);
    assert_eq!(count(&app), "2 of 8");
    app.mouse_down(prev.0, prev.1);
    assert_eq!(count(&app), "1 of 8");
    // A click on the page takes focus from the field; the bar stays.
    app.mouse_down(200.0, 400.0);
    assert_eq!(app.focused_field(), None);
    assert!(app.find.is_some());
    app.mouse_down(close.0, close.1);
    assert!(app.find.is_none());
}

// ------------------------------------------------------------ navigation

#[test]
fn same_page_links_scroll_without_reloading_and_back_returns() {
    let (mut app, f, _) = app_at(bundled::DEMO_URL, 1280.0, 800.0);
    let node = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .find_all("a")
        .into_iter()
        .find(|&a| {
            app.page
                .as_ref()
                .unwrap()
                .styled
                .doc
                .element(a)
                .and_then(|e| e.attr("href"))
                == Some("#lists")
        })
        .unwrap();
    let target = app
        .page
        .as_ref()
        .unwrap()
        .link_target(node)
        .unwrap()
        .unwrap();
    let images_before = app.page.as_ref().unwrap().images.clone();
    app.navigate_to(target);
    // No fetch was queued: the page stays, it just scrolls.
    assert!(app.take_fetch().is_none());
    assert!(app.scroll_y > 100.0);
    assert_eq!(app.page.as_ref().unwrap().url.fragment(), Some("lists"));
    assert_eq!(app.address.text, "cognet://demo/index.html#lists");
    assert_eq!(app.page.as_ref().unwrap().images, images_before);
    assert_eq!(app.nav.history.entries().len(), 2);
    // Back returns to the top of the same page, again without a fetch.
    app.press(Button::Back);
    assert!(app.take_fetch().is_none());
    assert_eq!(app.scroll_y, 0.0);
    assert_eq!(app.page.as_ref().unwrap().url.fragment(), None);
    app.press(Button::Forward);
    assert!(app.take_fetch().is_none());
    assert!(app.scroll_y > 100.0);
    headless::settle(&mut app, &f);
}

#[test]
fn back_and_forward_restore_the_scroll_position() {
    let (mut app, f, _) = app_at(bundled::DEMO_URL, 1280.0, 700.0);
    app.scroll_by(600.0);
    let y = app.scroll_y;
    assert!(y > 0.0);
    headless::type_address(&mut app, &f, "cognet://demo/images.html");
    assert_eq!(app.scroll_y, 0.0);
    app.scroll_by(300.0);
    app.press(Button::Back);
    headless::settle(&mut app, &f);
    assert_eq!(app.scroll_y, y, "Back returns to where you were");
    app.press(Button::Forward);
    headless::settle(&mut app, &f);
    assert_eq!(app.scroll_y, 300.0);
    // Reload keeps the position; a new navigation starts at the top.
    app.press(Button::Reload);
    headless::settle(&mut app, &f);
    assert_eq!(app.scroll_y, 300.0);
}

#[test]
fn late_page_and_image_results_never_reach_the_wrong_document() {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::new();
    app.set_size(1200.0, 800.0);
    app.navigate_to(Url::parse(bundled::IMAGES_DEMO_URL).unwrap());
    let (g1, u1) = app.take_fetch().unwrap();
    app.finish_load(g1, load_page(&fetcher, &u1));
    let (ig, jobs) = app.take_image_jobs().unwrap();
    assert!(app.images_pending() > 0);
    // Select an image, then navigate away before any image arrives.
    assert!(app.select_by_id("photo-a"));
    app.navigate_to(Url::parse(bundled::DEMO_URL).unwrap());
    // A slow load: superseded by another navigation before it finishes.
    let (g2, u2) = app.take_fetch().unwrap();
    app.navigate_to(Url::parse(bundled::READING_DEMO_URL).unwrap());
    let (g3, u3) = app.take_fetch().unwrap();
    app.finish_load(g3, load_page(&fetcher, &u3));
    app.finish_load(g2, load_page(&fetcher, &u2)); // late: ignored
    assert_eq!(
        app.page.as_ref().unwrap().url.as_str(),
        bundled::READING_DEMO_URL
    );
    assert_ne!(app.page_generation(), ig);
    // The old page's images arrive now: ignored, nothing is marked loaded.
    let mut loader = cognet_browser::ImageLoader::new(fetcher.clone(), Default::default());
    for j in jobs {
        let st = loader.load(&j.url);
        app.finish_image(ig, &j.url, st);
    }
    let page = app.page.as_ref().unwrap();
    assert!(page
        .images
        .entries
        .values()
        .all(|e| !matches!(e.status, cognet_engine::image::ImageStatus::Loaded(_))));
    assert_eq!(page.images.pending(), page.images.entries.len());
    // The inspector selection belonged to the old page and is gone.
    assert!(app.selected.is_none() && app.explanation.is_none());
    assert_eq!(
        app.nav
            .history
            .entries()
            .iter()
            .map(|u| u.as_str())
            .collect::<Vec<_>>(),
        vec![bundled::IMAGES_DEMO_URL, bundled::READING_DEMO_URL]
    );
}

#[test]
fn stop_cancels_a_load_or_the_remaining_images() {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::new();
    app.set_size(1200.0, 800.0);
    app.navigate_to(Url::parse(bundled::IMAGES_DEMO_URL).unwrap());
    let (g, u) = app.take_fetch().unwrap();
    app.finish_load(g, load_page(&fetcher, &u));
    let (ig, jobs) = app.take_image_jobs().unwrap();
    // Esc while images load stops them: they show their alt text.
    app.key(Key::Escape, NONE);
    assert_eq!(app.images_pending(), 0);
    assert_ne!(app.page_generation(), ig, "workers see the change and stop");
    let photo = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id("photo-a")
        .unwrap();
    let r = app.rendering().unwrap();
    assert_eq!(
        r.layout.images[&photo].status,
        "failed: loading was stopped"
    );
    // Results still on their way are dropped.
    let mut loader = cognet_browser::ImageLoader::new(fetcher.clone(), Default::default());
    let j = &jobs[0];
    let st = loader.load(&j.url);
    app.finish_image(ig, &j.url, st);
    assert_eq!(app.images_pending(), 0);
    assert!(app
        .page
        .as_ref()
        .unwrap()
        .images
        .entries
        .values()
        .all(|e| !matches!(e.status, cognet_engine::image::ImageStatus::Loaded(_))));
    // Stop during a page load keeps the current page.
    app.navigate_to(Url::parse(bundled::DEMO_URL).unwrap());
    assert!(app.is_loading());
    app.press(Button::Reload); // shows ✕ while loading
    assert!(!app.is_loading());
    assert_eq!(
        app.page.as_ref().unwrap().url.as_str(),
        bundled::IMAGES_DEMO_URL
    );
    assert_eq!(app.address.text, bundled::IMAGES_DEMO_URL);
}

#[test]
fn a_bad_address_replaces_a_load_in_progress() {
    let fetcher = Fetcher::new();
    let (mut app, _, _) = app_at(bundled::DEMO_URL, 1200.0, 800.0);
    app.navigate_to(Url::parse(bundled::IMAGES_DEMO_URL).unwrap());
    let (g, u) = app.take_fetch().unwrap();
    // While that loads, the user types something that isn't an address.
    app.key(ch("l"), CMD);
    app.key(ch("http://exa mple.com"), NONE);
    app.key(Key::Enter, NONE);
    assert!(app.page.as_ref().unwrap().is_error());
    // The earlier load finishes late and must not cover the error page.
    app.finish_load(g, load_page(&fetcher, &u));
    assert!(app.page.as_ref().unwrap().is_error());
    assert!(!app.is_loading());
}
