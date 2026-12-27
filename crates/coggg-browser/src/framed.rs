//! Pages inside other pages (3.2): what a frame may and may not do because
//! of the pages around it. Its cookies stay out when another site is around
//! it, what it keeps is apart from what the site keeps in a tab of its own,
//! and a site can say that nobody may show its pages in a frame.

use crate::cookies::{same_site, site_of};
use crate::net::Fetcher;
use crate::place::Place;
use crate::referrer::Policy;
use std::sync::Arc;
use url::Url;

/// Where a page in a frame is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Framed {
    /// The pages it is in, from the one that has the frame to the one in the
    /// tab.
    pub around: Vec<Url>,
    /// Its scripts run.
    pub scripts: bool,
    /// It counts as a site of its own, whatever its address is (`sandbox`
    /// without `allow-same-origin`).
    pub alone: bool,
}

impl Framed {
    /// Whether all pages around are of the same site as `url`.
    fn at_home(&self, url: &Url) -> bool {
        !self.alone && self.around.iter().all(|a| same_site(a, url))
    }
}

/// A response's say in who may show it in a frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrameRules {
    /// `X-Frame-Options`
    pub options: Vec<String>,
    /// The `frame-ancestors` of each `Content-Security-Policy`.
    pub ancestors: Vec<String>,
    /// `Referrer-Policy`: what servers may know of the page.
    pub policy: Option<Policy>,
    /// Each `Content-Security-Policy`, whole; see [`crate::csp`].
    pub csp: Vec<String>,
}

impl FrameRules {
    pub fn with_policy(mut self, policy: Option<Policy>) -> FrameRules {
        self.policy = policy;
        self
    }

    pub fn from_headers<'a>(
        options: impl IntoIterator<Item = &'a str>,
        policies: impl IntoIterator<Item = &'a str>,
    ) -> FrameRules {
        let list = |t: &str| {
            t.split(',')
                .map(|v| v.trim().to_string())
                .collect::<Vec<_>>()
        };
        let options = options.into_iter().flat_map(list);
        let mut ancestors = Vec::new();
        let csp: Vec<String> = policies.into_iter().flat_map(list).collect();
        for policy in &csp {
            let of = policy.split(';').find_map(|d| {
                let (name, rest) = d
                    .trim()
                    .split_once(char::is_whitespace)
                    .unwrap_or((d.trim(), ""));
                // Nobody named: nobody may.
                let rest = Some(rest.trim()).filter(|r| !r.is_empty());
                name.eq_ignore_ascii_case("frame-ancestors")
                    .then(|| rest.unwrap_or("'none'").to_string())
            });
            ancestors.extend(of);
        }
        FrameRules {
            options: options.map(|o| o.to_ascii_lowercase()).collect(),
            ancestors,
            policy: None,
            csp: csp.into_iter().filter(|p| !p.is_empty()).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.options.is_empty()
            && self.ancestors.is_empty()
            && self.policy.is_none()
            && self.csp.is_empty()
    }

    /// One line, for the cache; and back.
    pub fn to_line(&self) -> String {
        let one = |v: &[String]| v.join(", ").replace(['\n', '\r', '|'], " ");
        let policy = self.policy.map_or("", Policy::name);
        format!(
            "{} | {} | {policy} | {}",
            one(&self.options),
            one(&self.ancestors),
            one(&self.csp)
        )
    }

    pub fn from_line(line: &str) -> FrameRules {
        let (o, a) = line.split_once('|').unwrap_or((line, ""));
        let (a, p) = a.split_once('|').unwrap_or((a, ""));
        let (p, c) = p.split_once('|').unwrap_or((p, ""));
        let list = |t: &str| {
            let parts = t.split(',').map(|v| v.trim().to_string());
            parts.filter(|v| !v.is_empty()).collect::<Vec<_>>()
        };
        FrameRules {
            options: list(o),
            ancestors: list(a),
            policy: Policy::named(p.trim()),
            csp: list(c),
        }
    }

    /// Whether the page at `url` may be shown inside the pages `around`.
    pub fn allow(&self, url: &Url, around: &[Url]) -> bool {
        if !self.ancestors.is_empty() {
            // The newer way to say it replaces the older one.
            let fits = |a: &Url, rule: &str| {
                rule.split_ascii_whitespace()
                    .any(|source| source_fits(source, a, url))
            };
            return (self.ancestors.iter()).all(|rule| around.iter().all(|a| fits(a, rule)));
        }
        let mut wishes = self.options.clone();
        wishes.sort();
        wishes.dedup();
        match wishes.as_slice() {
            [] => true,
            [one] if one == "deny" => false,
            [one] if one == "sameorigin" => around.iter().all(|a| a.site() == url.site()),
            // Two different wishes, one of them to refuse: refused.
            many if many.len() > 1 => !many
                .iter()
                .any(|w| matches!(w.as_str(), "deny" | "sameorigin" | "allowall")),
            _ => true,
        }
    }
}

