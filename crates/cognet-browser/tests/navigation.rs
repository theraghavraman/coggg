//! Navigation tests against bundled pages and a local HTTP server on
//! 127.0.0.1. Nothing here touches the public internet.

use cognet_browser::{bundled, load_page, parse_address, Fetcher, NavError, Tab};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

static RESPONSIVE_CSS_HITS: AtomicUsize = AtomicUsize::new(0);
use url::Url;

struct Server {
    base: String,
}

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
    let (status, headers, body): (&str, Vec<(&str, &str)>, String) = match path.as_str() {
        "/start.html" => (
            "200 OK",
            vec![("Content-Type", "text/html; charset=utf-8")],
            r#"<title>Start</title><a id=rel href="sub/page.html">rel</a> <a id=redir href="/redirect">redirect</a>"#.into(),
        ),
        "/sub/page.html" => ("200 OK", vec![("Content-Type", "text/html")], "<title>Sub page</title><p>sub</p>".into()),
        "/redirect" => ("302 Found", vec![("Location", "/dir/final.html")], String::new()),
        "/redirect-relative" => ("301 Moved Permanently", vec![("Location", "dir/final.html")], String::new()),
        "/dir/final.html" => (
            "200 OK",
            vec![("Content-Type", "text/html")],
            r#"<title>Final</title><link rel=stylesheet href="style.css"><a id=next href="next.html">next</a><p id=p>styled</p>"#.into(),
        ),
        "/dir/style.css" => ("200 OK", vec![("Content-Type", "text/css")], "#p { color: #ff0000 }\n".into()),
        "/dir/next.html" => ("200 OK", vec![("Content-Type", "text/html")], "<title>Next</title>next".into()),
        "/loop" => ("302 Found", vec![("Location", "/loop")], String::new()),
        "/responsive.html" => (
            "200 OK",
            vec![("Content-Type", "text/html")],
            r#"<link rel=stylesheet href="responsive.css"><div id=row><div id=a>a</div><div id=b>b</div></div>"#.into(),
        ),
        "/responsive.css" => {
            RESPONSIVE_CSS_HITS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            (
                "200 OK",
                vec![("Content-Type", "text/css")],
                "#row { display: flex; flex-direction: column }\n#a, #b { flex-grow: 1 }\n@media (min-width: 500px) {\n  #row { flex-direction: row }\n}\n".into(),
            )
        }
        "/missing" => ("404 Not Found", vec![("Content-Type", "text/html")], "<title>Gone</title><h1>Custom 404</h1>".into()),
        "/empty404" => ("404 Not Found", vec![], String::new()),
        "/image.png" => ("200 OK", vec![("Content-Type", "image/png")], "\u{89}PNG".into()),
        "/notes.txt" => ("200 OK", vec![("Content-Type", "text/plain")], "line one\n<not a tag>".into()),
        "/based.html" => (
            "200 OK",
            vec![("Content-Type", "text/html")],
            r#"<base href="/dir/"><a id=b href="next.html">b</a>"#.into(),
        ),
        _ => ("404 Not Found", vec![("Content-Type", "text/plain")], "no route".into()),
    };
    let mut resp = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in headers {
        resp.push_str(&format!("{k}: {v}\r\n"));
    }
    resp.push_str("\r\n");
    resp.push_str(&body);
    let _ = stream.write_all(resp.as_bytes());
}

fn server() -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for s in listener.incoming().flatten() {
            thread::spawn(move || respond(s));
        }
    });
    Server {
        base: format!("http://127.0.0.1:{port}"),
    }
}

impl Server {
    fn url(&self, path: &str) -> Url {
        Url::parse(&format!("{}{path}", self.base)).unwrap()
    }
}

fn node(tab: &Tab, id: &str) -> cognet_engine::NodeId {
    tab.page
        .as_ref()
        .unwrap()
        .styled
        .doc
        .get_element_by_id(id)
        .unwrap()
}

