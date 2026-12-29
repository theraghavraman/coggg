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
    let style = crate::looks::paint_css(STYLE, crate::looks::current());
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Extensions</title><style>{style}</style></head><body><main><h1>Extensions</h1>{note}{broken}\
<section class=\"card add\"><h2>Add an extension</h2><p>One made for Chrome (manifest version 3), as a folder or as a .zip or .crx file on this computer. Add only what you trust: it can see what its list below says.</p>\
<form method=\"post\" class=\"row\"><input name=\"path\" placeholder=\"/home/me/my-extension or ~/Downloads/extension.zip\" aria-label=\"Folder or file\"><button class=\"main\">Add</button></form></section>{list}</main></body></html>"
    )
}

const STYLE: &str = "body{margin:0;font:15px/1.5 system-ui,sans-serif;background:@p1@;color:@ink@}main{max-width:760px;margin:0 auto;padding:32px 20px}h1{font-size:36px;font-weight:900;letter-spacing:-1px;margin:0 0 18px}h2{font-size:17px;margin:0 0 6px}small{color:@faint@;font-weight:400}.card{background:@card@;border:1px solid @line@;border-radius:22px;padding:18px 22px;margin:0 0 14px;box-shadow:0 6px 24px @shadow@}.off h2,.off p{color:@off@}p{margin:0 0 8px}.can,.from,.none{color:@ink_soft@;font-size:14px}.buttons{display:flex;flex-wrap:wrap;gap:8px;margin-top:10px}form{margin:0}.row{display:flex;gap:8px}.row input{flex:1;padding:8px 15px;border:2px solid @soft@;border-radius:999px;background:@card@;color:@ink@;font:inherit}button,.button{font:bold 14px system-ui,sans-serif;padding:7px 16px;border:none;border-radius:999px;background:@soft@;color:@a0@;text-decoration:none}.main{background:linear-gradient(90deg,@a0@,@a1@ 60%,@a2@);color:#fff}.bad{color:@danger@}.note{background:@soft@;border-radius:16px;padding:10px 16px}.note.bad{background:#ffe4ea;color:#9f1239}";
