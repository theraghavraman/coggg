//! What AI agents use (5.4): the page as text with references, as
//! Markdown and as links; acting by reference; `coggg mcp` and
//! `coggg scrape` as programs.

use coggg_browser::extensions::Json;
use coggg_browser::Fetcher;
use coggg_shell::app::agent::parse_reference;
use coggg_shell::app::BrowserApp;
use coggg_shell::headless;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use url::Url;

const PAGE: &str = r#"<!doctype html><html><head><title>Agent test</title></head><body>
<nav><a href="/home">Home</a> <a href="about.html">About us</a></nav>
<main><h1>Welcome</h1><p>Hello <b>world</b>, this is a <a href="https://example.com/x">test link</a>.</p>
<ul><li>One</li><li>Two <code>x=1</code></li></ul>
<table><tr><th>Name</th><th>Age</th></tr><tr><td>Ann</td><td>30</td></tr></table>
<form onsubmit="event.preventDefault(); document.getElementById('out').textContent='Hi '+document.getElementById('n').value">
<label>Name <input id="n" placeholder="your name"></label>
<label><input type="checkbox" id="c"> Agree</label>
<input type="password" id="pw" value="secret">
<button id="go">Send</button></form>
<p id="out">nothing yet</p>
<pre>line one
line two</pre>
<p hidden>Not shown</p>
</main></body></html>"#;

