//! Content security policies (3.9): what a site lets its own pages load and
//! run, so that a script somebody slipped into one of them can't. Read from
//! the `Content-Security-Policy` headers and `<meta>`s of a page; every
//! policy has to agree. Also subresource integrity: a file that isn't the
//! one the page expects isn't used.
//!
//! Not covered: reports, `sandbox`, `require-trusted-types-for`. Nothing of
//! a policy keeps extensions from working.

use crate::place::Place;
use coggg_engine::dom::Inline;
use ring::digest;
use std::sync::Arc;
use url::Url;

/// What something is for, as policies tell things apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Script,
    /// `onclick="…"`
    ScriptAttribute,
    Style,
    /// `style="…"`
    StyleAttribute,
    Image,
    Font,
    Media,
    Connect,
    Frame,
    Worker,
    Manifest,
    Object,
    FormAction,
    BaseUri,
}

impl Kind {
    /// The directives that have a say, the first that is there decides.
    fn directives(self) -> &'static [&'static str] {
        match self {
            Kind::Script => &["script-src-elem", "script-src", "default-src"],
            Kind::ScriptAttribute => &["script-src-attr", "script-src", "default-src"],
            Kind::Style => &["style-src-elem", "style-src", "default-src"],
            Kind::StyleAttribute => &["style-src-attr", "style-src", "default-src"],
            Kind::Image => &["img-src", "default-src"],
            Kind::Font => &["font-src", "default-src"],
            Kind::Media => &["media-src", "default-src"],
            Kind::Connect => &["connect-src", "default-src"],
            Kind::Frame => &["frame-src", "child-src", "default-src"],
            Kind::Worker => &["worker-src", "child-src", "script-src", "default-src"],
            Kind::Manifest => &["manifest-src", "default-src"],
            Kind::Object => &["object-src", "default-src"],
            Kind::FormAction => &["form-action"],
            Kind::BaseUri => &["base-uri"],
        }
    }

    /// What a request is for, by its [`crate::FetchOptions::destination`].
    pub fn of_destination(d: &str) -> Option<Kind> {
        Some(match d {
            "script" => Kind::Script,
            "style" => Kind::Style,
            "image" => Kind::Image,
            "font" => Kind::Font,
            "audio" | "video" | "track" => Kind::Media,
            "worker" | "sharedworker" | "serviceworker" => Kind::Worker,
            "manifest" => Kind::Manifest,
            "object" | "embed" => Kind::Object,
            "fetch" => Kind::Connect,
            _ => return None,
        })
    }
}

/// What an element says of the script or sheet it brings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Own {
    /// `nonce`: a word only the server and its page know.
    pub nonce: String,
    /// `integrity`: what the file has to be.
    pub integrity: String,
    /// A script that already runs brought it.
    pub trusted: bool,
}

impl Own {
    /// Of an element in a page.
    pub fn of(doc: &coggg_engine::Document, node: coggg_engine::NodeId) -> Own {
        let attr = |name: &str| {
            let v = doc.element(node).and_then(|e| e.attr(name));
            v.unwrap_or("").trim().to_string()
        };
        Own {
            nonce: attr("nonce"),
            integrity: attr("integrity"),
            trusted: false,
        }
    }
}

/// One policy: directives and what they allow.
type Rules = Vec<(String, Vec<String>)>;

/// The policies of a page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Csp {
    policies: Vec<Rules>,
    /// The page they are for.
    own: Url,
}

const MOST_POLICIES: usize = 32;

fn read_policy(text: &str) -> Rules {
    let mut out: Rules = Vec::new();
    for d in text.split(';') {
        let mut words = d.split_ascii_whitespace();
        let Some(name) = words.next().map(str::to_ascii_lowercase) else {
            continue;
        };
        // Said twice: the first counts.
        if !out.iter().any(|(n, _)| *n == name) {
            out.push((name, words.map(str::to_string).collect()));
        }
    }
    out
}

impl Csp {
    /// The policies `headers` hold for the page at `own`, if any.
    pub fn new(headers: &[String], own: &Url) -> Option<Arc<Csp>> {
        let policies: Vec<Rules> = headers
            .iter()
            .map(|p| read_policy(p))
            .filter(|p| !p.is_empty())
            .take(MOST_POLICIES)
            .collect();
        let own = own.clone();
        (!policies.is_empty()).then(|| Arc::new(Csp { policies, own }))
    }

