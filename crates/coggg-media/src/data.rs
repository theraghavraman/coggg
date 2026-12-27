//! The part of a file that is there so far, and careful reading from it.

use std::collections::BTreeMap;
use std::ops::Range;

/// Why reading a file can't go on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    /// These bytes have to come first. The end is a guess at what is of use.
    Need(Range<u64>),
    /// The file isn't what it says it is.
    Broken(&'static str),
}

pub type Read<T> = Result<T, Stop>;

const BLOCK: u64 = 1 << 16;

/// A file of which only some parts have been loaded.
#[derive(Default)]
pub struct Data {
    blocks: BTreeMap<u64, Box<[u8]>>,
    /// What is loaded, in order and apart from each other.
    have: Vec<Range<u64>>,
    /// How long the file is, once the server has said so or it ended.
    pub size: Option<u64>,
}

impl Data {
    pub fn new() -> Data {
        Data::default()
    }

    /// A file that is there as a whole.
    pub fn whole(bytes: &[u8]) -> Data {
        let mut d = Data::new();
        d.put(0, bytes);
        d.size = Some(bytes.len() as u64);
        d
    }

    pub fn put(&mut self, at: u64, bytes: &[u8]) {
        if bytes.is_empty() || at.checked_add(bytes.len() as u64).is_none() {
            return;
        }
        let (mut from, mut rest) = (at, bytes);
        while !rest.is_empty() {
            let (n, i) = (from / BLOCK, (from % BLOCK) as usize);
            let len = rest.len().min(BLOCK as usize - i);
            let block = self
                .blocks
                .entry(n)
                .or_insert_with(|| vec![0; BLOCK as usize].into());
            block[i..i + len].copy_from_slice(&rest[..len]);
            (from, rest) = (from + len as u64, &rest[len..]);
        }
        let mut new = at..from;
        self.have.retain(|r| {
            let apart = r.end < new.start || r.start > new.end;
            if !apart {
                new = new.start.min(r.start)..new.end.max(r.end);
            }
            apart
        });
        let i = self.have.partition_point(|r| r.start < new.start);
        self.have.insert(i, new);
    }

    /// Give up what lies before `at` or from `to` on, in whole blocks.
    pub fn keep(&mut self, at: u64, to: u64) {
        let (first, last) = (at / BLOCK, to.div_ceil(BLOCK));
        self.blocks.retain(|n, _| (first..last).contains(n));
        let (from, end) = (first * BLOCK, last.saturating_mul(BLOCK));
        for r in &mut self.have {
            *r = r.start.max(from)..r.end.min(end);
        }
        self.have.retain(|r| r.start < r.end);
    }

    /// The parts that are loaded.
    pub fn have(&self) -> &[Range<u64>] {
        &self.have
    }

    /// How far it is loaded from `at` on without a gap.
    pub fn until(&self, at: u64) -> u64 {
        let r = self.have.iter().find(|r| r.contains(&at));
        r.map_or(at, |r| r.end)
    }

    pub fn is_whole(&self) -> bool {
        self.size.is_some_and(|s| self.until(0) >= s)
    }

    pub fn has(&self, r: Range<u64>) -> bool {
        r.is_empty() || self.until(r.start) >= r.end
    }

    /// `len` bytes from `at` on.
    pub fn get(&self, at: u64, len: usize) -> Read<Vec<u8>> {
        let end = at.checked_add(len as u64).ok_or(Stop::Broken("a place"))?;
        if self.size.is_some_and(|s| end > s) {
            return Err(Stop::Broken("the file ends too soon"));
        }
        let there = self.until(at);
        if there < end {
            return Err(Stop::Need(there..end));
        }
        let mut out = Vec::with_capacity(len);
        let mut from = at;
        while from < end {
            let i = (from % BLOCK) as usize;
            let n = (end - from).min(BLOCK - i as u64) as usize;
            let block = self.blocks.get(&(from / BLOCK));
            let block = block.ok_or(Stop::Need(from..end))?;
            out.extend_from_slice(&block[i..i + n]);
            from += n as u64;
        }
        Ok(out)
    }

