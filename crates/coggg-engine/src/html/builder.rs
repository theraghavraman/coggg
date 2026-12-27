//! From tags and text to a tree, by the rules of the HTML standard: what an
//! unclosed `<p>` ends with, where text in a table goes that isn't in a
//! cell, how `<b><i></b></i>` is put in order, and so on.
//!
//! The standard's rules come in *modes*, by the place in the page. Each of
//! them is a function here that takes a token and does what is to be done,
//! or changes the mode and gives the token back, to be read by the rules of
//! the new one.

use super::foreign;
use super::names::Tag;
use super::quirks;
use super::tokenizer::{self, Attrs, Doctype, Reading, Tokenizer};
use super::MAX_DEPTH;
use crate::dom::{Document, ElementData, NodeData, NodeId, Ns};

mod body;
mod stack;
mod table;
mod top;

use stack::{Open, Scope, Stack};

/// The standard's insertion modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Initial,
    BeforeHtml,
    BeforeHead,
    InHead,
    InHeadNoscript,
    AfterHead,
    InBody,
    Text,
    InTable,
    InCaption,
    InColumnGroup,
    InTableBody,
    InRow,
    InCell,
    InTemplate,
    AfterBody,
    InFrameset,
    AfterFrameset,
    AfterAfterBody,
    AfterAfterFrameset,
}

/// A start tag.
struct Start {
    tag: Tag,
    name: String,
    attrs: Attrs,
    self_closing: bool,
}

/// A token, with names looked up.
enum Tok {
    Doctype(Doctype),
    Start(Start),
    End(Tag, String),
    Text(String),
    Comment(String),
    Eof,
}

impl From<tokenizer::Token> for Tok {
    fn from(t: tokenizer::Token) -> Tok {
        match t {
            tokenizer::Token::Doctype(d) => Tok::Doctype(d),
            tokenizer::Token::StartTag {
                name,
                attrs,
                self_closing,
            } => Tok::Start(Start {
                tag: Tag::of(&name),
                name,
                attrs,
                self_closing,
            }),
            tokenizer::Token::EndTag { name } => Tok::End(Tag::of(&name), name),
            tokenizer::Token::Text(t) => Tok::Text(t),
            tokenizer::Token::Comment(c) => Tok::Comment(c),
            tokenizer::Token::Eof => Tok::Eof,
        }
    }
}

/// What a rule leaves to do: nothing, or the token for the rules of the
/// mode that is on now.
type Left = Option<Tok>;

/// The element that a piece of HTML is read for (`innerHTML`).
#[derive(Clone, Debug)]
pub struct Context {
    pub element: ElementData,
    /// The page is shown by the old rules.
    pub quirks: bool,
    /// The element is a form or in one.
    pub in_form: bool,
}

/// An entry of the list of formatting elements that go on after a misplaced
/// end tag.
#[derive(Clone, Copy, PartialEq)]
enum Active {
    /// The start of a cell or the like: what is before it stays outside.
    Marker,
    Element(NodeId, Tag),
}

/// Where a new node goes: into `parent`, and there in front of `before`.
#[derive(Clone, Copy)]
struct Place {
    parent: NodeId,
    before: Option<NodeId>,
}

pub struct Builder<'a> {
    doc: Document,
    tokens: Tokenizer<'a>,
    mode: Mode,
    /// The mode to go back to after an element that holds only text.
    after_text: Mode,
    /// The modes of the open `<template>`s.
    template_modes: Vec<Mode>,
    stack: Stack,
    active: Vec<Active>,
    head: Option<NodeId>,
    form: Option<NodeId>,
    context: Option<(Context, Tag)>,
    scripting: bool,
    quirks: bool,
    frameset_ok: bool,
    /// What doesn't fit into a table goes in front of it.
    foster: bool,
    /// A line end right after `<pre>` isn't there.
    skip_newline: bool,
    /// How many more copies of formatting elements may be made. Without a
    /// limit, a small page could ask for more memory than there is.
    copies_left: usize,
    /// Something was moved, or taken out of the middle of the stack: from
    /// then on, the page may be deeper than the stack.
    moved: bool,
    done: bool,
}

fn space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0c' | '\r')
}

/// The space that a text begins with, and the rest.
fn split_space(text: &str) -> (&str, &str) {
    let rest = text.trim_start_matches(space);
    text.split_at(text.len() - rest.len())
}

