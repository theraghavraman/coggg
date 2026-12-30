//! What extensions do with requests: `declarativeNetRequest`.

use super::json::Json;
use coggg_js::regexp::{compile, Program};
use coggg_js::string::JsStr;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use url::Url;

#[derive(Clone, Debug, PartialEq)]
pub enum Header {
    Set(String),
    Append(String),
    Remove,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Allow,
    /// And all that the page asks for.
    AllowAll,
    Block,
    Upgrade,
    Redirect(Turn),
    /// Of the request, and of the answer.
    Headers(Vec<(String, Header)>, Vec<(String, Header)>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Turn {
    To(String),
    /// A file of the extension.
    File(String),
    /// With `\1` for what the rule's expression found.
    Pieces(String),
    /// Parts of the address to change.
    Parts(Json),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    None,
    /// `|`: the address begins or ends here.
    Address,
    /// `||`: a site's name begins here.
    Site,
}

/// What `urlFilter` says.
#[derive(Clone, Debug)]
struct Filter {
    from: Edge,
    to: Edge,
    /// Between them there may be anything.
    parts: Vec<Vec<u8>>,
}

#[derive(Debug)]
pub struct Rule {
    pub id: u32,
    priority: u32,
    pub action: Action,
    filter: Option<Filter>,
    /// An expression as it is written; see [`expression`].
    regex: Option<String>,
    exact_case: bool,
    /// Sites the request goes to, and comes from; and those it doesn't.
    to: [Vec<String>; 2],
    by: [Vec<String>; 2],
    kinds: [Vec<String>; 2],
    methods: [Vec<String>; 2],
    /// Only of the page's own site, or only of others.
    third: Option<bool>,
}

/// A request to be judged.
#[derive(Clone, Copy, Debug)]
pub struct Question<'a> {
    pub url: &'a Url,
    /// `main_frame`, `script`, `image` and so on.
    pub kind: &'a str,
    pub method: &'a str,
    /// The page that asks.
    pub by: Option<&'a Url>,
}

/// Letters that a word of an address is made of. The others end it.
fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'%')
}

fn is_token(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'%'
}

impl Filter {
    fn parse(t: &str) -> Filter {
        let mut t = t.as_bytes();
        let mut from = Edge::None;
        if let Some(r) = t.strip_prefix(b"||") {
            (from, t) = (Edge::Site, r);
        } else if let Some(r) = t.strip_prefix(b"|") {
            (from, t) = (Edge::Address, r);
        }
        let mut to = Edge::None;
        if let Some(r) = t.strip_suffix(b"|") {
            (to, t) = (Edge::Address, r);
        }
        Filter {
            from,
            to,
            parts: t.split(|b| *b == b'*').map(<[u8]>::to_vec).collect(),
        }
    }

    /// Whether `p` is there at `at`; where it ends.
    fn part(p: &[u8], t: &[u8], at: usize) -> Option<usize> {
        let mut i = at;
        for c in p {
            match (c, t.get(i)) {
                // What ends a word, or the end itself.
                (b'^', None) => continue,
                (b'^', Some(b)) if !is_word(*b) => {}
                (c, Some(b)) if c == b => {}
                _ => return None,
            }
            i += 1;
        }
        Some(i)
    }

    fn fits(&self, t: &[u8], host: (usize, usize)) -> bool {
        let last = self.parts.len() - 1;
        let first = &self.parts[0];
        let starts: Box<dyn Iterator<Item = usize>> = match self.from {
            Edge::Address => Box::new(std::iter::once(0)),
            Edge::Site => {
                let dots = (host.0..host.1).filter(|i| t[*i] == b'.').map(|i| i + 1);
                Box::new(std::iter::once(host.0).chain(dots))
            }
            Edge::None => Box::new(0..=t.len()),
        };
        let ends = |at: usize| self.to == Edge::None || at >= t.len();
        for s in starts {
            let Some(mut at) = Filter::part(first, t, s) else {
                continue;
            };
            if last == 0 {
                if ends(at) {
                    return true;
                }
                continue;
            }
            let mut good = true;
            for (n, p) in self.parts[1..].iter().enumerate() {
                let is_last = n + 1 == last;
                let found = (at..=t.len()).find_map(|i| {
                    let e = Filter::part(p, t, i)?;
                    (!is_last || ends(e)).then_some(e)
                });
                match found {
                    Some(e) => at = e,
                    None => {
                        good = false;
                        break;
                    }
                }
            }
            if good {
                return true;
            }
        }
        false
    }

