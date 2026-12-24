//! From the text of a shader to its words, with all lines that begin with
//! `#` carried out.

use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum T {
    Name(Arc<str>),
    Float(f32),
    Int(i32),
    Uint(u32),
    Sign(&'static str),
    /// Only between here and the `#` lines.
    Line,
    End,
}

#[derive(Clone, Debug)]
pub struct Tok {
    pub t: T,
    pub line: u32,
}

/// What is wrong, and in which line.
#[derive(Clone, Debug, PartialEq)]
pub struct Wrong {
    pub line: u32,
    pub what: String,
}

pub fn wrong<X>(line: u32, what: impl Into<String>) -> Result<X, Wrong> {
    Err(Wrong {
        line,
        what: what.into(),
    })
}

const SIGNS: [&str; 46] = [
    "<<=", ">>=", "++", "--", "<=", ">=", "==", "!=", "&&", "||", "^^", "+=", "-=", "*=", "/=",
    "%=", "&=", "|=", "^=", "<<", ">>", "##", "(", ")", "[", "]", "{", "}", ".", ",", ";", ":",
    "?", "+", "-", "*", "/", "%", "<", ">", "=", "!", "&", "|", "^", "~",
];

/// Words as they stand, a `Line` at the end of each line.
fn words(text: &str) -> Result<Vec<Tok>, Wrong> {
    let b = text.as_bytes();
    let (mut i, mut line) = (0, 1);
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        let mut push = |t| out.push(Tok { t, line });
        match c {
            b'\n' => {
                push(T::Line);
                line += 1;
                i += 1;
            }
            // A line that goes on in the next.
            b'\\' if b.get(i + 1) == Some(&b'\n') => {
                line += 1;
                i += 2;
            }
            b'\\' if b.get(i + 1) == Some(&b'\r') => i += 1,
            c if c.is_ascii_whitespace() => i += 1,
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < b.len() && !(b[i] == b'*' && b.get(i + 1) == Some(&b'/')) {
                    if b[i] == b'\n' {
                        line += 1;
                    }
                    i += 1;
                }
                i = (i + 2).min(b.len());
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let from = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                push(T::Name(text[from..i].into()));
            }
            c if c.is_ascii_digit()
                || c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit) =>
            {
                let (t, n) = number(&text[i..]).ok_or(Wrong {
                    line,
                    what: "invalid number".into(),
                })?;
                push(t);
                i += n;
            }
            b'#' if b.get(i + 1) != Some(&b'#') => {
                push(T::Sign("#"));
                i += 1;
            }
            c => match SIGNS.iter().find(|s| b[i..].starts_with(s.as_bytes())) {
                Some(s) => {
                    push(T::Sign(s));
                    i += s.len();
                }
                // Other characters may be in comments and messages only.
                None if c >= 0x80 => i += 1,
                None => {
                    push(T::Name((c as char).to_string().into()));
                    i += 1;
                }
            },
        }
    }
    out.push(Tok { t: T::Line, line });
    Ok(out)
}

fn number(s: &str) -> Option<(T, usize)> {
    let b = s.as_bytes();
    if b.len() > 1 && b[0] == b'0' && (b[1] | 32) == b'x' {
        let n = b[2..].iter().take_while(|c| c.is_ascii_hexdigit()).count();
        let v = u32::from_str_radix(&s[2..2 + n], 16).ok()?;
        let u = b.get(2 + n).is_some_and(|c| c | 32 == b'u');
        let t = if u { T::Uint(v) } else { T::Int(v as i32) };
        return Some((t, 2 + n + u as usize));
    }
    let digits = |from: usize| b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut n = digits(0);
    let mut float = false;
    if b.get(n) == Some(&b'.') {
        float = true;
        n += 1 + digits(n + 1);
    }
    if b.get(n).is_some_and(|c| c | 32 == b'e') {
        let sign = b.get(n + 1).is_some_and(|c| matches!(c, b'+' | b'-')) as usize;
        let more = digits(n + 1 + sign);
        if more > 0 {
            float = true;
            n += 1 + sign + more;
        }
    }
    if float || b.get(n).is_some_and(|c| c | 32 == b'f') {
        let v = s[..n].parse().ok()?;
        let f = b.get(n).is_some_and(|c| c | 32 == b'f');
        return Some((T::Float(v), n + f as usize));
    }
    let v = if n > 1 && b[0] == b'0' {
        u32::from_str_radix(&s[1..n], 8).ok()?
    } else {
        s[..n].parse::<u32>().ok()?
    };
    let u = b.get(n).is_some_and(|c| c | 32 == b'u');
    let t = if u { T::Uint(v) } else { T::Int(v as i32) };
    Some((t, n + u as usize))
}

