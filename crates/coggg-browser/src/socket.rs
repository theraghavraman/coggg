//! WebSockets for page scripts (3.2), as RFC 6455 has them.
//!
//! The rules are those of `fetch` (see [`crate::scriptnet`]): no way from the
//! internet into the user's own network, no `ws:` from an `https:` page, and
//! cookies only within a site. The server is told which site asks (`Origin`)
//! and decides by that whom it talks to.

use crate::cookies::same_site;
use crate::http::{HttpError, Kind};
use crate::net::{Fetcher, USER_AGENT};
use crate::place::Place;
use crate::scriptnet::is_private_host;
use ring::rand::SecureRandom;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use url::Url;

/// Longest message, either way.
pub const MAX_MESSAGE: usize = 64 * 1024 * 1024;
/// Longest wait for a connection, and for the other side to say goodbye.
const PATIENCE: Duration = Duration::from_secs(15);
const GOODBYE: Duration = Duration::from_secs(5);

/// A connection a page asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct SocketCall {
    pub url: String,
    pub protocols: Vec<String>,
}

/// What the page wants sent.
#[derive(Clone, Debug, PartialEq)]
pub enum SocketOrder {
    Text(String),
    Binary(Vec<u8>),
    Close(Option<(u16, String)>),
}

/// What happens on a connection.
#[derive(Clone, Debug, PartialEq)]
pub enum SocketPart {
    Open {
        protocol: String,
    },
    Text(String),
    Binary(Vec<u8>),
    /// So many bytes of messages have left.
    Sent(usize),
    /// Nothing follows. `clean` if both sides said goodbye.
    Closed {
        code: u16,
        reason: String,
        clean: bool,
        /// For the console, when it went wrong.
        why: String,
    },
}

/// Where a WebSocket goes, and what is said first.
#[derive(Clone, Debug)]
pub struct Dial {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    /// Whether a proxy from the environment is used.
    pub proxied: bool,
    /// The request, up to the empty line.
    pub ask: String,
    /// The server's addresses, if they are known already.
    pub known: Vec<String>,
}
crate::wire_struct!(Dial {
    secure,
    host,
    port,
    proxied,
    ask,
    known
});

/// One connection, encrypted or not. Reading and writing go on at the same
/// time on two threads.
pub(crate) struct Link {
    tcp: TcpStream,
    tls: Option<Mutex<rustls::ClientConnection>>,
}

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Link {
    /// Some bytes; none at the end.
    fn read(&self, out: &mut Vec<u8>) -> std::io::Result<usize> {
        let mut room = [0u8; 16 * 1024];
        let Some(tls) = &self.tls else {
            let n = (&self.tcp).read(&mut room)?;
            out.extend_from_slice(&room[..n]);
            return Ok(n);
        };
        loop {
            // Nobody waits for the lock while nothing arrives.
            let n = (&self.tcp).read(&mut room)?;
            let mut raw = &room[..n];
            let mut c = guard(tls);
            let before = out.len();
            loop {
                let took = c.read_tls(&mut raw)?;
                let state = c
                    .process_new_packets()
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                let ready = state.plaintext_bytes_to_read();
                if ready > 0 {
                    let from = out.len();
                    out.resize(from + ready, 0);
                    c.reader().read_exact(&mut out[from..])?;
                }
                if took == 0 || raw.is_empty() {
                    break;
                }
            }
            while c.wants_write() {
                c.write_tls(&mut &self.tcp)?;
            }
            let got = out.len() - before;
            if n == 0 || got > 0 {
                return Ok(got);
            }
        }
    }

    fn write(&self, bytes: &[u8]) -> std::io::Result<()> {
        let Some(tls) = &self.tls else {
            return (&self.tcp).write_all(bytes);
        };
        let mut c = guard(tls);
        for part in bytes.chunks(16 * 1024) {
            c.writer().write_all(part)?;
            while c.wants_write() {
                c.write_tls(&mut &self.tcp)?;
            }
        }
        Ok(())
    }
}

/// A connection that a server has agreed to: in this process, with what
/// came after its answer, or in the network's.
enum Way {
    Here(Box<Link>, Vec<u8>),
    Far(crate::http::far::FarSocket),
}

/// The head of an answer: its first line and its headers, and what came
/// after it.
type Head = (String, Vec<(String, String)>, Vec<u8>);