#[test]
fn address_parsing() {
    assert_eq!(
        parse_address("example.com").unwrap().as_str(),
        "https://example.com/"
    );
    assert_eq!(
        parse_address(" https://a.b/c?d ").unwrap().as_str(),
        "https://a.b/c?d"
    );
    assert_eq!(
        parse_address("localhost:8080/x").unwrap().as_str(),
        "http://localhost:8080/x"
    );
    assert_eq!(
        parse_address("cognet://demo/").unwrap().as_str(),
        "cognet://demo/"
    );
    assert!(matches!(
        parse_address("two words"),
        Err(NavError::InvalidAddress(_))
    ));
    assert!(matches!(
        parse_address("ftp://x.org"),
        Err(NavError::UnsupportedScheme(_))
    ));
    assert!(matches!(
        parse_address(""),
        Err(NavError::InvalidAddress(_))
    ));
}

#[test]
fn bundled_demo_loads_with_external_sheet() {
    let page = load_page(&Fetcher::new(), &Url::parse(bundled::DEMO_URL).unwrap());
    assert!(!page.is_error());
    assert!(page.title.starts_with("Cognet demo"));
    assert!(page
        .sheet_log
        .iter()
        .any(|l| l.contains("Loaded style sheet cognet://demo/style.css")));
    let labels: Vec<&str> = page
        .styled
        .styles
        .sheets
        .iter()
        .map(|s| s.label.as_str())
        .collect();
    assert!(labels.contains(&"style.css"));
    assert!(labels.contains(&"<style> block #1"));
    for path in bundled::files() {
        let url = Url::parse(&format!("cognet://demo{path}")).unwrap();
        assert!(!load_page(&Fetcher::new(), &url).is_error(), "{path}");
    }
}

#[test]
fn bundled_redirect_resolves_links_against_final_url() {
    let mut tab = Tab::new();
    tab.navigate(Url::parse("cognet://demo/old-guide").unwrap());
    let page = tab.page.as_ref().unwrap();
    assert_eq!(page.url.as_str(), "cognet://demo/guide/about.html");
    assert_eq!(page.redirects[0].as_str(), "cognet://demo/old-guide");
    let doc = &page.styled.doc;
    let next = doc
        .find_all("a")
        .into_iter()
        .find(|&a| doc.element(a).unwrap().attr("href") == Some("next.html"))
        .unwrap();
    assert_eq!(
        page.link_target(next).unwrap().unwrap().as_str(),
        "cognet://demo/guide/next.html"
    );
    // History records the final URL, not the redirecting one.
    assert_eq!(
        tab.nav.history.current().unwrap().as_str(),
        "cognet://demo/guide/about.html"
    );
}

#[test]
fn http_links_redirects_and_relative_resolution() {
    let srv = server();
    let mut tab = Tab::new();
    tab.navigate(srv.url("/start.html"));
    assert_eq!(tab.page.as_ref().unwrap().title, "Start");

    // Relative link.
    tab.follow_link(node(&tab, "rel")).unwrap();
    assert_eq!(tab.current_url().unwrap().path(), "/sub/page.html");
    tab.back();

    // Redirect, then a relative link on the redirect target.
    tab.follow_link(node(&tab, "redir")).unwrap();
    let page = tab.page.as_ref().unwrap();
    assert_eq!(page.url.path(), "/dir/final.html");
    assert_eq!(page.redirects.len(), 1);
    tab.follow_link(node(&tab, "next")).unwrap();
    assert_eq!(tab.current_url().unwrap().path(), "/dir/next.html");

    // Relative Location header.
    let p = load_page(&Fetcher::new(), &srv.url("/redirect-relative"));
    assert_eq!(p.url.path(), "/dir/final.html");
}

