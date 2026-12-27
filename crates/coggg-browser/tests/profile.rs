//! Cookies, the HTTP cache, history and bookmarks (CoGgg 0.7), against a
//! local test server that records what it was sent.

use coggg_browser::{Fetcher, Tab};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use url::Url;

#[derive(Default)]
struct Log {
    /// (path, Cookie header, If-None-Match header)
    requests: Vec<(String, Option<String>, Option<String>)>,
}

fn respond(mut stream: TcpStream, log: Arc<Mutex<Log>>, port: u16) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
    let mut cookie = None;
    let mut inm = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
            break;
        }
        let (k, v) = line.split_once(':').unwrap_or(("", ""));
        match k.to_ascii_lowercase().as_str() {
            "cookie" => cookie = Some(v.trim().to_string()),
            "if-none-match" => inm = Some(v.trim().to_string()),
            _ => {}
        }
    }
    log.lock()
        .unwrap()
        .requests
        .push((path.clone(), cookie, inm.clone()));
    let (status, headers, body): (&str, Vec<String>, String) = match path.as_str() {
        "/login" => (
            "200 OK",
            vec![
                "Content-Type: text/html".into(),
                "Set-Cookie: sid=abc; Path=/; Max-Age=3600".into(),
                "Set-Cookie: tmp=1".into(),
            ],
            "<title>Logged in</title>".into(),
        ),
        "/account" => (
            "200 OK",
            vec!["Content-Type: text/html".into()],
            "<title>Account</title>".into(),
        ),
        "/fresh.css" => (
            "200 OK",
            vec![
                "Content-Type: text/css".into(),
                "Cache-Control: max-age=600".into(),
            ],
            "p { color: green }".into(),
        ),
        "/etag.css" if inm.as_deref() == Some("\"v1\"") => (
            "304 Not Modified",
            vec!["ETag: \"v1\"".into()],
            String::new(),
        ),
        "/etag.css" => (
            "200 OK",
            vec![
                "Content-Type: text/css".into(),
                "Cache-Control: no-cache".into(),
                "ETag: \"v1\"".into(),
            ],
            "p { color: blue }".into(),
        ),
        "/nostore.css" => (
            "200 OK",
            vec![
                "Content-Type: text/css".into(),
                "Cache-Control: no-store, max-age=600".into(),
            ],
            "p { color: red }".into(),
        ),
        "/page.html" => (
            "200 OK",
            vec!["Content-Type: text/html".into()],
            format!(
                r#"<title>Page</title><link rel=stylesheet href="/fresh.css"><link rel=stylesheet href="/etag.css"><link rel=stylesheet href="/nostore.css"><link rel=stylesheet href="http://localhost:{port}/third.css"><p id=p>x</p>"#
            ),
        ),
        "/third.css" => (
            "200 OK",
            vec!["Content-Type: text/css".into()],
            String::new(),
        ),
        _ => ("404 Not Found", vec![], String::new()),
    };
    let mut resp = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for h in headers {
        resp.push_str(&h);
        resp.push_str("\r\n");
    }
    resp.push_str("\r\n");
    resp.push_str(&body);
    let _ = stream.write_all(resp.as_bytes());
}

fn server() -> (u16, Arc<Mutex<Log>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let log = Arc::new(Mutex::new(Log::default()));
    let l2 = log.clone();
    thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let l = l2.clone();
            thread::spawn(move || respond(s, l, port));
        }
    });
    (port, log)
}

fn url(port: u16, host: &str, path: &str) -> Url {
    Url::parse(&format!("http://{host}:{port}{path}")).unwrap()
}

fn requests_for(log: &Arc<Mutex<Log>>, path: &str) -> Vec<(Option<String>, Option<String>)> {
    log.lock()
        .unwrap()
        .requests
        .iter()
        .filter(|r| r.0 == path)
        .map(|r| (r.1.clone(), r.2.clone()))
        .collect()
}

#[test]
fn cookies_are_stored_and_sent_back() {
    let (port, log) = server();
    let mut tab = Tab::new();
    tab.navigate(url(port, "127.0.0.1", "/login"));
    tab.navigate(url(port, "127.0.0.1", "/account"));
    let sent = requests_for(&log, "/account");
    assert_eq!(sent[0].0.as_deref(), Some("sid=abc; tmp=1"));
    assert_eq!(tab.fetcher.cookies().len(), 2);
}

#[test]
fn third_party_cookies_are_blocked() {
    let (port, log) = server();
    let mut tab = Tab::new();
    // localhost sets a cookie as a top-level page...
    tab.navigate(url(port, "localhost", "/login"));
    // ...which isn't sent when a 127.0.0.1 page loads a sheet from it.
    tab.navigate(url(port, "127.0.0.1", "/page.html"));
    let third = requests_for(&log, "/third.css");
    assert_eq!(third.len(), 1);
    assert_eq!(third[0].0, None, "third-party request carried a cookie");
}

