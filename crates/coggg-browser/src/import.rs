//! Bookmarks from other browsers (5.0): from the file any browser exports
//! (HTML), and straight from the profiles of Chrome and its relatives (JSON)
//! and Firefox (its own backups) on this computer. Nothing there is changed.
//!
//! Safari keeps its bookmarks where macOS lets no other program look; its
//! File menu exports them as HTML.

use crate::extensions::json::Json;
use crate::profile::Bookmark;
use std::path::{Path, PathBuf};

/// More than that is not a file of bookmarks.
const MAX_FILE: u64 = 64 << 20;
const MAX_BOOKMARKS: usize = 50_000;

/// A profile of another browser with bookmarks in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// "Google Chrome", or "Google Chrome (Work)".
    pub name: String,
    pub file: PathBuf,
}

/// Browsers that keep bookmarks as Chrome does: name, and the folder below
/// the one for settings on Linux, macOS and Windows.
const CHROMES: &[(&str, &str, &str, &str)] = &[
    (
        "Google Chrome",
        "google-chrome",
        "Google/Chrome",
        "Google/Chrome/User Data",
    ),
    ("Chromium", "chromium", "Chromium", "Chromium/User Data"),
    (
        "Microsoft Edge",
        "microsoft-edge",
        "Microsoft Edge",
        "Microsoft/Edge/User Data",
    ),
    (
        "Brave",
        "BraveSoftware/Brave-Browser",
        "BraveSoftware/Brave-Browser",
        "BraveSoftware/Brave-Browser/User Data",
    ),
    ("Vivaldi", "vivaldi", "Vivaldi", "Vivaldi/User Data"),
    (
        "Opera",
        "opera",
        "com.operasoftware.Opera",
        "Opera Software/Opera Stable",
    ),
];

/// The other browsers' bookmarks on this computer.
pub fn sources() -> Vec<Source> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let home = env("HOME")
        .or_else(|| env("USERPROFILE"))
        .unwrap_or_default();
    if cfg!(target_os = "macos") {
        let all = home.join("Library/Application Support");
        look(&[&all], &[&all.join("Firefox")], 2)
    } else if cfg!(windows) {
        let (local, roaming) = (env("LOCALAPPDATA"), env("APPDATA"));
        let (local, roaming) = (local.unwrap_or_default(), roaming.unwrap_or_default());
        look(&[&local, &roaming], &[&roaming.join("Mozilla/Firefox")], 3)
    } else {
        let config = env("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
        let fox = [
            home.join(".mozilla/firefox"),
            config.join("mozilla/firefox"),
            home.join("snap/firefox/common/.mozilla/firefox"),
        ];
        look(&[&config], &[&fox[0], &fox[1], &fox[2]], 1)
    }
}

fn look(homes: &[&Path], foxes: &[&Path], system: usize) -> Vec<Source> {
    let mut out: Vec<Source> = Vec::new();
    for b in CHROMES {
        let below = [b.1, b.2, b.3][system - 1];
        for h in homes {
            let dir = h.join(below);
            let names = profile_names(&dir);
            // Opera has no folder for each profile.
            let one = dir.join("Bookmarks");
            if one.is_file() {
                out.push(Source {
                    name: b.0.into(),
                    file: one,
                });
            }
            for p in folders(&dir) {
                let file = dir.join(&p).join("Bookmarks");
                if !file.is_file() {
                    continue;
                }
                let named = names.iter().find(|(d, _)| *d == p).map(|n| &n.1);
                let name = match (p.as_str(), named) {
                    ("Default", _) => b.0.to_string(),
                    (_, Some(n)) => format!("{} ({n})", b.0),
                    _ => format!("{} ({p})", b.0),
                };
                out.push(Source { name, file });
            }
        }
    }
    for f in foxes {
        for dir in [f.join("Profiles"), f.to_path_buf()] {
            for p in folders(&dir) {
                let Some(file) = newest(&dir.join(&p).join("bookmarkbackups")) else {
                    continue;
                };
                let name = p.split_once('.').map_or(p.as_str(), |(_, n)| n);
                let name = if name.starts_with("default") {
                    "Firefox".to_string()
                } else {
                    format!("Firefox ({name})")
                };
                out.push(Source { name, file });
            }
        }
    }
    out
}

fn folders(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    all.sort();
    all
}

