//! Cookies (RFC 6265): parsing `Set-Cookie`, choosing what to send in
//! `Cookie`, expiry, and a plain-text file format for the cookies that
//! outlive the session.
//!
//! Cognet blocks third-party cookies: a cookie is only stored or sent when
//! the request's site matches the site of the page that made it (see
//! [`same_site`]), using the Public Suffix List to tell sites apart. When
//! one site opens or posts to another, `SameSite` decides which cookies go
//! along (see [`SentBy`]).

use url::Url;

/// Most cookies kept for one domain, and in total.
pub const MAX_PER_DOMAIN: usize = 50;
pub const MAX_TOTAL: usize = 3000;
/// Longest name + value accepted, in bytes.
pub const MAX_COOKIE_BYTES: usize = 4096;

/// A cookie's `SameSite` attribute; without one it is `Lax`, as in Chrome
/// and Edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SameSite {
    /// Only when the site itself (or the user) asks.
    Strict,
    /// Also when another site links here, but not when it posts a form.
    #[default]
    Lax,
    /// Always (the cookie must then be `Secure`).
    None,
}

/// Who caused a request, for `SameSite`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SentBy {
    /// The site itself, or the user (address bar, bookmark, Reload).
    SameSite,
    /// Another site's link, script or GET form.
    OtherSite,
    /// Another site's POST form.
    OtherSitePost,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// Lower case, without a leading dot.
    pub domain: String,
    /// Sent only to exactly `domain` (no `Domain` attribute was given).
    pub host_only: bool,
    pub path: String,
    /// Unix seconds; `None` for a session cookie.
    pub expires: Option<u64>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: SameSite,
    /// Unix seconds when first stored (keeps the sending order stable).
    pub created: u64,
}

impl Cookie {
    fn expired(&self, now: u64) -> bool {
        self.expires.is_some_and(|e| e <= now)
    }

    fn goes_with(&self, by: SentBy) -> bool {
        match by {
            SentBy::SameSite => true,
            SentBy::OtherSite => self.same_site != SameSite::Strict,
            SentBy::OtherSitePost => self.same_site == SameSite::None,
        }
    }