fn read_head(link: &Link) -> Result<Head, String> {
    let mut got = Vec::new();
    let end = loop {
        if let Some(i) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if got.len() > 64 * 1024 {
            return Err("the server's answer is too long".into());
        }
        match link.read(&mut got) {
            Ok(0) => return Err("the server closed the connection".into()),
            Ok(_) => {}
            Err(e) => return Err(e.to_string()),
        }
    };
    let rest = got.split_off(end + 4);
    let text = String::from_utf8_lossy(&got).into_owned();
    let mut lines = text.split("\r\n");
    let first = lines.next().unwrap_or("").to_string();
    let headers = lines.filter_map(|l| {
        let (k, v) = l.split_once(':')?;
        Some((k.trim().to_ascii_lowercase(), v.trim().to_string()))
    });
    Ok((first, headers.collect(), rest))
}

fn random<const N: usize>() -> [u8; N] {
    let mut out = [0; N];
    let _ = ring::rand::SystemRandom::new().fill(&mut out);
    out
}

pub fn base64(b: &[u8]) -> String {
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() {
                SET[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

/// What the server has to answer to a key.
pub fn accepted(key: &str) -> String {
    let text = format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    let sum = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, text.as_bytes());
    base64(sum.as_ref())
}

/// A frame as clients send them: whole, and masked.
fn frame(op: u8, body: &[u8]) -> Vec<u8> {
    let mask: [u8; 4] = random();
    let mut out = Vec::with_capacity(body.len() + 14);
    out.push(0x80 | op);
    match body.len() {
        n if n < 126 => out.push(0x80 | n as u8),
        n if n < 1 << 16 => {
            out.push(0x80 | 126);
            out.extend((n as u16).to_be_bytes());
        }
        n => {
            out.push(0x80 | 127);
            out.extend((n as u64).to_be_bytes());
        }
    }
    out.extend(mask);
    out.extend(body.iter().zip(mask.iter().cycle()).map(|(b, m)| b ^ m));
    out
}

/// A frame from the server: whether it is the last of its message, its kind,
/// its content; and how many bytes it took.
struct Frame {
    last: bool,
    op: u8,
    body: Vec<u8>,
    size: usize,
}

/// The first frame in `b`: `None` until all of it is here.
fn parse(b: &[u8]) -> Result<Option<Frame>, String> {
    let [a, c, ..] = *b else {
        return Ok(None);
    };
    if a & 0x70 != 0 {
        return Err("the server uses an extension nobody asked for".into());
    }
    if c & 0x80 != 0 {
        return Err("the server masked a frame".into());
    }
    let (last, op) = (a & 0x80 != 0, a & 15);
    let (len, head) = match c {
        126 => {
            let Some(n) = b.get(2..4) else {
                return Ok(None);
            };
            (u16::from_be_bytes([n[0], n[1]]) as u64, 4)
        }
        127 => {
            let Some(n) = b.get(2..10) else {
                return Ok(None);
            };
            (u64::from_be_bytes(n.try_into().unwrap_or_default()), 10)
        }
        n => (n as u64, 2),
    };
    if op >= 8 && (len > 125 || !last) {
        return Err("a control frame is too long".into());
    }
    if len > MAX_MESSAGE as u64 {
        return Err("a message is too long".into());
    }
    let size = head + len as usize;
    Ok(b.get(head..size).map(|body| Frame {
        last,
        op,
        body: body.to_vec(),
        size,
    }))
}

/// A connection that could not be made, or broke.
pub(crate) fn broken(why: String) -> SocketPart {
    SocketPart::Closed {
        code: 1006,
        reason: String::new(),
        clean: false,
        why,
    }
}

impl Fetcher {
    /// Connect for a page's script, send what `orders` say and call `on` with
    /// all that happens, until the connection is closed or nobody sends orders
    /// any more. Stays on this thread for as long.
    pub fn socket(
        &self,
        page: &Url,
        call: &SocketCall,
        orders: Receiver<SocketOrder>,
        on: &(dyn Fn(SocketPart) + Sync),
    ) {
        let mut call = std::borrow::Cow::Borrowed(call);
        if let (Some(csp), Ok(mut u)) = (self.csp(), Url::parse(&call.url)) {
            if csp.upgrades() && u.scheme() == "ws" && !is_private_host(&u) {
                u = crate::hsts::secured(&u);
                call.to_mut().url = u.to_string();
            }
            let own = Default::default();
            if !csp.allows(crate::csp::Kind::Connect, &u, false, &own) {
                return on(broken(crate::net::AGAINST_POLICY.into()));
            }
        }
        let call = &*call;
        if let Some(broker) = self.link() {
            let ask = crate::broker::Ask::Socket {
                page: page.clone(),
                url: call.url.clone(),
                protocols: call.protocols.clone(),
                framed: self.frame().as_deref().map(Into::into),
            };
            return broker.socket(ask, orders, &|a| on(a.socket_part()));
        }
        let (way, protocol) = match self.socket_open(page, call) {
            Ok(v) => v,
            Err(why) => return on(broken(why)),
        };
        on(SocketPart::Open { protocol });
        match way {
            Way::Here(link, rest) => link.converse(rest, orders, on),
            Way::Far(far) => far.converse(orders, on),
        }
    }

    fn socket_open(&self, page: &Url, call: &SocketCall) -> Result<(Way, String), String> {
        let mut url = Url::parse(&call.url).map_err(|_| "the address is not valid".to_string())?;
        if self.only_secure(&url) {
            url = crate::hsts::secured(&url);
        }
        let secure = match url.scheme() {
            "wss" => true,
            "ws" => false,
            s => return Err(format!("\"{s}:\" is no address for a WebSocket")),
        };
        let judged = self.judge(&crate::extensions::rules::Question {
            url: &url,
            kind: "websocket",
            method: "GET",
            by: Some(page),
        });
        if judged.block && judged.tracker {
            return Err("CoGgg blocks this tracker".into());
        }
        if judged.block {
            return Err("an extension has blocked it".into());
        }
        // The same address as a page would have it.
        let web = url.as_str().replacen("ws", "http", 1);
        let web = Url::parse(&web).map_err(|e| e.to_string())?;
        if page.scheme() == "https" && !secure && !is_private_host(&web) {
            return Err("an https page can't use an unencrypted WebSocket".into());
        }
        if is_private_host(&web) && !is_private_host(page) {
            return Err("a page on the internet can't reach addresses on your own network".into());
        }
        let host = url.host_str().ok_or("the address has no host")?.to_string();
        let port = url.port_or_known_default().unwrap_or(80);
        let proxied = !is_private_host(&web) && !crate::net::is_test_name(&host);
        let bare = host.clone();
        let key = base64(&random::<16>());
        let mut path = url.path().to_string();
        if let Some(q) = url.query() {
            path = format!("{path}?{q}");
        }
        let named = match url.port() {
            Some(p) => format!("{host}:{p}"),
            None => host,
        };
        let mut ask = format!(
            "GET {path} HTTP/1.1\r\nHost: {named}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\nOrigin: {}\r\n\
             User-Agent: {USER_AGENT}\r\nCache-Control: no-cache\r\nPragma: no-cache\r\n",
            page.site_text()
        );
        if !call.protocols.is_empty() {
            let list = call.protocols.join(", ");
            ask += &format!("Sec-WebSocket-Protocol: {list}\r\n");
        }
        let now = crate::profile::now();
        if same_site(page, &web) && self.cookies_with(&web) {
            if let Some(c) = self.cookies().header_for(&web, now) {
                ask += &format!("Cookie: {c}\r\n");
            }
        }
        ask += "\r\n";
        let to = Dial {
            secure,
            host: bare,
            port,
            proxied,
            ask,
            known: Vec::new(),
        };
        let (way, first, headers) = match crate::http::far::socket(&to) {
            Some(far) => {
                let (far, first, headers) = far.map_err(|e| e.text)?;
                (Way::Far(far), first, headers)
            }
            None => {
                let (link, first, headers, rest) = Link::open(&to).map_err(|e| e.text)?;
                (Way::Here(Box::new(link), rest), first, headers)
            }
        };
        let header = |k: &str| headers.iter().find(|h| h.0 == k).map(|h| h.1.as_str());
        if first.split(' ').nth(1) != Some("101") {
            return Err(format!("the server answered \"{first}\""));
        }
        let agrees = header("upgrade").is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
            && header("sec-websocket-accept") == Some(accepted(&key).as_str());
        if !agrees {
            return Err("the server doesn't speak WebSocket here".into());
        }
        let protocol = header("sec-websocket-protocol").unwrap_or("").to_string();
        if !protocol.is_empty() && !call.protocols.contains(&protocol) {
            return Err(format!(
                "the server chose \"{protocol}\", which wasn't offered"
            ));
        }
        if header("sec-websocket-extensions").is_some_and(|v| !v.is_empty()) {
            return Err("the server chose an extension nobody offered".into());
        }
        if same_site(page, &web) && self.cookies_with(&web) {
            let set: Vec<&str> = headers
                .iter()
                .filter(|h| h.0 == "set-cookie")
                .map(|h| h.1.as_str())
                .collect();
            if !set.is_empty() {
                {
                    let mut jar = self.cookies();
                    for c in set {
                        let _ = jar.store(&web, c, now);
                    }
                }
                self.save_cookies();
            }
        }
        Ok((way, protocol))
    }
}

impl Link {
    /// Connect, ask, and wait for the head of the answer: its first line,
    /// its headers, and what came after it.
    #[allow(clippy::type_complexity)]
    pub(crate) fn open(
        to: &Dial,
    ) -> Result<(Link, String, Vec<(String, String)>, Vec<u8>), HttpError> {
        let wrong = |k: Kind| move |e: String| HttpError::new(k, e);
        let known: Vec<_> = to.known.iter().filter_map(|a| a.parse().ok()).collect();
        let proxy = to
            .proxied
            .then(|| crate::http::proxy(to.secure, &to.host))
            .flatten();
        let tcp = match proxy {
            Some(p) => through(&p, &to.host, to.port).map_err(wrong(Kind::Proxy))?,
            None => crate::http::dial(&to.host, to.port, PATIENCE, &known)?,
        };
        let _ = tcp.set_read_timeout(Some(PATIENCE));
        let tls = if to.secure {
            let bare = to.host.trim_start_matches('[').trim_end_matches(']');
            let name = rustls::pki_types::ServerName::try_from(bare.to_string())
                .map_err(|e| wrong(Kind::Tls)(e.to_string()))?;
            let config = crate::http::tls(false).map_err(wrong(Kind::Tls))?;
            let mut c = rustls::ClientConnection::new(config, name)
                .map_err(|e| wrong(Kind::Tls)(e.to_string()))?;
            while c.is_handshaking() {
                c.complete_io(&mut &tcp)
                    .map_err(|e| wrong(Kind::Tls)(e.to_string()))?;
            }
            Some(Mutex::new(c))
        } else {
            None
        };
        let link = Link { tcp, tls };
        link.write(to.ask.as_bytes())
            .map_err(|e| wrong(Kind::Broken)(e.to_string()))?;
        let (first, headers, rest) = read_head(&link).map_err(wrong(Kind::Broken))?;
        let _ = link.tcp.set_read_timeout(None);
        let _ = link.tcp.set_write_timeout(Some(PATIENCE * 4));
        Ok((link, first, headers, rest))
    }

    /// Send what `orders` say and tell `on` what happens, until it is closed.
    pub(crate) fn converse(
        self,
        rest: Vec<u8>,
        orders: Receiver<SocketOrder>,
        on: &(dyn Fn(SocketPart) + Sync),
    ) {
        converse(&self, rest, orders, on);
        let _ = self.tcp.shutdown(Shutdown::Both);
    }
}

/// A way through a proxy.
fn through(p: &Url, host: &str, port: u16) -> Result<TcpStream, String> {
    let at = p.host_str().ok_or("the proxy has no host")?;
    let its_port = p.port_or_known_default().unwrap_or(80);
    let tcp = crate::http::dial(at, its_port, PATIENCE, &[]).map_err(|e| e.text)?;
    let mut ask = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n");
    if !p.username().is_empty() {
        let bytes = |s: &str| {
            url::form_urlencoded::parse(format!("a={s}").as_bytes())
                .next()
                .map(|v| v.1.into_owned())
                .unwrap_or_default()
        };
        let who = format!(
            "{}:{}",
            bytes(p.username()),
            bytes(p.password().unwrap_or(""))
        );
        ask += &format!("Proxy-Authorization: Basic {}\r\n", base64(who.as_bytes()));
    }
    ask += "\r\n";
    let _ = tcp.set_read_timeout(Some(PATIENCE));
    let link = Link { tcp, tls: None };
    link.write(ask.as_bytes()).map_err(|e| e.to_string())?;
    let (first, _, rest) = read_head(&link)?;
    if first.split(' ').nth(1) != Some("200") || !rest.is_empty() {
        return Err(format!("the proxy answered \"{first}\""));
    }
    Ok(link.tcp)
}

/// Both sides talk until one has enough.
fn converse(
    link: &Link,
    mut got: Vec<u8>,
    orders: Receiver<SocketOrder>,
    on: &(dyn Fn(SocketPart) + Sync),
) {
    let over = AtomicBool::new(false);
    // Whether a goodbye has been sent.
    let left = AtomicBool::new(false);
    let said = Mutex::new(());
    let send = |op: u8, body: &[u8]| {
        let _one = guard(&said);
        if left.load(Ordering::Acquire) {
            return Ok(());
        }
        if op == 8 {
            left.store(true, Ordering::Release);
        }
        link.write(&frame(op, body))
    };
    std::thread::scope(|scope| {
        let (over, send) = (&over, &send);
        scope.spawn(move || {
            let mut until: Option<Instant> = None;
            loop {
                if over.load(Ordering::Acquire) {
                    return;
                }
                if until.is_some_and(|u| Instant::now() > u) {
                    break;
                }
                let r = match orders.recv_timeout(Duration::from_millis(250)) {
                    Ok(SocketOrder::Text(t)) => {
                        let r = send(1, t.as_bytes());
                        on(SocketPart::Sent(t.len()));
                        r
                    }
                    Ok(SocketOrder::Binary(b)) => {
                        let r = send(2, &b);
                        on(SocketPart::Sent(b.len()));
                        r
                    }
                    Ok(SocketOrder::Close(why)) => {
                        until = until.or(Some(Instant::now() + GOODBYE));
                        let mut body = Vec::new();
                        if let Some((code, reason)) = why {
                            body.extend(code.to_be_bytes());
                            body.extend(reason.bytes().take(123));
                        }
                        send(8, &body)
                    }
                    Err(RecvTimeoutError::Timeout) => continue,
                    // The page is gone.
                    Err(RecvTimeoutError::Disconnected) => {
                        let _ = send(8, &1001u16.to_be_bytes());
                        break;
                    }
                };
                if r.is_err() {
                    break;
                }
            }
            // This ends the reading as well.
            let _ = link.tcp.shutdown(Shutdown::Both);
        });

        // The message whose parts are arriving.
        let mut whole: Option<(u8, Vec<u8>)> = None;
        let fail = |code: u16, why: &str| {
            let _ = send(8, &code.to_be_bytes());
            broken(why.to_string())
        };
        let last = 'all: loop {
            let f = match parse(&got) {
                Ok(Some(f)) => f,
                Err(e) => break fail(1002, &e),
                Ok(None) => {
                    match link.read(&mut got) {
                        Ok(n) if n > 0 => {}
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Ok(_) => break broken("the connection was lost".into()),
                        Err(e) => break broken(e.to_string()),
                    }
                    continue;
                }
            };
            got.drain(..f.size);
            match (f.op, &mut whole) {
                (0, Some((_, body))) => body.extend(f.body),
                (1 | 2, w @ None) => *w = Some((f.op, f.body)),
                (8, _) => {
                    let code = match f.body.len() {
                        0 => 1005,
                        1 => break fail(1002, "the server's goodbye is damaged"),
                        _ => u16::from_be_bytes([f.body[0], f.body[1]]),
                    };
                    let reason = f.body.get(2..).unwrap_or(&[]).to_vec();
                    let _ = send(8, &f.body[..f.body.len().min(2)]);
                    break SocketPart::Closed {
                        code,
                        reason: String::from_utf8_lossy(&reason).into_owned(),
                        clean: true,
                        why: String::new(),
                    };
                }
                (9, _) => {
                    let _ = send(10, &f.body);
                    continue;
                }
                (10, _) => continue,
                _ => break fail(1002, "the server's frames are out of order"),
            }
            if whole.as_ref().is_some_and(|w| w.1.len() > MAX_MESSAGE) {
                break fail(1009, "a message is too long");
            }
            if f.last {
                match whole.take() {
                    Some((1, body)) => match String::from_utf8(body) {
                        Ok(t) => on(SocketPart::Text(t)),
                        Err(_) => break 'all fail(1007, "a message is not proper text"),
                    },
                    Some((_, body)) => on(SocketPart::Binary(body)),
                    None => {}
                }
            }
        };
        over.store(true, Ordering::Release);
        on(last);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_answered_as_the_standard_says() {
        assert_eq!(
            accepted("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
        assert_eq!(
            [base64(b"a"), base64(b"ab"), base64(b"abc")],
            ["YQ==", "YWI=", "YWJj"]
        );
    }

    #[test]
    fn frames_are_read_piece_by_piece() {
        assert!(parse(&[0x81]).unwrap().is_none());
        assert!(parse(&[0x81, 3, b'a', b'b']).unwrap().is_none());
        let f = parse(&[0x81, 2, b'a', b'b', 9]).unwrap().unwrap();
        assert_eq!((f.last, f.op, f.body, f.size), (true, 1, b"ab".to_vec(), 4));
        let mut long = vec![0x02, 126, 1, 0];
        long.extend([7; 256]);
        let f = parse(&long).unwrap().unwrap();
        assert_eq!((f.last, f.op, f.body.len(), f.size), (false, 2, 256, 260));
        for wrong in [
            &[0xc1, 0][..],
            &[0x81, 0x80],
            &[0x89, 126, 0, 200],
            &[0x09, 0],
        ] {
            assert!(parse(wrong).is_err(), "{wrong:?}");
        }
        assert!(
            parse(&[0x82, 127, 1, 0, 0, 0, 0, 0, 0, 0]).is_err(),
            "too long"
        );
    }
}