    /// Its longest whole word, by which it is found.
    fn token(&self) -> Option<Vec<u8>> {
        let mut best: Option<&[u8]> = None;
        for (n, p) in self.parts.iter().enumerate() {
            let mut i = 0;
            while i < p.len() {
                if !is_token(p[i]) {
                    i += 1;
                    continue;
                }
                let from = i;
                while i < p.len() && is_token(p[i]) {
                    i += 1;
                }
                // One that could be a piece of a longer one is no use.
                let begins = from > 0 || n == 0 && self.from != Edge::None;
                let ends = i < p.len() || n + 1 == self.parts.len() && self.to == Edge::Address;
                if begins && ends && best.is_none_or(|b| b.len() < i - from) {
                    best = Some(&p[from..i]);
                }
            }
        }
        best.filter(|b| b.len() > 1).map(<[u8]>::to_ascii_lowercase)
    }
}

/// An expression, ready to use. Each thread has its own.
fn expression(t: &str, exact_case: bool) -> Option<Rc<Program>> {
    type Known = HashMap<(String, bool), Option<Rc<Program>>>;
    thread_local! {
        static KNOWN: RefCell<Known> = RefCell::default();
    }
    KNOWN.with(|k| {
        let mut all = k.borrow_mut();
        if all.len() > 5000 {
            all.clear();
        }
        let new = || {
            let flags = JsStr::from(if exact_case { "" } else { "i" });
            compile(&JsStr::from(t), &flags).ok().map(Rc::new)
        };
        all.entry((t.to_string(), exact_case))
            .or_insert_with(new)
            .clone()
    })
}

/// Whether a site is one of these, or under one.
fn under(host: &str, sites: &[String]) -> bool {
    sites.iter().any(|s| {
        let e = host.strip_suffix(&**s);
        e.is_some_and(|e| e.is_empty() || e.ends_with('.'))
    })
}

fn site_of(host: &str) -> &str {
    psl::domain_str(host).unwrap_or(host)
}

