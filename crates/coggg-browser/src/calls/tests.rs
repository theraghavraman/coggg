use super::*;
use crate::calls::Call;
use std::sync::mpsc::{channel, Receiver};
use str0m::ice::{StunMessage, StunMessageBuilder};

/// One side of a call, and what it has heard.
struct Side {
    call: Call,
    news: Receiver<CallNews>,
    seen: Vec<CallNews>,
}

fn side(o: CallOrder) -> Side {
    let (tx, news) = channel();
    let call = Call::here(Arc::new(move |n| {
        let _ = tx.send(n);
    }));
    let call = call.expect("a call");
    call.order(o);
    call.order(CallOrder::Look {});
    let seen = Vec::new();
    Side { call, news, seen }
}

fn open(helpers: Vec<Helper>) -> CallOrder {
    CallOrder::Open {
        helpers,
        shy: true,
        relay_only: false,
        proxied: false,
        inside: true,
    }
}

impl Side {
    /// Wait for something, and keep the rest.
    fn hear<T>(&mut self, what: &str, f: impl Fn(&CallNews) -> Option<T>) -> T {
        for n in &self.seen {
            if let Some(t) = f(n) {
                return t;
            }
        }
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let Ok(n) = self.news.recv_timeout(left) else {
                panic!("no {what}; there was {:?}", self.seen);
            };
            let found = f(&n);
            self.seen.push(n);
            if let Some(t) = found {
                return t;
            }
        }
    }

    fn names(&mut self) -> (String, String, String) {
        self.hear("names", |n| match n {
            CallNews::Names { user, word, print } => {
                Some((user.clone(), word.clone(), print.clone()))
            }
            _ => None,
        })
    }

    fn ways(&mut self) -> Vec<String> {
        self.hear("last way", |n| {
            matches!(n, CallNews::AllWays {}).then_some(())
        });
        let way = |n: &CallNews| match n {
            CallNews::Way { way, .. } => Some(way.clone()),
            _ => None,
        };
        self.seen.iter().filter_map(way).collect()
    }

    fn connect(&self, to: &(String, String, String), first: bool) {
        let (user, word, print) = to.clone();
        self.call.order(CallOrder::Connect {
            controls: first,
            first,
            user,
            word,
            print,
            kinds: vec![(111, "opus".into())],
            extras: vec![(1, "ssrc-audio-level".into()), (4, "sdes:mid".into())],
            messages: true,
        });
    }
}

fn join(a: &mut Side, b: &mut Side) {
    let (x, y) = (a.names(), b.names());
    a.connect(&y, true);
    b.connect(&x, false);
    for way in a.ways() {
        b.call.order(CallOrder::Try { way });
    }
    for way in b.ways() {
        a.call.order(CallOrder::Try { way });
    }
    for s in [a, b] {
        s.hear("connection", |n| {
            matches!(n, CallNews::Ready {}).then_some(())
        });
    }
}

fn channel_order(number: u32, label: &str) -> CallOrder {
    CallOrder::Channel {
        number,
        label: label.into(),
        protocol: "p".into(),
        ordered: false,
        long: None,
        often: Some(3),
        known: None,
    }
}

