//! Drive the real browser UI state headlessly: the same code the window
//! uses, minus winit. Uses only the bundled demo, so it runs offline.

use cognet_browser::Fetcher;
use cognet_engine::inspect::BoxInfo;
use cognet_shell::app::{BrowserApp, Button, Key, Mods, TOOLBAR_H};
use cognet_shell::headless;

fn demo_app() -> (BrowserApp, Fetcher) {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::new();
    app.set_size(1280.0, 800.0);
    app.open_start_page();
    headless::settle(&mut app, &fetcher);
    (app, fetcher)
}

/// Window coordinates of an element's first line of text.
fn point_of(app: &mut BrowserApp, id: &str) -> (f32, f32) {
    let node = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id(id)
        .unwrap();
    let r = app.rendering().unwrap();
    let rect = match r.layout.find(node) {
        Some(b) => b
            .lines
            .first()
            .map(|l| l.fragments[0].rect)
            .unwrap_or(b.dims.content),
        None => r.layout.inline_rects(node)[0],
    };
    // Scroll the element into view first, as a user would.
    let visible_h = app.page_rect().height;
    if rect.y < app.scroll_y || rect.bottom() > app.scroll_y + visible_h {
        app.scroll_y = (rect.y - 100.0).max(0.0);
        app.scroll_by(0.0);
    }
    let scroll = app.scroll_y;
    (
        rect.x + 3.0,
        rect.y + rect.height / 2.0 + TOOLBAR_H - scroll,
    )
}

#[test]
fn starts_on_the_bundled_demo() {
    let (mut app, _) = demo_app();
    assert_eq!(
        app.page.as_ref().unwrap().url.as_str(),
        "cognet://demo/index.html"
    );
    assert_eq!(app.address.text, "cognet://demo/index.html");
    assert!(app.window_title().starts_with("Cognet demo"));
    let canvas = headless::frame(&mut app, 1280, 800);
    assert_eq!(canvas.pixmap.width(), 1280);
}

