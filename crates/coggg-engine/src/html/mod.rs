//! Stage 1: HTML → document tree.
//!
//! [`tokenizer`] turns markup into tokens; [`TreeBuilder`] applies a reduced
//! version of the WHATWG tree-construction rules (implied `html`/`head`/
//! `body`, implied end tags for `p`, `li`, `dt`/`dd`, headings and
//! `option`, the table insertion modes (implied `tbody`, `tr` and
//! `colgroup`, closing cells and rows, foster parenting of content that
//! isn't allowed inside a table), void elements, stray end tags ignored).
//! Any byte sequence produces a well-formed tree.

pub mod entities;
pub mod tokenizer;
pub mod xml;

use crate::dom::{Document, ElementData, NodeData, NodeId};
use tokenizer::Token;

/// Deepest element nesting the builder will create. Deeper start tags are
/// still inserted, but as siblings, so layout recursion stays bounded.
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
    let tokens = tokenizer::tokenize_as(html, scripting);
    let mut b = TreeBuilder::new();
    for t in tokens {
        b.process(t);
    }
    let mut doc = b.finish();
    doc.scripting = scripting;
    doc.stock_templates();
    doc
}

/// Parse an HTML fragment (for `innerHTML`, so scripts are on): the nodes that would be the
/// children of `<body>`, in a document of their own.
pub fn parse_fragment(html: &str) -> (Document, Vec<NodeId>) {
    let doc = parse_scripted(&format!(
        "<!DOCTYPE html><html><head></head><body>{html}</body></html>"
    ));
    let kids = doc
        .body()
        .map(|b| doc.node(b).children.clone())
        .unwrap_or_default();
    (doc, kids)
}

/// Elements without an end tag.
pub fn is_void(tag: &str) -> bool {
    VOID.contains(&tag)
}

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr", "keygen",
];

const HEAD_ONLY: &[&str] = &[
    "base", "link", "meta", "title", "style", "noscript", "script", "template",
];

/// HTML start tags that end an unclosed `<svg>` (with [`CLOSES_P`]).
const ENDS_SVG: &[&str] = &[
    "b", "big", "body", "br", "code", "dd", "dt", "em", "embed", "head", "i", "img", "li", "meta",
    "nobr", "ruby", "s", "small", "span", "strong", "strike", "sub", "sup", "tt", "u", "var",
];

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

/// Which end tag of the page itself was read last, with nothing but space
/// and comments since.
#[derive(Clone, Copy, PartialEq)]
enum Ended {
    No,
    Body,
    Html,
}

struct TreeBuilder {
    doc: Document,
    /// Stack of open elements; `stack[0]` is `html` once it exists.
    stack: Vec<NodeId>,
    html: Option<NodeId>,
    head: Option<NodeId>,
    body: Option<NodeId>,
    head_ended: bool,
    ended: Ended,
}

