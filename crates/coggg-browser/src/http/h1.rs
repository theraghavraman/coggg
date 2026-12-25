//! HTTP/1.1 (RFC 9112): one request at a time on a connection.

use super::{authority, h2::Fail, packings, target, HttpError, Key, Kind, Pool, Request};
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;
use url::Url;

const MAX_HEAD: usize = 256 << 10;

enum Pipe {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

pub struct Conn {
    pipe: Pipe,
    /// Read from the connection and not yet from here.
    held: Vec<u8>,
    at: usize,
    /// The proxy that is asked for whole addresses.
    proxy: Option<Url>,
}

impl Conn {
    pub fn plain(tcp: TcpStream, proxy: Option<Url>) -> Conn {
        Conn {
            pipe: Pipe::Plain(tcp),
            held: Vec::new(),
            at: 0,
            proxy,
        }
    }

    pub fn tls(tcp: TcpStream, c: rustls::ClientConnection) -> Conn {
        Conn {
            pipe: Pipe::Tls(Box::new(rustls::StreamOwned::new(c, tcp))),
            held: Vec::new(),
            at: 0,
            proxy: None,
        }
    }

    fn tcp(&self) -> &TcpStream {
        match &self.pipe {
            Pipe::Plain(t) => t,
            Pipe::Tls(t) => &t.sock,
        }
    }

    /// Whether a waiting connection is still open: the server said nothing
    /// since, not even goodbye.
    pub fn quiet(&mut self) -> bool {
        let tcp = self.tcp();
        if self.at < self.held.len() || tcp.set_nonblocking(true).is_err() {
            return false;
        }
        let quiet = matches!(tcp.peek(&mut [0]), Err(e) if e.kind() == ErrorKind::WouldBlock);
        tcp.set_nonblocking(false).is_ok() && quiet
    }

    fn timeouts(&self, idle: Duration) {
        let _ = self.tcp().set_read_timeout(Some(idle));
        let _ = self.tcp().set_write_timeout(Some(idle));
    }

    fn fill(&mut self) -> std::io::Result<usize> {
        if self.at == self.held.len() {
            self.held.clear();
            self.at = 0;
        }
        let len = self.held.len();
        self.held.resize(len + (16 << 10), 0);
        let n = loop {
            let n = match &mut self.pipe {
                Pipe::Plain(t) => t.read(&mut self.held[len..]),
                Pipe::Tls(t) => match t.read(&mut self.held[len..]) {
                    // Many servers close without saying so.
                    Err(e) if e.kind() == ErrorKind::UnexpectedEof => Ok(0),
                    n => n,
                },
            };
            match n {
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                n => break n,
            }
        };
        self.held.truncate(len + *n.as_ref().unwrap_or(&0));
        n
    }

    /// A line without its end.
    fn line(&mut self, most: usize) -> std::io::Result<String> {
        let mut from = self.at;
        loop {
            if let Some(i) = self.held[from..].iter().position(|b| *b == b'\n') {
                let line = &self.held[self.at..from + i];
                let line = line.strip_suffix(b"\r").unwrap_or(line);
                let text = match std::str::from_utf8(line) {
                    Ok(s) => s.to_string(),
                    Err(_) => line.iter().map(|b| *b as char).collect(),
                };
                self.at = from + i + 1;
                return Ok(text);
            }
            let seen = self.held.len() - self.at;
            if seen > most {
                return Err(std::io::Error::other("a line is too long"));
            }
            if self.fill()? == 0 {
                return Err(ErrorKind::UnexpectedEof.into());
            }
            from = self.at + seen;
        }
    }

    fn write(&mut self, b: &[u8]) -> std::io::Result<()> {
        match &mut self.pipe {
            Pipe::Plain(t) => t.write_all(b),
            Pipe::Tls(t) => t.write_all(b).and_then(|()| t.flush()),
        }
    }

