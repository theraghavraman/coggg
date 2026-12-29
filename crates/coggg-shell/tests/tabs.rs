//! Tabs, bookmarks and history in the shell (CoGgg 0.7), driven headlessly.

use coggg_browser::Fetcher;
use coggg_shell::app::{BrowserApp, Button, Key, Mods, TabHit, TABSTRIP_H, TOOLBAR_H};
use coggg_shell::headless;
use url::Url;

fn app() -> (BrowserApp, Fetcher) {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(1280.0, 800.0);
    app.open_start_page();
    headless::settle(&mut app, &fetcher);
    (app, fetcher)
}

fn cmd(c: &str) -> (Key, Mods) {
    (
        Key::Char(c.into()),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    )
}

fn url(app: &BrowserApp) -> String {
    app.page.as_ref().unwrap().url.to_string()
}

#[test]
fn new_tab_switch_and_close() {
    let (mut app, f) = app();
    assert_eq!(app.tab_count(), 1);
    assert_eq!(app.chrome_height(), TOOLBAR_H, "no strip with one tab");
    let (k, m) = cmd("t");
    app.key(k, m);
    headless::settle(&mut app, &f);
    assert_eq!(app.tab_count(), 2);
    assert_eq!(app.active_tab(), 1);
    assert_eq!(url(&app), "coggg://newtab");
    assert!(app.address.focused, "the address bar is ready for typing");
    assert_eq!(app.chrome_height(), TOOLBAR_H + TABSTRIP_H);
    headless::type_address(&mut app, &f, "coggg://demo/tables.html");
    assert_eq!(url(&app), "coggg://demo/tables.html");
    // Ctrl+Tab goes back to the first tab, which kept its page and history.
    app.key(
        Key::Tab,
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    assert_eq!(app.active_tab(), 0);
    assert_eq!(url(&app), "coggg://demo/index.html");
    assert_eq!(app.address.text, "coggg://demo/index.html");
    // Ctrl+W closes it; the other tab is shown.
    let (k, m) = cmd("w");
    app.key(k, m);
    assert_eq!(app.tab_count(), 1);
    assert_eq!(url(&app), "coggg://demo/tables.html");
    assert!(!app.quit_requested);
    // Reopen it.
    let (k, _) = cmd("t");
    app.key(
        k,
        Mods {
            ctrl: true,
            shift: true,
            ..Mods::default()
        },
    );
    headless::settle(&mut app, &f);
    assert_eq!(app.tab_count(), 2);
    assert_eq!(url(&app), "coggg://demo/index.html");
    // Closing the last tab closes the window.
    let (k, m) = cmd("w");
    app.key(k.clone(), m);
    app.key(k, m);
    assert!(app.quit_requested);
}

#[test]
fn ctrl_click_opens_a_background_tab_that_loads() {
    let (mut app, f) = app();
    let link = {
        let doc = &app.page.as_ref().unwrap().styled.doc;
        doc.find_all("a")
            .into_iter()
            .find(|&a| doc.element(a).unwrap().attr("href") == Some("tables.html"))
            .unwrap()
    };
    let rect = app.rendering().unwrap().layout.inline_rects(link)[0];
    app.set_modifiers(Mods {
        ctrl: true,
        ..Mods::default()
    });
    headless::click(&mut app, &f, rect.x + 5.0, rect.y + 5.0 + TOOLBAR_H);
    app.set_modifiers(Mods::default());
    assert_eq!(app.tab_count(), 2);
    assert_eq!(app.active_tab(), 0, "the new tab opens behind");
    assert_eq!(url(&app), "coggg://demo/index.html");
    let (title, loading) = app.tab_info(1);
    assert!(!loading);
    assert!(title.contains("ables"), "{title}");
    // Clicking the second tab in the strip shows it, already loaded.
    let y = TOOLBAR_H + TABSTRIP_H / 2.0;
    let x = (0..1280)
        .map(|x| x as f32)
        .find(|&x| app.tab_hit((x, y)) == Some(TabHit::Tab(1)))
        .unwrap();
    headless::click(&mut app, &f, x, y);
    assert_eq!(app.active_tab(), 1);
    assert_eq!(url(&app), "coggg://demo/tables.html");
    // Background tab images loaded too (the page draws without pending).
    assert_eq!(app.images_pending(), 0);
}

#[test]
fn bookmarks_and_history_pages() {
    let (mut app, f) = app();
    assert!(!app.is_bookmarked());
    app.press(Button::Bookmark);
    assert!(app.is_bookmarked());
    assert!(app.status_text().contains("Bookmarked"));
    headless::type_address(&mut app, &f, "coggg://demo/flexbox.html");
    let (k, m) = cmd("y");
    app.key(k, m);
    headless::settle(&mut app, &f);
    assert_eq!(url(&app), "coggg://history");
    let doc = &app.page.as_ref().unwrap().styled.doc;
    let hrefs: Vec<_> = doc
        .find_all("a")
        .into_iter()
        .filter_map(|a| doc.element(a).unwrap().attr("href").map(str::to_string))
        // Leave out the bar of links to CoGgg's own pages.
        .filter(|h| h.starts_with("coggg://demo"))
        .collect();
    assert_eq!(hrefs[0], "coggg://demo/flexbox.html", "newest first");
    assert!(hrefs.contains(&"coggg://demo/index.html".to_string()));
    // The bookmarks page lists the bookmark; the star is off there.
    let (k, _) = cmd("b");
    app.key(
        k,
        Mods {
            ctrl: true,
            shift: true,
            ..Mods::default()
        },
    );
    headless::settle(&mut app, &f);
    assert_eq!(url(&app), "coggg://bookmarks");
    assert!(!app.is_bookmarked());
    let doc = &app.page.as_ref().unwrap().styled.doc;
    let marks = doc.find_all("a").into_iter().filter(|&a| {
        let href = doc.element(a).and_then(|e| e.attr("href"));
        href.is_some_and(|h| h.starts_with("coggg://demo"))
    });
    assert_eq!(marks.count(), 1);
    // Clearing browsing data keeps bookmarks.
    app.clear_browsing_data();
    assert!(f.profile().visits.is_empty());
    assert!(f.profile().is_bookmarked("coggg://demo/index.html"));
}

#[test]
fn tab_strip_draws_and_middle_click_closes() {
    let (mut app, f) = app();
    app.open_tab(Url::parse("coggg://demo/layout.html").unwrap());
    headless::settle(&mut app, &f);
    let canvas = headless::frame(&mut app, 1280, 800);
    // The strip's background shows under the toolbar: at its right end,
    // the frame's blush (5.3).
    let px = canvas.pixmap.pixel(1270, (TOOLBAR_H + 4.0) as u32).unwrap();
    let near = |a: u8, b: u8| a.abs_diff(b) <= 6;
    assert!(
        near(px.red(), 0xff) && near(px.green(), 0xee) && near(px.blue(), 0xf6),
        "{px:?}"
    );
    let y = TOOLBAR_H + TABSTRIP_H / 2.0;
    let x = (0..1280)
        .map(|x| x as f32)
        .find(|&x| app.tab_hit((x, y)) == Some(TabHit::Tab(0)))
        .unwrap();
    app.middle_click(x, y);
    assert_eq!(app.tab_count(), 1);
    assert_eq!(url(&app), "coggg://demo/layout.html");
}

#[test]
fn animated_images_ask_for_the_next_frame() {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(1000.0, 900.0);
    app.navigate_to(Url::parse("coggg://demo/media.html").unwrap());
    headless::settle(&mut app, &fetcher);
    // Headless: animations are frozen on their first frame.
    let _ = headless::frame(&mut app, 1000, 900);
    assert_eq!(app.next_frame_in(), None);
    app.enable_animations();
    let _ = headless::frame(&mut app, 1000, 900);
    let next = app.next_frame_in().expect("the spinner is animated");
    assert!(next.as_millis() <= 120, "{next:?}");
}
