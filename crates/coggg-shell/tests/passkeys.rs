//! Passkeys (5.0): from a page's script through the window's question to a
//! signature that the site can check.

use coggg_browser::Fetcher;
use coggg_shell::app::{BrowserApp, Key, Mods};
use coggg_shell::canvas::Canvas;
use coggg_shell::headless;
use coggg_shell::room::host::Rooms;
use ring::digest::{digest, SHA256};
use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_ASN1};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use url::Url;

const PAGE: &str = r#"<!DOCTYPE html><title>ready</title>
<button id=make style="display:block;width:300px;height:60px">Make</button>
<button id=get style="display:block;width:300px;height:60px">Sign in</button>
<script>
const hex = (b) => [...new Uint8Array(b)].map((b) => b.toString(16).padStart(2, "0")).join("");
const say = (e) => { document.title = "no " + e.name; };
make.onclick = () => navigator.credentials.create({ publicKey: {
  challenge: new Uint8Array([1, 2, 3]), rp: { name: "Test" }, user: { id: new Uint8Array([9]), name: "asha@x.test", displayName: "Asha" },
  pubKeyCredParams: [{ type: "public-key", alg: -257 }, { type: "public-key", alg: -7 }], excludeCredentials: window.mine ? [{ type: "public-key", id: mine }] : [],
  authenticatorSelection: { userVerification: "required", residentKey: "required" }, extensions: { credProps: true } } })
  .then((c) => { mine = c.rawId; const r = c.response;
    if (!(c instanceof PublicKeyCredential) || c.toJSON().id !== c.id || !c.getClientExtensionResults().credProps.rk) throw new Error("shape");
    document.title = "made " + hex(r.getPublicKey()); }).catch(say);
get.onclick = () => navigator.credentials.get({ publicKey: { challenge: new Uint8Array([7]).buffer, userVerification: "discouraged" } })
  .then((c) => { const r = c.response; document.title = ["in", hex(r.authenticatorData), hex(r.clientDataJSON), hex(r.signature), hex(r.userHandle)].join(" "); }).catch(say);
</script>"#;

fn serve() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let _ = s.read(&mut [0; 4096]);
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close";
            let _ = write!(s, "{head}\r\nContent-Length: {}\r\n\r\n{PAGE}", PAGE.len());
        }
    });
    port
}

struct Test {
    app: BrowserApp,
    f: Fetcher,
    canvas: Canvas,
}

impl Test {
    fn new(dir: &std::path::Path, rooms: bool) -> Test {
        let f = Fetcher::with_profile(dir);
        let mut app = BrowserApp::with_fetcher(f.clone());
        app.set_size(900.0, 600.0);
        if rooms {
            let exe = env!("CARGO_BIN_EXE_coggg").into();
            app.rooms = Some(Rc::new(Rooms::new(exe, f.clone(), Arc::new(|| {}))));
        }
        let canvas = Canvas::new(900, 600, 1.0);
        Test { app, f, canvas }
    }

    fn until(&mut self, what: &str, done: impl Fn(&BrowserApp) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            self.app.room_news();
            headless::settle(&mut self.app, &self.f);
            self.app.draw(&mut self.canvas);
            if done(&self.app) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let t = self.title();
        panic!("not {what}: title {t:?}, sheet {:?}", self.app.sheet);
    }

    fn title(&self) -> String {
        self.app.tab_info(self.app.active_tab()).0
    }

    fn click(&mut self, x: f32, y: f32) {
        self.app.mouse_move(x, y);
        self.app.mouse_down(x, y);
        self.app.mouse_up();
    }

    /// The sheet comes, and takes answers after a moment.
    fn asked(&mut self) -> String {
        self.until("asked", |a| a.sheet.is_some());
        // At once nothing counts.
        self.app.key(Key::Enter, Mods::default());
        let p = self.app.asking_parts().unwrap();
        self.click(p.yes.x + 5.0, p.yes.y + 5.0);
        assert!(self.app.sheet.is_some());
        std::thread::sleep(Duration::from_millis(550));
        self.app.sheet.as_ref().unwrap().title.clone()
    }