/// Two sides here find each other by made-up names, and talk.
#[test]
fn two_sides_talk() {
    let (mut a, mut b) = (side(open(vec![])), side(open(vec![])));
    a.call.order(channel_order(7, "first"));
    for (s, from) in [(&a, 1000), (&b, 2000)] {
        s.call.order(CallOrder::Voice {
            mid: "0".into(),
            from,
            to: vec![],
        });
    }
    join(&mut a, &mut b);
    for w in a.ways() {
        assert!(w.contains(".local "), "an address was given away: {w}");
    }
    let its = b.hear("channel", |n| match n {
        CallNews::Channel {
            number,
            label,
            protocol,
            ordered,
            often,
            ..
        } => Some((*number, label.clone(), protocol.clone(), *ordered, *often)),
        _ => None,
    });
    assert_eq!(
        (&*its.1, &*its.2, its.3, its.4),
        ("first", "p", false, Some(3))
    );
    a.hear("open channel", |n| {
        matches!(n, CallNews::Open { number: 7, .. }).then_some(())
    });
    // Messages both ways, a large one too.
    let large = Bytes((0..MOST_SENT as u32).map(|i| i as u8).collect());
    for (binary, bytes) in [(false, Bytes("नमस्ते".into())), (true, large.clone())] {
        a.call.order(CallOrder::Send {
            number: 7,
            binary,
            bytes: bytes.clone(),
        });
        b.hear("message", |n| {
            let want = CallNews::Message {
                number: its.0,
                binary,
                bytes: bytes.clone(),
            };
            (*n == want).then_some(())
        });
    }
    // An empty one, which can't be sent, doesn't hold up the next.
    for text in ["", "next"] {
        a.call.order(CallOrder::Send {
            number: 7,
            binary: false,
            bytes: Bytes(text.into()),
        });
    }
    b.hear("message after an empty one", |n| {
        matches!(n, CallNews::Message { bytes, .. } if bytes.0 == b"next").then_some(())
    });
    a.hear("sent", |n| {
        matches!(n, CallNews::Sent { number: 7, .. }).then_some(())
    });
    // Voices.
    for i in 0..5u32 {
        for s in [&a, &b] {
            s.call.order(CallOrder::Say {
                mid: "0".into(),
                kind: 111,
                time: 960 * i,
                first: i == 0,
                level: 30,
                bytes: Bytes(vec![i as u8; 60]),
            });
        }
    }
    for (s, want) in [(&mut a, 2000), (&mut b, 1000)] {
        let v = s.hear("voice", |n| match n {
            CallNews::Voice {
                mid,
                kind: 111,
                from,
                level,
                bytes,
                time,
                ..
            } if bytes.0[0] == 4 => Some((mid.clone(), *from, *level, *time)),
            _ => None,
        });
        assert_eq!(v, ("0".into(), want, 30, 960 * 4));
    }
    a.call.order(CallOrder::Count { ask: 5 });
    let sent = a.hear("counts", |n| match n {
        CallNews::Counts {
            ask: 5,
            numbers,
            words,
        } => {
            // The other side's address came by a name: it stays secret.
            assert!(!words.iter().any(|w| w.0.ends_with("Address")), "{words:?}");
            numbers.iter().find(|n| n.0 == "packetsSent").map(|n| n.1)
        }
        _ => None,
    });
    assert_eq!(sent, 5.0);
    // Both begin to look again, with new names.
    let old = a.names();
    a.seen.clear();
    b.seen.clear();
    a.call.order(CallOrder::Rename {});
    b.call.order(CallOrder::Rename {});
    a.call.order(CallOrder::Look {});
    b.call.order(CallOrder::Look {});
    let (x, y) = (a.names(), b.names());
    assert!(x.0 != old.0 && x.2 == old.2);
    let (aw, bw) = (a.ways(), b.ways());
    assert!(aw[0].contains(&x.0));
    a.call.order(CallOrder::Again {
        user: y.0,
        word: y.1,
    });
    b.call.order(CallOrder::Again {
        user: x.0,
        word: x.1,
    });
    for way in aw {
        b.call.order(CallOrder::Try { way });
    }
    for way in bw {
        a.call.order(CallOrder::Try { way });
    }
    a.hear("new way", |n| {
        matches!(n, CallNews::State { state } if *state == state::CONNECTED || *state == state::COMPLETED)
            .then_some(())
    });
    b.call.order(CallOrder::Send {
        number: its.0,
        binary: false,
        bytes: Bytes(b"again".to_vec()),
    });
    a.hear("message after", |n| {
        matches!(n, CallNews::Message { bytes, .. } if bytes.0 == b"again").then_some(())
    });
    // A closed channel is closed on both sides.
    a.call.order(CallOrder::Shut { number: 7 });
    b.hear("close", |n| {
        matches!(n, CallNews::Shut { number } if *number == its.0).then_some(())
    });
    // And so is the call.
    drop(a);
    b.hear("end", |n| matches!(n, CallNews::Over {}).then_some(()));
}

