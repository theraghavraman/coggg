//! CoGgg's own HTTP client: HTTP/2 where the server speaks it, HTTP/1.1
//! elsewhere, over connections that are kept and used again.
//!
//! What the network is asked, and what may be asked, is decided elsewhere
//! ([`crate::net`], [`crate::scriptnet`]). This only gets a request to a
//! server and its answer back. Connections are kept apart by the site they
//! are used for, so that a server can't tell by them that two sites have the
//! same visitor.

pub mod far;
mod h1;
mod h2;
mod hpack;
mod tables;

use std::collections::HashMap;
use std::io::{ErrorKind, Read};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use url::Url;

/// How many HTTP/1.1 connections to a server at once, as in other browsers.
const PER_SERVER: usize = 6;
/// A connection that waits longer than this isn't used again.
const KEEP: Duration = Duration::from_secs(60);
/// When a server has several addresses, try the next one after this.
const NEXT_ADDRESS: Duration = Duration::from_millis(250);

/// What went wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The name has no address.
    Dns,
    /// Nobody there took the connection.
    Connect,
    /// Nobody there answered in time.
    ConnectTimeout,
    Proxy,
    /// The server couldn't prove who it is.
    Tls,
    /// It was connected, and then fell silent.
    Timeout,
    Broken,
}

#[derive(Clone, Debug)]
pub struct HttpError {
    pub kind: Kind,
    pub text: String,
}

impl HttpError {
    pub(crate) fn new(kind: Kind, text: impl Into<String>) -> HttpError {
        HttpError {
            kind,
            text: text.into(),
        }
    }

    /// `what` went wrong, as the system says it.
    pub(crate) fn io(e: &std::io::Error, what: &str) -> HttpError {
        let kind = match e.kind() {
            ErrorKind::TimedOut | ErrorKind::WouldBlock => Kind::Timeout,
            ErrorKind::InvalidData => Kind::Tls,
            _ => Kind::Broken,
        };
        HttpError::new(kind, format!("{what}: {e}"))
    }

    fn into_io(self) -> std::io::Error {
        let kind = match self.kind {
            Kind::Timeout => ErrorKind::TimedOut,
            _ => ErrorKind::ConnectionReset,
        };
        std::io::Error::new(kind, self.text)
    }
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a Url,
    /// Without `Host`, `Content-Length` and what else the connection needs.
    pub headers: Vec<(String, String)>,
    pub body: Option<&'a [u8]>,
    /// The site of the page it is for.
    pub partition: String,
    /// How soon it is wanted: 0 for the page itself, 7 for what can wait.
    pub urgency: u8,
    pub connect_timeout: Duration,
    /// The longest silence.
    pub idle: Duration,
    /// Whether a proxy from the environment is used.
    pub proxied: bool,
    /// The server's addresses, if they are known already.
    pub known: &'a [SocketAddr],
}

pub struct Reply {
    pub status: u16,
    pub status_text: String,
    /// Names in lower case.
    pub headers: Vec<(String, String)>,
    /// The body as it was before it was packed for the way.
    pub body: Box<dyn Read + Send + Sync>,
    packed: bool,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.all(name).into_iter().next()
    }

    pub fn all(&self, name: &str) -> Vec<&str> {
        let same = self.headers.iter().filter(|(n, _)| n == name);
        same.map(|(_, v)| v.as_str()).collect()
    }

    /// How long the body is, if that is known.
    pub fn length(&self) -> Option<u64> {
        let l = self.header("content-length").filter(|_| !self.packed);
        l.and_then(|v| v.trim().parse().ok())
    }
}

/// Which connections a request can go on.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    secure: bool,
    host: String,
    port: u16,
    partition: String,
    proxied: bool,
}

#[derive(Default)]
struct Server {
    h2: Option<Arc<h2::Conn>>,
    idle: Vec<(h1::Conn, Instant)>,
    /// HTTP/1.1 connections in use, and any that are being made.
    busy: usize,
    /// The first connection is being made: only then is it known whether one
    /// is enough for all.
    probing: bool,
    old: bool,
    failed: Option<(Instant, HttpError)>,
}