impl TreeBuilder {
    fn new() -> Self {
        TreeBuilder {
            doc: Document::new(),
            stack: Vec::new(),
            html: None,
            head: None,
            body: None,
            head_ended: false,
            ended: Ended::No,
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

    /// Whether a `<template>` in the head is open: what it has is read the
    /// way the body is.
    fn template_in_head(&self) -> bool {
        self.stack.iter().any(|&n| self.tag_of(n) == "template")
    }

    /// Something for the head came after `</head>`: go back after it.
    fn leave_ended_head(&mut self) {
        if self.head_ended && self.head == Some(self.current()) {
            self.stack.truncate(1);
        }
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
                let parent = match (self.ended, self.html) {
                    (Ended::Html, _) => self.doc.root(),
                    (Ended::Body, Some(html)) => html,
                    _ => self.current(),
                };
                self.doc.append(parent, n);
            }
            Token::Text(t) => {
                const SPACE: [char; 5] = [' ', '\t', '\n', '\x0c', '\r'];
                if !t.trim_start_matches(SPACE).is_empty() {
                    self.ended = Ended::No;
                }
                if self.body.is_none() {
                    // In head mode: text inside <title>, <style> and so on
                    // belongs to that element; space stays where it is.
                    let cur = self.current();
                    let in_head_element =
                        self.head.is_some() && Some(cur) != self.head && Some(cur) != self.html;
                    if in_head_element {
                        self.insert_text(&t);
                        return;
                    }
                    let trimmed = t.trim_start_matches(SPACE);
                    if self.head.is_some() && trimmed.len() < t.len() {
                        self.insert_text(&t[..t.len() - trimmed.len()]);
                    }
                    if trimmed.is_empty() {
                        return;
                    }
                    self.ensure_body();
                    self.insert_text(trimmed);
                } else if let Some(ti) = self.table_insertion() {
                    // Text directly inside table structure: whitespace stays,
                    // anything else is foster-parented before the table.
                    let is_space = t
                        .chars()
                        .all(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c'));
                    if is_space {
                        self.insert_text(&t);
                    } else {
                        self.foster_text(ti, &t);
                    }
                } else {
                    self.insert_text(&t);
                }
            }
            Token::StartTag {
                name,
                attrs,
                self_closing,
            } => {
                if !self.start_tag_in_svg(&name, &attrs, self_closing) {
                    self.start_tag(&name, attrs)
                }
            }
            Token::EndTag { name } => self.end_tag(&name),
            Token::Eof => {}
        }
    }

    /// Inside `<svg>`, tags follow XML-like rules: `<path/>` has no
    /// content, and names such as `a` or `title` have no HTML meaning. An
    /// HTML tag that can't be part of a drawing ends it. Returns true when
    /// the tag was handled here.
    fn start_tag_in_svg(
        &mut self,
        name: &str,
        attrs: &[(String, String)],
        self_closing: bool,
    ) -> bool {
        let mut svg = None;
        for (i, &n) in self.stack.iter().enumerate().rev() {
            match self.tag_of(n) {
                "svg" => {
                    svg = Some(i);
                    break;
                }
                "foreignobject" | "desc" | "title" => return false,
                _ => {}
            }
        }
        let Some(svg) = svg else {
            if name == "svg" && self_closing && self.body.is_some() {
                let el = self.new_element(name, attrs.to_vec());
                let parent = self.current();
                self.doc.append(parent, el);
                return true;
            }
            return false;
        };
        if ENDS_SVG.contains(&name) || CLOSES_P.contains(&name) {
            // Leave every drawing this one is nested in, too.
            let outer = (0..=svg)
                .find(|&i| self.tag_of(self.stack[i]) == "svg")
                .unwrap_or(svg);
            self.pop_to(outer);
            return false;
        }
        let el = self.new_element(name, attrs.to_vec());
        let parent = self.current();
        self.doc.append(parent, el);
        if !self_closing && self.stack.len() < MAX_DEPTH {
            self.stack.push(el);
        }
        true
    }

    fn start_tag(&mut self, name: &str, attrs: Vec<(String, String)>) {
        match name {
            "html" => {
                let h = self.ensure_html();
                self.merge_attrs(h, attrs);
                return;
            }
            "head" => {
                if self.body.is_none() && !self.head_ended {
                    let h = self.ensure_head();
                    self.merge_attrs(h, attrs);
                    if self.current() != h {
                        self.stack.truncate(1);
                        self.stack.push(h);
                    }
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

        self.ended = Ended::No;
        let in_template = self.body.is_none() && self.template_in_head();
        if self.body.is_none() && !in_template && HEAD_ONLY.contains(&name) {
            let head = self.ensure_head();
            if self.current() != head {
                self.stack.truncate(1);
                self.stack.push(head);
            }
            self.insert_element(name, attrs);
            self.leave_ended_head();
            return;
        }

        if !in_template {
            self.ensure_body();
        }

        if self.table_start_tag(name, &attrs) {
            return;
        }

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
                self.ended = match name {
                    "body" => Ended::Body,
                    _ => Ended::Html,
                };
            }
            "head" => {
                if self.body.is_none() && !self.template_in_head() {
                    self.ensure_head();
                    self.stack.truncate(1);
                    self.head_ended = true;
                }
            }
            "br" => {
                if !self.template_in_head() {
                    self.ensure_body();
                }
                self.insert_element("br", Vec::new());
            }
            "p" => {
                if !self.template_in_head() {
                    self.ensure_body();
                }
                if let Some(i) = self.find_in_scope("p", &[]) {
                    self.pop_to(i);
                } else {
                    // `</p>` with no open p inserts an empty paragraph.
                    let el = self.new_element("p", Vec::new());
                    let parent = self.current();
                    self.doc.append(parent, el);
                }
            }
            "table" | "tbody" | "thead" | "tfoot" | "tr" | "td" | "th" | "caption" | "colgroup"
                if self.body.is_some() =>
            {
                if let Some(i) = self.find_in_table_scope(name) {
                    self.pop_to(i);
                }
            }
            _ => {
                if self.body.is_none() {
                    // End tag of a head element (e.g. </title>), or of
                    // something in a <template>.
                    for i in (1..self.stack.len()).rev() {
                        let t = self.tag_of(self.stack[i]);
                        if t == name && Some(self.stack[i]) != self.head {
                            self.stack.truncate(i);
                            break;
                        }
                        if t == "template" {
                            break;
                        }
                    }
                    self.leave_ended_head();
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

    /// If the insertion point is inside table structure (not inside a cell
    /// or caption), the stack index of the table.
    fn table_insertion(&self) -> Option<usize> {
        let cur = self.tag_of(self.current());
        if !matches!(
            cur,
            "table" | "tbody" | "thead" | "tfoot" | "tr" | "colgroup"
        ) {
            return None;
        }
        self.stack.iter().rposition(|&n| self.tag_of(n) == "table")
    }

    /// "In table" insertion mode: the nearest open table, cell or caption is
    /// a table. Returns the table's stack index. Unlike
    /// [`table_insertion`](Self::table_insertion) this stays true while a
    /// foster-parented element is open.
    fn in_table_mode(&self) -> Option<usize> {
        let floor = self.body_index().map(|b| b + 1).unwrap_or(1);
        for i in (floor..self.stack.len()).rev() {
            match self.tag_of(self.stack[i]) {
                "table" => return Some(i),
                "td" | "th" | "caption" | "template" => return None,
                _ => {}
            }
        }
        None
    }

    /// Index of the nearest open `tag`, searching down to the nearest table
    /// boundary ("table scope").
    fn find_in_table_scope(&self, tag: &str) -> Option<usize> {
        let floor = self.body_index().map(|b| b + 1).unwrap_or(1);
        for i in (floor..self.stack.len()).rev() {
            let t = self.tag_of(self.stack[i]);
            if t == tag {
                return Some(i);
            }
            if matches!(t, "table" | "template") {
                return None;
            }
        }
        None
    }

    /// Pop until the current node is one of `tags` (or the table itself).
    fn clear_back_to(&mut self, tags: &[&str]) {
        while self.stack.len() > 1 {
            let t = self.tag_of(self.current());
            if tags.contains(&t) || t == "table" || t == "html" || t == "body" {
                break;
            }
            self.stack.pop();
        }
    }

    fn insert_implied(&mut self, name: &str) {
        let el = self.new_element(name, Vec::new());
        let parent = self.current();
        self.doc.append(parent, el);
        self.stack.push(el);
    }

    /// Foster parenting: insert before the table at stack index `ti`.
    fn foster_parent_of(&self, ti: usize) -> (NodeId, Option<NodeId>) {
        let table = self.stack[ti];
        match self.doc.parent(table) {
            Some(p) => (p, Some(table)),
            None => (self.stack[ti.saturating_sub(1)], None),
        }
    }

    fn foster_text(&mut self, ti: usize, text: &str) {
        let (parent, before) = self.foster_parent_of(ti);
        // Merge with a text node that is already right before the table.
        let kids = &self.doc.node(parent).children;
        let prev = match before.and_then(|b| kids.iter().position(|&k| k == b)) {
            Some(i) if i > 0 => Some(kids[i - 1]),
            Some(_) => None,
            None => kids.last().copied(),
        };
        if let Some(prev) = prev {
            if let NodeData::Text(t) = &mut self.doc.nodes[prev.0].data {
                t.push_str(text);
                return;
            }
        }
        let n = self.doc.create(NodeData::Text(text.to_string()));
        match before {
            Some(b) => self.doc.insert_before(parent, n, b),
            None => self.doc.append(parent, n),
        }
    }

    /// The table insertion modes. Returns true when the token was handled.
    fn table_start_tag(&mut self, name: &str, attrs: &[(String, String)]) -> bool {
        // In a cell (or caption), a tag that starts new table structure
        // closes the cell first.
        if matches!(
            name,
            "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr"
        ) && self.in_table_mode().is_none()
        {
            let cell = self
                .find_in_table_scope("td")
                .max(self.find_in_table_scope("th"))
                .max(self.find_in_table_scope("caption"));
            if let Some(i) = cell {
                self.pop_to(i);
            }
        }
        // `<colgroup>` only holds `<col>`: anything else closes it.
        if self.tag_of(self.current()) == "colgroup" && name != "col" {
            let top = self.stack.len() - 1;
            self.pop_to(top);
        }
        let Some(ti) = self.in_table_mode() else {
            return false;
        };
        let structural = matches!(
            name,
            "caption"
                | "col"
                | "colgroup"
                | "tbody"
                | "td"
                | "tfoot"
                | "th"
                | "thead"
                | "tr"
                | "table"
        );
        // Inside a foster-parented element, ordinary content goes into it.
        if !structural && self.table_insertion().is_none() {
            return false;
        }
        let attrs = attrs.to_vec();
        match name {
            "caption" | "colgroup" | "tbody" | "thead" | "tfoot" => {
                self.clear_back_to(&[]);
                self.insert_element(name, attrs);
            }
            "col" => {
                if self.tag_of(self.current()) != "colgroup" {
                    self.clear_back_to(&[]);
                    self.insert_implied("colgroup");
                }
                self.insert_element("col", attrs);
            }
            "tr" => {
                self.clear_back_to(&["tbody", "thead", "tfoot"]);
                if self.tag_of(self.current()) == "table" {
                    self.insert_implied("tbody");
                }
                self.insert_element("tr", attrs);
            }
            "td" | "th" => {
                self.clear_back_to(&["tr", "tbody", "thead", "tfoot"]);
                if self.tag_of(self.current()) == "table" {
                    self.insert_implied("tbody");
                }
                if self.tag_of(self.current()) != "tr" {
                    self.insert_implied("tr");
                }
                self.insert_element(name, attrs);
            }
            "table" => {
                // A table directly inside table structure ends the first one.
                self.pop_to(ti);
                self.start_tag(name, attrs);
            }
            "style" | "script" | "template" => self.insert_element(name, attrs),
            "input"
                if attrs
                    .iter()
                    .any(|(n, v)| n == "type" && v.trim().eq_ignore_ascii_case("hidden")) =>
            {
                self.insert_element(name, attrs)
            }
            "form" => {
                // A form in a table is inserted but not kept open.
                let el = self.new_element(name, attrs);
                let parent = self.current();
                self.doc.append(parent, el);
            }
            _ => {
                // Foster parenting: the element goes before the table, and
                // its content follows it there.
                let (parent, before) = self.foster_parent_of(ti);
                let el = self.new_element(name, attrs);
                match before {
                    Some(b) => self.doc.insert_before(parent, el, b),
                    None => self.doc.append(parent, el),
                }
                if !VOID.contains(&name) && self.stack.len() < MAX_DEPTH {
                    self.stack.push(el);
                }
            }
        }
        true
    }

    fn finish(mut self) -> Document {
        self.ensure_body();
        self.doc
    }
}
