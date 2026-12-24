//! Which addresses an extension means: `*://*.example.org/*`.

use url::Url;

#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    /// `None` for http and https.
    scheme: Option<String>,
    /// All sites it could be, not only one's.
    all: bool,
    host: String,
    /// Sites under it too.
    below: bool,
    path: String,
}

/// `*` for any text, and with `one` also `?` for any letter.
pub fn glob(p: &[u8], t: &[u8], one: bool) -> bool {
    let (mut i, mut j, mut back) = (0, 0, None);
    while j < t.len() {
        if i < p.len() && p[i] == b'*' {
            back = Some((i, j));
            i += 1;
        } else if i < p.len() && (p[i] == t[j] || one && p[i] == b'?') {
            i += 1;
            j += 1;
        } else if let Some((a, b)) = back {
            back = Some((a, b + 1));
            (i, j) = (a + 1, b + 1);
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == b'*')
}

impl Pattern {
    pub fn parse(p: &str) -> Result<Pattern, String> {
        if p == "<all_urls>" {
            return Ok(Pattern {
                scheme: Some("*".into()),
                all: true,
                host: String::new(),
                below: true,
                path: "/*".into(),
            });
        }
        let wrong = || format!("\"{p}\" is not a pattern for addresses");
        let (scheme, rest) = p.split_once("://").ok_or_else(wrong)?;
        let known = [
            "*",
            "http",
            "https",
            "file",
            "ftp",
            "chrome-extension",
            "ws",
            "wss",
        ];
        if !known.contains(&scheme) {
            return Err(wrong());
        }
        let slash = rest.find('/').ok_or_else(wrong)?;
        let (host, path) = rest.split_at(slash);
        // A port isn't looked at.
        let host = host.rsplit_once(':').map_or(host, |(h, _)| h);
        let (below, host) = match host {
            "*" => (true, ""),
            h => match h.strip_prefix("*.") {
                Some(h) => (true, h),
                None => (false, h),
            },
        };
        if host.contains('*') || host.is_empty() && !below && scheme != "file" {
            return Err(wrong());
        }
        Ok(Pattern {
            scheme: (scheme != "*").then(|| scheme.to_string()),
            all: host.is_empty() && below,
            host: host.to_ascii_lowercase(),
            below,
            path: path.to_string(),
        })
    }

    /// Whether all sites the other one means are among this one's.
    pub fn covers(&self, other: &Pattern) -> bool {
        let web = |s: &Option<String>| matches!(s.as_deref(), None | Some("http" | "https"));
        let scheme = match self.scheme.as_deref() {
            None => web(&other.scheme),
            Some("*") => {
                web(&other.scheme) || matches!(other.scheme.as_deref(), Some("*" | "file" | "ftp"))
            }
            Some(s) => other.scheme.as_deref() == Some(s),
        };
        let host =
            self.all || !other.all && self.host_fits(&other.host) && (self.below || !other.below);
        scheme && host
    }

    pub fn is_for_all(&self) -> bool {
        self.all
    }

    fn host_fits(&self, h: &str) -> bool {
        if self.all {
            return true;
        }
        let end = h.strip_suffix(&*self.host);
        end.is_some_and(|e| e.is_empty() || self.below && e.ends_with('.'))
    }

    /// Whether it is about the site, whatever the page.
    pub fn is_of(&self, u: &Url) -> bool {
        let s = u.scheme();
        let scheme = match self.scheme.as_deref() {
            None => matches!(s, "http" | "https" | "ws" | "wss"),
            Some("*") => matches!(s, "http" | "https" | "ws" | "wss" | "file" | "ftp"),
            Some(x) => x == s,
        };
        scheme && self.host_fits(u.host_str().unwrap_or_default())
    }

    pub fn fits(&self, u: &Url) -> bool {
        if !self.is_of(u) {
            return false;
        }
        let mut t = u.path().to_string();
        if let Some(q) = u.query() {
            t.push('?');
            t.push_str(q);
        }
        glob(self.path.as_bytes(), t.as_bytes(), false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_are_for_what_they_say() {
        let fits = |p: &str, u: &str| Pattern::parse(p).unwrap().fits(&Url::parse(u).unwrap());
        assert!(fits("*://*.example.org/*", "https://a.b.example.org/x?y"));
        assert!(fits("*://*.example.org/*", "http://example.org/"));
        assert!(!fits("*://*.example.org/*", "http://badexample.org/"));
        assert!(!fits("https://example.org/a*", "https://example.org/b"));
        assert!(fits("https://example.org/a*c", "https://example.org/abbc"));
        assert!(!fits("http://*/*", "https://example.org/"));
        assert!(fits("<all_urls>", "file:///tmp/x"));
        assert!(!fits("<all_urls>", "cognet://settings/"));
        assert!(fits("http://localhost:3000/*", "http://localhost:8080/"));
        assert!(fits("file:///*", "file:///a/b"));
        for bad in [
            "",
            "example.org",
            "http://",
            "http://a.*.b/",
            "gopher://x/*",
            "http://x",
        ] {
            assert!(Pattern::parse(bad).is_err(), "{bad}");
        }
    }
}
