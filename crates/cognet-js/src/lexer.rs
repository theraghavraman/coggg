//! Turns text into tokens.

use crate::names as n;
use crate::string::{push_code_point, Atom, Atoms, JsStr};
use crate::unicode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum P {
    LBrace,
    RBrace,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Dot,
    Ellipsis,
    Semi,
    Comma,
    Lt,
    Gt,
    Le,
    Ge,
    EqEq,
    NotEq,
    EqEqEq,
    NotEqEq,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    StarStar,
    PlusPlus,
    MinusMinus,
    Shl,
    Shr,
    UShr,
    Amp,
    Pipe,
    Caret,
    Bang,
    Tilde,
    AndAnd,
    OrOr,
    QQ,
    Question,
    QDot,
    Colon,
    Assign,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    StarStarEq,
    ShlEq,
    ShrEq,
    UShrEq,
    AmpEq,
    PipeEq,
    CaretEq,
    AndAndEq,
    OrOrEq,
    QQEq,
    Arrow,
    At,
}

#[derive(Debug, Clone, PartialEq)]
pub enum T {
    Eof,
    Name(Atom),
    Private(Atom),
    Num(f64),
    Big(JsStr),
    Str(JsStr),
    /// A piece of a template: read, raw, and whether it is the last.
    Template(Option<JsStr>, JsStr, bool),
    Regex(JsStr, JsStr),
    P(P),
}

#[derive(Debug, Clone)]
pub struct Token {
    pub t: T,
    pub start: u32,
    pub end: u32,
    /// A line ended before it.
    pub nl: bool,
    /// A name written with `\u`, or a number or string in an old form that
    /// strict code may not use.
    pub odd: bool,
}

#[derive(Debug, Clone)]
pub struct SyntaxError {
    pub message: String,
    pub pos: u32,
}
pub type LexResult<R> = Result<R, SyntaxError>;

pub struct Lexer<'a> {
    pub src: &'a [u16],
    pub pos: usize,
    /// `<!--` and `-->` begin comments (not in modules).
    pub html_comments: bool,
}

fn err<R>(message: &str, pos: usize) -> LexResult<R> {
    Err(SyntaxError {
        message: message.to_string(),
        pos: pos as u32,
    })
}

pub fn is_line_end(c: u32) -> bool {
    matches!(c, 10 | 13 | 0x2028 | 0x2029)
}

/// White space other than line ends.
pub fn is_space(c: u32) -> bool {
    matches!(
        c,
        9 | 11 | 12 | 32 | 0xA0 | 0xFEFF | 0x1680 | 0x2000..=0x200A | 0x202F | 0x205F | 0x3000
    )
}

pub fn id_start(c: u32) -> bool {
    match c {
        0..=127 => {
            let b = c as u8;
            b.is_ascii_alphabetic() || b == b'$' || b == b'_'
        }
        _ => unicode::is_id_start(c),
    }
}

pub fn id_part(c: u32) -> bool {
    match c {
        0..=127 => {
            let b = c as u8;
            b.is_ascii_alphanumeric() || b == b'$' || b == b'_'
        }
        0x200C | 0x200D => true,
        _ => unicode::is_id_continue(c),
    }
}

fn digit(c: u32) -> u32 {
    char::from_u32(c).and_then(|c| c.to_digit(36)).unwrap_or(99)
}

impl<'a> Lexer<'a> {
    pub fn new(src: &'a [u16], html_comments: bool) -> Self {
        let mut l = Lexer {
            src,
            pos: 0,
            html_comments,
        };
        if l.at(0) == b'#' as u32 && l.at(1) == b'!' as u32 {
            l.line_comment();
        }
        l
    }

    fn at(&self, ahead: usize) -> u32 {
        self.src.get(self.pos + ahead).map_or(0, |c| *c as u32)
    }

    fn is(&self, ahead: usize, c: u8) -> bool {
        self.src.get(self.pos + ahead) == Some(&(c as u16))
    }

    /// The code point here and its length.
    fn point(&self) -> (u32, usize) {
        let a = self.at(0);
        if (0xD800..0xDC00).contains(&a) {
            let b = self.at(1);
            if (0xDC00..0xE000).contains(&b) {
                return (crate::string::join_pair(a as u16, b as u16), 2);
            }
        }
        (a, 1)
    }

    fn line_comment(&mut self) {
        while self.pos < self.src.len() && !is_line_end(self.at(0)) {
            self.pos += 1;
        }
    }

