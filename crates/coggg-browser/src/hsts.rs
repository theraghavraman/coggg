//! Sites that want to be reached only by `https` (3.9): what they say in
//! `Strict-Transport-Security` (RFC 6797) is kept in the profile, and from
//! then on nothing goes to them in the open, whatever a link says.

use std::collections::HashMap;
use url::{Host, Url};

/// At most this many sites are kept; those that end soonest go first.
const MOST: usize = 5000;
/// And for two years at most.
const LONGEST: u64 = 2 * 365 * 24 * 3600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    /// Until when, in seconds since 1970.
    until: u64,
    /// It counts for the names under it too.
    under: bool,
}

/// The sites, by name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hsts {
    sites: HashMap<String, Entry>,
}

fn name_of(url: &Url) -> Option<String> {
    match url.host()? {
        Host::Domain(d) => Some(d.trim_end_matches('.').to_ascii_lowercase()),
        // Addresses in numbers have no say.
        _ => None,
    }
}

impl Hsts {
    /// Take in what the answer from `url` said. True if anything changed
    /// that is worth keeping.
    pub fn learn(&mut self, url: &Url, header: &str, now: u64) -> bool {
        // Said in the open, anybody may have said it.
        let Some(name) = name_of(url).filter(|_| url.scheme() == "https") else {
            return false;
        };
        let (mut age, mut under) = (None, false);
        for part in header.split(';') {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            match k.trim().to_ascii_lowercase().as_str() {
                "max-age" if age.is_none() => {
                    let v = v.trim().trim_matches('"');
                    if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
                        return false;
                    }
                    age = Some(v.parse().unwrap_or(u64::MAX).min(LONGEST));
                }
                "includesubdomains" => under = true,
                _ => {}
            }
        }
        match age {
            None => false,
            Some(0) => self.sites.remove(&name).is_some(),
            Some(age) => {
                let e = Entry {
                    until: now.saturating_add(age),
                    under,
                };
                let old = self.sites.insert(name, e);
                if self.sites.len() > MOST {
                    let first = self.sites.iter().min_by_key(|s| s.1.until);
                    if let Some(n) = first.map(|s| s.0.clone()) {
                        self.sites.remove(&n);
                    }
                }
                // Every answer says it again: a day more or less is no news.
                old.is_none_or(|o| o.under != under || o.until.abs_diff(e.until) > 24 * 3600)
            }
        }
    }

    /// Whether `url` has to be reached by `https`.
    pub fn covers(&self, url: &Url, now: u64) -> bool {
        if self.sites.is_empty() || !matches!(url.scheme(), "http" | "ws") {
            return false;
        }
        let Some(name) = name_of(url) else {
            return false;
        };
        let mut part = name.as_str();
        loop {
            let e = self.sites.get(part).filter(|e| e.until > now);
            if e.is_some_and(|e| e.under || part == name) {
                return true;
            }
            match part.split_once('.') {
                Some((_, rest)) => part = rest,
                None => return false,
            }
        }
    }

    pub fn clear(&mut self) {
        self.sites.clear();
    }

    /// One site a line, for the profile; and back.
    pub fn to_text(&self, now: u64) -> String {
        let mut all: Vec<_> = self.sites.iter().filter(|s| s.1.until > now).collect();
        all.sort_by_key(|s| s.0);
        let line = |(n, e): (&String, &Entry)| format!("{n}\t{}\t{}\n", e.until, e.under as u8);
        all.into_iter().map(line).collect()
    }

    pub fn from_text(text: &str, now: u64) -> Hsts {
        let line = |l: &str| {
            let mut parts = l.split('\t');
            let name = parts.next().filter(|n| !n.is_empty())?.to_string();
            let until = parts.next()?.parse().ok()?;
            let under = parts.next()? == "1";
            (until > now).then_some((name, Entry { until, under }))
        };
        Hsts {
            sites: text.lines().filter_map(line).take(MOST).collect(),
        }
    }
}

/// The same address by `https` (or `wss`).
pub fn secured(url: &Url) -> Url {
    let mut u = url.clone();
    let to = if url.scheme() == "ws" { "wss" } else { "https" };
    let _ = u.set_scheme(to);
    u
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn sites_are_kept_as_long_as_they_say() {
        let mut h = Hsts::default();
        assert!(h.learn(&url("https://a.example/x"), "max-age=100", 1000));
        assert!(h.covers(&url("http://a.example/y"), 1050));
        assert!(h.covers(&url("ws://a.example/"), 1050));
        assert!(!h.covers(&url("https://a.example/"), 1050));
        assert!(!h.covers(&url("http://a.example/"), 1100));
        assert!(!h.covers(&url("http://b.a.example/"), 1050));
        let all = "includeSubDomains; Max-Age=\"100\"; preload";
        assert!(h.learn(&url("https://a.example/"), all, 1000));
        assert!(h.covers(&url("http://b.a.example/"), 1050));
        assert!(!h.covers(&url("http://aa.example/"), 1050));
        // The same again is nothing new; 0 ends it.
        assert!(!h.learn(&url("https://a.example/"), all, 1001));
        assert!(h.learn(&url("https://a.example/"), "max-age=0", 1001));
        assert!(!h.covers(&url("http://a.example/"), 1050));
    }

    #[test]
    fn what_doesnt_count() {
        let mut h = Hsts::default();
        assert!(!h.learn(&url("http://a.example/"), "max-age=100", 0));
        assert!(!h.learn(&url("https://192.0.2.1/"), "max-age=100", 0));
        assert!(!h.learn(&url("https://a.example/"), "includeSubDomains", 0));
        assert!(!h.learn(&url("https://a.example/"), "max-age=-1", 0));
        assert_eq!(h, Hsts::default());
    }

    #[test]
    fn it_goes_into_the_profile_and_back() {
        let mut h = Hsts::default();
        h.learn(&url("https://a.example/"), "max-age=100", 1000);
        h.learn(
            &url("https://b.example/"),
            "max-age=9; includeSubDomains",
            1000,
        );
        assert_eq!(Hsts::from_text(&h.to_text(1000), 1000), h);
        assert_eq!(h.to_text(1050), "a.example\t1100\t0\n");
        assert_eq!(Hsts::from_text("nonsense\na\tb\tc\n", 0), Hsts::default());
        assert_eq!(
            secured(&url("http://a.example:8080/x")).as_str(),
            "https://a.example:8080/x"
        );
        assert_eq!(
            secured(&url("http://a.example/")).as_str(),
            "https://a.example/"
        );
    }
}
