//! How HTTP/2 writes headers (HPACK, RFC 7541): what was sent before is only
//! a number, and text is packed with a fixed Huffman code.

use super::tables::{HUFFMAN, STATIC};
use std::collections::VecDeque;
use std::sync::OnceLock;

/// The table size both sides begin with, and the most we let the server use.
const TABLE: usize = 4096;
/// What an entry counts more than its text.
const EXTRA: usize = 32;

type Header = (String, String);

/// What both sides remember of the headers so far, the newest first.
#[derive(Default)]
struct Table {
    entries: VecDeque<Header>,
    size: usize,
    most: usize,
}

impl Table {
    fn add(&mut self, name: &str, value: &str) {
        let size = name.len() + value.len() + EXTRA;
        self.shrink(self.most.saturating_sub(size));
        if size <= self.most {
            self.size += size;
            self.entries
                .push_front((name.to_string(), value.to_string()));
        }
    }

    fn shrink(&mut self, to: usize) {
        while self.size > to {
            let Some((n, v)) = self.entries.pop_back() else {
                break;
            };
            self.size -= n.len() + v.len() + EXTRA;
        }
    }

    fn get(&self, index: usize) -> Option<(&str, &str)> {
        match index.checked_sub(1)? {
            i if i < STATIC.len() => Some(STATIC[i]),
            i => self
                .entries
                .get(i - STATIC.len())
                .map(|(n, v)| (&**n, &**v)),
        }
    }

    /// The number of a header, or else of its name.
    fn find(&self, name: &str, value: &str) -> (Option<usize>, Option<usize>) {
        let own = self.entries.iter().map(|(n, v)| (&**n, &**v));
        let mut named = None;
        for (i, (n, v)) in STATIC.iter().copied().chain(own).enumerate() {
            if n == name {
                if v == value {
                    return (Some(i + 1), named);
                }
                named = named.or(Some(i + 1));
            }
        }
        (None, named)
    }
}

/// A whole number that begins in the last `bits` bits of a byte.
fn put_number(out: &mut Vec<u8>, first: u8, bits: u32, mut n: usize) {
    let most = (1usize << bits) - 1;
    if n < most {
        out.push(first | n as u8);
        return;
    }
    out.push(first | most as u8);
    n -= most;
    while n >= 128 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

fn take_number(bytes: &mut &[u8], bits: u32) -> Option<usize> {
    let (&first, rest) = bytes.split_first()?;
    *bytes = rest;
    let most = (1usize << bits) - 1;
    let mut n = first as usize & most;
    if n < most {
        return Some(n);
    }
    for shift in (0..28).step_by(7) {
        let (&b, rest) = bytes.split_first()?;
        *bytes = rest;
        n += (b as usize & 127) << shift;
        if b & 128 == 0 {
            return Some(n);
        }
    }
    None
}

fn put_text(out: &mut Vec<u8>, s: &str) {
    let bits: usize = s.bytes().map(|b| HUFFMAN[b as usize].1 as usize).sum();
    let packed = bits.div_ceil(8);
    if packed >= s.len() {
        put_number(out, 0, 7, s.len());
        out.extend(s.as_bytes());
        return;
    }
    put_number(out, 0x80, 7, packed);
    let (mut held, mut count) = (0u64, 0);
    for b in s.bytes() {
        let (code, len) = HUFFMAN[b as usize];
        held = held << len | code as u64;
        count += len as u32;
        while count >= 8 {
            count -= 8;
            out.push((held >> count) as u8);
        }
    }
    if count > 0 {
        // The rest of the last byte is the beginning of the end's code: ones.
        out.push((held << (8 - count)) as u8 | ((1u16 << (8 - count)) - 1) as u8);
    }
}

/// The Huffman code as a tree: where a 0 and a 1 lead, a node or (negative)
/// a byte.
fn tree() -> &'static Vec<[i32; 2]> {
    static TREE: OnceLock<Vec<[i32; 2]>> = OnceLock::new();
    TREE.get_or_init(|| {
        let mut nodes = vec![[0i32; 2]];
        for (byte, (code, len)) in HUFFMAN.iter().enumerate() {
            let mut at = 0;
            for i in (0..*len).rev() {
                let bit = (code >> i & 1) as usize;
                if i == 0 {
                    nodes[at][bit] = -(byte as i32) - 1;
                } else {
                    if nodes[at][bit] == 0 {
                        nodes.push([0; 2]);
                        nodes[at][bit] = nodes.len() as i32 - 1;
                    }
                    at = nodes[at][bit] as usize;
                }
            }
        }
        nodes
    })
}