    /// `before`, if any, and what the `<meta>`s in the head of `doc` add.
    pub fn with_metas(
        before: Option<Arc<Csp>>,
        doc: &coggg_engine::Document,
        own: &Url,
    ) -> Option<Arc<Csp>> {
        let metas = doc.find_shown("meta").into_iter().filter_map(|n| {
            let e = doc.element(n).filter(|e| e.tag == "meta")?;
            let is = e.attr("http-equiv")?.trim();
            let head = doc.parent(n).and_then(|p| doc.tag(p)) == Some("head");
            (head && is.eq_ignore_ascii_case("content-security-policy"))
                .then(|| read_policy(e.attr("content").unwrap_or("")))
        });
        let metas: Vec<Rules> = metas.filter(|p| !p.is_empty()).collect();
        if metas.is_empty() {
            return before;
        }
        let mut all = before.map_or_else(
            || Csp {
                policies: Vec::new(),
                own: own.clone(),
            },
            |b| (*b).clone(),
        );
        all.policies.extend(metas);
        all.policies.truncate(MOST_POLICIES);
        Some(Arc::new(all))
    }

    /// The lists that have a say about `kind`, one for each policy with one.
    fn lists(&self, kind: Kind) -> impl Iterator<Item = &[String]> {
        self.policies.iter().filter_map(move |p| {
            let named = |d: &&str| p.iter().find(|(n, _)| n == *d);
            let found = kind.directives().iter().find_map(named);
            found.map(|(_, list)| &list[..])
        })
    }

    /// Whether `url` may be loaded as `kind`. `led` says that a redirect led
    /// there.
    pub fn allows(&self, kind: Kind, url: &Url, led: bool, own: &Own) -> bool {
        // What an extension puts into a page is not the site's.
        if url.scheme() == crate::extensions::SCHEME {
            return true;
        }
        self.lists(kind).all(|list| {
            if matches!(kind, Kind::Script | Kind::Style) && has_nonce(list, &own.nonce) {
                return true;
            }
            if kind == Kind::Script {
                if hashes_named(list, &own.integrity) {
                    return true;
                }
                if says(list, "'strict-dynamic'") {
                    return own.trusted;
                }
            }
            list.iter().any(|s| source_fits(s, url, &self.own, led))
        })
    }

    /// Whether `text`, written into the page itself, may be used as `kind`.
    pub fn allows_inline(&self, kind: Kind, nonce: &str, text: &str) -> bool {
        self.lists(kind).all(|list| {
            let attribute = matches!(kind, Kind::ScriptAttribute | Kind::StyleAttribute);
            if !attribute && has_nonce(list, nonce) {
                return true;
            }
            if (!attribute || says(list, "'unsafe-hashes'"))
                && list.iter().any(|s| {
                    let hash = quoted(s).and_then(read_hash);
                    hash.is_some_and(|h| h.fits(text.as_bytes()))
                })
            {
                return true;
            }
            // Who names some of them doesn't mean all of them.
            let strict = list.iter().filter_map(|s| quoted(s)).any(|s| {
                let s = s.to_ascii_lowercase();
                s.starts_with("nonce-") || s == "strict-dynamic" || read_hash(&s).is_some()
            });
            !strict && says(list, "'unsafe-inline'")
        })
    }

    /// Whether scripts may make scripts out of text (`eval`).
    pub fn allows_eval(&self) -> bool {
        self.policies.iter().all(|p| {
            let of = |d: &str| p.iter().find(|(n, _)| n == d);
            of("script-src")
                .or_else(|| of("default-src"))
                .is_none_or(|(_, list)| says(list, "'unsafe-eval'"))
        })
    }

    /// Whether what is written with `http:` is to be loaded with `https:`.
    pub fn upgrades(&self) -> bool {
        let mut all = self.policies.iter().flatten();
        all.any(|(n, _)| n == "upgrade-insecure-requests")
    }
}