/// The names people gave the profiles of a Chrome.
fn profile_names(dir: &Path) -> Vec<(String, String)> {
    let Some(b) = read(&dir.join("Local State")) else {
        return Vec::new();
    };
    let j = Json::parse(&String::from_utf8_lossy(&b)).unwrap_or_default();
    let all = j.at(&["profile", "info_cache"]).map().iter();
    all.filter_map(|(d, p)| Some((d.clone(), p.get("name").text()?.to_string())))
        .collect()
}

/// Firefox writes a backup each day; their names begin with the date.
fn newest(dir: &Path) -> Option<PathBuf> {
    let all = std::fs::read_dir(dir).ok()?.flatten();
    let all = all.map(|e| e.path()).filter(|p| {
        let n = p.file_name().unwrap_or_default().to_string_lossy();
        n.starts_with("bookmarks-") && (n.ends_with(".jsonlz4") || n.ends_with(".json"))
    });
    all.max()
}

fn read(path: &Path) -> Option<Vec<u8>> {
    let len = std::fs::metadata(path).ok()?.len();
    (len <= MAX_FILE).then(|| std::fs::read(path).ok())?
}

/// The bookmarks in a file, whoever wrote it.
pub fn from_path(path: &Path) -> Result<Vec<Bookmark>, String> {
    let b = read(path).ok_or("The file can't be read.")?;
    from_bytes(&b)
}

pub fn from_bytes(b: &[u8]) -> Result<Vec<Bookmark>, String> {
    let mut out = Vec::new();
    let packed;
    let b = match b.strip_prefix(b"mozLz40\0") {
        Some(rest) => {
            packed = unpack(rest).ok_or("The file is damaged.")?;
            &packed[..]
        }
        None => b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b),
    };
    let text = String::from_utf8_lossy(b);
    if text.trim_start().starts_with('{') {
        let j = Json::parse(&text).map_err(|_| "The file is damaged.")?;
        match j.get("roots") {
            Json::Null => fox(&j, "", &mut out, 0),
            roots => {
                for (_, r) in roots.map() {
                    // What stands in the bar needs no folder.
                    chrome(r, "", true, &mut out, 0);
                }
            }
        }
    } else {
        html(&text, &mut out);
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|b| seen.insert(b.url.clone()));
    if out.is_empty() {
        return Err("There are no bookmarks in it.".into());
    }
    Ok(out)
}

fn add(out: &mut Vec<Bookmark>, url: &str, title: &str, folder: &str, added: u64) {
    // Only what a page's link may open: no scripts, no other browser's
    // own pages.
    let Ok(u) = url::Url::parse(url.trim()) else {
        return;
    };
    if !matches!(u.scheme(), "http" | "https" | "ftp") || out.len() >= MAX_BOOKMARKS {
        return;
    }
    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = one_line(title);
    out.push(Bookmark {
        title: if title.is_empty() {
            u.to_string()
        } else {
            title
        },
        url: u.into(),
        folder: one_line(folder),
        added,
    });
}

fn inside(folder: &str, name: &str) -> String {
    match (folder, name.trim()) {
        (f, "") => f.to_string(),
        ("", n) => n.to_string(),
        (f, n) => format!("{f} / {n}"),
    }
}

const DEEPEST: usize = 100;

fn chrome(j: &Json, folder: &str, root: bool, out: &mut Vec<Bookmark>, deep: usize) {
    let name = j.get("name").text().unwrap_or("");
    if let Some(url) = j.get("url").text() {
        // Millionths of a second since 1601.
        let t = j
            .get("date_added")
            .text()
            .and_then(|t| t.parse::<u64>().ok());
        let t = t.map_or(0, |t| (t / 1_000_000).saturating_sub(11_644_473_600));
        add(out, url, name, folder, t);
    } else if deep < DEEPEST {
        let folder = if root {
            folder.to_string()
        } else {
            inside(folder, name)
        };
        for c in j.get("children").list() {
            chrome(c, &folder, false, out, deep + 1);
        }
    }
}