#[test]
fn cache_serves_fresh_entries_and_revalidates_stale_ones() {
    let (port, log) = server();
    let mut tab = Tab::new();
    let page = url(port, "127.0.0.1", "/page.html");
    tab.navigate(page.clone());
    tab.navigate(page.clone());
    assert_eq!(
        requests_for(&log, "/fresh.css").len(),
        1,
        "fresh: served from cache"
    );
    let etag = requests_for(&log, "/etag.css");
    assert_eq!(etag.len(), 2);
    assert_eq!(
        etag[1].1.as_deref(),
        Some("\"v1\""),
        "revalidated with If-None-Match"
    );
    assert_eq!(
        requests_for(&log, "/nostore.css").len(),
        2,
        "no-store is never cached"
    );
    // The 304 still gives the page its sheet.
    let p = tab.page.as_ref().unwrap();
    assert!(p.sheet_log.iter().any(|l| l.contains("etag.css")));
    // Reload revalidates even fresh entries.
    tab.reload();
    assert_eq!(requests_for(&log, "/fresh.css").len(), 2);
    assert!(tab.fetcher.cache().hits >= 1);
    assert!(tab.fetcher.cache().revalidations >= 1);
}

#[test]
fn history_bookmarks_and_internal_pages() {
    let mut tab = Tab::new();
    tab.navigate(Url::parse("coggg://demo/index.html").unwrap());
    tab.navigate(Url::parse("coggg://demo/tables.html").unwrap());
    {
        let mut p = tab.fetcher.profile();
        assert_eq!(p.visits.len(), 2);
        p.toggle_bookmark("coggg://demo/tables.html", "Tables", 0);
    }
    tab.navigate(Url::parse("coggg://history").unwrap());
    let page = tab.page.as_ref().unwrap();
    assert_eq!(page.title, "History");
    let links: Vec<_> = page.styled.doc.find_all("a");
    assert!(links.len() >= 2);
    tab.navigate(Url::parse("coggg://bookmarks").unwrap());
    let doc = &tab.page.as_ref().unwrap().styled.doc;
    let marked = |doc: &coggg_engine::Document| {
        doc.find_all("a")
            .into_iter()
            .filter(|&a| {
                doc.element(a).and_then(|e| e.attr("href")) == Some("coggg://demo/tables.html")
            })
            .count()
    };
    assert_eq!(marked(doc), 1);
    tab.navigate(Url::parse("coggg://newtab").unwrap());
    assert_eq!(tab.page.as_ref().unwrap().title, "New tab");
    // Internal pages are not themselves history.
    assert_eq!(tab.fetcher.profile().visits.len(), 2);
}

#[test]
fn profile_folder_keeps_everything_across_restarts() {
    let (port, _log) = server();
    let dir = std::env::temp_dir().join(format!("coggg-profile-it-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    {
        let mut tab = Tab::with_fetcher(Fetcher::with_profile(&dir));
        tab.navigate(url(port, "127.0.0.1", "/login"));
        tab.navigate(url(port, "127.0.0.1", "/page.html"));
        tab.fetcher
            .profile()
            .toggle_bookmark("https://example.com/", "Example", 1);
    }
    let f = Fetcher::with_profile(&dir);
    // Only the persistent cookie survives a restart.
    assert_eq!(f.cookies().len(), 1);
    assert_eq!(f.profile().visits.len(), 2);
    assert!(f.profile().is_bookmarked("https://example.com/"));
    assert!(f
        .cache()
        .lookup(url(port, "127.0.0.1", "/fresh.css").as_str())
        .is_some());
    f.clear_browsing_data();
    let f = Fetcher::with_profile(&dir);
    assert!(f.cookies().is_empty() && f.profile().visits.is_empty());
    assert!(
        f.profile().is_bookmarked("https://example.com/"),
        "bookmarks are kept"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Bookmarks from the file another browser exported, chosen on the page.
#[test]
fn bookmarks_come_over_from_a_file() {
    use coggg_browser::net::PostData;
    let dir = std::env::temp_dir().join(format!("coggg-import-it-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("theirs.html");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        &file,
        "<DL><DT><A HREF=\"https://a.test/\">Mine</A><DT><H3>Work & co</H3><DL><DT><A HREF=\"https://b.test/\">B</A></DL></DL>",
    )
    .unwrap();
    let f = Fetcher::with_profile(&dir.join("p"));
    f.profile().toggle_bookmark("https://a.test/", "Kept", 1);
    let text = |post: Option<PostData>| {
        let own = Url::parse("coggg://bookmarks").unwrap();
        let page = coggg_browser::load_page_opts(&f, &own, false, post);
        let doc = &page.styled.doc;
        doc.text_content(doc.root())
    };
    assert!(text(None).contains("Bring your bookmarks over"));
    let picked = f.add_picks(vec![(file, String::new())], "");
    let mut post = PostData {
        content_type: "multipart/form-data; boundary=x".into(),
        body: b"--x\r\n\r\n--x--".to_vec(),
        uploads: vec![(5, picked[0].token)],
    };
    let t = text(Some(post.clone()));
    assert!(
        t.contains("Brought 1 bookmark over from the file. You had 1 already."),
        "{t}"
    );
    assert!(t.contains("Kept") && t.contains("Work & co") && !t.contains("Mine"));
    // It is there the next time, with its folder.
    let again = Fetcher::with_profile(&dir.join("p"));
    assert_eq!(again.profile().bookmarks[1].folder, "Work & co");
    // Not a file that a web page was given.
    let picked = f.add_picks(
        vec![(dir.join("theirs.html"), String::new())],
        "https://evil.test",
    );
    post.uploads = vec![(5, picked[0].token)];
    assert!(!text(Some(post)).contains("already."));
    let _ = std::fs::remove_dir_all(dir);
}
