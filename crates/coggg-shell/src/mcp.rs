//! `coggg mcp` (5.4): CoGgg as a Model Context Protocol server, so AI
//! agents can browse with it. It speaks JSON-RPC 2.0 over standard input
//! and output, a message a line, and keeps one page open between calls,
//! with no window: the same headless browser as `--screenshot`.
//!
//! The tools read the page through its accessibility tree (see
//! `crate::app::agent`): a snapshot gives each part a reference such as
//! `e12`, which `click`, `type` and `hover` take.

use crate::app::agent::{parse_reference, reference};
use crate::app::BrowserApp;
use crate::headless;
use crate::scrape::{self, address};
use coggg_browser::extensions::Json;
use coggg_browser::Fetcher;
use std::io::{BufRead, Write};

/// The versions of the protocol this server knows, newest last.
const VERSIONS: [&str; 3] = ["2024-11-05", "2025-03-26", "2025-06-18"];
/// The most a snapshot or Markdown says unless asked for more.
const MOST: usize = 50_000;

/// How the server is started: `coggg mcp [--profile DIR] [--size WxH]
/// [--no-js] [--download-dir DIR] [--one-process] [--no-sandbox]`.
pub fn serve(args: &[String]) -> Result<(), String> {
    let mut profile: Option<std::path::PathBuf> = None;
    let mut downloads: Option<std::path::PathBuf> = None;
    let mut size = (1280u32, 800u32);
    let mut no_js = false;
    let mut one_process = std::env::var_os("COGGG_ONE_PROCESS").is_some();
    let mut no_sandbox = std::env::var_os("COGGG_NO_SANDBOX").is_some();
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
            "--profile" => profile = Some(value()?.into()),
            "--download-dir" => downloads = Some(value()?.into()),
            "--size" => size = parse_size(&value()?)?,
            "--no-js" => no_js = true,
            "--one-process" => one_process = true,
            "--no-sandbox" => no_sandbox = true,
            other => return Err(format!("coggg mcp: unknown option {other}")),
        }
        i += 1;
    }
    // Only the protocol goes to standard output: what else would print
    // there goes to standard error.
    let out = protocol_out();
    if !one_process {
        let exe = crate::room::host::Rooms::default_exe();
        crate::network::use_it(exe, no_sandbox);
    }
    let fetcher = match &profile {
        Some(d) => Fetcher::with_profile(d),
        None => Fetcher::new(),
    };
    fetcher.set_download_dir(downloads);
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    if no_js {
        app.force_no_javascript();
    }
    app.set_size(size.0 as f32, size.1 as f32);
    let mut server = Server {
        app,
        fetcher,
        size,
        out,
    };
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let answer = match Json::parse(&line) {
            Ok(Json::List(all)) => {
                let answers: Vec<Json> = all.iter().filter_map(|m| server.message(m)).collect();
                (!answers.is_empty()).then_some(Json::List(answers))
            }
            Ok(m) => server.message(&m),
            Err(e) => Some(failure(Json::Null, -32700, &format!("not JSON: {e}"))),
        };
        if let Some(a) = answer {
            server.send(&a)?;
        }
    }
    Ok(())
}

fn parse_size(v: &str) -> Result<(u32, u32), String> {
    let (w, h) = v.split_once('x').ok_or("--size wants WxH")?;
    let n = |s: &str| {
        s.trim()
            .parse::<u32>()
            .map_err(|_| "bad --size".to_string())
    };
    Ok((n(w)?.clamp(200, 8000), n(h)?.clamp(200, 8000)))
}

/// Where the protocol is written. On Unix the real standard output is
/// kept for it and standard output then goes to standard error, so that
/// nothing else, here or in a process started from here, can spoil it.
fn protocol_out() -> Box<dyn Write> {
    #[cfg(unix)]
    {
        use std::os::fd::FromRawFd;
        // SAFETY: plain descriptor calls; the new descriptor is owned by
        // the file made from it.
        unsafe {
            let kept = libc::dup(1);
            if kept >= 0 && libc::dup2(2, 1) >= 0 {
                return Box::new(std::fs::File::from_raw_fd(kept));
            }
        }
    }
    Box::new(std::io::stdout())
}

struct Server {
    app: BrowserApp,
    fetcher: Fetcher,
    size: (u32, u32),
    out: Box<dyn Write>,
}

