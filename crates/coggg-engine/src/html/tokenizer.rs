//! HTML tokenizer: markup in, tags, text and comments out, by the rules of
//! the HTML standard. It never fails: broken markup becomes text, a comment
//! or nothing, just as the standard says.
//!
//! How text is read depends on where it is (`a < b` in a script is no tag),
//! and only the tree builder knows that. So it asks for one token at a time
//! and may set [`Tokenizer::reading`] in between.

use super::entities;
use std::borrow::Cow;
use std::collections::HashSet;

/// Names and values of a tag's attributes, as written.
pub type Attrs = Vec<(String, String)>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    Doctype(Doctype),
    StartTag {
        name: String,
        attrs: Attrs,
        self_closing: bool,
    },
    EndTag {
        name: String,
    },
    /// All text up to the next token, with its character references
    /// replaced. U+0000 can still be in it: what becomes of that depends on
    /// the place.
    Text(String),
    Comment(String),
    Eof,
}

/// `<!DOCTYPE name PUBLIC "public" "system">`
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Doctype {
    pub name: Option<String>,
    pub public: Option<String>,
    pub system: Option<String>,
    /// It was so wrong that the page is shown as old browsers did.
    pub force_quirks: bool,
}

/// What kind of text comes next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    /// Ordinary content with tags.
    Markup,
    /// Only text, but with character references: `<title>`, `<textarea>`.
    Escapable,
    /// Only text: `<style>` and others.
    Raw,
    Script,
    /// Only text up to the end of the page.
    Plain,
    /// In `<![CDATA[`.
    Cdata,
}

/// How text between tags of this element is read when nothing says
/// otherwise.
pub fn reading_in(tag: &str, scripting: bool) -> Reading {
    match tag {
        "title" | "textarea" => Reading::Escapable,
        "style" | "xmp" | "iframe" | "noembed" | "noframes" => Reading::Raw,
        "noscript" if scripting => Reading::Raw,
        "script" => Reading::Script,
        "plaintext" => Reading::Plain,
        _ => Reading::Markup,
    }
}

/// All tokens of a text, without a tree builder.
pub fn tokenize(input: &str) -> Vec<Token> {
    let input = newlines(input);
    let mut t = Tokenizer::new(&input);
    let mut all = Vec::new();
    while all.last() != Some(&Token::Eof) {
        let token = t.next(false);
        if let Token::StartTag { name, .. } = &token {
            t.reading = reading_in(name, false);
        }
        all.push(token);
    }
    all
}

/// The text with every line end written as one `\n`.
pub fn newlines(input: &str) -> Cow<'_, str> {
    if !input.contains('\r') {
        return Cow::Borrowed(input);
    }
    Cow::Owned(input.replace("\r\n", "\n").replace('\r', "\n"))
}

pub struct Tokenizer<'a> {
    text: &'a str,
    pos: usize,
    pub reading: Reading,
    /// The name of the last start tag: only an end tag of that name ends
    /// raw text.
    pub last_start: String,
    /// Text read since the last token.
    run: String,
    /// The token after that text.
    ready: Option<Token>,
}

fn space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\x0c')
}

/// Whether a tag's name is over here.
fn ends_name(b: u8) -> bool {
    space(b) || matches!(b, b'/' | b'>')
}

/// The text with U+0000 made visible, as nearly everywhere.
fn clean(s: &str) -> Cow<'_, str> {
    match s.contains('\0') {
        true => Cow::Owned(s.replace('\0', "\u{FFFD}")),
        false => Cow::Borrowed(s),
    }
}

fn small(s: &str) -> String {
    let mut s = clean(s).into_owned();
    s.make_ascii_lowercase();
    s
}

impl<'a> Tokenizer<'a> {
    /// `text` must have its line ends made the same already (see
    /// [`newlines`]).
    pub fn new(text: &'a str) -> Self {
        Tokenizer {
            text,
            pos: 0,
            reading: Reading::Markup,
            last_start: String::new(),
            run: String::new(),
            ready: None,
        }
    }