impl Rule {
    pub fn parse(j: &Json) -> Result<Rule, String> {
        let id = j.get("id").number().filter(|n| *n >= 1.0);
        let id = id.ok_or("a rule has no number")? as u32;
        let c = j.get("condition");
        let a = j.get("action");
        let wrong = |what: &str| format!("rule {id}: {what}");
        let lower = |k: &str| -> Vec<String> {
            let all = c.get(k).texts();
            all.iter().map(|t| t.to_ascii_lowercase()).collect()
        };
        let headers = |k: &str| -> Vec<(String, Header)> {
            let one = |h: &Json| {
                let name = h.get("header").text()?.to_ascii_lowercase();
                let value = h.get("value").text().unwrap_or_default().to_string();
                Some(match h.get("operation").text()? {
                    "set" => (name, Header::Set(value)),
                    "append" => (name, Header::Append(value)),
                    "remove" => (name, Header::Remove),
                    _ => return None,
                })
            };
            a.get(k).list().iter().filter_map(one).collect()
        };
        let exact_case = c.get("isUrlFilterCaseSensitive").flag() == Some(true);
        let action = match a.get("type").text().unwrap_or_default() {
            "allow" => Action::Allow,
            "allowAllRequests" => Action::AllowAll,
            "block" => Action::Block,
            "upgradeScheme" => Action::Upgrade,
            "modifyHeaders" => {
                Action::Headers(headers("requestHeaders"), headers("responseHeaders"))
            }
            "redirect" => {
                let r = a.get("redirect");
                let turn = if let Some(u) = r.get("url").text() {
                    Turn::To(u.into())
                } else if let Some(p) = r.get("extensionPath").text() {
                    Turn::File(p.into())
                } else if let Some(p) = r.get("regexSubstitution").text() {
                    Turn::Pieces(p.into())
                } else if !r.get("transform").is_null() {
                    Turn::Parts(r.get("transform").clone())
                } else {
                    return Err(wrong("it doesn't say where to go"));
                };
                Action::Redirect(turn)
            }
            _ => return Err(wrong("its action is not known")),
        };
        let filter = c.get("urlFilter").text().map(|t| {
            let t = if exact_case {
                t.to_string()
            } else {
                t.to_ascii_lowercase()
            };
            Filter::parse(&t)
        });
        let regex = match c.get("regexFilter").text() {
            Some(t) => {
                let flags = if exact_case { "" } else { "i" };
                compile(&JsStr::from(t), &JsStr::from(flags))
                    .map_err(|_| wrong("its expression can't be read"))?;
                Some(t.to_string())
            }
            None => None,
        };
        let mut by = lower("initiatorDomains");
        by.extend(lower("domains"));
        let mut not_by = lower("excludedInitiatorDomains");
        not_by.extend(lower("excludedDomains"));
        Ok(Rule {
            id,
            priority: j.get("priority").number().unwrap_or(1.0).max(1.0) as u32,
            action,
            filter,
            regex,
            exact_case,
            to: [lower("requestDomains"), lower("excludedRequestDomains")],
            by: [by, not_by],
            kinds: [lower("resourceTypes"), lower("excludedResourceTypes")],
            methods: [lower("requestMethods"), lower("excludedRequestMethods")],
            third: match c.get("domainType").text() {
                Some("thirdParty") => Some(true),
                Some("firstParty") => Some(false),
                _ => None,
            },
        })
    }

    /// How strong it is: first what the extension says, then blocking less
    /// is stronger.
    fn rank(&self) -> (u32, u8) {
        let kind = match self.action {
            Action::Allow => 5,
            Action::AllowAll => 4,
            Action::Block => 3,
            Action::Upgrade => 2,
            Action::Redirect(_) => 1,
            Action::Headers(..) => 0,
        };
        (self.priority, kind)
    }

    fn fits(&self, q: &Question, a: &Asked) -> bool {
        let none = |v: &[String]| v.is_empty();
        let [kinds, not_kinds] = &self.kinds;
        // Whole pages only if the rule says so.
        let kind = if none(kinds) {
            (q.kind != "main_frame" || matches!(self.action, Action::Allow | Action::Headers(..)))
                && !not_kinds.iter().any(|k| k == q.kind)
        } else {
            kinds.iter().any(|k| k == q.kind)
        };
        if !kind {
            return false;
        }
        let [methods, not_methods] = &self.methods;
        let is = |m: &String| m.eq_ignore_ascii_case(q.method);
        if !none(methods) && !methods.iter().any(is) || not_methods.iter().any(is) {
            return false;
        }
        let [to, not_to] = &self.to;
        if !none(to) && !under(a.host, to) || under(a.host, not_to) {
            return false;
        }
        let [by, not_by] = &self.by;
        if !none(by) && !under(a.by, by) || !a.by.is_empty() && under(a.by, not_by) {
            return false;
        }
        if let Some(third) = self.third {
            if third != a.third {
                return false;
            }
        }
        let text = if self.exact_case { a.text } else { a.lower };
        if self.filter.as_ref().is_some_and(|f| !f.fits(text, a.place)) {
            return false;
        }
        self.regex.is_none() || self.found(q.url).is_some()
    }

