//! Downloads (Cognet 2.0 beta), against a local server on 127.0.0.1.

use cognet_browser::{load_page, Fetcher};
use cognet_shell::app::BrowserApp;
use cognet_shell::headless;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::thread;
use url::Url;

const ZIP: &[u8] = b"PK\x03\x04 pretend zip bytes \x00\x01\x02";

fn respond(mut stream: TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
    }
    let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
    let (ct, extra, body): (&str, &str, Vec<u8>) = match path.as_str() {
        "/page.html" => (
            "text/html",
            "",
            br#"<title>Files</title><p><a id=zip href="/files/app.zip" style="display:block;padding:20px">Get the zip</a></p>"#.to_vec(),
        ),
        "/files/app.zip" => ("application/zip", "", ZIP.to_vec()),
        "/report" => (
            "text/plain",
            "Content-Disposition: attachment; filename=\"Q4 report.txt\"\r\n",
            b"numbers".to_vec(),
        ),
        _ => ("text/plain", "", b"no route".to_vec()),
    };
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&body);
}

fn server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for s in listener.incoming().flatten() {
            thread::spawn(move || respond(s));
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("cognet-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn a_file_link_saves_the_file_and_keeps_the_page() {
    let base = server();
    let dir = temp_dir("dl-link");
    let fetcher = Fetcher::new();
    fetcher.set_download_dir(Some(dir.clone()));
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(1000.0, 700.0);
    app.navigate_to(Url::parse(&format!("{base}/page.html")).unwrap());
    headless::settle(&mut app, &fetcher);
    assert_eq!(app.window_title(), "Files - Cognet");
    // Click the link (the inspector selection gives us its box).
    let r = app.rendering().unwrap().clone();
    let node = app
        .page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id("zip")
        .unwrap();
    let b = r
        .layout
        .find(node)
        .expect("link has a box")
        .dims
        .border_box();
    let pr = app.page_rect();
    headless::click(&mut app, &fetcher, pr.x + b.x + 10.0, pr.y + b.y + 10.0);
    app.mouse_move(-1.0, -1.0);

    assert_eq!(
        app.page.as_ref().unwrap().url.path(),
        "/page.html",
        "the page stays"
    );
    assert!(
        app.status_text().starts_with("Downloaded app.zip"),
        "{}",
        app.status_text()
    );
    assert_eq!(std::fs::read(dir.join("app.zip")).unwrap(), ZIP);
    assert_eq!(fetcher.downloads().len(), 1);
    assert_eq!(
        app.nav.history.entries().len(),
        1,
        "a download isn't a history entry"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn attachments_use_the_servers_name_and_never_overwrite() {
    let base = server();
    let dir = temp_dir("dl-attach");
    let fetcher = Fetcher::new();
    fetcher.set_download_dir(Some(dir.clone()));
    let url = Url::parse(&format!("{base}/report")).unwrap();
    let p1 = load_page(&fetcher, &url);
    let p2 = load_page(&fetcher, &url);
    let d1 = p1.download.expect("saved");
    let d2 = p2.download.expect("saved");
    assert_eq!(d1.file_name, "Q4 report.txt");
    assert_eq!(d2.file_name, "Q4 report (1).txt");
    assert!(p1.title.starts_with("Downloaded"), "{}", p1.title);
    let list = load_page(&fetcher, &Url::parse("cognet://downloads").unwrap());
    let text = list.styled.doc.text_content(list.styled.doc.root());
    assert!(text.contains("Q4 report (1).txt"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn without_a_downloads_folder_nothing_is_written() {
    let base = server();
    let fetcher = Fetcher::new();
    let p = load_page(
        &fetcher,
        &Url::parse(&format!("{base}/files/app.zip")).unwrap(),
    );
    assert!(p.download.is_none());
    assert!(p.is_error());
}
