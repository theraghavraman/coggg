//! A web page can't reach files on this computer, CoGgg's own pages or the
//! local network, by any route (2.2).

use coggg_browser::net::check_reach;
use coggg_browser::scriptnet::ScriptRequest;
use coggg_browser::{load_page, FetchOptions, Fetcher, NavError};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use url::Url;

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

/// Answer every request with `f(request head)`; returns the port and the
/// request heads seen.
fn serve(f: impl Fn(&str) -> String + Send + Sync + 'static) -> (u16, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
                head.push(b[0]);
            }
            let head = String::from_utf8_lossy(&head).into_owned();
            // What is sent along is read too: macOS gives the sender an error
            // when the other side hangs up in the middle of it.
            let length = head
                .lines()
                .filter_map(|l| l.split_once(':'))
                .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, n)| n.trim().parse().ok())
                .unwrap_or(0);
            let _ = s.read_exact(&mut vec![0; length]);
            let reply = f(&head);
            log.lock().unwrap().push(head);
            let _ = s.write_all(reply.as_bytes());
        }
    });
    (port, seen)
}

fn ok(headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
        body.len()
    )
}

#[test]
fn who_may_open_what() {
    let web = u("https://example.com/");
    let file = u("file:///home/me/a.html");
    let own = u("coggg://settings");
    for (from, to, allowed) in [
        (&web, "https://other.example/", true),
        (&web, "file:///etc/passwd", false),
        (&web, "coggg://settings", false),
        (&web, "coggg://demo/index.html", false),
        (&file, "file:///home/me/b.html", true),
        (&file, "coggg://settings", false),
        (&own, "coggg://history", true),
        (&own, "https://example.com/", true),
    ] {
        assert_eq!(check_reach(from, &u(to)).is_ok(), allowed, "{from} -> {to}");
    }
}