struct Macro {
    /// Its parameters, if it takes any.
    takes: Option<Vec<Arc<str>>>,
    body: Vec<T>,
}

/// The words of a shader and its version, 100 or 300.
pub struct Read {
    pub toks: Vec<Tok>,
    pub version: u32,
}

/// Most words a shader may have once all is written out.
const MOST: usize = 400_000;

struct Prep {
    macros: HashMap<Arc<str>, Macro>,
    out: Vec<Tok>,
}

pub fn read(text: &str) -> Result<Read, Wrong> {
    let all = words(text)?;
    let mut p = Prep {
        macros: HashMap::new(),
        out: Vec::new(),
    };
    let mut version = 100;
    let known = |p: &mut Prep, name: &str, v: i32| {
        let m = Macro {
            takes: None,
            body: vec![T::Int(v)],
        };
        p.macros.insert(name.into(), m);
    };
    known(&mut p, "GL_ES", 1);
    known(&mut p, "GL_FRAGMENT_PRECISION_HIGH", 1);
    for e in [
        "GL_OES_standard_derivatives",
        "GL_EXT_shader_texture_lod",
        "GL_EXT_frag_depth",
        "GL_EXT_draw_buffers",
    ] {
        known(&mut p, e, 1);
    }
    // For each open `#if`: is this part read, and was one before.
    let mut ifs: Vec<(bool, bool)> = Vec::new();
    let lines = all.split_inclusive(|t| t.t == T::Line);
    let mut pending: Vec<Tok> = Vec::new();
    let mut first = true;
    for l in lines {
        let words = &l[..l.len() - 1];
        let on = ifs.iter().all(|i| i.0);
        if words.first().is_none_or(|t| t.t != T::Sign("#")) {
            if on && !words.is_empty() {
                first = false;
                // Whole stretches at once: a macro's arguments may go on in
                // the next line.
                pending.extend_from_slice(words);
            }
            continue;
        }
        p.write_out(&std::mem::take(&mut pending))?;
        let line = words[0].line;
        let Some(T::Name(what)) = words.get(1).map(|t| &t.t) else {
            continue;
        };
        let rest = &words[2..];
        let name = || match rest.first().map(|t| &t.t) {
            Some(T::Name(n)) => Ok(n.clone()),
            _ => wrong(line, "a name is missing"),
        };
        match &**what {
            "ifdef" | "ifndef" => {
                let there = on && p.macros.contains_key(&name()?);
                let yes = on && there == (&**what == "ifdef");
                ifs.push((yes, yes || !on));
            }
            "if" => {
                let yes = on && p.condition(rest, line)?;
                ifs.push((yes, yes || !on));
            }
            "elif" => {
                let Some(last) = ifs.pop() else {
                    return wrong(line, "#elif without #if");
                };
                let yes = !last.1 && p.condition(rest, line)?;
                ifs.push((yes, yes || last.1));
            }
            "else" => match ifs.last_mut() {
                Some(l) => *l = (!l.1, true),
                None => return wrong(line, "#else without #if"),
            },
            "endif" => {
                if ifs.pop().is_none() {
                    return wrong(line, "#endif without #if");
                }
            }
            _ if !on => {}
            "define" => {
                let n = name()?;
                // Parameters only if the bracket follows at once; the words
                // don't say, but a body never begins with one like this.
                let (takes, body) = match parameters(&rest[1..], text, line, &n) {
                    Some((takes, used)) => (Some(takes), &rest[1 + used..]),
                    None => (None, &rest[1..]),
                };
                let body = body.iter().map(|t| t.t.clone()).collect();
                p.macros.insert(n, Macro { takes, body });
            }
            "undef" => {
                p.macros.remove(&name()?);
            }
            "error" => {
                let words: Vec<String> = rest.iter().map(|t| show(&t.t)).collect();
                return wrong(line, format!("#error {}", words.join(" ")));
            }
            "version" => {
                if !first {
                    return wrong(line, "#version must come first");
                }
                version = match (rest.first().map(|t| &t.t), rest.get(1).map(|t| &t.t)) {
                    (Some(T::Int(300)), Some(T::Name(n))) if &**n == "es" => 300,
                    (Some(T::Int(100)), _) => 100,
                    _ => return wrong(line, "no such version of the shading language"),
                };
                known(&mut p, "__VERSION__", version as i32);
            }
            _ => {}
        }
        first = false;
    }
    p.write_out(&pending)?;
    if !ifs.is_empty() {
        return wrong(all.last().map_or(0, |t| t.line), "#endif is missing");
    }
    let line = all.last().map_or(0, |t| t.line);
    p.out.push(Tok { t: T::End, line });
    Ok(Read {
        toks: p.out,
        version,
    })
}