/// The page in a file of its own.
fn page_file(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("coggg-agents-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, PAGE).unwrap();
    p
}

fn opened() -> (BrowserApp, Fetcher) {
    let f = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(f.clone());
    app.set_size(1000.0, 700.0);
    app.navigate_to(Url::from_file_path(page_file("page.html")).unwrap());
    headless::settle(&mut app, &f);
    (app, f)
}

/// The reference of the first line of a snapshot that has `has`.
fn reference_of(snap: &str, has: &str) -> u64 {
    let line = snap.lines().find(|l| l.contains(has)).unwrap();
    let at = line.find("[ref=").unwrap() + 5;
    let end = line[at..].find(']').unwrap();
    parse_reference(&line[at..at + end]).unwrap()
}

#[test]
fn a_snapshot_names_each_part_with_a_reference() {
    let (mut app, _) = opened();
    let snap = app.agent_snapshot().unwrap();
    assert!(snap.starts_with("- document \"Agent test\""), "{snap}");
    assert!(snap.contains("- heading \"Welcome\" [ref=e"), "{snap}");
    assert!(snap.contains("[level=1]"), "{snap}");
    assert!(snap.contains("placeholder=\"your name\""), "{snap}");
    assert!(snap.contains("checkbox \"Agree\""), "{snap}");
    assert!(snap.contains("[unchecked]"), "{snap}");
    // A box to tick doesn't read as "on" in its label.
    assert!(!snap.contains("on Agree"), "{snap}");
    // A password reads as dots, and what is hidden is not there.
    assert!(!snap.contains("secret"), "{snap}");
    assert!(!snap.contains("Not shown"), "{snap}");
    // A link says its name once, not again as text in it.
    assert!(!snap.contains("- text: Home"), "{snap}");
}

#[test]
fn the_page_reads_as_markdown() {
    let (mut app, _) = opened();
    let md = app.agent_markdown().unwrap();
    for part in [
        "# Welcome",
        "Hello world, this is a [test link](https://example.com/x).",
        "- One\n- Two `x=1`",
        "| Name | Age |\n| --- | --- |\n| Ann | 30 |",
        "```\nline one\nline two\n```",
    ] {
        assert!(md.contains(part), "no {part:?} in:\n{md}");
    }
    assert!(!md.contains("Not shown"));
    assert!(!md.contains("Send"), "buttons are left out:\n{md}");
}

#[test]
fn links_are_full_addresses_each_once() {
    let (mut app, _) = opened();
    let links = app.agent_links();
    let page = Url::from_file_path(page_file("page.html")).unwrap();
    assert_eq!(
        links,
        vec![
            ("Home".to_string(), page.join("/home").unwrap().to_string()),
            (
                "About us".into(),
                page.join("about.html").unwrap().to_string()
            ),
            ("test link".into(), "https://example.com/x".into()),
        ]
    );
}

#[test]
fn parts_are_filled_and_clicked_by_reference() {
    let (mut app, f) = opened();
    let snap = app.agent_snapshot().unwrap();
    let name = reference_of(&snap, "textbox \"Name\"");
    let agree = reference_of(&snap, "checkbox \"Agree\"");
    let send = reference_of(&snap, "button \"Send\"");
    app.agent_focus(name);
    app.agent_fill(name, "Raghav");
    let (x, y) = app.agent_point(agree).unwrap();
    headless::click(&mut app, &f, x, y);
    let (x, y) = app.agent_point(send).unwrap();
    headless::click(&mut app, &f, x, y);
    headless::settle(&mut app, &f);
    let snap = app.agent_snapshot().unwrap();
    assert!(snap.contains("value=\"Raghav\""), "{snap}");
    assert!(
        snap.contains("checkbox \"Agree\"") && snap.contains("[checked]"),
        "{snap}"
    );
    assert!(snap.contains("Hi Raghav"), "{snap}");
}

/// Talk to `coggg mcp`: each message and its answer.
fn talk(messages: &[&str]) -> Vec<Json> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_coggg"))
        .args(["mcp", "--one-process"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for m in messages {
        writeln!(input, "{m}").unwrap();
    }
    drop(input);
    let out = BufReader::new(child.stdout.take().unwrap());
    let answers = out
        .lines()
        .map(|l| Json::parse(&l.unwrap()).unwrap())
        .collect();
    child.wait().unwrap();
    answers
}

fn said(answer: &Json) -> String {
    answer.at(&["result", "content"]).list()[0]
        .get("text")
        .text()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn coggg_mcp_answers_an_agent() {
    let page = page_file("mcp.html");
    let open = format!(
        r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"navigate","arguments":{{"url":{}}}}}}}"#,
        Json::Text(page.display().to_string())
    );
    let a = talk(&[
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        &open,
        r##"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"type","arguments":{"selector":"#n","text":"Ann","submit":true}}}"##,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"evaluate","arguments":{"script":"({out: document.getElementById('out').textContent})"}}}"#,
        r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"screenshot","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"click","arguments":{"ref":"e99999"}}}"#,
        r#"{"jsonrpc":"2.0","id":8,"method":"no/such/method"}"#,
    ]);
    // The notification has no answer.
    assert_eq!(a.len(), 8);
    assert_eq!(
        a[0].at(&["result", "protocolVersion"]).text(),
        Some("2025-06-18")
    );
    assert_eq!(
        a[0].at(&["result", "serverInfo", "name"]).text(),
        Some("coggg")
    );
    let tools: Vec<&str> = a[1]
        .at(&["result", "tools"])
        .list()
        .iter()
        .filter_map(|t| t.get("name").text())
        .collect();
    for t in [
        "navigate",
        "snapshot",
        "markdown",
        "links",
        "click",
        "type",
        "screenshot",
        "pdf",
        "evaluate",
        "scrape",
    ] {
        assert!(tools.contains(&t), "no tool {t}");
    }
    assert!(said(&a[2]).contains("Title: Agent test"), "{}", said(&a[2]));
    assert_eq!(said(&a[4]), r#"{"out":"Hi Ann"}"#);
    let picture = &a[5].at(&["result", "content"]).list()[0];
    assert_eq!(picture.get("mimeType").text(), Some("image/png"));
    assert!(picture
        .get("data")
        .text()
        .unwrap()
        .starts_with("iVBORw0KGgo"));
    assert_eq!(a[6].at(&["result", "isError"]).flag(), Some(true));
    assert_eq!(a[7].at(&["error", "code"]).number(), Some(-32601.0));
}

#[test]
fn coggg_scrape_reads_pages_at_once() {
    let page = page_file("scrape.html");
    let out = Command::new(env!("CARGO_BIN_EXE_coggg"))
        .args(["scrape", "--one-process", "--at-once", "2"])
        .arg(&page)
        .arg(&page)
        .arg("file:///no/such/file.html")
        .stderr(Stdio::null())
        .output()
        .unwrap();
    let lines: Vec<Json> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| Json::parse(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 3);
    for l in &lines[..2] {
        assert_eq!(l.get("title").text(), Some("Agent test"));
        assert!(l.get("text").text().unwrap().contains("# Welcome"));
    }
    assert_eq!(lines[2].get("ok").flag(), Some(false));
}
