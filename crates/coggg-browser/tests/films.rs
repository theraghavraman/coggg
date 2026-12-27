//! Films are loaded in parts (3.6), piece by piece as they arrive.

use coggg_browser::scriptnet::{How, ScriptPart, ScriptRequest, ScriptResponse};
use coggg_browser::Fetcher;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use url::Url;

fn film() -> Vec<u8> {
    (0..5000u32).map(|i| (i % 251) as u8).collect()
}

/// A server that gives parts of one film, and the heads of what it was asked.
fn serve() -> (String, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let heads = Arc::new(Mutex::new(Vec::new()));
    let seen = heads.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
                head.push(b[0]);
            }
            let head = String::from_utf8_lossy(&head).to_lowercase();
            let range = head.lines().find_map(|l| l.strip_prefix("range: bytes="));
            let from = range.and_then(|r| r.split_once('-')?.0.parse::<usize>().ok());
            seen.lock().unwrap().push(head.clone());
            let (film, a) = (film(), from.unwrap_or(0));
            let head = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\n\
                 Content-Range: bytes {a}-4999/5000\r\nConnection: close\r\n\r\n",
                film.len() - a
            );
            let _ = s.write_all(&[head.as_bytes(), &film[a..]].concat());
        }
    });
    (base, heads)
}

fn ask(url: &str, range: &str, mode: &str, destination: &str) -> ScriptRequest {
    ScriptRequest {
        url: url.into(),
        method: "GET".into(),
        headers: vec![("Range".into(), range.into())],
        body: None,
        include_credentials: true,
        how: How {
            mode: mode.into(),
            destination: destination.into(),
            ..Default::default()
        },
    }
}

fn get(page: &str, req: &ScriptRequest) -> Result<(ScriptResponse, Vec<u8>), String> {
    let (mut head, mut body, mut failed) = (None, Vec::new(), None);
    let page = Url::parse(page).unwrap();
    Fetcher::new().script_stream(&page, req, &mut |p| {
        match p {
            ScriptPart::Head(h) => head = Some(h),
            ScriptPart::Body(b) => body.extend(b),
            ScriptPart::End => {}
            ScriptPart::Failed(e) => failed = Some(e),
        }
        true
    });
    match failed {
        Some(e) => Err(e),
        None => Ok((head.unwrap(), body)),
    }
}

fn header<'a>(r: &'a ScriptResponse, n: &str) -> Option<&'a str> {
    let h = r.headers.iter().find(|h| h.0 == n);
    h.map(|h| h.1.as_str())
}

#[test]
fn a_part_of_a_film_of_another_site() {
    let (base, heads) = serve();
    let (other, _) = serve();
    let r = get(&other, &ask(&base, "bytes=1000-", "no-cors", "video"));
    let (head, body) = r.unwrap();
    assert_eq!((head.status, head.kind.as_str()), (206, "opaque"));
    assert_eq!(header(&head, "content-range"), Some("bytes 1000-4999/5000"));
    assert_eq!(body, film()[1000..]);
    let asked = heads.lock().unwrap().remove(0);
    assert!(asked.contains("range: bytes=1000-\r\n"), "{asked}");
    assert!(asked.contains("accept-encoding: identity\r\n"), "{asked}");
    // A script can't do that by itself.
    get(&other, &ask(&base, "bytes=1000-", "no-cors", "")).unwrap();
    let asked = heads.lock().unwrap().remove(0);
    assert!(!asked.contains("range:"), "{asked}");
}

#[test]
fn a_film_on_this_computer() {
    let path = std::env::temp_dir().join(format!("coggg-film-{}.mp4", std::process::id()));
    std::fs::write(&path, film()).unwrap();
    let url = Url::from_file_path(&path).unwrap().to_string();
    let page = "file:///somewhere/page.html";
    let all = [
        get(page, &ask(&url, "bytes=4900-9999", "no-cors", "audio")),
        get(page, &ask(&url, "bytes=5000-", "no-cors", "audio")),
        // Only a page that is a file too may play it, and no script reads it.
        get(
            "http://127.0.0.1/",
            &ask(&url, "bytes=0-", "no-cors", "audio"),
        ),
        get(page, &ask(&url, "bytes=0-", "no-cors", "")),
    ];
    std::fs::remove_file(&path).unwrap();
    let [part, after, web, script] = all;
    let (head, body) = part.unwrap();
    assert_eq!(header(&head, "content-range"), Some("bytes 4900-4999/5000"));
    assert_eq!((head.status, body), (206, film()[4900..].to_vec()));
    let (head, body) = after.unwrap();
    assert_eq!(header(&head, "content-range"), Some("bytes */5000"));
    assert_eq!((head.status, body.len()), (416, 0));
    assert!(web.is_err() && script.is_err());
}