/// `(a, b)` right after a macro's name, and how many words that is.
fn parameters(rest: &[Tok], text: &str, line: u32, name: &str) -> Option<(Vec<Arc<str>>, usize)> {
    if rest.first()?.t != T::Sign("(") {
        return None;
    }
    let l = text.lines().nth(line as usize - 1)?;
    let after = &l[l.find("define")? + 6..];
    if !after.trim_start().strip_prefix(name)?.starts_with('(') {
        return None;
    }
    let end = rest.iter().position(|t| t.t == T::Sign(")"))?;
    let names = rest[1..end].iter().filter_map(|t| match &t.t {
        T::Name(n) => Some(n.clone()),
        _ => None,
    });
    Some((names.collect(), end + 1))
}

pub fn show(t: &T) -> String {
    match t {
        T::Name(n) => n.to_string(),
        T::Float(v) => v.to_string(),
        T::Int(v) => v.to_string(),
        T::Uint(v) => format!("{v}u"),
        T::Sign(s) => s.to_string(),
        T::Line => "end of line".into(),
        T::End => "end of the shader".into(),
    }
}

impl Prep {
    fn write_out(&mut self, toks: &[Tok]) -> Result<(), Wrong> {
        let mut out = std::mem::take(&mut self.out);
        let r = self.expand(toks, &mut Vec::new(), &mut out);
        self.out = out;
        r
    }

