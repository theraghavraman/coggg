//! Settings (2.2): the search engine, what to open at start, JavaScript and
//! the default zoom. Kept as `settings.tsv` in the profile folder and
//! changed on `coggg://settings`, which only the person using the browser
//! can reach (see [`crate::net::check_reach`]).
//!
//! Also what the address bar does with what was typed: an address is
//! opened, anything else is searched for.

use crate::cookies::{escape_field, unescape_field};
use crate::net::{parse_address, NavError};
use crate::profile::{esc, page, write_private};
use crate::seal::{Keeper, Seal};
use std::path::Path;
use url::Url;

pub const SETTINGS_FILE: &str = "settings.tsv";
/// Zoom steps in percent, as Ctrl+Plus and Ctrl+Minus walk through them.
pub const ZOOM_STEPS: &[u16] = &[
    50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300, 400,
];

/// `(id, name, address)`; `%s` is where the words go.
pub const SEARCH_ENGINES: &[(&str, &str, &str)] = &[
    (
        "duckduckgo",
        "DuckDuckGo",
        "https://html.duckduckgo.com/html/?q=%s",
    ),
    ("bing", "Bing", "https://www.bing.com/search?q=%s"),
    ("google", "Google", "https://www.google.com/search?q=%s"),
    (
        "wikipedia",
        "Wikipedia",
        "https://en.wikipedia.org/w/index.php?search=%s",
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Startup {
    NewTab,
    /// The tabs open when CoGgg was last closed.
    Restore,
    /// The address in [`Settings::home`].
    Home,
}

impl Startup {
    fn id(self) -> &'static str {
        match self {
            Startup::NewTab => "newtab",
            Startup::Restore => "restore",
            Startup::Home => "home",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// An id from [`SEARCH_ENGINES`], or `custom`.
    pub search: String,
    /// The address for `custom`, with `%s`.
    pub custom_search: String,
    pub startup: Startup,
    pub home: String,
    pub javascript: bool,
    /// Zoom of new tabs, in percent.
    pub zoom: u16,
    /// The address of a list of dangerous sites (5.0), or nothing.
    pub dangers: String,
    /// Get new versions of CoGgg by itself (5.0), if this build can.
    pub updates: bool,
    /// The id of a theme in [`crate::looks::LOOKS`] (5.3).
    pub theme: String,
    /// Block the requests of other sites that follow people about
    /// (5.4): see [`crate::trackers`].
    pub block_trackers: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            search: "duckduckgo".into(),
            custom_search: String::new(),
            startup: Startup::NewTab,
            home: String::new(),
            javascript: true,
            zoom: 100,
            dangers: String::new(),
            updates: true,
            theme: crate::looks::LOOKS[0].id.into(),
            block_trackers: true,
        }
    }
}

impl Settings {
    pub fn load(dir: &Path) -> Settings {
        let mut s = Settings::default();
        let text = std::fs::read_to_string(dir.join(SETTINGS_FILE)).unwrap_or_default();
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('\t') {
                // A damaged line keeps the default.
                let _ = s.set(k, &unescape_field(v));
            }
        }
        // The window's controls and CoGgg's own pages use it (5.3).
        crate::looks::set(&s.theme);
        s
    }

    pub fn save(&self, dir: &Path) {
        let text: String = [
            ("search", self.search.clone()),
            ("custom_search", self.custom_search.clone()),
            ("startup", self.startup.id().to_string()),
            ("home", self.home.clone()),
            (
                "javascript",
                if self.javascript { "on" } else { "off" }.into(),
            ),
            ("zoom", self.zoom.to_string()),
            ("dangers", self.dangers.clone()),
            ("updates", if self.updates { "on" } else { "off" }.into()),
            ("theme", self.theme.clone()),
            (
                "trackers",
                if self.block_trackers { "on" } else { "off" }.into(),
            ),
        ]
        .iter()
        .map(|(k, v)| format!("{k}\t{}\n", escape_field(v)))
        .collect();
        write_private(&dir.join(SETTINGS_FILE), &text);
    }

    /// Change one setting; an unusable value is refused with the reason.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        let v = value.trim();
        match key {
            "updates" => self.updates = v == "on",
            "trackers" => self.block_trackers = v == "on",
            "theme" => {
                if crate::looks::find(v).is_none() {
                    return Err("Unknown theme.".into());
                }
                self.theme = v.into();
            }
            "dangers" => {
                let fine = |u: &Url| {
                    u.scheme() == "https"
                        || u.scheme() == "http" && crate::scriptnet::is_private_host(u)
                };
                if !v.is_empty() && !Url::parse(v).is_ok_and(|u| fine(&u)) {
                    return Err(
                        "The list of dangerous sites needs an address that begins with https://."
                            .into(),
                    );
                }
                self.dangers = v.into();
            }
            "search" => {
                if v != "custom" && !SEARCH_ENGINES.iter().any(|(id, ..)| *id == v) {
                    return Err("Unknown search engine.".into());
                }
                self.search = v.into();
            }
            "custom_search" => {
                let ok = v.is_empty()
                    || (v.contains("%s")
                        && Url::parse(&v.replace("%s", "x"))
                            .is_ok_and(|u| matches!(u.scheme(), "http" | "https")));
                if !ok {
                    return Err(
                        "The search address must start with https:// and have %s where the words go."
                            .into(),
                    );
                }
                self.custom_search = v.into();
            }
            "startup" => {
                self.startup = match v {
                    "newtab" => Startup::NewTab,
                    "restore" => Startup::Restore,
                    "home" => Startup::Home,
                    _ => return Err("Unknown start option.".into()),
                }
            }
            "home" => {
                if v.is_empty() {
                    self.home.clear();
                } else {
                    let u =
                        parse_address(v).map_err(|_| format!("\"{v}\" is not a web address."))?;
                    self.home = u.to_string();
                }
            }
            "javascript" => self.javascript = v == "on",
            "zoom" => {
                self.zoom = v
                    .parse()
                    .ok()
                    .filter(|z| ZOOM_STEPS.contains(z))
                    .ok_or("Unknown zoom level.")?
            }
            _ => return Err("Unknown setting.".into()),
        }
        Ok(())
    }

    /// Apply the settings page's form. A tick box that isn't ticked is not
    /// sent at all. Nothing changes unless every value can be used.
    pub fn apply_form(&mut self, pairs: &[(String, String)]) -> Result<(), String> {
        let mut next = self.clone();
        next.javascript = false;
        next.block_trackers = false;
        next.updates = crate::updates::UPDATE_KEY.is_none() && self.updates;
        for (k, v) in pairs {
            if k != "action" {
                next.set(k, v)?;
            }
        }
        if next.search == "custom" && next.custom_search.is_empty() {
            return Err("Fill in the address of your own search engine.".into());
        }
        if next.startup == Startup::Home && next.home.is_empty() {
            return Err("Fill in the page to open at start.".into());
        }
        *self = next;
        Ok(())
    }

    /// The search engine's name and address.
    pub fn search_engine(&self) -> (&str, &str) {
        if self.search == "custom" && !self.custom_search.is_empty() {
            return ("your search engine", &self.custom_search);
        }
        let e = SEARCH_ENGINES
            .iter()
            .find(|(id, ..)| *id == self.search)
            .unwrap_or(&SEARCH_ENGINES[0]);
        (e.1, e.2)
    }

    pub fn search_url(&self, words: &str) -> Result<Url, NavError> {
        let q: String = url::form_urlencoded::byte_serialize(words.trim().as_bytes()).collect();
        Url::parse(&self.search_engine().1.replace("%s", &q))
            .map_err(|_| NavError::InvalidAddress(words.into()))
    }

    /// Where typing `input` in the address bar goes.
    pub fn resolve_input(&self, input: &str) -> Result<Url, NavError> {
        let s = input.trim();
        if s.is_empty() {
            return Err(NavError::InvalidAddress(String::new()));
        }
        if let Some(words) = s.strip_prefix('?') {
            return self.search_url(words);
        }
        if let Some(u) = file_path(s) {
            return Ok(u);
        }
        if looks_like_address(s) {
            return parse_address(s);
        }
        self.search_url(s)
    }

    /// The address `input` names, if it is an address and not words.
    pub fn typed_address(&self, input: &str) -> Option<Url> {
        let s = input.trim();
        file_path(s).or_else(|| {
            looks_like_address(s)
                .then(|| parse_address(s).ok())
                .flatten()
        })
    }

    pub(crate) fn page_html(
        &self,
        note: Option<Result<&str, &str>>,
        seal: &Seal,
        list: &str,
    ) -> String {
        let kept = match (seal.keeper, &seal.trouble) {
            (Keeper::None, _) => String::new(),
            (_, Some(why)) => format!(
                "<p class=\"note bad\" id=\"seal\">Your saved cookies can't be opened now, so sites forget you when CoGgg closes. The old ones are left as they are. ({})</p>",
                esc(why)
            ),
            (Keeper::System, _) => "<p id=\"seal\">Cookies are written down encrypted. Your system keeps the key.</p>".into(),
            (Keeper::File, _) => "<p id=\"seal\">Cookies are written down encrypted. The key is a file in the same profile, because no system keyring keeps it.</p>".into(),
        };
        let pick = |on: bool| if on { " selected" } else { "" };
        let mut engines: String = SEARCH_ENGINES
            .iter()
            .map(|(id, name, _)| {
                format!(
                    "<option value=\"{id}\"{}>{name}</option>",
                    pick(self.search == *id)
                )
            })
            .collect();
        engines.push_str(&format!(
            "<option value=\"custom\"{}>Another one (address below)</option>",
            pick(self.search == "custom")
        ));
        let starts: String = [
            (Startup::NewTab, "The new tab page"),
            (Startup::Restore, "The tabs I had open last time"),
            (Startup::Home, "This page (address below)"),
        ]
        .iter()
        .map(|(s, label)| {
            format!(
                "<option value=\"{}\"{}>{label}</option>",
                s.id(),
                pick(self.startup == *s)
            )
        })
        .collect();
        let zooms: String = ZOOM_STEPS
            .iter()
            .map(|z| {
                format!(
                    "<option value=\"{z}\"{}>{z}%</option>",
                    pick(self.zoom == *z)
                )
            })
            .collect();
        let themes: String = crate::looks::LOOKS
            .iter()
            .map(|l| {
                let [a0, a1, a2] = l.accent;
                format!(
                    "<label class=\"theme\"><input type=\"radio\" name=\"theme\" value=\"{id}\" id=\"theme-{id}\"{on}> <span class=\"swatch\" style=\"background-image: linear-gradient(120deg, {f0}, {f1}); border-color: {line}\"><span class=\"dot\" style=\"background-image: linear-gradient(120deg, {a0}, {a1}, {a2})\"></span></span> <b>{name}</b> <span class=\"hint\">{about}</span></label>",
                    id = l.id,
                    on = if self.theme == l.id { " checked" } else { "" },
                    f0 = crate::looks::hex(l.frame[0]),
                    f1 = crate::looks::hex(l.frame[1]),
                    line = crate::looks::hex(l.line),
                    a0 = crate::looks::hex(a0),
                    a1 = crate::looks::hex(a1),
                    a2 = crate::looks::hex(a2),
                    name = l.name,
                    about = l.about,
                )
            })
            .collect();
        let note = match note {
            Some(Ok(t)) => format!("<p class=\"note ok\" id=\"note\">{}</p>", esc(t)),
            Some(Err(t)) => format!("<p class=\"note bad\" id=\"note\">{}</p>", esc(t)),
            None => String::new(),
        };
        let private = if seal.keeper != Keeper::None {
            ""
        } else {
            "<p class=\"note\">This is a private window: changes here last until you close it.</p>"
        };
        page(
            "Settings",
            &format!(
                r#"{note}{private}
<form method="post" action="coggg://settings">
<section class="card"><h2>Theme</h2>
<p class="hint">The colours of CoGgg's toolbar, tabs, menus and own pages. Pages on the web keep theirs.</p>
<div class="themes">{themes}</div>
</section>
<section class="card"><h2>Search</h2>
<p><label for="search">Search engine for words typed in the address bar</label><br><select name="search" id="search">{engines}</select></p>
<p><label for="custom">Your own search address, with <code>%s</code> where the words go</label><br><input type="text" size="60" name="custom_search" id="custom" placeholder="https://example.com/search?q=%s" value="{custom}"></p>
</section>
<section class="card"><h2>When CoGgg starts</h2>
<p><label for="startup">Open</label><br><select name="startup" id="startup">{starts}</select></p>
<p><label for="home">Page to open</label><br><input type="text" size="60" name="home" id="home" placeholder="https://example.com/" value="{home}"></p>
</section>
<section class="card"><h2>Pages</h2>
<p><label><input type="checkbox" name="javascript" id="javascript" value="on"{js}> Run JavaScript on pages</label><br><span class="hint">Many sites need it. Turning it off makes pages faster and quieter.</span></p>
<p><label><input type="checkbox" name="trackers" id="trackers" value="on"{trackers}> Block trackers</label><br><span class="hint">Other sites' scripts, pixels and ads that follow you from site to site are not loaded. The site you open is never blocked.</span></p>
<p><label for="zoom">Zoom of new tabs</label><br><select name="zoom" id="zoom">{zooms}</select></p>
</section>
<section class="card"><h2>Dangerous sites</h2>
<p>CoGgg warns you about addresses that only look like those of well-known sites or yours. It can also warn about the sites on a list that you choose.</p>
<p><label for="dangers">Address of a list of dangerous sites</label><br><input type="text" size="60" name="dangers" id="dangers" placeholder="https://example.com/list.txt" value="{dangers}"><br><span class="hint">A text file with one site to a line, or in the form of a hosts file. CoGgg fetches it once a day and tells nobody which sites you open. {list}</span></p>
</section>
{updates}<p><button type="submit" class="main" id="save">Save</button></p>
</form>
<section class="card"><h2>Your data</h2>
<p><a href="coggg://passkeys">Passkeys</a> · <a href="coggg://bookmarks">Bookmarks, and bringing them over from another browser</a></p>
<p>History, cookies, the cache and the list of downloads are kept only on this computer. Bookmarks, passkeys and downloaded files stay when you clear them.</p>
{kept}
<form method="post" action="coggg://settings"><button type="submit" name="action" value="clear" id="clear">Clear browsing data</button></form>
<p class="hint">Third-party cookies are always blocked. CoGgg sends nothing about you to its makers.</p>
</section>
<section class="card"><h2>About</h2>
<p>CoGgg {version}. <a href="coggg://update">Check for updates</a> · <a href="coggg://help">Keyboard shortcuts</a> · <a href="coggg://licenses">Open-source licences</a></p>
</section>"#,
                custom = esc(&self.custom_search),
                dangers = esc(&self.dangers),
                updates = match crate::updates::UPDATE_KEY {
                    None => String::new(),
                    Some(_) => format!(
                        "<section class=\"card\"><h2>Updates</h2><p><label><input type=\"checkbox\" name=\"updates\" id=\"updates\" value=\"on\"{}> Get new versions of CoGgg by itself</label><br><span class=\"hint\">It asks GitHub once a day, takes only what CoGgg's makers have signed, and uses it at the next start.</span></p></section>\n",
                        if self.updates { " checked" } else { "" }
                    ),
                },
                list = esc(list),
                home = esc(&self.home),
                js = if self.javascript { " checked" } else { "" },
                trackers = if self.block_trackers { " checked" } else { "" },
                version = crate::updates::VERSION,
            ),
        )
    }
}

