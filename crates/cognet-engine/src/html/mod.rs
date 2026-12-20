//! Stage 1: HTML → document tree.
//!
//! [`tokenizer`] turns markup into tokens; [`TreeBuilder`] applies a reduced
//! version of the WHATWG tree-construction rules (implied `html`/`head`/
//! `body`, implied end tags for `p`, `li`, `dt`/`dd`, headings, table cells
//! and `option`, void elements, stray end tags ignored). Any byte sequence
//! produces a well-formed tree.

pub mod entities;
pub mod tokenizer;

use crate::dom::{Document, ElementData, NodeData, NodeId};
use tokenizer::Token;

/// Deepest element nesting the builder will create. Deeper start tags are
/// still inserted, but as siblings, so layout recursion stays bounded.
pub const MAX_DEPTH: usize = 200;

/// Parse an HTML document.
pub fn parse(html: &str) -> Document {
    let tokens = tokenizer::tokenize(html);
    let mut b = TreeBuilder::new();
    for t in tokens {
        b.process(t);
    }
    b.finish()
}

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr", "keygen",
];

const HEAD_ONLY: &[&str] = &["base", "link", "meta", "title", "style", "noscript"];

/// Start tags that close an open `<p>`.
const CLOSES_P: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "summary",
    "table",
    "ul",
    "li",
    "dd",
    "dt",
];

/// Elements that bound the search for an open `p`, `li`, `a` and similar.
const SCOPE_BOUNDARY: &[&str] = &[
    "html", "body", "table", "td", "th", "caption", "button", "object", "marquee", "applet",
    "template",
];