    /// Put `toks` into `out` with all macros replaced but those that are
    /// being replaced (`busy`).
    fn expand(
        &self,
        toks: &[Tok],
        busy: &mut Vec<Arc<str>>,
        out: &mut Vec<Tok>,
    ) -> Result<(), Wrong> {
        let mut i = 0;
        while i < toks.len() {
            let t = &toks[i];
            i += 1;
            if out.len() > MOST {
                return wrong(t.line, "the shader is too long");
            }
            let T::Name(n) = &t.t else {
                out.push(t.clone());
                continue;
            };
            if &**n == "__LINE__" {
                out.push(Tok {
                    t: T::Int(t.line as i32),
                    line: t.line,
                });
                continue;
            }
            let Some(m) = self.macros.get(n).filter(|_| !busy.contains(n)) else {
                out.push(t.clone());
                continue;
            };
            let at = |t: &T| Tok {
                t: t.clone(),
                line: toks[i - 1].line,
            };
            let body: Vec<Tok> = match &m.takes {
                None => m.body.iter().map(at).collect(),
                Some(takes) => {
                    if toks.get(i).is_none_or(|t| t.t != T::Sign("(")) {
                        out.push(t.clone());
                        continue;
                    }
                    let (args, used) = arguments(&toks[i..], t.line)?;
                    let mut whole = Vec::new();
                    for a in &args {
                        let mut w = Vec::new();
                        self.expand(a, busy, &mut w)?;
                        whole.push(w);
                    }
                    if args.len() != takes.len() && !(takes.is_empty() && args.len() == 1) {
                        return wrong(t.line, format!("'{n}' takes {} arguments", takes.len()));
                    }
                    let mut body = Vec::new();
                    for b in &m.body {
                        let which = match b {
                            T::Name(b) => takes.iter().position(|p| p == b),
                            _ => None,
                        };
                        match which {
                            Some(w) => body.extend(whole[w].iter().cloned()),
                            None => body.push(at(b)),
                        }
                    }
                    i += used;
                    body
                }
            };
            busy.push(n.clone());
            let r = self.expand(&joined(body), busy, out);
            busy.pop();
            r?;
        }
        Ok(())
    }

    /// What `#if` asks.
    fn condition(&self, toks: &[Tok], line: u32) -> Result<bool, Wrong> {
        let mut plain = Vec::new();
        let mut i = 0;
        while i < toks.len() {
            let is = |i: usize, s: &str| {
                toks.get(i).is_some_and(|t| {
                    t.t == T::Sign(SIGNS.iter().find(|x| **x == s).copied().unwrap_or(""))
                })
            };
            if toks[i].t != T::Name("defined".into()) {
                plain.push(toks[i].clone());
                i += 1;
                continue;
            }
            let bracket = is(i + 1, "(");
            let Some(T::Name(n)) = toks.get(i + 1 + bracket as usize).map(|t| &t.t) else {
                return wrong(line, "defined what?");
            };
            plain.push(Tok {
                t: T::Int(self.macros.contains_key(n) as i32),
                line,
            });
            i += 2 + 2 * bracket as usize;
        }
        let mut all = Vec::new();
        self.expand(&plain, &mut Vec::new(), &mut all)?;
        let mut at = 0;
        let v = sum(&all, &mut at, 0, line)?;
        if at < all.len() {
            return wrong(line, "unexpected words after #if");
        }
        Ok(v != 0)
    }
}

/// Words that `##` makes one.
fn joined(body: Vec<Tok>) -> Vec<Tok> {
    if !body.iter().any(|t| t.t == T::Sign("##")) {
        return body;
    }
    let mut out: Vec<Tok> = Vec::new();
    let mut it = body.into_iter();
    while let Some(t) = it.next() {
        if t.t == T::Sign("##") {
            if let (Some(a), Some(b)) = (out.pop(), it.next()) {
                out.push(Tok {
                    t: T::Name((show(&a.t) + &show(&b.t)).into()),
                    line: a.line,
                });
            }
        } else {
            out.push(t);
        }
    }
    out
}

fn arguments(toks: &[Tok], line: u32) -> Result<(Vec<Vec<Tok>>, usize), Wrong> {
    let (mut deep, mut args) = (0, vec![Vec::new()]);
    for (i, t) in toks.iter().enumerate() {
        match &t.t {
            T::Sign("(") => {
                deep += 1;
                if deep == 1 {
                    continue;
                }
            }
            T::Sign(")") => {
                deep -= 1;
                if deep == 0 {
                    return Ok((args, i + 1));
                }
            }
            T::Sign(",") if deep == 1 => {
                args.push(Vec::new());
                continue;
            }
            _ => {}
        }
        if let Some(a) = args.last_mut() {
            a.push(t.clone());
        }
    }
    wrong(line, "a bracket is missing after a macro")
}