    /// Skip white space and comments. Says whether a line ended.
    fn skip(&mut self) -> LexResult<bool> {
        let mut nl = self.pos == 0;
        while self.pos < self.src.len() {
            let c = self.at(0);
            if c == 32 || c == 9 {
                self.pos += 1;
            } else if is_line_end(c) {
                nl = true;
                self.pos += 1;
            } else if c == b'/' as u32 && self.is(1, b'/') {
                self.line_comment();
            } else if c == b'/' as u32 && self.is(1, b'*') {
                let from = self.pos;
                self.pos += 2;
                loop {
                    if self.pos >= self.src.len() {
                        return err("a comment has no end", from);
                    }
                    if self.is(0, b'*') && self.is(1, b'/') {
                        self.pos += 2;
                        break;
                    }
                    nl |= is_line_end(self.at(0));
                    self.pos += 1;
                }
            } else if self.html_comments
                && c == b'<' as u32
                && self.is(1, b'!')
                && self.is(2, b'-')
                && self.is(3, b'-')
                || self.html_comments
                    && nl
                    && c == b'-' as u32
                    && self.is(1, b'-')
                    && self.is(2, b'>')
            {
                self.line_comment();
            } else if is_space(c) {
                self.pos += 1;
            } else {
                break;
            }
        }
        Ok(nl)
    }

    pub fn next(&mut self, atoms: &mut Atoms) -> LexResult<Token> {
        let nl = self.skip()?;
        let start = self.pos;
        let mut odd = false;
        let t = if start >= self.src.len() {
            T::Eof
        } else {
            let c = self.at(0);
            match c as u8 {
                _ if c > 127 => {
                    if id_start(self.point().0) {
                        T::Name(self.name(atoms, &mut odd)?)
                    } else {
                        return err("Invalid or unexpected token", start);
                    }
                }
                b'a'..=b'z' | b'A'..=b'Z' | b'$' | b'_' | b'\\' => {
                    T::Name(self.name(atoms, &mut odd)?)
                }
                b'0'..=b'9' => self.number(&mut odd)?,
                b'.' if digit(self.at(1)) < 10 => self.number(&mut odd)?,
                b'"' | b'\'' => self.string(&mut odd)?,
                b'`' => {
                    self.pos += 1;
                    self.template()?
                }
                b'#' => {
                    self.pos += 1;
                    if !id_start(self.point().0) && !self.is(0, b'\\') {
                        return err("Invalid or unexpected token", start);
                    }
                    let mut o = false;
                    let a = self.name(atoms, &mut o)?;
                    let s = JsStr::concat(&"#".into(), atoms.str(a));
                    T::Private(atoms.intern(&s))
                }
                _ => T::P(self.punct()?),
            }
        };
        Ok(Token {
            t,
            start: start as u32,
            end: self.pos as u32,
            nl,
            odd,
        })
    }

    fn name(&mut self, atoms: &mut Atoms, odd: &mut bool) -> LexResult<Atom> {
        let from = self.pos;
        while self.pos < self.src.len() {
            let c = self.src[self.pos];
            if c < 128 && ((c as u8).is_ascii_alphanumeric() || c == 36 || c == 95) {
                self.pos += 1;
            } else {
                break;
            }
        }
        let c = self.at(0);
        if c < 128 && c != b'\\' as u32 {
            return Ok(atoms.intern(&JsStr::from_units(&self.src[from..self.pos])));
        }
        let mut v: Vec<u16> = self.src[from..self.pos].to_vec();
        while self.pos < self.src.len() {
            let at = self.pos;
            let (mut c, len) = self.point();
            if c == b'\\' as u32 {
                *odd = true;
                self.pos += 1;
                if !self.is(0, b'u') {
                    return err("Invalid Unicode escape sequence", at);
                }
                self.pos += 1;
                c = match self.unicode_escape() {
                    Some(c) => c,
                    None => return err("Invalid Unicode escape sequence", at),
                };
                let fits = if v.is_empty() {
                    id_start(c)
                } else {
                    id_part(c)
                };
                if !fits {
                    return err("Invalid Unicode escape sequence", at);
                }
            } else {
                if !id_part(c) {
                    break;
                }
                self.pos += len;
            }
            push_code_point(&mut v, c);
        }
        Ok(atoms.intern(&JsStr::from_units(&v)))
    }