/// Somebody whose key isn't the one that was agreed on doesn't get in.
#[test]
fn the_wrong_key_is_refused() {
    let (mut a, mut b) = (side(open(vec![])), side(open(vec![])));
    let (x, mut y) = (a.names(), b.names());
    let last = if y.2.ends_with("00") { "01" } else { "00" };
    y.2.replace_range(y.2.len() - 2.., last);
    a.connect(&y, true);
    b.connect(&x, false);
    for way in b.ways() {
        a.call.order(CallOrder::Try { way });
    }
    a.hear("failure", |n| match n {
        CallNews::Failed { .. } => Some(()),
        CallNews::Ready {} => panic!("connected with the wrong key"),
        _ => None,
    });
}

/// One user of a small STUN and TURN server: "u" with the word "w".
#[derive(Default)]
struct User {
    relay: Option<UdpSocket>,
    channels: Vec<(u16, SocketAddr)>,
    out: Vec<Vec<u8>>,
}

impl User {
    fn put(&mut self, m: StunMessage, key: Option<&[u8]>) {
        let crypto = str0m::crypto::from_feature_flags();
        let hmac = |k: &[u8], p: &[&[u8]]| crypto.sha1_hmac_provider.sha1_hmac(k, p);
        let mut buf = vec![0; 2048];
        let n = m.to_bytes(key, &mut buf, hmac).expect("room");
        buf.truncate(n);
        self.out.push(buf);
    }

    fn asks(&mut self, b: &[u8], from: SocketAddr) {
        if b[0] & 0xc0 == 0x40 {
            let number = u16::from_be_bytes([b[0], b[1]]);
            let n = u16::from_be_bytes([b[2], b[3]]) as usize;
            let to = self.channels.iter().find(|c| c.0 == number);
            let to = to.expect("a bound channel").1;
            let s = self.relay.as_ref().expect("a relay");
            let _ = s.send_to(&b[4..4 + n], to);
            return;
        }
        let m = StunMessage::parse(b).expect("a message");
        if m.is_send_indication() {
            if let (Some(s), Some(to), Some(d)) = (&self.relay, m.xor_peer_address(), m.data()) {
                let _ = s.send_to(d, to);
            }
            return;
        }
        let (r, id) = (StunMessageBuilder::new(), m.trans_id());
        if m.is_binding_request() {
            let r = r.binding().success().xor_mapped_address(from);
            return self.put(r.build(id), None);
        }
        let r = match () {
            _ if m.is_allocate_request() => r.allocate(),
            _ if m.is_refresh_request() => r.refresh(),
            _ if m.is_channel_bind_request() => r.channel_bind(),
            _ => r.create_permission(),
        };
        if m.nonce() != Some("n1") {
            let r = r.failure().error_code(401, "who?");
            return self.put(r.realm("realm").nonce("n1").build(id), None);
        }
        let key = super::super::relay::md5(b"u:realm:w");
        let crypto = str0m::crypto::from_feature_flags();
        let hmac = |k: &[u8], p: &[&[u8]]| crypto.sha1_hmac_provider.sha1_hmac(k, p);
        if !m.verify(&key, hmac) {
            return self.put(r.failure().error_code(401, "no").build(id), None);
        }
        assert_eq!((m.username(), m.realm()), (Some("u"), Some("realm")));
        let mut r = r.success();
        if m.is_allocate_request() {
            assert!(b.windows(5).any(|w| w == [0, 0x19, 0, 4, 17]));
            let s = UdpSocket::bind("127.0.0.1:0").expect("a socket");
            s.set_nonblocking(true).expect("no waiting");
            r = r.xor_relayed_address(s.local_addr().expect("its address"));
            r = r.lifetime(600);
            self.relay = Some(s);
        } else if let (Some(n), Some(p)) = (m.channel_number(), m.xor_peer_address()) {
            self.channels.push((n, p));
        }
        self.put(r.build(id), Some(&key));
    }

