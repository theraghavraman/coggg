//! A small reader for XML, for `DOMParser` and `XMLHttpRequest`: feeds,
//! drawings, answers of older services. Names keep their capitals beside
//! the tree, whose tags are all small.

use crate::dom::{Document, ElementData, NodeData, NodeId, Ns};
use std::borrow::Cow;

/// Deepest nesting read.
const DEEPEST: usize = 1000;

/// A document read from XML: the tree, and each element's name as written.
pub struct Xml {
    pub doc: Document,
    pub names: Vec<(NodeId, String)>,
}

fn space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// Up to `end`, and what is after it.
fn until<'a>(s: &'a str, end: &str, what: &str) -> Result<(&'a str, &'a str), String> {
    match s.find(end) {
        Some(i) => Ok((&s[..i], &s[i + end.len()..])),
        None => Err(format!("{what} doesn't end")),
    }
}

/// `&amp;`, `&#38;` and `&#x26;` as characters.
fn plain(s: &str) -> Result<Cow<'_, str>, String> {
    if !s.contains('&') {
        return Ok(Cow::Borrowed(s));
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let (name, after) = until(&rest[i + 1..], ";", "an entity")?;
        out.push(match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            "nbsp" => '\u{a0}',
            _ => {
                let code = match name.strip_prefix('#') {
                    Some(n) => match n.strip_prefix('x') {
                        Some(hex) => u32::from_str_radix(hex, 16).ok(),
                        None => n.parse().ok(),
                    },
                    None => None,
                };
                code.and_then(char::from_u32)
                    .ok_or_else(|| format!("the entity \"{name}\" is not known"))?
            }
        });
        rest = after;
    }
    out.push_str(rest);
    Ok(Cow::Owned(out))
}

fn name(s: &str) -> Result<(&str, &str), String> {
    let end = s
        .find(|c: char| space(c) || matches!(c, '/' | '>' | '=' | '<' | '"' | '\''))
        .unwrap_or(s.len());
    let (n, rest) = s.split_at(end);
    match n.chars().next() {
        Some(c) if c.is_alphabetic() || c == '_' || c == ':' => Ok((n, rest)),
        _ => Err("a name is missing".into()),
    }
}

/// Whether an element is of a drawing or a formula: it says so, or it is in
/// one that does.
fn space_of(doc: &Document, parent: Option<NodeId>, attrs: &[(String, String)]) -> Ns {
    match attrs.iter().find(|a| a.0 == "xmlns") {
        Some((_, v)) if v == "http://www.w3.org/2000/svg" => Ns::Svg,
        Some((_, v)) if v == "http://www.w3.org/1998/Math/MathML" => Ns::MathMl,
        Some(_) => Ns::Html,
        None => (parent.and_then(|p| doc.element(p))).map_or(Ns::Html, |e| e.ns),
    }
}