#[test]
fn inspect_click_selects_and_explains_element() {
    let (mut app, f) = demo_app();
    app.press(Button::Inspect);
    assert!(app.inspect);
    let (x, y) = point_of(&mut app, "winner");
    headless::click(&mut app, &f, x, y);
    let e = app.explanation.as_ref().expect("explanation");
    assert_eq!(e.start_tag, r#"<p id="winner">"#);
    let c = e.property(cognet_engine::style::Property::Color).unwrap();
    assert_eq!(c.winner.as_ref().unwrap().selector, "#winner");
    assert!(matches!(e.box_info, BoxInfo::Block(_)));
    // In inspect mode clicking a link selects it instead of navigating.
    let (x, y) = point_of(&mut app, "lists");
    headless::click(&mut app, &f, x, y);
    assert_eq!(app.nav.history.entries().len(), 1);
    // Drawing with the panel open works.
    let _ = headless::frame(&mut app, 1280, 800);
    app.key(Key::Escape, Mods::default());
    assert!(app.selected.is_none());
    app.key(Key::F12, Mods::default());
    assert!(!app.inspect);
}

#[test]
fn link_click_back_forward_and_redirect() {
    let (mut app, f) = demo_app();
    // The "Old guide link (redirects)" anchor is the second link in the nav.
    let doc = &app.page.as_ref().unwrap().styled.doc;
    let link = doc
        .find_all("a")
        .into_iter()
        .find(|&a| doc.element(a).unwrap().attr("href") == Some("old-guide"))
        .unwrap();
    let r = app.rendering().unwrap();
    let rect = r.layout.inline_rects(link)[0];
    headless::click(&mut app, &f, rect.x + 5.0, rect.y + 5.0 + TOOLBAR_H);
    assert_eq!(
        app.page.as_ref().unwrap().url.as_str(),
        "cognet://demo/guide/about.html"
    );
    // Move the pointer off any link on the new page, so the status bar
    // shows the page's own message rather than a hovered link.
    app.mouse_move(5.0, 790.0);
    assert!(
        app.status_text()
            .contains("Redirected from cognet://demo/old-guide"),
        "{}",
        app.status_text()
    );
    app.press(Button::Back);
    headless::settle(&mut app, &f);
    assert_eq!(
        app.page.as_ref().unwrap().url.as_str(),
        "cognet://demo/index.html"
    );
    app.key(
        Key::Right,
        Mods {
            alt: true,
            ..Mods::default()
        },
    );
    headless::settle(&mut app, &f);
    assert_eq!(
        app.page.as_ref().unwrap().url.as_str(),
        "cognet://demo/guide/about.html"
    );
}

#[test]
fn address_bar_navigation_and_errors() {
    let (mut app, f) = demo_app();
    headless::type_address(&mut app, &f, "cognet://demo/guide/next.html");
    assert_eq!(app.page.as_ref().unwrap().title, "Cognet guide, page 2");
    headless::type_address(&mut app, &f, "http://not a url");
    assert!(app.page.as_ref().unwrap().is_error());
    headless::type_address(&mut app, &f, "cognet://demo/missing.html");
    assert!(app.page.as_ref().unwrap().is_error());
    assert!(app.status_text().contains("Could not load"));
}

#[test]
fn scrolling_is_clamped_and_fragment_links_scroll() {
    let (mut app, f) = demo_app();
    app.scroll_by(-100.0);
    assert_eq!(app.scroll_y, 0.0);
    app.key(Key::End, Mods::default());
    let bottom = app.scroll_y;
    assert!(bottom > 0.0);
    app.scroll_by(10_000.0);
    assert_eq!(app.scroll_y, bottom);
    app.key(Key::Home, Mods::default());
    assert_eq!(app.scroll_y, 0.0);
    headless::type_address(&mut app, &f, "cognet://demo/index.html#lists");
    assert!(app.scroll_y > 100.0, "jumped to #lists");
}

#[test]
fn stale_loads_are_ignored() {
    let (mut app, f) = demo_app();
    app.navigate_to(url::Url::parse("cognet://demo/guide/about.html").unwrap());
    let (g1, u1) = app.take_fetch().unwrap();
    app.navigate_to(url::Url::parse("cognet://demo/guide/next.html").unwrap());
    let (g2, u2) = app.take_fetch().unwrap();
    // The first load finishes late and must not win.
    app.finish_load(g2, cognet_browser::load_page(&f, &u2));
    app.finish_load(g1, cognet_browser::load_page(&f, &u1));
    assert_eq!(app.page.as_ref().unwrap().url.path(), "/guide/next.html");
    assert_eq!(app.nav.history.entries().len(), 2);
}

fn card_rect(app: &mut BrowserApp, id: &str) -> cognet_engine::Rect {
    let node = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id(id)
        .unwrap();
    app.rendering()
        .unwrap()
        .layout
        .find(node)
        .unwrap()
        .dims
        .border_box()
}

#[test]
fn window_resize_crosses_the_breakpoint() {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::new();
    app.set_size(1280.0, 860.0);
    app.navigate_to(url::Url::parse(cognet_browser::bundled::RESPONSIVE_DEMO_URL).unwrap());
    headless::settle(&mut app, &fetcher);

    // Wide: page viewport is 1270px, cards in a row.
    let (a, b) = (card_rect(&mut app, "card-a"), card_rect(&mut app, "card-b"));
    assert_eq!(a.y, b.y);
    assert!(b.x > a.right());

    // Inspect card B, then shrink the window below the breakpoint.
    assert!(app.select_by_id("card-b"));
    let e = app.explanation.clone().unwrap();
    assert_eq!(
        e.flex_item.as_ref().unwrap().direction,
        cognet_engine::style::FlexDirection::Row
    );
    app.set_size(900.0, 860.0); // 900 - 405 panel (45%) - 12 scrollbar = 483px viewport
    let _ = headless::frame(&mut app, 900, 860);
    let (a, b) = (card_rect(&mut app, "card-a"), card_rect(&mut app, "card-b"));
    assert_eq!(a.x, b.x);
    assert!(b.y > a.bottom());
    // The selection survived and now explains the column layout.
    let e = app.explanation.clone().unwrap();
    assert_eq!(e.viewport_width, 483.0);
    assert_eq!(
        e.flex_item.as_ref().unwrap().direction,
        cognet_engine::style::FlexDirection::Column
    );
    // Hit testing matches the new boxes: a click in card B's padding
    // selects it (the middle would hit the paragraph inside).
    app.set_inspect(true);
    let (x, y) = (b.x + 6.0, b.y + 6.0 + TOOLBAR_H - app.scroll_y);
    headless::click(&mut app, &fetcher, x, y);
    assert_eq!(
        app.explanation.as_ref().unwrap().start_tag,
        r#"<div class="card-item" id="card-b">"#
    );

    // And back above it.
    app.set_size(1400.0, 860.0);
    let _ = headless::frame(&mut app, 1400, 860);
    let (a, b) = (card_rect(&mut app, "card-a"), card_rect(&mut app, "card-b"));
    assert_eq!(a.y, b.y);
    assert_eq!(
        app.explanation
            .as_ref()
            .unwrap()
            .flex_item
            .as_ref()
            .unwrap()
            .direction,
        cognet_engine::style::FlexDirection::Row
    );
}

// ------------------------------------------------------------------ v0.3

fn image_demo(w: f32, h: f32) -> (BrowserApp, Fetcher) {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::new();
    app.set_size(w, h);
    app.navigate_to(url::Url::parse(cognet_browser::bundled::IMAGES_DEMO_URL).unwrap());
    headless::settle(&mut app, &fetcher);
    (app, fetcher)
}

fn image_content(app: &mut BrowserApp, id: &str) -> cognet_engine::Rect {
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
        Some(b) => b.dims.content,
        None => r.layout.inline_rects(node)[0],
    }
}

