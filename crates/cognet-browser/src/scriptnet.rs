//! Network requests made by page scripts (`fetch`, `XMLHttpRequest`),
//! Cognet 2.0.
//!
//! They follow the rules browsers use so a page can't read what it
//! shouldn't:
//! - **Same origin or CORS.** A response from another origin is only given
//!   to the page when the server allows it with
//!   `Access-Control-Allow-Origin` (`*` or the page's origin). Requests a
//!   plain form couldn't send (other methods, JSON bodies, extra headers)
//!   ask first with a CORS preflight (2.2).
//! - **Cookies** go only with requests to the page's own origin, or to its
//!   own site when the page asks (`credentials: "include"`) and the server
//!   agrees; third-party cookies stay blocked, and `HttpOnly` cookies are
//!   never readable by script.
//! - **Private network.** A page on the public internet can't reach
//!   `localhost` or private addresses (routers, printers, local servers).
//! - Only `http:` and `https:` (and `data:`); at most 64 MB per response.
//!
//! A reply is handed over as it arrives ([`Fetcher::script_stream`]), so a
//! page can show an answer while the server is still writing it.

use crate::clients::{Said, Wanted};
use crate::cookies::same_site;
use crate::extensions::rules::{change, Question, Verdict};
use crate::extensions::SCHEME;
use crate::net::{Fetcher, NavError, USER_AGENT};
use crate::place::Place;
use std::io::Read;
use std::net::Ipv4Addr;
use url::Url;

pub const MAX_SCRIPT_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;

/// Longest wait for the next bytes of a reply.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(120);

/// A request from a page script.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptRequest {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    /// `credentials: "include"` or `withCredentials`.
    pub include_credentials: bool,
    pub how: How,
}

/// The finer points of a [`ScriptRequest`]; without a word on them it is what
/// `fetch(url)` asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct How {
    /// `no-cors`, `same-origin`, `navigate`; else `cors`.
    pub mode: String,
    /// `manual`; whoever asked sees to `error`.
    pub redirect: String,
    /// `omit`: no cookies, not even to the page's own site.
    pub credentials: String,
    pub cache: String,
    pub destination: String,
}

/// What the page gets back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptResponse {
    pub status: u16,
    pub status_text: String,
    pub url: String,
    pub content_type: String,
    pub body: Vec<u8>,
    /// Headers the page may read (CORS-safelisted ones for other origins).
    pub headers: Vec<(String, String)>,
    /// `basic`, `cors`, `default`, `error`; `opaque` and `opaqueredirect` are
    /// not for scripts to look into, only to be handed on.
    pub kind: String,
    pub redirected: bool,
}

/// `localhost`, loopback, private and link-local addresses, and names that
/// only exist on a local network.
pub fn is_private_host(u: &Url) -> bool {
    match u.host() {
        Some(url::Host::Domain(d)) => {
            // "localhost." is the same name.
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            d == "localhost"
                || [".localhost", ".local", ".lan", ".internal", ".home.arpa"]
                    .iter()
                    .any(|t| d.ends_with(t))
        }
        Some(url::Host::Ipv4(ip)) => private_v4(ip),
        Some(url::Host::Ipv6(ip)) => {
            let s = ip.segments();
            // An IPv4 address written as IPv6: ::ffff:a.b.c.d (mapped),
            // ::a.b.c.d (compatible) or 64:ff9b::a.b.c.d (NAT64).
            let holds_v4 = matches!(
                s[..6],
                [0, 0, 0, 0, 0, 0xffff] | [0, 0, 0, 0, 0, 0] | [0x64, 0xff9b, 0, 0, 0, 0]
            );
            let [.., a, b, c, d] = ip.octets();
            ip.is_loopback()
                || ip.is_unspecified()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || (holds_v4 && private_v4(Ipv4Addr::new(a, b, c, d)))
        }
        None => false,
    }
}

