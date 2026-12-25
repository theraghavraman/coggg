//! HTTP/2 (RFC 9113): many requests at once on one connection.
//!
//! Two threads look after a connection. One reads what the server sends and
//! sorts it by stream; the other writes what is in `State::out`. Whoever
//! makes a request puts frames there and waits for its stream to be told
//! something, so a slow reader or a full socket holds up nobody else.

use super::hpack::{Decoder, Encoder};
use super::{HttpError, Kind};
use std::collections::{HashMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
/// How much a server may send on a stream, and on all of them, before we say
/// that it was read.
const STREAM_WINDOW: usize = 2 << 20;
const WHOLE_WINDOW: usize = 16 << 20;
/// What the standard has both begin with.
const FIRST_WINDOW: i64 = 65_535;
const MAX_FRAME: usize = 16_384;
/// The most headers that count, and the longest block of them that is read.
const MAX_HEADERS: usize = 256 << 10;
const MAX_BLOCK: usize = 512 << 10;
/// Frames that wait to be written. A server that makes us answer faster than
/// it reads gets no more answers.
const MAX_WAITING: usize = 10_000;
/// A connection that nobody uses for so long is closed.
const IDLE: Duration = Duration::from_secs(90);
/// After so long without a word, ask whether the server is still there.
const DOUBT: Duration = Duration::from_secs(20);

const DATA: u8 = 0;
const HEADERS: u8 = 1;
const RST: u8 = 3;
const SETTINGS: u8 = 4;
const PUSH: u8 = 5;
const PING: u8 = 6;
const GOAWAY: u8 = 7;
const WINDOW: u8 = 8;
const CONTINUATION: u8 = 9;

const END_STREAM: u8 = 1;
const ACK: u8 = 1;
const END_HEADERS: u8 = 4;
const PADDED: u8 = 8;
const PRIORITY: u8 = 32;

const CANCEL: u32 = 8;
const REFUSED: u32 = 7;

type Headers = Vec<(String, String)>;

#[derive(Default)]
struct Stream {
    head: Option<(u16, Headers)>,
    data: VecDeque<Vec<u8>>,
    /// Nothing follows.
    ended: bool,
    error: Option<Fail>,
    send_window: i64,
    /// Read since the server was last told so.
    unsaid: usize,
    /// Bytes that arrived and wait to be read.
    held: usize,
}

/// Why a request got no answer, and whether the server surely did nothing
/// with it, so that it can be sent again.
#[derive(Clone, Debug)]
pub struct Fail {
    pub error: HttpError,
    pub again: bool,
}

struct State {
    streams: HashMap<u32, Stream>,
    next: u32,
    out: VecDeque<Vec<u8>>,
    encoder: Encoder,
    send_window: i64,
    peer_window: i64,
    peer_frame: usize,
    peer_streams: usize,
    /// No new streams: the server is going, or the connection is in doubt.
    closed: bool,
    dead: Option<Fail>,
    /// Data of all streams that the server hasn't been told of.
    unsaid: usize,
    heard: Instant,
    used: Instant,
}

/// The bytes between the frames and the socket.
pub enum Pipe {
    Tls(Box<Mutex<rustls::ClientConnection>>),
    #[cfg(test)]
    Plain,
}

struct Shared {
    state: Mutex<State>,
    /// Something happened to a stream or a window.
    news: Condvar,
    /// There is something to write.
    work: Condvar,
    pipe: Pipe,
    tcp: TcpStream,
}

pub struct Conn(Arc<Shared>);

fn frame(kind: u8, flags: u8, stream: u32, body: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(9 + body.len());
    f.extend(&(body.len() as u32).to_be_bytes()[1..]);
    f.push(kind);
    f.push(flags);
    f.extend(stream.to_be_bytes());
    f.extend(body);
    f
}

fn number(b: &[u8]) -> u32 {
    b.iter().take(4).fold(0, |n, b| n << 8 | *b as u32)
}

fn protocol(what: &str) -> HttpError {
    HttpError::new(Kind::Broken, format!("HTTP/2: {what}"))
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn push(&self, s: &mut State, frame: Vec<u8>) {
        if s.out.len() >= MAX_WAITING && s.dead.is_none() {
            self.die(s, protocol("the server asks for too much"));
        }
        s.out.push_back(frame);
        self.work.notify_one();
    }

    fn die(&self, s: &mut State, error: HttpError) {
        if s.dead.is_none() {
            let fail = Fail {
                error,
                again: false,
            };
            for st in s.streams.values_mut().filter(|s| !s.ended) {
                st.error.get_or_insert(fail.clone());
            }
            s.dead = Some(fail);
            s.closed = true;
        }
        self.news.notify_all();
        self.work.notify_all();
    }

    /// The thread that writes.
    fn write_all(&self) {
        let mut tcp = &self.tcp;
        loop {
            let mut batch = Vec::new();
            {
                let mut s = self.lock();
                while s.out.is_empty() && s.dead.is_none() && !self.tls_waits() {
                    s = self.work.wait(s).unwrap_or_else(|e| e.into_inner());
                }
                if s.dead.is_some() && s.out.is_empty() {
                    break;
                }
                while batch.len() < 32 << 10 {
                    let Some(f) = s.out.pop_front() else { break };
                    batch.extend(f);
                }
            }
            if let Err(e) = self.send(&mut tcp, &batch) {
                let e = HttpError::io(&e, "The connection broke while sending");
                self.die(&mut self.lock(), e);
                break;
            }
        }
        let _ = self.tcp.shutdown(Shutdown::Both);
    }

    fn tls_waits(&self) -> bool {
        match &self.pipe {
            Pipe::Tls(c) => c.lock().unwrap_or_else(|e| e.into_inner()).wants_write(),
            #[cfg(test)]
            Pipe::Plain => false,
        }
    }

    fn send(&self, tcp: &mut &TcpStream, mut bytes: &[u8]) -> std::io::Result<()> {
        match &self.pipe {
            Pipe::Tls(c) => loop {
                let mut sealed = Vec::new();
                {
                    let mut c = c.lock().unwrap_or_else(|e| e.into_inner());
                    let n = c.writer().write(bytes)?;
                    bytes = &bytes[n..];
                    while c.wants_write() {
                        c.write_tls(&mut sealed)?;
                    }
                }
                tcp.write_all(&sealed)?;
                if bytes.is_empty() {
                    return Ok(());
                }
            },
            #[cfg(test)]
            Pipe::Plain => tcp.write_all(bytes),
        }
    }

    /// Bytes of the connection, without their wrapping.
    fn receive(&self, buf: &mut [u8], out: &mut Vec<u8>) -> std::io::Result<usize> {
        let n = (&self.tcp).read(buf)?;
        match &self.pipe {
            Pipe::Tls(c) => {
                let mut c = c.lock().unwrap_or_else(|e| e.into_inner());
                let mut got = &buf[..n];
                loop {
                    if !got.is_empty() {
                        c.read_tls(&mut got)?;
                    }
                    let state = c
                        .process_new_packets()
                        .map_err(|e| std::io::Error::new(ErrorKind::InvalidData, e))?;
                    let ready = state.plaintext_bytes_to_read();
                    if ready > 0 {
                        let at = out.len();
                        out.resize(at + ready, 0);
                        c.reader().read_exact(&mut out[at..])?;
                    }
                    if got.is_empty() {
                        break;
                    }
                }
                if c.wants_write() {
                    self.work.notify_one();
                }
            }
            #[cfg(test)]
            Pipe::Plain => out.extend(&buf[..n]),
        }
        Ok(n)
    }

    /// The thread that reads.
    fn read_all(&self) {
        let mut buf = vec![0; 64 << 10];
        let mut held = Vec::new();
        let mut decoder = Decoder::new();
        let mut block: Option<(u32, bool, Vec<u8>)> = None;
        let error = loop {
            match self.receive(&mut buf, &mut held) {
                Ok(0) => break HttpError::new(Kind::Broken, "the server closed the connection"),
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    let mut s = self.lock();
                    if s.dead.is_some() {
                        return;
                    }
                    if s.streams.is_empty() && s.used.elapsed() > IDLE {
                        self.push(&mut s, frame(GOAWAY, 0, 0, &[0; 8]));
                        self.die(&mut s, HttpError::new(Kind::Broken, "closed after a pause"));
                        return;
                    }
                    continue;
                }
                Err(e) => break HttpError::io(&e, "The connection broke"),
            }
            let mut at = 0;
            let mut s = self.lock();
            s.heard = Instant::now();
            let mut wrong = None;
            while held.len() - at >= 9 {
                let h = &held[at..at + 9];
                let len = number(&[0, h[0], h[1], h[2]]) as usize;
                if len > MAX_FRAME {
                    wrong = Some("a frame is too long");
                    break;
                }
                if held.len() - at < 9 + len {
                    break;
                }
                let (kind, flags) = (h[3], h[4]);
                let id = number(&h[5..]) & 0x7fff_ffff;
                let body = &held[at + 9..at + 9 + len];
                if let Err(e) =
                    self.frame(&mut s, &mut decoder, &mut block, (kind, flags, id), body)
                {
                    wrong = Some(e);
                    break;
                }
                at += 9 + len;
            }
            if let Some(e) = wrong {
                self.push(&mut s, frame(GOAWAY, 0, 0, &[0, 0, 0, 0, 0, 0, 0, 1]));
                self.die(&mut s, protocol(e));
                return;
            }
            drop(s);
            held.drain(..at);
            self.news.notify_all();
        };
        self.die(&mut self.lock(), error);
    }

    fn frame(
        &self,
        s: &mut State,
        decoder: &mut Decoder,
        block: &mut Option<(u32, bool, Vec<u8>)>,
        (kind, flags, id): (u8, u8, u32),
        mut body: &[u8],
    ) -> Result<(), &'static str> {
        if block.is_some() && kind != CONTINUATION {
            return Err("headers broke off");
        }
        // Padding, and what older clients said of the order of streams.
        if matches!(kind, DATA | HEADERS) {
            if flags & PADDED != 0 {
                let (&pad, rest) = body.split_first().ok_or("a frame is too short")?;
                let len = rest
                    .len()
                    .checked_sub(pad as usize)
                    .ok_or("wrong padding")?;
                body = &rest[..len];
            }
            if kind == HEADERS && flags & PRIORITY != 0 {
                body = body.get(5..).ok_or("a frame is too short")?;
            }
        }
        match kind {
            DATA => {
                if id == 0 {
                    return Err("data without a stream");
                }
                s.unsaid += body.len();
                if s.unsaid > WHOLE_WINDOW {
                    return Err("more data than was allowed");
                }
                if s.unsaid > WHOLE_WINDOW / 4 {
                    let n = std::mem::take(&mut s.unsaid) as u32;
                    self.push(s, frame(WINDOW, 0, 0, &n.to_be_bytes()));
                }
                // Data for a stream we gave up may still be on its way.
                if let Some(st) = s.streams.get_mut(&id) {
                    if st.ended {
                        return Err("data after the end of a stream");
                    }
                    st.held += body.len();
                    if st.held + st.unsaid > STREAM_WINDOW + MAX_FRAME {
                        return Err("more data than was allowed");
                    }
                    if !body.is_empty() {
                        st.data.push_back(body.to_vec());
                    }
                    st.ended |= flags & END_STREAM != 0;
                }
            }
            HEADERS | CONTINUATION => {
                let (stream, last, mut bytes) = match (kind, block.take()) {
                    (HEADERS, None) if id != 0 => (id, flags & END_STREAM != 0, Vec::new()),
                    (CONTINUATION, Some(b)) if b.0 == id => b,
                    _ => return Err("headers out of order"),
                };
                bytes.extend(body);
                if bytes.len() > MAX_BLOCK {
                    return Err("headers are too long");
                }
                if flags & END_HEADERS == 0 {
                    // Empty pieces without end would keep us busy.
                    if kind == CONTINUATION && body.is_empty() {
                        return Err("headers without end");
                    }
                    *block = Some((stream, last, bytes));
                    return Ok(());
                }
                let (mut headers, _) = decoder
                    .decode(&bytes, MAX_HEADERS)
                    .ok_or("headers can't be read")?;
                let Some(st) = s.streams.get_mut(&stream) else {
                    return Ok(());
                };
                st.ended |= last;
                // After the data only trailers come, which nobody wants.
                if st.head.is_none() {
                    let status = headers.iter().find(|(n, _)| n == ":status");
                    let status = status.and_then(|(_, v)| v.parse().ok());
                    let status: u16 = status.ok_or("an answer without a status")?;
                    headers.retain(|(n, _)| !n.starts_with(':'));
                    if status >= 200 {
                        st.head = Some((status, headers));
                    } else if last {
                        return Err("an answer broke off");
                    }
                }
            }
            RST => {
                if let Some(st) = s.streams.get_mut(&id) {
                    let code = number(body);
                    // "No error" after a whole answer: it needs no more of
                    // what we were sending.
                    if !(st.ended || code == 0 && st.head.is_some()) {
                        st.error.get_or_insert(Fail {
                            error: protocol(&format!("the server gave up the request ({code})")),
                            again: code == REFUSED,
                        });
                    }
                    st.ended = true;
                }
            }
            SETTINGS => {
                if id != 0 || !body.len().is_multiple_of(6) {
                    return Err("broken settings");
                }
                if flags & ACK != 0 {
                    return Ok(());
                }
                for one in body.chunks_exact(6) {
                    let value = number(&one[2..]);
                    match (one[0], one[1]) {
                        (0, 1) => s.encoder.resize(value as usize),
                        (0, 3) => s.peer_streams = value as usize,
                        (0, 4) => {
                            if value > i32::MAX as u32 {
                                return Err("a window is too large");
                            }
                            let more = value as i64 - s.peer_window;
                            s.peer_window = value as i64;
                            for st in s.streams.values_mut() {
                                st.send_window += more;
                            }
                        }
                        (0, 5) => {
                            if !(16_384..=16_777_215).contains(&value) {
                                return Err("a wrong frame size");
                            }
                            s.peer_frame = value as usize;
                        }
                        _ => {}
                    }
                }
                self.push(s, frame(SETTINGS, ACK, 0, &[]));
            }
            PING => {
                if body.len() != 8 {
                    return Err("a broken ping");
                }
                if flags & ACK == 0 {
                    self.push(s, frame(PING, ACK, 0, body));
                }
            }
            GOAWAY => {
                s.closed = true;
                let last = number(body.get(..4).ok_or("a frame is too short")?) & 0x7fff_ffff;
                for (_, st) in s.streams.iter_mut().filter(|(i, _)| **i > last) {
                    st.error.get_or_insert(Fail {
                        error: protocol("the server is closing the connection"),
                        again: true,
                    });
                }
            }
            WINDOW => {
                let more = (number(body) & 0x7fff_ffff) as i64;
                let window = match s.streams.get_mut(&id) {
                    _ if id == 0 => &mut s.send_window,
                    Some(st) => &mut st.send_window,
                    None => return Ok(()),
                };
                *window += more;
                if *window > i32::MAX as i64 {
                    return Err("a window is too large");
                }
            }
            PUSH => return Err("the server sends what nobody asked for"),
            _ => {}
        }
        Ok(())
    }

    /// Wait for news of a stream until `done` says what it was, but at most
    /// `idle` from the last word on it.
    fn wait<T>(
        &self,
        idle: Duration,
        mut done: impl FnMut(&mut State) -> Option<T>,
    ) -> Result<T, Fail> {
        let mut s = self.lock();
        let until = Instant::now() + idle;
        loop {
            if let Some(v) = done(&mut s) {
                return Ok(v);
            }
            if let Some(f) = &s.dead {
                return Err(f.clone());
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                // If nothing at all came, the connection may be gone.
                if s.heard.elapsed() >= idle {
                    s.closed = true;
                }
                return Err(Fail {
                    error: HttpError::new(Kind::Timeout, "timed out"),
                    again: false,
                });
            }
            let waited = self.news.wait_timeout(s, left);
            s = waited.unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

impl Conn {
    /// Begin to speak HTTP/2 on a connection that is there.
    pub fn new(tcp: TcpStream, pipe: Pipe) -> std::io::Result<Conn> {
        tcp.set_read_timeout(Some(Duration::from_secs(15)))?;
        tcp.set_write_timeout(Some(Duration::from_secs(30)))?;
        let mut settings = Vec::new();
        for (id, value) in [
            (2u16, 0u32), // nothing pushed
            (4, STREAM_WINDOW as u32),
            (6, MAX_HEADERS as u32),
        ] {
            settings.extend(id.to_be_bytes());
            settings.extend(value.to_be_bytes());
        }
        let mut hello = PREFACE.to_vec();
        hello.extend(frame(SETTINGS, 0, 0, &settings));
        let more = (WHOLE_WINDOW as i64 - FIRST_WINDOW) as u32;
        hello.extend(frame(WINDOW, 0, 0, &more.to_be_bytes()));
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                streams: HashMap::new(),
                next: 1,
                out: VecDeque::from([hello]),
                encoder: Encoder::new(),
                send_window: FIRST_WINDOW,
                peer_window: FIRST_WINDOW,
                peer_frame: MAX_FRAME,
                peer_streams: 100,
                closed: false,
                dead: None,
                unsaid: 0,
                heard: Instant::now(),
                used: Instant::now(),
            }),
            news: Condvar::new(),
            work: Condvar::new(),
            pipe,
            tcp,
        });
        for (name, run) in [
            ("http2-read", Shared::read_all as fn(&Shared)),
            ("http2-write", Shared::write_all),
        ] {
            let s = shared.clone();
            std::thread::Builder::new()
                .name(name.into())
                .stack_size(256 << 10)
                .spawn(move || run(&s))?;
        }
        Ok(Conn(shared))
    }

    /// Whether new requests can go on it.
    pub fn usable(&self) -> bool {
        let s = self.0.lock();
        !s.closed && s.next < 0x7000_0000
    }

    /// After a long silence (the computer slept, the network changed) see
    /// whether anybody answers.
    fn alive(&self) -> bool {
        let asked = {
            let mut s = self.0.lock();
            if s.heard.elapsed() < DOUBT {
                return true;
            }
            self.0.push(&mut s, frame(PING, 0, 0, b"stillup?"));
            Instant::now()
        };
        let heard = |s: &mut State| (s.heard > asked).then_some(());
        let up = self.0.wait(Duration::from_secs(2), heard).is_ok();
        if !up {
            self.0.lock().closed = true;
        }
        up
    }

    /// Send a request and wait for the head of its answer.
    pub fn request(
        &self,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
        idle: Duration,
    ) -> Result<(u16, Headers, H2Body), Fail> {
        let gone = |f: &Option<Fail>| Fail {
            error: f
                .as_ref()
                .map_or_else(|| protocol("the connection is closed"), |f| f.error.clone()),
            again: true,
        };
        if !self.alive() {
            return Err(gone(&None));
        }
        let shared = &self.0;
        // Servers allow only so many at once.
        let id = shared.wait(idle, |s| {
            if s.closed {
                return Some(Err(gone(&s.dead)));
            }
            if s.streams.len() >= s.peer_streams.max(1) {
                return None;
            }
            let id = s.next;
            s.next += 2;
            s.used = Instant::now();
            let stream = Stream {
                send_window: s.peer_window,
                ..Stream::default()
            };
            s.streams.insert(id, stream);
            // The two sides' tables must go through the same steps: blocks
            // are sent in the order they are made.
            let block = s.encoder.encode(headers);
            let end = if body.is_none_or(<[u8]>::is_empty) {
                END_STREAM
            } else {
                0
            };
            let mut parts = block.chunks(s.peer_frame).peekable();
            let mut kind = HEADERS;
            while let Some(p) = parts.next() {
                let last = if parts.peek().is_none() {
                    END_HEADERS
                } else {
                    0
                };
                let first = if kind == HEADERS { end } else { 0 };
                shared.push(s, frame(kind, last | first, id, p));
                kind = CONTINUATION;
            }
            Some(Ok(id))
        })??;
        let stream = H2Body {
            shared: shared.clone(),
            id,
            now: Vec::new(),
            at: 0,
            idle,
        };
        let mut left = body.unwrap_or(&[]);
        while !left.is_empty() {
            let sent = shared.wait(idle, |s| {
                let most = s.send_window.min(s.peer_frame as i64);
                let st = s.streams.get_mut(&id)?;
                if let Some(f) = &st.error {
                    return Some(Err(f.clone()));
                }
                // The answer is there already: the rest isn't wanted.
                if st.ended {
                    return Some(Ok(left.len()));
                }
                let n = most.min(st.send_window).min(left.len() as i64);
                if n <= 0 {
                    return None;
                }
                st.send_window -= n;
                s.send_window -= n;
                let n = n as usize;
                let end = if n == left.len() { END_STREAM } else { 0 };
                shared.push(s, frame(DATA, end, id, &left[..n]));
                Some(Ok(n))
            })??;
            left = &left[sent..];
        }
        let (status, headers) = shared.wait(idle, |s| {
            let st = s.streams.get_mut(&id)?;
            match (st.head.take(), &st.error) {
                (Some(h), _) => {
                    // So that later headers count as trailers.
                    st.head = Some((h.0, Vec::new()));
                    Some(Ok(h))
                }
                (None, Some(f)) => Some(Err(f.clone())),
                (None, None) if st.ended => Some(Err(Fail {
                    error: protocol("no answer"),
                    again: false,
                })),
                _ => None,
            }
        })??;
        Ok((status, headers, stream))
    }
}