fn fox(j: &Json, folder: &str, out: &mut Vec<Bookmark>, deep: usize) {
    let name = j.get("title").text().unwrap_or("");
    if let Some(url) = j.get("uri").text() {
        let t = j.get("dateAdded").number().unwrap_or(0.0);
        add(out, url, name, folder, (t / 1e6).max(0.0) as u64);
    } else if deep < DEEPEST {
        // The root and the places in it are Firefox's own.
        let folder = match j.get("root").text() {
            Some(_) => folder.to_string(),
            None => inside(folder, name),
        };
        for c in j.get("children").list() {
            fox(c, &folder, out, deep + 1);
        }
    }
}

/// What Netscape wrote in 1996, and every browser exports still: `<DL>` for a
/// folder's list, `<H3>` before it for its name.
fn html(text: &str, out: &mut Vec<Bookmark>) {
    let doc = coggg_engine::html::parse(text);
    let mut names: std::collections::HashMap<_, String> = Default::default();
    let mut last = String::new();
    for n in doc.descendants(doc.root()) {
        match doc.tag(n) {
            Some("h3") => {
                // The bar, by its own mark or Safari's names.
                let own = doc.element(n).is_some_and(|e| {
                    e.attr("personal_toolbar_folder").is_some()
                        || e.attr("unfiled_bookmarks_folder").is_some()
                });
                last = if own {
                    String::new()
                } else {
                    doc.text_content(n)
                };
            }
            Some("dl") => {
                let mut up = doc.node(n).parent;
                while let Some(u) = up.filter(|u| !names.contains_key(u)) {
                    up = doc.node(u).parent;
                }
                let outer = up.map_or("", |u| names[&u].as_str());
                let name = inside(outer, &std::mem::take(&mut last));
                names.insert(n, name);
            }
            Some("a") => {
                let Some(e) = doc.element(n) else { continue };
                let Some(url) = e.attr("href") else { continue };
                let t = e.attr("add_date").and_then(|t| t.parse().ok()).unwrap_or(0);
                let mut up = doc.node(n).parent;
                while let Some(u) = up.filter(|u| !names.contains_key(u)) {
                    up = doc.node(u).parent;
                }
                let folder = up.map_or("", |u| names[&u].as_str());
                add(out, url, &doc.text_content(n), folder, t);
            }
            _ => {}
        }
    }
}

