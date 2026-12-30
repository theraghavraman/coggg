//! Runs the public html5lib tests: what every browser is to make of any
//! markup, broken or not. The files are in `data/html5lib` with their
//! licence. They are of 2020; where the HTML standard has changed since, the
//! test is in one of the lists below, with the reason.
//!
//! `cargo test -p coggg-engine --test html5lib -- --nocapture` prints how
//! many pass in each file.

use coggg_engine::dom::{ElementData, NodeData, NodeId, Ns};
use coggg_engine::html::tokenizer::{newlines, Reading, Token, Tokenizer};
use coggg_engine::html::{self, foreign, quirks, Context};
use coggg_engine::Document;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

/// File, number of the test in it, and why it doesn't pass.
type Expected = &'static [(&'static str, usize, &'static str)];

/// Since 2025 the standard no longer has special modes for `<select>`: any
/// element may be in it, so that pages can say how it looks. These tests
/// expect all but `<option>` and `<optgroup>` to be dropped.
const SELECT: &str = "a <select> may have any content now";

/// A field in a `<select>` stays in it, as in Chrome (whatwg/html#12050).
const FIELD: &str = "an <input> no longer ends a <select>";

/// Since 2021 a tag that ends a drawing or a formula is HTML also when only
/// what is in the drawing is read (`svg.innerHTML`).
const BREAKOUT: &str = "HTML tags are no part of a drawing in innerHTML either";

const TREE: Expected = &[
    ("foreign-fragment.dat", 1, BREAKOUT),
    ("foreign-fragment.dat", 2, BREAKOUT),
    ("foreign-fragment.dat", 39, BREAKOUT),
    ("foreign-fragment.dat", 41, BREAKOUT),
    ("foreign-fragment.dat", 48, BREAKOUT),
    ("foreign-fragment.dat", 49, BREAKOUT),
    ("menuitem-element.dat", 14, SELECT),
    ("tests1.dat", 30, SELECT),
    ("tests1.dat", 102, SELECT),
    ("tests10.dat", 4, SELECT),
    ("tests10.dat", 5, SELECT),
    ("tests10.dat", 17, SELECT),
    ("tests10.dat", 18, SELECT),
    ("tests18.dat", 14, SELECT),
    ("tests18.dat", 15, SELECT),
    ("tests7.dat", 14, FIELD),
    ("tests7.dat", 31, SELECT),
    ("tests9.dat", 5, SELECT),
    ("tests9.dat", 6, SELECT),
    ("tests9.dat", 18, SELECT),
    ("tests9.dat", 19, SELECT),
    ("tests_innerHTML_1.dat", 80, FIELD),
    ("tests_innerHTML_1.dat", 81, SELECT),
    ("tests_innerHTML_1.dat", 82, SELECT),
    ("webkit02.dat", 18, SELECT),
];

const TOKENS: Expected = &[];

fn files(folder: &str) -> Vec<(String, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/html5lib");
    let mut all: Vec<_> = std::fs::read_dir(dir.join(folder))
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    all.sort();
    let name = |p: &PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
    all.iter()
        .map(|p| (name(p), std::fs::read_to_string(p).unwrap()))
        .collect()
}

/// What came of the tests of one file.
#[derive(Default)]
struct Count {
    passed: usize,
    failed: usize,
    skipped: usize,
}

/// Print the counts and compare what failed with what was expected to.
fn report(area: &str, counts: &[(String, Count)], failed: &[(String, usize, String)], e: Expected) {
    let sum = |f: fn(&Count) -> usize| counts.iter().map(|c| f(&c.1)).sum::<usize>();
    let all = Count {
        passed: sum(|c| c.passed),
        failed: sum(|c| c.failed),
        skipped: sum(|c| c.skipped),
    };
    let line = |name: &str, c: &Count| {
        let (n, skipped) = (c.passed + c.failed, c.skipped);
        println!("{name:46} {:5} of {n:5} pass, {skipped} skipped", c.passed);
    };
    for (name, c) in counts {
        line(name, c);
    }
    line(area, &all);
    let mut bad = String::new();
    for (file, n, what) in failed {
        if !e.iter().any(|x| x.0 == file && x.1 == *n) {
            let _ = writeln!(bad, "---- {file} test {n}\n{what}");
        }
    }
    for (file, n, _) in e {
        if !failed.iter().any(|x| x.0 == *file && x.1 == *n) {
            let _ = writeln!(bad, "---- {file} test {n} was expected to fail but passes");
        }
    }
    assert!(bad.is_empty(), "{area}:\n{bad}");
}

