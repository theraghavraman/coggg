//! Crash safety (Cognet 2.0 beta): a bug on one page stops that page only.

use cognet_browser::crash::{guard, Crash};
use cognet_browser::{Fetcher, NavError};
use cognet_shell::app::{BrowserApp, Key, Mods};
use cognet_shell::headless;

fn app() -> (BrowserApp, Fetcher) {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(1280.0, 800.0);
    app.open_start_page();
    headless::settle(&mut app, &fetcher);
    (app, fetcher)
}

#[test]
fn a_crashed_page_is_replaced_and_the_other_tabs_live_on() {
    let (mut app, f) = app();
    // A second tab with another page.
    app.key(
        Key::Char("t".into()),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    headless::settle(&mut app, &f);
    headless::type_address(&mut app, &f, "cognet://demo/tables.html");
    assert_eq!(app.tab_count(), 2);

    // Simulate the engine panicking while handling this page.
    let r: Result<(), Crash> = guard("laying out the page", None, || panic!("test bug"));
    app.page_crashed(&r.unwrap_err());

    let page = app.page.as_ref().unwrap();
    assert!(matches!(page.error, Some(NavError::EngineCrash(_))));
    assert_eq!(
        page.url.as_str(),
        "cognet://demo/tables.html",
        "same address, so Reload tries the page again"
    );
    assert!(
        app.status_text().contains("stopped"),
        "{}",
        app.status_text()
    );
    // The crash page itself renders, and the window still draws.
    assert!(app.rendering().is_some());
    let _ = headless::frame(&mut app, 1280, 800);

    // The first tab is untouched.
    app.select_tab(0);
    assert_eq!(
        app.page.as_ref().unwrap().url.as_str(),
        "cognet://demo/index.html"
    );
    assert!(app.page.as_ref().unwrap().error.is_none());
    assert_eq!(app.tab_count(), 2);
}

#[test]
fn fixed_boxes_stay_in_the_window_while_scrolling() {
    let (mut app, f) = app();
    headless::type_address(&mut app, &f, "cognet://demo/effects.html");
    let pr = app.page_rect();
    let node = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id("pinned")
        .unwrap();
    let r = app.rendering().unwrap().clone();
    assert!(
        !r.display.fixed.is_empty(),
        "fixed content is painted apart"
    );
    let b = r.layout.find(node).unwrap().dims.border_box();
    let (x, y) = (pr.x + b.x + 5.0, pr.y + b.y + 5.0);
    assert_eq!(app.hit((x, y)), Some(node));
    app.scroll_by(400.0);
    assert_eq!(
        app.hit((x, y)),
        Some(node),
        "still under the pointer after scrolling"
    );
}

#[test]
fn the_mouse_wheel_scrolls_a_box_before_the_page() {
    let (mut app, f) = app();
    headless::type_address(&mut app, &f, "cognet://demo/effects.html");
    let node = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id("scrollbox")
        .unwrap();
    let rect = {
        let r = app.rendering().unwrap();
        r.layout
            .scrollers
            .iter()
            .find(|s| s.node == node)
            .unwrap()
            .rect
    };
    // Scroll the page so the box is in view, then put the mouse on it.
    let pr = app.page_rect();
    app.scroll_by(rect.y - 100.0);
    let page_scroll = app.scroll_y;
    app.mouse_move(pr.x + rect.x + 20.0, pr.y + rect.y - page_scroll + 20.0);
    app.wheel(48.0);
    let moved = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .scroll
        .get(&node)
        .copied();
    assert_eq!(moved, Some(48.0));
    assert_eq!(app.scroll_y, page_scroll, "the page stays put");
    // The box stops at its end; going back up moves the box, not the page.
    for _ in 0..40 {
        app.wheel(48.0);
    }
    let max = {
        let r = app.rendering().unwrap();
        r.layout
            .scrollers
            .iter()
            .find(|s| s.node == node)
            .unwrap()
            .max
    };
    let at = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .scroll
        .get(&node)
        .copied()
        .unwrap();
    assert!((at - max).abs() < 0.5, "{at} {max}");
    let page_now = app.scroll_y;
    app.mouse_move(pr.x + rect.x + 20.0, pr.y + rect.y - page_now + 20.0);
    app.wheel(-48.0);
    let back = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .scroll
        .get(&node)
        .copied()
        .unwrap();
    assert!((back - (max - 48.0)).abs() < 0.5, "{back}");
    assert_eq!(app.scroll_y, page_now);
}
