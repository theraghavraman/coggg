//! Sites that asked to be reached only by `https` (3.9) get nothing in the
//! open any more. Against a local server that answers in the open.

use coggg_browser::scriptnet::ScriptRequest;
use coggg_browser::{load_page, Fetcher};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use url::Url;

#[test]
fn nothing_goes_to_them_in_the_open() {
    coggg_browser::net::use_test_names();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let heard = Arc::new(Mutex::new(Vec::new()));
    let h = heard.clone();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut b = [0; 2048];
            let n = s.read(&mut b).unwrap_or(0);
            h.lock().unwrap().push(b[..n].to_vec());
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nStrict-Transport-Security: max-age=100\r\nContent-Length: 4\r\nConnection: close\r\n\r\nopen");
        }
    });
    let open = |heard: &Mutex<Vec<Vec<u8>>>| {
        let all = std::mem::take(&mut *heard.lock().unwrap());
        all.iter().filter(|r| r.starts_with(b"GET")).count()
    };
    let dir = std::env::temp_dir().join(format!("coggg-https-only-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("https-only.txt");
    std::fs::write(&file, "kept.test\t99999999999\t1\n").unwrap();
    let f = Fetcher::with_profile(&dir);
    let url = |host: &str| Url::parse(&format!("http://{host}:{port}/")).unwrap();
    // Said in the open, it doesn't count.
    for _ in 0..2 {
        let p = load_page(&f, &url("other.test"));
        assert!(!p.is_error(), "{:?}", p.error);
    }
    assert_eq!(open(&heard), 2);
    for host in ["kept.test", "www.kept.test"] {
        let p = load_page(&f, &url(host));
        assert!(p.is_error());
        assert_eq!(p.url.scheme(), "http", "{}", p.url);
        let req = ScriptRequest {
            url: url(host).to_string(),
            method: "GET".into(),
            headers: Vec::new(),
            body: None,
            include_credentials: false,
            how: Default::default(),
        };
        assert!(f.script_request(&url(host), &req).is_err());
    }
    // The server heard the start of an encrypted talk, and nothing else.
    assert_eq!(open(&heard), 0);
    f.clear_browsing_data();
    assert!(!file.exists());
    assert!(!load_page(&f, &url("kept.test")).is_error());
    let _ = std::fs::remove_dir_all(&dir);
}
