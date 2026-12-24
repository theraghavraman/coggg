//! HTTP cache: keeps successful `GET` responses in memory and, with a
//! profile, on disk, following `Cache-Control`, `Expires`, `Pragma` and
//! the `ETag` / `Last-Modified` validators.
//!
//! A fresh entry is used without touching the network. A stale entry with
//! a validator is revalidated with `If-None-Match` / `If-Modified-Since`;
//! a `304 Not Modified` answer reuses the stored body. Responses marked
//! `no-store`, responses that set cookies and responses that vary on
//! anything but `Accept-Encoding` are never stored.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

/// Largest single response kept.
pub const MAX_ENTRY_BYTES: usize = 8 * 1024 * 1024;
/// Memory budget for cached bodies.
pub const MAX_MEMORY_BYTES: usize = 64 * 1024 * 1024;
/// Disk budget for the profile's cache folder.
pub const MAX_DISK_BYTES: u64 = 256 * 1024 * 1024;
/// Freshness given to a response that only has `Last-Modified`: a tenth
/// of its age, at most a day (the usual browser heuristic).
pub const MAX_HEURISTIC_SECS: u64 = 86_400;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedResponse {
    pub url: String,
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    /// Unix seconds when stored or last revalidated.
    pub stored: u64,
    /// Unix seconds until which the entry may be used without asking.
    pub fresh_until: u64,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// Who may show it in a frame.
    pub frame_rules: crate::framed::FrameRules,
}

impl CachedResponse {
    pub fn is_fresh(&self, now: u64) -> bool {
        now < self.fresh_until
    }
    pub fn has_validator(&self) -> bool {
        self.etag.is_some() || self.last_modified.is_some()
    }
}

/// What the response headers allow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    /// Seconds the response stays fresh.
    pub fresh_secs: u64,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

/// The headers that matter for caching, lower-cased names.
#[derive(Clone, Debug, Default)]
pub struct Headers {
    pub cache_control: Option<String>,
    pub pragma: Option<String>,
    pub expires: Option<String>,
    pub date: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub vary: Option<String>,
    pub set_cookie: bool,
}

/// Decide whether and for how long a `status` response may be stored.
pub fn policy(status: u16, h: &Headers, now: u64) -> Option<Policy> {
    if status != 200 || h.set_cookie {
        return None;
    }
    if let Some(v) = &h.vary {
        let ok = v
            .split(',')
            .map(|s| s.trim().to_ascii_lowercase())
            .all(|s| s.is_empty() || s == "accept-encoding");
        if !ok {
            return None;
        }
    }
    let cc = h
        .cache_control
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let directives: Vec<(&str, Option<&str>)> = cc
        .split(',')
        .map(|d| d.trim())
        .filter(|d| !d.is_empty())
        .map(|d| match d.split_once('=') {
            Some((k, v)) => (k.trim(), Some(v.trim().trim_matches('"'))),
            None => (d, None),
        })
        .collect();
    let has = |k: &str| directives.iter().any(|(d, _)| *d == k);
    if has("no-store") {
        return None;
    }
    let date = h
        .date
        .as_deref()
        .and_then(crate::cookies::parse_cookie_date)
        .unwrap_or(now);
    let max_age = directives
        .iter()
        .find(|(d, _)| *d == "max-age")
        .and_then(|(_, v)| v.and_then(|v| v.parse::<u64>().ok()));
    let no_cache = has("no-cache")
        || (h.cache_control.is_none()
            && h.pragma
                .as_deref()
                .is_some_and(|p| p.to_ascii_lowercase().contains("no-cache")));
    let fresh_secs = if no_cache {
        0
    } else if let Some(m) = max_age {
        m
    } else if let Some(e) = h.expires.as_deref() {
        crate::cookies::parse_cookie_date(e)
            .map(|e| e.saturating_sub(date))
            .unwrap_or(0)
    } else if let Some(lm) = h
        .last_modified
        .as_deref()
        .and_then(crate::cookies::parse_cookie_date)
    {
        (date.saturating_sub(lm) / 10).min(MAX_HEURISTIC_SECS)
    } else {
        0
    };
    let etag = h.etag.clone();
    let last_modified = h.last_modified.clone();
    if fresh_secs == 0 && etag.is_none() && last_modified.is_none() {
        return None;
    }
    Some(Policy {
        fresh_secs,
        etag,
        last_modified,
    })
}

