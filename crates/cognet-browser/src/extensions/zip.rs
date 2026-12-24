//! The files in a `.zip`, or a `.crx`, which is one with something before.

use flate2::read::DeflateDecoder;
use std::io::Read;

const MOST_FILES: usize = 20_000;
const MOST_BYTES: usize = 256 << 20;

pub struct Archive {
    pub files: Vec<(String, Vec<u8>)>,
    /// What a `.crx` says its name is.
    pub id: Option<[u8; 16]>,
}

fn word(b: &[u8], at: usize, n: usize) -> Result<usize, String> {
    let b = b.get(at..at + n).ok_or("the file is cut short")?;
    Ok(b.iter().rev().fold(0, |a, b| a << 8 | *b as usize))
}

/// A field of a message in the way of protocol buffers.
fn field(mut b: &[u8], wanted: u64) -> Option<&[u8]> {
    fn number(b: &mut &[u8]) -> Option<u64> {
        let mut v = 0;
        for i in 0..10 {
            let (first, rest) = b.split_first()?;
            *b = rest;
            v |= ((first & 127) as u64) << (7 * i);
            if first & 128 == 0 {
                return Some(v);
            }
        }
        None
    }
    while !b.is_empty() {
        let key = number(&mut b)?;
        if key & 7 != 2 {
            return None;
        }
        let n = number(&mut b)? as usize;
        let v = b.get(..n)?;
        b = &b[n..];
        if key >> 3 == wanted {
            return Some(v);
        }
    }
    None
}

/// Whether a file's name leads anywhere but into the archive's own folder.
fn is_safe(name: &str) -> bool {
    !name.starts_with('/')
        && !name.contains(['\\', ':', '\0'])
        && name.split('/').all(|p| p != "..")
}

pub fn open(b: &[u8]) -> Result<Archive, String> {
    let (mut b, mut id) = (b, None);
    if b.starts_with(b"Cr24") {
        let from = match word(b, 4, 4)? {
            2 => 16 + word(b, 8, 4)? + word(b, 12, 4)?,
            3 => {
                let n = word(b, 8, 4)?;
                let head = b.get(12..12 + n).ok_or("the file is cut short")?;
                let signed = field(head, 10000).and_then(|s| field(s, 1));
                id = signed.and_then(|s| s.try_into().ok());
                12 + n
            }
            _ => return Err("this kind of .crx file is not known".into()),
        };
        b = b.get(from..).ok_or("the file is cut short")?;
    }
    // The list of files is at the end, before a remark of any length.
    let last = b.len().saturating_sub(22);
    let first = last.saturating_sub(65_535);
    let end = (first..=last)
        .rev()
        .find(|i| b[*i..].starts_with(b"PK\x05\x06"));
    let end = end.ok_or("this is not a .zip or .crx file")?;
    let (count, mut at) = (word(b, end + 10, 2)?, word(b, end + 16, 4)?);
    if count > MOST_FILES {
        return Err("it has too many files".into());
    }
    let mut files = Vec::new();
    let mut total = 0;
    for _ in 0..count {
        if !b.get(at..).is_some_and(|b| b.starts_with(b"PK\x01\x02")) {
            return Err("the list of files is broken".into());
        }
        let (flags, how) = (word(b, at + 8, 2)?, word(b, at + 10, 2)?);
        let (packed, size) = (word(b, at + 20, 4)?, word(b, at + 24, 4)?);
        let [n, extra, remark] = [28, 30, 32].map(|k| word(b, at + k, 2).unwrap_or(0));
        let head = word(b, at + 42, 4)?;
        let name = b.get(at + 46..at + 46 + n).ok_or("the file is cut short")?;
        let name = String::from_utf8_lossy(name).into_owned();
        at += 46 + n + extra + remark;
        if name.ends_with('/') {
            continue;
        }
        if !is_safe(&name) {
            return Err(format!("the file name {name:?} leads out of the archive"));
        }
        if flags & 1 != 0 {
            return Err("it needs a password".into());
        }
        total += size;
        if total > MOST_BYTES {
            return Err("it is too large".into());
        }
        let from = head + 30 + word(b, head + 26, 2)? + word(b, head + 28, 2)?;
        let data = b.get(from..from + packed).ok_or("the file is cut short")?;
        let mut out = Vec::with_capacity(size.min(1 << 20));
        match how {
            0 => out.extend_from_slice(data),
            8 => {
                let r = DeflateDecoder::new(data).take(size as u64 + 1);
                { r }
                    .read_to_end(&mut out)
                    .map_err(|e| format!("{name} is broken: {e}"))?;
            }
            _ => return Err(format!("{name} is packed in a way that is not known")),
        }
        if out.len() != size {
            return Err(format!("{name} is broken"));
        }
        files.push((name, out));
    }
    Ok(Archive { files, id })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A `.zip` of these files, not packed.
    pub fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut out, mut list) = (Vec::new(), Vec::new());
        for (name, data) in files {
            let at = out.len() as u32;
            let mut both = vec![0u8; 22];
            both[0] = 20;
            let size = (data.len() as u32).to_le_bytes();
            both[14..18].copy_from_slice(&size);
            both[18..22].copy_from_slice(&size);
            let mut head = both.clone();
            head.extend((name.len() as u16).to_le_bytes());
            head.extend([0, 0]);
            out.extend(b"PK\x03\x04");
            out.extend(&head);
            out.extend(name.as_bytes());
            out.extend(*data);
            list.extend(b"PK\x01\x02\x14\x00");
            list.extend(&head);
            list.extend([0; 10]);
            list.extend(at.to_le_bytes());
            list.extend(name.as_bytes());
        }
        let at = out.len() as u32;
        let n = (files.len() as u16).to_le_bytes();
        let size = (list.len() as u32).to_le_bytes();
        out.extend(list);
        out.extend(b"PK\x05\x06\0\0\0\0");
        out.extend(n);
        out.extend(n);
        out.extend(size);
        out.extend(at.to_le_bytes());
        out.extend([0, 0]);
        out
    }

    #[test]
    fn files_come_out_as_they_went_in() {
        let z = zip(&[("a.txt", b"one"), ("dir/b.js", b"two two")]);
        let a = open(&z).unwrap();
        assert_eq!(a.files.len(), 2);
        assert_eq!(a.files[1], ("dir/b.js".into(), b"two two".to_vec()));
        for n in 0..z.len() {
            let _ = open(&z[..n]);
        }
        for i in 0..z.len() {
            let mut bad = z.clone();
            bad[i] ^= 0x55;
            let _ = open(&bad);
        }
        assert!(open(&zip(&[("../x", b"")])).is_err());
        assert!(open(&zip(&[("c:\\x", b"")])).is_err());
    }
}