// ------------------------------------------------------------------- trees

#[derive(Default, Debug)]
struct TreeTest {
    data: String,
    context: Option<String>,
    /// With scripts or without; both if the test doesn't say.
    scripting: Option<bool>,
    tree: String,
}

fn tree_tests(text: &str) -> Vec<TreeTest> {
    let mut all: Vec<TreeTest> = Vec::new();
    let mut part = "";
    for line in text.split('\n') {
        match line {
            "#data" if matches!(part, "" | "#document") => {
                all.push(TreeTest::default());
                part = line;
                continue;
            }
            "#errors" | "#new-errors" | "#document-fragment" | "#document" => {
                part = line;
                continue;
            }
            "#script-on" | "#script-off" => {
                all.last_mut().unwrap().scripting = Some(line == "#script-on");
                continue;
            }
            _ => {}
        }
        let Some(t) = all.last_mut() else { continue };
        match part {
            "#data" => t.data += &format!("{line}\n"),
            "#document" => t.tree += &format!("{line}\n"),
            "#document-fragment" => t.context = Some(line.to_string()),
            _ => {}
        }
    }
    for t in &mut all {
        t.data.pop();
        t.tree = t.tree.trim_end_matches('\n').to_string();
    }
    all
}

/// The attribute's name as the tests write it, with what it belongs to in
/// front.
fn shown_name(ns: Ns, name: &str) -> String {
    let xlink = [
        "actuate", "arcrole", "href", "role", "show", "title", "type",
    ];
    let split = name.split_once(':');
    match (ns, name, split) {
        (Ns::Html, ..) => name.into(),
        (_, "xmlns", _) => "xmlns xmlns".into(),
        (_, "xmlns:xlink", _) => "xmlns xlink".into(),
        (_, "xml:lang" | "xml:space", _) => name.replace(':', " "),
        (_, _, Some(("xlink", n))) if xlink.contains(&n) => name.replace(':', " "),
        _ => foreign::attribute_name(ns, name).into(),
    }
}

fn dump(doc: &Document, id: NodeId, depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth);
    match &doc.node(id).data {
        NodeData::Document => {}
        NodeData::Doctype(d) => {
            let d = quirks::parts(d);
            let _ = write!(out, "\n| {pad}<!DOCTYPE {}", d.name.unwrap_or_default());
            if d.public.is_some() || d.system.is_some() {
                let (p, s) = (d.public.unwrap_or_default(), d.system.unwrap_or_default());
                let _ = write!(out, " \"{p}\" \"{s}\"");
            }
            out.push('>');
        }
        NodeData::Text(t) => {
            let _ = write!(out, "\n| {pad}\"{t}\"");
        }
        NodeData::Comment(c) => {
            let _ = write!(out, "\n| {pad}<!-- {c} -->");
        }
        NodeData::Element(e) => {
            let space = match e.ns {
                Ns::Html => "",
                Ns::Svg => "svg ",
                Ns::MathMl => "math ",
            };
            let name = foreign::element_name(e.ns, &e.tag);
            let _ = write!(out, "\n| {pad}<{space}{name}>");
            let attrs = e.attrs.iter().map(|(n, v)| (shown_name(e.ns, n), v));
            for (n, v) in attrs.collect::<BTreeMap<_, _>>() {
                let _ = write!(out, "\n| {pad}  {n}=\"{v}\"");
            }
            if e.tag == "template" && e.ns == Ns::Html {
                let _ = write!(out, "\n| {pad}  content");
                if let Some(&inside) = doc.contents.get(&id) {
                    for &c in &doc.node(inside).children {
                        dump(doc, c, depth + 2, out);
                    }
                }
            }
        }
    }
    for &c in &doc.node(id).children {
        let inner = depth + usize::from(id != doc.root());
        dump(doc, c, inner, out);
    }
}

fn tree_of(t: &TreeTest, scripting: bool) -> String {
    let mut out = String::new();
    let Some(context) = &t.context else {
        let doc = match scripting {
            true => html::parse_scripted(&t.data),
            false => html::parse(&t.data),
        };
        dump(&doc, doc.root(), 0, &mut out);
        return out.trim_start().to_string();
    };
    let (ns, name) = match context.split_once(' ') {
        Some(("svg", n)) => (Ns::Svg, n),
        Some(("math", n)) => (Ns::MathMl, n),
        _ => (Ns::Html, context.as_str()),
    };
    let element = ElementData {
        tag: name.to_ascii_lowercase(),
        attrs: Vec::new(),
        ns,
    };
    let context = Context {
        in_form: name == "form",
        element,
        quirks: false,
    };
    let (doc, nodes) = html::parse_inside(&t.data, context);
    for n in nodes {
        dump(&doc, n, 0, &mut out);
    }
    out.trim_start().to_string()
}