    /// What has come to the relay.
    fn passes(&mut self) {
        let mut buf = [0; 2048];
        while let Some(Ok((n, from))) = self.relay.as_ref().map(|s| s.recv_from(&mut buf)) {
            if let Some(c) = self.channels.iter().find(|c| c.1 == from) {
                let mut b = c.0.to_be_bytes().to_vec();
                b.extend((n as u16).to_be_bytes());
                b.extend(&buf[..n]);
                b.resize(b.len().next_multiple_of(4), 0);
                self.out.push(b);
            } else {
                let r = StunMessageBuilder::new().data().indication();
                let r = r.xor_peer_address(from).data(&buf[..n]);
                self.put(r.build(str0m::ice::TransId::new()), None);
            }
        }
    }
}

/// The server, over UDP or TCP.
fn helper(tcp: bool) -> SocketAddr {
    let short = Some(Duration::from_millis(1));
    if tcp {
        let l = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let at = l.local_addr().expect("its address");
        std::thread::spawn(move || {
            while let Ok((mut c, from)) = l.accept() {
                std::thread::spawn(move || {
                    c.set_read_timeout(short).expect("short waits");
                    let (mut user, mut all) = (User::default(), Vec::new());
                    let mut buf = [0; 2048];
                    loop {
                        match c.read(&mut buf) {
                            Ok(0) => return,
                            Ok(n) => all.extend(&buf[..n]),
                            Err(_) => {}
                        }
                        while let Some(n) = framed(&all) {
                            let one: Vec<u8> = all.drain(..n).collect();
                            user.asks(&one, from);
                        }
                        user.passes();
                        for b in user.out.drain(..) {
                            let _ = c.write_all(&b);
                        }
                    }
                });
            }
        });
        return at;
    }
    let s = UdpSocket::bind("0.0.0.0:0").expect("a port");
    let port = s.local_addr().expect("its address").port();
    s.set_read_timeout(short).expect("short waits");
    std::thread::spawn(move || {
        let mut users: HashMap<SocketAddr, User> = HashMap::new();
        let mut buf = [0; 2048];
        loop {
            if let Ok((n, from)) = s.recv_from(&mut buf) {
                users.entry(from).or_default().asks(&buf[..n], from);
            }
            for (to, u) in &mut users {
                u.passes();
                for b in u.out.drain(..) {
                    let _ = s.send_to(&b, to);
                }
            }
        }
    });
    SocketAddr::new(own_addresses()[0], port)
}

fn relayed(url: String, word: &str) -> CallOrder {
    CallOrder::Open {
        helpers: vec![Helper {
            url,
            user: "u".into(),
            word: word.into(),
        }],
        shy: true,
        relay_only: true,
        proxied: false,
        inside: true,
    }
}

/// Where nothing else works, a relay passes everything on.
#[test]
fn a_relay_helps() {
    let (udp, tcp) = (helper(false), helper(true));
    let mut a = side(relayed(format!("turn:{udp}"), "w"));
    let mut b = side(relayed(format!("turn:{tcp}?transport=tcp"), "w"));
    a.call.order(channel_order(1, "far"));
    join(&mut a, &mut b);
    for s in [&mut a, &mut b] {
        let w = s.ways();
        assert!(w.len() == 1 && w[0].contains("typ relay"), "{w:?}");
    }
    a.hear("open channel", |n| {
        matches!(n, CallNews::Open { .. }).then_some(())
    });
    for i in 0..50u8 {
        a.call.order(CallOrder::Send {
            number: 1,
            binary: true,
            bytes: Bytes(vec![i; 1000 + i as usize]),
        });
    }
    b.hear("last message", |n| {
        matches!(n, CallNews::Message { bytes, .. } if bytes.0.len() == 1049).then_some(())
    });
    // With the wrong word it doesn't, and the page isn't left waiting.
    let mut c = side(relayed(format!("turn:{udp}"), "wrong"));
    assert_eq!(c.ways(), Vec::<String>::new());
}