    fn rest(&self) -> &'a str {
        &self.text[self.pos..]
    }

    fn peek(&self) -> Option<u8> {
        self.at(0)
    }

    fn at(&self, offset: usize) -> Option<u8> {
        self.text.as_bytes().get(self.pos + offset).copied()
    }

    /// Where the first byte from here on is that `stop` fits, or the end.
    fn find(&self, stop: impl Fn(u8) -> bool) -> usize {
        let rest = &self.text.as_bytes()[self.pos..];
        match rest.iter().position(|b| stop(*b)) {
            Some(i) => self.pos + i,
            None => self.text.len(),
        }
    }

    /// What there is up to `end`, which is then the new place.
    fn take(&mut self, end: usize) -> &'a str {
        let s = &self.text[self.pos..end];
        self.pos = end;
        s
    }

    fn take_until(&mut self, stop: impl Fn(u8) -> bool) -> &'a str {
        self.take(self.find(stop))
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(space) {
            self.pos += 1;
        }
    }

    /// Go past `word`, in small or capital letters, if it is next.
    fn skip_word(&mut self, word: &str) -> bool {
        let next = self.text.as_bytes()[self.pos..].get(..word.len());
        let is = next.is_some_and(|n| n.eq_ignore_ascii_case(word.as_bytes()));
        if is {
            self.pos += word.len();
        }
        is
    }

    /// The next token. `foreign` says that it is inside a drawing or a
    /// formula, where `<![CDATA[` has a meaning.
    pub fn next(&mut self, foreign: bool) -> Token {
        let token = match self.ready.take() {
            Some(t) => t,
            None => self.read(foreign),
        };
        if self.run.is_empty() {
            return token;
        }
        self.ready = Some(token);
        Token::Text(std::mem::take(&mut self.run))
    }

    /// Read up to the end of the next token that isn't text. Text goes to
    /// `run`.
    fn read(&mut self, foreign: bool) -> Token {
        while self.pos < self.text.len() {
            let token = match self.reading {
                Reading::Markup => self.markup(foreign),
                Reading::Escapable => self.raw(true),
                Reading::Raw => self.raw(false),
                Reading::Script => self.script(),
                Reading::Plain => {
                    let all = self.take(self.text.len());
                    self.run.push_str(&clean(all));
                    None
                }
                Reading::Cdata => self.cdata(),
            };
            if let Some(t) = token {
                return t;
            }
        }
        Token::Eof
    }

    /// Text up to the next tag or reference, or that.
    fn markup(&mut self, foreign: bool) -> Option<Token> {
        let text = self.take_until(|b| matches!(b, b'<' | b'&'));
        self.run.push_str(text);
        match (self.peek()?, self.at(1)) {
            (b'&', _) => {
                self.pos += 1;
                self.reference();
                None
            }
            (_, Some(b'!')) => {
                self.pos += 2;
                self.declaration(foreign)
            }
            (_, Some(b'?')) => {
                self.pos += 1;
                Some(self.bogus_comment())
            }
            (_, Some(b'/')) => match self.at(2) {
                Some(c) if c.is_ascii_alphabetic() => {
                    self.pos += 2;
                    self.tag(true)
                }
                Some(b'>') => {
                    self.pos += 3;
                    None
                }
                Some(_) => {
                    self.pos += 2;
                    Some(self.bogus_comment())
                }
                None => {
                    let end = self.take(self.text.len());
                    self.run.push_str(end);
                    None
                }
            },
            (_, Some(c)) if c.is_ascii_alphabetic() => {
                self.pos += 1;
                self.tag(false)
            }
            _ => {
                self.pos += 1;
                self.run.push('<');
                None
            }
        }
    }

    /// Text that only the end tag of its element ends.
    fn raw(&mut self, references: bool) -> Option<Token> {
        let text = self.take_until(|b| b == b'<' || (references && b == b'&'));
        self.run.push_str(&clean(text));
        match self.peek()? {
            b'<' if self.ends_raw(self.pos) => {
                self.pos += 2;
                self.reading = Reading::Markup;
                self.tag(true)
            }
            b'<' => {
                self.pos += 1;
                self.run.push('<');
                None
            }
            _ => {
                self.pos += 1;
                self.reference();
                None
            }
        }
    }

    /// Whether the end tag of the last start tag is at `at`.
    fn ends_raw(&self, at: usize) -> bool {
        let name = self.last_start.as_bytes();
        let Some(rest) = self.text.as_bytes()[at..].strip_prefix(b"</") else {
            return false;
        };
        !name.is_empty()
            && rest.len() > name.len()
            && rest[..name.len()].eq_ignore_ascii_case(name)
            && ends_name(rest[name.len()])
    }

    fn script(&mut self) -> Option<Token> {
        let text = self.take(self.script_end());
        self.run.push_str(&clean(text));
        self.peek()?;
        self.pos += 2;
        self.reading = Reading::Markup;
        self.tag(true)
    }

    /// Where the end tag of the script is, or the end of the page.
    ///
    /// Old pages put scripts into comments, and in those scripts wrote
    /// others as text. So between `<!--` and `-->` a `<script` has an end of
    /// its own, which isn't that of the script.
    fn script_end(&self) -> usize {
        #[derive(PartialEq)]
        enum In {
            Script,
            Comment,
            Inner,
        }
        let b = self.text.as_bytes();
        let mut at = self.pos;
        let mut inside = In::Script;
        let mut dashes = 0;
        while at < b.len() {
            let c = b[at];
            if c != b'<' {
                match c {
                    b'-' if inside != In::Script => dashes += 1,
                    b'>' if dashes >= 2 => (inside, dashes) = (In::Script, 0),
                    _ => dashes = 0,
                }
                at += 1;
                continue;
            }
            dashes = 0;
            if inside != In::Inner && self.ends_raw(at) {
                return at;
            }
            at += 1;
            match inside {
                In::Script if b[at..].starts_with(b"!--") => {
                    (inside, dashes) = (In::Comment, 2);
                    at += 3;
                }
                In::Script => {}
                In::Comment => {
                    if says_script(&b[at..]) {
                        inside = In::Inner;
                        at += 7;
                    }
                }
                In::Inner => {
                    if b[at..].starts_with(b"/") && says_script(&b[at + 1..]) {
                        inside = In::Comment;
                        at += 8;
                    }
                }
            }
        }
        at
    }

    fn cdata(&mut self) -> Option<Token> {
        let end = self.rest().find("]]>").map(|i| self.pos + i);
        let text = self.take(end.unwrap_or(self.text.len()));
        self.run.push_str(text);
        if end.is_some() {
            self.pos += 3;
            self.reading = Reading::Markup;
        }
        None
    }

    /// A character reference; the place is after its `&`.
    fn reference(&mut self) {
        let mut run = std::mem::take(&mut self.run);
        self.reference_into(&mut run, false);
        self.run = run;
    }

    fn reference_into(&mut self, out: &mut String, in_attribute: bool) {
        if self.peek() == Some(b'#') {
            return self.number_into(out);
        }
        let Some((name, stands_for)) = entities::longest(self.rest()) else {
            return out.push('&');
        };
        // Old addresses have `?a=1&copy=2` in them.
        let goes_on = |b: u8| b == b'=' || b.is_ascii_alphanumeric();
        if in_attribute && !name.ends_with(';') && self.at(name.len()).is_some_and(goes_on) {
            return out.push('&');
        }
        self.pos += name.len();
        out.push_str(stands_for);
    }

    /// `&#65;` or `&#x41;`; the place is at the `#`.
    fn number_into(&mut self, out: &mut String) {
        let hex = matches!(self.at(1), Some(b'x' | b'X'));
        let start = self.pos;
        self.pos += if hex { 2 } else { 1 };
        let digits = self.take_until(|b| match hex {
            true => !b.is_ascii_hexdigit(),
            false => !b.is_ascii_digit(),
        });
        if digits.is_empty() {
            self.pos = start;
            return out.push('&');
        }
        let base = if hex { 16 } else { 10 };
        // Too large a number is as wrong as one that no character has.
        let n = u32::from_str_radix(digits, base).unwrap_or(u32::MAX);
        out.push(entities::numbered(n));
        if self.peek() == Some(b';') {
            self.pos += 1;
        }
    }

    /// A tag; the place is at its name. `None` if the page ends in it: then
    /// it isn't there.
    fn tag(&mut self, end: bool) -> Option<Token> {
        let name = small(self.take_until(ends_name));
        let (attrs, self_closing) = self.attributes()?;
        if end {
            return Some(Token::EndTag { name });
        }
        self.last_start.clone_from(&name);
        Some(Token::StartTag {
            name,
            attrs,
            self_closing,
        })
    }

    /// Attributes up to the closing `>`, and whether there is a `/` before
    /// that.
    fn attributes(&mut self) -> Option<(Attrs, bool)> {
        let mut attrs = Attrs::new();
        // The names, once there are too many to look through each time.
        let mut names: HashSet<String> = HashSet::new();
        loop {
            self.skip_space();
            match self.peek()? {
                b'>' => {
                    self.pos += 1;
                    return Some((attrs, false));
                }
                b'/' => {
                    self.pos += 1;
                    if self.peek()? == b'>' {
                        self.pos += 1;
                        return Some((attrs, true));
                    }
                    continue;
                }
                _ => {}
            }
            let (name, value) = self.attribute()?;
            let known = match attrs.len() {
                0..=30 => attrs.iter().any(|(n, _)| *n == name),
                n => {
                    if names.is_empty() {
                        names.extend(attrs[..n].iter().map(|(n, _)| n.clone()));
                    }
                    !names.insert(name.clone())
                }
            };
            if !known {
                attrs.push((name, value));
            }
        }
    }

    fn attribute(&mut self) -> Option<(String, String)> {
        // A `=` can only be the first letter of a name.
        let first = self.pos;
        let after = |b: u8| ends_name(b) || b == b'=';
        self.pos += usize::from(self.peek() == Some(b'='));
        self.pos = self.find(after);
        let name = small(&self.text[first..self.pos]);
        self.skip_space();
        if self.peek()? != b'=' {
            return Some((name, String::new()));
        }
        self.pos += 1;
        self.skip_space();
        let value = match self.peek()? {
            quote @ (b'"' | b'\'') => {
                self.pos += 1;
                let end = self.find(|b| b == quote);
                let value = self.value(end);
                self.peek()?;
                self.pos += 1;
                value
            }
            b'>' => String::new(),
            _ => {
                let end = self.find(|b| space(b) || b == b'>');
                self.value(end)
            }
        };
        Some((name, value))
    }

    /// An attribute's value, which goes up to `end`.
    fn value(&mut self, end: usize) -> String {
        let mut out = String::new();
        while let Some(i) = self.text[self.pos..end].find('&') {
            let text = self.take(self.pos + i);
            out.push_str(&clean(text));
            self.pos += 1;
            self.reference_into(&mut out, true);
        }
        out.push_str(&clean(self.take(end)));
        out
    }

    /// After `<!`.
    fn declaration(&mut self, foreign: bool) -> Option<Token> {
        if self.skip_word("--") {
            return Some(self.comment());
        }
        if self.skip_word("doctype") {
            return Some(Token::Doctype(self.doctype()));
        }
        if foreign && self.rest().starts_with("[CDATA[") {
            self.pos += 7;
            self.reading = Reading::Cdata;
            return None;
        }
        Some(self.bogus_comment())
    }

    /// Something that is no markup: a comment up to the next `>`.
    fn bogus_comment(&mut self) -> Token {
        let text = self.take_until(|b| b == b'>');
        self.pos = self.text.len().min(self.pos + 1);
        Token::Comment(clean(text).into_owned())
    }

    /// After `<!--`.
    fn comment(&mut self) -> Token {
        let rest = self.rest();
        for (short, len) in [(">", 1), ("->", 2)] {
            if rest.starts_with(short) {
                self.pos += len;
                return Token::Comment(String::new());
            }
        }
        let b = rest.as_bytes();
        for i in 0..b.len() {
            let len = match &b[i..] {
                [b'-', b'-', b'>', ..] => 3,
                [b'-', b'-', b'!', b'>', ..] => 4,
                _ => continue,
            };
            self.pos += i + len;
            return Token::Comment(clean(&rest[..i]).into_owned());
        }
        // The page ends in it, perhaps in the middle of its end.
        self.pos = self.text.len();
        let ends = ["--!", "--", "-"];
        let text = ends.iter().find_map(|e| rest.strip_suffix(e));
        Token::Comment(clean(text.unwrap_or(rest)).into_owned())
    }

    /// After `<!doctype`.
    fn doctype(&mut self) -> Doctype {
        let mut d = Doctype::default();
        // Whether all was well up to where the rest doesn't matter.
        d.force_quirks = self.doctype_parts(&mut d).is_none();
        self.take_until(|b| b == b'>');
        self.pos = self.text.len().min(self.pos + 1);
        d
    }

    /// `None` where it goes wrong.
    fn doctype_parts(&mut self, d: &mut Doctype) -> Option<()> {
        self.skip_space();
        if self.peek()? == b'>' {
            return None;
        }
        d.name = Some(small(self.take_until(|b| space(b) || b == b'>')));
        self.skip_space();
        if self.peek()? == b'>' {
            return Some(());
        }
        if self.skip_word("public") {
            self.skip_space();
            self.quoted(&mut d.public)?;
            self.skip_space();
            if self.peek()? == b'>' {
                return Some(());
            }
        } else if !self.skip_word("system") {
            return None;
        }
        self.skip_space();
        self.quoted(&mut d.system)?;
        self.skip_space();
        // More after that is skipped, unless the page ends there.
        self.peek().map(|_| ())
    }

    /// A text in quotes, into `out`. `None` if it isn't whole.
    fn quoted(&mut self, out: &mut Option<String>) -> Option<()> {
        let quote = self.peek().filter(|q| matches!(q, b'"' | b'\''))?;
        self.pos += 1;
        let text = self.take_until(|b| b == quote || b == b'>');
        *out = Some(clean(text).into_owned());
        if self.peek()? != quote {
            return None;
        }
        self.pos += 1;
        Some(())
    }
}

/// Whether a tag's name here is `script`, and it is over.
fn says_script(b: &[u8]) -> bool {
    b.len() > 6 && b[..6].eq_ignore_ascii_case(b"script") && ends_name(b[6])
}