#[test]
fn trees() {
    let mut counts = Vec::new();
    let mut failed = Vec::new();
    for (file, text) in files("tree-construction") {
        let mut count = Count::default();
        for (i, t) in tree_tests(&text).iter().enumerate() {
            // A piece of HTML is only read where scripts run.
            if t.context.is_some() && t.scripting == Some(false) {
                count.skipped += 1;
                continue;
            }
            let modes = match t.scripting {
                Some(s) => vec![s],
                None if t.context.is_some() => vec![true],
                None => vec![true, false],
            };
            let trees = modes.iter().map(|s| tree_of(t, *s));
            match trees.into_iter().find(|got| *got != t.tree) {
                None => count.passed += 1,
                Some(got) => {
                    count.failed += 1;
                    let inside = t.context.as_ref().map(|c| format!(" (in {c})"));
                    let what = format!(
                        "{}{}\nexpected\n{}\ngot\n{got}\n",
                        t.data,
                        inside.unwrap_or_default(),
                        t.tree
                    );
                    failed.push((file.clone(), i + 1, what));
                }
            }
        }
        counts.push((file, count));
    }
    report("All trees", &counts, &failed, TREE);
}

// ------------------------------------------------------------------ tokens

/// As much of JSON as the test files need.
#[derive(Clone, Debug, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number,
    /// `None` if there is half a character in it, which a Rust text can't
    /// have.
    Text(Option<String>),
    List(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(o) => o.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn list(&self) -> &[Json] {
        match self {
            Json::List(l) => l,
            _ => &[],
        }
    }

    fn text(&self) -> Option<&str> {
        match self {
            Json::Text(t) => t.as_deref(),
            _ => None,
        }
    }

    /// Whether there is half a character anywhere in it.
    fn broken(&self) -> bool {
        match self {
            Json::Text(t) => t.is_none(),
            Json::List(l) => l.iter().any(Json::broken),
            Json::Object(o) => o.iter().any(|(_, v)| v.broken()),
            _ => false,
        }
    }

    /// `\u0041` in texts, written with two backslashes in the file.
    fn unescaped(&self) -> Json {
        match self {
            Json::Text(Some(t)) => {
                let quoted = t.replace('"', "\\\"");
                Reader::of(&format!("\"{quoted}\"")).value()
            }
            Json::List(l) => Json::List(l.iter().map(Json::unescaped).collect()),
            Json::Object(o) => {
                let each = o.iter().map(|(k, v)| {
                    let k = Json::Text(Some(k.clone())).unescaped();
                    (k.text().unwrap_or("").to_string(), v.unescaped())
                });
                Json::Object(each.collect())
            }
            other => other.clone(),
        }
    }
}

struct Reader {
    chars: Vec<char>,
    at: usize,
}

impl Reader {
    fn of(text: &str) -> Reader {
        Reader {
            chars: text.chars().collect(),
            at: 0,
        }
    }

    fn next(&mut self) -> char {
        self.at += 1;
        self.chars[self.at - 1]
    }

    /// The next character that isn't space or a comma, which stays there.
    fn peek(&mut self) -> char {
        while matches!(self.chars[self.at], ' ' | '\n' | '\r' | '\t' | ',' | ':') {
            self.at += 1;
        }
        self.chars[self.at]
    }

    fn value(&mut self) -> Json {
        match self.peek() {
            '"' => self.string(),
            '[' => {
                self.at += 1;
                let mut all = Vec::new();
                while self.peek() != ']' {
                    all.push(self.value());
                }
                self.at += 1;
                Json::List(all)
            }
            '{' => {
                self.at += 1;
                let mut all = Vec::new();
                while self.peek() != '}' {
                    let key = self.string();
                    all.push((key.text().unwrap_or("").to_string(), self.value()));
                }
                self.at += 1;
                Json::Object(all)
            }
            _ => {
                let start = self.at;
                while matches!(self.chars[self.at], 'a'..='z' | '0'..='9' | '-' | '.') {
                    self.at += 1;
                }
                match self.chars[start] {
                    't' | 'f' => Json::Bool(self.chars[start] == 't'),
                    'n' => Json::Null,
                    c => {
                        assert!(c == '-' || c.is_ascii_digit(), "{c:?} in JSON");
                        Json::Number
                    }
                }
            }
        }
    }

