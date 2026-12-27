//! A small binary format for what the window and its rooms say to each other
//! over pipes (3.4). Each message is a frame: its length (4 bytes, little
//! endian) and as many bytes. Inside, values are written one after another
//! without names: numbers little endian, texts and lists after their length.
//!
//! What comes from a room is not trusted: reading never panics, lengths are
//! checked against what is left, and a frame can't be larger than
//! [`MAX_FRAME`].

use std::io::{Read, Write};
use std::sync::Arc;
use url::Url;

/// The largest frame either side accepts: a whole window's picture at a
/// high pixel density fits.
pub const MAX_FRAME: usize = 256 << 20;

/// A message could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireError(pub String);

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "bad message: {}", self.0)
    }
}

pub type WireResult<T> = Result<T, WireError>;

fn bad<T>(why: &str) -> WireResult<T> {
    Err(WireError(why.into()))
}

/// Where values are written.
#[derive(Default, Debug)]
pub struct Writer {
    pub bytes: Vec<u8>,
}

impl Writer {
    pub fn new() -> Writer {
        Writer::default()
    }
    pub fn put<T: Wire>(&mut self, v: &T) -> &mut Self {
        v.put(self);
        self
    }
    pub fn raw(&mut self, b: &[u8]) {
        self.bytes.extend_from_slice(b);
    }
}

/// Where values are read from.
pub struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { bytes, pos: 0 }
    }
    pub fn get<T: Wire>(&mut self) -> WireResult<T> {
        T::get(self)
    }
    pub fn take(&mut self, n: usize) -> WireResult<&'a [u8]> {
        let end = self.pos.checked_add(n).filter(|e| *e <= self.bytes.len());
        let Some(end) = end else {
            return bad("too short");
        };
        let out = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(out)
    }
    pub fn left(&self) -> usize {
        self.bytes.len() - self.pos
    }
    /// A length that can't be more than what is left, items being at least
    /// `each` bytes.
    fn len(&mut self, each: usize) -> WireResult<usize> {
        let n = u32::get(self)? as usize;
        if n.saturating_mul(each.max(1)) > self.left() {
            return bad("length past the end");
        }
        Ok(n)
    }
    /// All read, nothing left over.
    pub fn done(&self) -> WireResult<()> {
        if self.left() == 0 {
            Ok(())
        } else {
            bad("bytes left over")
        }
    }
}

/// A value that can be written and read again.
pub trait Wire: Sized {
    fn put(&self, w: &mut Writer);
    fn get(r: &mut Reader) -> WireResult<Self>;
}

/// A whole message as one frame's bytes.
pub fn to_bytes<T: Wire>(v: &T) -> Vec<u8> {
    let mut w = Writer::new();
    v.put(&mut w);
    w.bytes
}

/// A whole frame's bytes as one message.
pub fn from_bytes<T: Wire>(b: &[u8]) -> WireResult<T> {
    let mut r = Reader::new(b);
    let v = T::get(&mut r)?;
    r.done()?;
    Ok(v)
}

/// Send one frame.
pub fn write_frame(out: &mut dyn Write, bytes: &[u8]) -> std::io::Result<()> {
    if bytes.len() > MAX_FRAME {
        return Err(std::io::Error::other("message too large"));
    }
    out.write_all(&(bytes.len() as u32).to_le_bytes())?;
    out.write_all(bytes)?;
    out.flush()
}

/// Wait for one frame; `None` at the end of the stream.
pub fn read_frame(input: &mut dyn Read) -> std::io::Result<Option<Vec<u8>>> {
    let mut n = [0u8; 4];
    let mut got = 0;
    while got < 4 {
        match input.read(&mut n[got..])? {
            0 if got == 0 => return Ok(None),
            0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            k => got += k,
        }
    }
    let n = u32::from_le_bytes(n) as usize;
    if n > MAX_FRAME {
        return Err(std::io::Error::other("message too large"));
    }
    let mut buf = vec![0u8; n];
    input.read_exact(&mut buf)?;
    Ok(Some(buf))
}