/// What the page itself brings, as the engine and its scripts ask.
impl coggg_engine::dom::Guard for Csp {
    fn inline(&self, what: Inline, nonce: &str, text: &str) -> bool {
        let kind = match what {
            Inline::Script => Kind::Script,
            Inline::ScriptAttribute => Kind::ScriptAttribute,
            Inline::Style => Kind::Style,
        };
        self.allows_inline(kind, nonce, text)
    }
    fn eval(&self) -> bool {
        self.allows_eval()
    }
}

fn says(list: &[String], word: &str) -> bool {
    list.iter().any(|s| s.eq_ignore_ascii_case(word))
}

fn quoted(s: &str) -> Option<&str> {
    s.strip_prefix('\'')?.strip_suffix('\'')
}

fn has_nonce(list: &[String], nonce: &str) -> bool {
    !nonce.is_empty()
        && list.iter().filter_map(|s| quoted(s)).any(|s| {
            let head = s.get(..6).filter(|h| h.eq_ignore_ascii_case("nonce-"));
            head.is_some() && s[6..] == *nonce
        })
}

/// A hash as `sha256-…` writes it.
struct Hash {
    algorithm: &'static digest::Algorithm,
    value: Vec<u8>,
}

impl Hash {
    fn fits(&self, bytes: &[u8]) -> bool {
        digest::digest(self.algorithm, bytes).as_ref() == self.value
    }
    fn strength(&self) -> usize {
        self.algorithm.output_len()
    }
}

fn read_hash(s: &str) -> Option<Hash> {
    let (name, value) = s.split_once('-')?;
    let algorithm = match name.to_ascii_lowercase().as_str() {
        "sha256" => &digest::SHA256,
        "sha384" => &digest::SHA384,
        "sha512" => &digest::SHA512,
        _ => return None,
    };
    let value = value.split('?').next()?;
    let value = value.replace('-', "+").replace('_', "/");
    let value = crate::net::decode_base64(value.as_bytes())?;
    Some(Hash { algorithm, value })
}

/// Whether `list` names every file that `integrity` allows.
fn hashes_named(list: &[String], integrity: &str) -> bool {
    let wanted: Vec<Hash> = integrity
        .split_ascii_whitespace()
        .filter_map(read_hash)
        .collect();
    let named: Vec<Hash> = list
        .iter()
        .filter_map(|s| quoted(s))
        .filter_map(read_hash)
        .collect();
    !wanted.is_empty()
        && wanted.iter().all(|w| {
            let same = |n: &Hash| n.strength() == w.strength() && n.value == w.value;
            named.iter().any(same)
        })
}

/// Whether a file is what `integrity` says it has to be. Kinds of hash that
/// CoGgg doesn't know don't count; of the others, the strongest does.
pub fn is_whole(integrity: &str, bytes: &[u8]) -> bool {
    let all: Vec<Hash> = integrity
        .split_ascii_whitespace()
        .filter_map(read_hash)
        .collect();
    let Some(best) = all.iter().map(Hash::strength).max() else {
        return true;
    };
    let mut best = all.iter().filter(|h| h.strength() == best);
    best.any(|h| h.fits(bytes))
}