fn unpack(bytes: &[u8]) -> Option<Vec<u8>> {
    let tree = tree();
    let mut out = Vec::with_capacity(bytes.len() * 2);
    let (mut at, mut depth, mut ones) = (0usize, 0, true);
    for b in bytes {
        for i in (0..8).rev() {
            let bit = (b >> i & 1) as usize;
            ones &= bit == 1;
            depth += 1;
            match tree[at][bit] {
                n if n < 0 => {
                    // The code for the end isn't text.
                    out.push(u8::try_from(-n - 1).ok()?);
                    (at, depth, ones) = (0, 0, true);
                }
                n => at = n as usize,
            }
        }
    }
    // What is left over is less than a byte, and only ones.
    (depth < 8 && ones).then_some(out)
}

fn take_text(bytes: &mut &[u8]) -> Option<String> {
    let packed = bytes.first()? & 0x80 != 0;
    let len = take_number(bytes, 7)?;
    let (text, rest) = bytes.split_at_checked(len)?;
    *bytes = rest;
    let text = if packed { unpack(text)? } else { text.to_vec() };
    // Header values are bytes; as with HTTP/1.1, each is a character.
    Some(match String::from_utf8(text) {
        Ok(s) => s,
        Err(e) => e.into_bytes().into_iter().map(char::from).collect(),
    })
}

pub struct Encoder {
    table: Table,
    /// The size to tell the server of before the next headers.
    resized: Option<usize>,
}

impl Encoder {
    pub fn new() -> Encoder {
        Encoder {
            table: Table {
                most: TABLE,
                ..Table::default()
            },
            resized: None,
        }
    }

    /// The server remembers at most so much.
    pub fn resize(&mut self, most: usize) {
        let most = most.min(TABLE);
        if most != self.table.most {
            self.table.most = most;
            self.table.shrink(most);
            self.resized = Some(most);
        }
    }

    pub fn encode(&mut self, headers: &[(&str, &str)]) -> Vec<u8> {
        let mut out = Vec::new();
        if let Some(n) = self.resized.take() {
            put_number(&mut out, 0x20, 5, n);
        }
        for &(name, value) in headers {
            let (whole, named) = self.table.find(name, value);
            if let Some(i) = whole {
                put_number(&mut out, 0x80, 7, i);
                continue;
            }
            // Passwords are never remembered, so that nobody can guess them
            // from the size of what is sent, and paths come once.
            let secret = matches!(name, "authorization" | "proxy-authorization")
                || (name == "cookie" && value.len() < 20);
            let once = matches!(name, ":path" | "content-length" | "if-none-match");
            let (first, bits) = match (secret, once) {
                (true, _) => (0x10, 4),
                (_, true) => (0x00, 4),
                _ => (0x40, 6),
            };
            put_number(&mut out, first, bits, named.unwrap_or(0));
            if named.is_none() {
                put_text(&mut out, name);
            }
            put_text(&mut out, value);
            if !secret && !once {
                self.table.add(name, value);
            }
        }
        out
    }
}

pub struct Decoder {
    table: Table,
}

impl Decoder {
    pub fn new() -> Decoder {
        Decoder {
            table: Table {
                most: TABLE,
                ..Table::default()
            },
        }
    }

