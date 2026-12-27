//! What one small change of a large page costs, stage by stage:
//! `cargo run --release -p coggg-engine --example change [FILE.html]`.

use coggg_engine::dom::{NodeData, NodeId};
use coggg_engine::{display, layout, FixedMeasurer, StyledDocument};
use std::time::Instant;

/// A list of stories, 40,000 nodes in all.
fn generated() -> String {
    let mut css = String::from("body { margin: 0 } .row { display: flex; gap: 8px; padding: 6px } .row p { flex: 1; margin: 0 } .row a:hover { color: red } .on { color: blue }");
    for i in 0..600 {
        css.push_str(&format!(".u-{i} .x {{ margin: {}px }}\n", i % 9));
    }
    let mut body = String::new();
    for i in 0..3300 {
        body.push_str(&format!(
            "<div class=\"row\" id=r{i}><b>{i}</b><p>Some words of story {i} that go on <i>for a bit</i> longer.</p><a href=#{i}>open</a><span class=n>note</span></div>"
        ));
    }
    format!("<!DOCTYPE html><html><head><style>{css}</style></head><body>{body}</body></html>")
}

fn main() {
    let html = match std::env::args().nth(1) {
        Some(path) => std::fs::read_to_string(&path).expect("read file"),
        None => generated(),
    };
    let mut page = StyledDocument::from_html(&html);
    println!("nodes: {}", page.doc.nodes.len());
    let texts: Vec<NodeId> = (page.doc.descendants(page.doc.root()).into_iter())
        .filter(|n| matches!(&page.doc.node(*n).data, NodeData::Text(t) if t.trim().len() > 2))
        .filter(|n| {
            page.doc
                .parent(*n)
                .is_some_and(|p| page.styles.get(p).is_some())
        })
        .collect();
    let m = FixedMeasurer;
    let mut last = page.render(1280.0, &m);
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    let mut sums = [0.0f64; 5];
    const TIMES: usize = 20;
    for i in 0..TIMES {
        let n = texts[(i * 7919 + 200) % texts.len()];
        page.doc.set_text(n, &format!("word {i}"));
        let t = Instant::now();
        page.restyle();
        sums[0] += ms(t);
        let t = Instant::now();
        let r = page.render(1280.0, &m);
        sums[1] += ms(t);
        let t = Instant::now();
        let l = layout::layout_document(
            &page.doc,
            &r.styles,
            (1280.0, 800.0),
            &m,
            &Default::default(),
        );
        sums[2] += ms(t);
        let t = Instant::now();
        let d = display::build_display_list(&page.doc, &r.styles, &l);
        sums[3] += ms(t);
        std::hint::black_box(d);
        let t = Instant::now();
        std::hint::black_box(coggg_engine::textmap::TextMap::build(&r.layout));
        sums[4] += ms(t);
        last = r;
    }
    let names = [
        "restyle",
        "render",
        "whole layout",
        "whole paint list",
        "text map",
    ];
    for (n, s) in names.iter().zip(sums) {
        println!("{n:<18}{:>8.2} ms", s / TIMES as f64);
    }
    println!("height {}", last.layout.height);
}