fn is_heading(tag: &str) -> bool {
    matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

struct TreeBuilder {
    doc: Document,
    /// Stack of open elements; `stack[0]` is `html` once it exists.
    stack: Vec<NodeId>,
    html: Option<NodeId>,
    head: Option<NodeId>,
    body: Option<NodeId>,
}

impl TreeBuilder {
    fn new() -> Self {
        TreeBuilder {
            doc: Document::new(),
            stack: Vec::new(),
            html: None,
            head: None,
            body: None,
        }
    }

    fn current(&self) -> NodeId {
        *self.stack.last().unwrap_or(&self.doc.root())
    }

    fn tag_of(&self, id: NodeId) -> &str {
        self.doc.tag(id).unwrap_or("")
    }

    fn new_element(&mut self, name: &str, attrs: Vec<(String, String)>) -> NodeId {
        self.doc.create(NodeData::Element(ElementData {
            tag: name.to_string(),
            attrs,
        }))
    }

    fn ensure_html(&mut self) -> NodeId {
        if let Some(h) = self.html {
            return h;
        }
        let h = self.new_element("html", Vec::new());
        let root = self.doc.root();
        self.doc.append(root, h);
        self.html = Some(h);
        self.stack = vec![h];
        h
    }

    fn ensure_head(&mut self) -> NodeId {
        if let Some(h) = self.head {
            return h;
        }
        let html = self.ensure_html();
        let head = self.new_element("head", Vec::new());
        self.doc.append(html, head);
        self.head = Some(head);
        head
    }

    /// Make sure `<body>` exists and is on the stack; leaves head mode.
    fn ensure_body(&mut self) -> NodeId {
        if let Some(b) = self.body {
            return b;
        }
        let html = self.ensure_html();
        self.ensure_head();
        self.stack.truncate(1);
        let body = self.new_element("body", Vec::new());
        self.doc.append(html, body);
        self.body = Some(body);
        self.stack.push(body);
        body
    }

    fn merge_attrs(&mut self, target: NodeId, attrs: Vec<(String, String)>) {
        if let Some(e) = self.doc.element_mut(target) {
            for (n, v) in attrs {
                if !e.attrs.iter().any(|(en, _)| *en == n) {
                    e.attrs.push((n, v));
                }
            }
        }
    }

    /// Index in the stack of the nearest open `tag`, stopping at a scope
    /// boundary (or at any tag in `extra_stops`).
    fn find_in_scope(&self, tag: &str, extra_stops: &[&str]) -> Option<usize> {
        for i in (0..self.stack.len()).rev() {
            let t = self.tag_of(self.stack[i]);
            if t == tag {
                return Some(i);
            }
            if SCOPE_BOUNDARY.contains(&t) || extra_stops.contains(&t) {
                return None;
            }
        }
        None
    }

    fn pop_to(&mut self, index: usize) {
        // Never pop html/body.
        let min = self.body_index().map(|b| b + 1).unwrap_or(1);
        self.stack.truncate(index.max(min));
    }

    fn body_index(&self) -> Option<usize> {
        let body = self.body?;
        self.stack.iter().position(|&n| n == body)
    }

    fn close_p_if_open(&mut self) {
        if let Some(i) = self.find_in_scope("p", &[]) {
            self.pop_to(i);
        }
    }

    fn insert_text(&mut self, text: &str) {
        let parent = self.current();
        if let Some(&last) = self.doc.node(parent).children.last() {
            if let NodeData::Text(t) = &mut self.doc.nodes[last.0].data {
                t.push_str(text);
                return;
            }
        }
        let n = self.doc.create(NodeData::Text(text.to_string()));
        self.doc.append(parent, n);
    }

    fn insert_element(&mut self, name: &str, attrs: Vec<(String, String)>) {
        let el = self.new_element(name, attrs);
        let parent = self.current();
        self.doc.append(parent, el);
        if !VOID.contains(&name) && self.stack.len() < MAX_DEPTH {
            self.stack.push(el);
        }
    }

    fn process(&mut self, token: Token) {
        match token {
            Token::Doctype(d) => {
                if self.html.is_none() {
                    let n = self.doc.create(NodeData::Doctype(d));
                    let root = self.doc.root();
                    self.doc.append(root, n);
                }
            }
            Token::Comment(c) => {
                let n = self.doc.create(NodeData::Comment(c));
                let parent = self.current();
                self.doc.append(parent, n);
            }
            Token::Text(t) => {
                if self.body.is_none() {
                    // In head mode: whitespace is dropped; text inside
                    // <title>/<style> belongs to that element.
                    let cur = self.current();
                    let in_head_element = self.head.is_some()
                        && cur != self.head.unwrap()
                        && Some(cur) != self.html
                        && self.doc.parent(cur) == self.head;
                    if in_head_element {
                        self.insert_text(&t);
                        return;
                    }
                    let trimmed = t.trim_start_matches([' ', '\t', '\n', '\x0c', '\r']);
                    if trimmed.is_empty() {
                        return;
                    }
                    self.ensure_body();
                    self.insert_text(trimmed);
                } else {
                    self.insert_text(&t);
                }
            }
            Token::StartTag {
                name,
                attrs,
                self_closing: _,
            } => self.start_tag(&name, attrs),
            Token::EndTag { name } => self.end_tag(&name),
            Token::Eof => {}
        }
    }

    fn start_tag(&mut self, name: &str, attrs: Vec<(String, String)>) {
        match name {
            "html" => {
                let h = self.ensure_html();
                self.merge_attrs(h, attrs);
                return;
            }
            "head" => {
                if self.body.is_none() {
                    let h = self.ensure_head();
                    self.merge_attrs(h, attrs);
                }
                return;
            }
            "body" => {
                let b = self.ensure_body();
                self.merge_attrs(b, attrs);
                return;
            }
            _ => {}
        }

        if self.body.is_none() && HEAD_ONLY.contains(&name) {
            let head = self.ensure_head();
            if self.current() != head {
                self.stack.truncate(1);
                self.stack.push(head);
            }
            self.insert_element(name, attrs);
            return;
        }

        self.ensure_body();

        if CLOSES_P.contains(&name) {
            self.close_p_if_open();
        }
        if is_heading(name) && is_heading(self.tag_of(self.current())) {
            let top = self.stack.len() - 1;
            self.pop_to(top);
        }
        match name {
            "li" => {
                if let Some(i) = self.find_in_scope("li", &["ul", "ol", "menu", "dir"]) {
                    self.pop_to(i);
                }
            }
            "dd" | "dt" => {
                let i = self
                    .find_in_scope("dd", &["dl"])
                    .max(self.find_in_scope("dt", &["dl"]));
                if let Some(i) = i {
                    self.pop_to(i);
                }
            }
            "a" => {
                if let Some(i) = self.find_in_scope("a", &[]) {
                    self.pop_to(i);
                }
            }
            "option" => {
                if self.tag_of(self.current()) == "option" {
                    let top = self.stack.len() - 1;
                    self.pop_to(top);
                }
            }
            "td" | "th" => {
                let i = self
                    .find_in_scope("td", &["tr"])
                    .max(self.find_in_scope("th", &["tr"]));
                if let Some(i) = i {
                    self.pop_to(i);
                }
            }
            "tr" => {
                if let Some(i) = self.find_in_scope("tr", &["tbody", "thead", "tfoot"]) {
                    self.pop_to(i);
                }
            }
            _ => {}
        }
        self.insert_element(name, attrs);
    }

    fn end_tag(&mut self, name: &str) {
        match name {
            "html" | "body" => {
                // Content after </body> still goes into body.
                if self.body.is_none() {
                    self.ensure_body();
                }
            }
            "head" => {
                if self.body.is_none() {
                    self.stack.truncate(1);
                }
            }
            "br" => {
                self.ensure_body();
                self.insert_element("br", Vec::new());
            }
            "p" => {
                self.ensure_body();
                if let Some(i) = self.find_in_scope("p", &[]) {
                    self.pop_to(i);
                } else {
                    // `</p>` with no open p inserts an empty paragraph.
                    let el = self.new_element("p", Vec::new());
                    let parent = self.current();
                    self.doc.append(parent, el);
                }
            }
            _ => {
                if self.body.is_none() {
                    // End tag of a head element (e.g. </title>).
                    if let Some(i) = self.stack.iter().rposition(|&n| self.tag_of(n) == name) {
                        if i >= 1 {
                            self.stack.truncate(i);
                        }
                    }
                    return;
                }
                let floor = self.body_index().unwrap_or(0);
                for i in (floor + 1..self.stack.len()).rev() {
                    let t = self.tag_of(self.stack[i]);
                    if t == name || (is_heading(name) && is_heading(t)) {
                        self.pop_to(i);
                        return;
                    }
                    // Don't let a stray end tag escape a table cell.
                    if SCOPE_BOUNDARY.contains(&t) && t != name {
                        return;
                    }
                }
            }
        }
    }

    fn finish(mut self) -> Document {
        self.ensure_body();
        self.doc
    }
}
