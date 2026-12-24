//! What sites keep with `localStorage` and `sessionStorage` (Cognet 2.3).
//!
//! With a profile folder, `localStorage` is there again the next time (3.2),
//! until the browsing data is cleared; without one (private windows, the
//! headless tools) nothing is written. `sessionStorage` goes with its tab.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// One site's names and values.
pub type StorageArea = Arc<Mutex<BTreeMap<String, String>>>;

/// Most characters (UTF-8 bytes) kept for all sites together; the site used
/// longest ago is forgotten first. A page still open keeps what it has.
const MAX_TOTAL: usize = 50_000_000;

#[derive(Debug, Default)]
pub struct SiteStorage {
    /// By site (and tab), the one used last at the end.
    areas: Vec<(String, StorageArea)>,
    dir: Option<PathBuf>,
    /// Sites whose `localStorage` is not on the disk as it is.
    changed: BTreeSet<String>,
}

/// The names and values in a file: each a length and as many bytes.
fn read(path: &Path) -> BTreeMap<String, String> {
    let bytes = std::fs::read(path).unwrap_or_default();
    let mut rest = bytes.as_slice();
    let mut next = || {
        let (n, more) = rest.split_first_chunk::<4>()?;
        let n = u32::from_le_bytes(*n) as usize;
        let text = more.get(..n)?.to_vec();
        rest = &more[n..];
        String::from_utf8(text).ok()
    };
    let mut out = BTreeMap::new();
    while let (Some(k), Some(v)) = (next(), next()) {
        out.insert(k, v);
    }
    out
}

