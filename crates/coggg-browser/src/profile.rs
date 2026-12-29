//! The browsing profile: global history, bookmarks, and where cookies and
//! the HTTP cache are kept on disk. CoGgg's own pages
//! `coggg://history`, `coggg://bookmarks` and `coggg://newtab` are
//! generated from it. On macOS and Linux the folder and its files can only
//! be read by their owner (2.2).
//!
//! Files in the profile folder are plain text (tab-separated) so they are
//! easy to read and back up. Nothing is read from or written to any other
//! browser's data.

use crate::cookies::{escape_field, unescape_field};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const MAX_VISITS: usize = 10_000;
pub const HISTORY_FILE: &str = "history.tsv";
pub const BOOKMARKS_FILE: &str = "bookmarks.tsv";
pub const COOKIES_FILE: &str = "cookies.sealed";
/// Where they were up to 4.3, for everybody to read who had the file.
pub const OLD_COOKIES_FILE: &str = "cookies.tsv";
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
    /// "Work / Reports", or nothing (5.0): imported ones have it.
    pub folder: String,
    pub added: u64,
}

/// Seconds since 1970, from the system clock.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Where CoGgg keeps its profile by default: `~/Library/Application
/// Support/CoGgg` on macOS, `%APPDATA%\CoGgg` on Windows and
/// `$XDG_DATA_HOME/coggg` (or `~/.local/share/coggg`) elsewhere.
pub fn default_dir() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support/CoGgg"))
    } else if cfg!(windows) {
        env("APPDATA").map(|a| a.join("CoGgg"))
    } else {
        env("XDG_DATA_HOME")
            .or_else(|| env("HOME").map(|h| h.join(".local/share")))
            .map(|d| d.join("coggg"))
    }
}