/// The end tags that open what is missing, too.
fn opens_all(tag: Tag) -> bool {
    matches!(tag, Tag::Head | Tag::Body | Tag::Html | Tag::Br)
}

/// Start tags that belong into the head wherever they are.
fn for_head(tag: Tag) -> bool {
    use Tag::*;
    matches!(
        tag,
        Base | Basefont | Bgsound | Link | Meta | Noframes | Script | Style | Template | Title
    )
}

/// The document for a whole page.
pub fn page(text: &str, scripting: bool) -> Document {
    let mut b = Builder::new(text, scripting);
    b.run();
    b.finish()
}

/// The document for a piece of a page: what is in it is in the `<html>` of
/// the document.
pub fn piece(text: &str, context: Context) -> (Document, NodeId) {
    let mut b = Builder::new(text, true);
    let root = b.start_piece(context);
    b.run();
    (b.finish(), root)
}

impl<'a> Builder<'a> {
    fn new(text: &'a str, scripting: bool) -> Self {
        Builder {
            doc: Document::new(),
            tokens: Tokenizer::new(text),
            mode: Mode::Initial,
            after_text: Mode::Initial,
            template_modes: Vec::new(),
            stack: Stack::default(),
            active: Vec::new(),
            head: None,
            form: None,
            context: None,
            scripting,
            quirks: false,
            frameset_ok: true,
            foster: false,
            skip_newline: false,
            copies_left: 10_000 + text.len() / 4,
            moved: false,
            done: false,
        }
    }

    fn start_piece(&mut self, context: Context) -> NodeId {
        let e = &context.element;
        let tag = Tag::of(&e.tag);
        if e.ns == Ns::Html {
            self.tokens.reading = tokenizer::reading_in(&e.tag, self.scripting);
        }
        self.quirks = context.quirks;
        if context.in_form {
            // Only that there is one counts.
            self.form = Some(self.element("form".into(), Attrs::new(), Ns::Html));
        }
        if tag == Tag::Template && e.ns == Ns::Html {
            self.template_modes.push(Mode::InTemplate);
        }
        self.context = Some((context, tag));
        let root = self.element("html".into(), Attrs::new(), Ns::Html);
        self.doc.append(self.doc.root(), root);
        self.stack.push(root, Tag::Html, Ns::Html);
        self.reset_mode();
        root
    }

    fn run(&mut self) {
        while !self.done {
            let foreign = self.around().is_some_and(|(_, ns)| ns != Ns::Html);
            let mut token = Tok::from(self.tokens.next(foreign));
            if std::mem::take(&mut self.skip_newline) {
                if let Tok::Text(t) = &mut token {
                    if t.starts_with('\n') {
                        t.remove(0);
                    }
                }
            }
            if !matches!(&token, Tok::Text(t) if t.is_empty()) {
                self.process(token);
            }
        }
    }

    fn finish(mut self) -> Document {
        if self.moved {
            self.doc.limit_depth(MAX_DEPTH + 2);
        }
        self.doc.scripting = self.scripting;
        self.doc.stock_templates();
        self.doc
    }

    /// The innermost open element; for a piece of a page, the outermost one
    /// is the element that it is for.
    fn around(&self) -> Option<(Tag, Ns)> {
        match &self.context {
            Some((c, tag)) if self.stack.len() == 1 => Some((*tag, c.element.ns)),
            _ => self.stack.last().map(|o| (o.tag, o.ns)),
        }
    }

    fn process(&mut self, token: Tok) {
        let left = match self.is_foreign(&token) {
            true => self.foreign(token),
            false => Some(token),
        };
        self.process_html(left);
    }

    /// By the rules of the mode, and of the next one where it changes.
    fn process_html(&mut self, mut left: Left) {
        while let Some(token) = left {
            left = self.by_mode(self.mode, token);
        }
    }

    fn by_mode(&mut self, mode: Mode, token: Tok) -> Left {
        match mode {
            Mode::Initial => self.initial(token),
            Mode::BeforeHtml => self.before_html(token),
            Mode::BeforeHead => self.before_head(token),
            Mode::InHead => self.in_head(token),
            Mode::InHeadNoscript => self.in_head_noscript(token),
            Mode::AfterHead => self.after_head(token),
            Mode::InBody => self.in_body(token),
            Mode::Text => self.in_text(token),
            Mode::InTable => self.in_table(token),
            Mode::InCaption => self.in_caption(token),
            Mode::InColumnGroup => self.in_column_group(token),
            Mode::InTableBody => self.in_table_body(token),
            Mode::InRow => self.in_row(token),
            Mode::InCell => self.in_cell(token),
            Mode::InTemplate => self.in_template(token),
            Mode::AfterBody => self.after_body(token),
            Mode::InFrameset => self.in_frameset(token),
            Mode::AfterFrameset => self.after_frameset(token),
            Mode::AfterAfterBody => self.after_after_body(token),
            Mode::AfterAfterFrameset => self.after_after_frameset(token),
        }
    }

