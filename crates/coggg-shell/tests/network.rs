//! The network in a process of its own (5.0): `coggg --network`.

use coggg_browser::http::far;
use coggg_browser::net::{Fetcher, NavError};
use coggg_browser::socket::{SocketCall, SocketOrder, SocketPart};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use url::Url;

/// One after the other: one of them ends the process.
fn turn() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    let g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if !far::is_far() {
        coggg_shell::network::use_it(env!("CARGO_BIN_EXE_coggg").into(), false);
    }
    g
}

fn numbers(n: usize) -> Vec<u8> {
    let mut x = 7u32;
    let next = |_| {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (x >> 24) as u8
    };
    (0..n).map(next).collect()
}

fn answer(mut s: TcpStream) {
    let mut got = Vec::new();
    let mut room = [0; 65536];
    loop {
        let end = loop {
            if let Some(i) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                break i + 4;
            }
            match s.read(&mut room) {
                Ok(n) if n > 0 => got.extend_from_slice(&room[..n]),
                _ => return,
            }
        };
        let head = String::from_utf8_lossy(&got[..end]).to_ascii_lowercase();
        let path = head.split(' ').nth(1).unwrap_or("").to_string();
        let length = head.split("content-length: ").nth(1);
        let length = length.and_then(|v| v.split("\r\n").next()?.parse().ok());
        let length: usize = length.unwrap_or(0);
        while got.len() < end + length {
            match s.read(&mut room) {
                Ok(n) if n > 0 => got.extend_from_slice(&room[..n]),
                _ => return,
            }
        }
        let sum: u64 = got[end..end + length].iter().map(|b| *b as u64).sum();
        got.drain(..end + length);
        let body = match path.as_str() {
            "/large" => numbers(5_000_000),
            "/post" => format!("{length} {sum}").into_bytes(),
            "/slow" => {
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nbegun");
                std::thread::sleep(Duration::from_secs(8));
                return;
            }
            p => format!("<title>{p}</title>").into_bytes(),
        };
        let head = format!(
            "HTTP/1.1 200 Fine\r\nContent-Type: text/html\r\nSet-Cookie: a=1\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        if s.write_all(head.as_bytes())
            .and_then(|()| s.write_all(&body))
            .is_err()
        {
            return;
        }
    }
}

fn server() -> Url {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            std::thread::spawn(move || answer(s));
        }
    });
    Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap()
}

#[test]
fn pages_come_through_the_process() {
    let _one = turn();
    let base = server();
    let f = Fetcher::new();
    let page = f.fetch(&base.join("one").unwrap()).unwrap();
    assert!(page.body.contains("<title>/one</title>"), "{page:?}");
    let (pid, walls) = far::process().expect("a process");
    assert_ne!(pid, std::process::id());
    eprintln!("{walls}");
    if cfg!(target_os = "linux") {
        assert!(walls.contains("seccomp allowlist"), "{walls}");
    }
    if cfg!(windows) {
        // A low level of trust keeps it from writing, not from reading; see
        // SECURITY.md.
        assert!(walls.contains("job object (no other process)"), "{walls}");
        assert!(walls.contains("; low integrity;"), "{walls}");
        assert!(!walls.contains("wrote a file"), "{walls}");
        assert!(!walls.contains("started a program"), "{walls}");
    } else {
        assert!(walls.contains("self-test passed"), "{walls}");
    }
    // The cookies stay with the window.
    assert_eq!(f.script_cookies(&base), "a=1");
    // More than may be on its way at once.
    let large = f
        .fetch_bytes(&base.join("large").unwrap(), 6_000_000)
        .unwrap();
    assert!(large.bytes == numbers(5_000_000));
    // Many at the same time.
    std::thread::scope(|s| {
        for i in 0..24 {
            let (f, u) = (f.clone(), base.join(&format!("p{i}")).unwrap());
            s.spawn(move || {
                let got = f.fetch(&u).unwrap().body;
                assert!(got.contains(&format!("/p{i}<")), "{got}");
            });
        }
    });
}