fn private_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    // 0.0.0.0/8 is this computer; 100.64.0.0/10 is shared by a provider's
    // customers and used by private networks such as Tailscale.
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || a == 0
        || (a == 100 && (64..128).contains(&b))
}

/// Request headers a page may not set.
fn forbidden_header(name: &str) -> bool {
    let k = name.to_ascii_lowercase();
    matches!(
        k.as_str(),
        "cookie"
            | "host"
            | "origin"
            | "referer"
            | "connection"
            | "content-length"
            | "transfer-encoding"
            | "user-agent"
            | "accept-encoding"
            | "access-control-request-method"
            | "access-control-request-headers"
    ) || k.starts_with("sec-")
        || k.starts_with("proxy-")
}

/// Headers a page may send to another origin without asking first.
fn safelisted_header(name: &str, value: &str) -> bool {
    match name.to_ascii_lowercase().as_str() {
        "accept" | "accept-language" | "content-language" => value.len() <= 128,
        "content-type" => matches!(
            value
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "text/plain" | "application/x-www-form-urlencoded" | "multipart/form-data"
        ),
        _ => false,
    }
}

/// Whether a comma-separated list names `want` (any case), or is `*` where
/// that counts.
fn lists(header: Option<&str>, want: &str, star: bool) -> bool {
    header.unwrap_or("").split(',').map(str::trim).any(|v| {
        v.eq_ignore_ascii_case(want)
            || (star && v == "*" && !want.eq_ignore_ascii_case("authorization"))
    })
}

/// Ask another origin whether it takes this request (a CORS preflight).
fn preflight(
    url: &Url,
    origin: &str,
    method: &str,
    headers: &[String],
    credentials: bool,
) -> Result<(), String> {
    let refused = |why: String| {
        Err(format!(
            "Blocked by CORS: {} {why}",
            url.host_str().unwrap_or("the server")
        ))
    };
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(30))
        .user_agent(USER_AGENT)
        .try_proxy_from_env(!is_private_host(url))
        .build();
    let mut r = agent
        .request("OPTIONS", url.as_str())
        .set("Origin", origin)
        .set("Access-Control-Request-Method", method);
    if !headers.is_empty() {
        r = r.set("Access-Control-Request-Headers", &headers.join(","));
    }
    let resp = match r.call() {
        Ok(resp) => resp,
        Err(ureq::Error::Status(code, _)) => {
            return refused(format!("answered {code} when asked for permission"))
        }
        Err(ureq::Error::Transport(t)) => return Err(format!("Network error: {t}")),
    };
    if !(200..300).contains(&resp.status()) {
        return refused("tried to redirect the permission check".into());
    }
    let allow = resp
        .header("access-control-allow-origin")
        .map(str::trim)
        .unwrap_or("");
    if allow != origin && (allow != "*" || credentials) {
        return refused(format!("doesn't take requests from {origin}"));
    }
    let methods = resp.header("access-control-allow-methods");
    if !matches!(method, "GET" | "HEAD" | "POST") && !lists(methods, method, !credentials) {
        return refused(format!("doesn't take {method} requests from other sites"));
    }
    for h in headers {
        if !lists(resp.header("access-control-allow-headers"), h, !credentials) {
            return refused(format!("doesn't take the \"{h}\" header from other sites"));
        }
    }
    Ok(())
}

/// A reply on its way to the page.
#[derive(Clone, Debug, PartialEq)]
pub enum ScriptPart {
    /// Everything but the body, which is empty here.
    Head(ScriptResponse),
    Body(Vec<u8>),
    End,
    /// The page sees a network error; nothing follows.
    Failed(String),
}

impl Fetcher {
    /// Run a page script's request on behalf of the page at `page`.
    pub fn script_request(
        &self,
        page: &Url,
        req: &ScriptRequest,
    ) -> Result<ScriptResponse, String> {
        let mut whole = None;
        let mut failed = None;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        self.script_stream(page, req, &mut |part| {
            match part {
                ScriptPart::Head(r) => whole = Some(r),
                ScriptPart::Body(b) => {
                    if let Some(r) = whole.as_mut() {
                        r.body.extend(b);
                    }
                }
                ScriptPart::End => {}
                ScriptPart::Failed(e) => failed = Some(e),
            }
            std::time::Instant::now() < until
        });
        match (failed, whole) {
            (None, Some(r)) => Ok(r),
            (e, _) => Err(e.unwrap_or_else(|| "Network error".into())),
        }
    }