/// Where the browser kept its profile before it was called CoGgg (up to
/// 3.3: Cognet).
pub fn old_default_dir() -> Option<PathBuf> {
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

/// The first time CoGgg starts, the profile of Cognet moves to CoGgg's
/// folder: history, bookmarks, cookies, settings, extensions and what sites
/// keep. Says what happened, if anything did.
pub fn move_old_profile() -> Option<String> {
    let (old, new) = (old_default_dir()?, default_dir()?);
    move_profile(&old, &new)
}

fn move_profile(old: &Path, new: &Path) -> Option<String> {
    if new.exists() || !old.is_dir() {
        return None;
    }
    if let Some(parent) = new.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    Some(match std::fs::rename(old, new) {
        Ok(()) => format!(
            "Moved the profile of Cognet from {} to {}",
            old.display(),
            new.display()
        ),
        Err(e) => format!(
            "Could not move the profile of Cognet from {} to {}: {e}",
            old.display(),
            new.display()
        ),
    })
}

/// History and bookmarks, optionally kept in a folder.
#[derive(Clone, Debug, Default)]
pub struct ProfileData {
    pub visits: Vec<Visit>,
    pub bookmarks: Vec<Bookmark>,
    dir: Option<PathBuf>,
}

/// CoGgg's own pages (everything `coggg:` but the demo): never recorded
/// in history and not bookmarkable.
pub fn is_internal(url: &str) -> bool {
    url.starts_with("coggg:") && !url.starts_with("coggg://demo")
}

/// Create a folder only its owner can look into.
pub fn create_private_dir(dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
}

impl ProfileData {
    /// A profile that keeps nothing on disk (private windows, tests).
    pub fn ephemeral() -> ProfileData {
        ProfileData::default()
    }

    /// Load history and bookmarks from `dir`, creating it if needed.
    pub fn load(dir: &Path) -> ProfileData {
        create_private_dir(dir);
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
        p.reload_bookmarks();
        p
    }

    /// Read the bookmarks from disk: another CoGgg window may have
    /// changed them since.
    fn reload_bookmarks(&mut self) {
        let Some(dir) = &self.dir else { return };
        let Ok(text) = std::fs::read_to_string(dir.join(BOOKMARKS_FILE)) else {
            return;
        };
        self.bookmarks.clear();
        for line in text.lines() {
            let f: Vec<String> = line.split('\t').map(unescape_field).collect();
            if let [t, url, title, folder @ ..] = &f[..] {
                if let Ok(added) = t.parse() {
                    self.bookmarks.push(Bookmark {
                        url: url.clone(),
                        title: title.clone(),
                        folder: folder.first().cloned().unwrap_or_default(),
                        added,
                    });
                }
            }
        }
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
            if let Ok(mut f) = append_private(&dir.join(HISTORY_FILE)) {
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
        write_private(&dir.join(HISTORY_FILE), &text);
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
        self.reload_bookmarks();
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
                folder: String::new(),
                added: time,
            });
            true
        };
        self.save_bookmarks();
        now_on
    }

    /// Take in bookmarks from elsewhere; how many were new. What is here
    /// already stays as it is.
    pub fn import_bookmarks(&mut self, all: Vec<Bookmark>) -> usize {
        self.reload_bookmarks();
        let had: std::collections::HashSet<String> =
            self.bookmarks.iter().map(|b| b.url.clone()).collect();
        let before = had.len();
        self.bookmarks
            .extend(all.into_iter().filter(|b| !had.contains(&b.url)));
        self.save_bookmarks();
        self.bookmarks.len() - before
    }

    pub fn remove_bookmark(&mut self, url: &str) {
        self.reload_bookmarks();
        self.bookmarks.retain(|b| b.url != url);
        self.save_bookmarks();
    }

    /// Forget one visit.
    pub fn remove_visit(&mut self, time: u64, url: &str) {
        self.visits.retain(|v| v.time != time || v.url != url);
        self.rewrite_history();
    }

    fn save_bookmarks(&self) {
        let Some(dir) = &self.dir else { return };
        let text: String = self
            .bookmarks
            .iter()
            .map(|b| {
                format!(
                    "{}\t{}\t{}\t{}\n",
                    b.added,
                    escape_field(&b.url),
                    escape_field(&b.title),
                    escape_field(&b.folder)
                )
            })
            .collect();
        write_private(&dir.join(BOOKMARKS_FILE), &text);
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

    /// The HTML for one of CoGgg's own profile pages, by host
    /// (`history`, `bookmarks`, `newtab`).
    pub fn internal_page(&self, host: &str) -> Option<String> {
        self.internal_page_with(host, "the web")
    }

    /// Like [`ProfileData::internal_page`], naming the search engine the
    /// new tab page's box uses.
    pub fn internal_page_with(&self, host: &str, engine: &str) -> Option<String> {
        match host {
            "history" => Some(self.history_html()),
            "bookmarks" => Some(self.bookmarks_html(None)),
            "newtab" => Some(self.newtab_html(engine)),
            _ => None,
        }
    }

    fn history_html(&self) -> String {
        let mut body = String::new();
        if self.visits.is_empty() {
            body.push_str("<p class=\"empty\">No pages visited yet.</p>");
        } else {
            body.push_str(&format!(
                "<form method=\"post\" action=\"coggg://history\" class=\"tools\"><button name=\"action\" value=\"clear\" id=\"clear\">Clear history</button> <span class=\"hint\">{} visit{}, newest first.</span></form>",
                self.visits.len(),
                if self.visits.len() == 1 { "" } else { "s" }
            ));
        }
        let mut day = String::new();
        for v in self.visits.iter().rev().take(MAX_LISTED) {
            let (d, clock) = local_time(v.time);
            if d != day {
                if !day.is_empty() {
                    body.push_str("</table>");
                }
                body.push_str(&format!("<h2>{d}</h2><table class=\"list\">"));
                day = d;
            }
            body.push_str(&format!(
                "<tr><td class=\"time\">{clock}</td><td><a href=\"{0}\">{1}</a> <span class=\"url\">{2}</span></td><td class=\"act\"><form method=\"post\" action=\"coggg://history\"><button name=\"forget\" value=\"{3} {0}\" class=\"small\">Remove</button></form></td></tr>",
                esc(&v.url),
                esc(&shorten(if v.title.is_empty() { &v.url } else { &v.title }, 90)),
                esc(&site_label(&v.url)),
                v.time,
            ));
        }
        if !day.is_empty() {
            body.push_str("</table>");
        }
        if self.visits.len() > MAX_LISTED {
            body.push_str(&format!(
                "<p class=\"hint\">Older visits are not listed here, but the address bar still finds them. Showing the last {MAX_LISTED}.</p>"
            ));
        }
        page("History", &body)
    }

    /// `note` is what an import said.
    pub fn bookmarks_html(&self, note: Option<&str>) -> String {
        let mut body = String::new();
        if let Some(n) = note {
            body.push_str(&format!("<p class=\"note\" id=\"note\">{}</p>", esc(n)));
        }
        if self.bookmarks.is_empty() {
            body.push_str("<p class=\"empty\">No bookmarks yet. Press the star in the toolbar (Ctrl+D, or Cmd+D on a Mac) to keep a page here.</p>");
        } else {
            body.push_str("<table class=\"list\">");
            // The user's own first, then folder by folder.
            let mut all: Vec<&Bookmark> = self.bookmarks.iter().collect();
            all.sort_by(|a, b| a.folder.cmp(&b.folder));
            let mut folder = "";
            for b in all {
                if b.folder != folder {
                    folder = &b.folder;
                    let title = esc(&shorten(folder, 90));
                    body.push_str(&format!("</table><h2>{title}</h2><table class=\"list\">"));
                }
                body.push_str(&format!(
                    "<tr><td><a href=\"{0}\">{1}</a> <span class=\"url\">{2}</span></td><td class=\"act\"><form method=\"post\" action=\"coggg://bookmarks\"><button name=\"remove\" value=\"{0}\" class=\"small\">Remove</button></form></td></tr>",
                    esc(&b.url),
                    esc(&shorten(&b.title, 90)),
                    esc(&site_label(&b.url))
                ));
            }
            body.push_str("</table>");
        }
        body.push_str("<section class=\"card\" id=\"import\"><h2>Bring your bookmarks over</h2>");
        let found = crate::import::sources();
        for (i, s) in found.iter().enumerate() {
            body.push_str(&format!(
                "<form method=\"post\" action=\"coggg://bookmarks\"><button name=\"from\" value=\"{i} {0}\">From {0}</button></form> ",
                esc(&s.name)
            ));
        }
        body.push_str(if found.is_empty() {
            "<p>Export them in your other browser as an HTML file, and choose it here.</p>"
        } else {
            "<p>Or choose the HTML file that another browser exported.</p>"
        });
        body.push_str("<form method=\"post\" action=\"coggg://bookmarks\" enctype=\"multipart/form-data\"><input type=\"file\" name=\"file\" id=\"file\" accept=\".html,.htm,.json,.jsonlz4\"> <button id=\"take\">Bring them in</button></form><p class=\"hint\">Nothing changes in the other browser, and pages you keep here already stay as they are.</p></section>");
        page("Bookmarks", &body)
    }

    fn newtab_html(&self, engine: &str) -> String {
        let keys = if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl+"
        };
        let mut body = format!(
            r#"<div class="hello"><p class="wave">{}</p><p class="big">what's the <b>move?</b></p></div><form action="coggg://go" method="get" class="find"><input type="text" name="q" id="q" placeholder="Search {} or type an address"><button type="submit" class="main">Go</button></form><div class="tips"><span><kbd>{keys}T</kbd> new tab</span><span><kbd>{keys}L</kbd> address bar</span><span><kbd>{keys}D</kbd> bookmark</span><span><kbd>F12</kbd> inspect anything</span></div>"#,
            greeting(),
            esc(engine)
        );
        if self.visits.is_empty() && self.bookmarks.is_empty() {
            body.push_str(WELCOME);
            return newtab_page(&body);
        }
        let mut tiles = |title: &str, items: Vec<(&str, &str)>| {
            if items.is_empty() {
                return;
            }
            body.push_str(&format!("<h2>{title}</h2><div class=\"tiles\">"));
            for (url, name) in items {
                let name = if name.trim().is_empty() { url } else { name };
                let site = site_label(url);
                body.push_str(&format!(
                    "<a class=\"tile\" href=\"{}\"><span class=\"badge\" style=\"background-color: #{:06x}\">{}</span><span class=\"words\"><b>{}</b><br><span class=\"url\">{}</span></span></a>",
                    esc(url),
                    badge_color(&site),
                    esc(&badge_letter(&site)),
                    esc(&shorten(name, 40)),
                    esc(&shorten(&site, 26))
                ));
            }
            body.push_str("</div>");
        };
        tiles(
            "Bookmarks",
            self.bookmarks
                .iter()
                .take(12)
                .map(|b| (b.url.as_str(), b.title.as_str()))
                .collect(),
        );
        tiles(
            "Jump back in",
            self.recent(40)
                .into_iter()
                .filter(|v| !self.is_bookmarked(&v.url))
                .take(8)
                .map(|v| (v.url.as_str(), v.title.as_str()))
                .collect(),
        );
        newtab_page(&body)
    }

    /// Bookmarks and visited pages matching what is typed in the address
    /// bar, best first: `(address, title, bookmarked)`.
    pub fn suggest(&self, typed: &str, max: usize) -> Vec<(String, String, bool)> {
        let words: Vec<String> = typed
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        if words.is_empty() {
            return Vec::new();
        }
        let bare = |u: &str| -> String {
            let u = u.split_once("://").map_or(u, |x| x.1);
            u.strip_prefix("www.").unwrap_or(u).to_lowercase()
        };
        // Newest title and number of visits per address.
        let mut seen: std::collections::HashMap<&str, (usize, u32, &str, bool)> =
            std::collections::HashMap::new();
        for (i, v) in self.visits.iter().enumerate() {
            let e = seen.entry(&v.url).or_insert((i, 0, &v.title, false));
            e.0 = i;
            e.1 += 1;
            e.2 = &v.title;
        }
        for b in &self.bookmarks {
            seen.entry(&b.url).or_insert((0, 0, &b.title, true)).3 = true;
        }
        let n = self.visits.len().max(1) as f64;
        let mut hits: Vec<(f64, &str, &str, bool)> = seen
            .iter()
            .filter_map(|(url, (last, count, title, marked))| {
                let address = bare(url);
                let name = title.to_lowercase();
                if !words
                    .iter()
                    .all(|w| address.contains(w.as_str()) || name.contains(w.as_str()))
                {
                    return None;
                }
                let score = if address.starts_with(&words[0]) {
                    8.0
                } else {
                    0.0
                } + if *marked { 4.0 } else { 0.0 }
                    + (*count as f64).ln_1p()
                    + 2.0 * *last as f64 / n;
                Some((score, *url, *title, *marked))
            })
            .collect();
        hits.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
        hits.into_iter()
            .take(max)
            .map(|(_, u, t, m)| (u.to_string(), t.to_string(), m))
            .collect()
    }
}