#[derive(Default)]
struct Pool {
    servers: Mutex<HashMap<Key, Server>>,
    news: Condvar,
}

impl Pool {
    fn lock(&self) -> MutexGuard<'_, HashMap<Key, Server>> {
        self.servers.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// An HTTP/1.1 connection is no longer in use, and may be used again.
    fn done(&self, key: &Key, conn: Option<h1::Conn>) {
        let mut all = self.lock();
        let s = all.entry(key.clone()).or_default();
        s.busy = s.busy.saturating_sub(1);
        if let Some(c) = conn.filter(|_| s.idle.len() < PER_SERVER) {
            s.idle.push((c, Instant::now()));
        }
        drop(all);
        self.news.notify_all();
    }
}

/// All connections of the browser. Copies share them. If the network has a
/// process of its own ([`far`]), they are there, under a number.
#[derive(Clone)]
pub struct Client(Arc<Pool>, Option<u64>);

impl Default for Client {
    fn default() -> Client {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Client(Arc::default(), Some(n))
    }
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Client")
    }
}

enum Way {
    New(Arc<h2::Conn>),
    Old(h1::Conn, bool),
}

impl Client {
    /// One that makes its connections itself in any case.
    fn here() -> Client {
        Client(Arc::default(), None)
    }

    fn way(&self, key: &Key, r: &Request) -> Result<Way, HttpError> {
        let begun = Instant::now();
        let mut all = self.0.lock();
        loop {
            if all.len() > 300 {
                // Servers of pages that are long gone.
                all.retain(|k, s| {
                    s.idle.retain(|(_, since)| since.elapsed() < KEEP);
                    let h2 = s.h2.as_ref().is_some_and(|c| c.usable());
                    k == key || h2 || !s.idle.is_empty() || s.busy > 0 || s.probing
                });
            }
            let s = all.entry(key.clone()).or_default();
            if let Some(c) = &s.h2 {
                if c.usable() {
                    return Ok(Way::New(c.clone()));
                }
                s.h2 = None;
            }
            // Sending something twice does harm where it is an order: those
            // get a connection that surely works.
            while let Some((mut c, since)) = s.idle.pop() {
                if since.elapsed() < KEEP && r.body.is_none() && c.quiet() {
                    s.busy += 1;
                    return Ok(Way::Old(c, true));
                }
            }
            if let Some((_, e)) = s.failed.as_ref().filter(|(at, _)| *at > begun) {
                return Err(e.clone());
            }
            let waited = begun.elapsed() > r.idle + r.connect_timeout;
            if !(s.probing || s.busy >= PER_SERVER) || waited {
                s.busy += 1;
                s.probing = key.secure && !s.old;
                break;
            }
            let more = self.0.news.wait_timeout(all, Duration::from_secs(1));
            all = more.unwrap_or_else(|e| e.into_inner()).0;
        }
        drop(all);
        let made = open(key, r);
        let mut all = self.0.lock();
        let s = all.entry(key.clone()).or_default();
        s.probing = false;
        let way = match made {
            Ok(Way::New(c)) => {
                s.busy = s.busy.saturating_sub(1);
                s.h2 = Some(c.clone());
                Ok(Way::New(c))
            }
            Ok(old) => {
                s.old = true;
                Ok(old)
            }
            Err(e) => {
                s.busy = s.busy.saturating_sub(1);
                s.failed = Some((Instant::now(), e.clone()));
                Err(e)
            }
        };
        drop(all);
        self.0.news.notify_all();
        way
    }

