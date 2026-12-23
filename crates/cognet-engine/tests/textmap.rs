//! Page text for selection and copy. `FixedMeasurer` makes every character
//! 0.5 × font-size wide (8px at 16px), so positions are exact.

use cognet_engine::image::{ImageEntry, ImageFormat, ImageSet, ImageStatus, RgbaImage};
use cognet_engine::textmap::{TextMap, TextPos};
use cognet_engine::{FixedMeasurer, Rendering, StyledDocument};
use std::sync::Arc;

const RESET: &str = "body { margin: 0 } p { margin: 0 0 16px 0 } pre { margin: 0 }";

fn render(body: &str, width: f32) -> (StyledDocument, Rendering) {
    let s = StyledDocument::from_html(&format!("<style>{RESET}</style>{body}"));
    let r = s.render(width, &FixedMeasurer);
    (s, r)
}

fn all_text(r: &Rendering) -> String {
    let m = TextMap::build(&r.layout);
    let (a, b) = m.all().unwrap();
    m.text(a, b)
}

/// The position at the start of `needle` in the page text.
fn pos_of(m: &TextMap, needle: &str) -> TextPos {
    for run in &m.runs {
        let t = run.text();
        if let Some(byte) = t.find(needle) {
            return TextPos {
                key: run.key,
                offset: t[..byte].chars().count(),
            };
        }
    }
    panic!("{needle:?} not on the page");
}

fn after(p: TextPos, n: usize) -> TextPos {
    TextPos {
        key: p.key,
        offset: p.offset + n,
    }
}

#[test]
fn formatted_text_copies_as_one_line() {
    let (_, r) = render(
        "<p>Plain <strong>bold</strong> <em>italic</em> <code>code</code> <a href=x>link</a> end.</p>",
        800.0,
    );
    assert_eq!(all_text(&r), "Plain bold italic code link end.");
    // Highlight rects cover each formatted piece.
    let m = TextMap::build(&r.layout);
    let a = pos_of(&m, "bold");
    let b = after(pos_of(&m, "link"), 4);
    assert_eq!(m.text(a, b), "bold italic code link");
    assert_eq!(m.text(b, a), "bold italic code link", "either direction");
    let rects = m.rects(a, b, &FixedMeasurer);
    assert!(rects.len() >= 4);
    assert_eq!(rects[0].x, 6.0 * 8.0); // after "Plain "
}

#[test]
fn wrapped_lines_join_with_single_spaces_and_survive_a_resize() {
    let body = "<p>one two three four five six seven eight nine ten</p>";
    let (s, narrow) = render(body, 80.0); // 10 chars a line
    let p = s.doc.find_first("p").unwrap();
    assert!(narrow.layout.find(p).unwrap().lines.len() >= 4);
    assert_eq!(
        all_text(&narrow),
        "one two three four five six seven eight nine ten"
    );
    // A selection made in the narrow layout covers the same words after
    // the window widens.
    let m = TextMap::build(&narrow.layout);
    let a = pos_of(&m, "three");
    let b = after(pos_of(&m, "seven"), 5);
    assert_eq!(m.text(a, b), "three four five six seven");
    let narrow_rects = m.rects(a, b, &FixedMeasurer);
    assert!(narrow_rects.len() >= 3, "one rect per line");
    let wide = s.render(800.0, &FixedMeasurer);
    let m2 = TextMap::build(&wide.layout);
    assert_eq!(m2.text(a, b), "three four five six seven");
    let wide_rects = m2.rects(a, b, &FixedMeasurer);
    assert_eq!(wide_rects.len(), 1);
    assert_eq!(wide_rects[0].x, 8.0 * 8.0); // after "one two "
}

#[test]
fn a_word_split_across_lines_copies_whole() {
    let (_, r) = render("<p>abcdefghijklmnopqrst</p>", 80.0);
    assert_eq!(all_text(&r), "abcdefghijklmnopqrst");
}

#[test]
fn paragraphs_get_a_blank_line_and_adjacent_blocks_a_newline() {
    let (_, r) = render(
        "<p>First paragraph.</p><p>Second paragraph.</p><div>div one</div><div>div two</div><ul><li>item a</li><li>item b</li></ul>",
        800.0,
    );
    let t = all_text(&r);
    assert!(
        t.starts_with("First paragraph.\n\nSecond paragraph.\n\ndiv one\ndiv two"),
        "{t:?}"
    );
    assert!(t.ends_with("item a\nitem b"), "{t:?}");
}

#[test]
fn br_and_code_blocks_keep_their_line_breaks_and_indentation() {
    let (_, r) = render(
        "<p>line one<br>line two</p><pre>fn main() {\n    if x {\n        go();\n    }\n\n}</pre>",
        800.0,
    );
    let t = all_text(&r);
    assert!(t.starts_with("line one\nline two\n\n"), "{t:?}");
    assert!(
        t.ends_with("fn main() {\n    if x {\n        go();\n    }\n\n}"),
        "{t:?}"
    );
    // A selection inside the block keeps the indentation of its lines.
    let m = TextMap::build(&r.layout);
    let a = pos_of(&m, "if x");
    let b = after(pos_of(&m, "go();"), 5);
    assert_eq!(m.text(a, b), "if x {\n        go();");
}