    /// The headers in a block. `None` if it is broken: then so is the whole
    /// connection. Past `limit` bytes of text headers are left out, but still
    /// read, as the table must stay the same as the server's.
    pub fn decode(&mut self, mut bytes: &[u8], limit: usize) -> Option<(Vec<Header>, bool)> {
        let mut out: Vec<Header> = Vec::new();
        let mut size = 0;
        while let Some(&b) = bytes.first() {
            if b & 0xe0 == 0x20 {
                let most = take_number(&mut bytes, 5)?;
                if most > TABLE || !out.is_empty() {
                    return None;
                }
                self.table.most = most;
                self.table.shrink(most);
                continue;
            }
            let (name, value) = if b & 0x80 != 0 {
                let i = take_number(&mut bytes, 7)?;
                let (n, v) = self.table.get(i)?;
                (n.to_string(), v.to_string())
            } else {
                let remember = b & 0x40 != 0;
                let i = take_number(&mut bytes, if remember { 6 } else { 4 })?;
                let name = match i {
                    0 => take_text(&mut bytes)?,
                    i => self.table.get(i)?.0.to_string(),
                };
                let value = take_text(&mut bytes)?;
                if remember {
                    self.table.add(&name, &value);
                }
                (name, value)
            };
            size += name.len() + value.len() + EXTRA;
            if size <= limit {
                out.push((name, value));
            }
        }
        Some((out, size > limit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        let s: String = s.split_whitespace().collect();
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    }

    /// The examples of RFC 7541, C.4: requests with Huffman code.
    #[test]
    fn requests_as_in_the_standard() {
        let mut e = Encoder::new();
        let mut d = Decoder::new();
        let base = [
            (":method", "GET"),
            (":scheme", "http"),
            (":path", "/"),
            (":authority", "www.example.com"),
        ];
        let first = e.encode(&base);
        assert_eq!(first, hex("8286 8441 8cf1 e3c2 e5f2 3a6b a0ab 90f4 ff"));
        let mut second = base.to_vec();
        second.push(("cache-control", "no-cache"));
        let bytes = e.encode(&second);
        assert_eq!(bytes, hex("8286 84be 5886 a8eb 1064 9cbf"));
        for (bytes, n) in [(first, 4), (bytes, 5)] {
            let (got, over) = d.decode(&bytes, 10_000).unwrap();
            assert!(!over);
            let got: Vec<_> = got.iter().map(|(a, b)| (&**a, &**b)).collect();
            assert_eq!(got, second[..n]);
        }
    }

    /// C.6: answers with a table of 256 bytes, so that old entries go.
    #[test]
    fn answers_as_in_the_standard() {
        let mut d = Decoder::new();
        d.table.most = 256;
        let first = hex(
            "4882 6402 5885 aec3 771a 4b61 96d0 7abe 9410 54d4 44a8 2005 9504 0b81 66e0 82a6
             2d1b ff6e 919d 29ad 1718 63c7 8f0b 97c8 e9ae 82ae 43d3",
        );
        let (got, _) = d.decode(&first, 10_000).unwrap();
        assert_eq!(got[0], (":status".into(), "302".into()));
        assert_eq!(got[3].1, "https://www.example.com");
        let (got, _) = d.decode(&hex("4883 640e ffc1 c0bf"), 10_000).unwrap();
        assert_eq!(got[0].1, "307");
        assert_eq!(got[2].1, "Mon, 21 Oct 2013 20:13:21 GMT");
        assert_eq!(d.table.entries.len(), 4);
        assert_eq!(d.table.size, 222);
    }

    #[test]
    fn broken_blocks_are_refused() {
        for bad in [
            "ff",
            "80",
            "be",
            "40 85 aa",
            "7f ff ff ff ff ff ff ff",
            "3f e2 1f",
        ] {
            assert!(Decoder::new().decode(&hex(bad), 10_000).is_none(), "{bad}");
        }
        // A code that ends with a zero, and one with the code of the end.
        assert!(unpack(&[0xfe]).is_none());
        assert!(unpack(&[0xff; 5]).is_none());
        let every: Vec<u8> = (0..=255).collect();
        let text: String = every
            .iter()
            .map(|b| *b as char)
            .filter(char::is_ascii)
            .collect();
        let mut out = Vec::new();
        put_text(&mut out, &text);
        assert_eq!(take_text(&mut &out[..]).unwrap(), text);
    }

    #[test]
    fn long_headers_are_left_out_but_read() {
        let mut e = Encoder::new();
        let long = "x".repeat(500);
        let bytes = e.encode(&[("a", "1"), ("b", &long), ("c", "3")]);
        let (got, over) = Decoder::new().decode(&bytes, 100).unwrap();
        assert!(over);
        assert_eq!(got.len(), 1);
    }
}