/// An absolute path on this computer that exists.
fn file_path(s: &str) -> Option<Url> {
    let p = Path::new(s);
    (p.is_absolute() && p.exists())
        .then(|| Url::from_file_path(p).ok())
        .flatten()
}

/// Whether typed text is an address (rather than words to search for): it
/// has a scheme, is `localhost` or an IP address, ends in a real top-level
/// domain, or says where on a server to look (a port or a path).
fn looks_like_address(s: &str) -> bool {
    let has_scheme = s.split_once(':').is_some_and(|(scheme, rest)| {
        rest.starts_with("//")
            || matches!(
                scheme.to_ascii_lowercase().as_str(),
                "about"
                    | "javascript"
                    | "mailto"
                    | "data"
                    | "tel"
                    | "blob"
                    | "file"
                    | "coggg"
                    | crate::extensions::SCHEME
            ) && !rest.starts_with(char::is_whitespace)
    });
    if has_scheme {
        return true;
    }
    if s.contains(char::is_whitespace) {
        return false;
    }
    let host_port = s.split(['/', '?', '#']).next().unwrap_or("");
    let has_path = s.len() > host_port.len();
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => (h, true),
        _ => (host_port, false),
    };
    let host = host.rsplit('@').next().unwrap_or(host).to_lowercase();
    if host.is_empty() || host.contains(':') && !host.starts_with('[') {
        return false;
    }
    if host == "localhost" || host.starts_with('[') || host.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    if !host.contains('.') {
        return port;
    }
    // Local names, or a top-level domain that exists.
    let last = host.trim_end_matches('.').rsplit('.').next().unwrap_or("");
    if matches!(
        last,
        "localhost" | "local" | "lan" | "home" | "internal" | "test" | "example" | "invalid"
    ) {
        return true;
    }
    let ascii = url::Host::parse(&host).map(|h| h.to_string());
    let known = ascii
        .ok()
        .and_then(|h| psl::suffix(h.as_bytes()).map(|x| x.is_known()))
        .unwrap_or(false);
    known || (last.chars().all(char::is_alphabetic) && (port || has_path))
}

