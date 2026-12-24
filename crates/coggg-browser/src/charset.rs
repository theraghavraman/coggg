//! Which character encoding a page, style sheet or script is in, and
//! turning its bytes into text (2.2).
//!
//! Most pages are UTF-8, but plenty of older ones are windows-1251,
//! Shift_JIS, GBK, ISO-8859-1 and so on, and say so in the `Content-Type`
//! header or a `<meta>` tag. The order follows the HTML standard: a byte
//! order mark, then the header, then the `<meta>` tag. A page that says
//! nothing is read as UTF-8 if it is valid UTF-8 and as windows-1252
//! otherwise.

pub use encoding_rs::{Encoding, UTF_8};
use encoding_rs::{UTF_16BE, UTF_16LE, WINDOWS_1252};

/// How much of a page is searched for `<meta charset>`. The standard says
/// 1024 bytes; browsers look a little further, and pages rely on it.
const PRESCAN_BYTES: usize = 4096;

/// The encoding named by a `Content-Type` header's `charset`.
pub fn from_content_type(content_type: &str) -> Option<&'static Encoding> {
    Encoding::for_label(charset_in(content_type)?.as_bytes())
}

/// `charset=…` in a header or in the `content` of a `<meta http-equiv>`.
fn charset_in(s: &str) -> Option<&str> {
    let lower = s.to_ascii_lowercase();
    let mut from = 0;
    loop {
        let at = from + lower[from..].find("charset")?;
        from = at + "charset".len();
        let Some(v) = s[from..].trim_start().strip_prefix('=') else {
            continue;
        };
        let v = v.trim_start();
        let v = match v.chars().next()? {
            q @ ('"' | '\'') => v[1..].split(q).next()?,
            _ => v.split([';', ' ', '\t', '\r', '\n', '"', '\'']).next()?,
        };
        return Some(v.trim()).filter(|v| !v.is_empty());
    }
}

/// The encoding a page's own `<meta>` names, from its first bytes.
fn from_meta(bytes: &[u8]) -> Option<&'static Encoding> {
    // One char per byte, so any ASCII-compatible encoding can be searched.
    let head: String = bytes
        .iter()
        .take(PRESCAN_BYTES)
        .map(|&b| b as char)
        .collect();
    let lower = head.to_ascii_lowercase();
    let mut at = 0;
    while let Some(i) = lower[at..].find('<') {
        let tag = at + i;
        let rest = &lower[tag..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            at = tag + 4 + comment.find("-->")? + 3;
            continue;
        }
        at = tag + 1;
        if !rest.starts_with("<meta") || !rest[5..].starts_with([' ', '\t', '\r', '\n', '/']) {
            continue;
        }
        let end = tag + rest.find('>').unwrap_or(rest.len());
        let found = charset_in(&head[tag..end]).and_then(|l| Encoding::for_label(l.as_bytes()));
        if let Some(e) = found {
            // The tag could only be read because the page isn't UTF-16.
            let utf16 = e == UTF_16LE || e == UTF_16BE;
            return Some(if utf16 { UTF_8 } else { e });
        }
        at = end;
    }
    None
}

/// A page's text and encoding. `content_type` is the whole header.
pub fn decode_page(bytes: &[u8], content_type: &str) -> (String, &'static Encoding) {
    let encoding = from_content_type(content_type)
        .or_else(|| from_meta(bytes))
        .unwrap_or_else(|| guess(bytes));
    let (text, used, _) = encoding.decode(bytes);
    (text.into_owned(), used)
}

/// The text of something a page loads (a style sheet or script); `page` is
/// the page's own encoding, used when the file doesn't name one.
pub fn decode_part(bytes: &[u8], content_type: &str, page: Option<&'static Encoding>) -> String {
    let encoding = from_content_type(content_type)
        .or_else(|| from_css_charset(bytes))
        .unwrap_or_else(|| {
            // Files shared between pages are mostly UTF-8 whatever the page is.
            if std::str::from_utf8(bytes).is_ok() {
                UTF_8
            } else {
                page.unwrap_or(UTF_8)
            }
        });
    encoding.decode(bytes).0.into_owned()
}

/// `@charset "…";` as a style sheet's very first bytes.
fn from_css_charset(bytes: &[u8]) -> Option<&'static Encoding> {
    let rest = bytes.strip_prefix(b"@charset \"")?;
    let end = rest.iter().take(64).position(|&b| b == b'"')?;
    let e = Encoding::for_label(&rest[..end])?;
    Some(if e == UTF_16LE || e == UTF_16BE {
        UTF_8
    } else {
        e
    })
}

fn guess(bytes: &[u8]) -> &'static Encoding {
    if std::str::from_utf8(bytes).is_ok() {
        UTF_8
    } else {
        WINDOWS_1252
    }
}

/// Form text in the page's encoding, as its server expects it. Characters
/// the encoding lacks become `&#NNN;`, as in other browsers.
pub fn encode_for(encoding: &'static Encoding, text: &str) -> Vec<u8> {
    encoding.encode(text).0.into_owned()
}

