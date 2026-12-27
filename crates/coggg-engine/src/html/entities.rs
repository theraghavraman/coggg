//! Character references: `&amp;`, `&eacute`, `&#8217;`.

use super::entity_table::TABLE;

/// The longest name that `text` begins with, and what it stands for. The
/// name has its semicolon if it was written with one.
pub fn longest(text: &str) -> Option<(&'static str, &'static str)> {
    let ends = |c: char| !c.is_ascii_alphanumeric();
    let end = match text.find(ends) {
        Some(i) if text[i..].starts_with(';') => i + 1,
        Some(i) => i,
        None => text.len(),
    };
    let mut run = &text[..end];
    // What `run` begins with comes before it in the table. If the nearest
    // one before it isn't that, only what the two share can still fit.
    loop {
        let after = TABLE.partition_point(|(n, _)| *n <= run);
        let found = TABLE[..after].last()?;
        let same = shared(found.0, run);
        if same == found.0.len() {
            return Some(*found);
        }
        run = &run[..same];
    }
}

/// How many letters two names begin with that are the same.
fn shared(a: &str, b: &str) -> usize {
    a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b).count()
}

/// The character with this number, as the standard mends wrong ones.
pub fn numbered(n: u32) -> char {
    match n {
        0 => '\u{FFFD}',
        0x80..=0x9F => windows_1252(n),
        _ => char::from_u32(n).unwrap_or('\u{FFFD}'),
    }
}

/// Old pages count the characters from 0x80 to 0x9F as Windows does.
fn windows_1252(n: u32) -> char {
    const LIST: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž',
        '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}',
        'ž', 'Ÿ',
    ];
    LIST[(n - 0x80) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_longest_name() {
        assert!(TABLE.is_sorted_by_key(|e| e.0));
        let name = |s| longest(s).map(|e| e.0);
        assert_eq!(name("amp;x"), Some("amp;"));
        assert_eq!(name("ampx"), Some("amp"));
        assert_eq!(name("notit;"), Some("not"));
        assert_eq!(name("notin;"), Some("notin;"));
        assert_eq!(name("notinva;"), Some("notinva;"));
        assert_eq!(name("nope"), None);
        assert_eq!(name(""), None);
        assert_eq!(name("é"), None);
    }
}
