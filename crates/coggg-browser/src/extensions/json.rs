//! JSON, as extensions describe themselves in: with comments, too.

use std::fmt;

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Json {
    #[default]
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Json>),
    Map(Vec<(String, Json)>),
}

/// How deep lists may be in each other.
const DEEPEST: usize = 200;

struct Reader<'a> {
    s: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn wrong<T>(&self, what: &str) -> Result<T, String> {
        let line = 1 + self.s[..self.at.min(self.s.len())]
            .iter()
            .filter(|b| **b == b'\n')
            .count();
        Err(format!("{what} in line {line}"))
    }

    /// Past spaces and comments; what comes then.
    fn next(&mut self) -> Option<u8> {
        loop {
            match self.s.get(self.at)? {
                b' ' | b'\t' | b'\n' | b'\r' => self.at += 1,
                b'/' if self.s.get(self.at + 1) == Some(&b'/') => {
                    while self.s.get(self.at).is_some_and(|b| *b != b'\n') {
                        self.at += 1;
                    }
                }
                b'/' if self.s.get(self.at + 1) == Some(&b'*') => {
                    let rest = &self.s[self.at + 2..];
                    let end = rest.windows(2).position(|w| w == b"*/");
                    self.at += end.map_or(rest.len(), |e| e + 2) + 2;
                }
                b => return Some(*b),
            }
        }
    }

    fn value(&mut self, deep: usize) -> Result<Json, String> {
        if deep > DEEPEST {
            return self.wrong("too many lists in each other");
        }
        match self.next() {
            Some(b'{') => {
                self.at += 1;
                let mut all = Vec::new();
                loop {
                    match self.next() {
                        Some(b'}') => break,
                        Some(b'"') => {}
                        _ => return self.wrong("a name is missing"),
                    }
                    let k = self.text()?;
                    if self.next() != Some(b':') {
                        return self.wrong("\":\" is missing");
                    }
                    self.at += 1;
                    let v = self.value(deep + 1)?;
                    all.push((k, v));
                    match self.next() {
                        Some(b',') => self.at += 1,
                        Some(b'}') => {}
                        _ => return self.wrong("\",\" or \"}\" is missing"),
                    }
                }
                self.at += 1;
                Ok(Json::Map(all))
            }
            Some(b'[') => {
                self.at += 1;
                let mut all = Vec::new();
                while self.next() != Some(b']') {
                    all.push(self.value(deep + 1)?);
                    match self.next() {
                        Some(b',') => self.at += 1,
                        Some(b']') => {}
                        _ => return self.wrong("\",\" or \"]\" is missing"),
                    }
                }
                self.at += 1;
                Ok(Json::List(all))
            }
            Some(b'"') => Ok(Json::Text(self.text()?)),
            Some(_) => {
                let from = self.at;
                let word = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.');
                while self.s.get(self.at).is_some_and(word) {
                    self.at += 1;
                }
                let w = std::str::from_utf8(&self.s[from..self.at]).unwrap_or_default();
                match w {
                    "null" => Ok(Json::Null),
                    "true" => Ok(Json::Bool(true)),
                    "false" => Ok(Json::Bool(false)),
                    _ => match w.parse::<f64>() {
                        Ok(n) if n.is_finite() => Ok(Json::Number(n)),
                        _ => self.wrong("a value is missing"),
                    },
                }
            }
            None => self.wrong("the end comes too early"),
        }
    }

    fn text(&mut self) -> Result<String, String> {
        self.at += 1;
        let mut out: Vec<u8> = Vec::new();
        let mut half = 0;
        loop {
            let Some(&b) = self.s.get(self.at) else {
                return self.wrong("a text has no end");
            };
            self.at += 1;
            let c = match b {
                b'"' => break,
                b'\\' => {
                    let e = self.s.get(self.at).copied().unwrap_or(0);
                    self.at += 1;
                    match e {
                        b'n' => '\n',
                        b't' => '\t',
                        b'r' => '\r',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'"' | b'\\' | b'/' => e as char,
                        b'u' => {
                            let hex = self.s.get(self.at..self.at + 4);
                            let hex = hex.and_then(|h| std::str::from_utf8(h).ok());
                            let Some(u) = hex.and_then(|h| u32::from_str_radix(h, 16).ok()) else {
                                return self.wrong("not a letter");
                            };
                            self.at += 4;
                            if (0xd800..0xdc00).contains(&u) {
                                half = u;
                                continue;
                            }
                            let whole = if (0xdc00..0xe000).contains(&u) && half != 0 {
                                0x10000 + ((half - 0xd800) << 10) + (u - 0xdc00)
                            } else {
                                u
                            };
                            half = 0;
                            char::from_u32(whole).unwrap_or('\u{fffd}')
                        }
                        _ => return self.wrong("not a letter"),
                    }
                }
                b => {
                    out.push(b);
                    continue;
                }
            };
            out.extend(c.encode_utf8(&mut [0; 4]).as_bytes());
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }
}