    /// After `\u`: `XXXX` or `{X…}`.
    fn unicode_escape(&mut self) -> Option<u32> {
        let mut v = 0;
        if self.is(0, b'{') {
            self.pos += 1;
            let from = self.pos;
            while !self.is(0, b'}') {
                let d = digit(self.at(0));
                if d > 15 {
                    return None;
                }
                v = v * 16 + d;
                if v > 0x10FFFF {
                    return None;
                }
                self.pos += 1;
            }
            let any = self.pos > from;
            self.pos += 1;
            return any.then_some(v);
        }
        for _ in 0..4 {
            let d = digit(self.at(0));
            if d > 15 {
                return None;
            }
            v = v * 16 + d;
            self.pos += 1;
        }
        Some(v)
    }

    fn digits(&mut self, base: u32, out: &mut String) -> LexResult<()> {
        let mut last_digit = false;
        loop {
            let c = self.at(0);
            if c == b'_' as u32 {
                if !last_digit || digit(self.at(1)) >= base {
                    return err(
                        "Numeric separators are only allowed between digits",
                        self.pos,
                    );
                }
                last_digit = false;
            } else if digit(c) < base {
                out.push(c as u8 as char);
                last_digit = true;
            } else {
                return Ok(());
            }
            self.pos += 1;
        }
    }

    fn number(&mut self, odd: &mut bool) -> LexResult<T> {
        let start = self.pos;
        let mut s = String::new();
        let end = |l: &Self| {
            let (c, _) = l.point();
            if l.pos < l.src.len() && (id_start(c) || c == b'\\' as u32 || digit(c) < 10) {
                return err("Invalid or unexpected token", l.pos);
            }
            Ok(())
        };
        if self.is(0, b'0') {
            let base = match self.at(1) as u8 | 32 {
                b'x' => 16,
                b'o' => 8,
                b'b' => 2,
                _ => 10,
            };
            if base != 10 && self.at(1) < 128 {
                self.pos += 2;
                self.digits(base, &mut s)?;
                if s.is_empty() {
                    return err("Invalid or unexpected token", start);
                }
                if self.is(0, b'n') {
                    self.pos += 1;
                    end(self)?;
                    let mark = match base {
                        16 => "0x",
                        8 => "0o",
                        _ => "0b",
                    };
                    return Ok(T::Big(format!("{mark}{s}").into()));
                }
                end(self)?;
                return Ok(T::Num(crate::conv::parse_radix(&s, base)));
            }
            if digit(self.at(1)) < 10 || self.is(1, b'_') {
                // 017 or 089.
                *odd = true;
                let from = self.pos;
                while digit(self.at(0)) < 10 {
                    s.push(self.at(0) as u8 as char);
                    self.pos += 1;
                }
                if self.is(0, b'_') {
                    return err(
                        "Numeric separator can not be used after leading 0",
                        self.pos,
                    );
                }
                if !s.contains(['8', '9']) {
                    end(self)?;
                    return Ok(T::Num(crate::conv::parse_radix(&s, 8)));
                }
                self.pos = from;
                s.clear();
            }
        }
        self.digits(10, &mut s)?;
        if self.is(0, b'n') && !*odd {
            self.pos += 1;
            end(self)?;
            return Ok(T::Big(s.into()));
        }
        if self.is(0, b'.') {
            s.push('.');
            self.pos += 1;
            if self.is(0, b'_') {
                return err(
                    "Numeric separators are only allowed between digits",
                    self.pos,
                );
            }
            self.digits(10, &mut s)?;
        }
        if self.at(0) < 128 && self.at(0) as u8 | 32 == b'e' {
            s.push('e');
            self.pos += 1;
            if self.is(0, b'+') || self.is(0, b'-') {
                s.push(self.at(0) as u8 as char);
                self.pos += 1;
            }
            let n = s.len();
            self.digits(10, &mut s)?;
            if s.len() == n {
                return err("Invalid or unexpected token", start);
            }
        }
        end(self)?;
        if s.ends_with('.') {
            s.pop();
        }
        if s.starts_with('.') {
            s.insert(0, '0');
        }
        Ok(T::Num(s.replace(".e", "e").parse().unwrap_or(f64::NAN)))
    }

