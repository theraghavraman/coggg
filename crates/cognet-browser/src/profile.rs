//! The browsing profile: global history, bookmarks, and where cookies and
//! the HTTP cache are kept on disk. Cognet's own pages
//! `cognet://history`, `cognet://bookmarks` and `cognet://newtab` are
//! generated from it.
//!
//! Files in the profile folder are plain text (tab-separated) so they are
//! easy to read and back up. Nothing is read from or written to any other
//! browser's data.

use crate::cookies::{civil_from_days, escape_field, unescape_field};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const MAX_VISITS: usize = 10_000;
pub const HISTORY_FILE: &str = "history.tsv";
pub const BOOKMARKS_FILE: &str = "bookmarks.tsv";
pub const COOKIES_FILE: &str = "cookies.tsv";
pub const CACHE_DIR: &str = "cache";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Visit {
    pub url: String,
    pub title: String,
    /// Unix seconds.
    pub time: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    pub url: String,
    pub title: String,
    pub added: u64,
}

/// Seconds since 1970, from the system clock.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Where Cognet keeps its profile by default: `~/Library/Application
/// Support/Cognet` on macOS, `%APPDATA%\Cognet` on Windows and
/// `$XDG_DATA_HOME/cognet` (or `~/.local/share/cognet`) elsewhere.
pub fn default_dir() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support/Cognet"))
    } else if cfg!(windows) {
        env("APPDATA").map(|a| a.join("Cognet"))
    } else {
        env("XDG_DATA_HOME")
            .or_else(|| env("HOME").map(|h| h.join(".local/share")))
            .map(|d| d.join("cognet"))
    }
}

/// History and bookmarks, optionally kept in a folder.
#[derive(Clone, Debug, Default)]
pub struct ProfileData {
    pub visits: Vec<Visit>,
    pub bookmarks: Vec<Bookmark>,
    dir: Option<PathBuf>,
}

/// Internal pages that are never recorded in history.
fn is_internal(url: &str) -> bool {
    ["cognet://history", "cognet://bookmarks", "cognet://newtab"]
        .iter()
        .any(|p| url.starts_with(p))
}

impl ProfileData {
    /// A profile that keeps nothing on disk (private windows, tests).
    pub fn ephemeral() -> ProfileData {
        ProfileData::default()
    }

    /// Load history and bookmarks from `dir`, creating it if needed.
    pub fn load(dir: &Path) -> ProfileData {
        let _ = std::fs::create_dir_all(dir);
        let mut p = ProfileData {
            dir: Some(dir.to_path_buf()),
            ..Default::default()
        };
        if let Ok(text) = std::fs::read_to_string(dir.join(HISTORY_FILE)) {
            for line in text.lines() {
                let f: Vec<String> = line.split('\t').map(unescape_field).collect();
                if let [t, url, title] = &f[..] {
                    if let Ok(time) = t.parse() {
                        p.visits.push(Visit {
                            url: url.clone(),
                            title: title.clone(),
                            time,
                        });
                    }
                }
            }
            if p.visits.len() > MAX_VISITS {
                let drop = p.visits.len() - MAX_VISITS;
                p.visits.drain(..drop);
                p.rewrite_history();
            }
        }
        if let Ok(text) = std::fs::read_to_string(dir.join(BOOKMARKS_FILE)) {
            for line in text.lines() {
                let f: Vec<String> = line.split('\t').map(unescape_field).collect();
                if let [t, url, title] = &f[..] {
                    if let Ok(added) = t.parse() {
                        p.bookmarks.push(Bookmark {
                            url: url.clone(),
                            title: title.clone(),
                            added,
                        });
                    }
                }
            }
        }
        p
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Record a visit. Internal pages are not recorded.
    pub fn record_visit(&mut self, url: &str, title: &str, time: u64) {
        if is_internal(url) {
            return;
        }
        let v = Visit {
            url: url.to_string(),
            title: title.to_string(),
            time,
        };
        if let Some(dir) = &self.dir {
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join(HISTORY_FILE))
            {
                let _ = writeln!(
                    f,
                    "{}\t{}\t{}",
                    v.time,
                    escape_field(&v.url),
                    escape_field(&v.title)
                );
            }
        }
        self.visits.push(v);
        if self.visits.len() > MAX_VISITS + MAX_VISITS / 10 {
            let drop = self.visits.len() - MAX_VISITS;
            self.visits.drain(..drop);
            self.rewrite_history();
        }
    }

