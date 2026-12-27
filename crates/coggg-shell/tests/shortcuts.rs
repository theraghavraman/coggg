//! `--key`: keys with Ctrl, Option, Command and Shift, as shortcuts of the
//! browser, in fields, and as pages see them.

use coggg_browser::Fetcher;
use coggg_shell::app::{BrowserApp, Key, Mods};
use coggg_shell::headless::{self, parse_key};

fn open(addr: &str) -> (BrowserApp, Fetcher) {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(1000.0, 800.0);
    headless::type_address(&mut app, &fetcher, addr);
    (app, fetcher)
}

/// Ctrl, Option, Command, Shift.
fn held(name: &str) -> (Key, [bool; 4]) {
    let (key, m, _) = parse_key(name).unwrap();
    (key, [m.ctrl, m.alt, m.meta, m.shift])
}

#[test]
fn names_of_keys() {
    let c = |s: &str| Key::Char(s.into());
    assert_eq!(held("Enter"), (Key::Enter, [false; 4]));
    assert_eq!(held("Shift+Tab"), (Key::Tab, [false, false, false, true]));
    assert_eq!(held("Ctrl+F"), (c("f"), [true, false, false, false]));
    assert_eq!(held("control+f"), held("Ctrl+F"));
    assert_eq!(
        held("Option+Left"),
        (Key::Left, [false, true, false, false])
    );
    assert_eq!(held("Alt+left"), held("Option+Left"));
    assert_eq!(
        held("Command+Shift+t"),
        (c("T"), [false, false, true, true])
    );
    assert_eq!(held("Shift+Cmd+T"), held("Command+Shift+t"));
    assert_eq!(held("Meta+Shift+T"), held("Command+Shift+t"));
    assert_eq!(held("Ctrl+Option+Command+Shift+F5"), (Key::F5, [true; 4]));
    // The sign itself, with and without something held.
    assert_eq!(held("+"), (c("+"), [false; 4]));
    assert_eq!(held("Ctrl++"), (c("+"), [true, false, false, false]));
    // Where the key is.
    assert_eq!(parse_key("Ctrl+F").unwrap().2, "KeyF");
    assert_eq!(parse_key("Command+1").unwrap().2, "Digit1");
    assert_eq!(parse_key("Option+Left").unwrap().2, "ArrowLeft");
    for wrong in ["", "Ctrl", "Ctrl+", "Hyper+F", "Ctrl+Nope", "Ctrl+ ", "ab"] {
        let e = parse_key(wrong).unwrap_err();
        assert_eq!(e, format!("unknown key {wrong}"));
    }
    assert_eq!(parse_key("a").unwrap().1, Mods::default());
}

#[test]
fn ctrl_and_command_shortcuts_of_the_browser() {
    for held in ["Ctrl", "Command"] {
        let (mut app, f) = open("coggg://demo/find.html");
        let press = |app: &mut BrowserApp, key: &str| {
            headless::press_key(app, &f, &format!("{held}+{key}")).unwrap();
        };
        press(&mut app, "F");
        headless::type_text(&mut app, &Fetcher::new(), "lantern");
        assert_eq!(app.find.as_ref().unwrap().count_label(), "1 of 8", "{held}");
        press(&mut app, "G");
        assert_eq!(app.find.as_ref().unwrap().count_label(), "2 of 8", "{held}");
        press(&mut app, "Shift+G");
        assert_eq!(app.find.as_ref().unwrap().count_label(), "1 of 8", "{held}");
        press(&mut app, "T");
        assert_eq!(app.tab_count(), 2, "{held}");
        press(&mut app, "W");
        assert_eq!(app.tab_count(), 1, "{held}");
        press(&mut app, "Shift+T");
        assert_eq!(app.tab_count(), 2, "{held}");
    }
}

#[test]
fn option_goes_back_and_forward() {
    let (mut app, f) = open("coggg://demo/find.html");
    headless::type_address(&mut app, &f, "coggg://demo/script.html");
    let at = |app: &BrowserApp| app.page.as_ref().unwrap().url.to_string();
    headless::press_key(&mut app, &f, "Option+Left").unwrap();
    assert_eq!(at(&app), "coggg://demo/find.html");
    headless::press_key(&mut app, &f, "Option+Right").unwrap();
    assert_eq!(at(&app), "coggg://demo/script.html");
}

#[test]
fn pages_see_what_is_held() {
    let (mut app, f) = open("coggg://demo/script.html");
    app.eval_script(
        "window.seen = []; addEventListener('keydown', e => { \
         seen.push([e.key, e.code, e.ctrlKey, e.altKey, e.metaKey, e.shiftKey].join(' ')); \
         e.preventDefault(); })",
    );
    for key in ["Ctrl+K", "Option+K", "Command+Shift+K", "Ctrl+Option+Down"] {
        headless::press_key(&mut app, &f, key).unwrap();
    }
    assert_eq!(
        app.eval_script("seen.join()"),
        "k KeyK true false false false,\
         k KeyK false true false false,\
         K KeyK false false true true,\
         ArrowDown ArrowDown true true false false"
    );
    // Nothing of it is left for what is pressed next.
    assert_eq!(app.key_place, (String::new(), false));
}