/// Whether `source` stands for `url` in a policy of the page at `own`.
fn source_fits(source: &str, url: &Url, own: &Url, led: bool) -> bool {
    let lower = source.to_ascii_lowercase();
    // `https` stands in for `http`, and so on; never the other way round.
    let scheme_fits = |wanted: &str| {
        let is = url.scheme();
        is == wanted
            || match wanted {
                "http" => matches!(is, "https" | "ws" | "wss"),
                "https" => is == "wss",
                "ws" => matches!(is, "wss" | "http" | "https"),
                "wss" => is == "https",
                _ => false,
            }
    };
    let web = matches!(url.scheme(), "http" | "https" | "ws" | "wss");
    if lower == "*" {
        return web || url.scheme() == own.scheme();
    }
    if lower == "'self'" {
        // What a page made itself has to be named, `blob:`.
        if url.scheme() == "blob" {
            return false;
        }
        if url.site() == own.site() {
            return true;
        }
        let same_host = url.host_str().is_some() && url.host_str() == own.host_str();
        let port = |u: &Url| u.port_or_known_default();
        let usual = |u: &Url| u.port().is_none();
        return same_host
            && scheme_fits(own.scheme())
            && (port(url) == port(own) || (usual(url) && usual(own)));
    }
    if lower.starts_with('\'') {
        return false;
    }
    // A scheme alone, `data:`.
    if let Some(s) = lower.strip_suffix(':') {
        if s.starts_with(|c: char| c.is_ascii_alphabetic())
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            return scheme_fits(s);
        }
    }
    let (scheme, rest) = match source.split_once("://") {
        Some((s, r)) => (Some(s.to_ascii_lowercase()), r),
        None => (None, source),
    };
    if !scheme_fits(scheme.as_deref().unwrap_or(own.scheme())) {
        return false;
    }
    let (place, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let (host, port) = match place.rsplit_once(':') {
        Some((h, p)) if !p.ends_with(']') => (h, Some(p)),
        _ => (place, None),
    };
    let host = host.to_ascii_lowercase();
    let is = url.host_str().unwrap_or("").to_ascii_lowercase();
    let host_fits = match host.strip_prefix('*') {
        Some("") => true,
        Some(end) => end.starts_with('.') && is.ends_with(end),
        None => !is.is_empty() && is == host,
    };
    let port_fits = match port {
        Some("*") => true,
        // The usual one, also after the step from `http` to `https`.
        None => url.port().is_none(),
        Some(p) => {
            let is = url.port_or_known_default();
            p.parse().ok() == is || (p == "80" && is == Some(443))
        }
    };
    // Where a redirect led is not told by way of the policy.
    let path = path.split(['?', '#']).next().unwrap_or("");
    let path_fits = led || path.is_empty() || {
        let plain = |s: &str| crate::net::percent_decode(s);
        let (wanted, is) = (plain(path), plain(url.path()));
        match path.ends_with('/') {
            true => is.starts_with(&wanted),
            false => is == wanted,
        }
    };
    host_fits && port_fits && path_fits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn csp(policy: &str) -> Arc<Csp> {
        let own = Url::parse("https://shop.example/page").unwrap();
        Csp::new(&[policy.to_string()], &own).unwrap()
    }

    fn loads(policy: &str, kind: Kind, url: &str) -> bool {
        let url = Url::parse(url).unwrap();
        csp(policy).allows(kind, &url, false, &Own::default())
    }

    #[test]
    fn sources_stand_for_addresses() {
        for (source, url, fits) in [
            ("'self'", "https://shop.example/a.js", true),
            ("'self'", "https://www.shop.example/a.js", false),
            ("'self'", "http://shop.example/a.js", false),
            ("'self'", "wss://shop.example/live", true),
            ("'none'", "https://shop.example/a.js", false),
            ("*", "https://any.example/a.js", true),
            ("*", "data:text/plain,x", false),
            ("data:", "data:text/plain,x", true),
            ("https:", "https://any.example/", true),
            ("https:", "http://any.example/", false),
            ("cdn.example", "https://cdn.example/a.js", true),
            ("cdn.example", "http://cdn.example/a.js", false),
            ("cdn.example", "https://cdn.example:8443/a.js", false),
            ("cdn.example:*", "https://cdn.example:8443/a.js", true),
            ("http://cdn.example:80", "https://cdn.example/a.js", true),
            ("*.example", "https://a.b.example/", true),
            ("*.shop.example", "https://shop.example/", false),
            (
                "https://cdn.example/js/",
                "https://cdn.example/js/a/b.js",
                true,
            ),
            (
                "https://cdn.example/js",
                "https://cdn.example/js/a.js",
                false,
            ),
            (
                "https://cdn.example/js/a.js",
                "https://cdn.example/js/a.js?v=2",
                true,
            ),
            ("CDN.Example", "https://cdn.example/", true),
            ("https://[::1]:8000", "https://[::1]:8000/", true),
        ] {
            let policy = format!("img-src {source}");
            assert_eq!(loads(&policy, Kind::Image, url), fits, "{source} {url}");
        }
        // Where a redirect led, the path no longer counts.
        let c = csp("img-src https://cdn.example/a/");
        let u = Url::parse("https://cdn.example/b").unwrap();
        assert!(!c.allows(Kind::Image, &u, false, &Own::default()));
        assert!(c.allows(Kind::Image, &u, true, &Own::default()));
    }

    #[test]
    fn directives_fall_back_and_all_policies_agree() {
        let u = "https://other.example/x";
        assert!(!loads("default-src 'self'", Kind::Image, u));
        assert!(loads("default-src 'self'; img-src *", Kind::Image, u));
        assert!(!loads("default-src *; script-src 'self'", Kind::Worker, u));
        assert!(!loads("child-src 'self'", Kind::Frame, u));
        assert!(loads("default-src 'none'", Kind::FormAction, u));
        assert!(!loads("form-action 'self'", Kind::FormAction, u));
        assert!(loads("frame-ancestors 'none'", Kind::Image, u));
        // The first of two counts.
        assert!(loads("img-src *; img-src 'none'", Kind::Image, u));
        let own = Url::parse("https://shop.example/").unwrap();
        let both = ["img-src *".to_string(), "default-src 'self'".to_string()];
        let c = Csp::new(&both, &own).unwrap();
        assert!(!c.allows(Kind::Image, &Url::parse(u).unwrap(), false, &Own::default()));
        assert!(Csp::new(&[" ; ".into()], &own).is_none());
    }

    #[test]
    fn scripts_in_the_page() {
        let inline =
            |p: &str, nonce: &str, text: &str| csp(p).allows_inline(Kind::Script, nonce, text);
        assert!(!inline("script-src 'self'", "", "x"));
        assert!(inline("img-src 'self'", "", "x"));
        assert!(inline("script-src 'unsafe-inline'", "", "x"));
        assert!(inline("script-src 'nonce-aBc'", "aBc", "x"));
        assert!(!inline("script-src 'nonce-aBc'", "abc", "x"));
        assert!(!inline("script-src 'nonce-aBc' 'unsafe-inline'", "", "x"));
        // printf 'alert(1)' | openssl dgst -sha256 -binary | base64
        let hash = "'sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI='";
        assert!(inline(&format!("script-src {hash}"), "", "alert(1)"));
        assert!(!inline(&format!("script-src {hash}"), "", "alert(2)"));
        let attr = |p: &str| csp(p).allows_inline(Kind::ScriptAttribute, "", "alert(1)");
        assert!(!attr(&format!("script-src {hash}")));
        assert!(attr(&format!("script-src {hash} 'unsafe-hashes'")));
        assert!(csp("img-src *").allows_eval());
        assert!(!csp("script-src *").allows_eval());
        assert!(csp("script-src 'unsafe-eval'").allows_eval());
    }

    #[test]
    fn trust_is_handed_on() {
        let u = Url::parse("https://other.example/x.js").unwrap();
        let c = csp("script-src 'nonce-n' 'strict-dynamic' https:");
        let own = |nonce: &str, trusted| Own {
            nonce: nonce.into(),
            trusted,
            ..Own::default()
        };
        assert!(c.allows(Kind::Script, &u, false, &own("n", false)));
        assert!(c.allows(Kind::Script, &u, false, &own("", true)));
        assert!(!c.allows(Kind::Script, &u, false, &own("", false)));
        // Without it, a script brings only what is allowed anyway.
        let c = csp("script-src 'nonce-n'");
        assert!(!c.allows(Kind::Script, &u, false, &own("", true)));
        let x = Url::parse("chrome-extension://abc/x.js").unwrap();
        assert_eq!(x.scheme(), crate::extensions::SCHEME);
        assert!(c.allows(Kind::Script, &x, false, &Own::default()));
    }

    #[test]
    fn files_have_to_be_whole() {
        let good = "sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI=";
        assert!(is_whole(good, b"alert(1)"));
        assert!(!is_whole(good, b"alert(1) "));
        assert!(is_whole("", b"x"));
        assert!(is_whole("md5-abc nonsense", b"x"));
        assert!(is_whole(&format!("sha256-AAAA {good}"), b"alert(1)"));
        // The stronger kind decides.
        assert!(!is_whole(&format!("{good} sha512-AAAA"), b"alert(1)"));
    }
}
