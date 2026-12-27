//! Helpers on the way to the other side of a call: a STUN server says how
//! this computer looks from outside, and a TURN server passes packets on
//! where nothing else works (RFC 8489, RFC 8656). TURN goes over UDP, TCP or
//! TLS.

use std::net::SocketAddr;
use std::time::{Duration, Instant};
use str0m::config::CryptoProvider;
use str0m::ice::{StunMessage, StunMessageBuilder, TransId};

/// How often a question is asked again, and how long until the first time.
const TRIES: u32 = 7;
const FIRST: Duration = Duration::from_millis(400);
/// How long a relay is asked for, in seconds.
const LEASE: u32 = 600;

/// MD5 (RFC 1321). TURN makes its keys with it; nothing else here does.
pub(super) fn md5(data: &[u8]) -> [u8; 16] {
    const TURNS: [[u32; 4]; 4] = [
        [7, 12, 17, 22],
        [5, 9, 14, 20],
        [4, 11, 16, 23],
        [6, 10, 15, 21],
    ];
    let mut s = [0x6745_2301u32, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    let mut m = data.to_vec();
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend((data.len() as u64 * 8).to_le_bytes());
    for block in m.as_chunks::<64>().0 {
        let w = |i: usize| u32::from_le_bytes([0, 1, 2, 3].map(|k| block[i * 4 + k]));
        let [mut a, mut b, mut c, mut d] = s;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), 7 * i % 16),
            };
            let k = (((i + 1) as f64).sin().abs() * 4_294_967_296.0) as u32;
            let t = a.wrapping_add(f).wrapping_add(k).wrapping_add(w(g));
            (a, d, c) = (d, c, b);
            b = b.wrapping_add(t.rotate_left(TURNS[i / 16][i % 4]));
        }
        for (s, v) in s.iter_mut().zip([a, b, c, d]) {
            *s = s.wrapping_add(v);
        }
    }
    let mut out = [0; 16];
    for (o, s) in out.as_chunks_mut::<4>().0.iter_mut().zip(s) {
        *o = s.to_le_bytes();
    }
    out
}

/// What is being asked.
#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    Mapped,
    Allocate,
    Refresh,
    Permit(SocketAddr),
    Bind(u16, SocketAddr),
}

struct Question {
    what: What,
    id: TransId,
    bytes: Vec<u8>,
    tries: u32,
    next: Instant,
}

/// What came of it.
#[derive(Debug, PartialEq)]
pub enum Found {
    /// How this side looks from there.
    Mapped(SocketAddr),
    /// An address at the relay.
    Relay(SocketAddr),
    /// A packet by way of the relay.
    Packet(SocketAddr, Vec<u8>),
    /// It doesn't help.
    Nothing(String),
}

/// One conversation with one server, whatever it goes over.
pub struct Relay {
    crypto: std::sync::Arc<CryptoProvider>,
    pub server: SocketAddr,
    /// A TURN server, with this name and word; otherwise a STUN server.
    account: Option<(String, String)>,
    realm: String,
    nonce: String,
    key: Option<[u8; 16]>,
    questions: Vec<Question>,
    pub address: Option<SocketAddr>,
    refresh: Option<Instant>,
    /// Those who may send by way of the relay, their channel's number, and
    /// when to ask for it again.
    peers: Vec<(SocketAddr, u16, bool, Instant)>,
    dead: bool,
    /// Bytes for the server.
    pub out: Vec<Vec<u8>>,
}

impl Relay {
    pub fn new(
        crypto: std::sync::Arc<CryptoProvider>,
        server: SocketAddr,
        account: Option<(String, String)>,
        now: Instant,
    ) -> Relay {
        let what = match account {
            Some(_) => What::Allocate,
            None => What::Mapped,
        };
        let mut r = Relay {
            crypto,
            server,
            account,
            realm: String::new(),
            nonce: String::new(),
            key: None,
            questions: Vec::new(),
            address: None,
            refresh: None,
            peers: Vec::new(),
            dead: false,
            out: Vec::new(),
        };
        r.ask(what, now);
        r
    }