#[test]
fn image_results_arrive_asynchronously_and_stale_ones_are_dropped() {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::new();
    app.set_size(1000.0, 800.0);
    app.navigate_to(url::Url::parse(cognet_browser::bundled::IMAGES_DEMO_URL).unwrap());
    let (generation, url) = app.take_fetch().unwrap();
    app.finish_load(generation, cognet_browser::load_page(&fetcher, &url));
    // The page shows at once, with images still loading.
    let photo = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id("photo-a")
        .unwrap();
    let status = app.rendering().unwrap().layout.images[&photo]
        .status
        .clone();
    assert_eq!(status, "loading");
    let (img_gen, jobs) = app
        .take_image_jobs()
        .expect("image jobs for the window to run");
    assert_eq!(img_gen, generation);
    assert!(jobs.len() >= 8);

    let mut loader = cognet_browser::ImageLoader::new(fetcher.clone(), Default::default());
    let job = jobs.iter().find(|j| j.node == photo).unwrap();
    let result = loader.load(&job.url);
    // A result for an older page is ignored.
    app.finish_image(generation - 1, &job.url, result.clone());
    assert_eq!(
        app.rendering().unwrap().layout.images[&photo].status,
        "loading"
    );
    app.finish_image(generation, &job.url, result);
    let info = app.rendering().unwrap().layout.images[&photo].clone();
    assert!(
        info.status.starts_with("loaded JPEG, 480×240"),
        "{}",
        info.status
    );
    // Every <img> with that URL got it (photo-a and photo-b share a file).
    let photo_b = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id("photo-b")
        .unwrap();
    assert!(app.rendering().unwrap().layout.images[&photo_b].loaded);
}

#[test]
fn screenshot_shows_image_pixels_and_transparency() {
    let (mut app, _) = image_demo(900.0, 1750.0);
    let canvas = headless::frame(&mut app, 900, 1750);
    let px = |x: f32, y: f32| {
        let p = canvas
            .pixmap
            .pixel(x as u32, (y + TOOLBAR_H) as u32)
            .unwrap()
            .demultiply();
        (p.red(), p.green(), p.blue())
    };
    // The top of card A's photo is light sky blue from the JPEG.
    let a = image_content(&mut app, "photo-a");
    let (r, g, b) = px(a.x + 4.0, a.y + 4.0);
    assert!(b > 200 && r < 200, "sky pixel {r},{g},{b}");
    // overlay.png has a transparent corner: the light and dark panels show
    // through, so the same image pixel differs between the two.
    let light = image_content(&mut app, "overlay");
    let dark = image_content(&mut app, "overlay-dark");
    let on_light = px(light.x + 2.0, light.y + 2.0);
    let on_dark = px(dark.x + 2.0, dark.y + 2.0);
    assert_eq!(on_light, (0xfe, 0xf3, 0xc7));
    assert_eq!(on_dark, (0x1e, 0x29, 0x3b));
}

#[test]
fn image_overlay_and_hit_testing_follow_a_resize() {
    let (mut app, fetcher) = image_demo(1280.0, 860.0);
    assert!(app.select_by_id("photo-b"));
    let wide = app.explanation.clone().unwrap().image.unwrap();
    let pixels_before = app.page.as_ref().unwrap().images.clone();

    // 900px window with the inspector open → 485px page: cards stack.
    app.set_size(900.0, 860.0);
    let _ = headless::frame(&mut app, 900, 860);
    let narrow = app.explanation.clone().unwrap().image.unwrap();
    assert!(
        narrow.width > wide.width + 100.0,
        "{} vs {}",
        narrow.width,
        wide.width
    );
    assert!(narrow.width_source.contains("max-width 100%"));
    // The selection box is the new content box.
    let content = image_content(&mut app, "photo-b");
    match &app.explanation.as_ref().unwrap().box_info {
        BoxInfo::Block(b) => assert_eq!(b.content, content),
        other => panic!("{other:?}"),
    }
    // No refetch or re-decode: the page's image set is untouched.
    assert_eq!(app.page.as_ref().unwrap().images, pixels_before);

    // Scroll so the photo is on screen, then click its middle.
    app.scroll_y = (content.y - 100.0).max(0.0);
    app.set_inspect(true);
    let (x, y) = (
        content.x + content.width / 2.0,
        content.y + content.height / 2.0 + TOOLBAR_H - app.scroll_y,
    );
    app.select(None);
    headless::click(&mut app, &fetcher, x, y);
    let e = app.explanation.as_ref().unwrap();
    assert!(e.start_tag.contains("id=\"photo-b\""), "{}", e.start_tag);
}

#[test]
fn clicking_a_linked_image_follows_the_link() {
    let (mut app, fetcher) = image_demo(1000.0, 1800.0);
    let badge = image_content(&mut app, "badge");
    let (x, y) = (badge.x + 20.0, badge.y + 20.0 + TOOLBAR_H - app.scroll_y);
    app.mouse_move(x, y);
    assert_eq!(app.cursor(), cognet_shell::app::CursorKind::Pointer);
    headless::click(&mut app, &fetcher, x, y);
    assert_eq!(
        app.page.as_ref().unwrap().url.as_str(),
        "cognet://demo/guide/about.html"
    );
}