#[test]
fn a_page_cant_load_or_be_sent_to_local_files() {
    let dir = std::env::temp_dir().join(format!("coggg-isolation-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let secret = dir.join("secret.js");
    std::fs::write(&secret, "window.SECRET = 1;").unwrap();
    let file = Url::from_file_path(&secret).unwrap().to_string();
    let to = file.clone();
    let (port, _) = serve(move |head| {
        if head.starts_with("GET /hop") {
            format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        } else {
            ok(
                "Content-Type: text/html\r\n",
                &format!("<script src='{to}'></script><script src='/hop'></script><link rel=stylesheet href='{to}'><a id=l href='{to}'>x</a>"),
            )
        }
    });
    let f = Fetcher::new();
    let page = load_page(&f, &u(&format!("http://127.0.0.1:{port}/")));
    assert!(page.scripts.is_empty(), "{:?}", page.scripts);
    let link = page.styled.doc.get_element_by_id("l").unwrap();
    assert!(page.link_target(link).unwrap().is_err());
    // A page load that is redirected to a file is refused too.
    let page = load_page(&f, &u(&format!("http://127.0.0.1:{port}/hop")));
    assert!(
        matches!(page.error, Some(NavError::Blocked(_))),
        "{:?}",
        page.error
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn internet_pages_cant_load_from_the_local_network() {
    let (port, seen) = serve(|_| ok("", "x"));
    let f = Fetcher::new();
    let opts = FetchOptions {
        first_party: Some(u("http://example.com/")),
        ..Default::default()
    };
    let r = f.fetch_bytes_with(&u(&format!("http://127.0.0.1:{port}/a.png")), 1000, &opts);
    assert!(matches!(r, Err(NavError::Blocked(_))));
    assert!(seen.lock().unwrap().is_empty(), "nothing was sent");
}

fn request(url: String, headers: &[(&str, &str)], include: bool) -> ScriptRequest {
    ScriptRequest {
        url,
        method: "POST".into(),
        headers: headers
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
        body: Some("{}".into()),
        include_credentials: include,
        how: Default::default(),
    }
}

#[test]
fn unusual_cross_origin_requests_ask_first() {
    let (yes, seen) = serve(|head| {
        if head.starts_with("OPTIONS") {
            ok("Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: content-type, x-key\r\n", "")
        } else {
            ok("Access-Control-Allow-Origin: *\r\n", "answer")
        }
    });
    let (no, refused) = serve(|_| ok("", "secret"));
    let f = Fetcher::new();
    let page = u("http://127.0.0.1:1/");
    let json = [("Content-Type", "application/json"), ("X-Key", "k")];
    let r = f
        .script_request(
            &page,
            &request(format!("http://127.0.0.1:{yes}/"), &json, false),
        )
        .unwrap();
    assert_eq!(r.body, b"answer");
    let heads = seen.lock().unwrap().clone();
    assert!(heads[0].starts_with("OPTIONS") && heads[1].starts_with("POST"));
    assert!(heads[0].contains("content-type,x-key"));
    let e = f
        .script_request(
            &page,
            &request(format!("http://127.0.0.1:{no}/"), &json, false),
        )
        .unwrap_err();
    assert!(e.contains("CORS"), "{e}");
    assert_eq!(
        refused.lock().unwrap().len(),
        1,
        "the request itself was never sent"
    );
    // A star doesn't cover requests with cookies.
    assert!(f
        .script_request(
            &page,
            &request(format!("http://127.0.0.1:{yes}/"), &json, true)
        )
        .is_err());
}

#[test]
fn sites_under_a_shared_host_are_separate() {
    use coggg_browser::cookies::{is_public_suffix, same_site};
    assert!(!same_site(
        &u("https://a.github.io/"),
        &u("https://b.github.io/")
    ));
    assert!(!same_site(&u("https://a.co.uk/"), &u("https://b.co.uk/")));
    assert!(same_site(
        &u("https://a.bbc.co.uk/"),
        &u("https://bbc.co.uk/")
    ));
    assert!(is_public_suffix("github.io") && is_public_suffix("co.uk"));
    assert!(!is_public_suffix("bbc.co.uk"));
}

#[cfg(unix)]
#[test]
fn the_profile_is_only_readable_by_its_owner() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("coggg-private-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fetcher::with_profile(&dir);
    f.set_script_cookie(&u("https://example.com/"), "a=b; max-age=999");
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    f.profile()
        .record_visit("https://example.com/", "Example", 1);
    assert_eq!(mode(&dir.join("history.tsv")), 0o600);
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join("cookies.sealed")), 0o600);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Signing in sets one cookie of each kind; then another site sends the
/// user (or a form) here.
#[test]
fn another_site_cant_use_your_sign_in_to_post_a_form() {
    let (port, seen) = serve(|head| {
        if head.starts_with("GET /login") {
            ok(
                "Set-Cookie: plain=1; Path=/\r\nSet-Cookie: lax=1; Path=/; SameSite=Lax\r\nSet-Cookie: strict=1; Path=/; SameSite=Strict\r\nContent-Type: text/html\r\n",
                "in",
            )
        } else {
            ok("Content-Type: text/html\r\n", "page")
        }
    });
    let f = Fetcher::new();
    let site = format!("http://127.0.0.1:{port}");
    load_page(&f, &u(&format!("{site}/login")));
    let post = || {
        Some(coggg_browser::PostData {
            content_type: "application/x-www-form-urlencoded".into(),
            body: b"to=mallory&amount=100".to_vec(),
            uploads: Vec::new(),
        })
    };
    let go = |from: Option<&str>, post| {
        let opts = FetchOptions {
            initiator: from.map(|f| u(f).into()),
            post,
            ..Default::default()
        };
        coggg_browser::load_page_for(&f, &u(&format!("{site}/transfer")), &opts);
        let head = seen.lock().unwrap().last().unwrap().clone();
        let field = |k: &str| {
            head.lines()
                .find_map(|l| l.strip_prefix(k))
                .map(|v| v.trim().to_string())
        };
        (field("Origin:"), field("Cookie:").unwrap_or_default())
    };
    // (On this computer too, or its form would not be sent at all.)
    let evil = Some("http://localhost:1/trap.html");
    let own = format!("{site}/form.html");

    let (origin, cookies) = go(evil, post());
    assert_eq!(origin.as_deref(), Some("http://localhost:1"));
    assert_eq!(cookies, "", "another site's form is not signed in");

    let (origin, cookies) = go(Some(&own), post());
    assert_eq!(origin.as_deref(), Some(site.as_str()));
    assert_eq!(cookies, "plain=1; lax=1; strict=1");

    let (_, cookies) = go(evil, None);
    assert_eq!(cookies, "plain=1; lax=1", "a link from another site");
    let (_, cookies) = go(None, None);
    assert_eq!(
        cookies, "plain=1; lax=1; strict=1",
        "typed into the address bar"
    );
    let (origin, _) = go(Some("file:///home/me/form.html"), post());
    assert_eq!(origin.as_deref(), Some("null"));
}

#[test]
fn a_redirected_form_doesnt_vouch_for_the_site_that_sent_it() {
    let (bank, seen) = serve(|_| ok("Content-Type: text/html\r\n", "done"));
    let to = format!("http://127.0.0.1:{bank}/transfer");
    let (hop, _) = serve(move |_| {
        format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
    });
    let opts = FetchOptions {
        initiator: Some(u("http://localhost:1/").into()),
        post: Some(coggg_browser::PostData {
            content_type: "text/plain".into(),
            body: b"x".to_vec(),
            uploads: Vec::new(),
        }),
        ..Default::default()
    };
    coggg_browser::load_page_for(
        &Fetcher::new(),
        &u(&format!("http://127.0.0.1:{hop}/")),
        &opts,
    );
    let head = seen.lock().unwrap()[0].clone();
    assert!(head.contains("\r\nOrigin: null\r\n"), "{head}");
}

#[test]
fn scripts_cant_touch_http_only_cookies() {
    let f = Fetcher::new();
    let page = u("https://example.com/");
    f.cookies()
        .store(&page, "sid=real; HttpOnly; Path=/", 1)
        .unwrap();
    f.set_script_cookie(&page, "sid=forged; Path=/");
    f.set_script_cookie(&page, "sid=; Max-Age=0; Path=/");
    f.set_script_cookie(&page, "mine=1; httponly");
    f.set_script_cookie(&page, "note=httponly");
    assert_eq!(
        f.cookies().header_for(&page, 2).unwrap(),
        "sid=real; note=httponly"
    );
}

#[test]
fn internet_pages_cant_send_forms_to_the_local_network() {
    let (router, seen) = serve(|_| ok("Content-Type: text/html\r\n", "saved"));
    let go = |from: Option<&str>, post: bool| {
        let opts = FetchOptions {
            initiator: from.map(|f| u(f).into()),
            post: post.then(|| coggg_browser::PostData {
                content_type: "application/x-www-form-urlencoded".into(),
                body: b"dns=6.6.6.6".to_vec(),
                uploads: Vec::new(),
            }),
            ..Default::default()
        };
        let to = u(&format!("http://127.0.0.1:{router}/settings"));
        let page = coggg_browser::load_page_for(&Fetcher::new(), &to, &opts);
        let sent = !std::mem::take(&mut *seen.lock().unwrap()).is_empty();
        assert_eq!(sent, !page.is_error());
        sent
    };
    assert!(!go(Some("https://evil.example/"), true));
    // The router's own form, a link to the router, and the user's own way.
    assert!(go(Some("http://192.168.1.1/"), true));
    assert!(go(Some("https://help.example/"), false));
    assert!(go(None, true));
}