/// A small 64-bit FNV-1a hash for file names.
fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[derive(Debug)]
pub struct HttpCache {
    mem: HashMap<String, CachedResponse>,
    order: VecDeque<String>,
    mem_bytes: usize,
    dir: Option<PathBuf>,
    stores_since_trim: u32,
    /// Responses served without the network, and 304 revalidations.
    pub hits: u64,
    pub revalidations: u64,
}

impl Default for HttpCache {
    fn default() -> Self {
        HttpCache::memory()
    }
}

impl HttpCache {
    /// A cache that lives only in memory.
    pub fn memory() -> HttpCache {
        HttpCache {
            mem: HashMap::new(),
            order: VecDeque::new(),
            mem_bytes: 0,
            dir: None,
            stores_since_trim: 0,
            hits: 0,
            revalidations: 0,
        }
    }

    /// A cache that also keeps entries in `dir` across restarts.
    pub fn with_dir(dir: &Path) -> HttpCache {
        let _ = std::fs::create_dir_all(dir);
        HttpCache {
            dir: Some(dir.to_path_buf()),
            ..HttpCache::memory()
        }
    }

    pub fn len(&self) -> usize {
        self.mem.len()
    }

    pub fn is_empty(&self) -> bool {
        self.mem.is_empty()
    }

    fn file_for(&self, url: &str) -> Option<PathBuf> {
        self.dir
            .as_ref()
            .map(|d| d.join(format!("{:016x}.cache", fnv(url))))
    }

    pub fn lookup(&mut self, url: &str) -> Option<CachedResponse> {
        if let Some(e) = self.mem.get(url) {
            return Some(e.clone());
        }
        let path = self.file_for(url)?;
        let bytes = std::fs::read(&path).ok()?;
        let entry = decode_entry(&bytes)?;
        if entry.url != url {
            return None;
        }
        self.insert_mem(entry.clone());
        Some(entry)
    }

    pub fn store(&mut self, entry: CachedResponse) {
        if entry.body.len() > MAX_ENTRY_BYTES {
            return;
        }
        if let Some(path) = self.file_for(&entry.url) {
            let tmp = path.with_extension("tmp");
            if std::fs::write(&tmp, encode_entry(&entry)).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
            self.stores_since_trim += 1;
            if self.stores_since_trim >= 20 {
                self.stores_since_trim = 0;
                self.trim_disk();
            }
        }
        self.insert_mem(entry);
    }

    /// Refresh an entry after a `304 Not Modified`.
    pub fn refresh(&mut self, url: &str, fresh_until: u64, now: u64) -> Option<CachedResponse> {
        let mut e = self.lookup(url)?;
        e.stored = now;
        e.fresh_until = fresh_until;
        self.revalidations += 1;
        self.store(e.clone());
        Some(e)
    }

    pub fn remove(&mut self, url: &str) {
        if let Some(e) = self.mem.remove(url) {
            self.mem_bytes -= e.body.len();
            self.order.retain(|u| u != url);
        }
        if let Some(p) = self.file_for(url) {
            let _ = std::fs::remove_file(p);
        }
    }

    pub fn clear(&mut self) {
        self.mem.clear();
        self.order.clear();
        self.mem_bytes = 0;
        if let Some(dir) = &self.dir {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for e in rd.flatten() {
                    if e.path().extension().is_some_and(|x| x == "cache") {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
        }
    }

    fn insert_mem(&mut self, entry: CachedResponse) {
        if let Some(old) = self.mem.remove(&entry.url) {
            self.mem_bytes -= old.body.len();
            self.order.retain(|u| *u != entry.url);
        }
        self.mem_bytes += entry.body.len();
        self.order.push_back(entry.url.clone());
        self.mem.insert(entry.url.clone(), entry);
        while self.mem_bytes > MAX_MEMORY_BYTES {
            let Some(u) = self.order.pop_front() else {
                break;
            };
            if let Some(e) = self.mem.remove(&u) {
                self.mem_bytes -= e.body.len();
            }
        }
    }

    /// Delete the oldest files once the folder is over its budget.
    fn trim_disk(&self) {
        let Some(dir) = &self.dir else { return };
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = rd
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "cache"))
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                Some((m.modified().ok()?, m.len(), e.path()))
            })
            .collect();
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        files.sort();
        for (_, len, path) in files {
            if total <= MAX_DISK_BYTES {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                total -= len;
            }
        }
    }
}

