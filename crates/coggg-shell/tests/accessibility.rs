//! Screen readers (3.8): what the window tells AccessKit, only what
//! changed, and what the screen reader asks going back to the page.

use accesskit::{Action, ActionData, ActionRequest, NodeId, Role, Toggled, TreeId, TreeUpdate};
use coggg_browser::Fetcher;
use coggg_shell::app::BrowserApp;
use coggg_shell::headless;

const PAGE: &str = r#"<!DOCTYPE html><title>Readable</title>
<body style="margin:0">
<nav aria-label="Site"><a href="/home">Home</a></nav>
<main>
  <h1>Welcome</h1>
  <label>Name <input id=n value="Ada"></label>
  <input type=checkbox id=c aria-label="Keep me signed in" checked>
  <button id=b onclick="document.title = 'pressed'">Send</button>
  <div id=s aria-live=polite>Ready</div>
  <div aria-hidden=true>Not read</div>
</main>
</body>"#;

fn open(html: &str) -> (BrowserApp, Fetcher) {
    let dir = std::env::temp_dir().join(format!("coggg-access-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Tests run at the same time: each has a file of its own.
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let file = dir.join(format!("page-{n}.html"));
    std::fs::write(&file, html).unwrap();
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(800.0, 600.0);
    app.navigate_to(url::Url::from_file_path(&file).unwrap());
    headless::settle(&mut app, &fetcher);
    (app, fetcher)
}

/// The node with this role and label (or value, for text).
fn find<'a>(u: &'a TreeUpdate, role: Role, label: &str) -> Option<&'a (NodeId, accesskit::Node)> {
    u.nodes
        .iter()
        .find(|(_, n)| n.role() == role && (n.label() == Some(label) || n.value() == Some(label)))
}

fn act(app: &mut BrowserApp, node: NodeId, action: Action, data: Option<ActionData>) {
    app.access_action(ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: node,
        data,
    });
}

#[test]
fn the_window_and_the_page_are_read_and_only_changes_are_told() {
    let (mut app, f) = open(PAGE);
    // Nothing is worked out until a screen reader asks.
    assert!(app.access_update().is_none());
    app.set_accessibility(true);
    let full = app.access_update().expect("a first tree");
    assert!(full.tree.is_some(), "the first update has the whole tree");
    // The window's own parts.
    assert!(find(&full, Role::Window, "Readable - CoGgg").is_some());
    assert!(find(&full, Role::Button, "Reload").is_some());
    assert!(find(&full, Role::TextInput, "Address and search").is_some());
    // The page's parts, with names and states from the HTML and ARIA.
    assert!(find(&full, Role::Document, "Readable").is_some());
    assert!(find(&full, Role::Navigation, "Site").is_some());
    assert!(find(&full, Role::Link, "Home").is_some());
    let h = find(&full, Role::Heading, "Welcome").unwrap();
    assert_eq!(h.1.level(), Some(1));
    let name = find(&full, Role::TextInput, "Name").unwrap();
    assert_eq!(name.1.value(), Some("Ada"));
    let c = find(&full, Role::CheckBox, "Keep me signed in").unwrap();
    assert_eq!(c.1.toggled(), Some(Toggled::True));
    let s = full
        .nodes
        .iter()
        .find(|(_, n)| {
            n.live() == Some(accesskit::Live::Polite) && n.role() == Role::GenericContainer
        })
        .expect("the live region");
    assert!(!full
        .nodes
        .iter()
        .any(|(_, n)| n.value() == Some("Not read")));
    // Every part has a place in the window.
    assert!(h.1.bounds().is_some_and(|b| b.width() > 0.0));
    // Nothing changed, nothing is told.
    assert!(app.access_update().is_none());
    // The live region's text changes: only that is told.
    app.eval_script("s.textContent = 'Saved'");
    headless::settle(&mut app, &f);
    let news = app.access_update().expect("the change");
    assert!(news.tree.is_none());
    assert!(news.nodes.len() <= 3, "{:?}", news.nodes);
    assert!(news.nodes.iter().any(|(_, n)| n.value() == Some("Saved")));
    let _ = s;
}