    /// What its expression finds in an address.
    fn found(&self, u: &Url) -> Option<Vec<String>> {
        let t = JsStr::from(u.as_str());
        let r = expression(self.regex.as_ref()?, self.exact_case)?;
        // Not for ever.
        let mut left = 100;
        let mut go_on = || {
            left -= 1;
            left > 0
        };
        let found = r.exec(&t, 0, &mut go_on).ok()??;
        let piece =
            |s: &Option<(usize, usize)>| s.map_or(String::new(), |(a, b)| t.slice(a, b).to_rust());
        Some(found.iter().map(piece).collect())
    }

    /// Where a request goes instead.
    fn turned(&self, u: &Url, base: &str) -> Option<Url> {
        let Action::Redirect(turn) = &self.action else {
            return None;
        };
        match turn {
            Turn::To(t) => Url::parse(t).ok(),
            Turn::File(p) => Url::parse(base).ok()?.join(p.trim_start_matches('/')).ok(),
            Turn::Pieces(p) => {
                let found = self.found(u)?;
                let mut out = String::new();
                let mut t = p.chars();
                while let Some(c) = t.next() {
                    if c != '\\' {
                        out.push(c);
                        continue;
                    }
                    match t.next() {
                        Some(d) if d.is_ascii_digit() => {
                            let n = d as usize - '0' as usize;
                            out.push_str(found.get(n).map_or("", |s| s));
                        }
                        Some(c) => out.push(c),
                        None => {}
                    }
                }
                Url::parse(&out).ok()
            }
            Turn::Parts(p) => {
                let mut u = u.clone();
                if let Some(s) = p.get("scheme").text() {
                    u.set_scheme(s).ok()?;
                }
                if let Some(h) = p.get("host").text() {
                    u.set_host(Some(h)).ok()?;
                }
                if let Some(v) = p.get("port").text() {
                    u.set_port(v.parse().ok()).ok()?;
                }
                if let Some(v) = p.get("path").text() {
                    u.set_path(v);
                }
                if let Some(v) = p.get("query").text() {
                    let v = v.trim_start_matches('?');
                    u.set_query((!v.is_empty()).then_some(v));
                }
                if let Some(v) = p.get("fragment").text() {
                    let v = v.trim_start_matches('#');
                    u.set_fragment((!v.is_empty()).then_some(v));
                }
                let q = p.get("queryTransform");
                if !q.is_null() {
                    let gone = q.get("removeParams").texts();
                    let mut all: Vec<(String, String)> = u
                        .query_pairs()
                        .map(|(k, v)| (k.into_owned(), v.into_owned()))
                        .filter(|(k, _)| !gone.contains(k))
                        .collect();
                    for n in q.get("addOrReplaceParams").list() {
                        let (Some(k), Some(v)) = (n.get("key").text(), n.get("value").text())
                        else {
                            continue;
                        };
                        match all.iter_mut().find(|p| p.0 == k) {
                            Some(p) => p.1 = v.to_string(),
                            None if n.get("replaceOnly").flag() == Some(true) => {}
                            None => all.push((k.to_string(), v.to_string())),
                        }
                    }
                    if all.is_empty() {
                        u.set_query(None);
                    } else {
                        u.query_pairs_mut().clear().extend_pairs(all);
                    }
                }
                Some(u)
            }
        }
    }
}

/// What all rules want to know of a request.
struct Asked<'a> {
    text: &'a [u8],
    lower: &'a [u8],
    /// Where the site's name is in it.
    place: (usize, usize),
    host: &'a str,
    by: &'a str,
    third: bool,
}

/// What becomes of a request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Verdict {
    pub block: bool,
    pub go: Option<Url>,
    /// An extension wants it to be left alone.
    pub allow: bool,
    /// It is blocked as a tracker, by CoGgg itself.
    pub tracker: bool,
    /// Of the request, and of the answer.
    pub headers: [Vec<(String, Header)>; 2],
}

impl Verdict {
    pub fn is_nothing(&self) -> bool {
        !self.block && self.go.is_none() && self.headers.iter().all(Vec::is_empty)
    }
}

/// Many rules, which are found by a word or a site in them.
#[derive(Debug, Default)]
pub struct Rules {
    all: Vec<Rule>,
    words: HashMap<Vec<u8>, Vec<u32>>,
    sites: HashMap<String, Vec<u32>>,
    /// Those that have neither.
    rest: Vec<u32>,
}