/// LZ4 as Firefox writes it: the length, then one block.
fn unpack(b: &[u8]) -> Option<Vec<u8>> {
    let (len, mut b) = b.split_first_chunk::<4>()?;
    let len = u32::from_le_bytes(*len) as usize;
    if len as u64 > MAX_FILE {
        return None;
    }
    let mut out = Vec::with_capacity(len);
    fn long(b: &mut &[u8], n: usize) -> Option<usize> {
        let mut n = n;
        if n == 15 {
            loop {
                let (&x, rest) = b.split_first()?;
                *b = rest;
                n += x as usize;
                if x < 255 {
                    break;
                }
            }
        }
        Some(n)
    }
    while let Some((&how, rest)) = b.split_first() {
        b = rest;
        let n = long(&mut b, (how >> 4) as usize)?;
        out.extend_from_slice(b.get(..n)?);
        b = &b[n..];
        if b.is_empty() {
            break;
        }
        let (back, rest) = b.split_first_chunk::<2>()?;
        b = rest;
        let back = u16::from_le_bytes(*back) as usize;
        let n = long(&mut b, (how & 15) as usize)? + 4;
        if back == 0 || back > out.len() || out.len() + n > len {
            return None;
        }
        for _ in 0..n {
            out.push(out[out.len() - back]);
        }
    }
    (out.len() == len).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn short(b: &[Bookmark]) -> Vec<(&str, &str, &str, u64)> {
        let one = |b: &'static Bookmark| (&*b.url, &*b.title, &*b.folder, b.added);
        // The tests read them once.
        let b: &'static [Bookmark] = Box::leak(b.to_vec().into_boxed_slice());
        b.iter().map(one).collect()
    }

    #[test]
    fn the_file_every_browser_exports() {
        let t = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<META HTTP-EQUIV="Content-Type" CONTENT="text/html; charset=UTF-8">
<TITLE>Bookmarks</TITLE><H1>Bookmarks</H1>
<DL><p>
    <DT><H3 ADD_DATE="1" PERSONAL_TOOLBAR_FOLDER="true">Bookmarks bar</H3>
    <DL><p>
        <DT><A HREF="https://a.test/?x=1&amp;y=2" ADD_DATE="1700000000" ICON="data:x">A &amp; B</A>
        <DT><H3>News</H3>
        <DL><p>
            <DT><A HREF="https://b.test/">समाचार</A>
            <DT><H3>Deep</H3>
            <DL><p><DT><A HREF="http://c.test/x"></A></DL><p>
            <DT><A HREF="https://d.test/">D</A>
        </DL><p>
    </DL><p>
    <DT><A HREF="javascript:alert(1)">Script</A>
    <DT><A HREF="https://b.test/">Again</A>
    <DT><A HREF="https://e.test/">E</A>
</DL><p>"#;
        let all = from_bytes(t.as_bytes()).unwrap();
        assert_eq!(
            short(&all),
            [
                ("https://a.test/?x=1&y=2", "A & B", "", 1_700_000_000),
                ("https://b.test/", "समाचार", "News", 0),
                ("http://c.test/x", "http://c.test/x", "News / Deep", 0),
                ("https://d.test/", "D", "News", 0),
                ("https://e.test/", "E", "", 0),
            ]
        );
    }

    #[test]
    fn a_chrome_profile() {
        let t = r#"{"checksum":"x","roots":{"bookmark_bar":{"children":[
          {"date_added":"13344473600000000","name":"A","type":"url","url":"https://a.test/"},
          {"children":[{"name":"B","type":"url","url":"https://b.test/"},{"name":"S","type":"url","url":"chrome://settings"}],"name":"Work","type":"folder"}],
          "name":"Bookmarks bar","type":"folder"},"other":{"children":[],"name":"Other","type":"folder"}},"version":1}"#;
        let all = from_bytes(t.as_bytes()).unwrap();
        assert_eq!(
            short(&all),
            [
                ("https://a.test/", "A", "", 1_700_000_000),
                ("https://b.test/", "B", "Work", 0)
            ]
        );
    }

    #[test]
    fn a_firefox_backup() {
        let t = br#"{"title":"","root":"placesRoot","children":[{"title":"menu","root":"bookmarksMenuFolder","children":[{"title":"Food","children":[{"title":"A","dateAdded":1700000000000000,"uri":"https://a.test/"},{"title":"q","uri":"place:sort=8"}]}]}]}"#;
        // All of it as it is: the simplest LZ4.
        let mut b = b"mozLz40\0".to_vec();
        b.extend((t.len() as u32).to_le_bytes());
        b.push(0xf0);
        let mut n = t.len() - 15;
        while n >= 255 {
            b.push(255);
            n -= 255;
        }
        b.push(n as u8);
        b.extend_from_slice(t);
        let all = from_bytes(&b).unwrap();
        assert_eq!(
            short(&all),
            [("https://a.test/", "A", "Food", 1_700_000_000)]
        );
    }

    #[test]
    fn lz4_repeats_what_came() {
        // "abc", then nine more from three back, then "!".
        let mut b = 13u32.to_le_bytes().to_vec();
        b.extend(b"\x35abc\x03\x00\x10!");
        assert_eq!(unpack(&b).unwrap(), b"abcabcabcabc!");
        for cut in 0..b.len() {
            assert!(unpack(&b[..cut]).is_none(), "{cut}");
        }
        // From further back than there is anything.
        b[8] = 200;
        assert!(unpack(&b).is_none());
    }

    #[test]
    fn profiles_are_found() {
        let d = std::env::temp_dir().join(format!("coggg-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let put = |p: &str, t: &str| {
            let p = d.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        put("google-chrome/Default/Bookmarks", "{}");
        put("google-chrome/Profile 2/Bookmarks", "{}");
        put(
            "google-chrome/Local State",
            r#"{"profile":{"info_cache":{"Profile 2":{"name":"Office"}}}}"#,
        );
        put(
            "fox/ab12.default-release/bookmarkbackups/bookmarks-2026-01-02_3_x.jsonlz4",
            "",
        );
        put(
            "fox/ab12.default-release/bookmarkbackups/bookmarks-2026-02-01_3_x.jsonlz4",
            "",
        );
        let all = look(&[&d], &[&d.join("fox")], 1);
        let names: Vec<&str> = all.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            ["Google Chrome", "Google Chrome (Office)", "Firefox"]
        );
        assert!(all[2].file.to_string_lossy().contains("2026-02-01"));
        let _ = std::fs::remove_dir_all(d);
    }
}