macro_rules! numbers {
    ($($t:ty),*) => {$(
        impl Wire for $t {
            fn put(&self, w: &mut Writer) {
                w.raw(&self.to_le_bytes());
            }
            fn get(r: &mut Reader) -> WireResult<Self> {
                let b = r.take(std::mem::size_of::<$t>())?;
                Ok(<$t>::from_le_bytes(b.try_into().map_err(|_| WireError("number".into()))?))
            }
        }
    )*};
}
numbers!(u8, u16, u32, u64, i32, i64, f32, f64);

impl Wire for usize {
    fn put(&self, w: &mut Writer) {
        (*self as u64).put(w)
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        usize::try_from(u64::get(r)?).map_err(|_| WireError("size".into()))
    }
}

impl Wire for bool {
    fn put(&self, w: &mut Writer) {
        (*self as u8).put(w)
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        match u8::get(r)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => bad("bool"),
        }
    }
}

impl Wire for String {
    fn put(&self, w: &mut Writer) {
        (self.len() as u32).put(w);
        w.raw(self.as_bytes());
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        let n = r.len(1)?;
        let b = r.take(n)?;
        String::from_utf8(b.to_vec()).map_err(|_| WireError("text".into()))
    }
}

impl Wire for Arc<str> {
    fn put(&self, w: &mut Writer) {
        (self.len() as u32).put(w);
        w.raw(self.as_bytes());
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        Ok(String::get(r)?.into())
    }
}

/// Bytes go as one block, not one by one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bytes(pub Vec<u8>);

impl Wire for Bytes {
    fn put(&self, w: &mut Writer) {
        (self.0.len() as u32).put(w);
        w.raw(&self.0);
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        let n = r.len(1)?;
        Ok(Bytes(r.take(n)?.to_vec()))
    }
}

impl<T: Wire> Wire for Vec<T> {
    fn put(&self, w: &mut Writer) {
        (self.len() as u32).put(w);
        for v in self {
            v.put(w);
        }
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        let n = r.len(1)?;
        let mut out = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            out.push(T::get(r)?);
        }
        Ok(out)
    }
}

impl<T: Wire> Wire for Option<T> {
    fn put(&self, w: &mut Writer) {
        match self {
            None => 0u8.put(w),
            Some(v) => {
                1u8.put(w);
                v.put(w);
            }
        }
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        match u8::get(r)? {
            0 => Ok(None),
            1 => Ok(Some(T::get(r)?)),
            _ => bad("option"),
        }
    }
}

impl<T: Wire> Wire for Box<T> {
    fn put(&self, w: &mut Writer) {
        (**self).put(w)
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        Ok(Box::new(T::get(r)?))
    }
}

impl<A: Wire, B: Wire> Wire for (A, B) {
    fn put(&self, w: &mut Writer) {
        self.0.put(w);
        self.1.put(w);
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        Ok((A::get(r)?, B::get(r)?))
    }
}

impl<A: Wire, B: Wire, C: Wire, D: Wire> Wire for (A, B, C, D) {
    fn put(&self, w: &mut Writer) {
        self.0.put(w);
        self.1.put(w);
        self.2.put(w);
        self.3.put(w);
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        Ok((A::get(r)?, B::get(r)?, C::get(r)?, D::get(r)?))
    }
}

impl<A: Wire, B: Wire, C: Wire> Wire for (A, B, C) {
    fn put(&self, w: &mut Writer) {
        self.0.put(w);
        self.1.put(w);
        self.2.put(w);
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        Ok((A::get(r)?, B::get(r)?, C::get(r)?))
    }
}

impl Wire for Url {
    fn put(&self, w: &mut Writer) {
        self.as_str().to_string().put(w)
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        Url::parse(&String::get(r)?).map_err(|_| WireError("address".into()))
    }
}

/// Write the fields of a struct in order, and read them back in the same
/// order: `wire_struct!(Point { x, y });`
#[macro_export]
macro_rules! wire_struct {
    ($t:ident { $($f:ident),* $(,)? }) => {
        impl $crate::wire::Wire for $t {
            fn put(&self, w: &mut $crate::wire::Writer) {
                $( $crate::wire::Wire::put(&self.$f, w); )*
            }
            fn get(r: &mut $crate::wire::Reader) -> $crate::wire::WireResult<Self> {
                Ok($t { $( $f: r.get()?, )* })
            }
        }
    };
}

