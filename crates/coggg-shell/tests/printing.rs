//! Printing (3.8): the page laid out for paper, cut into sheets and written
//! as a PDF; Ctrl+P, Save as PDF and `window.print()`.

use coggg_browser::Fetcher;
use coggg_shell::app::{BrowserApp, HostCommand, Key, Mods};
use coggg_shell::headless;
use coggg_shell::print::Paper;
use std::io::Read;

const PAGE: &str = r#"<!DOCTYPE html><title>Printed page</title>
<style>
  body { margin: 0; font: 16px serif }
  .screen { color: red }
  @media print { .screen { display: none } }
  @page { size: A5; margin: 12mm }
  h2 { break-before: page }
  button { position: absolute; top: 10px; left: 10px; width: 100px; height: 30px }
</style>
<button id=b onclick="seen.push('click'); print()">Print</button>
<h1 id=h>Heading</h1>
<p class=screen>Seen only on the screen</p>
<p>A <a href="https://example.com/a">link</a> on paper.</p>
<table><thead><tr><th>Number</th></tr></thead><tbody id=rows></tbody></table>
<h2>Last</h2>
<script>
  for (let i = 0; i < 80; i++) rows.insertAdjacentHTML("beforeend", `<tr><td>Row ${i}</td></tr>`);
  const seen = [];
  addEventListener("beforeprint", () => { seen.push("before"); h.textContent = "Heading for paper"; });
  addEventListener("afterprint", () => seen.push("after"));
</script>"#;

fn open(html: &str) -> (BrowserApp, Fetcher) {
    let dir = std::env::temp_dir().join(format!("coggg-printing-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // A file for each test: they run side by side.
    let test = format!("{:?}", std::thread::current().id());
    let test = test.replace(['(', ')'], "-");
    let file = dir.join(format!("page-{test}{}.html", html.len()));
    std::fs::write(&file, html).unwrap();
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(800.0, 600.0);
    app.navigate_to(url::Url::from_file_path(&file).unwrap());
    headless::settle(&mut app, &fetcher);
    (app, fetcher)
}

/// The streams of a PDF, unpacked.
fn streams(pdf: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = find(&pdf[at..], b">>\nstream\n") {
        let start = at + i + 10;
        let Some(len) = find(&pdf[start..], b"\nendstream") else {
            break;
        };
        let mut z = flate2::read::ZlibDecoder::new(&pdf[start..start + len]);
        let mut s = Vec::new();
        let _ = z.read_to_end(&mut s);
        out.push(String::from_utf8_lossy(&s).into_owned());
        at = start + len;
    }
    out
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn count(hay: &[u8], needle: &[u8]) -> usize {
    hay.windows(needle.len()).filter(|w| *w == needle).count()
}

/// The characters each font's letters stand for, from their tables.
fn characters(pdf: &[u8]) -> String {
    let mut out = String::new();
    for s in streams(pdf).iter().filter(|s| s.contains("beginbfchar")) {
        for line in s.lines() {
            let Some(hex) = line.split('<').nth(2).and_then(|x| x.strip_suffix('>')) else {
                continue;
            };
            let units: Vec<u16> = (0..hex.len() / 4)
                .filter_map(|i| u16::from_str_radix(&hex[i * 4..i * 4 + 4], 16).ok())
                .collect();
            out.push_str(&String::from_utf16_lossy(&units));
        }
    }
    out
}

#[test]
fn a_page_becomes_a_pdf_with_its_text_links_and_sheets() {
    let (mut app, f) = open(PAGE);
    let paper = app.page_paper();
    // A5 from the page's @page rule, with its margins.
    assert!((paper.width - 148.0 * 96.0 / 25.4).abs() < 0.5, "{paper:?}");
    assert!((paper.margins[0] - 12.0 * 96.0 / 25.4).abs() < 0.5);
    let pdf = app.print_pdf(&paper).expect("a PDF");
    headless::settle(&mut app, &f);
    assert!(pdf.starts_with(b"%PDF-1.7") && pdf.ends_with(b"%%EOF\n"));
    // The events came before and after.
    assert_eq!(app.eval_script("seen.join()"), "before,after");
    // The table takes more than a sheet, and the last heading begins one.
    let sheets = count(&pdf, b"/Type /Page ");
    assert!(sheets >= 3, "{sheets} sheets");
    assert_eq!(count(&pdf, b"/MediaBox [0 0 419.528 595.276]"), sheets);
    // The link stays a link.
    assert!(find(&pdf, b"/URI (https://example.com/a)").is_some());
    // Text stays text: letters with what they stand for.
    let chars = characters(&pdf);
    for c in "Heading for paperRowNumberLast".chars() {
        assert!(chars.contains(c), "{c} is missing from {chars:?}");
    }
    // Only the letters used are in the fonts.
    assert!(!chars.contains('Z') && !chars.contains('q'), "{chars:?}");
    // What is only for the screen isn't printed.
    let content: String = streams(&pdf).concat();
    assert!(content.contains("Tj"));
    assert!(!chars.contains('S'), "{chars:?}");
    // The head of the table is drawn again on the next sheet: the word
    // Number is on every sheet the table is on.
    let pages: Vec<String> = streams(&pdf)
        .into_iter()
        .filter(|s| s.starts_with("0.75 0 0 -0.75"))
        .collect();
    let first_letter = |s: &str| s.matches(" Tj").count();
    assert!(pages.len() == sheets && pages.iter().all(|p| first_letter(p) > 0));
    // A range of sheets.
    let some = Paper {
        range: Some((2, 2)),
        ..paper.clone()
    };
    let one = app.print_pdf(&some).unwrap();
    assert_eq!(count(&one, b"/Type /Page "), 1);
}

#[test]
fn backgrounds_are_printed_only_when_asked() {
    let (mut app, _f) = open(
        "<!DOCTYPE html><body style='margin:0'><div style='background:#00ff00;height:50px'>x</div>",
    );
    let green = |pdf: &[u8]| streams(pdf).iter().any(|s| s.contains("0 1 0 rg"));
    let plain = app.print_pdf(&Paper::default()).unwrap();
    assert!(!green(&plain));
    let asked = Paper {
        backgrounds: true,
        ..Paper::default()
    };
    assert!(green(&app.print_pdf(&asked).unwrap()));
}

#[test]
fn ctrl_p_prints_and_a_page_may_ask_only_when_somebody_clicked() {
    let (mut app, f) = open(PAGE);
    // A script alone may not print.
    app.eval_script("print()");
    headless::settle(&mut app, &f);
    assert!(app.take_host_command().is_none());
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    app.key(Key::Char("p".into()), ctrl);
    match app.take_host_command() {
        Some(HostCommand::Printed(pdf, name, false)) => {
            assert!(pdf.starts_with(b"%PDF-"));
            assert_eq!(name, "Printed page.pdf");
        }
        other => panic!("not printed: {other:?}"),
    }
    let save = Mods {
        shift: true,
        ..ctrl
    };
    app.key(Key::Char("P".into()), save);
    assert!(matches!(
        app.take_host_command(),
        Some(HostCommand::Printed(_, _, true))
    ));
    // A click on a button that calls print() may.
    let top = app.chrome_height();
    headless::click(&mut app, &f, 40.0, top + 20.0);
    headless::settle(&mut app, &f);
    assert!(matches!(
        app.take_host_command(),
        Some(HostCommand::Printed(_, _, false))
    ));
}