    fn rewrite_history(&self) {
        let Some(dir) = &self.dir else { return };
        let text: String = self
            .visits
            .iter()
            .map(|v| {
                format!(
                    "{}\t{}\t{}\n",
                    v.time,
                    escape_field(&v.url),
                    escape_field(&v.title)
                )
            })
            .collect();
        write_atomic(&dir.join(HISTORY_FILE), &text);
    }

    pub fn clear_history(&mut self) {
        self.visits.clear();
        if let Some(dir) = &self.dir {
            let _ = std::fs::remove_file(dir.join(HISTORY_FILE));
        }
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.bookmarks.iter().any(|b| b.url == url)
    }

    /// Add a bookmark, or remove it if the page is already bookmarked.
    /// Returns whether the page is bookmarked afterwards.
    pub fn toggle_bookmark(&mut self, url: &str, title: &str, time: u64) -> bool {
        let now_on = if let Some(i) = self.bookmarks.iter().position(|b| b.url == url) {
            self.bookmarks.remove(i);
            false
        } else {
            self.bookmarks.push(Bookmark {
                url: url.to_string(),
                title: if title.trim().is_empty() {
                    url.to_string()
                } else {
                    title.to_string()
                },
                added: time,
            });
            true
        };
        self.save_bookmarks();
        now_on
    }

    fn save_bookmarks(&self) {
        let Some(dir) = &self.dir else { return };
        let text: String = self
            .bookmarks
            .iter()
            .map(|b| {
                format!(
                    "{}\t{}\t{}\n",
                    b.added,
                    escape_field(&b.url),
                    escape_field(&b.title)
                )
            })
            .collect();
        write_atomic(&dir.join(BOOKMARKS_FILE), &text);
    }

    /// Recently visited pages, newest first, one entry per URL.
    pub fn recent(&self, n: usize) -> Vec<&Visit> {
        let mut seen = std::collections::HashSet::new();
        self.visits
            .iter()
            .rev()
            .filter(|v| seen.insert(v.url.as_str()))
            .take(n)
            .collect()
    }

    /// The HTML for one of Cognet's own profile pages, by host
    /// (`history`, `bookmarks`, `newtab`).
    pub fn internal_page(&self, host: &str) -> Option<String> {
        match host {
            "history" => Some(self.history_html()),
            "bookmarks" => Some(self.bookmarks_html()),
            "newtab" => Some(self.newtab_html()),
            _ => None,
        }
    }

    fn history_html(&self) -> String {
        let mut body = String::new();
        if self.visits.is_empty() {
            body.push_str("<p class=\"empty\">No pages visited yet.</p>");
        }
        let mut day = i64::MIN;
        for v in self.visits.iter().rev().take(1000) {
            let d = (v.time / 86_400) as i64;
            if d != day {
                if day != i64::MIN {
                    body.push_str("</ul>");
                }
                day = d;
                let (y, m, dd) = civil_from_days(d);
                body.push_str(&format!("<h2>{y:04}-{m:02}-{dd:02}</h2><ul>"));
            }
            let secs = v.time % 86_400;
            body.push_str(&format!(
                "<li><span class=\"time\">{:02}:{:02}</span> <a href=\"{}\">{}</a> <span class=\"url\">{}</span></li>",
                secs / 3600,
                secs % 3600 / 60,
                esc(&v.url),
                esc(if v.title.is_empty() { &v.url } else { &v.title }),
                esc(&v.url)
            ));
        }
        if day != i64::MIN {
            body.push_str("</ul>");
        }
        page(
            "History",
            &format!(
                "<p class=\"hint\">{} visit(s), newest first (times in UTC). Press Ctrl+Shift+Backspace (Cmd+Shift+Backspace on a Mac) to clear history, cookies and the cache.</p>{body}",
                self.visits.len()
            ),
        )
    }

