//! Fonts and `@import`ed style sheets of a page (2.3), from a local server
//! on 127.0.0.1.

use cognet_browser::{fonts, load_fonts_sync, load_page, Fetcher, Page};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use url::Url;

const TTF: &[u8] = include_bytes!("../../../fixtures/fonts/boxes.ttf");
const WOFF: &[u8] = include_bytes!("../../../fixtures/fonts/boxes.woff");
const WOFF2: &[u8] = include_bytes!("../../../fixtures/fonts/boxes.woff2");

fn file(path: &str) -> Option<(&'static str, Vec<u8>)> {
    let css = |s: &str| Some(("text/css", s.as_bytes().to_vec()));
    match path {
        "/" => Some((
            "text/html",
            b"<!DOCTYPE html><link rel=stylesheet href=css/main.css><style>@import 'css/late.css'; #c { color: rgb(3, 0, 0) }</style>
              <p id=a>A</p><p id=b>A</p><p id=c>A</p><p id=d>A</p><p id=e>A</p>"
                .to_vec(),
        )),
        "/css/main.css" => css(
            "@charset \"utf-8\"; @import url(parts/base.css);
             @import \"print.css\" print; @import url('wide.css') screen and (min-width: 5000px);
             @import url(layered.css) layer(low); @import url(no.css) supports(display: nonsense);
             @import 'main.css';
             #a { color: rgb(1, 0, 0) } @import url(toolate.css);",
        ),
        "/css/parts/base.css" => css(
            "@import url(deeper.css); #a, #b { color: rgb(2, 0, 0) }
             @font-face { font-family: One; src: url(../../f/one.woff2) format('woff2') }
             @font-face { font-family: Two; src: url(missing.woff2), url(/f/two.woff) }",
        ),
        "/css/parts/deeper.css" => css("body { font-family: One } #b { font-family: Two } #d { color: rgb(4, 0, 0) }"),
        "/css/layered.css" => css("#d { color: rgb(9, 0, 0) } #e { color: rgb(5, 0, 0) }"),
        "/css/late.css" => css("#c { color: rgb(8, 0, 0) } #b { background: url(pic.png) }"),
        "/css/print.css" | "/css/wide.css" | "/css/toolate.css" | "/css/no.css" => css("p { color: rgb(7, 0, 0) !important }"),
        "/f/one.woff2" => Some(("font/woff2", WOFF2.to_vec())),
        "/f/two.woff" => Some(("font/woff", WOFF.to_vec())),
        _ => None,
    }
}

fn server() -> (String, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = asked.clone();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let log = log.clone();
            std::thread::spawn(move || {
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut first = String::new();
                let _ = r.read_line(&mut first);
                let mut line = String::new();
                while r.read_line(&mut line).unwrap_or(0) > 2 {
                    line.clear();
                }
                let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
                let (status, kind, body) = match file(&path) {
                    Some((k, b)) => ("200 OK", k, b),
                    None => ("404 Not Found", "text/plain", Vec::new()),
                };
                log.lock().unwrap().push(path);
                let head = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(&body);
            });
        }
    });
    (base, asked)
}

fn style<'a>(p: &'a Page, id: &str) -> &'a cognet_engine::style::ComputedStyle {
    let n = p.styled.doc.get_element_by_id(id).unwrap();
    p.styled.styles.get(n).unwrap()
}

#[test]
fn imported_sheets_and_the_fonts_in_them() {
    let (base, asked) = server();
    let f = Fetcher::new();
    let mut p = load_page(&f, &Url::parse(&base).unwrap());
    let red = |p: &Page, id: &str| style(p, id).color.r;
    // Imported sheets come before the rules of the sheet that imports them;
    // print, narrow, unsupported and misplaced ones don't count.
    assert_eq!(
        ["a", "b", "c", "d", "e"].map(|i| red(&p, i)),
        [1, 2, 3, 4, 5]
    );
    let files = |a: &Mutex<Vec<String>>| {
        let mut v = std::mem::take(&mut *a.lock().unwrap());
        v.sort();
        v
    };
    let got = files(&asked);
    assert!(
        !got.iter()
            .any(|g| g.contains("no.css") || g.contains("toolate")),
        "{got:?}"
    );
    assert_eq!(got.iter().filter(|g| *g == "/css/main.css").count(), 1);

    // Addresses count from the sheet they are written in.
    load_fonts_sync(&f, &mut p);
    assert_eq!(
        files(&asked),
        ["/css/parts/missing.woff2", "/f/one.woff2", "/f/two.woff"]
    );
    let (one, two) = (style(&p, "a").web_font, style(&p, "b").web_font);
    assert!(one != 0 && two != 0 && one != two);
    let bg = style(&p, "b").background_image.clone().unwrap();
    assert_eq!(bg.base.unwrap(), format!("{base}/css/late.css"));
    let log = p.sheet_log.join("\n");
    assert!(
        log.contains("Loaded font") && log.contains("Could not use font"),
        "{log}"
    );
}

#[test]
fn packed_fonts_are_unpacked_and_nonsense_refused() {
    use cognet_engine::webfont::FontData;
    for packed in [TTF, WOFF, WOFF2] {
        let out = fonts::unpack(packed.to_vec()).unwrap();
        FontData::parse(out).unwrap();
    }
    for bad in [
        &b""[..],
        b"wOF2",
        b"wOFF\0\0",
        b"<!DOCTYPE html>",
        &WOFF2[..200],
        &WOFF[..300],
    ] {
        assert!(fonts::unpack(bad.to_vec()).is_err());
    }
    // A table that claims to be four gigabytes.
    let mut huge = WOFF.to_vec();
    huge[44 + 12..44 + 16].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(fonts::unpack(huge).is_err());
}

#[test]
fn fonts_written_into_the_style_sheet() {
    let hex: String = TTF.iter().map(|b| format!("%{b:02X}")).collect();
    let mut p = cognet_browser::page_from_html(
        &Url::parse("https://example.com/").unwrap(),
        &format!("<style>@font-face {{ font-family: F; src: url('data:font/ttf,{hex}') }} p {{ font-family: F }}</style><p id=p>A</p>"),
        None,
    );
    load_fonts_sync(&Fetcher::new(), &mut p);
    assert_ne!(style(&p, "p").web_font, 0, "{:?}", p.sheet_log);
}
