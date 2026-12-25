//! HTML tokenizer.
//!
//! A hand-written state machine modelled on the WHATWG tokenizer, reduced to
//! the parts CoGgg needs: tags with attributes, text with character
//! references, comments, doctypes and the raw-text / RCDATA content of
//! `<style>`, `<script>`, `<title>` and `<textarea>`. It never fails: every
//! input produces a token stream, and malformed constructs degrade to text or
//! bogus comments the way browsers do.

use super::entities;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    Doctype(String),
    StartTag {
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    EndTag {
        name: String,
    },
    /// A run of character data (already entity-decoded).
    Text(String),
    Comment(String),
    Eof,
}

/// Elements whose content is not parsed as markup.
fn raw_text_kind(tag: &str, scripting: bool) -> Option<bool> {
    // Some(true) = RCDATA (character references decoded), Some(false) = RAWTEXT.
    match tag {
        "style" | "script" | "xmp" | "iframe" | "noembed" | "noframes" | "plaintext" => Some(false),
        "noscript" if scripting => Some(false),
        "title" | "textarea" => Some(true),
        _ => None,
    }
}

pub fn tokenize(input: &str) -> Vec<Token> {
    tokenize_as(input, false)
}

/// With `scripting`, `<noscript>` holds raw text.
pub fn tokenize_as(input: &str, scripting: bool) -> Vec<Token> {
    let mut t = Tokenizer {
        scripting,
        chars: input.chars().collect(),
        pos: 0,
        tokens: Vec::new(),
        text: String::new(),
    };
    t.run();
    t.tokens
}

struct Tokenizer {
    scripting: bool,
    chars: Vec<char>,
    pos: usize,
    tokens: Vec<Token>,
    text: String,
}

