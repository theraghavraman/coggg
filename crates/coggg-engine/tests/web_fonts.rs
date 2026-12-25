//! `@font-face` (2.3): which file draws a text, and how its letters are
//! measured, kerned and drawn. The fonts are made by
//! `fixtures/fonts/make.py`.

use coggg_engine::webfont::{FontData, FontWanted};
use coggg_engine::{FontSet, FontSpec, NodeId, StyledDocument, TextMeasurer};
use std::sync::Arc;

const BOXES: &[u8] = include_bytes!("../../../fixtures/fonts/boxes.ttf");
const WEIGHTS: &[u8] = include_bytes!("../../../fixtures/fonts/weights.ttf");

fn data(bytes: &[u8]) -> Option<Arc<FontData>> {
    Some(Arc::new(FontData::parse(bytes.to_vec()).unwrap()))
}

fn id(s: &StyledDocument, i: &str) -> NodeId {
    s.doc.get_element_by_id(i).unwrap()
}

fn font(s: &StyledDocument, i: &str) -> FontSpec {
    s.styles.get(id(s, i)).unwrap().font()
}

fn files(wanted: &[FontWanted]) -> Vec<&str> {
    let mut v: Vec<&str> = wanted.iter().map(|w| w.src.as_str()).collect();
    v.sort();
    v
}

/// Give the page every font it asks for.
fn load(s: &mut StyledDocument, bytes: &[u8]) -> Vec<String> {
    let wanted = s.fonts_wanted();
    for w in &wanted {
        s.font_arrived(w, data(bytes));
    }
    files(&wanted).into_iter().map(str::to_string).collect()
}