impl Json {
    pub fn parse(text: &str) -> Result<Json, String> {
        let text = text.trim_start_matches('\u{feff}');
        let mut r = Reader {
            s: text.as_bytes(),
            at: 0,
        };
        let v = r.value(0)?;
        match r.next() {
            None => Ok(v),
            Some(_) => r.wrong("something is left over"),
        }
    }

    pub fn get(&self, key: &str) -> &Json {
        const NONE: &Json = &Json::Null;
        match self {
            Json::Map(m) => m
                .iter()
                .rev()
                .find(|(k, _)| k == key)
                .map_or(NONE, |(_, v)| v),
            _ => NONE,
        }
    }

    /// Of a value in a value in a value.
    pub fn at(&self, keys: &[&str]) -> &Json {
        keys.iter().fold(self, |v, k| v.get(k))
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Json::Text(t) => Some(t),
            _ => None,
        }
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Json::Number(n) => Some(*n),
            _ => None,
        }
    }

    pub fn flag(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn list(&self) -> &[Json] {
        match self {
            Json::List(l) => l,
            _ => &[],
        }
    }

    pub fn map(&self) -> &[(String, Json)] {
        match self {
            Json::Map(m) => m,
            _ => &[],
        }
    }

    /// All texts of a list.
    pub fn texts(&self) -> Vec<String> {
        let all = self.list().iter().filter_map(Json::text);
        all.map(str::to_string).collect()
    }

    pub fn is_null(&self) -> bool {
        *self == Json::Null
    }

    /// Each text in it, changed.
    pub fn each_text(&mut self, f: &mut dyn FnMut(&mut String)) {
        match self {
            Json::Text(t) => f(t),
            Json::List(l) => l.iter_mut().for_each(|v| v.each_text(f)),
            Json::Map(m) => m.iter_mut().for_each(|(_, v)| v.each_text(f)),
            _ => {}
        }
    }
}

impl From<&str> for Json {
    fn from(v: &str) -> Json {
        Json::Text(v.to_string())
    }
}

impl From<bool> for Json {
    fn from(v: bool) -> Json {
        Json::Bool(v)
    }
}

impl From<f64> for Json {
    fn from(v: f64) -> Json {
        Json::Number(v)
    }
}

pub fn quote(t: &str, f: &mut impl fmt::Write) -> fmt::Result {
    f.write_char('"')?;
    for c in t.chars() {
        match c {
            '"' => f.write_str("\\\"")?,
            '\\' => f.write_str("\\\\")?,
            '\n' => f.write_str("\\n")?,
            c if (c as u32) < 32 || matches!(c, '\u{2028}' | '\u{2029}') => {
                write!(f, "\\u{:04x}", c as u32)?
            }
            c => f.write_char(c)?,
        }
    }
    f.write_char('"')
}

impl fmt::Display for Json {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Json::Null => f.write_str("null"),
            Json::Bool(b) => write!(f, "{b}"),
            Json::Number(n) if n.fract() == 0.0 && n.abs() < 1e15 => write!(f, "{}", *n as i64),
            Json::Number(n) => write!(f, "{n}"),
            Json::Text(t) => quote(t, f),
            Json::List(l) => {
                f.write_str("[")?;
                for (i, v) in l.iter().enumerate() {
                    if i > 0 {
                        f.write_str(",")?;
                    }
                    v.fmt(f)?;
                }
                f.write_str("]")
            }
            Json::Map(m) => {
                f.write_str("{")?;
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        f.write_str(",")?;
                    }
                    quote(k, f)?;
                    f.write_str(":")?;
                    v.fmt(f)?;
                }
                f.write_str("}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_read_is_written_again() {
        let t = r#"{"a":[1,-2.5,true,null,"\"x\\\ny"],"b":{}}"#;
        let v = Json::parse(t).unwrap();
        assert_eq!(v.to_string(), t);
        assert_eq!(v.at(&["a"]).list()[1].number(), Some(-2.5));
        let odd = "\u{feff}{ // words\n \"k\": \"\\ud83d\\ude00\", /* more */ }";
        assert_eq!(Json::parse(odd).unwrap().get("k").text(), Some("😀"));
        for bad in ["{", "[1 2]", "{\"a\" 1}", "\"", "", "[1]]", "nul"] {
            assert!(Json::parse(bad).is_err(), "{bad}");
        }
        assert!(Json::parse(&"[".repeat(5000)).is_err());
    }
}