    fn ask(&mut self, what: What, now: Instant) {
        let b = StunMessageBuilder::new();
        let id = TransId::new();
        let mut b = match what {
            What::Mapped => b.binding().request(),
            // 17 is UDP; it is put in below.
            What::Allocate => b.allocate().request().lifetime(LEASE),
            What::Refresh => b.refresh().request().lifetime(LEASE),
            What::Permit(a) => b.create_permission().request().xor_peer_address(a),
            What::Bind(n, a) => b
                .channel_bind()
                .request()
                .channel_number(n)
                .xor_peer_address(a),
        };
        let user = self.account.as_ref().map(|a| a.0.clone());
        if let (Some(u), Some(_)) = (&user, &self.key) {
            b = b.username(u).realm(&self.realm).nonce(&self.nonce);
        }
        let mut buf = vec![0; 2048];
        let key = self.key.filter(|_| what != What::Mapped);
        let hmac =
            |key: &[u8], parts: &[&[u8]]| self.crypto.sha1_hmac_provider.sha1_hmac(key, parts);
        let made = b.build(id).to_bytes(None, &mut buf, hmac);
        let Ok(n) = made else {
            return;
        };
        buf.truncate(n);
        // Without the check sum, which has to come last again.
        buf.truncate(n - 8);
        if what == What::Allocate {
            // REQUESTED-TRANSPORT: UDP, which the builder doesn't know.
            buf.extend([0x00, 0x19, 0, 4, 17, 0, 0, 0]);
        }
        let set = |b: &mut Vec<u8>, more: usize| {
            let n = (b.len() - 20 + more) as u16;
            b[2..4].copy_from_slice(&n.to_be_bytes());
        };
        if let Some(k) = key {
            set(&mut buf, 24);
            let sum = hmac(&k, &[&buf]);
            buf.extend([0x00, 0x08, 0, 20]);
            buf.extend(sum);
        }
        set(&mut buf, 0);
        self.questions.push(Question {
            what,
            id,
            bytes: buf.clone(),
            tries: 1,
            next: now + FIRST,
        });
        self.out.push(buf);
    }

    /// Something came from the server.
    pub fn heard(&mut self, bytes: &[u8], now: Instant) -> Option<Found> {
        // Packets in a channel begin with its number.
        if let [a @ 0x40..=0x4f, b, c, d, rest @ ..] = bytes {
            let n = u16::from_be_bytes([*a, *b]);
            let data = rest.get(..u16::from_be_bytes([*c, *d]) as usize)?;
            let peer = self.peers.iter().find(|p| p.1 == n)?;
            return Some(Found::Packet(peer.0, data.to_vec()));
        }
        let m = StunMessage::parse(bytes).ok()?;
        // "Data": another way for the same.
        if let (Some(from), Some(data)) = (m.xor_peer_address(), m.data()) {
            self.address?;
            return Some(Found::Packet(from, data.to_vec()));
        }
        let i = self.questions.iter().position(|q| q.id == m.trans_id())?;
        let q = self.questions.swap_remove(i);
        if let Some((code, _)) = m.error_code() {
            // It wants to know who asks, or its number for this has changed.
            let again = matches!(code, 401 | 438) && q.what != What::Mapped;
            let known = self.key.is_some() && code == 401;
            if let (true, false, Some(realm), Some(nonce), Some((u, w))) =
                (again, known, m.realm(), m.nonce(), &self.account)
            {
                (self.realm, self.nonce) = (realm.into(), nonce.into());
                self.key = Some(md5(format!("{u}:{realm}:{w}").as_bytes()));
                self.ask(q.what, now);
                return None;
            }
            return match q.what {
                What::Mapped | What::Allocate => {
                    self.dead = true;
                    Some(Found::Nothing(match code {
                        401 => "the relay doesn't know this name and password".into(),
                        n => format!("the server answered with error {n}"),
                    }))
                }
                What::Refresh => {
                    self.dead = true;
                    None
                }
                _ => None,
            };
        }
        match q.what {
            What::Mapped => {
                self.dead = true;
                m.mapped_address().map(Found::Mapped)
            }
            What::Allocate => {
                let a = m.xor_relayed_address()?;
                self.address = Some(a);
                let long = m.lifetime().unwrap_or(LEASE).clamp(60, 3600);
                self.refresh = Some(now + Duration::from_secs(u64::from(long) * 3 / 4));
                Some(Found::Relay(a))
            }
            What::Refresh => {
                let long = m.lifetime().unwrap_or(LEASE).clamp(60, 3600);
                self.refresh = Some(now + Duration::from_secs(u64::from(long) * 3 / 4));
                None
            }
            What::Permit(_) => None,
            What::Bind(n, _) => {
                if let Some(p) = self.peers.iter_mut().find(|p| p.1 == n) {
                    p.2 = true;
                }
                None
            }
        }
    }