    /// Send a request and wait for the head of the answer. Redirects are the
    /// caller's.
    pub fn send(&self, r: &Request) -> Result<Reply, HttpError> {
        if let Some(sent) = self.1.and_then(|n| far::send(n, r)) {
            return sent;
        }
        let host = r.url.host_str().unwrap_or("").to_string();
        let secure = r.url.scheme() == "https";
        let key = Key {
            secure,
            port: r
                .url
                .port_or_known_default()
                .unwrap_or(if secure { 443 } else { 80 }),
            host,
            partition: r.partition.clone(),
            proxied: r.proxied,
        };
        let mut tries = 0;
        loop {
            tries += 1;
            let (status, status_text, headers, body) = match self.way(&key, r)? {
                Way::New(c) => match send_new(&c, r) {
                    Ok((status, headers, body)) => {
                        let body: Box<dyn Read + Send + Sync> = Box::new(body);
                        (status, String::new(), headers, body)
                    }
                    Err(f) if f.again && tries < 4 => continue,
                    Err(f) => return Err(f.error),
                },
                Way::Old(c, used) => match h1::send(c, r, &key, &self.0) {
                    Ok((status, text, headers, body)) => {
                        let body: Box<dyn Read + Send + Sync> = Box::new(body);
                        (status, text, headers, body)
                    }
                    Err(f) => {
                        self.0.done(&key, None);
                        // The server may close a waiting connection at the
                        // very moment that it is used again.
                        if used && f.again && tries < 4 {
                            continue;
                        }
                        return Err(f.error);
                    }
                },
            };
            let whole = r.method == "HEAD" || matches!(status, 204 | 304);
            let packed = headers.iter().filter(|(n, _)| n == "content-encoding");
            let packed: Vec<String> = packed
                .flat_map(|(_, v)| v.split(','))
                .map(|v| v.trim().to_ascii_lowercase())
                .filter(|v| !v.is_empty() && v != "identity")
                .collect();
            let is_packed = !packed.is_empty() && !whole;
            let body = if is_packed {
                unpacked(body, &packed)?
            } else {
                body
            };
            return Ok(Reply {
                status,
                status_text,
                headers,
                body,
                packed: is_packed,
            });
        }
    }
}

/// What is read is packed with each of `how`, the last one outermost.
fn unpacked(
    mut body: Box<dyn Read + Send + Sync>,
    how: &[String],
) -> Result<Box<dyn Read + Send + Sync>, HttpError> {
    for h in how.iter().rev() {
        body = match h.as_str() {
            "gzip" | "x-gzip" => Box::new(flate2::read::MultiGzDecoder::new(body)),
            "deflate" => Box::new(Deflated::Unknown(Some(body))),
            "br" => Box::new(brotli_decompressor::Decompressor::new(body, 16 << 10)),
            _ => {
                return Err(HttpError::new(
                    Kind::Broken,
                    format!("The answer is packed in a way CoGgg doesn't know ({h})"),
                ))
            }
        };
    }
    Ok(body)
}

type Raw = std::io::Chain<std::io::Cursor<Vec<u8>>, Box<dyn Read + Send + Sync>>;

/// `deflate` should be zlib's format; some servers send bare deflate.
enum Deflated {
    Unknown(Option<Box<dyn Read + Send + Sync>>),
    Zlib(flate2::read::ZlibDecoder<Raw>),
    Bare(flate2::read::DeflateDecoder<Raw>),
}

impl Read for Deflated {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Deflated::Unknown(body) = self {
            let Some(mut body) = body.take() else {
                return Ok(0);
            };
            let mut first = [0; 1];
            let n = body.read(&mut first)?;
            let all = std::io::Cursor::new(first[..n].to_vec()).chain(body);
            *self = if first[0] & 15 == 8 {
                Deflated::Zlib(flate2::read::ZlibDecoder::new(all))
            } else {
                Deflated::Bare(flate2::read::DeflateDecoder::new(all))
            };
        }
        match self {
            Deflated::Zlib(d) => d.read(buf),
            Deflated::Bare(d) => d.read(buf),
            Deflated::Unknown(_) => Ok(0),
        }
    }
}

/// The address as a server is asked for it.
fn target(u: &Url) -> String {
    match u.query() {
        Some(q) => format!("{}?{q}", u.path()),
        None => u.path().to_string(),
    }
}

/// `host:port`, without a port that goes without saying.
fn authority(u: &Url) -> String {
    let host = u.host_str().unwrap_or("");
    match u.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    }
}

/// How answers may be packed. Without encryption, some boxes on the way
/// spoil what they don't know.
fn packings(secure: bool) -> &'static str {
    if secure {
        "gzip, deflate, br"
    } else {
        "gzip, deflate"
    }
}

type NewAnswer = (u16, Vec<(String, String)>, h2::H2Body);

