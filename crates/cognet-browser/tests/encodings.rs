//! Pages that aren't UTF-8 (2.2): the text, the title, linked files, links
//! and forms, over HTTP and through the cache.

use cognet_browser::{load_page, Fetcher};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use url::Url;

/// "Привет" in windows-1251.
const HELLO: &[u8] = b"\xcf\xf0\xe8\xe2\xe5\xf2";

fn server() -> (u16, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut first = String::new();
            let _ = r.read_line(&mut first);
            let mut line = String::new();
            while r.read_line(&mut line).unwrap_or(0) > 2 {
                line.clear();
            }
            let path = first.split(' ').nth(1).unwrap_or("/").to_string();
            let (ct, body): (&str, Vec<u8>) = match path.as_str() {
                "/header" => (
                    "text/html; charset=windows-1251",
                    [b"<title>" as &[u8], HELLO, b"</title>"].concat(),
                ),
                "/meta" => (
                    "text/html",
                    [
                        b"<meta charset=windows-1251><title>" as &[u8],
                        HELLO,
                        b"</title><link rel=stylesheet href=s.css><p id=p class='",
                        HELLO,
                        b"'>",
                        HELLO,
                        b"</p><a id=a href='/find?q=",
                        HELLO,
                        b"'>x</a><script src=s.js></script>",
                    ]
                    .concat(),
                ),
                "/s.css" => (
                    "text/css",
                    [b"." as &[u8], HELLO, b"{color:#123456}"].concat(),
                ),
                "/s.js" => (
                    "text/javascript",
                    [b"var a='" as &[u8], HELLO, b"'"].concat(),
                ),
                "/plain" => ("text/plain; charset=windows-1251", HELLO.to_vec()),
                _ => ("text/html", b"?".to_vec()),
            };
            log.lock().unwrap().push(path);
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nCache-Control: max-age=600\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(&body);
        }
    });
    (port, seen)
}

#[test]
fn a_page_in_another_encoding_reads_right() {
    let (port, seen) = server();
    let f = Fetcher::new();
    let at = |p: &str| Url::parse(&format!("http://127.0.0.1:{port}{p}")).unwrap();
    assert_eq!(load_page(&f, &at("/header")).title, "Привет");
    // Again from the cache: the encoding is kept with the page.
    assert_eq!(load_page(&f, &at("/header")).title, "Привет");
    assert_eq!(seen.lock().unwrap().len(), 1);

    let page = load_page(&f, &at("/meta"));
    assert_eq!(
        (page.title.as_str(), page.encoding.name()),
        ("Привет", "windows-1251")
    );
    let doc = &page.styled.doc;
    let p = doc.get_element_by_id("p").unwrap();
    assert_eq!(doc.text_content(p), "Привет");
    let fonts = cognet_engine::FontSet::new();
    let r = page.render(800.0, &fonts);
    let c = r.styles.get(p).unwrap().color;
    assert_eq!(
        (c.r, c.g, c.b),
        (0x12, 0x34, 0x56),
        "the style sheet's selector matched"
    );
    assert_eq!(page.scripts[0].text, "var a='Привет'");
    let link = page
        .link_target(doc.get_element_by_id("a").unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(link.query(), Some("q=%CF%F0%E8%E2%E5%F2"));

    let page = load_page(&f, &at("/plain"));
    assert!(page
        .styled
        .doc
        .text_content(page.styled.doc.root())
        .contains("Привет"));
}
