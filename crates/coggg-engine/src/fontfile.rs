//! The font files of the computer. Only what is needed of one is read: a file
//! can have 70 MB, for a dozen fonts.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Characters from the first to the last of each pair, in order.
pub type Ranges = Vec<(u32, u32)>;

/// Tables without which it isn't a font.
const NEEDED: [&[u8; 4]; 3] = [b"head", b"hhea", b"maxp"];

/// What else measuring, shaping and drawing letters goes by.
const USED: [&[u8; 4]; 27] = [
    b"cmap", b"glyf", b"loca", b"CFF ", b"CFF2", b"VORG", b"hmtx", b"vhea", b"vmtx", b"OS/2",
    b"name", b"post", b"kern", b"kerx", b"morx", b"mort", b"feat", b"trak", b"ankr", b"GDEF",
    b"GSUB", b"GPOS", b"fvar", b"avar", b"gvar", b"HVAR", b"MVAR",
];

/// Larger tables are damaged.
const MOST: u32 = 128 << 20;

/// A part of a font: its name, where it begins and how long it is.
struct Table([u8; 16]);

impl Table {
    fn number(&self, i: usize) -> u32 {
        self.0[i..]
            .first_chunk()
            .map_or(0, |b| u32::from_be_bytes(*b))
    }
    fn is(&self, name: &[u8; 4]) -> bool {
        self.0.starts_with(name)
    }
}

fn part(file: &mut (impl Read + Seek), at: u32, n: u32) -> Option<Vec<u8>> {
    if n > MOST {
        return None;
    }
    file.seek(SeekFrom::Start(u64::from(at))).ok()?;
    let mut b = Vec::with_capacity(n.min(1 << 20) as usize);
    let got = file.by_ref().take(u64::from(n)).read_to_end(&mut b).ok()?;
    (got == n as usize).then_some(b)
}

/// Where each font in the file begins.
fn begins(file: &mut (impl Read + Seek)) -> Option<Vec<u32>> {
    let head = part(file, 0, 12)?;
    if !head.starts_with(b"ttcf") {
        return Some(vec![0]);
    }
    let n = u32::from_be_bytes(*head[8..].first_chunk()?).min(16);
    let list = part(file, 12, n * 4)?;
    let all = list.as_chunks::<4>().0.iter();
    Some(all.map(|b| u32::from_be_bytes(*b)).collect())
}

/// What kind of font begins there, and its tables.
fn tables(file: &mut (impl Read + Seek), at: u32) -> Option<([u8; 4], Vec<Table>)> {
    let head = part(file, at, 12)?;
    let n = u16::from_be_bytes([head[4], head[5]]);
    let list = part(file, at.checked_add(12)?, u32::from(n) * 16)?;
    let list = list.as_chunks::<16>().0.iter().map(|t| Table(*t));
    let all: Vec<Table> = list.collect();
    let whole = NEEDED.iter().all(|n| all.iter().any(|t| t.is(n)));
    whole.then_some((*head.first_chunk()?, all))
}

/// Whether the lists of characters in a `cmap` table are as long as they can
/// be. A damaged one can go from 0 to four billion.
fn is_sane(cmap: &[u8]) -> bool {
    let word = |at: usize| {
        let b = cmap.get(at..)?.first_chunk()?;
        Some(u32::from_be_bytes(*b) as usize)
    };
    let half = |at: usize| Some(word(at)? >> 16);
    let list = |i: usize| -> Option<bool> {
        let at = word(4 + i * 8 + 4)?;
        if !matches!(half(at)?, 12 | 13) {
            return Some(true);
        }
        let mut sum = 0;
        for g in 0..word(at + 12)? {
            // Those that are cut off aren't read.
            let Some(end) = word(at + 20 + g * 12) else {
                break;
            };
            sum += (end + 1).saturating_sub(word(at + 16 + g * 12)?);
            if sum > 0x11_0000 {
                return Some(false);
            }
        }
        Some(true)
    };
    (0..half(2).unwrap_or(0)).all(|i| list(i).unwrap_or(true))
}

fn ranges_of(cmap: ttf_parser::cmap::Table) -> Ranges {
    let mut cps: Vec<u32> = Vec::new();
    for st in cmap.subtables {
        if st.is_unicode() {
            st.codepoints(|cp| cps.push(cp));
        }
    }
    cps.sort_unstable();
    cps.dedup();
    let mut ranges = Ranges::new();
    for cp in cps {
        match ranges.last_mut() {
            Some(r) if r.1 + 1 == cp => r.1 = cp,
            _ => ranges.push((cp, cp)),
        }
    }
    ranges
}

fn coverage_in(file: &mut (impl Read + Seek)) -> Option<Vec<(u32, Ranges)>> {
    let begins = begins(file)?;
    let mut one = |at: u32| -> Option<Ranges> {
        let (_, all) = tables(file, at)?;
        let cmap = all.iter().find(|t| t.is(b"cmap"));
        let cmap = cmap.and_then(|t| part(file, t.number(8), t.number(12)));
        let cmap = cmap.as_deref().filter(|c| is_sane(c));
        let cmap = cmap.and_then(ttf_parser::cmap::Table::parse);
        Some(cmap.map(ranges_of).unwrap_or_default())
    };
    let all = (0..).zip(begins);
    Some(all.filter_map(|(i, at)| Some((i, one(at)?))).collect())
}