/// An enum whose variants carry named fields or none:
/// `wire_enum!(Shape { Dot {}, Line { from, to } });`
#[macro_export]
macro_rules! wire_enum {
    ($t:ident { $($v:ident { $($f:ident),* $(,)? }),* $(,)? }) => {
        impl $crate::wire::Wire for $t {
            #[allow(unused_assignments, unused_variables)]
            fn put(&self, w: &mut $crate::wire::Writer) {
                let mut tag: u16 = 0;
                $(
                    if let $t::$v { $($f),* } = self {
                        $crate::wire::Wire::put(&tag, w);
                        $( $crate::wire::Wire::put($f, w); )*
                        return;
                    }
                    tag += 1;
                )*
                // Every variant has to be listed: a missing one doesn't
                // build.
                match self {
                    $( $t::$v { .. } => unreachable!(), )*
                }
            }
            #[allow(unused_assignments)]
            fn get(r: &mut $crate::wire::Reader) -> $crate::wire::WireResult<Self> {
                let want: u16 = r.get()?;
                let mut tag: u16 = 0;
                $(
                    if want == tag {
                        return Ok($t::$v { $( $f: r.get()?, )* });
                    }
                    tag += 1;
                )*
                Err($crate::wire::WireError(format!("unknown {} {}", stringify!($t), want)))
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq)]
    struct P {
        a: u32,
        b: String,
        c: Option<Vec<u8>>,
    }
    wire_struct!(P { a, b, c });

    #[derive(Debug, PartialEq)]
    enum E {
        One {},
        Two { x: f32, u: Url },
    }
    wire_enum!(E {
        One {},
        Two { x, u }
    });

    #[test]
    fn values_come_back_as_they_were() {
        let p = P {
            a: 7,
            b: "wört".into(),
            c: Some(vec![1, 2, 3]),
        };
        assert_eq!(from_bytes::<P>(&to_bytes(&p)).unwrap(), p);
        let e = E::Two {
            x: 1.5,
            u: Url::parse("https://a.example/x").unwrap(),
        };
        assert_eq!(from_bytes::<E>(&to_bytes(&e)).unwrap(), e);
        assert_eq!(from_bytes::<E>(&to_bytes(&E::One {})).unwrap(), E::One {});
    }

    #[test]
    fn bad_input_is_refused_not_believed() {
        // A list that says it is longer than the message.
        let mut w = Writer::new();
        w.put(&u32::MAX);
        assert!(from_bytes::<Vec<u64>>(&w.bytes).is_err());
        assert!(from_bytes::<String>(&[5, 0, 0, 0, b'a']).is_err());
        assert!(from_bytes::<bool>(&[2]).is_err());
        assert!(from_bytes::<E>(&[9, 0]).is_err());
        // Too much is as wrong as too little.
        assert!(from_bytes::<u8>(&[1, 2]).is_err());
        // Random bytes never panic.
        let mut seed = 12345u64;
        for _ in 0..2000 {
            let n = (seed % 40) as usize;
            let bytes: Vec<u8> = (0..n)
                .map(|_| {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    (seed >> 33) as u8
                })
                .collect();
            let _ = from_bytes::<P>(&bytes);
            let _ = from_bytes::<E>(&bytes);
        }
    }

    #[test]
    fn frames_round_trip_and_large_ones_are_refused() {
        let mut out = Vec::new();
        write_frame(&mut out, b"hello").unwrap();
        write_frame(&mut out, b"").unwrap();
        let mut input = out.as_slice();
        assert_eq!(read_frame(&mut input).unwrap().unwrap(), b"hello");
        assert_eq!(read_frame(&mut input).unwrap().unwrap(), b"");
        assert!(read_frame(&mut input).unwrap().is_none());
        let huge = ((MAX_FRAME + 1) as u32).to_le_bytes();
        assert!(read_frame(&mut huge.as_slice()).is_err());
    }
}

// What a room tells the window of a page for screen readers (3.8).
impl Wire for coggg_engine::access::Role {
    fn put(&self, w: &mut Writer) {
        (*self as u8).put(w)
    }
    fn get(r: &mut Reader) -> WireResult<Self> {
        Ok(coggg_engine::access::Role::from_number(u8::get(r)?))
    }
}

mod access {
    use coggg_engine::access::AccessNode;
    crate::wire_struct!(AccessNode {
        id,
        role,
        name,
        value,
        description,
        bounds,
        children,
        states,
        level,
        live,
        url,
        range,
        placeholder
    });
}
