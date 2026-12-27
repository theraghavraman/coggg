//! Stage 1: HTML → document tree, by the rules of the HTML standard.
//!
//! [`tokenizer`] turns markup into tags, text and comments; [`builder`] puts
//! them in order: what is missing is opened, what is out of place is moved,
//! and any text at all becomes a well-formed tree.

mod builder;
mod entities;
mod entity_table;
pub mod foreign;
mod names;
pub mod quirks;
pub mod tokenizer;
pub mod xml;

pub use builder::Context;

use crate::dom::{Document, ElementData, NodeId, Ns};

/// How many elements may be open in each other. Deeper start tags are still
/// put in, but as siblings, so that layout, which goes from element to
/// element inside, can't run out of stack.
pub const MAX_DEPTH: usize = 200;

/// Parse an HTML document whose scripts won't run: `<noscript>` holds
/// ordinary content.
pub fn parse(html: &str) -> Document {
    parse_as(html, false)
}

/// Parse an HTML document whose scripts will run: what is in `<noscript>`
/// is only text, so nothing in it is shown, styled or loaded.
pub fn parse_scripted(html: &str) -> Document {
    parse_as(html, true)
}

/// Parse a page that came as XHTML. What isn't well-formed is read as HTML,
/// so that at least something is shown.
pub fn parse_xhtml(text: &str, scripting: bool) -> Document {
    match xml::parse(text) {
        Ok(x)
            if x.doc
                .document_element()
                .is_some_and(|r| x.doc.tag(r) == Some("html")) =>
        {
            let mut doc = x.doc;
            doc.scripting = scripting;
            doc.xhtml = true;
            doc
        }
        _ => {
            let plain = text.replace("<![CDATA[", "").replace("]]>", "");
            parse_as(&plain, scripting)
        }
    }
}

fn parse_as(html: &str, scripting: bool) -> Document {
    builder::page(&tokenizer::newlines(html), scripting)
}

/// Parse a piece of HTML as what is in a `<body>`.
pub fn parse_fragment(html: &str) -> (Document, Vec<NodeId>) {
    let body = ElementData {
        tag: "body".into(),
        attrs: Vec::new(),
        ns: Ns::Html,
    };
    let context = Context {
        element: body,
        quirks: false,
        in_form: false,
    };
    parse_inside(html, context)
}

/// Parse a piece of HTML as what is in some element (for `innerHTML`, so
/// scripts are on): a `<td>` is only kept in a row, for instance. Returns
/// the nodes, in a document of their own.
pub fn parse_inside(html: &str, context: Context) -> (Document, Vec<NodeId>) {
    let (doc, root) = builder::piece(&tokenizer::newlines(html), context);
    let nodes = doc.node(root).children.clone();
    (doc, nodes)
}

/// Elements without an end tag.
pub fn is_void(tag: &str) -> bool {
    VOID.contains(&tag)
}

const VOID: &[&str] = &[
    "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img", "input",
    "keygen", "link", "meta", "param", "source", "track", "wbr",
];