/// Whether the page at `a` is one of those that `source` stands for, in a
/// policy of the page at `own`.
fn source_fits(source: &str, a: &Url, own: &Url) -> bool {
    let lower = source.to_ascii_lowercase();
    let port = |u: &Url| u.port_or_known_default();
    match lower.as_str() {
        "'none'" => return false,
        "'self'" => {
            return a.site() == own.site()
                || (own.scheme() == "http"
                    && a.scheme() == "https"
                    && a.host_str() == own.host_str())
        }
        "*" => {
            return matches!(a.scheme(), "http" | "https" | "ws" | "wss")
                || a.scheme() == own.scheme()
        }
        _ => {}
    }
    if let Some(s) = lower.strip_suffix(':') {
        return a.scheme() == s || (s == "http" && a.scheme() == "https");
    }
    let (scheme, rest) = match lower.split_once("://") {
        Some((s, r)) => (Some(s), r),
        None => (None, lower.as_str()),
    };
    let rest = rest.split('/').next().unwrap_or("");
    let (host, wants_port) = match rest.rsplit_once(':') {
        Some((h, p)) if p == "*" || p.chars().all(|c| c.is_ascii_digit()) => (h, Some(p)),
        _ => (rest, None),
    };
    let scheme = scheme.unwrap_or(own.scheme());
    if !(a.scheme() == scheme || (scheme == "http" && a.scheme() == "https")) {
        return false;
    }
    let Some(there) = a.host_str() else {
        return false;
    };
    let host_fits = match host.strip_prefix("*.") {
        Some(h) => there
            .strip_suffix(h)
            .is_some_and(|front| front.ends_with('.') && front.len() > 1),
        None => host == "*" || host == there,
    };
    let port_fits = match wants_port {
        Some("*") => true,
        Some(p) => p.parse().ok() == port(a),
        None => matches!(
            (a.scheme(), port(a)),
            ("http", Some(80)) | ("https", Some(443))
        ),
    };
    host_fits && port_fits
}

impl Fetcher {
    /// The same for a page in a frame (or in a tab, with `None`).
    pub fn framed(&self, framed: Option<Arc<Framed>>) -> Fetcher {
        let mut f = self.clone();
        f.framed = framed;
        f
    }

    /// Whether cookies go to and come from `url` as far as the pages around
    /// have a say.
    pub(crate) fn cookies_with(&self, url: &Url) -> bool {
        self.framed.as_ref().is_none_or(|f| f.at_home(url))
    }

    /// What a page's own data is kept under: its site; inside pages of
    /// others, for these alone. Nothing if it has no site.
    pub fn site_key(&self, url: &Url) -> Option<String> {
        let origin = url.site();
        let own = match url.scheme() {
            // Every file is a site of its own.
            "file" => format!("file:{}", url.path()),
            _ if origin.is_tuple() => url.site_text(),
            _ => return None,
        };
        match &self.framed {
            Some(f) if f.alone => None,
            Some(f) if !f.at_home(url) => {
                let top = f.around.last().and_then(|u| u.host_str());
                Some(format!("{own} in {}", site_of(top.unwrap_or(""))))
            }
            _ => Some(own),
        }
    }