/// `coggg://help`: what the keys do.
pub(crate) fn help_html() -> String {
    let m = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    let word = if cfg!(target_os = "macos") {
        "Option"
    } else {
        "Alt"
    };
    let groups: &[(&str, &[(String, &str)])] = &[
        (
            "Tabs and windows",
            &[
                (format!("{m}+T"), "New tab"),
                (format!("{m}+W"), "Close the tab"),
                (format!("{m}+Shift+T"), "Reopen the tab closed last"),
                ("Ctrl+Tab".into(), "Next tab (with Shift, the previous one)"),
                (format!("{m}+1 to {m}+8"), "Go to that tab; 9 is the last"),
                (format!("{m}+Shift+N"), "New private window"),
                (
                    format!("{m}+click, or middle click"),
                    "Open a link in a new tab",
                ),
            ],
        ),
        (
            "Getting around",
            &[
                (format!("{m}+L"), "Type an address or a search"),
                (format!("{word}+Left, {word}+Right"), "Back, Forward"),
                (format!("{m}+R or F5"), "Reload"),
                ("Esc".into(), "Stop loading"),
                (format!("{m}+F"), "Find in the page"),
                (
                    "Space, Page Up, Page Down, Home, End".into(),
                    "Scroll the page",
                ),
            ],
        ),
        (
            "Reading and looking",
            &[
                (format!("{m}+Plus, {m}+Minus, {m}+0"), "Zoom in, out, reset"),
                (
                    format!("{m}+Shift+I or F12"),
                    "Inspect: click anything to see why it looks that way",
                ),
                ("F11".into(), "Full screen"),
            ],
        ),
        (
            "Your things",
            &[
                (format!("{m}+D"), "Bookmark the page"),
                (format!("{m}+Shift+B"), "Bookmarks"),
                (
                    if cfg!(target_os = "macos") {
                        "Cmd+Y".into()
                    } else {
                        "Ctrl+H".to_string()
                    },
                    "History",
                ),
                (format!("{m}+Shift+J"), "Downloads"),
                (format!("{m}+Comma"), "Settings"),
                (
                    format!("{m}+Shift+Backspace"),
                    "Clear browsing data (CoGgg asks first)",
                ),
            ],
        ),
    ];
    let mut body = String::new();
    for (title, rows) in groups {
        body.push_str(&format!("<section class=\"card\"><h2>{title}</h2><table>"));
        for (k, what) in rows.iter() {
            body.push_str(&format!(
                "<tr><td class=\"key\"><kbd>{}</kbd></td><td>{}</td></tr>",
                esc(k),
                esc(what)
            ));
        }
        body.push_str("</table></section>");
    }
    page("Keyboard shortcuts", &body)
}