fn map(pairs: Vec<(&str, Json)>) -> Json {
    Json::Map(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn text(t: impl Into<String>) -> Json {
    Json::Text(t.into())
}

fn answer(id: Json, result: Json) -> Json {
    map(vec![
        ("jsonrpc", text("2.0")),
        ("id", id),
        ("result", result),
    ])
}

fn failure(id: Json, code: i32, message: &str) -> Json {
    map(vec![
        ("jsonrpc", text("2.0")),
        ("id", id),
        (
            "error",
            map(vec![
                ("code", Json::Number(code as f64)),
                ("message", text(message)),
            ]),
        ),
    ])
}

/// What a tool gives back.
enum Said {
    Text(String),
    Image(Vec<u8>, String),
}

impl Server {
    fn send(&mut self, m: &Json) -> Result<(), String> {
        writeln!(self.out, "{m}").map_err(|e| e.to_string())?;
        self.out.flush().map_err(|e| e.to_string())
    }

    /// The answer to one message, or none for a notification.
    fn message(&mut self, m: &Json) -> Option<Json> {
        let id = m.get("id").clone();
        let method = m.get("method").text().unwrap_or("");
        // A notification has no id; an answer from the client has no
        // method. Neither is answered.
        let asked = m.map().iter().any(|(k, _)| k == "id");
        if !asked || method.is_empty() {
            return None;
        }
        let params = m.get("params");
        Some(match method {
            "initialize" => {
                let asked = params.get("protocolVersion").text().unwrap_or("");
                let version = if VERSIONS.contains(&asked) {
                    asked
                } else {
                    VERSIONS[VERSIONS.len() - 1]
                };
                answer(
                    id,
                    map(vec![
                        ("protocolVersion", text(version)),
                        (
                            "capabilities",
                            map(vec![("tools", map(vec![("listChanged", false.into())]))]),
                        ),
                        (
                            "serverInfo",
                            map(vec![
                                ("name", text("coggg")),
                                ("title", text("CoGgg")),
                                ("version", text(env!("CARGO_PKG_VERSION"))),
                            ]),
                        ),
                        ("instructions", text(INSTRUCTIONS)),
                    ]),
                )
            }
            "ping" => answer(id, map(vec![])),
            "tools/list" => answer(id, map(vec![("tools", tools())])),
            "tools/call" => {
                let name = params.get("name").text().unwrap_or("");
                let args = params.get("arguments");
                let (said, wrong) = match self.call(name, args) {
                    Ok(s) => (s, false),
                    Err(e) => (Said::Text(e), true),
                };
                let content = match said {
                    Said::Text(t) => map(vec![("type", text("text")), ("text", text(t))]),
                    Said::Image(png, note) => {
                        return Some(answer(
                            id,
                            map(vec![
                                (
                                    "content",
                                    Json::List(vec![
                                        map(vec![
                                            ("type", text("image")),
                                            ("data", text(coggg_browser::socket::base64(&png))),
                                            ("mimeType", text("image/png")),
                                        ]),
                                        map(vec![("type", text("text")), ("text", text(note))]),
                                    ]),
                                ),
                                ("isError", false.into()),
                            ]),
                        ))
                    }
                };
                answer(
                    id,
                    map(vec![
                        ("content", Json::List(vec![content])),
                        ("isError", wrong.into()),
                    ]),
                )
            }
            "resources/list" => answer(id, map(vec![("resources", Json::List(vec![]))])),
            "prompts/list" => answer(id, map(vec![("prompts", Json::List(vec![]))])),
            _ => failure(id, -32601, &format!("no method {method}")),
        })
    }

    fn settle(&mut self) {
        headless::settle(&mut self.app, &self.fetcher);
    }

    /// Where the page is now, after an action.
    fn state(&mut self, done: &str) -> String {
        let url = self
            .app
            .current_url()
            .map(|u| u.to_string())
            .unwrap_or_else(|| "(no page)".into());
        let title = self.app.page_title().unwrap_or_default();
        format!("{done}\nURL: {url}\nTitle: {title}")
    }

    fn need_page(&self) -> Result<(), String> {
        match self.app.current_url() {
            Some(_) => Ok(()),
            None => Err("No page is open yet: call navigate first.".into()),
        }
    }

    /// The window point of the part named by `ref` or `selector`.
    fn point(&mut self, args: &Json) -> Result<(f32, f32, String), String> {
        self.need_page()?;
        if let Some(r) = args.get("ref").text() {
            let id = parse_reference(r).ok_or_else(|| format!("{r} is not a reference"))?;
            if !self.app.agent_has(id) {
                return Err(format!(
                    "There is no {r} on the page now: take a new snapshot."
                ));
            }
            return match self.app.agent_point(id) {
                Some((x, y)) => Ok((x, y, reference(id))),
                None => Err(format!("{r} is not shown, so it can't be reached")),
            };
        }
        if let Some(s) = args.get("selector").text() {
            return match self.app.point_of(s) {
                Some((x, y)) => Ok((x, y, s.to_string())),
                None => Err(format!("nothing shown matches {s}")),
            };
        }
        Err("give ref (from a snapshot) or selector".into())
    }

    fn call(&mut self, name: &str, args: &Json) -> Result<Said, String> {
        let app = &mut self.app;
        match name {
            "navigate" => {
                let to = args.get("url").text().ok_or("url is missing")?;
                let url = address(to)?;
                app.navigate_to(url);
                self.settle();
                let status = self.app.status_text();
                let now = self.app.current_url().map(|u| u.to_string());
                let mut s = match self.app.page_error() {
                    Some(e) => self.state(&format!("The page could not be opened: {e}")),
                    None => self.state("Opened."),
                };
                if !status.trim().is_empty() && Some(status.trim()) != now.as_deref() {
                    s.push_str(&format!("\nStatus: {status}"));
                }
                Ok(Said::Text(s))
            }
            "back" | "forward" | "reload" => {
                self.need_page()?;
                use crate::app::Button;
                let b = match name {
                    "back" => Button::Back,
                    "forward" => Button::Forward,
                    _ => Button::Reload,
                };
                self.app.press(b);
                self.settle();
                Ok(Said::Text(self.state("Done.")))
            }
            "snapshot" => {
                self.need_page()?;
                let most = limit(args);
                let snap = self
                    .app
                    .agent_snapshot()
                    .ok_or("the page has no parts yet")?;
                let head = self.state("Snapshot of the page:");
                Ok(Said::Text(format!("{head}\n\n{}", cut(&snap, most))))
            }
            "markdown" => {
                self.need_page()?;
                let most = limit(args);
                let md = self
                    .app
                    .agent_markdown()
                    .ok_or("the page has no parts yet")?;
                Ok(Said::Text(cut(&md, most)))
            }
            "links" => {
                self.need_page()?;
                let links = self.app.agent_links();
                if links.is_empty() {
                    return Ok(Said::Text("The page shows no links.".into()));
                }
                let lines: Vec<String> = links
                    .iter()
                    .map(|(t, u)| format!("- [{}]({u})", t.replace(['[', ']'], "")))
                    .collect();
                Ok(Said::Text(format!(
                    "{} links:\n{}",
                    links.len(),
                    lines.join("\n")
                )))
            }
            "click" => {
                let twice = args.get("double").flag().unwrap_or(false);
                // A part with no box of its own is clicked as a screen
                // reader would.
                let by_ref = args.get("ref").text().and_then(parse_reference);
                let at = match self.point(args) {
                    Ok(p) => p,
                    Err(e) => match by_ref {
                        Some(id) if self.app.agent_has(id) => {
                            self.app.agent_press(id);
                            self.settle();
                            return Ok(Said::Text(self.state(&format!(
                                "Clicked {} (it has no box, so without the mouse).",
                                reference(id)
                            ))));
                        }
                        _ => return Err(e),
                    },
                };
                headless::click(&mut self.app, &self.fetcher, at.0, at.1);
                if twice {
                    headless::click(&mut self.app, &self.fetcher, at.0, at.1);
                }
                self.settle();
                Ok(Said::Text(self.state(&format!("Clicked {}.", at.2))))
            }
            "hover" => {
                let at = self.point(args)?;
                self.app.mouse_move(at.0, at.1);
                self.settle();
                Ok(Said::Text(
                    self.state(&format!("The mouse is over {}.", at.2)),
                ))
            }
            "type" => {
                let words = args
                    .get("text")
                    .text()
                    .ok_or("text is missing")?
                    .to_string();
                let submit = args.get("submit").flag().unwrap_or(false);
                let by_ref = args.get("ref").text().and_then(parse_reference);
                match by_ref {
                    Some(id) => {
                        self.need_page()?;
                        if !self.app.agent_has(id) {
                            return Err(format!(
                                "There is no {} on the page now: take a new snapshot.",
                                reference(id)
                            ));
                        }
                        self.app.agent_focus(id);
                        self.app.agent_fill(id, &words);
                        self.settle();
                    }
                    None if args.get("selector").text().is_some() => {
                        let at = self.point(args)?;
                        headless::click(&mut self.app, &self.fetcher, at.0, at.1);
                        headless::type_text(&mut self.app, &self.fetcher, &words);
                    }
                    // What has the keyboard.
                    None => {
                        self.need_page()?;
                        headless::type_text(&mut self.app, &self.fetcher, &words);
                    }
                }
                if submit {
                    headless::press_key(&mut self.app, &self.fetcher, "Enter")?;
                }
                self.settle();
                Ok(Said::Text(self.state("Typed.")))
            }
            "press_key" => {
                self.need_page()?;
                let key = args.get("key").text().ok_or("key is missing")?.to_string();
                headless::press_key(&mut self.app, &self.fetcher, &key)?;
                self.settle();
                Ok(Said::Text(self.state(&format!("Pressed {key}."))))
            }
            "scroll" => {
                self.need_page()?;
                let px = args.get("pixels").number().ok_or("pixels is missing")?;
                self.app.scroll_by(px as f32);
                self.settle();
                Ok(Said::Text(self.state(&format!("Scrolled by {px} pixels."))))
            }
            "wait" => {
                let ms = args
                    .get("ms")
                    .number()
                    .unwrap_or(1000.0)
                    .clamp(0.0, 60_000.0);
                headless::wait(&mut self.app, &self.fetcher, ms);
                self.settle();
                Ok(Said::Text(
                    self.state(&format!("Waited {ms} ms of page time.")),
                ))
            }
            "resize" => {
                let w = args.get("width").number().ok_or("width is missing")?;
                let h = args.get("height").number().ok_or("height is missing")?;
                self.size = (w.clamp(200.0, 8000.0) as u32, h.clamp(200.0, 8000.0) as u32);
                self.app.set_size(self.size.0 as f32, self.size.1 as f32);
                self.settle();
                Ok(Said::Text(format!(
                    "The window is {}x{}.",
                    self.size.0, self.size.1
                )))
            }
            "screenshot" => {
                self.need_page()?;
                let whole = args.get("whole_window").flag().unwrap_or(false);
                let canvas = headless::frame(&mut self.app, self.size.0, self.size.1);
                let pixmap = if whole {
                    canvas.pixmap
                } else {
                    let r = self.app.page_rect();
                    let rect = tiny_skia::IntRect::from_xywh(
                        r.x.max(0.0) as i32,
                        r.y.max(0.0) as i32,
                        r.width.max(1.0) as u32,
                        r.height.max(1.0) as u32,
                    );
                    match rect.and_then(|rect| canvas.pixmap.clone_rect(rect)) {
                        Some(p) => p,
                        None => canvas.pixmap,
                    }
                };
                let png = pixmap.encode_png().map_err(|e| e.to_string())?;
                let note = format!("{}x{} PNG", pixmap.width(), pixmap.height());
                Ok(Said::Image(png, note))
            }
            "pdf" => {
                self.need_page()?;
                let path = match args.get("path").text() {
                    Some(p) => std::path::PathBuf::from(p),
                    None => std::env::temp_dir().join(format!(
                        "coggg-{}-{}.pdf",
                        std::process::id(),
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis())
                            .unwrap_or(0)
                    )),
                };
                let mut paper = self.app.page_paper();
                paper.backgrounds = args.get("backgrounds").flag().unwrap_or(false);
                let pdf = self
                    .app
                    .print_pdf(&paper)
                    .ok_or("there is no page to print")?;
                std::fs::write(&path, &pdf)
                    .map_err(|e| format!("writing {}: {e}", path.display()))?;
                self.settle();
                Ok(Said::Text(format!(
                    "Saved the page as a PDF of {} bytes: {}",
                    pdf.len(),
                    path.display()
                )))
            }
            "evaluate" => {
                self.need_page()?;
                let code = args.get("script").text().ok_or("script is missing")?;
                let wrapped = format!(
                    "(function(){{var r=(0,eval)({});if(typeof r==='string')return r;\
                     if(r===undefined)return 'undefined';\
                     try{{var j=JSON.stringify(r);return j===undefined?String(r):j}}\
                     catch(e){{return String(r)}}}})()",
                    Json::Text(code.to_string())
                );
                let before = self.app.script_console().1.len();
                let got = self.app.eval_script(&wrapped);
                self.settle();
                let errors = self.app.script_console().1;
                if errors.len() > before {
                    return Err(errors[before..].join("\n"));
                }
                Ok(Said::Text(got))
            }
            "scrape" => {
                let urls: Vec<String> = args.get("urls").texts();
                if urls.is_empty() {
                    return Err("urls is missing: give a list of addresses".into());
                }
                if urls.len() > scrape::MOST_PAGES {
                    return Err(format!(
                        "at most {} addresses at a time",
                        scrape::MOST_PAGES
                    ));
                }
                let what = args.get("read").text().unwrap_or("markdown");
                let read = scrape::Read::named(what)
                    .ok_or_else(|| format!("read is markdown, links or snapshot, not {what}"))?;
                let at_once = args.get("at_once").number().unwrap_or(4.0) as usize;
                let wait = args
                    .get("wait")
                    .number()
                    .unwrap_or(0.0)
                    .clamp(0.0, 30_000.0);
                let each = args
                    .get("max_chars_each")
                    .number()
                    .map(|n| n.max(500.0) as usize)
                    .unwrap_or(MOST / urls.len().max(1))
                    .max(2000);
                let pages = scrape::scrape(&self.fetcher, &urls, read, at_once, wait, self.size);
                let read_ok = pages.iter().filter(|p| p.text.is_ok()).count();
                let mut out = format!("Read {read_ok} of {} pages.\n", pages.len());
                for (n, p) in pages.iter().enumerate() {
                    out.push_str(&format!("\n## {}. {}\nURL: {}\n", n + 1, p.title, p.url));
                    match &p.text {
                        Ok(t) => out.push_str(&format!("\n{}\n", cut(t, each))),
                        Err(e) => out.push_str(&format!("Not read: {e}\n")),
                    }
                }
                Ok(Said::Text(out))
            }
            "console" => {
                let (log, errors) = self.app.script_console();
                let mut lines: Vec<String> = log.iter().map(|l| format!("log: {l}")).collect();
                lines.extend(errors.iter().map(|e| format!("error: {e}")));
                if lines.is_empty() {
                    return Ok(Said::Text("The console is empty.".into()));
                }
                Ok(Said::Text(lines.join("\n")))
            }
            _ => Err(format!("there is no tool {name}")),
        }
    }
}

fn limit(args: &Json) -> usize {
    args.get("max_chars")
        .number()
        .map(|n| n.max(1000.0) as usize)
        .unwrap_or(MOST)
}

/// At most `most` characters, saying so when cut.
fn cut(t: &str, most: usize) -> String {
    match t.char_indices().nth(most) {
        Some((at, _)) => format!(
            "{}\n\n[Cut at {most} characters of {}. Ask again with a larger max_chars for more.]",
            &t[..at],
            t.chars().count()
        ),
        None => t.to_string(),
    }
}

const INSTRUCTIONS: &str = "CoGgg is a web browser with its own engine. Open a page with \
navigate, then read it with snapshot (its parts, each with a ref such as e12), markdown \
or links. Act with click, type, hover and press_key, giving a ref from the latest \
snapshot or a CSS selector. Take a new snapshot after the page changes, since refs \
can change.";

/// The tools, with what each takes.
fn tools() -> Json {
    let s = |kind: &str, about: &str| map(vec![("type", text(kind)), ("description", text(about))]);
    let target = || {
        vec![
            (
                "ref",
                s(
                    "string",
                    "The part's ref from the latest snapshot, such as e12",
                ),
            ),
            (
                "selector",
                s("string", "A CSS selector, used when no ref is given"),
            ),
        ]
    };
    let tool = |name: &str, about: &str, props: Vec<(&str, Json)>, needed: &[&str], reads: bool| {
        map(vec![
            ("name", text(name)),
            ("description", text(about)),
            (
                "inputSchema",
                map(vec![
                    ("type", text("object")),
                    ("properties", map(props)),
                    (
                        "required",
                        Json::List(needed.iter().map(|n| text(*n)).collect()),
                    ),
                ]),
            ),
            ("annotations", map(vec![("readOnlyHint", reads.into())])),
        ])
    };
    let most = || {
        (
            "max_chars",
            s(
                "number",
                "The most characters to give back (50000 unless set)",
            ),
        )
    };
    let mut click = target();
    click.push(("double", s("boolean", "Click twice")));
    let mut typing = target();
    typing.push(("text", s("string", "What to type")));
    typing.push((
        "submit",
        s("boolean", "Press Enter afterwards, to send a form"),
    ));
    Json::List(vec![
        tool(
            "navigate",
            "Open an address (or a file path, or words to search for) in the browser.",
            vec![("url", s("string", "The address to open"))],
            &["url"],
            false,
        ),
        tool("back", "Go back in the page's history.", vec![], &[], false),
        tool("forward", "Go forward in the page's history.", vec![], &[], false),
        tool("reload", "Load the page again.", vec![], &[], false),
        tool(
            "snapshot",
            "The page's parts as an indented outline, read from its accessibility tree. \
             Each part has a ref (such as e12) for click, type and hover.",
            vec![most()],
            &[],
            true,
        ),
        tool(
            "markdown",
            "The page's text as Markdown: headings, paragraphs, links, lists, tables, quotes and code.",
            vec![most()],
            &[],
            true,
        ),
        tool(
            "links",
            "The links the page shows, with their text and full addresses.",
            vec![],
            &[],
            true,
        ),
        tool(
            "click",
            "Click a part of the page with the mouse.",
            click,
            &[],
            false,
        ),
        tool(
            "hover",
            "Move the mouse over a part of the page.",
            target(),
            &[],
            false,
        ),
        tool(
            "type",
            "Type into a field. With a ref, the field's text is set to text; with a selector, \
             the field is clicked and the keys are typed; with neither, the keys go to what \
             has the keyboard.",
            typing,
            &["text"],
            false,
        ),
        tool(
            "press_key",
            "Press a key: Enter, Tab, Shift+Tab, Space, Escape, Up, Down, Left, Right, \
             Backspace, Delete, Home or End.",
            vec![("key", s("string", "The key's name"))],
            &["key"],
            false,
        ),
        tool(
            "scroll",
            "Scroll the page down (or up, with a negative number).",
            vec![("pixels", s("number", "How far, in pixels"))],
            &["pixels"],
            false,
        ),
        tool(
            "wait",
            "Let the page's timers run for a while (1000 ms unless set).",
            vec![("ms", s("number", "Milliseconds of the page's time"))],
            &[],
            true,
        ),
        tool(
            "resize",
            "Change the size of the window the page is shown in.",
            vec![
                ("width", s("number", "Width in pixels")),
                ("height", s("number", "Height in pixels")),
            ],
            &["width", "height"],
            false,
        ),
        tool(
            "screenshot",
            "A picture (PNG) of what the page shows now.",
            vec![(
                "whole_window",
                s("boolean", "Include the browser's own bar, not only the page"),
            )],
            &[],
            true,
        ),
        tool(
            "pdf",
            "Save the page as a PDF file and give its path.",
            vec![
                (
                    "path",
                    s("string", "Where to save it (a new file in the temporary folder unless set)"),
                ),
                ("backgrounds", s("boolean", "Print backgrounds too")),
            ],
            &[],
            false,
        ),
        tool(
            "evaluate",
            "Run JavaScript in the page and give back its value (as JSON when it is not text).",
            vec![("script", s("string", "The script; its last value is given back"))],
            &["script"],
            false,
        ),
        tool(
            "scrape",
            "Read many pages at once, each in a browser of its own, and give back each one's \
             Markdown (or links, or snapshot). The open page is not changed.",
            vec![
                ("urls", map(vec![
                    ("type", text("array")),
                    ("items", map(vec![("type", text("string"))])),
                    ("description", text("The addresses, at most 100")),
                ])),
                ("read", s("string", "markdown (unless set), links or snapshot")),
                ("at_once", s("number", "How many pages at the same time (4 unless set, at most 8)")),
                ("wait", s("number", "Milliseconds of each page's time to wait after it loads")),
                ("max_chars_each", s("number", "The most characters of each page")),
            ],
            &["urls"],
            true,
        ),
        tool(
            "console",
            "What the page's scripts wrote to the console, and their errors.",
            vec![],
            &[],
            true,
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_is_cut_and_says_so() {
        assert_eq!(cut("abc", 10), "abc");
        let c = cut(&"x".repeat(2000), 1000);
        assert!(c.starts_with(&"x".repeat(1000)));
        assert!(c.contains("Cut at 1000 characters of 2000"));
    }

    #[test]
    fn every_tool_says_what_it_takes() {
        let all = tools();
        assert!(all.list().len() >= 19);
        for t in all.list() {
            assert!(t.get("name").text().is_some());
            assert_eq!(t.at(&["inputSchema", "type"]).text(), Some("object"));
        }
    }
}