fn send_new(c: &h2::Conn, r: &Request) -> Result<NewAnswer, h2::Fail> {
    let (authority, path) = (authority(r.url), target(r.url));
    let own: Vec<(String, &str)> = r
        .headers
        .iter()
        .map(|(n, v)| (n.to_ascii_lowercase(), v.as_str()))
        .collect();
    let length = r.body.map(|b| b.len().to_string());
    let urgency = format!("u={}", r.urgency.min(7));
    let mut h = vec![
        (":method", r.method),
        (":scheme", r.url.scheme()),
        (":authority", &authority),
        (":path", &path),
    ];
    let bare = |n: &str| {
        matches!(
            n,
            "host" | "connection" | "keep-alive" | "transfer-encoding" | "upgrade" | "te"
        )
    };
    h.extend(own.iter().map(|(n, v)| (&**n, *v)).filter(|h| !bare(h.0)));
    let has = |name: &str| own.iter().any(|(n, _)| n == name);
    if !has("accept-encoding") {
        h.push(("accept-encoding", packings(true)));
    }
    if r.urgency != 3 && !has("priority") {
        h.push(("priority", &urgency));
    }
    if let Some(l) = &length {
        h.push(("content-length", l));
    }
    c.request(&h, r.body, r.idle)
}

/// Read the system's certificates now, not with the first connection.
pub fn load_certificates() {
    let _ = tls(true);
}

/// How a server proves who it is, the same for every connection.
pub(crate) fn tls(new: bool) -> Result<Arc<rustls::ClientConfig>, String> {
    type Both = [Arc<rustls::ClientConfig>; 2];
    static BOTH: OnceLock<Result<Both, String>> = OnceLock::new();
    let both = BOTH.get_or_init(|| {
        let mut roots = rustls::RootCertStore::empty();
        let found = rustls_native_certs::load_native_certs().map_err(|e| e.to_string())?;
        for c in found {
            let _ = roots.add(c);
        }
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let plain = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let mut new = plain.clone();
        new.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        Ok([Arc::new(plain), Arc::new(new)])
    });
    both.clone().map(|b| b[new as usize].clone())
}

/// The proxy that the environment names.
pub(crate) fn proxy(secure: bool, host: &str) -> Option<Url> {
    let from = |n: &str| {
        let v = std::env::var(n).or_else(|_| std::env::var(n.to_ascii_lowercase()));
        v.ok().filter(|v| !v.is_empty())
    };
    let none = from("NO_PROXY").unwrap_or_default();
    let direct = none.split(',').map(str::trim).any(|n| {
        let n = n.trim_start_matches('.');
        n == "*" || (!n.is_empty() && (host == n || host.ends_with(&format!(".{n}"))))
    });
    if direct {
        return None;
    }
    let own = if secure { "HTTPS_PROXY" } else { "HTTP_PROXY" };
    let named = ["ALL_PROXY", own].iter().find_map(|n| from(n))?;
    let named = if named.contains("://") {
        named
    } else {
        format!("http://{named}")
    };
    Url::parse(&named).ok().filter(|u| u.scheme() == "http")
}