#[test]
fn hidden_text_is_not_copied() {
    let (_, r) = render(
        "<style>.sr { position: absolute; width: 1px; height: 1px } .skip { position: absolute; left: -9999px }</style>\
         <a class=skip href=#m>Skip to content</a>\
         <p>Start<span class=sr> (label)</span>, middle<span style=\"display:none\"> gone</span> and end.</p>",
        800.0,
    );
    assert_eq!(all_text(&r), "Start, middle and end.");
}

#[test]
fn positions_from_points_and_words() {
    let (_, r) = render("<p>hello brave world</p><p>second line</p>", 800.0);
    let m = TextMap::build(&r.layout);
    // x 54 is nearest the boundary after "hello b" (7 × 8 = 56).
    let p = m.position_at(54.0, 5.0, &FixedMeasurer).unwrap();
    assert_eq!(p.offset, 7);
    // Left of a line → its start; right of it → its end.
    assert_eq!(m.position_at(-20.0, 5.0, &FixedMeasurer).unwrap().offset, 0);
    assert_eq!(
        m.position_at(700.0, 5.0, &FixedMeasurer).unwrap().offset,
        17
    );
    // Below everything → the end of the page text; above → its start.
    let end = m.position_at(10.0, 5000.0, &FixedMeasurer).unwrap();
    assert_eq!(m.text(TextPos { offset: 0, ..end }, end), "second line");
    assert_eq!(
        m.position_at(300.0, -50.0, &FixedMeasurer).unwrap().offset,
        0
    );
    // A word around a position.
    let (a, b) = m.word_at(p).unwrap();
    assert_eq!(m.text(a, b), "brave");
    assert!(m.over_text(10.0, 5.0));
    assert!(!m.over_text(700.0, 5.0));
}

#[test]
fn selection_follows_an_image_that_pushes_text_down() {
    let s = StyledDocument::from_html(&format!(
        "<style>{RESET}</style><p><img src=p.png alt=P></p><p>target words here</p>"
    ));
    let img = s.doc.find_first("img").unwrap();
    let mut set = ImageSet::default();
    set.insert(
        img,
        ImageEntry {
            src: "p.png".into(),
            url: None,
            status: ImageStatus::Pending,
        },
    );
    let before = s.render_with_images(800.0, &FixedMeasurer, &set);
    let m = TextMap::build(&before.layout);
    let a = pos_of(&m, "words");
    let b = after(a, 5);
    let y0 = m.rects(a, b, &FixedMeasurer)[0].y;
    set.entries.get_mut(&img).unwrap().status = ImageStatus::Loaded(Arc::new(RgbaImage {
        width: 10,
        height: 200,
        pixels: vec![0; 10 * 200 * 4],
        format: ImageFormat::Png,
        encoded_bytes: 1,
        has_alpha: false,
        density: 1,
        frames: Vec::new(),
        live: None,
    }));
    let after_load = s.render_with_images(800.0, &FixedMeasurer, &set);
    let m2 = TextMap::build(&after_load.layout);
    assert_eq!(m2.text(a, b), "words");
    let y1 = m2.rects(a, b, &FixedMeasurer)[0].y;
    assert!(y1 > y0 + 150.0, "{y0} → {y1}");
    // The image's alt text is not part of the page text.
    assert_eq!(all_text(&before), "target words here");
}

#[test]
fn bundled_select_demo_copies_as_documented() {
    let s = StyledDocument::from_html(include_str!("../../../demo/select.html"));
    let r = s.render(900.0, &FixedMeasurer);
    let t = all_text(&r);
    assert!(t.contains(
        "Selection runs across bold, emphasis, inline code and a link to the guide as one line of text.\n\nA second paragraph"
    ));
    assert!(t.contains(
        "def greet(name):\n    if name:\n        return f\"Hello, {name}!\"\n    return \"Hello!\""
    ));
    assert!(t.contains("Visible start, then visible end."));
    assert!(!t.contains("screen reader label"));
    assert!(!t.contains("never shown"));
}

#[test]
fn copied_tables_keep_rows_and_cells() {
    let (_, r) = render(
        "<p>Before</p><table><tr><th>Fruit</th><th>Price</th></tr><tr><td>Apple</td><td>140</td></tr><tr><td>Mango</td><td>320</td></tr></table><p>After</p>",
        800.0,
    );
    assert_eq!(
        all_text(&r),
        "Before\n\nFruit\tPrice\nApple\t140\nMango\t320\nAfter"
    );
}
