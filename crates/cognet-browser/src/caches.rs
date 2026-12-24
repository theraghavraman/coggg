//! What sites keep with the Cache interface (3.3): replies of servers, by
//! the requests they were for, so that a service worker can give them again
//! without a network.
//!
//! One folder for a site (none for private windows): a file with the list of
//! what there is, and a file for the body of each reply.

use crate::databases::file_name;
use std::collections::HashMap;
use crate::databases::FilesOf;
use crate::sitefiles::{Folder, SiteFiles};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

/// Most bytes one site may keep this way.
const MOST_BYTES: usize = 512 << 20;
const MOST_CACHES: usize = 1000;
const MOST_ENTRIES: usize = 50_000;
/// Bodies larger than this are in memory only while they are read.
const KEEP: usize = 64 << 10;

/// A reply and the request it is for. Names of headers are in small letters.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub method: String,
    /// Without what follows `#`.
    pub url: String,
    pub asked: Vec<(String, String)>,
    /// What scripts need to make the reply again; nobody here reads it.
    pub reply: String,
    /// The reply's `Vary`.
    pub vary: String,
}

/// A request that is looked for: method, address and headers.
pub type Asked<'a> = (&'a str, &'a str, &'a [(String, String)]);

#[derive(Debug)]
struct Kept {
    entry: Entry,
    body: u64,
    size: usize,
    /// Small ones, and all of them if there is no folder.
    here: Option<Arc<[u8]>>,
}

#[derive(Debug, Default)]
struct Cache {
    id: u64,
    name: String,
    kept: Vec<Kept>,
}

#[derive(Debug, Default)]
struct Inside {
    loaded: bool,
    last: u64,
    /// In the order they were made.
    caches: Vec<Cache>,
}

/// How a request has to fit one that is kept.
#[derive(Clone, Copy, Debug, Default)]
pub struct Loosely {
    pub search: bool,
    pub method: bool,
    pub vary: bool,
}

/// The caches of one site.
#[derive(Debug)]
pub struct SiteCaches {
    files: Option<Arc<dyn SiteFiles>>,
    inside: Mutex<Inside>,
}

/// Those of all sites, for one profile.
#[derive(Default)]
pub struct Caches {
    dir: Option<PathBuf>,
    files: Option<FilesOf>,
    sites: Mutex<HashMap<String, Arc<SiteCaches>>>,
}

impl std::fmt::Debug for Caches {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Caches")
    }
}

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Caches {
    pub fn new(dir: Option<PathBuf>) -> Caches {
        let files = dir.clone().map(|d| {
            let f: FilesOf = Arc::new(move |site: &str| {
                Arc::new(Folder(d.join(file_name(site)))) as Arc<dyn SiteFiles>
            });
            f
        });
        Caches {
            dir,
            files,
            sites: Default::default(),
        }
    }

    /// Kept where `files` says (3.4: a room's are the window's).
    pub fn with_files(files: Option<FilesOf>) -> Caches {
        Caches {
            dir: None,
            files,
            sites: Default::default(),
        }
    }

    pub fn of(&self, site: &str) -> Arc<SiteCaches> {
        let mut all = guard(&self.sites);
        let new = || {
            Arc::new(SiteCaches {
                files: self.files.as_ref().map(|f| f(site)),
                inside: Default::default(),
            })
        };
        all.entry(site.to_string()).or_insert_with(new).clone()
    }

    /// Forget everything.
    pub fn clear(&self) {
        for s in guard(&self.sites).drain() {
            *guard(&s.1.inside) = Inside {
                loaded: true,
                ..Default::default()
            };
        }
        if let Some(d) = &self.dir {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

const FIRST: &str = "Cognet caches 1";

/// In one line of the list.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        out.push(match c {
            '\\' => match it.next() {
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some(c) => c,
                None => break,
            },
            c => c,
        });
    }
    out
}

/// Headers as one text, a line each.
pub fn headers_from(text: &str) -> Vec<(String, String)> {
    let split = |l: &str| {
        l.split_once(':')
            .map(|(k, v)| (k.to_string(), v.to_string()))
    };
    text.lines().filter_map(split).collect()
}