    /// Whose requests a page's scripts make: a page that counts as a site of
    /// its own has no address to speak of.
    pub fn asking(&self, page: &Url) -> Url {
        match &self.framed {
            Some(f) if f.alone => Url::parse("data:,").unwrap_or_else(|_| page.clone()),
            _ => page.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn rules(xfo: &[&str], csp: &[&str]) -> FrameRules {
        FrameRules::from_headers(xfo.iter().copied(), csp.iter().copied())
    }

    #[test]
    fn who_may_show_a_page() {
        let own = u("https://shop.example/pay");
        let same = [u("https://shop.example/")];
        let other = [u("https://evil.example/")];
        let both = [same[0].clone(), other[0].clone()];
        assert!(rules(&[], &[]).allow(&own, &other));
        assert!(!rules(&["DENY"], &[]).allow(&own, &same));
        assert!(rules(&["SAMEORIGIN"], &[]).allow(&own, &same));
        assert!(!rules(&["SAMEORIGIN"], &[]).allow(&own, &other));
        assert!(!rules(&["SAMEORIGIN"], &[]).allow(&own, &both));
        assert!(!rules(&["SAMEORIGIN, DENY"], &[]).allow(&own, &same));
        assert!(rules(&["ALLOW-FROM https://x.example"], &[]).allow(&own, &other));
        let csp = |p: &str, a: &[Url]| rules(&["DENY"], &[p]).allow(&own, a);
        assert!(!csp("default-src 'self'", &same), "no word on frames");
        assert!(csp("default-src 'self'; frame-ancestors 'self'", &same));
        assert!(!csp("frame-ancestors 'self'", &other));
        assert!(!csp("frame-ancestors 'none'", &same));
        assert!(!csp("frame-ancestors", &same));
        assert!(csp("frame-ancestors https://evil.example", &other));
        assert!(csp("frame-ancestors evil.example:443 a.b", &other));
        assert!(!csp("frame-ancestors evil.example:444", &other));
        assert!(!csp("frame-ancestors *.evil.example", &other));
        assert!(csp("frame-ancestors *.example", &other));
        assert!(csp("frame-ancestors https:", &both));
        assert!(csp("frame-ancestors *", &both));
        assert!(!csp("frame-ancestors *, frame-ancestors 'self'", &other));
    }

    #[test]
    fn rules_survive_the_cache() {
        for r in [
            rules(
                &["SAMEORIGIN, DENY"],
                &["frame-ancestors 'self' https://a.b"],
            ),
            rules(&[], &["frame-ancestors 'none'"]),
            rules(&["deny"], &[]),
        ] {
            assert_eq!(FrameRules::from_line(&r.to_line()), r);
        }
    }

    #[test]
    fn what_a_frame_keeps_is_apart() {
        let f = Fetcher::new();
        let page = u("https://a.example/x");
        let key = |around: &[&str], alone| {
            let framed = Framed {
                around: around.iter().map(|a| u(a)).collect(),
                scripts: true,
                alone,
            };
            let f = f.framed(Some(Arc::new(framed)));
            (f.site_key(&page), f.cookies_with(&page))
        };
        let own = f.site_key(&page);
        assert_eq!(own.as_deref(), Some("https://a.example"));
        assert_eq!(key(&["https://a.example/"], false), (own.clone(), true));
        assert_eq!(
            key(&["https://www.b.test/"], false),
            (Some("https://a.example in b.test".into()), false)
        );
        // The same site again further in, but others around.
        assert!(!key(&["https://a.example/", "https://b.test/"], false).1);
        assert_eq!(key(&["https://a.example/"], true), (None, false));
    }
}