/// Most visits listed on the history page.
const MAX_LISTED: usize = 500;

/// What a new user sees first.
const WELCOME: &str = r##"<section class="card" id="welcome"><h2>Welcome to CoGgg</h2>
<p>A small, independent browser that can show its work. Press <b>Inspect</b> in the toolbar, then click anything on a page to see exactly why it looks the way it does.</p>
<p><a href="coggg://demo/index.html">Take the tour</a> · <a href="coggg://settings">Settings</a> · <a href="coggg://help">Keyboard shortcuts</a></p>
<p class="hint">CoGgg has its own rendering engine and is best at articles, documentation and other pages made of text and pictures. Video, web apps and some sign-in pages don't work yet: keep your usual browser for those, and for banking.</p></section>"##;

/// A hello for the time of day, for the new tab page.
fn greeting() -> &'static str {
    let hour = jiff::Zoned::now().hour();
    match hour {
        5..=11 => "good morning ☀",
        12..=16 => "good afternoon",
        17..=21 => "good evening ✦",
        _ => "up late? ✦",
    }
}

/// The colour of a site's badge: the same one every time, and the same as
/// in the toolbar.
fn badge_color(seed: &str) -> u32 {
    const BADGES: [u32; 8] = [
        0x7c3aed, 0xff3d9a, 0xf97316, 0x10b981, 0x0ea5e9, 0xeab308, 0xef4444, 0x6366f1,
    ];
    let h = seed
        .bytes()
        .fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    BADGES[(h % BADGES.len() as u32) as usize]
}

