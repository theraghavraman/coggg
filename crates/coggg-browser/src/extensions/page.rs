//! `coggg://extensions`: what is there, and buttons for it.

use super::{guard, Extension, Extensions};

fn escape(s: &str) -> String {
    let s = s.replace('&', "&amp;").replace('<', "&lt;");
    s.replace('>', "&gt;").replace('"', "&quot;")
}

/// What it would be able to do with more permissions.
pub fn asked(e: &Extension, all: &[String]) -> Vec<String> {
    let new = all.iter().filter(|p| !e.has(p));
    let one = |p: &String| match (p.contains("://"), words(p)) {
        _ if p == "<all_urls>" || p.contains("://*/") => {
            "read and change every page you open".to_string()
        }
        (true, _) => {
            let host = p.split("://").nth(1).unwrap_or_default();
            let host = host.split('/').next().unwrap_or_default();
            format!("read and change pages at {}", host.trim_start_matches("*."))
        }
        (_, "") => format!("use \"{p}\""),
        (_, w) => w.to_string(),
    };
    let mut all: Vec<String> = new.map(one).collect();
    all.dedup();
    all
}

/// What a permission lets an extension do, in plain words.
pub fn words(p: &str) -> &str {
    match p {
        "tabs" => "see the addresses and titles of your tabs",
        "cookies" => "read and change cookies",
        "scripting" => "run scripts in pages",
        "declarativeNetRequest" | "declarativeNetRequestWithHostAccess" => {
            "block and change requests"
        }
        "history" => "read your history",
        "bookmarks" => "read and change your bookmarks",
        "downloads" => "download files",
        "webRequest" => "watch requests",
        "clipboardRead" => "read what you copied",
        "notifications" => "show notes",
        "activeTab" => "use the page you click its button on",
        "" => "",
        _ => "",
    }
}

pub fn list_html(all: &Extensions, note: Option<Result<String, String>>) -> String {
    let note = match note {
        Some(Ok(t)) => format!("<p class=\"note\">{}</p>", escape(&t)),
        Some(Err(t)) => format!("<p class=\"note bad\">Could not do it: {}</p>", escape(&t)),
        None => String::new(),
    };
    let mut list = String::new();
    for e in all.list() {
        let (now, left, sites) = e.permissions();
        let on = e.is_on();
        let button = |action: &str, label: &str, class: &str| {
            format!(
                "<form method=\"post\"><input type=\"hidden\" name=\"{action}\" value=\"{}\"><button class=\"{class}\">{label}</button></form>",
                e.id
            )
        };
        let every = |s: &String| {
            matches!(
                s.as_str(),
                "<all_urls>" | "*://*/*" | "http://*/*" | "https://*/*"
            )
        };
        let on_sites = if sites.iter().any(every) {
            "read and change every page you open".to_string()
        } else if sites.is_empty() {
            String::new()
        } else {
            let some: Vec<&str> = sites.iter().take(6).map(|s| s.as_str()).collect();
            let more = if sites.len() > 6 { " and others" } else { "" };
            format!("read and change pages at {}{more}", some.join(", "))
        };
        let can = now.iter().map(|p| words(p).to_string());
        let can: Vec<String> = std::iter::once(on_sites)
            .chain(can)
            .filter(|t| !t.is_empty())
            .collect();
        let can = if can.is_empty() {
            "It asks for nothing special.".to_string()
        } else {
            format!("It can: {}.", can.join("; "))
        };
        let more: String = left
            .iter()
            .map(|p| {
                let what = if words(p).is_empty() { p } else { words(p) };
                format!(
                    "<form method=\"post\"><input type=\"hidden\" name=\"allow\" value=\"{} {}\"><button class=\"small\">Let it also: {}</button></form>",
                    e.id,
                    escape(p),
                    escape(what)
                )
            })
            .collect();
        let options = e.options().map_or(String::new(), |u| {
            format!(
                "<a class=\"button\" href=\"{}\">Options</a>",
                escape(u.as_str())
            )
        });
        let from = e.folder.as_ref().map_or(String::new(), |f| {
            format!(
                "<p class=\"from\">From the folder {}</p>",
                escape(&f.to_string_lossy())
            )
        });
        list.push_str(&format!(
            "<section class=\"card{}\"><h2>{} <small>{}</small></h2><p>{}</p><p class=\"can\">{}</p>{from}<div class=\"buttons\">{}{}{options}{}{more}</div></section>",
            if on { "" } else { " off" },
            escape(&e.name),
            escape(&e.version),
            escape(&e.about),
            escape(&can),
            if on { button("off", "Switch off", "") } else { button("on", "Switch on", "main") },
            if e.folder.is_some() { button("reload", "Read again", "") } else { String::new() },
            button("remove", "Remove", "bad"),
        ));
    }
    if list.is_empty() {
        list = "<p class=\"none\">No extensions yet.</p>".into();
    }
    let broken: String = guard(&all.broken)
        .iter()
        .map(|b| format!("<p class=\"note bad\">Could not be read: {}</p>", escape(b)))
        .collect();
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Extensions</title><style>{STYLE}</style></head><body><main><h1>Extensions</h1>{note}{broken}\
<section class=\"card add\"><h2>Add an extension</h2><p>One made for Chrome (manifest version 3), as a folder or as a .zip or .crx file on this computer. Add only what you trust: it can see what its list below says.</p>\
<form method=\"post\" class=\"row\"><input name=\"path\" placeholder=\"/home/me/my-extension or ~/Downloads/extension.zip\" aria-label=\"Folder or file\"><button class=\"main\">Add</button></form></section>{list}</main></body></html>"
    )
}

const STYLE: &str = "body{margin:0;font:15px/1.5 system-ui,sans-serif;background:#0d0a1a;color:#ece8ff}main{max-width:760px;margin:0 auto;padding:32px 20px}h1{font-size:32px;font-weight:800;margin:0 0 16px;color:#fff}h2{font-size:17px;margin:0 0 6px;color:#fff}small{color:#9a90c4;font-weight:400}.card{background:#17122b;border:1px solid #2f2656;border-radius:20px;padding:16px 20px;margin:0 0 14px}.off h2,.off p{color:#6f6597}p{margin:0 0 8px}.can,.from,.none{color:#b9b0dc;font-size:14px}.buttons{display:flex;flex-wrap:wrap;gap:8px;margin-top:10px}form{margin:0}.row{display:flex;gap:8px}.row input{flex:1;padding:8px 14px;border:1px solid #3a2f62;border-radius:999px;background:#1d1735;color:#fff;font:inherit}button,.button{font:bold 14px system-ui,sans-serif;padding:7px 16px;border:1px solid #3a2f62;border-radius:999px;background:#1d1735;color:#f5f3ff;text-decoration:none}.main{background:linear-gradient(90deg,#8b5cf6,#ec4899,#fb923c);border-color:#d946ef;color:#fff}.bad{color:#fb7185}.note{background:#241c48;border:1px solid #3a2f62;border-radius:14px;padding:10px 14px}.note.bad{background:#3b0d1c;border-color:#9f1239}";