    fn matches(&self, host: &str, path: &str, secure: bool, now: u64) -> bool {
        if self.expired(now) || (self.secure && !secure) {
            return false;
        }
        let domain_ok = if self.host_only {
            host == self.domain
        } else {
            domain_match(host, &self.domain)
        };
        domain_ok && path_match(path, &self.path)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CookieJar {
    cookies: Vec<Cookie>,
}

fn is_ip(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[')
}

/// True for a name that is only a public suffix (`com`, `co.uk`), where a
/// cookie must never be set.
pub fn is_public_suffix(domain: &str) -> bool {
    if is_ip(domain) {
        return false;
    }
    let d = domain.trim_end_matches('.').to_ascii_lowercase();
    !d.contains('.') || psl::suffix_str(&d) == Some(d.as_str())
}

/// The registrable domain ("site") of a host: `news.bbc.co.uk` → `bbc.co.uk`.
pub fn site_of(host: &str) -> String {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if is_ip(&host) || !host.contains('.') {
        return host;
    }
    // The Public Suffix List, so `a.github.io` and `b.github.io` (or two
    // `co.uk` companies) are different sites.
    match psl::domain_str(&host) {
        Some(d) => d.to_string(),
        None => host,
    }
}

/// Whether two URLs belong to the same site (for third-party blocking).
/// Non-network URLs (`file:`, `cognet:`) only match themselves.
pub fn same_site(a: &Url, b: &Url) -> bool {
    match (a.host_str(), b.host_str()) {
        (Some(x), Some(y)) => site_of(x) == site_of(y),
        _ => a.scheme() == b.scheme(),
    }
}

fn domain_match(host: &str, domain: &str) -> bool {
    host == domain
        || (host.ends_with(domain)
            && host[..host.len() - domain.len()].ends_with('.')
            && !is_ip(host))
}

fn path_match(req: &str, cookie: &str) -> bool {
    req == cookie
        || (req.starts_with(cookie)
            && (cookie.ends_with('/') || req[cookie.len()..].starts_with('/')))
}

fn default_path(url: &Url) -> String {
    let p = url.path();
    if !p.starts_with('/') {
        return "/".into();
    }
    match p.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => p[..i].to_string(),
    }
}

impl CookieJar {
    pub fn new() -> CookieJar {
        CookieJar::default()
    }

    pub fn len(&self) -> usize {
        self.cookies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cookies.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Cookie> {
        self.cookies.iter()
    }

    pub fn clear(&mut self) {
        self.cookies.clear();
    }

    /// Forget every cookie belonging to `site` (a registrable domain).
    pub fn clear_site(&mut self, site: &str) {
        self.cookies.retain(|c| site_of(&c.domain) != site);
    }

    pub fn remove_expired(&mut self, now: u64) {
        self.cookies.retain(|c| !c.expired(now));
    }

    /// Store one `Set-Cookie` header received from `url`. Returns why it
    /// was refused, if it was.
    pub fn store(&mut self, url: &Url, header: &str, now: u64) -> Result<(), String> {
        let host = match url.host_str() {
            Some(h) if matches!(url.scheme(), "http" | "https") => h.to_ascii_lowercase(),
            _ => return Err("cookies are only kept for http and https pages".into()),
        };
        let mut parts = header.split(';');
        let pair = parts.next().unwrap_or("").trim();
        let Some((name, value)) = pair.split_once('=') else {
            return Err("no name=value pair".into());
        };
        let (name, value) = (name.trim(), value.trim());
        if name.is_empty() {
            return Err("empty cookie name".into());
        }
        if name.len() + value.len() > MAX_COOKIE_BYTES {
            return Err("cookie larger than 4 KB".into());
        }
        let mut expires: Option<u64> = None;
        let mut max_age: Option<i64> = None;
        let mut domain_attr: Option<String> = None;
        let mut path_attr: Option<String> = None;
        let mut secure = false;
        let mut http_only = false;
        let mut samesite = SameSite::default();
        for attr in parts {
            let (k, v) = match attr.split_once('=') {
                Some((k, v)) => (k.trim(), v.trim()),
                None => (attr.trim(), ""),
            };
            match k.to_ascii_lowercase().as_str() {
                "expires" => {
                    if let Some(t) = parse_cookie_date(v) {
                        expires = Some(t);
                    }
                }
                "max-age" => {
                    if let Ok(n) = v.parse::<i64>() {
                        max_age = Some(n);
                    }
                }
                "domain" if !v.is_empty() => {
                    domain_attr = Some(v.trim_start_matches('.').to_ascii_lowercase())
                }
                "path" if v.starts_with('/') => path_attr = Some(v.to_string()),
                "secure" => secure = true,
                "httponly" => http_only = true,
                "samesite" => {
                    samesite = match v.to_ascii_lowercase().as_str() {
                        "strict" => SameSite::Strict,
                        "none" => SameSite::None,
                        _ => SameSite::Lax,
                    }
                }
                _ => {}
            }
        }
        let expires = match max_age {
            Some(n) if n <= 0 => Some(0),
            Some(n) => Some(now.saturating_add(n as u64)),
            None => expires,
        };
        let (domain, host_only) = match domain_attr {
            Some(d) if d == host => (d, false),
            Some(d) => {
                if is_public_suffix(&d) {
                    return Err(format!("Domain={d} is a public suffix"));
                }
                if !domain_match(&host, &d) {
                    return Err(format!("Domain={d} doesn't match the host {host}"));
                }
                (d, false)
            }
            None => (host.clone(), true),
        };
        let https = url.scheme() == "https";
        if secure && !https {
            return Err("a Secure cookie can only be set over https".into());
        }
        if samesite == SameSite::None && !secure {
            return Err("a SameSite=None cookie must be Secure".into());
        }
        if name.starts_with("__Secure-") && !secure {
            return Err("__Secure- cookies must be Secure".into());
        }
        let path = path_attr.unwrap_or_else(|| default_path(url));
        if name.starts_with("__Host-") && (!secure || !host_only || path != "/") {
            return Err("__Host- cookies must be Secure, host-only and use Path=/".into());
        }
        // A non-secure page may not overwrite a secure cookie.
        if !https
            && self.cookies.iter().any(|c| {
                c.name == name
                    && c.secure
                    && (domain_match(&domain, &c.domain) || domain_match(&c.domain, &domain))
            })
        {
            return Err("an http page can't replace a Secure cookie".into());
        }
        let existing = self
            .cookies
            .iter()
            .position(|c| c.name == name && c.domain == domain && c.path == path);
        let created = existing.map_or(now, |i| self.cookies[i].created);
        if let Some(i) = existing {
            self.cookies.remove(i);
        }
        let cookie = Cookie {
            name: name.to_string(),
            value: value.to_string(),
            domain,
            host_only,
            path,
            expires,
            secure,
            http_only,
            same_site: samesite,
            created,
        };
        if cookie.expired(now) {
            // An expiry in the past deletes the cookie.
            return Ok(());
        }
        self.cookies.push(cookie);
        self.enforce_limits();
        Ok(())
    }

    fn enforce_limits(&mut self) {
        let last = self.cookies.last().map(|c| c.domain.clone());
        if let Some(d) = last {
            while self.cookies.iter().filter(|c| c.domain == d).count() > MAX_PER_DOMAIN {
                let oldest = self
                    .cookies
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.domain == d)
                    .min_by_key(|(_, c)| c.created)
                    .map(|(i, _)| i);
                match oldest {
                    Some(i) => {
                        self.cookies.remove(i);
                    }
                    None => break,
                }
            }
        }
        while self.cookies.len() > MAX_TOTAL {
            let oldest = self
                .cookies
                .iter()
                .enumerate()
                .min_by_key(|(_, c)| c.created)
                .map(|(i, _)| i)
                .unwrap_or(0);
            self.cookies.remove(oldest);
        }
    }

    /// A page script set `document.cookie`. It may not create, replace or
    /// delete an `HttpOnly` cookie; the rest is as for `Set-Cookie`.
    pub fn store_from_script(&mut self, url: &Url, value: &str, now: u64) -> Result<(), String> {
        let sets_http_only = value
            .split(';')
            .skip(1)
            .any(|a| a.trim().eq_ignore_ascii_case("httponly"));
        if sets_http_only {
            return Err("scripts can't set HttpOnly cookies".into());
        }
        let mut next = self.clone();
        next.store(url, value, now)?;
        let kept = |c: &&Cookie| c.http_only;
        if self
            .cookies
            .iter()
            .filter(kept)
            .eq(next.cookies.iter().filter(kept))
        {
            *self = next;
            Ok(())
        } else {
            Err("scripts can't replace HttpOnly cookies".into())
        }
    }

    /// The `Cookie` header to send with a request to `url`, if any, when
    /// the site itself or the user makes the request.
    pub fn header_for(&self, url: &Url, now: u64) -> Option<String> {
        self.header_for_request(url, now, SentBy::SameSite)
    }

    /// The `Cookie` header to send with a request to `url`, if any.
    pub fn header_for_request(&self, url: &Url, now: u64, by: SentBy) -> Option<String> {
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let host = url.host_str()?.to_ascii_lowercase();
        let path = url.path();
        let secure = url.scheme() == "https";
        let mut sel: Vec<&Cookie> = self
            .cookies
            .iter()
            .filter(|c| c.matches(&host, path, secure, now) && c.goes_with(by))
            .collect();
        if sel.is_empty() {
            return None;
        }
        // Longer paths first, then older cookies first.
        sel.sort_by(|a, b| {
            b.path
                .len()
                .cmp(&a.path.len())
                .then(a.created.cmp(&b.created))
        });
        Some(
            sel.iter()
                .map(|c| format!("{}={}", c.name, c.value))
                .collect::<Vec<_>>()
                .join("; "),
        )
    }

    /// `document.cookie` for a page at `url`: like [`Self::header_for`] but
    /// without `HttpOnly` cookies, which scripts must never see.
    pub fn script_view(&self, url: &Url, now: u64) -> String {
        if !matches!(url.scheme(), "http" | "https") {
            return String::new();
        }
        let Some(host) = url.host_str().map(|h| h.to_ascii_lowercase()) else {
            return String::new();
        };
        let secure = url.scheme() == "https";
        let mut sel: Vec<&Cookie> = self
            .cookies
            .iter()
            .filter(|c| !c.http_only && c.matches(&host, url.path(), secure, now))
            .collect();
        sel.sort_by(|a, b| {
            b.path
                .len()
                .cmp(&a.path.len())
                .then(a.created.cmp(&b.created))
        });
        sel.iter()
            .map(|c| format!("{}={}", c.name, c.value))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// Persistent cookies (those with an expiry) as text, one per line.
    pub fn to_text(&self, now: u64) -> String {
        let mut out = String::from("# Cognet cookies v2\n");
        for c in self
            .cookies
            .iter()
            .filter(|c| c.expires.is_some() && !c.expired(now))
        {
            let fields = [
                c.domain.clone(),
                (c.host_only as u8).to_string(),
                c.path.clone(),
                c.expires.unwrap_or(0).to_string(),
                (c.secure as u8).to_string(),
                (c.http_only as u8).to_string(),
                c.created.to_string(),
                c.name.clone(),
                c.value.clone(),
                match c.same_site {
                    SameSite::Strict => "strict",
                    SameSite::Lax => "lax",
                    SameSite::None => "none",
                }
                .to_string(),
            ];
            out.push_str(&fields.map(|f| escape_field(&f)).join("\t"));
            out.push('\n');
        }
        out
    }

    /// Read cookies written by [`CookieJar::to_text`]; bad lines are skipped.
    /// Lines from before 2.2 have no `SameSite` field.
    pub fn from_text(text: &str, now: u64) -> CookieJar {
        let mut jar = CookieJar::new();
        for line in text.lines() {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }
            let f: Vec<String> = line.split('\t').map(unescape_field).collect();
            if !matches!(f.len(), 9 | 10) {
                continue;
            }
            let (Ok(expires), Ok(created)) = (f[3].parse::<u64>(), f[6].parse::<u64>()) else {
                continue;
            };
            let c = Cookie {
                domain: f[0].clone(),
                host_only: f[1] == "1",
                path: f[2].clone(),
                expires: Some(expires),
                secure: f[4] == "1",
                http_only: f[5] == "1",
                same_site: match f.get(9).map(String::as_str) {
                    Some("strict") => SameSite::Strict,
                    Some("none") => SameSite::None,
                    _ => SameSite::Lax,
                },
                created,
                name: f[7].clone(),
                value: f[8].clone(),
            };
            if !c.expired(now) && !c.name.is_empty() {
                jar.cookies.push(c);
            }
        }
        jar
    }
}

/// Tab-separated fields: escape the separator, newlines and backslashes.
pub(crate) fn escape_field(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

pub(crate) fn unescape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Days since 1970-01-01 for a civil date (proleptic Gregorian).
pub(crate) fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// (year, month, day) for days since 1970-01-01.
#[cfg(test)]
pub(crate) fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Parse a cookie date with the RFC 6265 §5.1.1 algorithm, which accepts
/// the many date formats servers actually send. Also used for HTTP dates.
pub fn parse_cookie_date(s: &str) -> Option<u64> {
    let mut time: Option<(u32, u32, u32)> = None;
    let mut day: Option<u32> = None;
    let mut month: Option<u32> = None;
    let mut year: Option<i64> = None;
    let is_delim = |c: char| {
        c == '\t'
            || (' '..='/').contains(&c)
            || (';'..='@').contains(&c)
            || ('['..='`').contains(&c)
            || ('{'..='~').contains(&c)
    };
    for tok in s.split(is_delim).filter(|t| !t.is_empty()) {
        if time.is_none() {
            let parts: Vec<&str> = tok.split(':').collect();
            if parts.len() == 3 {
                let nums: Vec<Option<u32>> = parts
                    .iter()
                    .map(|p| {
                        let digits: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
                        (!digits.is_empty() && digits.len() <= 2)
                            .then(|| digits.parse().ok())
                            .flatten()
                    })
                    .collect();
                if let [Some(h), Some(m), Some(sec)] = nums[..] {
                    time = Some((h, m, sec));
                    continue;
                }
            }
        }
        let digits: String = tok.chars().take_while(|c| c.is_ascii_digit()).collect();
        if day.is_none() && (1..=2).contains(&digits.len()) {
            if let Ok(d) = digits.parse() {
                day = Some(d);
                continue;
            }
        }
        if month.is_none() && tok.len() >= 3 {
            let m = match tok[..3].to_ascii_lowercase().as_str() {
                "jan" => Some(1),
                "feb" => Some(2),
                "mar" => Some(3),
                "apr" => Some(4),
                "may" => Some(5),
                "jun" => Some(6),
                "jul" => Some(7),
                "aug" => Some(8),
                "sep" => Some(9),
                "oct" => Some(10),
                "nov" => Some(11),
                "dec" => Some(12),
                _ => None,
            };
            if m.is_some() {
                month = m;
                continue;
            }
        }
        if year.is_none() && (2..=4).contains(&digits.len()) {
            if let Ok(y) = digits.parse::<i64>() {
                year = Some(y);
                continue;
            }
        }
    }
    let (h, mi, sec) = time?;
    let (d, mo, mut y) = (day?, month?, year?);
    if (70..=99).contains(&y) {
        y += 1900;
    } else if (0..=69).contains(&y) {
        y += 2000;
    }
    if !(1..=31).contains(&d) || y < 1601 || h > 23 || mi > 59 || sec > 59 {
        return None;
    }
    let days = days_from_civil(y, mo, d);
    let t = days * 86400 + (h * 3600 + mi * 60 + sec) as i64;
    (t >= 0).then_some(t as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn dates() {
        assert_eq!(
            parse_cookie_date("Wed, 21 Oct 2015 07:28:00 GMT"),
            Some(1445412480)
        );
        assert_eq!(
            parse_cookie_date("Wednesday, 21-Oct-15 07:28:00 GMT"),
            Some(1445412480)
        );
        assert_eq!(
            parse_cookie_date("Wed Oct 21 07:28:00 2015"),
            Some(1445412480)
        );
        assert_eq!(parse_cookie_date("garbage"), None);
        assert_eq!(
            civil_from_days(days_from_civil(2026, 12, 21)),
            (2026, 12, 21)
        );
    }

    #[test]
    fn host_only_and_domain_cookies() {
        let mut jar = CookieJar::new();
        jar.store(&u("https://www.example.com/a/b"), "sid=1", 100)
            .unwrap();
        jar.store(
            &u("https://www.example.com/"),
            "wide=2; Domain=.example.com; Path=/",
            100,
        )
        .unwrap();
        assert_eq!(
            jar.header_for(&u("https://www.example.com/a/c"), 100)
                .unwrap(),
            "sid=1; wide=2"
        );
        assert_eq!(
            jar.header_for(&u("https://api.example.com/"), 100).unwrap(),
            "wide=2"
        );
        assert!(
            jar.header_for(&u("https://www.example.com/other"), 100)
                .unwrap()
                == "wide=2"
        );
        assert!(jar
            .store(&u("https://www.example.com/"), "x=1; Domain=com", 100)
            .is_err());
        assert!(jar
            .store(&u("https://a.example.co.uk/"), "x=1; Domain=co.uk", 100)
            .is_err());
        assert!(jar
            .store(&u("https://www.example.com/"), "x=1; Domain=other.com", 100)
            .is_err());
    }

    #[test]
    fn expiry_secure_and_replacement() {
        let mut jar = CookieJar::new();
        let site = u("https://example.com/");
        jar.store(&site, "a=1; Max-Age=10", 100).unwrap();
        jar.store(&site, "b=1; Secure", 100).unwrap();
        assert_eq!(jar.header_for(&site, 105).unwrap(), "a=1; b=1");
        assert_eq!(jar.header_for(&site, 111).unwrap(), "b=1");
        assert!(jar.header_for(&u("http://example.com/"), 105).unwrap() == "a=1");
        jar.store(&site, "a=2", 120).unwrap();
        assert_eq!(jar.header_for(&site, 120).unwrap(), "b=1; a=2");
        jar.store(&site, "a=gone; Max-Age=0", 130).unwrap();
        assert_eq!(jar.header_for(&site, 130).unwrap(), "b=1");
        assert!(jar
            .store(&u("http://example.com/"), "s=1; Secure", 1)
            .is_err());
        assert!(jar
            .store(&u("https://example.com/"), "__Host-x=1; Secure; Path=/", 1)
            .is_ok());
        assert!(jar
            .store(
                &u("https://example.com/"),
                "__Host-y=1; Secure; Domain=example.com; Path=/",
                1
            )
            .is_err());
    }

    #[test]
    fn persistence_keeps_only_persistent_cookies() {
        let mut jar = CookieJar::new();
        let site = u("https://example.com/");
        jar.store(&site, "keep=a\tb; Max-Age=1000", 100).unwrap();
        jar.store(&site, "session=1", 100).unwrap();
        let text = jar.to_text(100);
        let back = CookieJar::from_text(&text, 200);
        assert_eq!(back.len(), 1);
        assert_eq!(back.header_for(&site, 200).unwrap(), "keep=a\tb");
        assert!(CookieJar::from_text(&text, 2000).is_empty());
    }

    #[test]
    fn sites() {
        assert_eq!(site_of("news.bbc.co.uk"), "bbc.co.uk");
        assert_eq!(site_of("www.example.com"), "example.com");
        assert_eq!(site_of("localhost"), "localhost");
        assert_eq!(site_of("127.0.0.1"), "127.0.0.1");
        assert!(same_site(
            &u("https://a.example.com/"),
            &u("http://b.example.com/x")
        ));
        assert!(!same_site(
            &u("https://example.com/"),
            &u("https://tracker.net/")
        ));
    }
}