    fn bookmarks_html(&self) -> String {
        let mut body = String::new();
        if self.bookmarks.is_empty() {
            body.push_str("<p class=\"empty\">No bookmarks yet. Press Ctrl+D (Cmd+D on a Mac) or the star in the toolbar to bookmark a page.</p>");
        } else {
            body.push_str("<ul>");
            for b in &self.bookmarks {
                body.push_str(&format!(
                    "<li><a href=\"{}\">{}</a> <span class=\"url\">{}</span></li>",
                    esc(&b.url),
                    esc(&b.title),
                    esc(&b.url)
                ));
            }
            body.push_str("</ul>");
        }
        page("Bookmarks", &body)
    }

    fn newtab_html(&self) -> String {
        let mut body = String::from("<div class=\"tiles\">");
        let mut n = 0;
        for b in self.bookmarks.iter().take(12) {
            body.push_str(&format!(
                "<a class=\"tile\" href=\"{}\">{}</a>",
                esc(&b.url),
                esc(&b.title)
            ));
            n += 1;
        }
        for v in self.recent(12 - n.min(12)) {
            if self.is_bookmarked(&v.url) {
                continue;
            }
            body.push_str(&format!(
                "<a class=\"tile recent\" href=\"{}\">{}</a>",
                esc(&v.url),
                esc(if v.title.is_empty() { &v.url } else { &v.title })
            ));
        }
        body.push_str("</div>");
        body.push_str("<p class=\"hint\"><a href=\"cognet://bookmarks\">All bookmarks</a> · <a href=\"cognet://history\">History</a> · <a href=\"cognet://demo/index.html\">The Cognet demo</a></p>");
        page("New tab", &body)
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn page(title: &str, body: &str) -> String {
    format!(
        r#"<!DOCTYPE html><html><head><meta charset="utf-8"><title>{title}</title><style>
body {{ margin: 0; background-color: #f8fafc; color: #1e293b; }}
main {{ max-width: 860px; margin: 0 auto; padding: 24px 32px; }}
h1 {{ font-size: 26px; margin: 0 0 12px 0; }}
h2 {{ font-size: 15px; color: #475569; margin: 20px 0 6px 0; border-bottom: 1px solid #e2e8f0; padding-bottom: 4px; }}
ul {{ margin: 0; padding: 0; list-style-type: none; }}
li {{ padding: 4px 0; }}
.time {{ color: #64748b; font-family: monospace; font-size: 13px; }}
.url {{ color: #94a3b8; font-size: 12px; }}
.hint, .empty {{ color: #64748b; font-size: 14px; }}
.tiles {{ display: flex; flex-wrap: wrap; gap: 12px; margin: 16px 0; }}
.tile {{ flex: 0 0 180px; height: 64px; padding: 10px 12px; background-color: #ffffff; border: 1px solid #e2e8f0; border-radius: 10px; color: #1e3a8a; overflow: hidden; }}
.tile.recent {{ color: #334155; }}
</style></head><body><main><h1>{title}</h1>{body}</main></body></html>"#
    )
}

fn write_atomic(path: &Path, text: &str) {
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_and_bookmarks_persist() {
        let dir = std::env::temp_dir().join(format!("cognet-profile-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        {
            let mut p = ProfileData::load(&dir);
            p.record_visit("https://example.com/", "Example\tDomain", 100);
            p.record_visit("cognet://history", "History", 101);
            assert!(p.toggle_bookmark("https://example.com/", "Example", 102));
        }
        let mut p = ProfileData::load(&dir);
        assert_eq!(p.visits.len(), 1);
        assert_eq!(p.visits[0].title, "Example\tDomain");
        assert!(p.is_bookmarked("https://example.com/"));
        assert!(p
            .internal_page("history")
            .unwrap()
            .contains("Example\tDomain"));
        assert!(!p.toggle_bookmark("https://example.com/", "Example", 103));
        p.clear_history();
        let p = ProfileData::load(&dir);
        assert!(p.visits.is_empty() && p.bookmarks.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