impl Rules {
    pub fn new(all: Vec<Rule>) -> Rules {
        let mut r = Rules::default();
        for (i, rule) in all.iter().enumerate() {
            let i = i as u32;
            // No more places to look than there have to be.
            let word = rule.filter.as_ref().and_then(Filter::token);
            if let Some(w) = word {
                r.words.entry(w).or_default().push(i);
            } else if !rule.to[0].is_empty() {
                for s in &rule.to[0] {
                    r.sites.entry(s.clone()).or_default().push(i);
                }
            } else {
                r.rest.push(i);
            }
        }
        r.all = all;
        r
    }

    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// The verdict of one extension, whose own files are at `base`.
    pub fn judge(&self, q: &Question, base: &str) -> Verdict {
        let text = q.url.as_str().split('#').next().unwrap_or_default();
        let lower = text.to_ascii_lowercase();
        let host = q.url.host_str().unwrap_or_default();
        let by = q.by.and_then(Url::host_str).unwrap_or_default();
        let from = text.find("://").map_or(0, |i| i + 3);
        // Past a name and a password.
        let from = from + text[from..].find(host).unwrap_or(0);
        let a = Asked {
            text: text.as_bytes(),
            lower: lower.as_bytes(),
            place: (from, (from + host.len()).min(text.len())),
            host,
            by,
            third: site_of(host) != site_of(by),
        };
        let mut found: Vec<u32> = self.rest.clone();
        for w in lower.as_bytes().split(|b| !is_token(*b)) {
            found.extend(self.words.get(w).into_iter().flatten());
        }
        let mut h = host;
        loop {
            found.extend(self.sites.get(h).into_iter().flatten());
            match h.split_once('.') {
                Some((_, r)) => h = r,
                None => break,
            }
        }
        found.sort_unstable();
        found.dedup();
        let mut fits: Vec<&Rule> = found
            .iter()
            .map(|i| &self.all[*i as usize])
            .filter(|r| r.fits(q, &a))
            .collect();
        fits.sort_by_key(|r| std::cmp::Reverse(r.rank()));
        let mut v = Verdict::default();
        let mut allowed = 0;
        for r in fits {
            match &r.action {
                Action::Headers(ask, answer) => {
                    if r.priority > allowed {
                        v.headers[0].extend(ask.iter().cloned());
                        v.headers[1].extend(answer.iter().cloned());
                    }
                }
                _ if v.block || v.go.is_some() || v.allow => {}
                Action::Allow | Action::AllowAll => {
                    v.allow = true;
                    allowed = r.priority;
                }
                Action::Block => v.block = true,
                Action::Upgrade => {
                    let mut u = q.url.clone();
                    if u.scheme() == "http" && u.set_scheme("https").is_ok() {
                        v.go = Some(u);
                    }
                }
                Action::Redirect(_) => v.go = r.turned(q.url, base).filter(|u| u != q.url),
            }
        }
        v
    }
}