fn headers_to(all: &[(String, String)]) -> String {
    let lines = all.iter().map(|(k, v)| format!("{k}:{v}"));
    lines.collect::<Vec<_>>().join("\n")
}

impl Inside {
    fn read(&mut self, text: &str) -> Option<()> {
        let mut lines = text.lines();
        if lines.next()? != FIRST {
            return None;
        }
        for l in lines {
            let f: Vec<&str> = l.split('\t').collect();
            match f.as_slice() {
                ["cache", id, name] => {
                    let id = id.parse().ok()?;
                    self.last = self.last.max(id);
                    self.caches.push(Cache {
                        id,
                        name: unescape(name),
                        kept: Vec::new(),
                    });
                }
                ["reply", body, size, method, url, asked, reply, vary] => {
                    let body = body.parse().ok()?;
                    self.last = self.last.max(body);
                    self.caches.last_mut()?.kept.push(Kept {
                        entry: Entry {
                            method: unescape(method),
                            url: unescape(url),
                            asked: headers_from(&unescape(asked)),
                            reply: unescape(reply),
                            vary: unescape(vary),
                        },
                        body,
                        size: size.parse().ok()?,
                        here: None,
                    });
                }
                _ => return None,
            }
        }
        Some(())
    }

    fn written(&self) -> String {
        let mut out = format!("{FIRST}\n");
        for c in &self.caches {
            out += &format!("cache\t{}\t{}\n", c.id, escape(&c.name));
            for k in &c.kept {
                let e = &k.entry;
                let texts = [&e.method, &e.url, &headers_to(&e.asked), &e.reply, &e.vary];
                let texts = texts.map(|t| escape(t)).join("\t");
                out += &format!("reply\t{}\t{}\t{texts}\n", k.body, k.size);
            }
        }
        out
    }

    fn find(&self, id: u64) -> Option<&Cache> {
        self.caches.iter().find(|c| c.id == id)
    }
}

/// Without what follows `?`.
fn bare(url: &str) -> &str {
    url.split('?').next().unwrap_or(url)
}

fn fits(k: &Entry, method: &str, url: &str, asked: &[(String, String)], how: Loosely) -> bool {
    if !how.method && method != "GET" {
        return false;
    }
    let same = if how.search {
        bare(&k.url) == bare(url)
    } else {
        k.url == url
    };
    if !same {
        return false;
    }
    if how.vary {
        return true;
    }
    let of = |all: &[(String, String)], name: &str| {
        let own = all.iter().filter(|h| h.0 == name).map(|h| h.1.clone());
        own.collect::<Vec<_>>()
    };
    k.vary
        .split(',')
        .map(|n| n.trim().to_ascii_lowercase())
        .filter(|n| !n.is_empty())
        .all(|n| n != "*" && of(&k.asked, &n) == of(asked, &n))
}