fn write(path: &Path, area: &StorageArea) -> std::io::Result<()> {
    let mut out = Vec::new();
    {
        let area = area.lock().unwrap_or_else(|e| e.into_inner());
        for t in area.iter().flat_map(|(k, v)| [k, v]) {
            out.extend((t.len() as u32).to_le_bytes());
            out.extend(t.as_bytes());
        }
    }
    if out.is_empty() {
        return std::fs::remove_file(path);
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let beside = path.with_extension("new");
    std::fs::write(&beside, out)?;
    std::fs::rename(beside, path)
}

impl SiteStorage {
    /// Kept in a folder.
    pub fn in_dir(dir: PathBuf) -> SiteStorage {
        SiteStorage {
            dir: Some(dir),
            ..Default::default()
        }
    }

    fn file(&self, site: &str) -> Option<PathBuf> {
        let name = crate::databases::file_name(site);
        Some(self.dir.as_ref()?.join(name))
    }

    /// A page of the site changed its `localStorage`. True if somebody has
    /// to see to it that [`SiteStorage::save`] is called soon.
    pub fn note_change(&mut self, site: String) -> bool {
        let first = self.changed.is_empty();
        self.dir.is_some() && self.changed.insert(site) && first
    }

    /// Write what has changed.
    pub fn save(&mut self) {
        for site in std::mem::take(&mut self.changed) {
            let area = self.areas.iter().find(|a| a.0 == site);
            if let (Some((_, area)), Some(path)) = (area, self.file(&site)) {
                let _ = write(&path, area);
            }
        }
    }

    /// Whether the areas of `site` in tab `tab` are here already.
    pub fn holds(&self, site: &str, tab: u64) -> bool {
        let session = format!("{tab} {site}");
        self.areas.iter().any(|a| a.0 == site) && self.areas.iter().any(|a| a.0 == session)
    }

    /// The `localStorage` and `sessionStorage` of a page of `site` (see
    /// [`crate::Fetcher::site_key`]) in tab `tab`.
    pub fn of(&mut self, site: Option<String>, tab: u64) -> [StorageArea; 2] {
        let Some(site) = site else {
            return Default::default();
        };
        let session = format!("{tab} {site}");
        [self.area(site, true), self.area(session, false)]
    }

    fn area(&mut self, key: String, lasts: bool) -> StorageArea {
        let known = self.areas.iter().position(|a| a.0 == key);
        let entry = match known {
            Some(i) => self.areas.remove(i),
            None => {
                let kept = self.file(&key).filter(|_| lasts).map(|p| read(&p));
                (key, Arc::new(Mutex::new(kept.unwrap_or_default())))
            }
        };
        let area = entry.1.clone();
        self.areas.push(entry);
        let mut total: usize = self.areas.iter().map(|a| size(&a.1)).sum();
        if total > MAX_TOTAL {
            self.save();
        }
        while total > MAX_TOTAL && self.areas.len() > 2 {
            total -= size(&self.areas.remove(0).1);
        }
        area
    }

    /// Forget everything, also what pages still open have.
    pub fn clear(&mut self) {
        for (_, area) in self.areas.drain(..) {
            area.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
        self.changed.clear();
        if let Some(d) = &self.dir {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

fn size(area: &StorageArea) -> usize {
    let area = area.lock().unwrap_or_else(|e| e.into_inner());
    area.iter().map(|(k, v)| k.len() + v.len()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(a: &StorageArea, k: &str, v: &str) {
        a.lock().unwrap().insert(k.into(), v.into());
    }
    fn get(a: &StorageArea, k: &str) -> Option<String> {
        a.lock().unwrap().get(k).cloned()
    }

    #[test]
    fn sites_and_tabs_are_apart() {
        let mut s = SiteStorage::default();
        let f = crate::Fetcher::new();
        let url = |u: &str| f.site_key(&url::Url::parse(u).unwrap());
        let [local, session] = s.of(url("https://a.example/x?y"), 1);
        put(&local, "k", "1");
        put(&session, "k", "2");
        // Another page of the site, in another tab.
        let [l2, s2] = s.of(url("https://a.example/other"), 2);
        assert_eq!(get(&l2, "k").as_deref(), Some("1"));
        assert_eq!(get(&s2, "k"), None);
        // Other sites, another port, another scheme.
        for other in [
            "https://b.example/",
            "https://a.example:444/",
            "http://a.example/",
        ] {
            assert_eq!(get(&s.of(url(other), 1)[0], "k"), None, "{other}");
        }
        // Files don't share, and addresses without a site keep nothing.
        put(&s.of(url("file:///one.html"), 1)[0], "k", "f");
        assert_eq!(get(&s.of(url("file:///two.html"), 1)[0], "k"), None);
        assert_eq!(
            get(&s.of(url("file:///one.html"), 1)[0], "k").as_deref(),
            Some("f")
        );
        put(&s.of(url("data:text/html,x"), 1)[0], "k", "d");
        assert_eq!(get(&s.of(url("data:text/html,x"), 1)[0], "k"), None);
        // Clearing reaches the pages still open.
        s.clear();
        assert_eq!(get(&local, "k"), None);
        assert_eq!(get(&s.of(url("https://a.example/"), 1)[0], "k"), None);
    }

    #[test]
    fn it_is_there_the_next_time() {
        let dir = std::env::temp_dir().join(format!("cognet-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let url = "https://a.example".to_string();
        let mut s = SiteStorage::in_dir(dir.clone());
        let [local, session] = s.of(Some(url.clone()), 1);
        put(&local, "k", "wört\n");
        put(&local, "", "");
        put(&session, "k", "tab");
        assert!(s.note_change(url.clone()));
        assert!(!s.note_change(url.clone()), "one is enough");
        s.save();
        let mut s = SiteStorage::in_dir(dir.clone());
        let [local, session] = s.of(Some(url.clone()), 1);
        assert_eq!(get(&local, "k").as_deref(), Some("wört\n"));
        assert_eq!(get(&local, "").as_deref(), Some(""));
        assert_eq!(get(&session, "k"), None);
        s.clear();
        assert!(!dir.exists());
        assert_eq!(
            get(&SiteStorage::in_dir(dir).of(Some(url), 1)[0], "k"),
            None
        );
    }

    #[test]
    fn the_total_is_limited() {
        let mut s = SiteStorage::default();
        let big = "x".repeat(MAX_TOTAL / 3);
        for i in 0..6 {
            let site = Some(format!("https://s{i}.example"));
            put(&s.of(site, 1)[0], "k", &big);
        }
        let first = Some("https://s0.example".to_string());
        let last = Some("https://s5.example".to_string());
        assert_eq!(
            get(&s.of(last, 1)[0], "k").map(|v| v.len()),
            Some(big.len())
        );
        assert_eq!(get(&s.of(first, 1)[0], "k"), None);
    }
}