    // ------------------------------------------------- drawings, formulas

    /// Whether the rules for drawings and formulas are for this token.
    fn is_foreign(&self, token: &Tok) -> bool {
        let Some((tag, ns)) = self.around() else {
            return false;
        };
        if ns == Ns::Html || matches!(token, Tok::Eof) {
            return false;
        }
        let start = match token {
            Tok::Start(s) => Some(s.tag),
            Tok::Text(_) => None,
            _ => return true,
        };
        let math = |t| matches!(t, Tag::Mglyph | Tag::Malignmark);
        let as_html = (ns == Ns::MathMl
            && ((foreign::math_text(tag) && !start.is_some_and(math))
                || (tag == Tag::AnnotationXml && start == Some(Tag::Svg))))
            || self.holds_html(tag, ns);
        !as_html
    }

    /// Take an element off the stack whose content stays open.
    fn take_out(&mut self, id: NodeId) {
        if let Some(i) = self.stack.place_of(id) {
            self.stack.remove(i);
            self.moved = true;
        }
    }

    fn holds_html(&self, tag: Tag, ns: Ns) -> bool {
        let data = match &self.context {
            Some((c, _)) if self.stack.len() == 1 => Some(&c.element),
            _ => self.stack.last().and_then(|o| self.doc.element(o.id)),
        };
        foreign::holds_html(ns, tag, data.and_then(|e| e.attr("encoding")))
    }

    fn foreign(&mut self, token: Tok) -> Left {
        match token {
            Tok::Text(t) => {
                if !t.chars().all(|c| space(c) || c == '\0') {
                    self.frameset_ok = false;
                }
                self.insert_text(t.replace('\0', "\u{FFFD}"));
            }
            Tok::Comment(c) => self.insert_comment(c),
            Tok::Start(s) if foreign::breaks_out(s.tag, &s.attrs) => {
                self.leave_foreign();
                return Some(Tok::Start(s));
            }
            Tok::End(tag @ (Tag::Br | Tag::P), name) => {
                self.leave_foreign();
                return Some(Tok::End(tag, name));
            }
            Tok::Start(s) => {
                let ns = self.around().map_or(Ns::Html, |a| a.1);
                self.insert_foreign(s, ns);
            }
            Tok::End(tag, name) => return self.end_foreign(tag, name),
            Tok::Doctype(_) | Tok::Eof => {}
        }
        None
    }

    /// Close all up to where there may be HTML again.
    fn leave_foreign(&mut self) {
        while let Some(o) = self.stack.last() {
            let text = o.ns == Ns::MathMl && foreign::math_text(o.tag);
            let encoding = self.doc.element(o.id).and_then(|e| e.attr("encoding"));
            if o.ns == Ns::Html || text || foreign::holds_html(o.ns, o.tag, encoding) {
                break;
            }
            self.stack.pop();
        }
    }

    fn end_foreign(&mut self, tag: Tag, name: String) -> Left {
        for i in (1..self.stack.len()).rev() {
            let o = self.stack[i];
            if o.ns == Ns::Html {
                return Some(Tok::End(tag, name));
            }
            if self.doc.tag(o.id) == Some(&name) {
                self.stack.truncate(i);
                return None;
            }
        }
        // For a piece of a page, the root stands for an element that isn't
        // in it.
        None
    }

    fn insert_foreign(&mut self, s: Start, ns: Ns) {
        let id = self.element(s.name, s.attrs, ns);
        self.insert(id);
        if !s.self_closing && self.stack.len() < MAX_DEPTH {
            self.stack.push(id, s.tag, ns);
        }
    }

    // ------------------------------------------------------ making nodes

    fn element(&mut self, tag: String, attrs: Attrs, ns: Ns) -> NodeId {
        let data = ElementData { tag, attrs, ns };
        self.doc.create(NodeData::Element(data))
    }

    /// Where the next node goes.
    fn place(&self) -> Place {
        match self.stack.last() {
            Some(o) => self.place_in(o),
            None => Place {
                parent: self.doc.root(),
                before: None,
            },
        }
    }