fn sum(t: &[Tok], at: &mut usize, least: u8, line: u32) -> Result<i64, Wrong> {
    let mut a = match t.get(*at).map(|t| &t.t) {
        Some(T::Int(v)) => *v as i64,
        Some(T::Uint(v)) => *v as i64,
        // A name that means nothing.
        Some(T::Name(_)) => 0,
        Some(T::Sign("(")) => {
            *at += 1;
            let v = sum(t, at, 0, line)?;
            if t.get(*at).map(|t| &t.t) != Some(&T::Sign(")")) {
                return wrong(line, "a bracket is missing in #if");
            }
            v
        }
        Some(T::Sign(s @ ("!" | "-" | "+"))) => {
            *at += 1;
            let v = sum(t, at, 11, line)?;
            *at -= 1;
            match *s {
                "!" => (v == 0) as i64,
                "-" => -v,
                _ => v,
            }
        }
        _ => return wrong(line, "something is missing in #if"),
    };
    *at += 1;
    while let Some(T::Sign(op)) = t.get(*at).map(|t| &t.t) {
        let rank = match *op {
            "||" => 1,
            "&&" => 2,
            "|" => 3,
            "^" => 4,
            "&" => 5,
            "==" | "!=" => 6,
            "<" | ">" | "<=" | ">=" => 7,
            "<<" | ">>" => 8,
            "+" | "-" => 9,
            "*" | "/" | "%" => 10,
            _ => break,
        };
        if rank <= least {
            break;
        }
        *at += 1;
        let b = sum(t, at, rank, line)?;
        a = match *op {
            "||" => (a != 0 || b != 0) as i64,
            "&&" => (a != 0 && b != 0) as i64,
            "|" => a | b,
            "^" => a ^ b,
            "&" => a & b,
            "==" => (a == b) as i64,
            "!=" => (a != b) as i64,
            "<" => (a < b) as i64,
            ">" => (a > b) as i64,
            "<=" => (a <= b) as i64,
            ">=" => (a >= b) as i64,
            "<<" => a.wrapping_shl(b as u32),
            ">>" => a.wrapping_shr(b as u32),
            "+" => a.wrapping_add(b),
            "-" => a.wrapping_sub(b),
            "*" => a.wrapping_mul(b),
            _ if b == 0 => return wrong(line, "division by zero in #if"),
            "/" => a.wrapping_div(b),
            _ => a.wrapping_rem(b),
        };
    }
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(s: &str) -> String {
        let r = read(s).unwrap();
        let t: Vec<_> = r.toks.iter().map(|t| show(&t.t)).collect();
        t[..t.len() - 1].join(" ")
    }

    #[test]
    fn macros_and_conditions() {
        assert_eq!(
            all("#define A 1.5\n#define twice( x ) ((x) + (x))\n#define B (3)\nA twice(A) B twice"),
            "1.5 ( ( 1.5 ) + ( 1.5 ) ) ( 3 ) twice"
        );
        assert_eq!(all("#define N 2\n#if N > 1 && defined(N) && ! defined ( M )\nyes\n#elif 1\nno\n#else\nno\n#endif\n#ifdef M\nno\n#if 1\nno\n#endif\n#else\nmore\n#endif"), "yes more");
        assert_eq!(
            all("#define J(a,b) a##b\nJ(tex, D2) /* x\n y */ 1e3 .5 0x1F 7u // z"),
            "texD2 1000 0.5 31 7u"
        );
        assert_eq!(all("#define F(a, b) a*b\nF(1,\n  2)"), "1 * 2");
        assert_eq!(all("#define SELF SELF + 1\nSELF"), "SELF + 1");
        assert_eq!(read("#version 300 es\nx").unwrap().version, 300);
        assert_eq!(
            read("\n#error no way").err().unwrap(),
            Wrong {
                line: 2,
                what: "#error no way".into()
            }
        );
        assert!(read("#if 1").is_err() && read("#version 330").is_err());
    }
}