impl SiteCaches {
    fn open(&self) -> MutexGuard<'_, Inside> {
        let mut i = guard(&self.inside);
        if !i.loaded {
            i.loaded = true;
            let text = self
                .files
                .as_ref()
                .and_then(|f| f.read("list"))
                .and_then(|b| String::from_utf8(b).ok());
            if let Some(t) = text {
                if i.read(&t).is_none() {
                    *i = Inside {
                        loaded: true,
                        ..Default::default()
                    };
                }
            }
        }
        i
    }

    fn save(&self, i: &Inside) {
        if let Some(f) = &self.files {
            let _ = f.replace("list", i.written().as_bytes());
        }
    }

    fn drop_body(&self, k: &Kept) {
        if let Some(f) = &self.files {
            f.remove(&k.body.to_string());
        }
    }

    /// The number of the cache of this name, which is made if there is none.
    pub fn cache(&self, name: &str) -> Result<u64, String> {
        let mut i = self.open();
        if let Some(c) = i.caches.iter().find(|c| c.name == name) {
            return Ok(c.id);
        }
        if i.caches.len() >= MOST_CACHES {
            return Err("the site has too many caches".into());
        }
        i.last += 1;
        let id = i.last;
        i.caches.push(Cache {
            id,
            name: name.to_string(),
            kept: Vec::new(),
        });
        self.save(&i);
        Ok(id)
    }

    /// The names of all caches, with their numbers.
    pub fn names(&self) -> Vec<(u64, String)> {
        let i = self.open();
        i.caches.iter().map(|c| (c.id, c.name.clone())).collect()
    }

    pub fn delete_cache(&self, name: &str) -> bool {
        let mut i = self.open();
        let Some(at) = i.caches.iter().position(|c| c.name == name) else {
            return false;
        };
        let gone = i.caches.remove(at);
        self.save(&i);
        gone.kept.iter().for_each(|k| self.drop_body(k));
        true
    }

    /// Keep a reply; those for the same request go.
    pub fn put(&self, cache: u64, entry: Entry, bytes: Vec<u8>) -> Result<(), String> {
        let mut i = self.open();
        let kept = |c: &Cache| c.kept.iter().map(|k| k.size).sum::<usize>();
        let (size, count) = i
            .caches
            .iter()
            .fold((0, 0), |(s, n), c| (s + kept(c), n + c.kept.len()));
        if size + bytes.len() > MOST_BYTES || count >= MOST_ENTRIES {
            return Err("the site keeps too much already".into());
        }
        i.last += 1;
        let body = i.last;
        let Some(at) = i.caches.iter().position(|c| c.id == cache) else {
            // Deleted while it was still in use.
            return Ok(());
        };
        let size = bytes.len();
        let mut here = None;
        match &self.files {
            Some(f) => {
                f.replace(&body.to_string(), &bytes)
                    .map_err(|e| e.to_string())?;
                if size <= KEEP {
                    here = Some(bytes.into());
                }
            }
            None => here = Some(bytes.into()),
        }
        let c = &mut i.caches[at];
        let same = |k: &Kept| {
            fits(
                &k.entry,
                "GET",
                &entry.url,
                &entry.asked,
                Loosely::default(),
            )
        };
        let (gone, stay) = std::mem::take(&mut c.kept).into_iter().partition(same);
        c.kept = stay;
        c.kept.push(Kept {
            entry,
            body,
            size,
            here,
        });
        self.save(&i);
        let gone: Vec<Kept> = gone;
        gone.iter().for_each(|k| self.drop_body(k));
        Ok(())
    }

    /// Those that fit a request, in the order they were kept: of one cache,
    /// or of all of them.
    pub fn find(
        &self,
        cache: Option<u64>,
        request: Option<Asked>,
        how: Loosely,
        most: usize,
    ) -> Vec<(u64, Entry)> {
        let i = self.open();
        let all = i.caches.iter().filter(|c| cache.is_none_or(|n| c.id == n));
        all.flat_map(|c| &c.kept)
            .filter(|k| request.is_none_or(|(m, u, h)| fits(&k.entry, m, u, h, how)))
            .take(most)
            .map(|k| (k.body, k.entry.clone()))
            .collect()
    }

    /// The body of one that was found.
    pub fn body(&self, body: u64) -> Option<Vec<u8>> {
        let i = self.open();
        let k = i
            .caches
            .iter()
            .flat_map(|c| &c.kept)
            .find(|k| k.body == body)?;
        match &k.here {
            Some(b) => Some(b.to_vec()),
            None => self.files.as_ref()?.read(&body.to_string()),
        }
    }

    pub fn delete(&self, cache: u64, request: Asked, how: Loosely) -> bool {
        let mut i = self.open();
        if i.find(cache).is_none() {
            return false;
        }
        let (m, u, h) = request;
        let mut gone = Vec::new();
        for c in i.caches.iter_mut().filter(|c| c.id == cache) {
            let all = std::mem::take(&mut c.kept).into_iter();
            let (out, stay) = all.partition(|k: &Kept| fits(&k.entry, m, u, h, how));
            gone = out;
            c.kept = stay;
        }
        if gone.is_empty() {
            return false;
        }
        self.save(&i);
        gone.iter().for_each(|k| self.drop_body(k));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(url: &str, vary: &str, asked: &[(&str, &str)]) -> Entry {
        let own = |s: &str| s.to_string();
        Entry {
            method: "GET".into(),
            url: url.into(),
            asked: asked.iter().map(|(k, v)| (own(k), own(v))).collect(),
            reply: format!("{{\"for\":\"{url}\"}}\n\t\\"),
            vary: vary.into(),
        }
    }

    fn urls(s: &SiteCaches, c: u64, url: &str, how: Loosely) -> usize {
        s.find(Some(c), Some(("GET", url, &[])), how, 100).len()
    }

    #[test]
    fn replies_are_found_by_their_requests() {
        let all = Caches::new(None);
        let s = all.of("https://a.example");
        let c = s.cache("v1").unwrap();
        s.put(c, entry("https://a.example/x?1", "", &[]), b"one".to_vec())
            .unwrap();
        s.put(c, entry("https://a.example/x?2", "", &[]), b"two".to_vec())
            .unwrap();
        s.put(c, entry("https://a.example/x?1", "", &[]), b"new".to_vec())
            .unwrap();
        let strict = Loosely::default();
        let search = Loosely {
            search: true,
            ..strict
        };
        assert_eq!(urls(&s, c, "https://a.example/x?1", strict), 1);
        assert_eq!(urls(&s, c, "https://a.example/x", strict), 0);
        assert_eq!(urls(&s, c, "https://a.example/x", search), 2);
        let found = s.find(None, Some(("GET", "https://a.example/x?1", &[])), strict, 1);
        assert_eq!(s.body(found[0].0).unwrap(), b"new");
        // Another site has its own.
        assert!(all.of("https://b.example").names().is_empty());
        // POST requests are never answered.
        let post = Some(("POST", "https://a.example/x?1", &[][..]));
        assert!(s.find(Some(c), post, strict, 9).is_empty());
        assert!(s.delete(c, ("GET", "https://a.example/x?1", &[]), strict));
        assert!(!s.delete(c, ("GET", "https://a.example/x?1", &[]), strict));
        assert!(s.delete_cache("v1") && !s.delete_cache("v1"));
    }

    #[test]
    fn vary_is_obeyed() {
        let s = Caches::new(None).of("a");
        let c = s.cache("v").unwrap();
        for l in ["en", "de"] {
            s.put(
                c,
                entry("u", "Accept-Language", &[("accept-language", l)]),
                l.into(),
            )
            .unwrap();
        }
        let ask = |l: &str, how| {
            let h = [("accept-language".to_string(), l.to_string())];
            let f = s.find(Some(c), Some(("GET", "u", &h)), how, 9);
            f.iter().map(|f| s.body(f.0).unwrap()).collect::<Vec<_>>()
        };
        assert_eq!(ask("de", Loosely::default()), [b"de".to_vec()]);
        assert!(ask("fr", Loosely::default()).is_empty());
        let any = Loosely {
            vary: true,
            ..Default::default()
        };
        assert_eq!(ask("fr", any).len(), 2);
    }

    #[test]
    fn they_last_in_a_folder() {
        let dir = std::env::temp_dir().join(format!("cognet-caches-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let big = vec![7u8; KEEP * 2];
        {
            let all = Caches::new(Some(dir.clone()));
            let s = all.of("https://a.example");
            let c = s.cache("name\twith\nodd \\ things").unwrap();
            s.put(c, entry("one", "x", &[("x", "a:b\\c")]), b"1".to_vec())
                .unwrap();
            s.put(c, entry("big", "", &[]), big.clone()).unwrap();
        }
        let all = Caches::new(Some(dir.clone()));
        let s = all.of("https://a.example");
        assert_eq!(s.names()[0].1, "name\twith\nodd \\ things");
        let found = s.find(None, None, Loosely::default(), 9);
        assert_eq!(found[0].1, entry("one", "x", &[("x", "a:b\\c")]));
        assert_eq!(s.body(found[0].0).unwrap(), b"1");
        assert_eq!(s.body(found[1].0).unwrap(), big);
        all.clear();
        assert!(!dir.exists());
        assert!(all.of("https://a.example").names().is_empty());
    }
}