    /// Run a page script's request and hand its reply over piece by piece,
    /// until `on` says that nobody waits for it any more.
    pub fn script_stream(
        &self,
        page: &Url,
        req: &ScriptRequest,
        on: &mut dyn FnMut(ScriptPart) -> bool,
    ) {
        if self.by_service_worker_stream(page, req, on) {
            return;
        }
        if let Some(link) = self.link() {
            let framed = self.frame().as_deref().map(Into::into);
            let ask = crate::broker::Ask::ScriptFetch {
                page: page.clone(),
                request: req.into(),
                framed,
            };
            let mut ended = false;
            link.stream(ask, &mut |a| {
                let part = a.script_part();
                ended = matches!(part, ScriptPart::End | ScriptPart::Failed(_));
                on(part) && !ended
            });
            if !ended {
                // The window went away in the middle.
            }
            return;
        }
        let (head, mut body) = match self.script_open(page, req) {
            Ok(v) => v,
            Err(e) => {
                on(ScriptPart::Failed(e));
                return;
            }
        };
        if !on(ScriptPart::Head(head)) {
            return;
        }
        let mut room = vec![0; 64 * 1024];
        let mut left = MAX_SCRIPT_RESPONSE_BYTES;
        loop {
            let last = match body.read(&mut room) {
                Ok(0) => ScriptPart::End,
                Ok(n) if n as u64 > left => ScriptPart::Failed(NavError::TooLarge.to_string()),
                Ok(n) => {
                    left -= n as u64;
                    if on(ScriptPart::Body(room[..n].to_vec())) {
                        continue;
                    }
                    return;
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => ScriptPart::Failed(format!("Network error: {e}")),
            };
            on(last);
            return;
        }
    }

    /// Whether the site's service worker answered.
    fn by_service_worker_stream(
        &self,
        page: &Url,
        req: &ScriptRequest,
        on: &mut dyn FnMut(ScriptPart) -> bool,
    ) -> bool {
        let Some((client, by)) = self.client().and_then(|c| Some((c, c.controller()?))) else {
            return false;
        };
        let Some(url) = page.join(req.url.trim()).ok() else {
            return false;
        };
        if !matches!(url.scheme(), "http" | "https") {
            return false;
        }
        let or = |s: &str, usual: &str| if s.is_empty() { usual } else { s }.to_string();
        let include = if req.include_credentials {
            "include"
        } else {
            "same-origin"
        };
        let wanted = Wanted {
            url: url.to_string(),
            method: req.method.trim().to_ascii_uppercase(),
            headers: req.headers.clone(),
            body: req.body.clone(),
            how: How {
                mode: or(&req.how.mode, "cors"),
                redirect: or(&req.how.redirect, "follow"),
                credentials: or(&req.how.credentials, include),
                cache: or(&req.how.cache, "default"),
                destination: req.how.destination.clone(),
            },
            client: client.id.clone(),
            ..Default::default()
        };
        by.answer(wanted, on) == Said::Something
    }

    fn judged_call(&self, page: &Url, url: &Url, method: &str) -> Verdict {
        self.extensions().judge(&Question {
            url,
            kind: "xmlhttprequest",
            method,
            by: Some(page),
        })
    }

    /// Send the request and read the head of the reply.
    fn script_open(
        &self,
        page: &Url,
        req: &ScriptRequest,
    ) -> Result<(ScriptResponse, Box<dyn Read + Send + Sync>), String> {
        let url = page
            .join(req.url.trim())
            .map_err(|_| format!("Invalid URL \"{}\"", req.url))?;
        let page = &self.asking(page);
        let method = req.method.trim().to_ascii_uppercase();
        if !matches!(
            method.as_str(),
            "GET" | "HEAD" | "POST" | "PUT" | "DELETE" | "PATCH" | "OPTIONS"
        ) {
            return Err(format!("Cognet doesn't send {method} requests"));
        }
        // The bundled demo can read its own files.
        if url.scheme() == "data"
            || (url.scheme() == "cognet" && page.scheme() == "cognet")
            || url.scheme() == SCHEME
        {
            let opts = crate::FetchOptions {
                first_party: Some(page.clone()),
                destination: "fetch",
                ..Default::default()
            };
            let f = self
                .fetch_bytes_with(&url, MAX_SCRIPT_RESPONSE_BYTES, &opts)
                .map_err(|e| e.to_string())?;
            let head = ScriptResponse {
                status: 200,
                status_text: "OK".into(),
                url: url.to_string(),
                content_type: f.content_type,
                kind: "basic".into(),
                ..Default::default()
            };
            return Ok((head, Box::new(std::io::Cursor::new(f.bytes))));
        }
        if !matches!(url.scheme(), "http" | "https") {
            return Err(format!(
                "Page scripts can't request \"{}:\" addresses",
                url.scheme()
            ));
        }
        if page.scheme() == "https" && url.scheme() == "http" && !is_private_host(&url) {
            return Err(
                "Blocked: an https page can't request an http address (mixed content)".into(),
            );
        }
        if is_private_host(&url) && !is_private_host(page) && page.scheme() != SCHEME {
            return Err(
                "Blocked: a page on the internet can't reach addresses on your own network".into(),
            );
        }
        // Extensions reach the sites they were given as if these were theirs.
        let extension = (page.scheme() == SCHEME)
            .then(|| self.extensions().get(page.host_str()?))
            .flatten();
        let ours =
            |u: &Url| u.site() == page.site() || extension.as_ref().is_some_and(|e| e.may_use(u));
        let same_origin = ours(&url);
        let (no_cors, own_only) = match req.how.mode.as_str() {
            "no-cors" | "navigate" => (true, false),
            m => (false, m == "same-origin"),
        };
        if own_only && !same_origin {
            return Err("Blocked: the page asked only for files of its own site".into());
        }
        if no_cors && !matches!(method.as_str(), "GET" | "HEAD" | "POST") {
            return Err(format!(
                "Blocked: {method} needs the other site's permission"
            ));
        }
        // Headers the page may set, and those a plain form couldn't send.
        let mut sent_headers: Vec<(String, String)> = req
            .headers
            .iter()
            .filter(|(k, _)| !forbidden_header(k))
            .filter(|(k, v)| !no_cors || same_origin || safelisted_header(k, v))
            .cloned()
            .collect();
        let unsafe_headers: Vec<String> = sent_headers
            .iter()
            .filter(|(k, v)| !safelisted_header(k, v))
            .map(|(k, _)| k.to_ascii_lowercase())
            .collect();
        let needs_preflight = !no_cors
            && (!matches!(method.as_str(), "GET" | "HEAD" | "POST") || !unsafe_headers.is_empty());
        let page_origin = page.site_text();
        if !same_origin && needs_preflight {
            preflight(
                &url,
                &page_origin,
                &method,
                &unsafe_headers,
                req.include_credentials,
            )?;
        }
        let page_private = is_private_host(page) || page.scheme() == SCHEME;
        let mut current = url.clone();
        let mut method = method;
        let mut body = req.body.clone();
        let mut hops = 0;
        let mut verdict;
        let resp = loop {
            verdict = self.judged_call(page, &current, &method);
            if verdict.block {
                return Err("Blocked by an extension".into());
            }
            if let Some(to) = verdict.go.take() {
                hops += 1;
                if hops > 10 {
                    return Err("Too many redirects".into());
                }
                if to.scheme() == SCHEME {
                    let f = self.extensions().file(&to, None);
                    let (kind, body) = f.ok_or("The extension has no such file")?;
                    let head = ScriptResponse {
                        status: 200,
                        status_text: "OK".into(),
                        url: to.to_string(),
                        content_type: kind.into(),
                        kind: "basic".into(),
                        redirected: true,
                        ..Default::default()
                    };
                    return Ok((head, Box::new(std::io::Cursor::new(body))));
                }
                current = to;
                continue;
            }
            let mut headers = sent_headers.clone();
            change(&mut headers, &verdict.headers[0]);
            let agent = ureq::AgentBuilder::new()
                .redirects(0)
                .timeout_connect(std::time::Duration::from_secs(10))
                .timeout_read(PATIENCE)
                .timeout_write(PATIENCE)
                .user_agent(USER_AGENT)
                .try_proxy_from_env(!is_private_host(&current))
                .build();
            let mut r = agent.request(&method, current.as_str());
            for (k, v) in &headers {
                r = r.set(k, v);
            }
            let to_own_origin = ours(&current);
            let extension = page.scheme() == SCHEME;
            let send_cookies = req.how.credentials != "omit"
                && self.cookies_with(&current)
                && (to_own_origin && (!extension || req.include_credentials)
                    || (req.include_credentials && same_site(page, &current)));
            if !to_own_origin || !matches!(method.as_str(), "GET" | "HEAD") {
                r = r.set("Origin", &page_origin);
            }
            let now = crate::profile::now();
            if send_cookies {
                if let Some(h) = self.cookies().header_for(&current, now) {
                    r = r.set("Cookie", &h);
                }
            }
            let sent = match &body {
                Some(b) if method != "GET" && method != "HEAD" => r.send_bytes(b),
                _ => r.call(),
            };
            let resp = match sent {
                Ok(resp) => resp,
                Err(ureq::Error::Status(_, resp)) => resp,
                Err(ureq::Error::Transport(t)) => return Err(format!("Network error: {t}")),
            };
            if send_cookies {
                let set: Vec<String> = resp
                    .all("set-cookie")
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
                if !set.is_empty() {
                    {
                        let mut jar = self.cookies();
                        for sc in &set {
                            let _ = jar.store(&current, sc, now);
                        }
                    }
                    self.save_cookies();
                }
            }
            let st = resp.status();
            if (300..400).contains(&st) && st != 304 {
                if let Some(loc) = resp.header("location") {
                    if req.how.redirect == "manual" {
                        let head = ScriptResponse {
                            status: st,
                            url: current.to_string(),
                            headers: vec![("location".into(), loc.to_string())],
                            kind: "opaqueredirect".into(),
                            ..Default::default()
                        };
                        return Ok((head, Box::new(std::io::empty())));
                    }
                    hops += 1;
                    if hops > 10 {
                        return Err("Too many redirects".into());
                    }
                    let next = current
                        .join(loc.trim())
                        .map_err(|_| "The server sent a broken redirect".to_string())?;
                    if !matches!(next.scheme(), "http" | "https") {
                        return Err("Blocked: a redirect to a non-web address".into());
                    }
                    if own_only && !ours(&next) {
                        return Err("Blocked: a redirect to another site".into());
                    }
                    // Each hop is checked: no redirect into your own network.
                    if is_private_host(&next) && !page_private {
                        return Err("Blocked: a redirect into your own network".into());
                    }
                    if page.scheme() == "https"
                        && next.scheme() == "http"
                        && !is_private_host(&next)
                    {
                        return Err("Blocked: a redirect from https to http".into());
                    }
                    if next.site() != current.site() {
                        if needs_preflight && !ours(&next) {
                            return Err(
                                "Blocked: this request can't be redirected to another site".into(),
                            );
                        }
                        // A password or token for one site is not for the next.
                        sent_headers.retain(|(k, _)| !k.eq_ignore_ascii_case("authorization"));
                    }
                    if matches!(st, 301..=303) {
                        method = "GET".into();
                        body = None;
                    }
                    current = next;
                    continue;
                }
            }
            break resp;
        };
        let final_url = current;
        let status = resp.status();
        let status_text = resp.status_text().to_string();
        let same_origin = ours(&final_url);
        let opaque = no_cors && !same_origin;
        if !same_origin && !opaque {
            let allow = resp
                .header("access-control-allow-origin")
                .map(str::trim)
                .unwrap_or("");
            let with_credentials = req.include_credentials && same_site(page, &final_url);
            let agreed = resp
                .header("access-control-allow-credentials")
                .is_some_and(|v| v.trim() == "true");
            let allowed = if with_credentials {
                allow == page_origin && agreed
            } else {
                allow == "*" || allow == page_origin
            };
            if !allowed {
                return Err(format!(
                    "Blocked by CORS: {} didn't allow {} to read the response",
                    final_url.host_str().unwrap_or(""),
                    page_origin
                ));
            }
        }
        let content_type = resp.header("content-type").unwrap_or("").to_string();
        let names = resp.headers_names();
        let safelisted = |n: &str| {
            matches!(
                n,
                "cache-control"
                    | "content-language"
                    | "content-length"
                    | "content-type"
                    | "expires"
                    | "last-modified"
                    | "pragma"
            )
        };
        let headers: Vec<(String, String)> = names
            .iter()
            .filter(|n| same_origin || opaque || safelisted(n))
            .filter(|n| n.as_str() != "set-cookie")
            .filter_map(|n| resp.header(n).map(|v| (n.clone(), v.to_string())))
            .collect();
        let mut headers = headers;
        change(&mut headers, &verdict.headers[1]);
        let kind = match (opaque, same_origin) {
            (true, _) => "opaque",
            (_, true) => "basic",
            _ => "cors",
        };
        let head = ScriptResponse {
            status,
            status_text,
            redirected: hops > 0,
            url: final_url.to_string(),
            content_type,
            body: Vec::new(),
            headers,
            kind: kind.into(),
        };
        Ok((head, resp.into_reader()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_hosts() {
        for u in [
            "http://localhost:3000/",
            "http://127.0.0.1/",
            "http://192.168.1.1/",
            "http://10.0.0.5/",
            "http://[::1]/",
            "http://printer.local/",
            // Other ways to write the same places.
            "http://localhost./",
            "http://LOCALHOST/",
            "http://app.localhost./",
            "http://127.1/",
            "http://2130706433/",
            "http://0x7f.0.0.1/",
            "http://0.0.0.0/",
            "http://0.1.2.3/",
            "http://169.254.169.254/",
            "http://100.100.1.1/",
            "http://[::]/",
            "http://[::ffff:127.0.0.1]/",
            "http://[::ffff:169.254.169.254]/",
            "http://[::ffff:0.0.0.0]/",
            "http://[::127.0.0.1]/",
            "http://[64:ff9b::192.168.1.1]/",
            "http://[fe80::1]/",
            "http://[fd00::1]/",
            "http://nas.lan/",
            "http://metadata.google.internal/",
        ] {
            assert!(is_private_host(&Url::parse(u).unwrap()), "{u}");
        }
        for u in [
            "https://example.com/",
            "http://8.8.8.8/",
            "http://100.128.0.1/",
            "http://[2606:4700::1111]/",
            "http://[::ffff:8.8.8.8]/",
            "https://localhost.example.com/",
            "https://international/",
        ] {
            assert!(!is_private_host(&Url::parse(u).unwrap()), "{u}");
        }
    }

    #[test]
    fn public_pages_cant_reach_the_local_network() {
        let f = Fetcher::new();
        let page = Url::parse("https://example.com/").unwrap();
        let req = ScriptRequest {
            url: "http://127.0.0.1:9/".into(),
            method: "GET".into(),
            headers: vec![],
            body: None,
            include_credentials: false,
            how: Default::default(),
        };
        let e = f.script_request(&page, &req).unwrap_err();
        assert!(e.contains("your own network") || e.contains("mixed"), "{e}");
    }
}