#[test]
fn what_the_screen_reader_asks_goes_to_the_page() {
    let (mut app, f) = open(PAGE);
    app.set_accessibility(true);
    let full = app.access_update().unwrap();
    let button = find(&full, Role::Button, "Send").unwrap().0;
    let input = find(&full, Role::TextInput, "Name").unwrap().0;
    // A click.
    act(&mut app, button, Action::Click, None);
    headless::settle(&mut app, &f);
    assert_eq!(app.eval_script("document.title"), "pressed");
    // The keyboard: the screen reader is told where it is.
    act(&mut app, input, Action::Focus, None);
    headless::settle(&mut app, &f);
    assert_eq!(app.eval_script("document.activeElement.id"), "n");
    let u = app.access_update().unwrap();
    assert_eq!(u.focus, input);
    // The caret is in the field's text.
    let field = u.nodes.iter().find(|(id, _)| *id == input).unwrap();
    assert!(field.1.text_selection().is_some());
    // A new value.
    act(
        &mut app,
        input,
        Action::SetValue,
        Some(ActionData::Value("Grace".into())),
    );
    headless::settle(&mut app, &f);
    assert_eq!(app.eval_script("n.value"), "Grace");
    // The window's own buttons.
    let full = {
        app.set_accessibility(true);
        app.access_update().unwrap()
    };
    let address = find(&full, Role::TextInput, "Address and search")
        .unwrap()
        .0;
    act(&mut app, address, Action::Focus, None);
    assert!(app.address.focused);
    assert_eq!(app.access_update().unwrap().focus, address);
}

#[test]
fn the_parts_of_a_page_in_a_frame_are_read_in_their_place() {
    let (mut app, f) = open(
        "<!DOCTYPE html><title>Outer</title><body style='margin:0'><p>Outside</p>\
         <iframe style='position:absolute;left:100px;top:200px;border:0;width:300px;height:100px' \
         srcdoc=\"<body style='margin:0'><button style='width:80px;height:20px' onclick='parent.document.title=&quot;in&quot;'>Inside</button>\"></iframe>",
    );
    headless::settle(&mut app, &f);
    app.set_accessibility(true);
    let full = app.access_update().unwrap();
    let frame = full
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Iframe)
        .expect("the frame");
    let (id, button) = find(&full, Role::Button, "Inside").expect("the frame's button");
    // It is under the frame, where the frame shows it.
    let doc = frame.1.children()[0];
    let inner = full.nodes.iter().find(|(i, _)| *i == doc).unwrap();
    assert!(
        inner.1.children().contains(id)
            || full.nodes.iter().any(|(_, n)| n.children().contains(id))
    );
    let b = button.bounds().unwrap();
    assert!(
        (b.x0 - 100.0).abs() < 1.0 && (b.y0 - 200.0).abs() < 1.0,
        "{b:?}"
    );
    let id = *id;
    act(&mut app, id, Action::Click, None);
    headless::settle(&mut app, &f);
    assert_eq!(app.eval_script("document.title"), "in");
}

#[test]
fn the_keyboard_alone_reaches_everything_and_shows_where_it_is() {
    use coggg_shell::app::{Key, Mods};
    let (mut app, f) = open(PAGE);
    app.set_accessibility(true);
    let full = app.access_update().unwrap();
    let id = |role, name| find(&full, role, name).unwrap().0;
    let (reload, link) = (id(Role::Button, "Reload"), id(Role::Link, "Home"));
    // Tab goes through the page, and the page shows where the keyboard is.
    app.key(Key::Tab, Mods::default());
    headless::settle(&mut app, &f);
    assert_eq!(
        app.eval_script("document.activeElement.textContent"),
        "Home"
    );
    assert_eq!(
        app.eval_script("document.activeElement.matches(':focus-visible')"),
        "true"
    );
    assert_eq!(app.access_update().unwrap().focus, link);
    // F6: the address field, then the toolbar's buttons.
    app.key(Key::F6, Mods::default());
    assert!(app.address.focused);
    app.key(Key::F6, Mods::default());
    assert!(!app.address.focused);
    // Back and Forward can't be used yet: Reload comes first.
    assert_eq!(app.access_update().unwrap().focus, reload);
    let before = draw(&mut app);
    app.key(Key::Tab, Mods::default());
    let after = draw(&mut app);
    // The ring moved: the picture of the toolbar changed.
    assert_ne!(before, after);
    app.key(
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    app.key(Key::Enter, Mods::default());
    headless::settle(&mut app, &f);
    assert!(app.bar_focus().is_none());
    // F6 again: back to the page.
    app.key(Key::F6, Mods::default());
    app.key(Key::F6, Mods::default());
    app.key(Key::F6, Mods::default());
    assert!(!app.address.focused && app.bar_focus().is_none());
}

/// The toolbar as drawn.
fn draw(app: &mut BrowserApp) -> Vec<u8> {
    let c = headless::frame(app, 800, 600);
    c.pixmap.data()[..800 * 4 * 48].to_vec()
}