impl Tokenizer {
    fn peek(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn starts_with_ci(&self, s: &str) -> bool {
        s.chars()
            .enumerate()
            .all(|(i, c)| self.peek(i).map(|p| p.eq_ignore_ascii_case(&c)) == Some(true))
    }

    fn flush_text(&mut self) {
        if !self.text.is_empty() {
            self.tokens
                .push(Token::Text(std::mem::take(&mut self.text)));
        }
    }

    fn emit(&mut self, tok: Token) {
        self.flush_text();
        self.tokens.push(tok);
    }

    fn run(&mut self) {
        while let Some(c) = self.peek(0) {
            match c {
                '<' => self.tag_open(),
                '&' => {
                    self.pos += 1;
                    let decoded = self.char_ref(false);
                    self.text.push_str(&decoded);
                }
                '\0' => {
                    self.pos += 1;
                    self.text.push('\u{FFFD}');
                }
                '\r' => {
                    // Normalise CRLF and lone CR to LF.
                    self.pos += 1;
                    if self.peek(0) != Some('\n') {
                        self.text.push('\n');
                    }
                }
                _ => {
                    self.text.push(c);
                    self.pos += 1;
                }
            }
        }
        self.emit(Token::Eof);
    }

    fn tag_open(&mut self) {
        match self.peek(1) {
            Some('!') => self.markup_declaration(),
            Some('/') => self.end_tag_open(),
            Some('?') => {
                self.pos += 1;
                self.bogus_comment();
            }
            Some(c) if c.is_ascii_alphabetic() => self.start_tag(),
            _ => {
                self.text.push('<');
                self.pos += 1;
            }
        }
    }

    fn markup_declaration(&mut self) {
        if self.starts_with_ci("<!--") {
            self.pos += 4;
            let mut body = String::new();
            loop {
                if self.pos >= self.chars.len() {
                    break;
                }
                if self.starts_with_ci("-->") {
                    self.pos += 3;
                    break;
                }
                // `<!-->` and `<!--->` are empty comments.
                if body.is_empty() && self.peek(0) == Some('>') {
                    self.pos += 1;
                    break;
                }
                if body == "-" && self.peek(0) == Some('>') {
                    body.clear();
                    self.pos += 1;
                    break;
                }
                body.push(self.chars[self.pos]);
                self.pos += 1;
            }
            self.emit(Token::Comment(body));
        } else if self.starts_with_ci("<!doctype") {
            self.pos += 9;
            let mut body = String::new();
            while let Some(c) = self.peek(0) {
                self.pos += 1;
                if c == '>' {
                    break;
                }
                body.push(c);
            }
            let body = body.trim();
            let name = body.split_ascii_whitespace().next().unwrap_or("").len();
            let (name, rest) = body.split_at(name);
            self.emit(Token::Doctype(name.to_ascii_lowercase() + rest));
        } else {
            self.pos += 1;
            self.bogus_comment();
        }
    }

    /// Consume up to and including the next `>` as a comment. `pos` is just
    /// after the `<`.
    fn bogus_comment(&mut self) {
        let mut body = String::new();
        while let Some(c) = self.peek(0) {
            self.pos += 1;
            if c == '>' {
                break;
            }
            body.push(c);
        }
        self.emit(Token::Comment(body));
    }

    fn end_tag_open(&mut self) {
        match self.peek(2) {
            Some(c) if c.is_ascii_alphabetic() => {
                self.pos += 2;
                let name = self.tag_name();
                // Attributes on end tags are parsed and discarded.
                let _ = self.attributes();
                if let Some(name) = name {
                    self.emit(Token::EndTag { name });
                }
            }
            Some('>') => {
                // `</>` is ignored entirely.
                self.pos += 3;
            }
            None => {
                self.text.push_str("</");
                self.pos += 2;
            }
            _ => {
                self.pos += 2;
                self.bogus_comment();
            }
        }
    }

    fn tag_name(&mut self) -> Option<String> {
        let mut name = String::new();
        while let Some(c) = self.peek(0) {
            if c.is_whitespace() || c == '/' || c == '>' {
                break;
            }
            name.push(if c == '\0' {
                '\u{FFFD}'
            } else {
                c.to_ascii_lowercase()
            });
            self.pos += 1;
        }
        if name.is_empty() {
            None
        } else {
            Some(name)
        }
    }

    /// Parse attributes up to the closing `>`. Returns `None` if the input
    /// ended inside the tag (the tag is then dropped, as in browsers).
    fn attributes(&mut self) -> Option<(Vec<(String, String)>, bool)> {
        let mut attrs: Vec<(String, String)> = Vec::new();
        let mut self_closing = false;
        loop {
            while self.peek(0).is_some_and(|c| c.is_whitespace()) {
                self.pos += 1;
            }
            match self.peek(0) {
                None => return None,
                Some('>') => {
                    self.pos += 1;
                    return Some((attrs, self_closing));
                }
                Some('/') => {
                    self.pos += 1;
                    if self.peek(0) == Some('>') {
                        self_closing = true;
                    }
                    continue;
                }
                _ => {}
            }
            self_closing = false;
            // Attribute name. A leading '=' is part of the name per spec.
            let mut name = String::new();
            if self.peek(0) == Some('=') {
                name.push('=');
                self.pos += 1;
            }
            while let Some(c) = self.peek(0) {
                if c.is_whitespace() || c == '/' || c == '>' || c == '=' {
                    break;
                }
                name.push(c.to_ascii_lowercase());
                self.pos += 1;
            }
            while self.peek(0).is_some_and(|c| c.is_whitespace()) {
                self.pos += 1;
            }
            let mut value = String::new();
            if self.peek(0) == Some('=') {
                self.pos += 1;
                while self.peek(0).is_some_and(|c| c.is_whitespace()) {
                    self.pos += 1;
                }
                match self.peek(0) {
                    Some(q @ ('"' | '\'')) => {
                        self.pos += 1;
                        loop {
                            match self.peek(0) {
                                None => return None,
                                Some(c) if c == q => {
                                    self.pos += 1;
                                    break;
                                }
                                Some('&') => {
                                    self.pos += 1;
                                    let d = self.char_ref(true);
                                    value.push_str(&d);
                                }
                                Some(c) => {
                                    value.push(c);
                                    self.pos += 1;
                                }
                            }
                        }
                    }
                    _ => {
                        while let Some(c) = self.peek(0) {
                            if c.is_whitespace() || c == '>' {
                                break;
                            }
                            if c == '&' {
                                self.pos += 1;
                                let d = self.char_ref(true);
                                value.push_str(&d);
                                continue;
                            }
                            value.push(c);
                            self.pos += 1;
                        }
                    }
                }
            }
            if !name.is_empty() && !attrs.iter().any(|(n, _)| *n == name) {
                attrs.push((name, value));
            }
        }
    }

    fn start_tag(&mut self) {
        self.pos += 1;
        let Some(name) = self.tag_name() else {
            self.text.push('<');
            return;
        };
        let Some((attrs, self_closing)) = self.attributes() else {
            // EOF inside a tag: the tag is dropped.
            return;
        };
        let raw = raw_text_kind(&name, self.scripting);
        self.emit(Token::StartTag {
            name: name.clone(),
            attrs,
            self_closing,
        });
        // A self-closing flag on a non-void element is ignored in HTML, so
        // raw-text elements always switch the tokenizer into raw-text mode.
        if let Some(rcdata) = raw {
            self.raw_text(&name, rcdata);
        }
    }

    /// Consume raw text until `</name` followed by whitespace, `/` or `>`.
    fn raw_text(&mut self, name: &str, rcdata: bool) {
        let closing = format!("</{name}");
        let mut body = String::new();
        loop {
            if self.pos >= self.chars.len() {
                break;
            }
            if self.starts_with_ci(&closing) {
                let after = self.peek(closing.chars().count());
                if matches!(after, None | Some('>') | Some('/'))
                    || after.is_some_and(|c| c.is_whitespace())
                {
                    break;
                }
            }
            let c = self.chars[self.pos];
            if rcdata && c == '&' {
                self.pos += 1;
                body.push_str(&self.char_ref(false));
                continue;
            }
            self.pos += 1;
            if c == '\r' {
                if self.peek(0) != Some('\n') {
                    body.push('\n');
                }
                continue;
            }
            body.push(if c == '\0' { '\u{FFFD}' } else { c });
        }
        if !body.is_empty() {
            self.emit(Token::Text(body));
        }
        // The end tag itself is tokenized normally by the main loop.
    }

    /// Decode a character reference. `pos` is just after the `&`.
    /// Returns the replacement text (or a literal `&...` when it isn't one).
    fn char_ref(&mut self, in_attribute: bool) -> String {
        match self.peek(0) {
            Some('#') => {
                let start = self.pos;
                self.pos += 1;
                let hex = matches!(self.peek(0), Some('x' | 'X'));
                if hex {
                    self.pos += 1;
                }
                let mut digits = String::new();
                while let Some(c) = self.peek(0) {
                    let ok = if hex {
                        c.is_ascii_hexdigit()
                    } else {
                        c.is_ascii_digit()
                    };
                    if !ok || digits.len() > 10 {
                        break;
                    }
                    digits.push(c);
                    self.pos += 1;
                }
                if digits.is_empty() {
                    self.pos = start;
                    return "&".into();
                }
                if self.peek(0) == Some(';') {
                    self.pos += 1;
                }
                let n = u32::from_str_radix(&digits, if hex { 16 } else { 10 }).unwrap_or(0xFFFD);
                let c = match n {
                    0 => '\u{FFFD}',
                    0x80..=0x9F => entities::windows_1252(n).unwrap_or('\u{FFFD}'),
                    _ => char::from_u32(n).unwrap_or('\u{FFFD}'),
                };
                c.to_string()
            }
            Some(c) if c.is_ascii_alphanumeric() => {
                let mut name = String::new();
                let mut i = 0;
                while let Some(c) = self.peek(i) {
                    if !c.is_ascii_alphanumeric() || name.len() >= 32 {
                        break;
                    }
                    name.push(c);
                    i += 1;
                }
                let has_semicolon = self.peek(i) == Some(';');
                // Longest matching prefix (handles legacy `&ampfoo`).
                for len in (1..=name.len()).rev() {
                    let candidate = &name[..len];
                    let terminated = has_semicolon && len == name.len();
                    if let Some(val) = entities::lookup(candidate) {
                        if !terminated {
                            if !entities::legacy_without_semicolon(candidate) {
                                continue;
                            }
                            if in_attribute {
                                let next = self.peek(len);
                                if next.is_some_and(|c| c.is_ascii_alphanumeric() || c == '=') {
                                    return "&".into();
                                }
                            }
                        }
                        self.pos += len + usize::from(terminated);
                        return val.to_string();
                    }
                }
                "&".into()
            }
            _ => "&".into(),
        }
    }
}
