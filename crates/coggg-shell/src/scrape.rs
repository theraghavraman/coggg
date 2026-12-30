//! Reading many pages at once (5.4), for `coggg scrape` and the `scrape`
//! tool of `coggg mcp`. Each page is opened in a browser of its own, with
//! no window, on one of a few threads; all of them share the network,
//! cookies and cache of one [`Fetcher`].

use crate::app::BrowserApp;
use crate::headless;
use coggg_browser::Fetcher;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use url::Url;

/// The most pages read at the same time.
pub const MOST_AT_ONCE: usize = 8;
/// The most pages in one go.
pub const MOST_PAGES: usize = 100;

/// What to read of each page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    Markdown,
    Links,
    Snapshot,
}

impl Read {
    pub fn named(n: &str) -> Option<Read> {
        match n {
            "markdown" | "md" => Some(Read::Markdown),
            "links" => Some(Read::Links),
            "snapshot" => Some(Read::Snapshot),
            _ => None,
        }
    }
}

/// One page read.
#[derive(Clone, Debug)]
pub struct Page {
    /// As it was asked for.
    pub asked: String,
    /// Where it ended up, after redirects.
    pub url: String,
    pub title: String,
    /// What was read, or why it could not be.
    pub text: Result<String, String>,
}

/// Read `urls`, `at_once` at a time, each given `wait` milliseconds of
/// the page's time after it has loaded. The pages come back in the order
/// asked.
pub fn scrape(
    fetcher: &Fetcher,
    urls: &[String],
    read: Read,
    at_once: usize,
    wait: f64,
    size: (u32, u32),
) -> Vec<Page> {
    let urls = &urls[..urls.len().min(MOST_PAGES)];
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<Option<Page>>> = Mutex::new(vec![None; urls.len()]);
    let workers = at_once.clamp(1, MOST_AT_ONCE).min(urls.len().max(1));
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(asked) = urls.get(i) else {
                    break;
                };
                let page = read_one(fetcher, asked, read, wait, size);
                done.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(page);
            });
        }
    });
    let done = done.into_inner().unwrap_or_else(|e| e.into_inner());
    done.into_iter()
        .zip(urls)
        .map(|(p, asked)| {
            p.unwrap_or_else(|| Page {
                asked: asked.clone(),
                url: asked.clone(),
                title: String::new(),
                text: Err("the reader stopped".into()),
            })
        })
        .collect()
}

fn read_one(fetcher: &Fetcher, asked: &str, read: Read, wait: f64, size: (u32, u32)) -> Page {
    let mut page = Page {
        asked: asked.to_string(),
        url: asked.to_string(),
        title: String::new(),
        text: Err(String::new()),
    };
    let url = match address(asked) {
        Ok(u) => u,
        Err(e) => {
            page.text = Err(e);
            return page;
        }
    };
    // A page that breaks the engine is one failed page, not all of them.
    let fetcher = fetcher.clone();
    let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let mut app = BrowserApp::with_fetcher(fetcher.clone());
        app.set_size(size.0 as f32, size.1 as f32);
        app.navigate_to(url);
        headless::settle(&mut app, &fetcher);
        if wait > 0.0 {
            headless::wait(&mut app, &fetcher, wait);
            headless::settle(&mut app, &fetcher);
        }
        let now = app.current_url().map(|u| u.to_string());
        let title = app.page_title().unwrap_or_default();
        if let Some(e) = app.page_error() {
            return (now, title, Err(e));
        }
        let text = match read {
            Read::Markdown => app.agent_markdown(),
            Read::Snapshot => app.agent_snapshot(),
            Read::Links => Some(
                app.agent_links()
                    .iter()
                    .map(|(t, u)| format!("- [{}]({u})\n", t.replace(['[', ']'], "")))
                    .collect(),
            ),
        };
        (now, title, text.ok_or_else(|| app.status_text()))
    }));
    match got {
        Ok((now, title, text)) => {
            page.url = now.unwrap_or(page.url);
            page.title = title;
            page.text = text;
        }
        Err(_) => page.text = Err("the page could not be read".into()),
    }
    page
}

/// An address as given: a full address, a file on this computer, or a
/// name such as `example.com`.
pub fn address(to: &str) -> Result<Url, String> {
    if !to.contains("://") {
        if let Ok(p) = std::fs::canonicalize(to) {
            return Url::from_file_path(p).map_err(|()| format!("can't open {to}"));
        }
    }
    match coggg_browser::parse_address(to) {
        Ok(u) => Ok(u),
        Err(e) if to.contains("://") => Err(e.to_string()),
        Err(_) => coggg_browser::settings::Settings::default()
            .resolve_input(to)
            .map_err(|e| e.to_string()),
    }
}

/// `coggg scrape [--read markdown|links|snapshot] [--at-once N]
/// [--wait MS] [--profile DIR] [--one-process] [--no-sandbox] ADDRESS...`:
/// each page as a line of JSON, in the order given.
pub fn run(args: &[String]) -> Result<(), String> {
    use coggg_browser::extensions::Json;
    let mut read = Read::Markdown;
    let mut at_once = 4;
    let mut wait = 0.0;
    let mut profile: Option<std::path::PathBuf> = None;
    let mut one_process = std::env::var_os("COGGG_ONE_PROCESS").is_some();
    let mut no_sandbox = std::env::var_os("COGGG_NO_SANDBOX").is_some();
    let mut urls = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let flag = args[i].clone();
        let mut value = || {
            i += 1;
            args.get(i)
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag.as_str() {
            "--read" => {
                let v = value()?;
                read = Read::named(&v).ok_or_else(|| format!("--read: no such thing as {v}"))?
            }
            "--at-once" => at_once = value()?.parse().map_err(|_| "--at-once wants a number")?,
            "--wait" => wait = value()?.parse().map_err(|_| "--wait wants milliseconds")?,
            "--profile" => profile = Some(value()?.into()),
            "--one-process" => one_process = true,
            "--no-sandbox" => no_sandbox = true,
            f if f.starts_with("--") => return Err(format!("coggg scrape: unknown option {f}")),
            _ => urls.push(flag.clone()),
        }
        i += 1;
    }
    if urls.is_empty() {
        return Err("coggg scrape: name at least one address".into());
    }
    if urls.len() > MOST_PAGES {
        return Err(format!(
            "coggg scrape: at most {MOST_PAGES} addresses at a time"
        ));
    }
    if !one_process {
        let exe = crate::room::host::Rooms::default_exe();
        crate::network::use_it(exe, no_sandbox);
    }
    let fetcher = match &profile {
        Some(d) => Fetcher::with_profile(d),
        None => Fetcher::new(),
    };
    for p in scrape(&fetcher, &urls, read, at_once, wait, (1280, 800)) {
        let (ok, text) = match p.text {
            Ok(t) => (true, t),
            Err(e) => (false, e),
        };
        let line = Json::Map(vec![
            ("asked".into(), Json::Text(p.asked)),
            ("url".into(), Json::Text(p.url)),
            ("title".into(), Json::Text(p.title)),
            ("ok".into(), Json::Bool(ok)),
            (if ok { "text" } else { "error" }.into(), Json::Text(text)),
        ]);
        println!("{line}");
    }
    Ok(())
}