    /// Where a node goes that is to be in `target`: in front of the table,
    /// if that is a table and the node doesn't fit there.
    fn place_in(&self, target: Open) -> Place {
        let inside = |parent| Place {
            parent,
            before: None,
        };
        if !(self.foster && target.ns == Ns::Html && target.tag.is_table_part()) {
            return inside(target.id);
        }
        let table = self.stack.last_of(Tag::Table);
        let template = self.stack.last_of(Tag::Template);
        if let Some(t) = template.filter(|t| table.is_none_or(|b| *t > b)) {
            return inside(self.stack[t].id);
        }
        let Some(t) = table else {
            return inside(self.stack[0].id);
        };
        let id = self.stack[t].id;
        match self.doc.parent(id) {
            Some(parent) => Place {
                parent,
                before: Some(id),
            },
            None => inside(self.stack[t - 1].id),
        }
    }

    fn put(&mut self, id: NodeId, at: Place) {
        match at.before {
            Some(b) => self.doc.insert_before(at.parent, id, b),
            None => self.doc.append(at.parent, id),
        }
    }

    fn insert(&mut self, id: NodeId) {
        self.put(id, self.place());
    }

    fn insert_comment(&mut self, text: String) {
        let id = self.doc.create(NodeData::Comment(text));
        self.insert(id);
    }

    fn insert_text(&mut self, text: String) {
        if text.is_empty() {
            return;
        }
        let at = self.place();
        let kids = &self.doc.node(at.parent).children;
        // The table is nearly always the last one.
        let last = match at.before {
            Some(b) => {
                let i = kids.iter().rposition(|k| *k == b);
                i.and_then(|i| kids.get(i.checked_sub(1)?)).copied()
            }
            None => kids.last().copied(),
        };
        if !last.is_some_and(|l| self.doc.add_text(l, &text)) {
            let id = self.doc.create(NodeData::Text(text));
            self.put(id, at);
        }
    }

    /// Put in an element that is left open. When too many are open already
    /// it is put in but isn't open, so that what follows goes next to it:
    /// all that reads the tree later can then rely on it not being too deep.
    /// Returns whether it is open.
    fn open(&mut self, s: Start) -> (NodeId, bool) {
        let id = self.element(s.name, s.attrs, Ns::Html);
        self.insert(id);
        let fits = self.stack.len() < MAX_DEPTH;
        if fits {
            self.stack.push(id, s.tag, Ns::Html);
        }
        (id, fits)
    }

    /// Put in an element that nothing can be in.
    fn insert_empty(&mut self, s: Start) {
        let id = self.element(s.name, s.attrs, Ns::Html);
        self.insert(id);
    }

    /// An element that isn't written in the page but has to be there.
    fn open_missing(&mut self, tag: Tag, name: &str) -> NodeId {
        self.open(Start {
            tag,
            name: name.into(),
            attrs: Attrs::new(),
            self_closing: false,
        })
        .0
    }

    /// An element that holds only text.
    fn open_text(&mut self, s: Start) {
        let (tag, reading) = (s.tag, tokenizer::reading_in(&s.name, true));
        let id = self.element(s.name, s.attrs, Ns::Html);
        self.insert(id);
        self.stack.push(id, tag, Ns::Html);
        self.tokens.reading = reading;
        self.after_text = self.mode;
        self.mode = Mode::Text;
    }

    /// Attributes of a second `<html>` or `<body>`: those that are new.
    fn merge_attrs(&mut self, id: NodeId, attrs: Attrs) {
        for (n, v) in attrs {
            let Some(e) = self.doc.element(id) else {
                return;
            };
            // No page needs that many, and each is compared with all.
            if e.attrs.len() < 1000 && e.attr(&n).is_none() {
                self.doc.set_attr(id, &n, &v);
            }
        }
    }

    // ------------------------------------------------------------- modes

    /// Find the mode by what is open.
    fn reset_mode(&mut self) {
        for i in (0..self.stack.len()).rev() {
            let last = i == 0;
            let o = self.stack[i];
            let (tag, ns) = match &self.context {
                Some((c, tag)) if last => (*tag, c.element.ns),
                _ => (o.tag, o.ns),
            };
            if ns == Ns::Html {
                if let Some(mode) = self.mode_in(tag, last) {
                    self.mode = mode;
                    return;
                }
            }
        }
        self.mode = Mode::InBody;
    }