/// A STUN server says how this computer looks from outside. Here it looks
/// the same, which is no other way.
#[test]
fn a_helper_is_asked() {
    let at = helper(false);
    let ask = |inside| {
        let h = Helper {
            url: format!("stun:{at}"),
            user: String::new(),
            word: String::new(),
        };
        let mut o = open(vec![h]);
        if let CallOrder::Open { inside: i, .. } = &mut o {
            *i = inside;
        }
        side(o)
    };
    let mut a = ask(true);
    assert!(a.ways().iter().all(|w| w.contains("typ host")));
    // A page of the internet can't have the user's own network asked.
    if crate::scriptnet::is_private_ip(at.ip()) {
        let begun = Instant::now();
        ask(false).ways();
        assert!(begun.elapsed() < Duration::from_secs(1));
    }
}

#[test]
fn with_a_proxy_nothing_goes_past_it() {
    let mut o = open(vec![Helper {
        url: format!("stun:{}", helper(false)),
        user: String::new(),
        word: String::new(),
    }]);
    if let CallOrder::Open { proxied, .. } = &mut o {
        *proxied = true;
    }
    assert_eq!(side(o).ways(), Vec::<String>::new());
}

#[test]
fn addresses_of_helpers_are_read() {
    let p = |u: &str| place(u).map(|p| (p.host, p.port, p.turn, p.tls, p.tcp));
    let s = |h: &str| h.to_string();
    assert_eq!(p("stun:a.b"), Some((s("a.b"), 3478, false, false, false)));
    assert_eq!(
        p("stun:a.b:19302"),
        Some((s("a.b"), 19302, false, false, false))
    );
    assert_eq!(
        p("turn:a:80?transport=tcp"),
        Some((s("a"), 80, true, false, true))
    );
    assert_eq!(p("turns:a"), Some((s("a"), 5349, true, true, true)));
    assert_eq!(p("turn:[::1]:5"), Some((s("::1"), 5, true, false, false)));
    assert_eq!(p("turn:[::1]"), Some((s("::1"), 3478, true, false, false)));
    for bad in ["", "http://a", "stun:", "stun:a:b", "turn:a:0"] {
        assert_eq!(p(bad), None, "{bad}");
    }
}

#[test]
fn answers_about_names_are_read() {
    let name = b"\x03abc\x05local\0";
    let mut b = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
    b.extend(name);
    b.extend([0, 1, 0x80, 1, 0, 0, 0, 120, 0, 4, 192, 168, 1, 7]);
    assert_eq!(answer_in(&b, name), Some([192, 168, 1, 7].into()));
    assert_eq!(answer_in(&b, b"\x03abd\x05local\0"), None);
    // The question is repeated, and the answer points to it.
    let mut b = vec![0, 0, 0x84, 0, 0, 1, 0, 1, 0, 0, 0, 0];
    b.extend(b"\x03ABC\x05local\0\0\x01\0\x01");
    b.extend([0xc0, 12, 0, 1, 0x80, 1, 0, 0, 0, 120, 0, 4, 10, 0, 0, 1]);
    assert_eq!(answer_in(&b, name), Some([10, 0, 0, 1].into()));
    // Whatever comes, it is only read.
    for i in 0..b.len() {
        answer_in(&b[..i], name);
        let mut c = b.clone();
        c[i] = 0xff;
        answer_in(&c, name);
    }
    let mut ring = vec![0; 12];
    ring[7] = 1;
    ring.extend([0xc0, 12]);
    assert_eq!(answer_in(&ring, name), None);
}

/// Through a real TURN server, named by `COGGG_TURN` ("turn:…", with the
/// user "u" and the word "w"): by hand.
#[test]
#[ignore = "needs a TURN server"]
fn a_real_relay_helps() {
    let url = std::env::var("COGGG_TURN").expect("COGGG_TURN");
    let mut a = side(relayed(url.clone(), "w"));
    let mut b = side(relayed(url, "w"));
    a.call.order(channel_order(1, "far"));
    join(&mut a, &mut b);
    a.hear("open channel", |n| {
        matches!(n, CallNews::Open { .. }).then_some(())
    });
    for i in 0..50u8 {
        a.call.order(CallOrder::Send {
            number: 1,
            binary: true,
            bytes: Bytes(vec![i; 1000 + i as usize]),
        });
    }
    b.hear("last message", |n| {
        matches!(n, CallNews::Message { bytes, .. } if bytes.0.len() == 1049).then_some(())
    });
}