#[test]
fn what_goes_wrong_is_said_as_before() {
    let _one = turn();
    let f = Fetcher::new();
    let nobody = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let e = f.fetch(&Url::parse(&format!("http://{nobody}/")).unwrap());
    assert!(matches!(e, Err(NavError::Connection(_))), "{e:?}");
    let e = f.fetch(&Url::parse("http://nobody-has-this-name.invalid/").unwrap());
    let e = e.unwrap_err();
    assert!(!e.title().is_empty(), "{e:?}");
    // No answer after the beginning.
    let slow = f.with_idle_timeout(Duration::from_millis(300));
    let begun = Instant::now();
    let e = slow.fetch(&server().join("slow").unwrap());
    assert!(matches!(e, Err(NavError::Timeout(_))), "{e:?}");
    assert!(begun.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_new_process_takes_over() {
    let _one = turn();
    let base = server();
    let f = Fetcher::new();
    f.fetch(&base.join("one").unwrap()).unwrap();
    let (old, _) = far::process().expect("a process");
    let waiting = {
        let (f, u) = (f.clone(), base.join("slow").unwrap());
        std::thread::spawn(move || f.fetch(&u))
    };
    std::thread::sleep(Duration::from_millis(300));
    let kill = if cfg!(windows) { "taskkill" } else { "kill" };
    let mut c = std::process::Command::new(kill);
    if cfg!(windows) {
        c.args(["/F", "/PID"]);
    } else {
        c.arg("-9");
    }
    assert!(c.arg(old.to_string()).status().unwrap().success());
    assert!(waiting.join().unwrap().is_err());
    let page = f.fetch(&base.join("two").unwrap()).unwrap();
    assert!(page.body.contains("/two"));
    assert_ne!(far::process().expect("a new one").0, old);
}

/// Says back what it is told, until it is told goodbye.
fn echo() -> Url {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut got = Vec::new();
            let mut one = [0];
            while !got.ends_with(b"\r\n\r\n") {
                if s.read(&mut one).unwrap_or(0) == 0 {
                    return;
                }
                got.push(one[0]);
            }
            let head = String::from_utf8_lossy(&got).into_owned();
            let key = head.split("Sec-WebSocket-Key: ").nth(1).unwrap();
            let key = format!(
                "{}258EAFA5-E914-47DA-95CA-C5AB0DC85B11",
                key.split("\r\n").next().unwrap()
            );
            let sum = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, key.as_bytes());
            let key = coggg_browser::socket::base64(sum.as_ref());
            let _ = s.write_all(format!("HTTP/1.1 101 Go\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {key}\r\n\r\n").as_bytes());
            loop {
                let mut h = [0; 6];
                if s.read_exact(&mut h).is_err() {
                    break;
                }
                let mut body = vec![0; (h[1] & 127) as usize];
                s.read_exact(&mut body).unwrap();
                body.iter_mut()
                    .enumerate()
                    .for_each(|(i, b)| *b ^= h[2 + i % 4]);
                let mut out = vec![h[0], body.len() as u8];
                out.extend(body);
                let _ = s.write_all(&out);
                if h[0] & 15 == 8 {
                    break;
                }
            }
        }
    });
    Url::parse(&format!("ws://127.0.0.1:{port}/")).unwrap()
}

#[test]
fn sockets_go_through_it_too() {
    let _one = turn();
    let f = Fetcher::new();
    let page = Url::parse("http://127.0.0.1/").unwrap();
    let call = SocketCall {
        url: echo().to_string(),
        protocols: vec![],
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let all = Mutex::new(Vec::new());
    f.socket(&page, &call, rx, &|p| {
        match &p {
            SocketPart::Open { .. } => tx.send(SocketOrder::Text("नमस्ते".into())).unwrap(),
            SocketPart::Text(_) => tx.send(SocketOrder::Binary(vec![1, 2])).unwrap(),
            SocketPart::Binary(_) => tx
                .send(SocketOrder::Close(Some((1000, "bye".into()))))
                .unwrap(),
            _ => {}
        }
        all.lock().unwrap().push(p);
    });
    let all = all.into_inner().unwrap();
    let said: Vec<&SocketPart> = all
        .iter()
        .filter(|p| !matches!(p, SocketPart::Sent(_)))
        .collect();
    assert_eq!(said.len(), 4, "{all:?}");
    assert_eq!(said[1], &SocketPart::Text("नमस्ते".into()));
    assert_eq!(said[2], &SocketPart::Binary(vec![1, 2]));
    let SocketPart::Closed { code, clean, .. } = said[3] else {
        panic!("{all:?}");
    };
    assert_eq!((*code, *clean), (1000, true));
}