/// Read an XML document; `Err` says what is wrong with it.
pub fn parse(text: &str) -> Result<Xml, String> {
    let mut xml = Xml {
        doc: Document::new(),
        names: Vec::new(),
    };
    let doc = &mut xml.doc;
    let mut open: Vec<(NodeId, &str)> = Vec::new();
    let mut top = false;
    let mut s = text.trim_start_matches('\u{feff}');
    let add = |doc: &mut Document, open: &[(NodeId, &str)], data| {
        let n = doc.create(data);
        let parent = open.last().map_or(doc.root(), |o| o.0);
        doc.append(parent, n);
        n
    };
    while !s.is_empty() {
        let Some(tag) = s.strip_prefix('<') else {
            let end = s.find('<').unwrap_or(s.len());
            let (t, rest) = s.split_at(end);
            if !open.is_empty() {
                let t = plain(t)?.into_owned();
                let into = open.last().map(|o| o.0).unwrap_or(doc.root());
                // Next to a CDATA section it is all one text.
                let last = doc.node(into).children.last().copied();
                if !last.is_some_and(|l| doc.add_text(l, &t)) {
                    add(doc, &open, NodeData::Text(t));
                }
            } else if !t.chars().all(space) {
                return Err("there is text outside of the document's element".into());
            }
            s = rest;
            continue;
        };
        if let Some(rest) = tag.strip_prefix("!--") {
            let (c, rest) = until(rest, "-->", "a comment")?;
            add(doc, &open, NodeData::Comment(c.into()));
            s = rest;
        } else if let Some(rest) = tag.strip_prefix("![CDATA[") {
            let (t, rest) = until(rest, "]]>", "a CDATA section")?;
            if open.is_empty() {
                return Err("there is text outside of the document's element".into());
            }
            let into = open.last().map(|o| o.0).unwrap_or(doc.root());
            let last = doc.node(into).children.last().copied();
            if !last.is_some_and(|l| doc.add_text(l, t)) {
                add(doc, &open, NodeData::Text(t.into()));
            }
            s = rest;
        } else if let Some(rest) = tag.strip_prefix('?') {
            s = until(rest, "?>", "an instruction")?.1;
        } else if let Some(rest) = tag.strip_prefix('!') {
            // A document type, perhaps with rules of its own in brackets.
            let (d, after) = until(rest, ">", "the document type")?;
            s = match d.contains('[') {
                true => until(rest, "]", "the document type")?
                    .1
                    .trim_start_matches(space)
                    .strip_prefix('>')
                    .ok_or("the document type doesn't end")?,
                false => after,
            };
        } else if let Some(rest) = tag.strip_prefix('/') {
            let (n, rest) = name(rest)?;
            match open.pop() {
                Some((_, was)) if was == n => {}
                Some((_, was)) => return Err(format!("<{was}> is ended by </{n}>")),
                None => return Err(format!("</{n}> ends nothing")),
            }
            let rest = rest.trim_start_matches(space);
            s = rest.strip_prefix('>').ok_or("an end tag doesn't end")?;
        } else {
            let (n, mut rest) = name(tag)?;
            let mut attrs: Vec<(String, String)> = Vec::new();
            let closed = loop {
                rest = rest.trim_start_matches(space);
                if let Some(r) = rest.strip_prefix("/>") {
                    rest = r;
                    break true;
                }
                if let Some(r) = rest.strip_prefix('>') {
                    rest = r;
                    break false;
                }
                let (k, r) = name(rest)?;
                let r = r.trim_start_matches(space).strip_prefix('=');
                let r = r
                    .ok_or("an attribute has no value")?
                    .trim_start_matches(space);
                let quote = r.get(..1).filter(|q| matches!(*q, "\"" | "'"));
                let quote = quote.ok_or("an attribute's value has no quotes")?;
                let (v, r) = until(&r[1..], quote, "an attribute's value")?;
                if attrs.iter().any(|(a, _)| a == k) {
                    return Err(format!("the attribute \"{k}\" is there twice"));
                }
                attrs.push((k.into(), plain(v)?.into_owned()));
                rest = r;
            };
            if open.is_empty() && std::mem::replace(&mut top, true) {
                return Err("there is more after the document's element".into());
            }
            let tag = n.to_ascii_lowercase();
            let ns = space_of(doc, open.last().map(|o| o.0), &attrs);
            let id = add(
                doc,
                &open,
                NodeData::Element(ElementData { tag, attrs, ns }),
            );
            xml.names.push((id, n.into()));
            if !closed {
                if open.len() >= DEEPEST {
                    return Err("the elements are too deep in each other".into());
                }
                open.push((id, n));
            }
            s = rest;
        }
    }
    match open.pop() {
        Some((_, n)) => Err(format!("<{n}> doesn't end")),
        None if !top => Err("there is no element".into()),
        None => Ok(xml),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_feed() {
        let x = parse(
            "<?xml version=\"1.0\"?>\n<!DOCTYPE rss [<!ENTITY x \"y\">]>\n<rss v='2'><!-- c -->\
             <pubDate>a &amp; b &#x41;<![CDATA[<i>]]></pubDate><x:y/></rss>",
        )
        .unwrap();
        let date = x.doc.find_first("pubdate").unwrap();
        assert_eq!(x.doc.text_content(date), "a & b A<i>");
        assert!(x.names.contains(&(date, "pubDate".into())));
        assert!(x.doc.find_first("x:y").is_some());
    }

    #[test]
    fn says_what_is_wrong() {
        for bad in [
            "",
            "x",
            "<a>",
            "<a></b>",
            "<a/><b/>",
            "<a b/>",
            "<a b=c/>",
            "<a b='1' b='2'/>",
            "<a>&nope;</a>",
            "<a",
            "<",
            "<a>&",
            "</a>",
            "<!--",
            "<a/>x",
            "<![CDATA[x]]>",
            "<!",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