    /// Up to `len` bytes: fewer where the file ends.
    pub fn peek(&self, at: u64, len: usize) -> Read<Vec<u8>> {
        let len = match self.size {
            Some(s) => (len as u64).min(s.saturating_sub(at)) as usize,
            None => len,
        };
        self.get(at, len)
    }

    /// Whether the file has ended at `at`.
    pub fn ends(&self, at: u64) -> bool {
        self.size.is_some_and(|s| at >= s)
    }
}

/// Bytes that are read one after the other. Nothing is read past the end.
#[derive(Clone, Copy)]
pub struct Bytes<'a> {
    pub rest: &'a [u8],
}

impl<'a> Bytes<'a> {
    pub fn new(rest: &'a [u8]) -> Bytes<'a> {
        Bytes { rest }
    }

    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.rest.split_at_checked(n)?;
        self.rest = b;
        Some(a)
    }

    /// A number of `n` bytes (8 at most), the largest first.
    pub fn be(&mut self, n: usize) -> Option<u64> {
        let b = self.take(n)?;
        Some(b.iter().fold(0, |v, b| v << 8 | u64::from(*b)))
    }

    /// The same with the smallest first.
    pub fn le(&mut self, n: usize) -> Option<u64> {
        let b = self.take(n)?;
        Some(b.iter().rev().fold(0, |v, b| v << 8 | u64::from(*b)))
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.be(1).map(|v| v as u8)
    }

    pub fn u16(&mut self) -> Option<u16> {
        self.be(2).map(|v| v as u16)
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.be(4).map(|v| v as u32)
    }

    pub fn u64(&mut self) -> Option<u64> {
        self.be(8)
    }

    pub fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }
}

/// Bits that are read one after the other, the highest of a byte first.
pub struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Bits<'a> {
    pub fn new(bytes: &'a [u8]) -> Bits<'a> {
        Bits { bytes, at: 0 }
    }

    pub fn get(&mut self, n: usize) -> Option<u32> {
        let mut v = 0;
        for _ in 0..n {
            let b = self.bytes.get(self.at / 8)? >> (7 - self.at % 8) & 1;
            v = v << 1 | u32::from(b);
            self.at += 1;
        }
        Some(v)
    }

    /// Whole bytes that have been begun.
    pub fn used(&self) -> usize {
        self.at.div_ceil(8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_grow_together() {
        let mut d = Data::new();
        d.put(100, &[1; 50]);
        d.put(200, &[2; 50]);
        assert_eq!(d.have(), [100..150, 200..250]);
        assert_eq!(d.get(140, 20), Err(Stop::Need(150..160)));
        d.put(140, &[3; 60]);
        assert_eq!(d.have(), std::slice::from_ref(&(100..250)));
        assert_eq!(d.get(138, 4), Ok(vec![1, 1, 3, 3]));
        assert_eq!(d.get(0, 4), Err(Stop::Need(0..4)));
        d.size = Some(250);
        assert_eq!(d.peek(248, 10), Ok(vec![2, 2]));
        assert!(matches!(d.get(248, 10), Err(Stop::Broken(_))));
    }

    #[test]
    fn blocks_are_crossed_and_given_up() {
        let bytes: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let mut d = Data::whole(&bytes);
        assert!(d.is_whole());
        assert_eq!(d.get(65_000, 80_000).unwrap(), &bytes[65_000..145_000]);
        d.keep(140_000, 200_000);
        assert_eq!(d.have(), std::slice::from_ref(&(131_072..262_144)));
        assert!(d.get(0, 1).is_err() && d.get(131_072, 1).is_ok());
    }

    #[test]
    fn nothing_is_read_past_the_end() {
        let mut b = Bytes::new(&[1, 2, 3]);
        assert_eq!(
            (b.u16(), b.u16(), b.u8(), b.u8()),
            (Some(258), None, Some(3), None)
        );
        let mut b = Bits::new(&[0b1010_0000]);
        assert_eq!((b.get(3), b.get(5), b.get(1)), (Some(5), Some(0), None));
        assert!(Data::new().get(u64::MAX, 5).is_err());
    }
}