/// Connect to a name, trying its addresses one after the other but not
/// waiting long for any while there are others.
pub(crate) fn dial(
    host: &str,
    port: u16,
    patience: Duration,
    known: &[SocketAddr],
) -> Result<TcpStream, HttpError> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let name = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let mut all = match known {
        [] => crate::net::resolve(&name)
            .map_err(|e| HttpError::new(Kind::Dns, format!("no address for {host}: {e}")))?,
        k => k.to_vec(),
    };
    // One of each family in turn, beginning with the system's favourite.
    let first = all.first().is_some_and(SocketAddr::is_ipv6);
    let (mut a, mut b): (Vec<_>, Vec<_>) = all.drain(..).partition(|x| x.is_ipv6() == first);
    a.truncate(4);
    b.truncate(4);
    let mut order = Vec::new();
    let (mut a, mut b) = (a.into_iter(), b.into_iter());
    loop {
        let two = (a.next(), b.next());
        if two == (None, None) {
            break;
        }
        order.extend(two.0);
        order.extend(two.1);
    }
    let failed = |e: Option<std::io::Error>| match e {
        Some(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
            HttpError::new(Kind::ConnectTimeout, format!("{e}"))
        }
        Some(e) => HttpError::new(Kind::Connect, format!("{e}")),
        None => HttpError::new(Kind::Dns, format!("no address for {host}")),
    };
    let ready = |s: TcpStream| {
        let _ = s.set_nodelay(true);
        s
    };
    if order.len() < 2 {
        let Some(one) = order.first() else {
            return Err(failed(None));
        };
        let made = TcpStream::connect_timeout(one, patience);
        return made.map(ready).map_err(|e| failed(Some(e)));
    }
    let (tell, told) = std::sync::mpsc::channel();
    let mut last = None;
    let mut open = 0;
    let until = Instant::now() + patience;
    let mut order = order.into_iter();
    loop {
        if let Some(a) = order.next() {
            let tell = tell.clone();
            open += 1;
            std::thread::spawn(move || {
                let _ = tell.send(TcpStream::connect_timeout(&a, patience));
            });
        }
        let more = order.len() > 0;
        if open == 0 && !more {
            return Err(failed(last));
        }
        let wait = if more {
            NEXT_ADDRESS
        } else {
            until.saturating_duration_since(Instant::now())
        };
        match told.recv_timeout(wait) {
            Ok(Ok(s)) => return Ok(ready(s)),
            Ok(Err(e)) => {
                open -= 1;
                last = Some(e);
            }
            Err(_) if more => {}
            Err(_) => return Err(failed(last.or(Some(ErrorKind::TimedOut.into())))),
        }
    }
}

/// Make a connection and find out what the server speaks.
fn open(key: &Key, r: &Request) -> Result<Way, HttpError> {
    let proxy = key.proxied.then(|| proxy(key.secure, &key.host)).flatten();
    let tcp = match &proxy {
        Some(p) => {
            let host = p.host_str().unwrap_or("");
            let port = p.port_or_known_default().unwrap_or(80);
            let tcp = dial(host, port, r.connect_timeout, &[])
                .map_err(|e| HttpError::new(Kind::Proxy, e.text))?;
            if key.secure {
                h1::tunnel(&tcp, p, &key.host, key.port, r.connect_timeout)?;
            }
            tcp
        }
        None => dial(&key.host, key.port, r.connect_timeout, r.known)?,
    };
    let set = |t| {
        tcp.set_read_timeout(Some(t))
            .and_then(|()| tcp.set_write_timeout(Some(t)))
            .map_err(|e| HttpError::io(&e, "The connection can't be set up"))
    };
    if !key.secure {
        set(r.idle)?;
        return Ok(Way::Old(
            h1::Conn::plain(tcp, proxy.filter(|_| !key.secure)),
            false,
        ));
    }
    set(r.connect_timeout.max(Duration::from_millis(100)))?;
    let wrong = |e: String| HttpError::new(Kind::Tls, e);
    let config = tls(true).map_err(|e| HttpError::new(Kind::Tls, e))?;
    let host = key.host.trim_start_matches('[').trim_end_matches(']');
    let name = rustls::pki_types::ServerName::try_from(host.to_string());
    let name = name.map_err(|e| wrong(e.to_string()))?;
    let mut c = rustls::ClientConnection::new(config, name).map_err(|e| wrong(e.to_string()))?;
    let mut both = &tcp;
    while c.is_handshaking() {
        c.complete_io(&mut both).map_err(|e| match e.kind() {
            ErrorKind::TimedOut | ErrorKind::WouldBlock => {
                HttpError::new(Kind::Timeout, "timed out")
            }
            ErrorKind::InvalidData => wrong(e.to_string()),
            _ => HttpError::new(Kind::Connect, format!("the TLS handshake broke off: {e}")),
        })?;
    }
    set(r.idle)?;
    if c.alpn_protocol() == Some(b"h2") {
        let conn = h2::Conn::new(tcp, h2::Pipe::Tls(Box::new(Mutex::new(c))));
        let conn = conn.map_err(|e| HttpError::io(&e, "The connection can't be set up"))?;
        return Ok(Way::New(Arc::new(conn)));
    }
    Ok(Way::Old(h1::Conn::tls(tcp, c), false))
}
