//! What someone does in their first ten minutes (2.2): searching, zooming,
//! menus, the scroll bar, settings, private windows and coming back.

use coggg_browser::Fetcher;
use coggg_engine::Rect;
use coggg_shell::app::menu::Command;
use coggg_shell::app::{BrowserApp, HostCommand, Key, Mods, NEW_TAB_URL};
use coggg_shell::headless;
use url::Url;

fn app() -> (BrowserApp, Fetcher) {
    let f = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(f.clone());
    app.set_size(1000.0, 700.0);
    (app, f)
}

fn open(app: &mut BrowserApp, f: &Fetcher, url: &str) {
    app.navigate_to(Url::parse(url).unwrap());
    headless::settle(app, f);
}

fn here(app: &BrowserApp) -> String {
    app.page.as_ref().unwrap().url.to_string()
}

fn ctrl(k: &str) -> (Key, Mods) {
    (
        Key::Char(k.into()),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    )
}

fn middle(r: Rect) -> (f32, f32) {
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

/// The middle of the page element with this id, in the window.
fn spot(app: &mut BrowserApp, id: &str) -> (f32, f32) {
    let node = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id(id)
        .unwrap();
    let (view, scroll) = (app.view_rect(), app.scroll_y);
    let r = app.rendering().unwrap();
    let b = r
        .layout
        .find(node)
        .map(|b| b.dims.border_box())
        .unwrap_or_else(|| r.layout.inline_rects(node)[0]);
    let z = app.zoom_percent() as f32 / 100.0;
    let (x, y) = middle(b);
    ((view.x + x) * z, (view.y + y - scroll) * z)
}

#[test]
fn words_search_and_addresses_open() {
    let (mut app, _) = app();
    app.focus_address();
    app.key(Key::Char("best tea in assam".into()), Mods::default());
    app.key(Key::Enter, Mods::default());
    let (_, url) = app.take_fetch().unwrap();
    assert_eq!(url.host_str(), Some("html.duckduckgo.com"));
    assert_eq!(url.query(), Some("q=best+tea+in+assam"));
}

#[test]
fn the_address_bar_suggests_pages_you_know() {
    let (mut app, f) = app();
    open(&mut app, &f, "coggg://demo/tables.html");
    open(&mut app, &f, "coggg://demo/index.html");
    app.focus_address();
    app.address.set_text("");
    app.key(Key::Char("tables".into()), Mods::default());
    let s = app.suggestions().unwrap();
    assert!(s.rows[0].detail.starts_with("Search"));
    assert!(s
        .rows
        .iter()
        .any(|r| r.url.as_str() == "coggg://demo/tables.html"));
    // Down past the search row, then Enter.
    app.key(Key::Down, Mods::default());
    app.key(Key::Down, Mods::default());
    app.key(Key::Enter, Mods::default());
    headless::settle(&mut app, &f);
    assert_eq!(here(&app), "coggg://demo/tables.html");
    assert!(app.suggestions().is_none());
}

#[test]
fn zoom_lays_the_page_out_again_and_clicks_still_land() {
    let (mut app, f) = app();
    open(&mut app, &f, "coggg://demo/index.html");
    let wide = app.rendering().unwrap().layout.height;
    for _ in 0..5 {
        let (k, m) = ctrl("+");
        app.key(k, m);
    }
    assert_eq!(app.zoom_percent(), 200);
    assert!(app.rendering().unwrap().layout.height > wide);
    app.scroll_y = 0.0;
    let node = {
        let doc = &app.page.as_ref().unwrap().styled.doc;
        doc.find_all("a")[0]
    };
    let r = app.rendering().unwrap().layout.inline_rects(node)[0];
    let v = app.view_rect();
    let (x, y) = middle(r);
    headless::click(&mut app, &f, (v.x + x) * 2.0, (v.y + y) * 2.0);
    assert_eq!(here(&app), "coggg://demo/responsive.html");
    // Each tab has its own zoom; new ones start at the default.
    app.open_new_tab();
    assert_eq!(app.zoom_percent(), 100);
    app.select_tab(0);
    assert_eq!(app.zoom_percent(), 200);
    let (k, m) = ctrl("0");
    app.key(k, m);
    assert_eq!(app.zoom_percent(), 100);
    let _ = headless::frame(&mut app, 1000, 700);
}

#[test]
fn the_scroll_bar_can_be_dragged() {
    let (mut app, f) = app();
    open(&mut app, &f, "coggg://demo/index.html");
    let (track, thumb) = app.scroll_bar().unwrap();
    let (x, y) = middle(thumb);
    app.mouse_down(x, y);
    assert!(app.is_dragging());
    app.mouse_move(x, track.bottom() + 50.0);
    let bottom = app.scroll_y;
    assert!(bottom > 100.0);
    assert!((app.scroll_bar().unwrap().1.bottom() - track.bottom()).abs() < 1.0);
    app.mouse_move(x, track.y);
    assert_eq!(app.scroll_y, 0.0);
    app.mouse_up();
    app.mouse_move(x, track.bottom());
    assert_eq!(app.scroll_y, 0.0, "released: moving no longer scrolls");
    // A press on the track goes there.
    app.mouse_down(x, track.bottom() - 2.0);
    app.mouse_up();
    assert_eq!(app.scroll_y, bottom);
}

#[test]
fn the_menu_works_with_the_keyboard_and_the_mouse() {
    let (mut app, f) = app();
    open(&mut app, &f, "coggg://demo/index.html");
    app.toggle_main_menu();
    let _ = headless::frame(&mut app, 1000, 700);
    app.key(Key::Down, Mods::default());
    app.key(Key::Enter, Mods::default());
    assert_eq!(app.tab_count(), 2, "the first entry is New tab");
    app.toggle_main_menu();
    let m = app.menu().unwrap();
    let i = m
        .items
        .iter()
        .position(|i| i.command == Some(Command::NewPrivateWindow))
        .unwrap();
    let (x, y) = middle(m.rows()[i]);
    app.mouse_down(x, y);
    assert!(app.menu().is_none());
    assert_eq!(app.take_host_command(), Some(HostCommand::NewPrivateWindow));
    // A press outside only closes it.
    app.select_tab(0);
    app.toggle_main_menu();
    app.mouse_down(20.0, 500.0);
    assert!(app.menu().is_none());
    assert!(!app.is_dragging());
    // Small windows keep every menu inside.
    app.set_size(480.0, 320.0);
    app.toggle_main_menu();
    assert!(app.menu().unwrap().rect.x >= 0.0);
}

#[test]
fn a_right_click_offers_what_is_under_the_mouse() {
    let (mut app, f) = app();
    open(&mut app, &f, "coggg://demo/index.html");
    let node = app.page.as_ref().unwrap().styled.doc.find_all("a")[1];
    let r = app.rendering().unwrap().layout.inline_rects(node)[0];
    let v = app.view_rect();
    let (x, y) = middle(r);
    app.context_menu(v.x + x, v.y + y);
    let cmds: Vec<_> = app
        .menu()
        .unwrap()
        .items
        .iter()
        .filter_map(|i| i.command.clone())
        .collect();
    let url = Url::parse("coggg://demo/images.html").unwrap();
    assert!(cmds.contains(&Command::OpenInTab(url.clone())));
    assert!(cmds.contains(&Command::CopyText(url.to_string())));
    let inspect = cmds
        .into_iter()
        .find(|c| matches!(c, Command::InspectNode(_)))
        .unwrap();
    app.close_menu();
    app.run_command(inspect);
    assert!(app.inspect && app.selected.is_some());
}

#[test]
fn settings_are_saved_from_the_page_and_used() {
    let (mut app, f) = app();
    open(&mut app, &f, "coggg://settings");
    assert!(app.javascript_enabled());
    // Past the themes (5.3).
    app.scroll_by(900.0);
    let (x, y) = spot(&mut app, "javascript");
    headless::click(&mut app, &f, x, y);
    app.scroll_by(10_000.0);
    let (x, y) = spot(&mut app, "save");
    headless::click(&mut app, &f, x, y);
    assert!(app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id("note")
        .is_some());
    assert!(!f.settings().javascript);
    assert!(!app.javascript_enabled());
}

#[test]
fn clearing_data_asks_first() {
    let (mut app, f) = app();
    open(&mut app, &f, "coggg://demo/index.html");
    app.key(
        Key::Backspace,
        Mods {
            ctrl: true,
            shift: true,
            ..Mods::default()
        },
    );
    headless::settle(&mut app, &f);
    assert_eq!(here(&app), "coggg://settings");
    assert_eq!(f.profile().visits.len(), 1, "nothing is gone yet");
    app.scroll_y = 10_000.0;
    app.scroll_by(0.0);
    let (x, y) = spot(&mut app, "clear");
    headless::click(&mut app, &f, x, y);
    assert_eq!(f.profile().visits.len(), 0);
}

#[test]
fn the_last_session_comes_back() {
    let (mut a, f) = app();
    open(&mut a, &f, "coggg://demo/index.html");
    a.open_tab(Url::parse("coggg://demo/tables.html").unwrap());
    headless::settle(&mut a, &f);
    a.open_tab(Url::parse("coggg://demo/find.html").unwrap());
    headless::settle(&mut a, &f);
    a.select_tab(1);
    let saved = a.session_text();
    assert_eq!(BrowserApp::session_size(&saved), Some((1000.0, 700.0)));

    let (mut b, f) = app();
    b.navigate_to(Url::parse(NEW_TAB_URL).unwrap());
    b.set_last_session(Some(saved));
    b.restore_last_session();
    headless::settle(&mut b, &f);
    assert_eq!((b.tab_count(), b.active_tab()), (3, 1));
    assert_eq!(here(&b), "coggg://demo/tables.html");
    assert!(!b.can_restore_session());
    // Damaged files are ignored.
    b.set_last_session(Some("junk\nactive\tnot an address\nwindow\t9\t9".into()));
    assert!(!b.can_restore_session());
    assert_eq!(BrowserApp::session_size("window\t9\t9"), None);
}

#[test]
fn input_methods_type_into_fields_only() {
    let (mut app, f) = app();
    open(&mut app, &f, "coggg://demo/index.html");
    app.text_input("नमस्ते");
    app.focus_address();
    app.address.set_text("");
    app.set_preedit(Some("नम".into()));
    let _ = headless::frame(&mut app, 1000, 700);
    app.text_input("नमस्ते");
    assert_eq!(app.address.text, "नमस्ते");
}

#[test]
fn a_page_that_never_finishes_its_script_is_stopped() {
    let dir = std::env::temp_dir().join(format!("coggg-runaway-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.html");
    std::fs::write(
        &file,
        "<p id=p>text</p><script>function f(){for(let i=0;i<1e7;i++);} for(let i=0;i<1e7;i++) f();</script>",
    )
    .unwrap();
    let (mut app, f) = app();
    let t = std::time::Instant::now();
    open(&mut app, &f, Url::from_file_path(&file).unwrap().as_str());
    assert!(t.elapsed().as_secs() < 40, "{:?}", t.elapsed());
    assert!(
        app.status_text().contains("too long"),
        "{}",
        app.status_text()
    );
    // The page is still there and usable.
    assert!(app.select_by_id("p"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `<details>`: a click on the summary opens and closes it, and one of
/// several with the same name closes the others.
#[test]
fn a_summary_opens_and_closes_its_details() {
    let dir = std::env::temp_dir().join(format!("coggg-details-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("page.html");
    std::fs::write(
        &file,
        "<details id=a name=g><summary id=sa>First <b id=bold>one</b></summary><p id=pa>alpha</p></details>
         <details id=b name=g open><summary id=sb>Second</summary>beta</details>
         <script>document.getElementById('a').addEventListener('toggle', () => document.title = 'toggled')</script>",
    )
    .unwrap();
    let (mut app, f) = app();
    open(&mut app, &f, Url::from_file_path(&file).unwrap().as_str());
    let opened = |app: &BrowserApp, id: &str| {
        let doc = &app.page.as_ref().unwrap().styled.doc;
        let n = doc.get_element_by_id(id).unwrap();
        doc.element(n).unwrap().attr("open").is_some()
    };
    assert!(!opened(&app, "a") && opened(&app, "b"));
    let click = |app: &mut BrowserApp, id: &str| {
        let n = {
            let doc = &app.page.as_ref().unwrap().styled.doc;
            doc.get_element_by_id(id).unwrap()
        };
        let pr = app.page_rect();
        let r = app.rendering().unwrap();
        let b = match r.layout.find(n) {
            // The triangle.
            Some(b) => b.lines[0].fragments[0].rect,
            None => r.layout.inline_rects(n)[0],
        };
        let (x, y) = middle(b);
        headless::click(app, &f, pr.x + x, pr.y + y);
    };
    click(&mut app, "bold");
    assert!(opened(&app, "a") && !opened(&app, "b"));
    assert_eq!(app.page.as_ref().unwrap().title, "toggled");
    click(&mut app, "sa");
    assert!(!opened(&app, "a"));
    let _ = std::fs::remove_dir_all(&dir);
}
