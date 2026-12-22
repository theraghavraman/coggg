//! Times each stage of the engine on a large generated page (or a file):
//! `cargo run --release -p cognet-engine --example bench [FILE.html]`.
//!
//! The generated page imitates a content site: 2,000 article cards with
//! nested markup and a style sheet of about 1,500 rules, most of which
//! match nothing (as with a framework's CSS).

use cognet_engine::{FixedMeasurer, StyledDocument};
use std::time::Instant;

fn generated() -> String {
    let mut css =
        String::from(":root { --accent: #2563eb; --gap: 12px; }\n* { box-sizing: border-box; }\n");
    for i in 0..1200 {
        css.push_str(&format!(
            ".u-{i} {{ margin: {}px; }}\n.c-{i} > .x a:hover {{ color: red; }}\n",
            i % 9
        ));
    }
    css.push_str(
        "article.card { display: flex; gap: var(--gap); padding: 12px; border: 1px solid #ddd; }\n\
         .card h2 { font-size: 1.25rem; margin: 0 0 4px; }\n\
         .card p:nth-child(2) { color: #444; }\n\
         .card .meta span + span::before { content: '·'; }\n\
         .card a[href^=\"https\"] { color: var(--accent); }\n\
         .tags li:not(:last-child) { margin-right: 6px; }\n\
         .tags { display: flex; list-style: none; padding: 0; }\n",
    );
    let mut body = String::new();
    for i in 0..2000 {
        body.push_str(&format!(
            "<article class=\"card u-{}\"><div class=\"body\"><h2><a href=\"https://example.com/{i}\">Story number {i}</a></h2>\
             <p class=\"meta\"><span>By Writer {}</span><span>{} min read</span></p>\
             <p>Some summary text for the story that runs to a couple of lines so the layout has words to break across lines.</p>\
             <ul class=\"tags\"><li>news</li><li>tech</li><li>world</li></ul></div></article>\n",
            i % 1200,
            i % 37,
            i % 15 + 1
        ));
    }
    format!("<!DOCTYPE html><html><head><style>{css}</style></head><body>{body}</body></html>")
}

fn main() {
    let html = match std::env::args().nth(1) {
        Some(path) => std::fs::read_to_string(&path).expect("read file"),
        None => generated(),
    };
    let t = Instant::now();
    let doc = cognet_engine::html::parse(&html);
    let parse = t.elapsed();
    let n = doc.nodes.len();
    let t = Instant::now();
    let styled = StyledDocument::new(
        doc,
        cognet_engine::style::sheet_sources(&cognet_engine::html::parse(&html))
            .into_iter()
            .filter_map(|s| match s {
                cognet_engine::style::SheetSource::StyleElement { index, text, .. } => {
                    Some(cognet_engine::style::style_element_sheet(index, &text))
                }
                _ => None,
            })
            .collect(),
    );
    let style = t.elapsed();
    let t = Instant::now();
    let r = styled.render(1280.0, &FixedMeasurer);
    let render = t.elapsed();
    let t = Instant::now();
    let _ = styled.render(1000.0, &FixedMeasurer);
    let resize = t.elapsed();
    println!(
        "nodes: {n}, display items: {}, page height: {:.0}px",
        r.display.items.len(),
        r.layout.height
    );
    println!("parse:            {:>8.1} ms", parse.as_secs_f64() * 1000.0);
    println!("style (cascade):  {:>8.1} ms", style.as_secs_f64() * 1000.0);
    println!(
        "layout + paint:   {:>8.1} ms",
        render.as_secs_f64() * 1000.0
    );
    println!(
        "resize re-render: {:>8.1} ms",
        resize.as_secs_f64() * 1000.0
    );
}