/// Change a list of headers as rules say.
pub fn change(headers: &mut Vec<(String, String)>, by: &[(String, Header)]) {
    let mut done: Vec<&str> = Vec::new();
    for (name, how) in by {
        // The strongest rule has the say, but others may add more.
        let first = !done.contains(&&**name);
        match how {
            Header::Remove if first => headers.retain(|h| !h.0.eq_ignore_ascii_case(name)),
            Header::Set(v) if first => {
                headers.retain(|h| !h.0.eq_ignore_ascii_case(name));
                headers.push((name.clone(), v.clone()));
            }
            Header::Append(v) => headers.push((name.clone(), v.clone())),
            _ => {}
        }
        done.push(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(t: &str) -> Rules {
        let all = Json::parse(t).unwrap();
        Rules::new(all.list().iter().map(|r| Rule::parse(r).unwrap()).collect())
    }

    fn ask(r: &Rules, url: &str, kind: &str) -> Verdict {
        let (u, by) = (
            Url::parse(url).unwrap(),
            Url::parse("https://page.test/").unwrap(),
        );
        let q = Question {
            url: &u,
            kind,
            method: "GET",
            by: Some(&by),
        };
        r.judge(&q, "chrome-extension://abc/")
    }

    #[test]
    fn filters_find_what_they_should() {
        let fits = |f: &str, u: &str| {
            let t = format!(
                r#"[{{"id":1,"action":{{"type":"block"}},"condition":{{"urlFilter":{f:?}}}}}]"#
            );
            ask(&rules(&t), u, "script").block
        };
        assert!(fits("||ads.test^", "https://ads.test/x.js"));
        assert!(fits("||ads.test^", "https://a.ads.test:80/x.js"));
        assert!(fits("||ads.test^", "https://ads.test"));
        assert!(!fits("||ads.test^", "https://badads.test/x.js"));
        assert!(!fits("||ads.test^", "https://ads.test.org/x.js"));
        assert!(!fits("||ads.test^", "https://x.org/?u=ads.test/"));
        assert!(fits("/banner/*/img^", "https://x.org/banner/foo/img?a"));
        assert!(!fits("/banner/*/img^", "https://x.org/banner/img"));
        assert!(fits("|https://x.org/a", "https://x.org/abc"));
        assert!(!fits("|x.org", "https://x.org/"));
        assert!(fits(".js|", "https://x.org/a.js"));
        assert!(!fits(".js|", "https://x.org/a.js?x"));
        assert!(fits("ABC", "https://x.org/xabcx"));
        assert!(fits("*", "https://x.org/"));
    }

    #[test]
    fn the_strongest_rule_decides() {
        let r = rules(
            r#"[
            {"id":1,"priority":1,"action":{"type":"block"},"condition":{"requestDomains":["ads.test"]}},
            {"id":2,"priority":2,"action":{"type":"allow"},"condition":{"urlFilter":"/good/"}},
            {"id":3,"priority":3,"action":{"type":"redirect","redirect":{"extensionPath":"/none.js"}},"condition":{"urlFilter":"||ads.test/good/lib","resourceTypes":["script"]}},
            {"id":4,"action":{"type":"block"},"condition":{"urlFilter":"track","domainType":"thirdParty","excludedInitiatorDomains":["other.test"]}},
            {"id":5,"action":{"type":"redirect","redirect":{"regexSubstitution":"https://new.test/\\1"}},"condition":{"regexFilter":"^https://old\\.test/(.*)$"}},
            {"id":6,"action":{"type":"modifyHeaders","requestHeaders":[{"header":"Referer","operation":"remove"}]},"condition":{"urlFilter":"|https"}},
            {"id":7,"action":{"type":"redirect","redirect":{"transform":{"queryTransform":{"removeParams":["utm"]}}}},"condition":{"urlFilter":"utm=","resourceTypes":["main_frame"]}}
            ]"#,
        );
        assert!(ask(&r, "https://x.ads.test/a", "image").block);
        assert!(ask(&r, "https://ads.test/good/a", "image").allow);
        let v = ask(&r, "https://ads.test/good/lib.js", "script");
        assert_eq!(v.go.unwrap().as_str(), "chrome-extension://abc/none.js");
        assert!(ask(&r, "https://b.test/track", "image").block);
        assert!(!ask(&r, "https://page.test/track", "image").block);
        assert!(!ask(&r, "https://b.test/track", "main_frame").block);
        let v = ask(&r, "https://old.test/a/b", "image");
        assert_eq!(v.go.unwrap().as_str(), "https://new.test/a/b");
        assert_eq!(v.headers[0], [("referer".into(), Header::Remove)]);
        let v = ask(&r, "https://b.test/?a=1&utm=2", "main_frame");
        assert_eq!(v.go.unwrap().as_str(), "https://b.test/?a=1");
        assert!(ask(&r, "https://b.test/?a=1", "main_frame").go.is_none());
    }
}