    fn take(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.at == self.held.len() && self.fill()? == 0 {
            return Ok(0);
        }
        let n = buf.len().min(self.held.len() - self.at);
        buf[..n].copy_from_slice(&self.held[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// How the end of a body is known.
enum Left {
    Bytes(u64),
    /// In pieces, each with its length: what is left of this one, and
    /// whether it is the first.
    Pieces(u64, bool),
    UntilClosed,
    Nothing,
}

pub struct Body {
    conn: Option<Conn>,
    left: Left,
    keep: bool,
    key: Key,
    pool: Arc<Pool>,
}

impl Body {
    /// The connection is free again (or lost, if `whole` is false).
    fn over(&mut self, whole: bool) {
        if let Some(c) = self.conn.take() {
            self.left = Left::Nothing;
            self.pool.done(&self.key, (whole && self.keep).then_some(c));
        }
    }
}

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let Some(conn) = &mut self.conn else {
            return Ok(0);
        };
        let result = (|| {
            if let Left::Pieces(0, first) = self.left {
                if !first {
                    conn.line(16)?;
                }
                let line = conn.line(4096)?;
                let size = line.split(';').next().unwrap_or("").trim();
                let size = u64::from_str_radix(size, 16)
                    .map_err(|_| std::io::Error::other("a broken piece of the answer"))?;
                if size == 0 {
                    // Then only headers that nobody wants.
                    let mut most = 1000;
                    while !conn.line(MAX_HEAD)?.is_empty() && most > 0 {
                        most -= 1;
                    }
                    return Ok(0);
                }
                self.left = Left::Pieces(size, false);
            }
            let most = match self.left {
                Left::Bytes(0) | Left::Nothing => return Ok(0),
                Left::Bytes(n) | Left::Pieces(n, _) => n.min(buf.len() as u64) as usize,
                Left::UntilClosed => buf.len(),
            };
            let n = conn.take(&mut buf[..most])?;
            match &mut self.left {
                Left::Bytes(l) | Left::Pieces(l, _) => {
                    if n == 0 {
                        return Err(std::io::Error::new(
                            ErrorKind::UnexpectedEof,
                            "the server closed the connection in the middle",
                        ));
                    }
                    *l -= n as u64;
                }
                _ => {}
            }
            Ok(n)
        })();
        match &result {
            Ok(0) => self.over(!matches!(self.left, Left::UntilClosed)),
            // Free the connection at once, not when somebody reads the end.
            Ok(_) if matches!(self.left, Left::Bytes(0)) => self.over(true),
            Ok(_) => {}
            Err(_) => self.over(false),
        }
        result
    }
}

impl Drop for Body {
    fn drop(&mut self) {
        self.over(matches!(self.left, Left::Nothing | Left::Bytes(0)));
    }
}

type Answer = (u16, String, Vec<(String, String)>, Body);

fn head(r: &Request, proxy: Option<&Url>) -> Vec<u8> {
    let path = target(r.url);
    let host = authority(r.url);
    let to = match proxy {
        Some(_) => format!("http://{host}{path}"),
        None => path,
    };
    let mut h = format!("{} {to} HTTP/1.1\r\nHost: {host}\r\n", r.method);
    let mut put = |n: &str, v: &str| {
        // Nothing that would begin a header of its own.
        let clean = |s: &str| !s.contains(['\r', '\n', '\0']);
        if clean(n) && clean(v) && !n.is_empty() {
            h.push_str(&format!("{n}: {v}\r\n"));
        }
    };
    for (n, v) in &r.headers {
        put(n, v);
    }
    let has = |name: &str| r.headers.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
    if !has("accept-encoding") {
        put("Accept-Encoding", packings(r.url.scheme() == "https"));
    }
    if let Some(b) = r.body {
        put("Content-Length", &b.len().to_string());
    } else if matches!(r.method, "POST" | "PUT" | "PATCH") {
        put("Content-Length", "0");
    }
    if let Some(auth) = proxy.and_then(password) {
        put("Proxy-Authorization", &auth);
    }
    h.push_str("\r\n");
    h.into_bytes()
}

fn password(proxy: &Url) -> Option<String> {
    if proxy.username().is_empty() {
        return None;
    }
    let both = format!("{}:{}", proxy.username(), proxy.password().unwrap_or(""));
    let both = crate::net::percent_decode(&both);
    Some(format!("Basic {}", crate::socket::base64(&both)))
}

/// Send a request on a connection.
pub fn send(mut c: Conn, r: &Request, key: &Key, pool: &Arc<Pool>) -> Result<Answer, Fail> {
    c.timeouts(r.idle);
    let fail = |e: std::io::Error, again: bool| Fail {
        error: match e.kind() {
            ErrorKind::TimedOut | ErrorKind::WouldBlock => {
                HttpError::new(Kind::Timeout, "timed out")
            }
            ErrorKind::UnexpectedEof => {
                HttpError::new(Kind::Broken, "the server closed the connection")
            }
            _ => HttpError::io(&e, "The connection broke"),
        },
        again: again && !matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock),
    };
    let mut out = head(r, c.proxy.as_ref());
    // One packet where one is enough.
    let body = r.body.unwrap_or(&[]);
    let together = body.len() < 64 << 10;
    if together {
        out.extend(body);
    }
    let mut sent = c.write(&out);
    if sent.is_ok() && !together {
        sent = c.write(body);
    }
    // A server may answer, and close, before it has read everything.
    if let Err(e) = sent {
        if c.fill().unwrap_or(0) == 0 {
            return Err(fail(e, true));
        }
    }
    let mut first = true;
    let (status, text, version) = loop {
        let line = c.line(MAX_HEAD).map_err(|e| fail(e, first))?;
        first = false;
        let bad = || Fail {
            error: HttpError::new(Kind::Broken, "The server's answer isn't HTTP"),
            again: false,
        };
        let rest = line.strip_prefix("HTTP/1.").ok_or_else(bad)?;
        let mut parts = rest.splitn(3, ' ');
        let version = parts.next().unwrap_or("0").to_string();
        let status: u16 = parts
            .next()
            .and_then(|s| s.trim().parse().ok())
            .ok_or_else(bad)?;
        let text = parts.next().unwrap_or("").trim().to_string();
        if (100..200).contains(&status) && status != 101 {
            // "Go on", or a word in advance: the answer is still to come.
            while !c.line(MAX_HEAD).map_err(|e| fail(e, false))?.is_empty() {}
            continue;
        }
        break (status, text, version);
    };
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut size = 0;
    loop {
        let line = c.line(MAX_HEAD).map_err(|e| fail(e, false))?;
        if line.is_empty() {
            break;
        }
        size += line.len();
        if size > MAX_HEAD {
            return Err(Fail {
                error: HttpError::new(Kind::Broken, "The answer's headers are too long"),
                again: false,
            });
        }
        // A line that goes on, as they did long ago.
        if line.starts_with([' ', '\t']) {
            if let Some((_, v)) = headers.last_mut() {
                v.push(' ');
                v.push_str(line.trim());
            }
        } else if let Some((n, v)) = line.split_once(':') {
            headers.push((n.trim_end().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let all = |name: &str| {
        let same = headers.iter().filter(|(n, _)| n == name);
        let all: Vec<String> = same.map(|(_, v)| v.to_ascii_lowercase()).collect();
        all.join(",")
    };
    let in_pieces = all("transfer-encoding")
        .split(',')
        .any(|v| v.trim() == "chunked");
    let length = all("content-length");
    let mut lengths = length
        .split(',')
        .map(|v| v.trim().parse::<u64>().ok())
        .collect::<Vec<_>>();
    lengths.dedup();
    let left = if r.method == "HEAD" || matches!(status, 204 | 304) {
        Left::Nothing
    } else if in_pieces {
        Left::Pieces(0, true)
    } else {
        match lengths[..] {
            [Some(n)] => Left::Bytes(n),
            // Two lengths: somebody wants us to misread where it ends.
            [_, _, ..] => {
                return Err(Fail {
                    error: HttpError::new(Kind::Broken, "The answer has two lengths"),
                    again: false,
                })
            }
            _ => Left::UntilClosed,
        }
    };
    let said = all("connection");
    let says = |what: &str| said.split(',').any(|v| v.trim() == what);
    let keep = !says("close") && (version != "0" || says("keep-alive"));
    let mut body = Body {
        conn: Some(c),
        left,
        keep,
        key: key.clone(),
        pool: pool.clone(),
    };
    if matches!(body.left, Left::Nothing | Left::Bytes(0)) {
        body.over(true);
    }
    Ok((status, text, headers, body))
}

/// Ask a proxy for a way through to a server.
pub fn tunnel(
    tcp: &TcpStream,
    proxy: &Url,
    host: &str,
    port: u16,
    patience: Duration,
) -> Result<(), HttpError> {
    let refused = |e: String| HttpError::new(Kind::Proxy, e);
    let again = tcp.try_clone().map_err(|e| refused(e.to_string()))?;
    let mut c = Conn::plain(again, None);
    c.timeouts(patience);
    let auth = password(proxy)
        .map(|a| format!("Proxy-Authorization: {a}\r\n"))
        .unwrap_or_default();
    let ask = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n{auth}\r\n");
    c.write(ask.as_bytes())
        .map_err(|e| refused(e.to_string()))?;
    let first = c.line(MAX_HEAD).map_err(|e| refused(e.to_string()))?;
    if first.split(' ').nth(1) != Some("200") {
        return Err(refused(first));
    }
    while !c
        .line(MAX_HEAD)
        .map_err(|e| refused(e.to_string()))?
        .is_empty()
    {}
    Ok(())
}