/// `coggg://licenses`: the licences of everything CoGgg is built from.
/// One of the window's processes: what it is for, its number, its sandbox
/// and how many tabs it has.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcessRow {
    pub site: String,
    pub pid: u32,
    pub sandbox: String,
    pub tabs: usize,
}

/// `coggg://processes`: the window and its rooms.
pub(crate) fn processes_html(rows: &Option<Vec<ProcessRow>>, drawing: &str) -> String {
    let drawn = match drawing {
        "" => String::new(),
        d => format!("<p>The window is drawn with {}.</p>", esc(d)),
    };
    let Some(rows) = rows else {
        return page(
            "Processes",
            &format!("<p>Every page runs in the window's own process (started with <code>--one-process</code>), with no sandbox.</p>{drawn}"),
        );
    };
    let mut body = drawn + &format!(
        "<p>Each site's pages run in a process of their own, a room, which asks the window for everything outside it. The window is process {}.</p><table><tr><th>Site</th><th>Process</th><th>Pages</th><th>Sandbox</th></tr>",
        std::process::id()
    );
    if let Some((pid, walls)) = crate::http::far::process() {
        body += &format!(
            "<tr><td>The network: all connections</td><td>{pid}</td><td></td><td>{}</td></tr>",
            esc(&walls)
        );
    }
    for r in rows {
        // Helpers of a room rather than a room.
        let helps = [
            ("films:", "Films and sounds of"),
            ("graphics:", "3D pictures of"),
        ];
        let helps = helps
            .iter()
            .find_map(|(kind, name)| Some((r.site.strip_prefix(kind)?, *name)));
        let site = helps.map_or(r.site.as_str(), |h| h.0);
        let site = if site == "file:" {
            "Files on this computer".to_string()
        } else if site.starts_with("opaque:") {
            "A page of no site (data:)".to_string()
        } else {
            site.to_string()
        };
        let site = match helps {
            Some((_, name)) => format!("{name} {site}"),
            None => site,
        };
        let tabs = match helps {
            Some(_) => String::new(),
            None => r.tabs.to_string(),
        };
        body += &format!(
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            esc(&site),
            r.pid,
            tabs,
            esc(&r.sandbox)
        );
    }
    body += "</table>";
    if rows.is_empty() {
        body += "<p>No room is open now.</p>";
    }
    page("Processes", &body)
}