    fn pin(&mut self, pin: &str) {
        for c in pin.chars() {
            self.app.key(Key::Char(c.into()), Mods::default());
        }
        self.app.key(Key::Enter, Mods::default());
    }
}

fn title(a: &BrowserApp) -> String {
    a.tab_info(a.active_tab()).0
}

fn unhex(s: &str) -> Vec<u8> {
    let one = |i| u8::from_str_radix(&s[i..i + 2], 16).unwrap();
    (0..s.len()).step_by(2).map(one).collect()
}

fn all_of_it(rooms: bool) {
    let dir = std::env::temp_dir().join(format!("coggg-pk-{rooms}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut t = Test::new(&dir, rooms);
    let url = Url::parse(&format!("http://localhost:{}/", serve())).unwrap();
    t.app.navigate_to(url.clone());
    t.until("ready", |a| title(a) == "ready");
    let top = coggg_shell::app::TOOLBAR_H;
    let (make, get) = ((100.0, top + 30.0), (100.0, top + 90.0));

    // Nothing to sign in with yet.
    t.click(get.0, get.1);
    t.until("refused", |a| title(a) == "no NotAllowedError");
    // The user says no.
    t.click(make.0, make.1);
    assert_eq!(t.asked(), "Make a passkey for localhost?");
    t.app.key(Key::Escape, Mods::default());
    t.until("closed", |a| a.sheet.is_none());
    assert!(t.f.passkeys().all().is_empty());

    // The first one: with a new PIN, typed twice.
    t.click(make.0, make.1);
    t.asked();
    t.pin("12");
    assert!(t.app.sheet.as_ref().unwrap().bad.is_some());
    t.pin("2580");
    t.pin("2581");
    assert!(t.app.sheet.as_ref().unwrap().bad.is_some());
    t.pin("2580");
    t.pin("2580");
    t.until("made", |a| title(a).starts_with("made "));
    let key = unhex(&t.title()["made ".len()..]);
    assert_eq!(t.f.passkeys().all()[0].name, "asha@x.test");
    // The site knows this one already.
    t.click(make.0, make.1);
    t.until("known", |a| title(a) == "no InvalidStateError");

    // Signing in, by the mouse.
    t.click(get.0, get.1);
    assert_eq!(t.asked(), "Sign in to localhost?");
    if let Some(to) = std::env::var_os("COGGG_SHOT") {
        t.app.draw(&mut t.canvas);
        std::fs::write(to, t.canvas.pixmap.encode_png().unwrap()).unwrap();
    }
    let p = t.app.asking_parts().unwrap();
    assert_eq!(p.choices.len(), 1);
    // A page under it doesn't hear the press.
    t.click(p.sheet.x + 5.0, p.sheet.y + 40.0);
    assert!(t.app.sheet.is_some());
    t.click(p.yes.x + 5.0, p.yes.y + 5.0);
    t.until("in", |a| title(a).starts_with("in "));
    let said: Vec<Vec<u8>> = t.title().split(' ').skip(1).map(unhex).collect();
    let [data, client, signature, user] = &said[..] else {
        panic!("{said:?}");
    };
    let origin = url.origin().ascii_serialization();
    let client_text = String::from_utf8(client.clone()).unwrap();
    assert!(client_text.contains(&format!("\"origin\":\"{origin}\"")));
    let hash = digest(&SHA256, client);
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, &key[26..])
        .verify(&[&data[..], hash.as_ref()].concat(), signature)
        .unwrap();
    assert_eq!(user, &[9]);

    // Going elsewhere closes the question.
    t.click(get.0, get.1);
    t.asked();
    t.app.navigate_to(Url::parse("coggg://passkeys").unwrap());
    assert!(t.app.sheet.is_none());
    t.until("listed", |a| title(a) == "Passkeys");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_page_makes_a_passkey_and_signs_in() {
    all_of_it(false);
}

#[test]
fn a_page_in_a_room_makes_a_passkey_and_signs_in() {
    all_of_it(true);
}