#[test]
fn letters_are_measured_and_drawn_by_the_pages_font() {
    let mut s = StyledDocument::from_html(
        "<!DOCTYPE html><style>@font-face { font-family: 'My Boxes'; src: url(boxes.ttf) }
         body { font: 100px/1 \"my boxes\", serif } p { display: inline-block; margin: 0 }</style>
         <p id=a>AAB</p><p id=n style='line-height:normal'>A</p><p id=z>Az</p>",
    );
    let fonts = FontSet::new();
    let before = fonts.width("A", &font(&s, "a"));
    assert_eq!(load(&mut s, BOXES), ["boxes.ttf"]);
    assert!(s.fonts_wanted().is_empty(), "each file once");
    let f = font(&s, "a");
    assert_ne!(before, 60.0);
    assert_eq!(fonts.width("A", &f), 60.0);
    assert_eq!(fonts.width("AB", &f), 90.0, "kerned by 100 units");
    assert_eq!(fonts.width("BA B", &f), 40.0 + 60.0 + 25.0 + 40.0);
    let m = fonts.metrics(&f);
    assert_eq!((m.ascent.round(), m.descent.round()), (90.0, 30.0));
    let r = s.render(800.0, &fonts);
    let size = |i: &str| {
        let c = r.layout.find(id(&s, i)).unwrap().dims.content;
        (c.width.round(), c.height.round())
    };
    assert_eq!(size("a"), (150.0, 100.0));
    assert_eq!(size("n"), (60.0, 130.0), "its own idea of a line");

    // A letter it doesn't have comes from the next family.
    let z = fonts.face_id_for(&f, 'z');
    let a = fonts.face_id_for(&f, 'A');
    assert_eq!(z, fonts.face_id_for(&FontSpec { web: 0, ..f }, 'z'));
    // The picture is drawn, not left out like an icon without its font.
    let icon = fonts.letters("\u{e001}A", &f);
    assert_eq!((icon[0].x, icon[1].x), (0.0, 100.0));

    let g = fonts.draw(a, fonts.glyph(a, 'A'), 10.0);
    assert_eq!((g.x, g.y, g.width, g.height), (0, 0, 6, 7));
    assert!(g.coverage.iter().all(|&c| c == 255));
    let g = fonts.draw(a, fonts.glyph(a, 'B'), 15.0);
    assert_eq!((g.x, g.y, g.width, g.height), (1, 0, 4, 8));
    // Half of the first column, half of the last and half of the top row.
    let rows: Vec<&[u8]> = g.coverage.chunks(4).collect();
    assert_eq!(rows[7], [128, 255, 255, 128]);
    assert_eq!(rows[0], [64, 128, 128, 64]);
}

#[test]
fn the_nearest_weight_slant_and_range_are_loaded() {
    let face = |w: &str, style: &str, range: &str, file: &str| {
        format!("@font-face {{ font-family: F; font-weight: {w}; font-style: {style}; {range} src: url({file}) }}")
    };
    let faces = [
        face("300", "normal", "", "light"),
        face("400", "normal", "unicode-range: U+0-FF;", "regular"),
        face(
            "400",
            "normal",
            "unicode-range: U+4??, U+500-52F;",
            "cyrillic",
        ),
        face("700", "normal", "", "bold"),
        face("400", "italic", "", "italic"),
    ]
    .concat();
    let asked = |css: &str, text: &str| {
        let s = StyledDocument::from_html(&format!(
            "<style>{faces} p {{ font-family: F; {css} }}</style><p>{text}</p>"
        ));
        files(&s.fonts_wanted()).join(" ")
    };
    assert_eq!(asked("", "abc"), "regular");
    assert_eq!(asked("", "abc \u{416}"), "cyrillic regular");
    assert_eq!(asked("font-weight:500", "abc"), "regular");
    assert_eq!(asked("font-weight:200", "abc"), "light");
    assert_eq!(asked("font-weight:350", "abc"), "light");
    assert_eq!(asked("font-weight:600", "abc"), "bold");
    assert_eq!(asked("font-weight:900", "abc"), "bold");
    assert_eq!(asked("font-style:italic", "abc"), "italic");
    assert_eq!(asked("font-style:italic;font-weight:700", "abc"), "italic");
    assert_eq!(asked("", "  "), "", "nothing to draw");
    assert_eq!(asked("display:none", "abc"), "");
    assert_eq!(
        asked("font-family:Arial, F", "abc"),
        "",
        "Arial comes first"
    );
}

#[test]
fn sources_are_tried_in_turn() {
    let mut s = StyledDocument::from_html(
        "<style>@font-face { font-family: F; src: url(old.eot);
           src: url(old.eot?#iefix) format('embedded-opentype'), local('F'),
                url( \"a.woff2\" )format(\"woff2\"), url(b.woff) format('woff'), url(c.svg#f) format('svg') }
         p { font-family: F }</style><p id=p>A</p>",
    );
    let first = s.fonts_wanted();
    assert_eq!(files(&first), ["a.woff2"]);
    s.font_arrived(&first[0], None);
    let second = s.fonts_wanted();
    assert_eq!(files(&second), ["b.woff"]);
    s.font_arrived(&second[0], None);
    assert!(s.fonts_wanted().is_empty());
    assert_eq!(font(&s, "p").web, 0);
}

#[test]
fn bold_and_italic_are_made_up_when_missing() {
    let mut s = StyledDocument::from_html(
        "<style>@font-face { font-family: F; src: url(x) } body { font: 48px F }</style>
         <b id=b>A</b><i id=i>A</i><span id=p>A</span>",
    );
    load(&mut s, BOXES);
    let fonts = FontSet::new();
    let draw = |i: &str| {
        let f = font(&s, i);
        let face = fonts.face_id_for(&f, 'A');
        let g = fonts.glyph(face, 'A');
        (fonts.draw(face, g, 48.0).width, fonts.slants(face, &f))
    };
    let (plain, bold, italic) = (draw("p"), draw("b"), draw("i"));
    assert_eq!(bold, (plain.0 + 2, false));
    assert_eq!(italic, (plain.0, true));
}

#[test]
fn variable_fonts_take_the_weight_asked_for() {
    let mut s = StyledDocument::from_html(
        "<style>@font-face { font-family: F; font-weight: 100 900; src: url(x) } p { font: 100px F }</style>
         <p id=a style='font-weight:100'>A</p><p id=b style='font-weight:500'>A</p><p id=c style='font-weight:900'>A</p>",
    );
    assert_eq!(load(&mut s, WEIGHTS), ["x"], "one file for all");
    let fonts = FontSet::new();
    let width = |i: &str| fonts.width("A", &font(&s, i)).round();
    assert_eq!([width("a"), width("b"), width("c")], [60.0, 80.0, 100.0]);
    let f = font(&s, "c");
    let face = fonts.face_id_for(&f, 'A');
    assert_eq!(fonts.draw(face, fonts.glyph(face, 'A'), 10.0).width, 10);
}

#[test]
fn a_page_takes_its_fonts_with_it() {
    let mut s = StyledDocument::from_html(
        "<style>@font-face { font-family: F; src: url(x) } p { font: 10px F }</style><p id=p>A</p>",
    );
    load(&mut s, BOXES);
    let f = font(&s, "p");
    assert!(coggg_engine::webfont::font(f.web).is_some());
    drop(s);
    assert!(coggg_engine::webfont::font(f.web).is_none());
    // Text still to be drawn with it falls back.
    assert!(FontSet::new().width("A", &f) > 0.0);
}

#[test]
fn damaged_fonts_are_refused() {
    assert!(FontData::parse(Vec::new()).is_err());
    assert!(FontData::parse(b"\0\x01\0\0 nonsense".to_vec()).is_err());
    let fonts = FontSet::new();
    // Cut short or scribbled on, a font may be refused or draw nothing, but
    // never stops the program.
    for i in 0..400usize {
        let mut b = BOXES.to_vec();
        if i % 2 == 0 {
            b.truncate(BOXES.len() * i / 400);
        } else {
            for k in 0..8 {
                let at = (i * 7919 + k * 104_729) % b.len();
                b[at] ^= (i * 31 + k * 17 + 1) as u8;
            }
        }
        if let Ok(d) = FontData::parse(b) {
            let mut s = StyledDocument::from_html(
                "<style>@font-face { font-family: F; src: url(x) } p { font: 20px F }</style><p id=p>AB A</p>",
            );
            let w = s.fonts_wanted();
            s.font_arrived(&w[0], Some(Arc::new(d)));
            let f = font(&s, "p");
            let r = s.render(100.0, &fonts);
            assert!(r.layout.height.is_finite());
            let face = fonts.face_id_for(&f, 'A');
            fonts.draw(face, fonts.glyph(face, 'A'), 20.0);
        }
    }
}