#[test]
fn linked_stylesheet_is_fetched_and_cascaded() {
    let srv = server();
    let page = load_page(&Fetcher::new(), &srv.url("/dir/final.html"));
    let p = page.styled.doc.get_element_by_id("p").unwrap();
    let st = page.styled.styles.get(p).unwrap();
    assert_eq!(st.color, cognet_engine::css::values::Color::rgb(255, 0, 0));
    let ns = page.styled.styles.node(p).unwrap();
    let cognet_engine::style::Source::Declared(i) =
        ns.source(cognet_engine::style::Property::Color)
    else {
        panic!("declared");
    };
    assert_eq!(
        page.styled.styles.location(&ns.matched[i]),
        "style.css, line 1"
    );
}

#[test]
fn base_element_changes_link_resolution() {
    let srv = server();
    let page = load_page(&Fetcher::new(), &srv.url("/based.html"));
    let b = page.styled.doc.get_element_by_id("b").unwrap();
    assert_eq!(
        page.link_target(b).unwrap().unwrap().path(),
        "/dir/next.html"
    );
}

#[test]
fn history_back_forward_reload_and_truncation() {
    let srv = server();
    let mut tab = Tab::new();
    assert!(!tab.back(), "nothing to go back to");
    tab.navigate(srv.url("/start.html"));
    tab.navigate(srv.url("/sub/page.html"));
    tab.navigate(srv.url("/dir/next.html"));
    let h = &tab.nav.history;
    assert_eq!(h.entries().len(), 3);
    assert_eq!(h.index(), Some(2));

    assert!(tab.back());
    assert!(tab.back());
    assert_eq!(tab.current_url().unwrap().path(), "/start.html");
    assert!(!tab.nav.history.can_go_back());
    assert!(tab.forward());
    assert_eq!(tab.current_url().unwrap().path(), "/sub/page.html");
    assert!(tab.nav.history.can_go_forward());

    assert!(tab.reload());
    assert_eq!(tab.nav.history.index(), Some(1));
    assert_eq!(tab.nav.history.entries().len(), 3);

    // A new navigation discards forward entries.
    tab.navigate(srv.url("/dir/final.html"));
    let paths: Vec<&str> = tab.nav.history.entries().iter().map(|u| u.path()).collect();
    assert_eq!(paths, ["/start.html", "/sub/page.html", "/dir/final.html"]);
    assert!(!tab.forward());
}

#[test]
fn failures_become_readable_error_pages() {
    let srv = server();
    // Connection refused: bind a port, then close it.
    let closed = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let p = load_page(
        &Fetcher::new(),
        &Url::parse(&format!("http://127.0.0.1:{closed}/")).unwrap(),
    );
    assert!(
        matches!(p.error, Some(NavError::Connection(_))),
        "{:?}",
        p.error
    );
    assert!(p
        .styled
        .doc
        .text_content(p.styled.doc.root())
        .contains("could not connect"));

    let p = load_page(&Fetcher::new(), &srv.url("/loop"));
    assert_eq!(p.error, Some(NavError::TooManyRedirects));

    // 2.0: an image opened on its own is shown on a page of its own.
    let p = load_page(&Fetcher::new(), &srv.url("/image.png"));
    assert!(!p.is_error());
    assert_eq!(p.title, "image.png");
    assert!(p.styled.doc.find_first("img").is_some());

    let p = load_page(&Fetcher::new(), &srv.url("/empty404"));
    assert_eq!(p.error, Some(NavError::Http(404)));

    // A 404 with a body is shown like any page.
    let p = load_page(&Fetcher::new(), &srv.url("/missing"));
    assert!(!p.is_error());
    assert_eq!(p.status, Some(404));
    assert_eq!(p.title, "Gone");

    let p = load_page(
        &Fetcher::new(),
        &Url::parse("cognet://demo/nope.html").unwrap(),
    );
    assert!(matches!(p.error, Some(NavError::NotFound(_))));

    // Error pages still go into history so Reload retries them.
    let mut tab = Tab::new();
    tab.navigate(srv.url("/start.html"));
    tab.navigate(srv.url("/loop"));
    assert_eq!(tab.nav.history.current().unwrap().path(), "/loop");
    assert!(tab.back());
    assert_eq!(tab.current_url().unwrap().path(), "/start.html");
}