    /// Pass `data` on to `to`.
    pub fn send(&mut self, to: SocketAddr, data: &[u8], now: Instant) {
        if self.address.is_none() || self.dead {
            return;
        }
        // A relay with an IPv4 address reaches only such.
        if self.address.is_some_and(|a| a.is_ipv4() != to.is_ipv4()) {
            return;
        }
        let known = self.peers.iter().find(|p| p.0 == to);
        let (number, bound) = match known {
            Some(p) => (p.1, p.2),
            None => {
                let n = 0x4000 + self.peers.len() as u16;
                if n >= 0x4fff {
                    return;
                }
                self.peers
                    .push((to, n, false, now + Duration::from_secs(240)));
                self.ask(What::Permit(to), now);
                self.ask(What::Bind(n, to), now);
                (n, false)
            }
        };
        if bound {
            let mut b = Vec::with_capacity(data.len() + 8);
            b.extend(number.to_be_bytes());
            b.extend((data.len() as u16).to_be_bytes());
            b.extend(data);
            // Over TCP all of it goes in fours; UDP doesn't mind.
            while b.len() % 4 != 0 {
                b.push(0);
            }
            self.out.push(b);
            return;
        }
        let m = StunMessageBuilder::new()
            .send()
            .indication()
            .xor_peer_address(to)
            .data(data)
            .build(TransId::new());
        let mut buf = vec![0; data.len() + 128];
        let none = |_: &[u8], _: &[&[u8]]| [0; 20];
        if let Ok(n) = m.to_bytes(None, &mut buf, none) {
            buf.truncate(n);
            self.out.push(buf);
        }
    }

    /// Ask again what wasn't answered, and for what runs out.
    pub fn tick(&mut self, now: Instant) -> Option<Found> {
        let mut found = None;
        let mut out = Vec::new();
        self.questions.retain_mut(|q| {
            if q.next > now {
                return true;
            }
            if q.tries >= TRIES {
                if matches!(q.what, What::Mapped | What::Allocate) {
                    found = Some(Found::Nothing("the server didn't answer".into()));
                }
                return false;
            }
            q.next = now + FIRST * 2u32.pow(q.tries.min(4));
            q.tries += 1;
            out.push(q.bytes.clone());
            true
        });
        self.out.extend(out);
        if found.is_some() {
            self.dead = true;
        }
        if self.dead {
            return found;
        }
        if self.refresh.is_some_and(|t| t <= now) {
            self.refresh = Some(now + Duration::from_secs(60));
            self.ask(What::Refresh, now);
        }
        for i in 0..self.peers.len() {
            let (to, n, _, at) = self.peers[i];
            if at <= now {
                self.peers[i].3 = now + Duration::from_secs(240);
                self.ask(What::Permit(to), now);
                self.ask(What::Bind(n, to), now);
            }
        }
        found
    }

    /// When [`Relay::tick`] is wanted next.
    pub fn next(&self) -> Option<Instant> {
        let q = self.questions.iter().map(|q| q.next);
        let p = self.peers.iter().map(|p| p.3);
        q.chain(p)
            .chain(self.refresh)
            .min()
            .filter(|_| !self.dead || !self.questions.is_empty())
    }

    /// Give the relay back.
    pub fn end(&mut self, now: Instant) {
        if self.address.is_some() && !self.dead {
            self.ask(What::Refresh, now);
            // Not again: nobody waits for the answer.
            self.questions.clear();
            self.dead = true;
        }
    }
}

/// Where one message ends in what comes over TCP: its length, once so much
/// is there.
pub fn framed(b: &[u8]) -> Option<usize> {
    let [a, _, c, d, ..] = b else {
        return None;
    };
    let n = u16::from_be_bytes([*c, *d]) as usize;
    let whole = if (0x40..=0x4f).contains(a) {
        (4 + n).next_multiple_of(4)
    } else {
        20 + n
    };
    (b.len() >= whole).then_some(whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_is_right() {
        let hex = |b: [u8; 16]| b.map(|b| format!("{b:02x}")).concat();
        assert_eq!(hex(md5(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex(md5(b"abc")), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            hex(md5("1234567890".repeat(8).as_bytes())),
            "57edf4a22be3c955ac49da2e2107b67a"
        );
        // The example of RFC 8489.
        assert_eq!(
            hex(md5(b"user:realm:pass")),
            "8493fbc53ba582fb4c044c456bdc40eb"
        );
    }

    #[test]
    fn messages_over_tcp_are_found() {
        assert_eq!(framed(&[0x40, 0, 0, 3, 1, 2, 3]), None);
        assert_eq!(framed(&[0x40, 0, 0, 3, 1, 2, 3, 0, 9]), Some(8));
        let mut m = vec![0, 1, 0, 0];
        m.extend([0; 16]);
        assert_eq!(framed(&m), Some(20));
        assert_eq!(framed(&m[..19]), None);
    }
}