    /// Reads one escape after the backslash. `Ok(false)` if it is wrong.
    fn escape(&mut self, v: &mut Vec<u16>, template: bool, odd: &mut bool) -> bool {
        let c = self.at(0);
        self.pos += 1;
        match c {
            0x6E => v.push(10),
            0x74 => v.push(9),
            0x72 => v.push(13),
            0x62 => v.push(8),
            0x76 => v.push(11),
            0x66 => v.push(12),
            13 => {
                if self.is(0, 10) {
                    self.pos += 1;
                }
            }
            10 | 0x2028 | 0x2029 => {}
            0x78 => {
                let (a, b) = (digit(self.at(0)), digit(self.at(1)));
                if a > 15 || b > 15 {
                    return false;
                }
                v.push((a * 16 + b) as u16);
                self.pos += 2;
            }
            0x75 => match self.unicode_escape() {
                Some(c) => push_code_point(v, c),
                None => return false,
            },
            0x30..=0x37 => {
                if c == 0x30 && digit(self.at(0)) >= 10 {
                    v.push(0);
                    return true;
                }
                if template {
                    return false;
                }
                *odd = true;
                let mut n = c - 0x30;
                for _ in 0..2 {
                    let d = digit(self.at(0));
                    if d < 8 && n * 8 + d < 256 {
                        n = n * 8 + d;
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                v.push(n as u16);
            }
            0x38 | 0x39 => {
                if template {
                    return false;
                }
                *odd = true;
                v.push(c as u16);
            }
            _ => v.push(c as u16),
        }
        true
    }

    fn string(&mut self, odd: &mut bool) -> LexResult<T> {
        let start = self.pos;
        let quote = self.src[start];
        self.pos += 1;
        let from = self.pos;
        while self.pos < self.src.len() {
            let c = self.src[self.pos];
            if c == quote {
                let s = JsStr::from_units(&self.src[from..self.pos]);
                self.pos += 1;
                return Ok(T::Str(s));
            }
            if c == b'\\' as u16 || c == 10 || c == 13 {
                break;
            }
            self.pos += 1;
        }
        let mut v = self.src[from..self.pos].to_vec();
        loop {
            if self.pos >= self.src.len() {
                return err("Invalid or unexpected token", start);
            }
            let c = self.src[self.pos];
            if c == quote {
                self.pos += 1;
                return Ok(T::Str(JsStr::from_units(&v)));
            }
            if c == 10 || c == 13 {
                return err("Invalid or unexpected token", start);
            }
            self.pos += 1;
            if c == b'\\' as u16 {
                let at = self.pos;
                if self.pos >= self.src.len() || !self.escape(&mut v, false, odd) {
                    return err("Invalid escape sequence", at);
                }
            } else {
                v.push(c);
            }
        }
    }

    /// Reads a template up to `${` or the end. The opening character is
    /// already behind.
    pub fn template(&mut self) -> LexResult<T> {
        let start = self.pos;
        let mut raw = Vec::new();
        let mut v = Vec::new();
        let mut good = true;
        loop {
            if self.pos >= self.src.len() {
                return err("Unterminated template literal", start);
            }
            let c = self.src[self.pos];
            let last = c == b'`' as u16;
            if last || (c == b'$' as u16 && self.is(1, b'{')) {
                self.pos += if last { 1 } else { 2 };
                let cooked = good.then(|| JsStr::from_units(&v));
                return Ok(T::Template(cooked, JsStr::from_units(&raw), last));
            }
            if c == 13 {
                self.pos += if self.is(1, 10) { 2 } else { 1 };
                raw.push(10);
                v.push(10);
            } else if c == b'\\' as u16 {
                let from = self.pos;
                self.pos += 1;
                if self.pos >= self.src.len() {
                    return err("Unterminated template literal", start);
                }
                let mut odd = false;
                if !self.escape(&mut v, true, &mut odd) {
                    good = false;
                    // Go on after the backslash, but not past the end.
                    self.pos = from + 2;
                }
                let mut i = from;
                while i < self.pos {
                    if self.src[i] == 13 {
                        raw.push(10);
                        if self.src.get(i + 1) == Some(&10) {
                            i += 1;
                        }
                    } else {
                        raw.push(self.src[i]);
                    }
                    i += 1;
                }
            } else {
                raw.push(c);
                v.push(c);
                self.pos += 1;
            }
        }
    }

    /// Reads a regular expression whose `/` is at `start`.
    pub fn regex(&mut self, start: usize) -> LexResult<T> {
        self.pos = start + 1;
        let mut in_class = false;
        loop {
            if self.pos >= self.src.len() || is_line_end(self.at(0)) {
                return err("Invalid regular expression: missing /", start);
            }
            match self.at(0) as u8 {
                _ if self.at(0) > 127 => {}
                b'\\' => {
                    self.pos += 1;
                    if self.pos >= self.src.len() || is_line_end(self.at(0)) {
                        return err("Invalid regular expression: missing /", start);
                    }
                }
                b'[' => in_class = true,
                b']' => in_class = false,
                b'/' if !in_class => break,
                _ => {}
            }
            self.pos += 1;
        }
        let body = JsStr::from_units(&self.src[start + 1..self.pos]);
        self.pos += 1;
        let from = self.pos;
        while self.pos < self.src.len() && id_part(self.point().0) {
            self.pos += self.point().1;
        }
        if self.is(0, b'\\') {
            return err("Invalid regular expression flags", start);
        }
        Ok(T::Regex(body, JsStr::from_units(&self.src[from..self.pos])))
    }

    fn punct(&mut self) -> LexResult<P> {
        let (a, b, c, d) = (self.at(0), self.at(1), self.at(2), self.at(3));
        let ch = |x: u32| if x < 128 { x as u8 } else { 0 };
        let (b, c, d) = (ch(b), ch(c), ch(d));
        let (p, len) = match ch(a) {
            b'{' => (P::LBrace, 1),
            b'}' => (P::RBrace, 1),
            b'(' => (P::LParen, 1),
            b')' => (P::RParen, 1),
            b'[' => (P::LBracket, 1),
            b']' => (P::RBracket, 1),
            b';' => (P::Semi, 1),
            b',' => (P::Comma, 1),
            b'~' => (P::Tilde, 1),
            b':' => (P::Colon, 1),
            b'@' => (P::At, 1),
            b'.' if b == b'.' && c == b'.' => (P::Ellipsis, 3),
            b'.' => (P::Dot, 1),
            b'<' => match (b, c) {
                (b'<', b'=') => (P::ShlEq, 3),
                (b'<', _) => (P::Shl, 2),
                (b'=', _) => (P::Le, 2),
                _ => (P::Lt, 1),
            },
            b'>' => match (b, c, d) {
                (b'>', b'>', b'=') => (P::UShrEq, 4),
                (b'>', b'>', _) => (P::UShr, 3),
                (b'>', b'=', _) => (P::ShrEq, 3),
                (b'>', ..) => (P::Shr, 2),
                (b'=', ..) => (P::Ge, 2),
                _ => (P::Gt, 1),
            },
            b'=' => match (b, c) {
                (b'=', b'=') => (P::EqEqEq, 3),
                (b'=', _) => (P::EqEq, 2),
                (b'>', _) => (P::Arrow, 2),
                _ => (P::Assign, 1),
            },
            b'!' => match (b, c) {
                (b'=', b'=') => (P::NotEqEq, 3),
                (b'=', _) => (P::NotEq, 2),
                _ => (P::Bang, 1),
            },
            b'+' => match b {
                b'+' => (P::PlusPlus, 2),
                b'=' => (P::PlusEq, 2),
                _ => (P::Plus, 1),
            },
            b'-' => match b {
                b'-' => (P::MinusMinus, 2),
                b'=' => (P::MinusEq, 2),
                _ => (P::Minus, 1),
            },
            b'*' => match (b, c) {
                (b'*', b'=') => (P::StarStarEq, 3),
                (b'*', _) => (P::StarStar, 2),
                (b'=', _) => (P::StarEq, 2),
                _ => (P::Star, 1),
            },
            b'/' if b == b'=' => (P::SlashEq, 2),
            b'/' => (P::Slash, 1),
            b'%' if b == b'=' => (P::PercentEq, 2),
            b'%' => (P::Percent, 1),
            b'&' => match (b, c) {
                (b'&', b'=') => (P::AndAndEq, 3),
                (b'&', _) => (P::AndAnd, 2),
                (b'=', _) => (P::AmpEq, 2),
                _ => (P::Amp, 1),
            },
            b'|' => match (b, c) {
                (b'|', b'=') => (P::OrOrEq, 3),
                (b'|', _) => (P::OrOr, 2),
                (b'=', _) => (P::PipeEq, 2),
                _ => (P::Pipe, 1),
            },
            b'^' if b == b'=' => (P::CaretEq, 2),
            b'^' => (P::Caret, 1),
            b'?' => match (b, c) {
                (b'?', b'=') => (P::QQEq, 3),
                (b'?', _) => (P::QQ, 2),
                (b'.', c) if !c.is_ascii_digit() => (P::QDot, 2),
                _ => (P::Question, 1),
            },
            _ => return err("Invalid or unexpected token", self.pos),
        };
        self.pos += len;
        Ok(p)
    }
}

/// Whether `a` can't be a variable's name in this kind of code.
pub fn is_reserved(a: Atom, strict: bool) -> bool {
    a <= n::LAST_RESERVED || (strict && a <= n::LAST_STRICT)
}