fn encode_entry(e: &CachedResponse) -> Vec<u8> {
    let clean = |s: &str| s.replace(['\n', '\r'], " ");
    let mut head = String::from("cognet-cache 1\n");
    head.push_str(&format!("url: {}\n", clean(&e.url)));
    head.push_str(&format!("status: {}\n", e.status));
    head.push_str(&format!("content-type: {}\n", clean(&e.content_type)));
    head.push_str(&format!("stored: {}\n", e.stored));
    head.push_str(&format!("fresh-until: {}\n", e.fresh_until));
    if let Some(t) = &e.etag {
        head.push_str(&format!("etag: {}\n", clean(t)));
    }
    if let Some(t) = &e.last_modified {
        head.push_str(&format!("last-modified: {}\n", clean(t)));
    }
    if !e.frame_rules.is_empty() {
        head.push_str(&format!("frames: {}\n", clean(&e.frame_rules.to_line())));
    }
    head.push('\n');
    let mut out = head.into_bytes();
    out.extend_from_slice(&e.body);
    out
}

fn decode_entry(bytes: &[u8]) -> Option<CachedResponse> {
    let split = bytes.windows(2).position(|w| w == b"\n\n")?;
    let head = std::str::from_utf8(&bytes[..split]).ok()?;
    let mut lines = head.lines();
    if lines.next()? != "cognet-cache 1" {
        return None;
    }
    let mut e = CachedResponse {
        url: String::new(),
        status: 0,
        content_type: String::new(),
        body: bytes[split + 2..].to_vec(),
        stored: 0,
        fresh_until: 0,
        etag: None,
        last_modified: None,
        frame_rules: Default::default(),
    };
    for l in lines {
        let (k, v) = l.split_once(": ")?;
        match k {
            "url" => e.url = v.to_string(),
            "status" => e.status = v.parse().ok()?,
            "content-type" => e.content_type = v.to_string(),
            "stored" => e.stored = v.parse().ok()?,
            "fresh-until" => e.fresh_until = v.parse().ok()?,
            "etag" => e.etag = Some(v.to_string()),
            "frames" => e.frame_rules = crate::framed::FrameRules::from_line(v),
            "last-modified" => e.last_modified = Some(v.to_string()),
            _ => {}
        }
    }
    (!e.url.is_empty()).then_some(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(cc: Option<&str>) -> Headers {
        Headers {
            cache_control: cc.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn policies() {
        assert_eq!(
            policy(200, &h(Some("max-age=60")), 0).unwrap().fresh_secs,
            60
        );
        assert!(policy(200, &h(Some("no-store, max-age=60")), 0).is_none());
        assert!(policy(200, &h(None), 0).is_none(), "nothing to go on");
        assert!(policy(404, &h(Some("max-age=60")), 0).is_none());
        let mut nc = h(Some("no-cache"));
        nc.etag = Some("\"v1\"".into());
        assert_eq!(policy(200, &nc, 0).unwrap().fresh_secs, 0);
        let mut cookie = h(Some("max-age=60"));
        cookie.set_cookie = true;
        assert!(policy(200, &cookie, 0).is_none());
        let mut vary = h(Some("max-age=60"));
        vary.vary = Some("Accept-Encoding, User-Agent".into());
        assert!(policy(200, &vary, 0).is_none());
        let exp = Headers {
            expires: Some("Thu, 01 Jan 1970 00:10:00 GMT".into()),
            date: Some("Thu, 01 Jan 1970 00:00:00 GMT".into()),
            ..Default::default()
        };
        assert_eq!(policy(200, &exp, 0).unwrap().fresh_secs, 600);
        let lm = Headers {
            last_modified: Some("Thu, 01 Jan 1970 00:00:00 GMT".into()),
            ..Default::default()
        };
        assert_eq!(policy(200, &lm, 1000).unwrap().fresh_secs, 100);
    }

    #[test]
    fn disk_round_trip() {
        let dir = std::env::temp_dir().join(format!("cognet-cache-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let e = CachedResponse {
            url: "https://example.com/a.css".into(),
            status: 200,
            content_type: "text/css".into(),
            body: b"p { color: red }\n\nmore".to_vec(),
            stored: 5,
            fresh_until: 65,
            etag: Some("\"x\"".into()),
            last_modified: None,
            frame_rules: crate::framed::FrameRules::from_line("deny | 'self'"),
        };
        {
            let mut c = HttpCache::with_dir(&dir);
            c.store(e.clone());
        }
        let mut c = HttpCache::with_dir(&dir);
        assert_eq!(c.lookup(&e.url), Some(e.clone()));
        c.clear();
        assert_eq!(c.lookup(&e.url), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