fn font_in(file: &mut (impl Read + Seek), index: u32) -> Option<Vec<u8>> {
    let at = *begins(file)?.get(index as usize)?;
    let (kind, mut all) = tables(file, at)?;
    all.retain(|t| NEEDED.iter().chain(&USED).any(|n| t.is(n)));
    let mut out = kind.to_vec();
    out.extend((all.len() as u16).to_be_bytes());
    // Numbers that help to search the list; nobody here goes by them.
    out.extend([0; 6]);
    out.resize(12 + 16 * all.len(), 0);
    for (i, t) in all.iter_mut().enumerate() {
        // A damaged one is as good as none.
        let b = part(file, t.number(8), t.number(12)).unwrap_or_default();
        let to = u32::try_from(out.len()).ok()?;
        t.0[8..12].copy_from_slice(&to.to_be_bytes());
        t.0[12..].copy_from_slice(&(b.len() as u32).to_be_bytes());
        out[12 + 16 * i..][..16].copy_from_slice(&t.0);
        out.extend(b);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Some(out)
}

/// Which characters the fonts in a file have, by their number in it. Each
/// file is looked at once.
pub fn coverage(path: &Path) -> Vec<(u32, Ranges)> {
    type Known = HashMap<PathBuf, Vec<(u32, Ranges)>>;
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let known = known.get_or_insert_default();
    if let Some(c) = known.get(path) {
        return c.clone();
    }
    let file = File::open(path).ok();
    let all = file.and_then(|mut f| coverage_in(&mut f));
    let all = all.unwrap_or_default();
    known.insert(path.to_path_buf(), all.clone());
    all
}

/// One of the fonts in a file, as a file of its own, without what is only
/// for others or for printing.
pub fn font(path: &Path, index: u32) -> Option<Vec<u8>> {
    font_in(&mut File::open(path).ok()?, index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::face::Letters;
    use crate::shape::Bytes;
    use crate::text::BUNDLED;
    use std::io::Cursor;

    /// A file with two fonts, the first of which is damaged.
    fn two(font: &[u8]) -> Vec<u8> {
        let mut all = b"ttcf\0\x01\0\0\0\0\0\x02\0\0\x01\0\0\0\x02\0".to_vec();
        all.resize(512, 0);
        all.extend_from_slice(font);
        for i in 0..usize::from(font[5]) {
            let at = 512 + 12 + i * 16 + 8;
            let moved = u32::from_be_bytes(*all[at..].first_chunk().unwrap()) + 512;
            all[at..at + 4].copy_from_slice(&moved.to_be_bytes());
        }
        all
    }

    #[test]
    fn what_a_font_has_is_read_from_its_tables() {
        let has = |all: &[(u32, Ranges)], i: usize, c: char| {
            let c = c as u32;
            all[i].1.iter().any(|r| r.0 <= c && c <= r.1)
        };
        let read = |b: &[u8]| coverage_in(&mut Cursor::new(b));
        let one = read(BUNDLED[0]).unwrap();
        assert!(one.len() == 1 && has(&one, 0, 'A') && has(&one, 0, 'Ж'));
        assert!(!has(&one, 0, '你'));
        let two = read(&two(BUNDLED[0])).unwrap();
        assert!(two.len() == 1 && two[0].0 == 1 && has(&two, 0, 'A'));
        assert!(read(b"no font").is_none());
        assert_eq!(read(&BUNDLED[0][..100]).unwrap().len(), 0);
    }

    #[test]
    fn a_damaged_list_of_characters_is_none() {
        let cmap = |groups: &[(u32, u32)]| {
            let mut b = vec![0, 0, 0, 1, 0, 3, 0, 10, 0, 0, 0, 12, 0, 12, 0, 0];
            b.extend((16 + 12 * groups.len() as u32).to_be_bytes());
            b.extend([0; 4]);
            b.extend((groups.len() as u32).to_be_bytes());
            for g in groups {
                b.extend([g.0, g.1, 1].iter().flat_map(|n| n.to_be_bytes()));
            }
            b
        };
        let read = |b: &[u8]| ttf_parser::cmap::Table::parse(b).map(ranges_of);
        let fine = cmap(&[(65, 90), (0x4e00, 0x9fff)]);
        assert!(is_sane(&fine));
        assert_eq!(read(&fine), Some(vec![(65, 90), (0x4e00, 0x9fff)]));
        assert!(!is_sane(&cmap(&[(65, 90), (100, u32::MAX)])));
        assert!(!is_sane(&cmap(&[(0, 0x10_ffff), (0, 0x10_ffff)])));
        // Backwards, cut off, and nothing.
        assert!(is_sane(&cmap(&[(90, 65)])));
        assert!(is_sane(&fine[..30]) && is_sane(&[]));
    }

    #[test]
    fn a_font_is_taken_out_of_its_file() {
        let whole = Letters::new(Bytes::Built(BUNDLED[0]), 0).unwrap();
        let file = two(BUNDLED[0]);
        assert!(font_in(&mut Cursor::new(&file), 0).is_none());
        assert!(font_in(&mut Cursor::new(&file), 2).is_none());
        let own = font_in(&mut Cursor::new(&file), 1).unwrap();
        // What tells old printers how to set it is left out.
        assert!(own.len() < BUNDLED[0].len());
        let own = Letters::new(Bytes::File(own.into()), 0).unwrap();
        for c in ['A', 'é', 'Ж'] {
            let g = whole.lookup_glyph_index(c);
            assert_eq!(own.lookup_glyph_index(c), g);
            assert_eq!(own.advance(c), whole.advance(c));
            assert_eq!(own.outline(g), whole.outline(g));
        }
        assert_eq!(own.kern('A', 'V'), whole.kern('A', 'V'));
        assert_eq!(own.heights(), whole.heights());
        // Part of the file is missing.
        let half = font_in(&mut Cursor::new(&file[..file.len() / 2]), 1).unwrap();
        assert!(half.len() < file.len() / 2);
        assert!(font_in(&mut Cursor::new(&file[..600]), 1).is_none());
    }
}
