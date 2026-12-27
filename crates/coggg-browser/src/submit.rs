//! Turning a form's fields into the bytes a server expects: url-encoded,
//! `multipart/form-data` or plain text, in the page's own character
//! encoding.

use crate::charset::{encode_for, Encoding};
use crate::net::PostData;
use coggg_engine::forms::{self, Submission};

/// The encoding a form is sent in: the first one `accept-charset` names
/// that CoGgg knows, else the page's.
pub fn encoding_for(sub: &Submission, page: &'static Encoding) -> &'static Encoding {
    sub.accept_charset
        .split([' ', '\t', '\r', '\n', ','])
        .find_map(|l| Encoding::for_label(l.as_bytes()))
        .unwrap_or(page)
        .output_encoding()
}

/// The fields as bytes, with `_charset_` filled in.
fn fields(sub: &Submission, page: &'static Encoding) -> Vec<(Vec<u8>, Vec<u8>)> {
    let e = encoding_for(sub, page);
    sub.pairs
        .iter()
        .map(|(k, v)| {
            let v = if k == "_charset_" { e.name() } else { v };
            (encode_for(e, k), encode_for(e, v))
        })
        .collect()
}

/// What a GET form puts after the `?`.
pub fn query(sub: &Submission, page: &'static Encoding) -> String {
    forms::urlencode(&fields(sub, page))
}

/// The body of a POST form.
pub fn body(sub: &Submission, page: &'static Encoding) -> PostData {
    let fields = fields(sub, page);
    let mut uploads = Vec::new();
    let (content_type, body) = match sub.enctype.as_str() {
        "multipart/form-data" => {
            let boundary = boundary(&fields);
            let body = multipart(&fields, sub, &boundary, &mut uploads);
            (format!("multipart/form-data; boundary={boundary}"), body)
        }
        "text/plain" => {
            let mut out = Vec::new();
            for (k, v) in &fields {
                out.extend_from_slice(k);
                out.push(b'=');
                out.extend_from_slice(v);
                out.extend_from_slice(b"\r\n");
            }
            ("text/plain".into(), out)
        }
        _ => (
            "application/x-www-form-urlencoded".into(),
            forms::urlencode(&fields).into_bytes(),
        ),
    };
    PostData {
        content_type,
        body,
        uploads,
    }
}

/// A separator that isn't in any field.
fn boundary(fields: &[(Vec<u8>, Vec<u8>)]) -> String {
    use std::hash::{BuildHasher, Hasher};
    loop {
        // Every `RandomState` hashes differently.
        let r = || {
            std::collections::hash_map::RandomState::new()
                .build_hasher()
                .finish()
        };
        let b = format!("----CoGggFormBoundary{:016x}{:016x}", r(), r());
        let inside = |s: &[u8]| s.windows(b.len()).any(|w| w == b.as_bytes());
        if !fields.iter().any(|(k, v)| inside(k) || inside(v)) {
            return b;
        }
    }
}

/// The body without the files' contents: `uploads` says where each goes
/// (where in the body, and the window's number for the file), so that the
/// window, which knows where the files are, can send them as it reads them.
fn multipart(
    fields: &[(Vec<u8>, Vec<u8>)],
    sub: &Submission,
    boundary: &str,
    uploads: &mut Vec<(u64, u64)>,
) -> Vec<u8> {
    let mut out = Vec::new();
    let escaped = |out: &mut Vec<u8>, s: &[u8]| {
        for &b in s {
            match b {
                b'"' => out.extend_from_slice(b"%22"),
                b'\r' => out.extend_from_slice(b"%0D"),
                b'\n' => out.extend_from_slice(b"%0A"),
                _ => out.push(b),
            }
        }
    };
    for (i, (k, v)) in fields.iter().enumerate() {
        out.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"").as_bytes(),
        );
        escaped(&mut out, k);
        out.push(b'"');
        if sub.files.contains(&i) {
            let file = sub.uploads.iter().find(|u| u.0 == i);
            out.extend_from_slice(b"; filename=\"");
            escaped(&mut out, v);
            out.extend_from_slice(b"\"\r\nContent-Type: ");
            match file {
                Some((_, _, mime)) if !mime.is_empty() => out.extend_from_slice(mime.as_bytes()),
                _ => out.extend_from_slice(b"application/octet-stream"),
            }
            out.extend_from_slice(b"\r\n\r\n");
            if let Some((_, token, _)) = file {
                uploads.push((out.len() as u64, *token));
            }
            out.extend_from_slice(b"\r\n");
            continue;
        }
        out.extend_from_slice(b"\r\n\r\n");
        out.extend_from_slice(v);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::charset::UTF_8;
    use coggg_engine::html;

    fn submission(form: &str) -> Submission {
        let doc = html::parse(form);
        let f = doc.find_first("form").unwrap();
        forms::submission(&doc, f, None)
    }

    #[test]
    fn multipart_forms() {
        let s = submission(
            r#"<form method=post enctype="multipart/form-data"><input name='a"b' value="1"><textarea name=t>x
y</textarea><input type=file name=pic></form>"#,
        );
        let p = body(&s, UTF_8);
        let b = p
            .content_type
            .strip_prefix("multipart/form-data; boundary=")
            .unwrap();
        assert_eq!(
            String::from_utf8(p.body).unwrap(),
            format!(
                "--{b}\r\nContent-Disposition: form-data; name=\"a%22b\"\r\n\r\n1\r\n\
                 --{b}\r\nContent-Disposition: form-data; name=\"t\"\r\n\r\nx\r\ny\r\n\
                 --{b}\r\nContent-Disposition: form-data; name=\"pic\"; filename=\"\"\r\n\
                 Content-Type: application/octet-stream\r\n\r\n\r\n--{b}--\r\n"
            )
        );
    }

    #[test]
    fn a_form_is_sent_in_the_pages_encoding() {
        let sjis = Encoding::for_label(b"shift_jis").unwrap();
        let s = submission(
            "<form><input name=q value='日本'><input type=hidden name=_charset_></form>",
        );
        assert_eq!(query(&s, sjis), "q=%93%FA%96%7B&_charset_=Shift_JIS");
        assert_eq!(query(&s, UTF_8), "q=%E6%97%A5%E6%9C%AC&_charset_=UTF-8");
        let s =
            submission("<form accept-charset='nonsense utf-8'><input name=q value='日本'></form>");
        assert_eq!(query(&s, sjis), "q=%E6%97%A5%E6%9C%AC");
    }
}