    fn string(&mut self) -> Json {
        assert_eq!(self.next(), '"');
        let mut units: Vec<u16> = Vec::new();
        loop {
            let c = match self.next() {
                '"' => break,
                '\\' => match self.next() {
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    'b' => '\x08',
                    'f' => '\x0c',
                    'u' => {
                        let code: String = (0..4).map(|_| self.next()).collect();
                        units.push(u16::from_str_radix(&code, 16).unwrap());
                        continue;
                    }
                    c => c,
                },
                c => c,
            };
            units.extend(c.encode_utf16(&mut [0; 2]).iter());
        }
        Json::Text(String::from_utf16(&units).ok())
    }
}

fn text(s: &str) -> Json {
    Json::Text(Some(s.to_string()))
}

/// Tokens as the tests write them.
fn tokens_of(input: &str, reading: Reading, last_start: &str) -> Vec<Json> {
    let input = newlines(input);
    let mut t = Tokenizer::new(&input);
    t.reading = reading;
    t.last_start = last_start.to_string();
    let mut all = Vec::new();
    loop {
        // The tests of `<![CDATA[` set the state themselves.
        all.push(Json::List(match t.next(false) {
            Token::Eof => return all,
            Token::Text(s) => vec![text("Character"), text(&s)],
            Token::Comment(s) => vec![text("Comment"), text(&s)],
            Token::EndTag { name } => vec![text("EndTag"), text(&name)],
            Token::StartTag {
                name,
                attrs,
                self_closing,
            } => {
                let attrs = attrs.into_iter().map(|(n, v)| (n, text(&v)));
                let mut tag = vec![text("StartTag"), text(&name), Json::Object(attrs.collect())];
                if self_closing {
                    tag.push(Json::Bool(true));
                }
                tag
            }
            Token::Doctype(d) => {
                let or_null = |s: Option<String>| s.map_or(Json::Null, |s| text(&s));
                let ids = [d.name, d.public, d.system].map(or_null);
                let mut all = vec![text("DOCTYPE")];
                all.extend(ids);
                all.push(Json::Bool(!d.force_quirks));
                all
            }
        }));
    }
}

fn reading(state: &str) -> Reading {
    match state {
        "Data state" => Reading::Markup,
        "PLAINTEXT state" => Reading::Plain,
        "RCDATA state" => Reading::Escapable,
        "RAWTEXT state" => Reading::Raw,
        "Script data state" => Reading::Script,
        "CDATA section state" => Reading::Cdata,
        _ => panic!("no such state: {state}"),
    }
}

#[test]
fn tokens() {
    let mut counts = Vec::new();
    let mut failed = Vec::new();
    for (file, source) in files("tokenizer") {
        let mut count = Count::default();
        let all = Reader::of(&source).value();
        // Those of `xmlViolationTests` are for programs that turn HTML into
        // XML and may change some characters.
        let xml = all.get("xmlViolationTests").map_or(0, |l| l.list().len());
        count.skipped += xml;
        for (i, t) in all
            .get("tests")
            .map_or(&[][..], Json::list)
            .iter()
            .enumerate()
        {
            let double = t.get("doubleEscaped") == Some(&Json::Bool(true));
            let part = |name: &str| match double {
                true => t.get(name).unwrap().unescaped(),
                false => t.get(name).unwrap().clone(),
            };
            let (input, output) = (part("input"), part("output"));
            // Half a character can't come out of the decoder.
            let Some(input) = input.text().filter(|_| !output.broken()) else {
                count.skipped += 1;
                continue;
            };
            let states: Vec<&str> = match t.get("initialStates") {
                Some(l) => l.list().iter().filter_map(Json::text).collect(),
                None => vec!["Data state"],
            };
            let last = t.get("lastStartTag").and_then(Json::text).unwrap_or("");
            let mut results = states.iter().map(|s| tokens_of(input, reading(s), last));
            match results.find(|got| got != output.list()) {
                None => count.passed += 1,
                Some(got) => {
                    count.failed += 1;
                    let what = format!("{input:?}\nexpected {output:?}\ngot {got:?}\n");
                    failed.push((file.clone(), i + 1, what));
                }
            }
        }
        counts.push((file, count));
    }
    report("All tokens", &counts, &failed, TOKENS);
}