impl Drop for Conn {
    /// Streams that are still read go on; then the connection closes.
    fn drop(&mut self) {
        let mut s = self.0.lock();
        s.closed = true;
        if s.streams.is_empty() {
            self.0
                .die(&mut s, HttpError::new(Kind::Broken, "no longer needed"));
        }
    }
}

/// The body of an answer, as it arrives.
pub struct H2Body {
    shared: Arc<Shared>,
    id: u32,
    now: Vec<u8>,
    at: usize,
    idle: Duration,
}

impl Read for H2Body {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.at == self.now.len() {
            let (id, shared) = (self.id, &self.shared);
            let got = shared.wait(self.idle, |s| {
                let st = s.streams.get_mut(&id)?;
                if let Some(d) = st.data.pop_front() {
                    st.held -= d.len();
                    st.unsaid += d.len();
                    if st.unsaid > STREAM_WINDOW / 4 && !st.ended {
                        let n = std::mem::take(&mut st.unsaid) as u32;
                        shared.push(s, frame(WINDOW, 0, id, &n.to_be_bytes()));
                    }
                    return Some(Ok(d));
                }
                match &st.error {
                    Some(f) => Some(Err(f.clone())),
                    None => st.ended.then(|| Ok(Vec::new())),
                }
            });
            self.now = match got {
                Ok(Ok(d)) => d,
                Ok(Err(f)) | Err(f) => return Err(f.error.into_io()),
            };
            self.at = 0;
        }
        let n = buf.len().min(self.now.len() - self.at);
        buf[..n].copy_from_slice(&self.now[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

impl Drop for H2Body {
    fn drop(&mut self) {
        let mut s = self.shared.lock();
        let gone = s.streams.remove(&self.id);
        if gone.is_some_and(|st| !st.ended) && s.dead.is_none() {
            self.shared
                .push(&mut s, frame(RST, 0, self.id, &CANCEL.to_be_bytes()));
        }
        s.used = Instant::now();
        if s.closed && s.streams.is_empty() {
            self.shared
                .die(&mut s, HttpError::new(Kind::Broken, "no longer needed"));
        }
        drop(s);
        // Somebody may wait for a free place.
        self.shared.news.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// The other end: reads frames, and sends what a test wants.
    struct Peer {
        tcp: TcpStream,
        decoder: Decoder,
        encoder: Encoder,
    }

    impl Peer {
        fn pair() -> (Conn, Peer) {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
            let conn = Conn::new(c, Pipe::Plain).unwrap();
            let (mut tcp, _) = l.accept().unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut hello = [0; 24];
            tcp.read_exact(&mut hello).unwrap();
            assert_eq!(hello, PREFACE);
            let mut p = Peer {
                tcp,
                decoder: Decoder::new(),
                encoder: Encoder::new(),
            };
            assert_eq!(p.next().0, SETTINGS);
            assert_eq!(p.next().0, WINDOW);
            (conn, p)
        }
        fn next(&mut self) -> (u8, u8, u32, Vec<u8>) {
            let mut h = [0; 9];
            self.tcp.read_exact(&mut h).unwrap();
            let mut body = vec![0; number(&[0, h[0], h[1], h[2]]) as usize];
            self.tcp.read_exact(&mut body).unwrap();
            (h[3], h[4], number(&h[5..]), body)
        }
        fn until(&mut self, kind: u8) -> (u8, u32, Vec<u8>) {
            loop {
                let (k, flags, id, body) = self.next();
                if k == kind {
                    return (flags, id, body);
                }
            }
        }
        fn send(&mut self, kind: u8, flags: u8, id: u32, body: &[u8]) {
            self.tcp.write_all(&frame(kind, flags, id, body)).unwrap();
        }
        fn answer(&mut self, id: u32, status: &str, flags: u8) {
            let b = self.encoder.encode(&[(":status", status), ("x-id", "1")]);
            self.send(HEADERS, END_HEADERS | flags, id, &b);
        }
    }

    const GET: &[(&str, &str)] = &[
        (":method", "GET"),
        (":scheme", "https"),
        (":authority", "a.test"),
        (":path", "/"),
    ];
    const LONG: Duration = Duration::from_secs(5);

    #[test]
    fn answers_come_in_any_order_on_one_connection() {
        let (c, mut p) = Peer::pair();
        let c = &c;
        std::thread::scope(|s| {
            let ask = || {
                let (status, _, mut body) = c.request(GET, None, LONG).unwrap();
                let mut t = String::new();
                body.read_to_string(&mut t).unwrap();
                (status, t)
            };
            let (a, b) = (s.spawn(ask), s.spawn(ask));
            let (one, two) = (p.until(HEADERS), p.until(HEADERS));
            assert_eq!(one.0, END_STREAM | END_HEADERS);
            let (h, _) = p.decoder.decode(&one.2, 9999).unwrap();
            assert_eq!(h[2], (":authority".into(), "a.test".into()));
            assert_eq!((one.1, two.1), (1, 3));
            p.answer(3, "200", 0);
            p.answer(1, "103", 0);
            p.answer(1, "404", 0);
            // In pieces and with padding, one within the other.
            p.send(DATA, 0, 1, b"no");
            p.send(DATA, PADDED | END_STREAM, 3, b"\x02yes..");
            p.send(DATA, END_STREAM, 1, b"ne");
            let mut got = [a.join().unwrap(), b.join().unwrap()];
            got.sort();
            assert_eq!(got, [(200, "yes".into()), (404, "none".into())]);
        });
    }

    #[test]
    fn what_is_sent_stays_within_the_window() {
        let (c, mut p) = Peer::pair();
        let body = vec![7u8; 100_000];
        std::thread::scope(|s| {
            let t = s.spawn(|| c.request(GET, Some(&body), LONG).unwrap().0);
            let mut got = 0;
            while got < 65_535 {
                got += p.until(DATA).2.len();
            }
            assert_eq!(got, 65_535);
            p.send(WINDOW, 0, 0, &100_000u32.to_be_bytes());
            p.send(WINDOW, 0, 1, &100_000u32.to_be_bytes());
            loop {
                let (flags, _, b) = p.until(DATA);
                got += b.len();
                if flags & END_STREAM != 0 {
                    break;
                }
            }
            assert_eq!(got, 100_000);
            p.answer(1, "204", END_STREAM);
            assert_eq!(t.join().unwrap(), 204);
        });
    }

    #[test]
    fn refused_requests_can_go_elsewhere_and_broken_ones_cant() {
        let (c, mut p) = Peer::pair();
        let c = &c;
        std::thread::scope(|s| {
            let ask = || c.request(GET, None, LONG).err().unwrap().again;
            let t = s.spawn(ask);
            p.until(HEADERS);
            p.send(RST, 0, 1, &REFUSED.to_be_bytes());
            assert!(t.join().unwrap());
            let t = s.spawn(ask);
            p.until(HEADERS);
            p.send(RST, 0, 3, &2u32.to_be_bytes());
            assert!(!t.join().unwrap());
            // The server goes: what it hasn't looked at can be sent again.
            let t = s.spawn(ask);
            p.until(HEADERS);
            p.send(GOAWAY, 0, 0, &[0, 0, 0, 3, 0, 0, 0, 0]);
            assert!(t.join().unwrap());
            assert!(!c.usable());
        });
    }

    #[test]
    fn a_body_nobody_reads_is_given_up() {
        let (c, mut p) = Peer::pair();
        std::thread::scope(|s| {
            let t = s.spawn(|| drop(c.request(GET, None, LONG).unwrap()));
            p.until(HEADERS);
            p.answer(1, "200", 0);
            t.join().unwrap();
            assert_eq!(p.until(RST).2, CANCEL.to_be_bytes());
            // What was on its way doesn't disturb the connection.
            p.send(DATA, 0, 1, b"late");
            assert!(c.usable());
        });
    }

    #[test]
    fn nonsense_ends_the_connection() {
        for (kind, flags, id, body) in [
            (HEADERS, END_HEADERS, 1, &b"\xff\xff\xff\xff\xff\xff"[..]),
            (CONTINUATION, END_HEADERS, 1, b""),
            (PUSH, 0, 1, b"\0\0\0\x02"),
            (SETTINGS, 0, 0, b"\0\x04\xff\xff\xff\xff"),
            (DATA, PADDED, 1, b"\x09a"),
            (DATA, 0, 0, b"a"),
            (WINDOW, 0, 0, b"\x7f\xff\xff\xff"),
        ] {
            let (c, mut p) = Peer::pair();
            std::thread::scope(|s| {
                let t = s.spawn(|| c.request(GET, None, LONG).err().unwrap());
                p.until(HEADERS);
                p.send(kind, flags, id, body);
                let e = t.join().unwrap();
                assert!(e.error.text.contains("HTTP/2"), "{kind}: {e:?}");
                assert_eq!(p.until(GOAWAY).1, 0);
            });
        }
    }

    #[test]
    fn silence_is_a_timeout() {
        let (c, _p) = Peer::pair();
        let e = c.request(GET, None, Duration::from_millis(80));
        assert_eq!(e.err().unwrap().error.kind, Kind::Timeout);
        assert!(!c.usable());
    }
}