/// Resolve a link as the page meant it: its query is in the page's encoding.
pub fn join(
    base: &url::Url,
    href: &str,
    page: &'static Encoding,
) -> Result<url::Url, url::ParseError> {
    /// Gives the closure the lifetimes `encoding_override` asks for.
    fn encoder<F: Fn(&str) -> std::borrow::Cow<'_, [u8]>>(f: F) -> F {
        f
    }
    let encode = encoder(|s| encode_for(page.output_encoding(), s).into());
    url::Url::options()
        .base_url(Some(base))
        .encoding_override(Some(&encode))
        .parse(href)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(bytes: &[u8], ct: &str) -> (String, &'static str) {
        let (t, e) = decode_page(bytes, ct);
        (t, e.name())
    }

    #[test]
    fn the_header_comes_first_then_the_meta_tag() {
        // "Привет" in windows-1251.
        let hello = b"\xcf\xf0\xe8\xe2\xe5\xf2";
        assert_eq!(
            page(hello, "text/html; charset=windows-1251"),
            ("Привет".into(), "windows-1251")
        );
        assert_eq!(
            page(hello, "text/html; Charset=\"CP1251\""),
            ("Привет".into(), "windows-1251")
        );
        let meta = [b"<!DOCTYPE html><META http-equiv=Content-Type content=\"text/html; charset=windows-1251\"><p>" as &[u8], hello].concat();
        assert!(page(&meta, "text/html").0.ends_with("Привет"));
        assert_eq!(page(&meta, "text/html; charset=utf-8").1, "UTF-8");
        let meta = [b"<head><meta charset='windows-1251'>" as &[u8], hello].concat();
        assert!(page(&meta, "").0.ends_with("Привет"));
    }

    #[test]
    fn asian_encodings() {
        assert_eq!(
            page(b"\x93\xfa\x96\x7b\x8c\xea", "text/html; charset=Shift_JIS").0,
            "日本語"
        );
        assert_eq!(
            page(b"\xd6\xd0\xce\xc4", "text/html; charset=gb2312").0,
            "中文"
        );
        assert_eq!(
            page(b"\xc7\xd1\xb1\xdb", "text/html; charset=euc-kr").0,
            "한글"
        );
    }

    #[test]
    fn a_byte_order_mark_beats_everything() {
        let utf16: Vec<u8> = std::iter::once(0xfeffu16)
            .chain("héllo".encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(
            page(&utf16, "text/html; charset=windows-1251"),
            ("héllo".into(), "UTF-16LE")
        );
        assert_eq!(
            page(b"\xef\xbb\xbfh\xc3\xa9", "text/html; charset=latin1"),
            ("hé".into(), "UTF-8")
        );
    }

    #[test]
    fn nothing_said() {
        assert_eq!(
            page("naïve".as_bytes(), "text/html"),
            ("naïve".into(), "UTF-8")
        );
        assert_eq!(
            page(b"na\xefve \x93quoted\x94", "text/html"),
            ("naïve “quoted”".into(), "windows-1252")
        );
        // A name nobody knows, a comment and look-alike tags are passed over.
        let p = b"<!-- <meta charset=koi8-r> --><metadata charset=koi8-r><meta charset=what><meta name=x content=charset><meta charset=koi8-r>\xf0";
        assert_eq!(page(p, "text/html; charset=nonsense").1, "KOI8-R");
        assert_eq!(page(b"<!-- <meta charset=koi8-r>", "").1, "UTF-8");
        assert_eq!(page(b"<meta charset", "").1, "UTF-8");
        assert_eq!(page(b"<meta charset=utf-16>x", "").1, "UTF-8");
    }

    #[test]
    fn style_sheets_and_scripts() {
        let css = b"@charset \"windows-1251\"; a::before { content: \"\xe9\" }";
        assert!(decode_part(css, "text/css", None).contains('й'));
        let cp1251 = Encoding::for_label(b"windows-1251");
        assert_eq!(decode_part(b"\"\xe9\"", "", cp1251), "\"й\"");
        assert_eq!(decode_part("\"й\"".as_bytes(), "", cp1251), "\"й\"");
        assert_eq!(decode_part(b"\"\xe9\"", "", None), "\"\u{fffd}\"");
    }

    #[test]
    fn links_keep_their_query_in_the_pages_encoding() {
        let base = url::Url::parse("https://example.ru/a/").unwrap();
        let cp1251 = Encoding::for_label(b"windows-1251").unwrap();
        let link = |e| join(&base, "ф?q=привет", e).unwrap().to_string();
        assert_eq!(
            link(cp1251),
            "https://example.ru/a/%D1%84?q=%EF%F0%E8%E2%E5%F2"
        );
        assert_eq!(
            link(UTF_8),
            "https://example.ru/a/%D1%84?q=%D0%BF%D1%80%D0%B8%D0%B2%D0%B5%D1%82"
        );
    }

    #[test]
    fn form_text_goes_back_in_the_pages_encoding() {
        let sjis = Encoding::for_label(b"shift_jis").unwrap();
        assert_eq!(encode_for(sjis, "日本"), b"\x93\xfa\x96\x7b");
        assert_eq!(encode_for(WINDOWS_1252, "é→"), b"\xe9&#8594;");
    }
}