    fn mode_in(&self, tag: Tag, last: bool) -> Option<Mode> {
        Some(match tag {
            Tag::Td | Tag::Th if !last => Mode::InCell,
            Tag::Tr => Mode::InRow,
            Tag::Tbody | Tag::Thead | Tag::Tfoot => Mode::InTableBody,
            Tag::Caption => Mode::InCaption,
            Tag::Colgroup => Mode::InColumnGroup,
            Tag::Table => Mode::InTable,
            Tag::Template => *self.template_modes.last()?,
            Tag::Head if !last => Mode::InHead,
            Tag::Body => Mode::InBody,
            Tag::Frameset => Mode::InFrameset,
            Tag::Html if self.head.is_none() => Mode::BeforeHead,
            Tag::Html => Mode::AfterHead,
            _ => return None,
        })
    }

    fn has_template(&self) -> bool {
        self.stack.has(Tag::Template)
    }

    // -------------------------------------------------------- end of tags

    /// Close what ends by itself, but not `except`.
    fn close_implied(&mut self, except: Option<Tag>) {
        while let Some(o) = self.stack.last() {
            let ends = o.ns == Ns::Html && o.tag.ends_by_itself();
            if !ends || Some(o.tag) == except {
                break;
            }
            self.stack.pop();
        }
    }

    fn close_p(&mut self) {
        if let Some(i) = self.stack.find(Tag::P, Scope::Button) {
            self.stack.truncate(i);
        }
    }

    // ----------------------------------------- formatting elements

    /// Forget the formatting elements of a cell that is over.
    fn clear_active(&mut self) {
        while self.active.pop().is_some_and(|a| a != Active::Marker) {}
    }

    /// Add one to the list. Of the same kind there are three at most:
    /// otherwise a page that never closes its `<b>`s would get more of them
    /// with every paragraph.
    fn activate(&mut self, id: NodeId, tag: Tag) {
        let mut same = Vec::new();
        for (i, a) in self.active.iter().enumerate().rev() {
            match a {
                Active::Marker => break,
                Active::Element(o, t) if *t == tag && self.same_attrs(*o, id) => same.push(i),
                Active::Element(..) => {}
            }
        }
        if same.len() >= 3 {
            self.active.remove(same[same.len() - 1]);
        }
        self.active.push(Active::Element(id, tag));
    }

    fn same_attrs(&self, a: NodeId, b: NodeId) -> bool {
        let (Some(a), Some(b)) = (self.doc.element(a), self.doc.element(b)) else {
            return false;
        };
        if a.attrs.len() != b.attrs.len() {
            return false;
        }
        let sorted = |e: &ElementData| {
            let mut all: Vec<_> = e.attrs.clone();
            all.sort();
            all
        };
        a.attrs == b.attrs || (a.attrs.len() > 1 && sorted(a) == sorted(b))
    }

    /// Open the formatting elements again that something closed before
    /// their own end tag was there.
    fn reopen(&mut self) {
        let is_open = |a: &Active| match a {
            Active::Marker => true,
            Active::Element(id, _) => self.stack.place_of(*id).is_some(),
        };
        let first = match self.active.iter().rposition(is_open) {
            Some(i) => i + 1,
            None => 0,
        };
        for i in first..self.active.len() {
            if self.copies_left == 0 {
                self.active.truncate(i);
                return;
            }
            if self.stack.len() >= MAX_DEPTH {
                return;
            }
            self.copies_left -= 1;
            let Active::Element(id, tag) = self.active[i] else {
                return;
            };
            let copy = self.copy_of(id);
            self.insert(copy);
            self.stack.push(copy, tag, Ns::Html);
            self.active[i] = Active::Element(copy, tag);
        }
    }

    /// The same element once more, without what is in it.
    fn copy_of(&mut self, id: NodeId) -> NodeId {
        let data = self.doc.node(id).data.clone();
        self.doc.create(data)
    }

    /// The place in the list of the last element of this name, since the
    /// last marker.
    fn last_active(&self, tag: Tag) -> Option<(usize, NodeId)> {
        let all = self.active.iter().enumerate().rev();
        let mut all = all.take_while(|(_, a)| **a != Active::Marker);
        all.find_map(|(i, a)| match a {
            Active::Element(id, t) if *t == tag => Some((i, *id)),
            _ => None,
        })
    }

    fn active_place(&self, id: NodeId) -> Option<usize> {
        let is = |a: &Active| matches!(a, Active::Element(i, _) if *i == id);
        self.active.iter().rposition(is)
    }
}