#[test]
fn plain_text_is_escaped_into_a_pre() {
    let srv = server();
    let p = load_page(&Fetcher::new(), &srv.url("/notes.txt"));
    let pre = p.styled.doc.find_first("pre").unwrap();
    assert_eq!(p.styled.doc.text_content(pre), "line one\n<not a tag>");
}

#[test]
fn https_to_a_non_tls_server_fails_safely() {
    // A plain-HTTP server answering a TLS handshake: the connection must be
    // refused, never downgraded.
    let srv = server();
    let https = srv.base.replace("http://", "https://") + "/start.html";
    let p = load_page(&Fetcher::new(), &Url::parse(&https).unwrap());
    assert!(p.is_error(), "{:?}", p.error);
}

#[test]
fn unsupported_link_schemes_are_reported() {
    let page = cognet_browser::page_from_html(
        &Url::parse("cognet://demo/x.html").unwrap(),
        r#"<a id=j href="javascript:alert(1)">j</a><a id=m href="mailto:a@b.c">m</a>"#,
        None,
    );
    let j = page.styled.doc.get_element_by_id("j").unwrap();
    assert!(page.link_target(j).unwrap().is_err());
    let m = page.styled.doc.get_element_by_id("m").unwrap();
    assert!(page.link_target(m).unwrap().is_err());
}

#[test]
fn resizing_recomputes_media_queries_without_refetching() {
    let srv = server();
    let fetcher = Fetcher::new();
    let page = load_page(&fetcher, &srv.url("/responsive.html"));
    assert_eq!(RESPONSIVE_CSS_HITS.load(Ordering::SeqCst), 1);
    let fonts = cognet_engine::FixedMeasurer;
    let row = page.styled.doc.get_element_by_id("row").unwrap();
    let a = page.styled.doc.get_element_by_id("a").unwrap();
    let b = page.styled.doc.get_element_by_id("b").unwrap();
    for (width, horizontal) in [(400.0, false), (800.0, true), (499.0, false), (500.0, true)] {
        let r = page.styled.render(width, &fonts);
        let dir = r.styles.get(row).unwrap().flex_direction;
        let (ba, bb) = (r.layout.find(a).unwrap(), r.layout.find(b).unwrap());
        assert_eq!(
            dir == cognet_engine::style::FlexDirection::Row,
            horizontal,
            "at {width}"
        );
        assert_eq!(
            ba.dims.content.y == bb.dims.content.y,
            horizontal,
            "at {width}"
        );
        // The winning declaration still names the linked sheet and its line.
        let ns = r.styles.node(row).unwrap();
        let cognet_engine::style::Source::Declared(i) =
            ns.source(cognet_engine::style::Property::FlexDirection)
        else {
            panic!("declared");
        };
        let loc = r.styles.location(&ns.matched[i]);
        assert_eq!(
            loc,
            if horizontal {
                "responsive.css, line 4"
            } else {
                "responsive.css, line 1"
            }
        );
    }
    assert_eq!(
        RESPONSIVE_CSS_HITS.load(Ordering::SeqCst),
        1,
        "no refetch on resize"
    );
}

#[test]
fn responsive_demo_is_linked_from_the_start_page() {
    let mut tab = Tab::new();
    tab.navigate(Url::parse(bundled::DEMO_URL).unwrap());
    let doc = &tab.page.as_ref().unwrap().styled.doc;
    let link = doc
        .find_all("a")
        .into_iter()
        .find(|&a| doc.element(a).unwrap().attr("href") == Some("responsive.html"))
        .expect("link to the responsive demo");
    tab.follow_link(link).unwrap();
    let page = tab.page.as_ref().unwrap();
    assert_eq!(page.url.as_str(), bundled::RESPONSIVE_DEMO_URL);
    assert!(!page.is_error());
}
