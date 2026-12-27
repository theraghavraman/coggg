//! The thread of one connection: its sockets, its helpers, and `str0m` in
//! the middle, which is told what comes and says what to send.

use super::relay::{framed, Found, Relay};
use super::{state, CallNews, CallOrder, Helper, Tell, MOST_MESSAGE, MOST_SENT};
use crate::wire::Bytes;
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::config::{CryptoProvider, DtlsCert, Fingerprint};
use str0m::format::{Codec, CodecConfig, FormatParams};
use str0m::media::{Frequency, MediaKind, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::rtp::{Extension, ExtensionMap, ExtensionValues, RtpWrite, Ssrc};
use str0m::stats::PeerStats;
use str0m::{Candidate, CandidateKind, Event as Said, IceConnectionState, IceCreds, Input, Output};
use str0m::{Rtc, RtcConfig};

/// Packets that wait to be read by this thread; more are thrown away, as
/// the network does.
const WAITING: usize = 4096;
/// Ways to the other side that are tried.
const WAYS: usize = 200;
/// Bytes of messages that wait to be sent.
const UNSENT: usize = 64 << 20;
/// How long a page waits for the last way to be reached.
const LOOKING: Duration = Duration::from_secs(5);
/// How long without the other side until it is given up.
const PATIENCE: Duration = Duration::from_secs(20);

pub enum Event {
    Order(CallOrder),
    End,
    /// A packet on the socket with this address.
    Packet(SocketAddr, SocketAddr, Vec<u8>),
    /// The addresses of a helper.
    Helper(usize, Vec<SocketAddr>),
    /// A connection to a relay.
    Wire(usize, SocketAddr, Option<Arc<Wire>>),
    /// A message from a relay, over its connection; none: it ended.
    Told(usize, Option<Vec<u8>>),
    /// The address behind a made-up name.
    Named(String, Option<IpAddr>),
}

/// A connection to a relay over TCP, with TLS or without.
pub struct Wire {
    tcp: TcpStream,
    tls: Option<Mutex<rustls::ClientConnection>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Wire {
    fn open(at: SocketAddr, name: Option<&str>) -> std::io::Result<Wire> {
        let tcp = TcpStream::connect_timeout(&at, Duration::from_secs(8))?;
        tcp.set_nodelay(true)?;
        tcp.set_write_timeout(Some(Duration::from_secs(8)))?;
        let mut tls = None;
        if let Some(n) = name {
            tcp.set_read_timeout(Some(Duration::from_secs(8)))?;
            let config = crate::http::tls(false).map_err(std::io::Error::other)?;
            let n = rustls::pki_types::ServerName::try_from(n.to_string());
            let n = n.map_err(std::io::Error::other)?;
            let c = rustls::ClientConnection::new(config, n);
            let mut c = c.map_err(std::io::Error::other)?;
            while c.is_handshaking() {
                c.complete_io(&mut &tcp)?;
            }
            tls = Some(Mutex::new(c));
        }
        tcp.set_read_timeout(None)?;
        Ok(Wire { tcp, tls })
    }

    fn send(&self, bytes: &[u8]) -> std::io::Result<()> {
        let mut tcp = &self.tcp;
        let Some(tls) = &self.tls else {
            return tcp.write_all(bytes);
        };
        let mut c = lock(tls);
        c.writer().write_all(bytes)?;
        while c.wants_write() {
            c.write_tls(&mut tcp)?;
        }
        Ok(())
    }

    /// Read until it ends. The connection isn't held while it waits.
    fn listen(&self, on: &mut dyn FnMut(&[u8]) -> bool) {
        let mut buf = vec![0; 16 << 10];
        let mut plain = Vec::new();
        loop {
            let n = match (&self.tcp).read(&mut buf) {
                Ok(0) | Err(_) => return,
                Ok(n) => n,
            };
            let Some(tls) = &self.tls else {
                if !on(&buf[..n]) {
                    return;
                }
                continue;
            };
            let mut left = &buf[..n];
            plain.clear();
            let mut c = lock(tls);
            while !left.is_empty() {
                if !matches!(c.read_tls(&mut left), Ok(1..)) {
                    return;
                }
                let Ok(s) = c.process_new_packets() else {
                    return;
                };
                let at = plain.len();
                plain.resize(at + s.plaintext_bytes_to_read(), 0);
                if c.reader().read_exact(&mut plain[at..]).is_err() {
                    return;
                }
            }
            drop(c);
            if !on(&plain) {
                return;
            }
        }
    }
}

/// A helper's `url`, taken apart.
#[derive(Debug, PartialEq)]
struct Place {
    host: String,
    port: u16,
    turn: bool,
    tls: bool,
    tcp: bool,
}

/// `stun:host:port`, `turns:host?transport=tcp` and so on (RFC 7064, 7065).
fn place(url: &str) -> Option<Place> {
    let (scheme, rest) = url.split_once(':')?;
    let (turn, tls) = match &*scheme.to_ascii_lowercase() {
        "stun" => (false, false),
        "stuns" => (false, true),
        "turn" => (true, false),
        "turns" => (true, true),
        _ => return None,
    };
    let (at, more) = rest.split_once('?').unwrap_or((rest, ""));
    let tcp = tls || more.eq_ignore_ascii_case("transport=tcp");
    let own = if tls { 5349 } else { 3478 };
    let (host, port) = match at.rfind(':') {
        Some(i) if !at.ends_with(']') && (at.starts_with('[') || at.find(':') == Some(i)) => {
            (&at[..i], at[i + 1..].parse().ok()?)
        }
        _ => (at, own),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    (!host.is_empty() && port != 0).then(|| Place {
        host: host.into(),
        port,
        turn,
        tls,
        tcp,
    })
}

/// How a relay is reached.
enum Over {
    Udp(SocketAddr),
    Tcp(Arc<Wire>, Vec<u8>),
}

struct Help {
    /// Which of the page's servers it is.
    of: usize,
    over: Over,
    relay: Relay,
    /// Whether the page still waits for what it finds.
    waits: bool,
}

struct Voice {
    from: Ssrc,
    number: u64,
    to: Vec<Ssrc>,
}

struct Line {
    tell: Tell,
    back: Sender<Event>,
    crypto: Arc<CryptoProvider>,
    helpers: Vec<Helper>,
    shy: bool,
    relay_only: bool,
    proxied: bool,
    inside: bool,
    names: IceCreds,
    /// New ones, for when both sides begin to look for a way again.
    next: Option<IceCreds>,
    cert: Option<DtlsCert>,
    sockets: Vec<(SocketAddr, UdpSocket)>,
    help: Vec<Help>,
    /// What is still looked for: helpers' addresses and connections.
    asked: usize,
    looking: Option<Instant>,
    own: Vec<Candidate>,
    /// The names of this computer's addresses, as the page has them.
    masks: HashMap<IpAddr, String>,
    /// Ways to the other side, and those that came by a name only.
    theirs: Vec<Candidate>,
    named: Vec<SocketAddr>,
    lookups: usize,
    rtc: Option<Rtc>,
    voices: HashMap<Mid, Voice>,
    kinds: Vec<u8>,
    messages: bool,
    first: bool,
    channels: Vec<(u32, ChannelId)>,
    later: Vec<CallOrder>,
    next_channel: u32,
    unsent: HashMap<u32, VecDeque<(bool, Vec<u8>)>>,
    unsent_bytes: usize,
    /// Channels to close once everything is sent.
    closing: Vec<u32>,
    state: u8,
    /// Since when there is no way.
    since: Option<Instant>,
    ready: bool,
    stats: Option<PeerStats>,
    counts: [u64; 4],
    over: Arc<AtomicBool>,
    waiting: Arc<AtomicUsize>,
}

/// Names of this computer's addresses that pages were told, so that two
/// pages here find each other.
fn masks() -> &'static Mutex<HashMap<String, IpAddr>> {
    static ALL: OnceLock<Mutex<HashMap<String, IpAddr>>> = OnceLock::new();
    ALL.get_or_init(Mutex::default)
}

fn random(n: usize) -> Vec<u8> {
    use ring::rand::SecureRandom;
    let mut b = vec![0; n];
    // Without random numbers nothing works; the names would be all A.
    let _ = ring::rand::SystemRandom::new().fill(&mut b);
    b
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// `n` letters nobody can guess.
fn letters(n: usize) -> String {
    const ALL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let r = random(n);
    r.iter().map(|b| ALL[*b as usize % 64] as char).collect()
}

fn new_names() -> IceCreds {
    IceCreds {
        ufrag: letters(4),
        pass: letters(24),
    }
}

/// The addresses this computer uses towards the internet: a socket is told
/// where to send, which sends nothing, and asked where it is.
fn own_addresses() -> Vec<IpAddr> {
    let mut all = Vec::new();
    for (own, there) in [
        ("0.0.0.0:0", "8.8.8.8:9"),
        ("[::]:0", "[2001:4860:4860::8888]:9"),
    ] {
        let a = UdpSocket::bind(own).and_then(|s| {
            s.connect(there)?;
            s.local_addr()
        });
        if let Ok(a) = a {
            if !a.ip().is_unspecified() && !a.ip().is_loopback() {
                all.push(a.ip());
            }
        }
    }
    if all.is_empty() {
        // Without a network two pages here can still talk.
        all.push([127, 0, 0, 1].into());
    }
    all
}

/// Ask the local network for the address behind a made-up name, as pages
/// have them instead of addresses (mDNS, RFC 6762).
fn look_up(name: &str) -> Option<IpAddr> {
    if let Some(a) = lock(masks()).get(name) {
        return Some(*a);
    }
    let mut q = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for part in name.split('.') {
        q.push(u8::try_from(part.len()).ok().filter(|n| *n < 64)?);
        q.extend(part.as_bytes());
    }
    // An IPv4 address, answered to this socket alone.
    q.extend([0, 0, 1, 0x80, 1]);
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.set_read_timeout(Some(Duration::from_millis(700))).ok()?;
    let mut buf = [0; 1500];
    for _ in 0..3 {
        s.send_to(&q, "224.0.0.251:5353").ok()?;
        let until = Instant::now() + Duration::from_millis(700);
        while Instant::now() < until {
            let Ok((n, _)) = s.recv_from(&mut buf) else {
                break;
            };
            if let Some(a) = answer_in(&buf[..n], &q[12..q.len() - 4]) {
                return Some(a);
            }
        }
    }
    let all = crate::net::resolve(&format!("{name}:9")).ok()?;
    all.first().map(SocketAddr::ip)
}

/// The IPv4 address of `name` (as it is written in questions) in an answer.
fn answer_in(b: &[u8], name: &[u8]) -> Option<IpAddr> {
    let two = |i: usize| Some(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize);
    // Past a name, and whether it is the one: written out, or by pointing to
    // where it is.
    let skip = |mut i: usize| -> Option<(usize, bool)> {
        let (mut at, mut end, mut jumps, mut seen) = (i, None, 0, Vec::new());
        loop {
            let n = *b.get(at)?;
            if n >= 0xc0 {
                end = end.or(Some(at + 2));
                at = two(at)? & 0x3fff;
                jumps += 1;
                if jumps > 8 {
                    return None;
                }
                continue;
            }
            let part = b.get(at..at + 1 + n as usize)?;
            seen.extend(part.iter().map(u8::to_ascii_lowercase));
            at += part.len();
            if n == 0 || seen.len() > 256 {
                break;
            }
        }
        i = end.unwrap_or(at);
        Some((i, seen == name.to_ascii_lowercase()))
    };
    let mut i = 12;
    for _ in 0..two(4)? {
        i = skip(i)?.0 + 4;
    }
    for _ in 0..two(6)? + two(8)? + two(10)? {
        let (at, its) = skip(i)?;
        let (kind, long) = (two(at)?, two(at + 8)?);
        let data = b.get(at + 10..at + 10 + long)?;
        if let (true, 1, [a, b, c, d]) = (its, kind, data) {
            return Some([*a, *b, *c, *d].into());
        }
        i = at + 10 + long;
    }
    None
}

/// Do what `rx` asks, until its other end is gone or says so.
pub fn run(rx: Receiver<Event>, back: Sender<Event>, tell: Tell) {
    let told = tell.clone();
    // A mistake here or in `str0m` ends this call and nothing else.
    let work = std::panic::AssertUnwindSafe(move || Line::new(back, tell).work(&rx));
    match std::panic::catch_unwind(work) {
        Ok(Ok(())) => {}
        Ok(Err(why)) => told(CallNews::Failed { why }),
        Err(_) => told(CallNews::Failed {
            why: "a mistake in CoGgg".into(),
        }),
    }
}

impl Line {
    fn new(back: Sender<Event>, tell: Tell) -> Line {
        Line {
            tell,
            back,
            crypto: Arc::new(str0m::crypto::from_feature_flags()),
            helpers: Vec::new(),
            shy: true,
            relay_only: false,
            proxied: false,
            inside: false,
            names: new_names(),
            next: None,
            cert: None,
            sockets: Vec::new(),
            help: Vec::new(),
            asked: 0,
            looking: None,
            own: Vec::new(),
            masks: HashMap::new(),
            theirs: Vec::new(),
            named: Vec::new(),
            lookups: 0,
            rtc: None,
            voices: HashMap::new(),
            kinds: Vec::new(),
            messages: false,
            first: false,
            channels: Vec::new(),
            later: Vec::new(),
            next_channel: 1 << 31,
            unsent: HashMap::new(),
            unsent_bytes: 0,
            closing: Vec::new(),
            state: state::NEW,
            since: None,
            ready: false,
            stats: None,
            counts: [0; 4],
            over: Arc::default(),
            waiting: Arc::default(),
        }
    }

    fn say(&self, n: CallNews) {
        (self.tell)(n);
    }

    fn work(mut self, rx: &Receiver<Event>) -> Result<(), String> {
        let result = self.turn(rx);
        self.end();
        result
    }

    fn turn(&mut self, rx: &Receiver<Event>) -> Result<(), String> {
        let mut wake = Instant::now();
        loop {
            let wait = wake.saturating_duration_since(Instant::now());
            let mut event = match rx.recv_timeout(wait) {
                Ok(Event::End) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Ok(e) => Some(e),
                Err(RecvTimeoutError::Timeout) => None,
            };
            // What has come meanwhile is done in one go.
            for _ in 0..64 {
                match event {
                    Some(Event::End) => return Ok(()),
                    Some(e) => self.event(e)?,
                    None => break,
                }
                event = rx.try_recv().ok();
            }
            if let Some(e) = event {
                if let Event::End = e {
                    return Ok(());
                }
                self.event(e)?;
            }
            wake = self.drive()?;
        }
    }

    fn event(&mut self, e: Event) -> Result<(), String> {
        let now = Instant::now();
        match e {
            Event::End => {}
            Event::Order(o) => self.order(o, now)?,
            Event::Packet(at, from, bytes) => {
                self.waiting.fetch_sub(1, Ordering::Relaxed);
                let mut its = false;
                for i in 0..self.help.len() {
                    let h = &mut self.help[i];
                    if !matches!(h.over, Over::Udp(a) if a == at) || h.relay.server != from {
                        continue;
                    }
                    its = true;
                    if let Some(f) = h.relay.heard(&bytes, now) {
                        self.found(i, f, now)?;
                        break;
                    }
                }
                if !its {
                    self.receive(at, from, &bytes, now)?;
                }
                self.flush();
            }
            Event::Helper(of, all) => {
                self.asked -= 1;
                self.helper(of, &all, now);
            }
            Event::Wire(of, server, wire) => {
                self.asked -= 1;
                if let Some(w) = wire {
                    let h = &self.helpers[of];
                    let account = Some((h.user.clone(), h.word.clone()));
                    let turn = place(&h.url).is_some_and(|p| p.turn);
                    let relay =
                        Relay::new(self.crypto.clone(), server, account.filter(|_| turn), now);
                    self.help.push(Help {
                        of,
                        over: Over::Tcp(w.clone(), Vec::new()),
                        relay,
                        waits: true,
                    });
                    let back = self.back.clone();
                    let listen = move || {
                        w.listen(&mut |b| back.send(Event::Told(of, Some(b.to_vec()))).is_ok());
                        let _ = back.send(Event::Told(of, None));
                    };
                    let t = std::thread::Builder::new().name("relay".into());
                    let _ = t.spawn(listen);
                }
                self.flush();
            }
            Event::Told(of, bytes) => self.told(of, bytes, now)?,
            Event::Named(way, ip) => {
                self.lookups -= 1;
                if let Some(ip) = ip {
                    let mut parts: Vec<&str> = way.split_whitespace().collect();
                    let ip = ip.to_string();
                    if parts.len() > 5 {
                        parts[4] = &ip;
                        if let Ok(c) = Candidate::from_sdp_string(&parts.join(" ")) {
                            self.named.push(c.addr());
                            self.theirs(c);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn told(&mut self, of: usize, bytes: Option<Vec<u8>>, now: Instant) -> Result<(), String> {
        let its = |h: &Help| h.of == of && matches!(h.over, Over::Tcp(..));
        let Some(i) = self.help.iter().position(its) else {
            return Ok(());
        };
        let Some(bytes) = bytes else {
            self.found(i, Found::Nothing("the relay hung up".into()), now)?;
            let h = self.help.remove(i);
            // What goes by way of it is lost; `str0m` finds that out itself.
            drop(h);
            return Ok(());
        };
        if let Over::Tcp(_, rest) = &mut self.help[i].over {
            rest.extend(bytes);
        }
        while let Some(h) = self.help.get_mut(i) {
            let Over::Tcp(_, rest) = &mut h.over else {
                break;
            };
            let Some(n) = framed(rest) else {
                break;
            };
            let one: Vec<u8> = rest.drain(..n).collect();
            if let Some(f) = h.relay.heard(&one, now) {
                self.found(i, f, now)?;
            }
        }
        self.flush();
        Ok(())
    }

    // ------------------------------------------------- ways to be reached

    fn look(&mut self, now: Instant) {
        self.looking = Some(now);
        if !self.proxied {
            for ip in own_addresses() {
                if self.sockets.iter().any(|s| s.0.ip() == ip) {
                    continue;
                }
                if let Some(at) = self.socket(ip) {
                    if self.relay_only {
                        continue;
                    }
                    if let Ok(c) = Candidate::host(at, "udp") {
                        // Whoever answers is connected before they look.
                        if let Some(r) = &mut self.rtc {
                            r.add_local_candidate(c.clone());
                        }
                        self.own.push(c);
                    }
                }
            }
        }
        for c in self.own.clone() {
            self.announce(&c, "");
        }
        if !self.help.is_empty() || self.asked > 0 {
            // Another look, with the same helpers.
            return;
        }
        for of in 0..self.helpers.len().min(16) {
            let Some(p) = place(&self.helpers[of].url) else {
                continue;
            };
            // Without TURN there is nothing to be had over TCP, and with a
            // proxy nothing that isn't.
            if (p.tcp && !p.turn) || (self.proxied && !p.tcp) || (self.relay_only && !p.turn) {
                continue;
            }
            self.asked += 1;
            let (back, inside, proxied) = (self.back.clone(), self.inside, self.proxied);
            let find = move || {
                let name = format!("{}:{}", p.host, p.port);
                let mut all = match p.host.parse::<IpAddr>() {
                    Ok(ip) => vec![SocketAddr::new(ip, p.port)],
                    Err(_) if proxied => Vec::new(),
                    Err(_) => crate::net::resolve(&name).unwrap_or_default(),
                };
                // A page of the internet doesn't get to know this way what is
                // on the user's own network.
                all.retain(|a| inside || !crate::scriptnet::is_private_ip(a.ip()));
                let _ = back.send(Event::Helper(of, all));
            };
            let t = std::thread::Builder::new().name("helper".into());
            if t.spawn(find).is_err() {
                self.asked -= 1;
            }
        }
    }

    /// A socket at one of this computer's addresses.
    fn socket(&mut self, ip: IpAddr) -> Option<SocketAddr> {
        let s = UdpSocket::bind((ip, 0)).ok()?;
        let at = s.local_addr().ok()?;
        let ear = s.try_clone().ok()?;
        ear.set_read_timeout(Some(Duration::from_millis(500)))
            .ok()?;
        let (back, over, waiting) = (self.back.clone(), self.over.clone(), self.waiting.clone());
        let listen = move || {
            let mut buf = vec![0; 2048];
            while !over.load(Ordering::Relaxed) {
                // Errors tell of packets that didn't arrive, or that nothing
                // came for a while.
                let (n, from) = match ear.recv_from(&mut buf) {
                    Ok(x) => x,
                    Err(e) => {
                        use std::io::ErrorKind::{TimedOut, WouldBlock};
                        if !matches!(e.kind(), WouldBlock | TimedOut) {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        continue;
                    }
                };
                if waiting.fetch_add(1, Ordering::Relaxed) >= WAITING {
                    waiting.fetch_sub(1, Ordering::Relaxed);
                } else if back
                    .send(Event::Packet(at, from, buf[..n].to_vec()))
                    .is_err()
                {
                    return;
                }
            }
        };
        let t = std::thread::Builder::new().name("socket".into());
        t.spawn(listen).ok()?;
        self.sockets.push((at, s));
        Some(at)
    }

    /// A helper's addresses are known.
    fn helper(&mut self, of: usize, all: &[SocketAddr], now: Instant) {
        let h = self.helpers[of].clone();
        let Some(p) = place(&h.url) else {
            return;
        };
        let v4 = all.iter().find(|a| a.is_ipv4());
        let v6 = all.iter().find(|a| a.is_ipv6());
        if p.tcp {
            let (at, name) = (v4.or(v6).copied(), p.host.clone());
            let back = self.back.clone();
            let Some(at) = at else {
                return;
            };
            self.asked += 1;
            let dial = move || {
                let w = Wire::open(at, p.tls.then_some(&*name)).ok();
                let _ = back.send(Event::Wire(of, at, w.map(Arc::new)));
            };
            let t = std::thread::Builder::new().name("relay".into());
            if t.spawn(dial).is_err() {
                self.asked -= 1;
            }
            return;
        }
        for server in [v4, v6].into_iter().flatten() {
            let its = |s: &&(SocketAddr, UdpSocket)| s.0.is_ipv4() == server.is_ipv4();
            let Some(at) = self.sockets.iter().find(its).map(|s| s.0) else {
                continue;
            };
            let account = p.turn.then(|| (h.user.clone(), h.word.clone()));
            self.help.push(Help {
                of,
                over: Over::Udp(at),
                relay: Relay::new(self.crypto.clone(), *server, account, now),
                waits: true,
            });
        }
        self.flush();
    }

    /// Something came of a helper.
    fn found(&mut self, i: usize, f: Found, now: Instant) -> Result<(), String> {
        let h = &mut self.help[i];
        let url = self.helpers[h.of].url.clone();
        match f {
            Found::Mapped(a) => {
                h.waits = false;
                let Over::Udp(at) = h.over else {
                    return Ok(());
                };
                let new = |c: &Candidate| c.addr() == a;
                if self.relay_only || self.own.iter().any(new) {
                    return Ok(());
                }
                if let Ok(c) = Candidate::server_reflexive(a, at, "udp") {
                    self.way(c, &url);
                }
            }
            Found::Relay(a) => {
                h.waits = false;
                let at = match &h.over {
                    Over::Udp(at) => *at,
                    Over::Tcp(w, _) => w.tcp.local_addr().unwrap_or(a),
                };
                if let Ok(c) = Candidate::relayed(a, at, "udp") {
                    self.way(c, &url);
                }
            }
            Found::Packet(from, bytes) => {
                if let Some(at) = h.relay.address {
                    self.receive(at, from, &bytes, now)?;
                }
            }
            Found::Nothing(_) => h.waits = false,
        }
        Ok(())
    }

    /// Another way to be reached.
    fn way(&mut self, c: Candidate, url: &str) {
        self.announce(&c, url);
        if let Some(r) = &mut self.rtc {
            r.add_local_candidate(c.clone());
        }
        self.own.push(c);
    }

    fn announce(&mut self, c: &Candidate, url: &str) {
        let mut c = c.clone();
        let names = self.next.as_ref().unwrap_or(&self.names);
        c.set_ufrag(&names.ufrag);
        let mut way = c.to_sdp_string();
        if self.shy && c.kind() == CandidateKind::Host {
            let ip = c.addr().ip();
            let mask = self.masks.entry(ip).or_insert_with(|| {
                let h = hex(&random(16));
                let at = |a: usize, b: usize| &h[a..b];
                let name = format!(
                    "{}-{}-4{}-a{}-{}.local",
                    at(0, 8),
                    at(8, 12),
                    at(13, 16),
                    at(17, 20),
                    at(20, 32)
                );
                lock(masks()).insert(name.clone(), ip);
                name
            });
            let mut parts: Vec<&str> = way.split(' ').collect();
            parts[4] = mask;
            way = parts.join(" ");
        }
        self.say(CallNews::Way {
            way,
            url: url.into(),
        });
    }

    /// Send what the helpers have for their servers.
    fn flush(&mut self) {
        for h in &mut self.help {
            for b in std::mem::take(&mut h.relay.out) {
                match &h.over {
                    Over::Udp(at) => {
                        if let Some(s) = self.sockets.iter().find(|s| s.0 == *at) {
                            let _ = s.1.send_to(&b, h.relay.server);
                        }
                    }
                    Over::Tcp(w, _) => {
                        let _ = w.send(&b);
                    }
                }
            }
        }
    }

    // ---------------------------------------------------- the connection

    fn receive(
        &mut self,
        at: SocketAddr,
        from: SocketAddr,
        bytes: &[u8],
        now: Instant,
    ) -> Result<(), String> {
        let Some(rtc) = &mut self.rtc else {
            return Ok(());
        };
        if !rtc.is_alive() {
            return Ok(());
        }
        let Ok(r) = Receive::new(Protocol::Udp, from, at, bytes) else {
            return Ok(());
        };
        // Voices that say neither here nor in their packets whose they are
        // can only be of the one there is.
        if let ([0x80..=0xbf, kind, _, _, _, _, _, _, a, b, c, d, ..], 1) =
            (bytes, self.voices.len())
        {
            if self.kinds.contains(&(kind & 0x7f)) {
                let ssrc: Ssrc = u32::from_be_bytes([*a, *b, *c, *d]).into();
                for (mid, v) in &mut self.voices {
                    if !v.to.contains(&ssrc) && v.to.len() < 32 {
                        v.to.push(ssrc);
                        rtc.direct_api().expect_stream_rx(ssrc, None, *mid, None);
                    }
                }
            }
        }
        // One bad packet is no reason to end it.
        let _ = rtc.handle_input(Input::Receive(now, r));
        self.poll()
    }

    fn theirs(&mut self, c: Candidate) {
        if self.theirs.len() >= WAYS {
            return;
        }
        if let Some(r) = &mut self.rtc {
            r.add_remote_candidate(c.clone());
        }
        self.theirs.push(c);
    }

    fn order(&mut self, o: CallOrder, now: Instant) -> Result<(), String> {
        if let CallOrder::Connect { user, word, .. } | CallOrder::Again { user, word } = &o {
            // As long as the standard lets them be; longer ones fit in no
            // question of STUN.
            if !(4..=256).contains(&user.len()) || !(22..=256).contains(&word.len()) {
                return Err("the other side's names have a wrong length".into());
            }
        }
        match o {
            CallOrder::Open {
                helpers,
                shy,
                relay_only,
                proxied,
                inside,
            } => {
                (self.helpers, self.shy) = (helpers, shy);
                (self.relay_only, self.proxied, self.inside) = (relay_only, proxied, inside);
                if self.cert.is_none() {
                    self.cert = self.crypto.dtls_provider.generate_certificate();
                }
                self.names();
            }
            CallOrder::Look {} => self.look(now),
            CallOrder::Rename {} => {
                self.next = Some(new_names());
                self.names();
            }
            CallOrder::Connect {
                controls,
                first,
                user,
                word,
                print,
                kinds,
                extras,
                messages,
            } => {
                if self.rtc.is_none() {
                    self.kinds = kinds.iter().map(|k| k.0).collect();
                    self.build(controls, first, &print, &kinds, &extras, now)?;
                    if let Some(r) = &mut self.rtc {
                        let creds = IceCreds {
                            ufrag: user,
                            pass: word,
                        };
                        r.direct_api().set_remote_ice_credentials(creds);
                    }
                }
                if messages && !self.messages {
                    self.messages = true;
                    if let Some(r) = &mut self.rtc {
                        r.direct_api().start_sctp(self.first);
                    }
                }
                for o in std::mem::take(&mut self.later) {
                    self.order(o, now)?;
                }
                self.poll()?;
            }
            CallOrder::Try { way } => {
                let way = way.trim().trim_start_matches("a=").to_string();
                let mut parts = way.split_whitespace().skip(2);
                let (kind, name) = (parts.next(), parts.nth(1).unwrap_or(""));
                if !kind.is_some_and(|k| k.eq_ignore_ascii_case("udp")) {
                    return Ok(());
                }
                let name = name.to_ascii_lowercase();
                if name.ends_with(".local") {
                    if self.lookups >= 32 || self.proxied || self.theirs.len() >= WAYS {
                        return Ok(());
                    }
                    self.lookups += 1;
                    let back = self.back.clone();
                    let find = move || {
                        let ip = look_up(&name);
                        let _ = back.send(Event::Named(way, ip));
                    };
                    let t = std::thread::Builder::new().name("name".into());
                    if t.spawn(find).is_err() {
                        self.lookups -= 1;
                    }
                } else if let Ok(c) = Candidate::from_sdp_string(&way) {
                    self.theirs(c);
                }
            }
            CallOrder::Again { user, word } => {
                if let Some(n) = self.next.take() {
                    self.names = n;
                }
                let Some(r) = &mut self.rtc else {
                    return Ok(());
                };
                // Everything known of the ways is forgotten.
                for c in self.own.iter().chain(&self.theirs) {
                    r.direct_api().invalidate_candidate(c);
                }
                self.theirs.clear();
                let mut d = r.direct_api();
                d.set_local_ice_credentials(self.names.clone());
                d.set_remote_ice_credentials(IceCreds {
                    ufrag: user,
                    pass: word,
                });
                for c in &self.own {
                    r.add_local_candidate(c.clone());
                }
                self.since = Some(now);
                self.poll()?;
            }
            CallOrder::Count { ask } => self.count(ask),
            // The rest needs a connection.
            o if self.rtc.is_none() => {
                if self.later.len() < 10_000 {
                    self.later.push(o);
                }
            }
            CallOrder::Voice { mid, from, to } => {
                let mid: Mid = mid.as_str().into();
                let to: Vec<Ssrc> = to.into_iter().map(Ssrc::from).collect();
                let Some(r) = &mut self.rtc else {
                    return Ok(());
                };
                let mut d = r.direct_api();
                if !self.voices.contains_key(&mid) {
                    d.declare_media(mid, MediaKind::Audio);
                }
                let v = self.voices.entry(mid).or_insert_with(|| Voice {
                    from: 0.into(),
                    // Not near the end of its sixteen bits.
                    number: u64::from(u16::from_be_bytes([random(1)[0] >> 1, 1])),
                    to: Vec::new(),
                });
                if *v.from != from && from != 0 {
                    v.from = from.into();
                    // Voices are of now: they don't wait their turn.
                    d.declare_stream_tx(v.from, None, mid, None)
                        .set_unpaced(true);
                }
                for s in to.into_iter().take(32) {
                    if !v.to.contains(&s) && *s != 0 {
                        d.expect_stream_rx(s, None, mid, None);
                        v.to.push(s);
                    }
                }
            }
            CallOrder::Say {
                mid,
                kind,
                time,
                first,
                level,
                bytes,
            } => {
                let mid: Mid = mid.as_str().into();
                let (Some(v), Some(r)) = (self.voices.get_mut(&mid), &mut self.rtc) else {
                    return Ok(());
                };
                if !self.ready || !self.kinds.contains(&kind) {
                    return Ok(());
                }
                let mut d = r.direct_api();
                let Some(s) = d.stream_tx(&v.from) else {
                    return Ok(());
                };
                v.number += 1;
                self.counts[0] += 1;
                self.counts[1] += bytes.0.len() as u64;
                let extras = ExtensionValues {
                    audio_level: Some(-(level.min(127) as i8)),
                    voice_activity: Some(level < 60),
                    mid: Some(mid),
                    ..Default::default()
                };
                let p = RtpWrite::new(Pt::from(kind), v.number.into(), time, now, bytes.0);
                s.write_rtp(p.marker(first).ext_vals(extras));
                self.poll()?;
            }
            CallOrder::Hush { mid } => {
                let mid: Mid = mid.as_str().into();
                if let (Some(_), Some(r)) = (self.voices.remove(&mid), &mut self.rtc) {
                    r.direct_api().remove_media(mid);
                }
            }
            CallOrder::Channel {
                number,
                label,
                protocol,
                ordered,
                long,
                often,
                known,
            } => {
                let Some(r) = &mut self.rtc else {
                    return Ok(());
                };
                let taken = |k: u16| r.direct_api().channel_id_by_sctp_stream_id(k).is_some();
                if self.channels.len() >= 1000 || known.is_some_and(taken) {
                    self.say(CallNews::Shut { number });
                    return Ok(());
                }
                let id = r.direct_api().create_data_channel(ChannelConfig {
                    label,
                    ordered,
                    reliability: match (long, often) {
                        (Some(lifetime), _) => Reliability::MaxPacketLifetime { lifetime },
                        (_, Some(retransmits)) => Reliability::MaxRetransmits { retransmits },
                        _ => Reliability::Reliable,
                    },
                    negotiated: known,
                    protocol,
                });
                self.channels.push((number, id));
                self.poll()?;
            }
            CallOrder::Send {
                number,
                binary,
                bytes,
            } => {
                // An empty message can't be sent: `str0m` 0.26 counts it but
                // sends nothing, and the other side waits for it forever.
                if bytes.0.is_empty() {
                    return Ok(());
                }
                if bytes.0.len() > MOST_SENT || self.unsent_bytes + bytes.0.len() > UNSENT {
                    return Err("too much waits to be sent".into());
                }
                self.unsent_bytes += bytes.0.len();
                let q = self.unsent.entry(number).or_default();
                q.push_back((binary, bytes.0));
                self.poll()?;
            }
            CallOrder::Shut { number } => {
                self.closing.push(number);
                self.poll()?;
            }
        }
        Ok(())
    }

    fn names(&self) {
        let names = self.next.as_ref().unwrap_or(&self.names);
        let print = self.cert.as_ref().map_or(String::new(), |c| {
            let sum = self.crypto.sha256_provider.sha256(&c.certificate);
            let sum = sum.map(|b| format!("{b:02X}"));
            format!("sha-256 {}", sum.join(":"))
        });
        self.say(CallNews::Names {
            user: names.ufrag.clone(),
            word: names.pass.clone(),
            print,
        });
    }

    fn build(
        &mut self,
        controls: bool,
        first: bool,
        print: &str,
        kinds: &[(u8, String)],
        extras: &[(u8, String)],
        now: Instant,
    ) -> Result<(), String> {
        let mut codecs = CodecConfig::empty();
        for (n, what) in kinds {
            let (codec, rate, both) = match what.as_str() {
                "opus" => (Codec::Opus, Frequency::FORTY_EIGHT_KHZ, Some(2)),
                "pcmu" => (Codec::PCMU, Frequency::EIGHT_KHZ, None),
                "pcma" => (Codec::PCMA, Frequency::EIGHT_KHZ, None),
                _ => continue,
            };
            let more = FormatParams::default();
            codecs.add_config(Pt::from(*n), None, codec, rate, both, more);
        }
        let mut map = ExtensionMap::empty();
        for (n, what) in extras {
            match what.as_str() {
                "sdes:mid" => map.set(*n, Extension::RtpMid),
                "ssrc-audio-level" => map.set(*n, Extension::AudioLevel),
                _ => {}
            }
        }
        let mut c = RtcConfig::new()
            .clear_codecs()
            .set_crypto_provider(self.crypto.clone())
            .set_local_ice_credentials(self.names.clone())
            .set_extension_map(map)
            .set_stats_interval(Some(Duration::from_secs(1)))
            .set_sctp_max_buffered_amount(4 << 20)
            .set_sctp_max_message_size(MOST_MESSAGE as u32)
            .set_rtp_mode(true);
        *c.codec_config() = codecs;
        if let Some(k) = self.cert.clone() {
            c = c.set_dtls_cert(k);
        }
        let mut r = c.build(now);
        let print: Fingerprint = print
            .parse()
            .map_err(|_| "the other side's key print is not valid".to_string())?;
        let mut d = r.direct_api();
        d.set_remote_fingerprint(print);
        d.set_ice_controlling(controls);
        d.start_dtls(first).map_err(|e| e.to_string())?;
        for c in &self.own {
            r.add_local_candidate(c.clone());
        }
        for c in &self.theirs {
            r.add_remote_candidate(c.clone());
        }
        self.first = first;
        self.since = Some(now);
        self.rtc = Some(r);
        Ok(())
    }

    /// Everything that is due. When to come again.
    fn drive(&mut self) -> Result<Instant, String> {
        let now = Instant::now();
        let mut next = now + Duration::from_secs(5);
        for i in 0..self.help.len() {
            if let Some(f) = self.help[i].relay.tick(now) {
                self.found(i, f, now)?;
            }
        }
        self.flush();
        for h in &self.help {
            next = next.min(h.relay.next().unwrap_or(next));
        }
        if let Some(t) = self.looking {
            if self.asked == 0 && !self.help.iter().any(|h| h.waits) || now >= t + LOOKING {
                self.looking = None;
                self.say(CallNews::AllWays {});
            } else {
                next = next.min(t + LOOKING);
            }
        }
        if let Some(t) = self.since {
            if now >= t + PATIENCE {
                self.since = None;
                self.state(state::FAILED);
            } else {
                next = next.min(t + PATIENCE);
            }
        }
        if let Some(r) = &mut self.rtc {
            if r.is_alive() {
                r.handle_input(Input::Timeout(now))
                    .map_err(|e| e.to_string())?;
                next = next.min(self.outputs()?);
            }
        }
        Ok(next.max(now + Duration::from_millis(1)))
    }

    fn poll(&mut self) -> Result<(), String> {
        self.outputs().map(|_| ())
    }

    fn state(&mut self, s: u8) {
        if self.state != s {
            self.state = s;
            self.say(CallNews::State { state: s });
        }
    }

    /// Do what `str0m` has to be done.
    fn outputs(&mut self) -> Result<Instant, String> {
        let far = Instant::now() + Duration::from_secs(5);
        let next = loop {
            let Some(r) = self.rtc.as_mut().filter(|r| r.is_alive()) else {
                break far;
            };
            match r.poll_output().map_err(|e| e.to_string())? {
                Output::Timeout(t) => {
                    if !self.pour()? {
                        break t;
                    }
                }
                Output::Transmit(t) => {
                    let of = |h: &&mut Help| h.relay.address == Some(t.source);
                    if let Some(h) = self.help.iter_mut().find(of) {
                        h.relay.send(t.destination, &t.contents, Instant::now());
                    } else if let Some(s) = self.sockets.iter().find(|s| s.0 == t.source) {
                        let _ = s.1.send_to(&t.contents, t.destination);
                    }
                }
                Output::Event(e) => self.heard(e),
            }
        };
        self.flush();
        Ok(next)
    }

    /// Pass on messages that wait. Whether there were any.
    fn pour(&mut self) -> Result<bool, String> {
        let Some(r) = &mut self.rtc else {
            return Ok(false);
        };
        let mut any = false;
        let mut said = Vec::new();
        for (number, id) in &self.channels {
            let Some(q) = self.unsent.get_mut(number) else {
                continue;
            };
            let mut sent = 0;
            while let Some((binary, b)) = q.front() {
                let Some(mut c) = r.channel(*id) else {
                    break;
                };
                if !c.write(*binary, b).map_err(|e| e.to_string())? {
                    break;
                }
                sent += b.len();
                q.pop_front();
                any = true;
            }
            if sent > 0 {
                self.unsent_bytes -= sent;
                said.push((*number, sent as u64));
            }
        }
        for (number, bytes) in said {
            self.say(CallNews::Sent { number, bytes });
        }
        for number in std::mem::take(&mut self.closing) {
            if self.unsent.get(&number).is_some_and(|q| !q.is_empty()) {
                self.closing.push(number);
                continue;
            }
            let its = self.channels.iter().find(|c| c.0 == number);
            if let (Some((_, id)), Some(r)) = (its, &mut self.rtc) {
                // One that never opened goes without a word.
                let open = r.channel(*id).is_some();
                r.direct_api().close_data_channel(*id);
                any = true;
                if !open {
                    self.gone(number);
                }
            }
        }
        Ok(any)
    }

    fn gone(&mut self, number: u32) {
        self.channels.retain(|c| c.0 != number);
        if let Some(q) = self.unsent.remove(&number) {
            self.unsent_bytes -= q.iter().map(|m| m.1.len()).sum::<usize>();
        }
        self.say(CallNews::Shut { number });
    }

    fn heard(&mut self, e: Said) {
        let number = |all: &[(u32, ChannelId)], id| all.iter().find(|c| c.1 == id).map(|c| c.0);
        match e {
            Said::Connected => {
                self.ready = true;
                self.say(CallNews::Ready {});
            }
            Said::IceConnectionStateChange(s) => {
                let had = self.state >= state::CONNECTED;
                let (s, lost) = match s {
                    IceConnectionState::New => return,
                    IceConnectionState::Checking => (state::CHECKING, true),
                    IceConnectionState::Connected => (state::CONNECTED, false),
                    IceConnectionState::Completed => (state::COMPLETED, false),
                    // Before there was a way none is lost: others may come.
                    IceConnectionState::Disconnected if !had => return,
                    IceConnectionState::Disconnected => (state::DISCONNECTED, true),
                };
                self.since = match lost {
                    true => self.since.or(Some(Instant::now())),
                    false => None,
                };
                self.state(s);
            }
            Said::RtpPacket(p) => {
                let Some(r) = &mut self.rtc else {
                    return;
                };
                let mut d = r.direct_api();
                let Some(mid) = d.stream_rx(&p.header.ssrc).map(|s| s.mid()) else {
                    return;
                };
                self.counts[2] += 1;
                self.counts[3] += p.payload.len() as u64;
                let level = p.header.ext_vals.audio_level;
                self.say(CallNews::Voice {
                    mid: mid.to_string(),
                    kind: *p.header.payload_type,
                    number: *p.seq_no as i64,
                    time: p.time.numer() as i64,
                    from: *p.header.ssrc,
                    level: level.map_or(255, |l| l.unsigned_abs().min(127)),
                    bytes: Bytes(p.payload.to_vec()),
                });
            }
            Said::ChannelOpen(id, label) => {
                let Some(r) = &mut self.rtc else {
                    return;
                };
                let stream = r.direct_api().sctp_stream_id_by_channel_id(id).unwrap_or(0);
                if let Some(n) = number(&self.channels, id) {
                    self.say(CallNews::Open {
                        number: n,
                        id: stream,
                    });
                    return;
                }
                let config = r.channel(id).and_then(|c| c.config().cloned());
                let config = config.unwrap_or_default();
                if self.channels.len() >= 1000 {
                    r.direct_api().close_data_channel(id);
                    return;
                }
                let n = self.next_channel;
                self.next_channel += 1;
                self.channels.push((n, id));
                let (long, often) = match config.reliability {
                    Reliability::MaxPacketLifetime { lifetime } => (Some(lifetime), None),
                    Reliability::MaxRetransmits { retransmits } => (None, Some(retransmits)),
                    Reliability::Reliable => (None, None),
                };
                self.say(CallNews::Channel {
                    number: n,
                    label,
                    protocol: config.protocol,
                    ordered: config.ordered,
                    long,
                    often,
                    id: stream,
                });
            }
            Said::ChannelData(d) => {
                if let Some(number) = number(&self.channels, d.id) {
                    self.say(CallNews::Message {
                        number,
                        binary: d.binary,
                        bytes: Bytes(d.data),
                    });
                }
            }
            Said::ChannelClose(id) => {
                if let Some(n) = number(&self.channels, id) {
                    self.gone(n);
                }
            }
            Said::PeerStats(s) => self.stats = Some(s),
            Said::Closed => {
                self.since = None;
                self.say(CallNews::Over {});
            }
            _ => {}
        }
    }

    fn count(&self, ask: u64) {
        let c = self.counts.map(|n| n as f64);
        let mut numbers = vec![
            ("packetsSent".into(), c[0]),
            ("bytesSent".into(), c[1]),
            ("packetsReceived".into(), c[2]),
            ("bytesReceived".into(), c[3]),
        ];
        let mut words = Vec::new();
        if let Some(s) = &self.stats {
            numbers.push(("transportSent".into(), s.peer_bytes_tx as f64));
            numbers.push(("transportReceived".into(), s.peer_bytes_rx as f64));
            if let Some(p) = &s.selected_candidate_pair {
                if let Some(t) = p.current_round_trip_time {
                    numbers.push(("roundTrip".into(), t.as_secs_f64()));
                }
                numbers.push((
                    "totalRoundTrip".into(),
                    p.total_round_trip_time.as_secs_f64(),
                ));
                numbers.push(("responses".into(), p.responses_received as f64));
                for (side, a) in [("local", p.local.addr), ("remote", p.remote.addr)] {
                    let all = if side == "local" {
                        &self.own
                    } else {
                        &self.theirs
                    };
                    let c = all.iter().find(|c| c.addr() == a);
                    let kind = c.map_or("prflx".into(), |c| c.kind().to_string());
                    // What the page wasn't told by a way it isn't told here.
                    let secret = match side {
                        "local" => self.shy && kind == "host",
                        _ => kind == "prflx" || self.named.contains(&a),
                    };
                    words.push((format!("{side}Kind"), kind));
                    if !secret {
                        words.push((format!("{side}Address"), a.ip().to_string()));
                        numbers.push((format!("{side}Port"), f64::from(a.port())));
                    }
                }
            }
        }
        self.say(CallNews::Counts {
            ask,
            numbers,
            words,
        });
    }

    /// Say goodbye.
    fn end(&mut self) {
        let now = Instant::now();
        if let Some(r) = &mut self.rtc {
            let _ = r.close();
            let _ = r.handle_input(Input::Timeout(now));
        }
        // What is left to be sent is only that.
        for _ in 0..3 {
            if self.outputs().is_err() {
                break;
            }
            let Some(r) = self.rtc.as_mut().filter(|r| r.is_alive()) else {
                break;
            };
            std::thread::sleep(Duration::from_millis(10));
            let _ = r.handle_input(Input::Timeout(Instant::now()));
        }
        for h in &mut self.help {
            h.relay.end(now);
        }
        self.flush();
        for h in &self.help {
            if let Over::Tcp(w, _) = &h.over {
                let _ = w.tcp.shutdown(std::net::Shutdown::Both);
            }
        }
        self.over.store(true, Ordering::Relaxed);
        let mut all = lock(masks());
        for m in self.masks.values() {
            all.remove(m);
        }
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