/// The first letter or digit of `seed`, upper case.
fn badge_letter(seed: &str) -> String {
    seed.chars()
        .find(|c| c.is_alphanumeric())
        .map_or("•".to_string(), |c| c.to_uppercase().collect())
}

/// Seconds since 1970 as a local date and time.
fn local_time(secs: u64) -> (String, String) {
    match jiff::Timestamp::from_second(secs.min(i64::MAX as u64) as i64) {
        Ok(t) => {
            let t = t.to_zoned(jiff::tz::TimeZone::system());
            (
                t.strftime("%A, %-d %B %Y").to_string(),
                t.strftime("%H:%M").to_string(),
            )
        }
        Err(_) => ("Unknown date".into(), String::new()),
    }
}

/// The site a long address belongs to, for lists.
fn site_label(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(u) => match (u.scheme(), u.host_str()) {
            ("http" | "https", Some(h)) => h.strip_prefix("www.").unwrap_or(h).to_string(),
            _ => shorten(url, 60),
        },
        Err(_) => shorten(url, 60),
    }
}

fn shorten(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max - 1).collect();
    format!("{}…", cut.trim_end())
}

pub(crate) fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// CoGgg's own pages, in the colours of the theme in use (5.3): `@name@`
/// is filled in by [`crate::looks::paint_css`].
const STYLE: &str = r#"
* { box-sizing: border-box; }
body { margin: 0; background-color: @p1@; background-image: linear-gradient(135deg, @p0@ 0%, @p1@ 45%, @p2@ 75%, @p3@ 100%); color: @ink@; font-family: sans-serif; font-size: 15px; line-height: 1.5; min-height: 100vh; }
a { color: @a0@; }
a:hover { color: @a1@; }
header { background-color: @glass@; border-bottom: 1px solid @line@; }
nav { max-width: 900px; margin: 0 auto; padding: 10px 32px; font-size: 14px; display: flex; flex-wrap: wrap; gap: 6px; }
nav a { color: @ink_soft@; text-decoration: none; padding: 6px 15px; border-radius: 999px; font-weight: bold; }
nav a:hover { color: @a0@; background-color: @soft@; }
nav a.here { color: #ffffff; background-image: linear-gradient(90deg, @a0@, @a1@); }
main { max-width: 900px; margin: 0 auto; padding: 34px 32px 56px 32px; }
h1 { font-size: 38px; font-weight: 900; letter-spacing: -1px; margin: 0 0 20px 0; color: @ink@; }
h2 { font-size: 12px; font-weight: bold; text-transform: uppercase; letter-spacing: 1.6px; color: @faint@; margin: 30px 0 12px 0; }
.card { background-color: @card@; border: 1px solid @line@; border-radius: 22px; padding: 20px 24px; margin: 0 0 16px 0; box-shadow: 0 6px 24px @shadow@; }
.card h2 { margin: 0 0 8px 0; color: @ink@; font-size: 19px; text-transform: none; letter-spacing: 0; }
.card p { margin: 10px 0; }
.hint, .empty { color: @faint@; font-size: 14px; }
.url { color: @faint@; font-size: 13px; }
.list { width: 100%; border-collapse: separate; border-spacing: 0 8px; }
.list td, .list th { padding: 11px 16px; background-color: @card@; text-align: left; vertical-align: middle; }
.list td:first-child { border-radius: 16px 0 0 16px; }
.list td:last-child { border-radius: 0 16px 16px 0; }
.list tr:hover td { background-color: @soft@; }
.list form { margin: 0; }
.time { color: @faint@; font-size: 13px; width: 64px; font-weight: bold; }
.act { width: 100px; }
input[type=text], select { font-size: 15px; padding: 9px 15px; margin-top: 4px; border: 2px solid @soft@; border-radius: 999px; background-color: @card@; color: @ink@; max-width: 100%; }
input[type=text]:focus, select:focus { border-color: @a0@; outline: none; }
button { font-size: 14px; font-weight: bold; padding: 8px 18px; border: none; border-radius: 999px; background-color: @soft@; color: @a0@; }
button:hover { background-color: @soft_hover@; }
button.main { background-image: linear-gradient(90deg, @a0@, @a1@ 60%, @a2@); color: #ffffff; }
button.main:hover { background-image: linear-gradient(90deg, @a1@, @a0@ 60%, @a2@); }
button.small { font-size: 12px; padding: 4px 12px; background-color: @soft@; color: @a0@; }
.tools { margin: 0 0 8px 0; }
.note { padding: 12px 18px; border-radius: 16px; background-color: @soft@; margin: 0 0 16px 0; }
.note.ok { background-color: #e9fbd0; color: #2b4a00; }
.note.bad { background-color: #ffe4ea; color: #9f1239; }
.key { width: 280px; padding: 4px 0; }
kbd { font-family: monospace; font-size: 12px; font-weight: bold; background-color: @card@; color: @a0@; border: 1px solid @line@; border-bottom-width: 3px; border-radius: 8px; padding: 1px 8px; }
code { font-family: monospace; font-size: 13px; background-color: @soft@; color: @a0@; border-radius: 6px; padding: 1px 6px; }
.licences { white-space: pre-wrap; font-size: 12px; background-color: @card@; border: 1px solid @line@; border-radius: 16px; padding: 16px; }
.hello { text-align: center; margin: 30px 0 4px 0; }
.wave { font-size: 15px; font-weight: bold; color: @faint@; letter-spacing: 0.4px; margin: 0 0 6px 0; }
.big { font-size: 46px; font-weight: 900; letter-spacing: -1.5px; line-height: 1.1; margin: 0; color: @ink@; }
.big b { display: inline-block; color: #ffffff; padding: 0 16px 6px 16px; border-radius: 18px; background-image: linear-gradient(120deg, @a0@, @a1@ 60%, @a2@); }
.tips { display: flex; flex-wrap: wrap; justify-content: center; gap: 8px; margin: 0 0 8px 0; color: @faint@; font-size: 13px; }
.tips span { background-color: @glass@; border: 1px solid @line@; border-radius: 999px; padding: 4px 12px; }
.tiles { display: flex; flex-wrap: wrap; gap: 14px; margin: 0 0 8px 0; }
.tile { display: flex; gap: 12px; align-items: center; flex: 0 0 200px; height: 72px; padding: 12px 14px; background-color: @card@; border: 1px solid @line@; border-radius: 20px; color: @ink@; overflow: hidden; text-decoration: none; font-size: 14px; line-height: 1.3; box-shadow: 0 4px 16px @shadow@; }
.tile:hover { border-color: @a0@; background-color: @soft@; }
.tile .badge { flex: 0 0 36px; width: 36px; height: 36px; border-radius: 12px; color: #ffffff; font-weight: 900; font-size: 17px; text-align: center; line-height: 36px; }
.tile .words { overflow: hidden; }
.find { display: flex; gap: 10px; margin: 26px 0 16px 0; padding: 7px; background-color: @card@; border: 2px solid @soft@; border-radius: 999px; box-shadow: 0 10px 32px @glow@; }
.find input { flex: 1 1 300px; font-size: 17px; padding: 11px 18px; margin: 0; border: none; background-color: transparent; }
.find button { font-size: 16px; padding: 10px 28px; }
.themes { display: flex; flex-direction: column; gap: 8px; }
.theme { display: flex; align-items: center; gap: 10px; padding: 8px 12px; border-radius: 16px; border: 1px solid @line@; }
.theme:hover { background-color: @soft@; }
.swatch { display: inline-block; width: 64px; height: 30px; border-radius: 10px; border: 1px solid @line@; padding: 7px 0 0 18px; }
.dot { display: inline-block; width: 28px; height: 14px; border-radius: 7px; }
"#;

/// CoGgg's own pages, in the order the bar on top shows them.
const PAGES: &[(&str, &str)] = &[
    ("New tab", "coggg://newtab"),
    ("Bookmarks", "coggg://bookmarks"),
    ("History", "coggg://history"),
    ("Downloads", "coggg://downloads"),
    ("Settings", "coggg://settings"),
];

fn nav_bar(title: &str) -> String {
    let links: String = PAGES
        .iter()
        .map(|(name, url)| {
            let here = if *name == title {
                " class=\"here\""
            } else {
                ""
            };
            format!("<a href=\"{url}\"{here}>{name}</a>")
        })
        .collect();
    format!("<header><nav>{links}</nav></header>")
}

/// One of CoGgg's own pages.
pub(crate) fn page(title: &str, body: &str) -> String {
    format!(
        r#"<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><title>{title}</title><style>{}</style></head><body>{}<main><h1>{title}</h1>{body}</main></body></html>"#,
        crate::looks::paint_css(STYLE, crate::looks::current()),
        nav_bar(title)
    )
}

fn newtab_page(body: &str) -> String {
    format!(
        r#"<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><title>New tab</title><style>{}</style></head><body>{}<main>{body}</main></body></html>"#,
        crate::looks::paint_css(STYLE, crate::looks::current()),
        nav_bar("New tab")
    )
}

/// Open a file to add to its end, readable only by its owner.
pub(crate) fn append_private(path: &Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)
}

/// Replace a file in one step, readable only by its owner.
pub fn write_private(path: &Path, text: &str) {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let written = (|| {
        let mut o = std::fs::OpenOptions::new();
        o.create(true).write(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()
    })();
    if written.is_ok() {
        let _ = std::fs::rename(&tmp, path);
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_profile_moves_once() {
        let base = std::env::temp_dir().join(format!("coggg-move-{}", std::process::id()));
        let (old, new) = (base.join("cognet"), base.join("coggg"));
        std::fs::create_dir_all(old.join("extensions")).unwrap();
        std::fs::write(old.join("history.tsv"), "1\thttps://a.test/\tA\n").unwrap();
        assert!(move_profile(&old, &new).unwrap().starts_with("Moved"));
        assert!(!old.exists());
        assert!(new.join("history.tsv").is_file() && new.join("extensions").is_dir());
        // Not again, and nothing is overwritten.
        std::fs::create_dir_all(&old).unwrap();
        assert_eq!(move_profile(&old, &new), None);
        assert!(new.join("history.tsv").is_file());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn times_are_readable_and_never_panic() {
        let (day, clock) = local_time(1_797_940_800);
        assert!(day.ends_with("December 2026"), "{day}");
        assert_eq!(clock.len(), 5);
        assert_eq!(local_time(u64::MAX).0, "Unknown date");
    }

    #[test]
    fn history_and_bookmarks_persist() {
        let dir = std::env::temp_dir().join(format!("coggg-profile-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        {
            let mut p = ProfileData::load(&dir);
            p.record_visit("https://example.com/", "Example\tDomain", 100);
            p.record_visit("coggg://history", "History", 101);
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
        assert_eq!(p.suggest("exam", 5).len(), 1);
        assert!(p.suggest("exam nothing", 5).is_empty());
        assert!(!p.toggle_bookmark("https://example.com/", "Example", 103));
        p.remove_visit(100, "https://example.com/");
        assert!(p.visits.is_empty());
        p.clear_history();
        let p = ProfileData::load(&dir);
        assert!(p.visits.is_empty() && p.bookmarks.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