pub(crate) fn licenses_html() -> String {
    page(
        "Open-source licences",
        &format!(
            "<p>CoGgg is open source, under the MIT licence or the Apache licence 2.0, whichever you prefer. It is built with the work below.</p><pre class=\"licences\">{}</pre>",
            esc(include_str!("../../../THIRD-PARTY-LICENSES.txt"))
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goes_to(s: &str) -> String {
        Settings::default()
            .resolve_input(s)
            .map_or_else(|e| format!("error: {e}"), |u| u.to_string())
    }

    #[test]
    fn addresses_open_and_words_search() {
        for (typed, want) in [
            ("example.com", "https://example.com/"),
            (
                "en.wikipedia.org/wiki/Rust",
                "https://en.wikipedia.org/wiki/Rust",
            ),
            ("http://example.com", "http://example.com/"),
            ("localhost:3000", "http://localhost:3000/"),
            ("192.168.1.1", "http://192.168.1.1/"),
            ("router.lan", "http://router.lan/"),
            ("example.com:8443/x", "https://example.com:8443/x"),
            ("bbc.co.uk?x=1", "https://bbc.co.uk/?x=1"),
            ("coggg://history", "coggg://history"),
        ] {
            assert_eq!(goes_to(typed), want, "{typed}");
        }
        for (typed, q) in [
            ("weather in patna", "weather+in+patna"),
            ("rust", "rust"),
            ("node.js", "node.js"),
            ("3.14", "3.14"),
            ("what is css: a guide", "what+is+css%3A+a+guide"),
            ("c++ & rust", "c%2B%2B+%26+rust"),
            ("? example.com", "example.com"),
            ("define:word", "define%3Aword"),
        ] {
            assert_eq!(
                goes_to(typed),
                format!("https://html.duckduckgo.com/html/?q={q}"),
                "{typed}"
            );
        }
        assert!(goes_to("javascript:alert(1)").starts_with("error"));
        assert!(goes_to("mailto:a@example.com").starts_with("error"));
    }

    #[test]
    fn settings_survive_a_restart_and_refuse_nonsense() {
        let dir = std::env::temp_dir().join(format!("coggg-settings-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let mut s = Settings::default();
        let form = |v: &[(&str, &str)]| -> Vec<(String, String)> {
            v.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect()
        };
        s.apply_form(&form(&[
            ("search", "custom"),
            ("custom_search", "https://search.example/?q=%s&l=en"),
            ("startup", "home"),
            ("home", "example.com"),
            ("zoom", "125"),
        ]))
        .unwrap();
        assert!(!s.javascript, "the box was not ticked");
        s.save(&dir);
        let back = Settings::load(&dir);
        assert_eq!(back, s);
        assert_eq!(
            back.resolve_input("two words").unwrap().as_str(),
            "https://search.example/?q=two+words&l=en"
        );
        let before = s.clone();
        for bad in [
            form(&[
                ("search", "custom"),
                ("custom_search", "https://x.example/"),
            ]),
            form(&[("search", "custom"), ("custom_search", "javascript:%s")]),
            form(&[("zoom", "9000")]),
            form(&[("startup", "home"), ("home", "")]),
        ] {
            assert!(s.apply_form(&bad).is_err(), "{bad:?}");
            assert_eq!(s, before, "a refused form changes nothing");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
