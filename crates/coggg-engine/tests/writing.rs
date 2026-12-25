//! Text that isn't written one letter after the other from left to right:
//! Arabic and Hebrew, marks, and where lines may end.

use coggg_engine::layout::LayoutBox;
use coggg_engine::{
    FixedMeasurer, FontSet, FontSpec, NodeId, Rendering, StyledDocument, TextMeasurer,
};

const F: FontSpec = FontSpec::PLAIN;

fn render(html: &str, width: f32) -> (StyledDocument, Rendering) {
    let s = StyledDocument::from_html(&format!(
        "<style>* {{ margin: 0; padding: 0 }}</style>{html}"
    ));
    let r = s.render(width, &FixedMeasurer);
    (s, r)
}

fn id(s: &StyledDocument, i: &str) -> NodeId {
    s.doc.get_element_by_id(i).unwrap()
}

fn boxed<'a>(s: &StyledDocument, r: &'a Rendering, i: &str) -> &'a LayoutBox {
    r.layout.find(id(s, i)).unwrap()
}

/// The texts of a box's lines as they stand from left to right.
fn seen(b: &LayoutBox) -> Vec<Vec<&str>> {
    let line = |l: &coggg_engine::layout::LineBox| -> Vec<(f32, usize)> {
        let mut all: Vec<_> = l
            .fragments
            .iter()
            .enumerate()
            .map(|(i, f)| (f.rect.x, i))
            .collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        all
    };
    b.lines
        .iter()
        .map(|l| {
            line(l)
                .into_iter()
                .map(|(_, i)| l.fragments[i].text.trim())
                .collect()
        })
        .collect()
}

#[test]
fn arabic_letters_join() {
    let fonts = FontSet::new();
    let ids = |t: &str| -> Vec<u16> { fonts.letters(t, &F).iter().map(|l| l.glyph).collect() };
    // Three times the same letter: at the start, in the middle, at the end.
    let word = ids("\u{628}\u{628}\u{628}");
    let alone = ids("\u{628}");
    assert_eq!((word.len(), alone.len()), (3, 1));
    assert!(word[0] != word[1] && word[1] != word[2] && word[0] != word[2]);
    assert!(word.iter().all(|g| *g != alone[0]));
}

/// Fonts say in different tables which letter a joined one is: whatever the
/// computer's font is, all of them can be seen.
#[test]
fn joined_letters_are_drawn() {
    let fonts = FontSet::new();
    for text in ["العربية", "فارسی", "हिन्दी", "ภาษาไทย"] {
        for l in fonts.letters(text, &F) {
            let drawn = fonts.draw(l.face, l.glyph, 32.0);
            assert!(drawn.coverage.iter().any(|c| *c > 100), "{text}: {l:?}");
        }
    }
}

#[test]
fn arabic_runs_from_right_to_left() {
    let fonts = FontSet::new();
    let rtl = FontSpec { rtl: true, ..F };
    let text = "\u{645}\u{631}\u{62d}\u{628}\u{627} \u{628}\u{643}";
    let placed = fonts.letters(text, &rtl);
    // What is read first is furthest to the right.
    let first = placed.iter().find(|l| l.at == 0).unwrap();
    assert!(placed.iter().all(|l| l.x <= first.x + 0.01));
    // The caret begins at the right edge and ends at the left one.
    let stops = fonts.stops(text, &rtl);
    let width = fonts.width(text, &rtl);
    assert!((stops[0].1 - width).abs() < 0.1, "{stops:?} {width}");
    assert!(stops.last().unwrap().1.abs() < 0.1);
    assert!(stops.windows(2).all(|w| w[1].1 <= w[0].1 + 0.01));
}

#[test]
fn marks_stay_on_their_letters() {
    let fonts = FontSet::new();
    // An e with an acute accent in two characters is as wide as one.
    let two = fonts.width("e\u{301}", &F);
    let one = fonts.width("\u{e9}", &F);
    assert!((two - one).abs() < 0.5, "{two} {one}");
    // No caret between a letter and its mark.
    let stops = fonts.stops("e\u{301}x", &F);
    assert_eq!(stops[0].1, stops[1].1);
}

#[test]
fn hindi_vowel_signs_stand_before_their_consonant() {
    let fonts = FontSet::new();
    // KA and the sign for a short I, which is written before it.
    let text = "\u{915}\u{93f}";
    let face = fonts.face_id_for(&F, '\u{915}');
    if fonts.glyph(face, '\u{915}') == 0 {
        return; // No font for it on this computer.
    }
    let placed = fonts.letters(text, &F);
    let ka = fonts.glyph(face, '\u{915}');
    let at = placed.iter().position(|l| l.glyph == ka).unwrap();
    assert!(at > 0, "something is drawn to the left of KA: {placed:?}");
    assert!(placed.windows(2).all(|w| w[0].x <= w[1].x + 0.5));
}

#[test]
fn both_directions_meet_on_a_line() {
    // Letters stand for right-to-left words here: alef-bet and gimel-dalet.
    let (ab, gd) = ("\u{5d0}\u{5d1}", "\u{5d2}\u{5d3}");
    let (s, r) = render(&format!("<p id=p>one {ab} {gd} two</p>"), 800.0);
    let p = boxed(&s, &r, "p");
    let l = &p.lines[0];
    let order: Vec<&str> = l.fragments.iter().map(|f| f.text.trim()).collect();
    assert_eq!(order, ["one", &format!("{ab} {gd}"), "two"]);
    assert!(l.fragments[1].font.rtl && !l.fragments[0].font.rtl);

    // In a page from right to left the English comes in the middle, and the
    // first word is at the right edge.
    let (s, r) = render(&format!("<p id=p dir=rtl>{ab} one {gd}</p>"), 800.0);
    let p = boxed(&s, &r, "p");
    assert_eq!(seen(p), [[gd, "one", ab]]);
    assert_eq!(p.lines[0].fragments.last().unwrap().rect.right(), 800.0);
}

#[test]
fn numbers_keep_their_direction() {
    let ab = "\u{5d0}\u{5d1}";
    let (s, r) = render(&format!("<p id=p dir=rtl>{ab} 123</p>"), 800.0);
    let p = boxed(&s, &r, "p");
    assert_eq!(seen(p), [["123", ab]]);
    let number = p.lines[0].fragments.iter().find(|f| f.text.contains('1'));
    assert!(!number.unwrap().font.rtl);
}

#[test]
fn boxes_begin_at_the_right() {
    let (s, r) = render(
        "<div dir=rtl><p id=b style='width:100px'>x</p>
         <div style='display:flex'><i id=f1 style='width:50px'>1</i><i id=f2 style='width:70px'>2</i></div>
         <div style='display:grid;grid-template-columns:40px 60px;width:100px'><i id=g1>1</i><i id=g2>2</i></div>
         <p id=m style='margin-inline-start:30px;padding-inline-end:5px'>x</p></div>
         <p id=e dir=rtl style='text-align:end'>x</p>",
        400.0,
    );
    let x = |i: &str| {
        let b = boxed(&s, &r, i).dims.border_box();
        (b.x, b.right())
    };
    assert_eq!(x("b"), (300.0, 400.0));
    assert_eq!((x("f1"), x("f2")), ((350.0, 400.0), (280.0, 350.0)));
    assert_eq!((x("g1"), x("g2")), ((360.0, 400.0), (300.0, 360.0)));
    let m = &boxed(&s, &r, "m").dims;
    assert_eq!((m.margin.right, m.padding.left), (30.0, 5.0));
    assert_eq!((m.margin.left, m.padding.right), (0.0, 0.0));
    assert_eq!(boxed(&s, &r, "e").lines[0].fragments[0].rect.x, 0.0);
}

#[test]
fn the_first_letter_decides_with_auto() {
    let (s, r) = render(
        "<p id=a dir=auto>12 \u{5d0} x</p><p id=b dir=auto>12 x \u{5d0}</p>",
        400.0,
    );
    let rtl = |i: &str| r.styles.get(id(&s, i)).unwrap().rtl;
    assert_eq!((rtl("a"), rtl("b")), (true, false));
}

#[test]
fn lines_end_within_words_where_they_may() {
    let lines = |text: &str, width: f32| -> Vec<String> {
        let (s, r) = render(&format!("<p id=p>{text}</p>"), width);
        let own = boxed(&s, &r, "p").lines.iter();
        own.map(|l| l.fragments.iter().map(|f| f.text.as_str()).collect())
            .collect()
    };
    // 16 px letters are 8 px wide.
    assert_eq!(lines("well-known", 48.0), ["well-", "known"]);
    assert_eq!(lines("is -5", 24.0), ["is", "-5"], "a minus sign");
    assert_eq!(
        lines("\u{4e2d}\u{6587}\u{5b57}\u{5178}", 24.0),
        ["\u{4e2d}\u{6587}\u{5b57}", "\u{5178}"]
    );
    // No full stop at the start of a line.
    assert_eq!(
        lines("\u{4e2d}\u{6587}\u{5b57}\u{3002}", 24.0),
        ["\u{4e2d}\u{6587}", "\u{5b57}\u{3002}"]
    );
    assert_eq!(lines("exam\u{ad}ple", 48.0), ["exam-", "ple"]);
    assert_eq!(lines("exam\u{ad}ple", 80.0), ["example"]);
}

#[test]
fn justified_lines_fill_their_width() {
    let (s, r) = render(
        "<p id=p style='text-align:justify'>aa bb cc dd ee</p>",
        70.0,
    );
    let p = boxed(&s, &r, "p");
    let right = |i: usize| p.lines[i].fragments.last().unwrap().rect.right();
    assert!((right(0) - 70.0).abs() < 0.01, "{}", right(0));
    assert!(right(p.lines.len() - 1) < 70.0, "but not the last one");
}

/// A field's text, its lines' left edges and a way to ask for the caret.
fn field<'a>(
    s: &StyledDocument,
    r: &'a Rendering,
    i: &str,
) -> &'a coggg_engine::layout::ControlPaint {
    r.layout.images[&id(s, i)].control.as_ref().unwrap()
}

#[test]
fn fields_follow_their_alignment_and_direction() {
    let style = "font-size:16px;width:100px";
    let (s, r) = render(
        &format!(
            "<input id=l value=abcd style='{style}'><input id=c value=abcd style='{style};text-align:center'>
             <input id=r value=abcd dir=rtl style='{style}'><input id=e dir=rtl style='{style}'>
             <input id=long value=abcdefghijklmnop style='{style}'>
             <input id=ph placeholder=abcdefghijklmnop style='{style}'>"
        ),
        800.0,
    );
    let x = |i: &str| field(&s, &r, i).line_x(0, 100.0);
    assert_eq!((x("l"), x("c"), x("r")), (0.0, 34.0, 68.0));
    // The end of a long value shows, but the beginning of a placeholder.
    assert_eq!((x("long"), x("ph")), (-28.0, 0.0));
    let caret = |i: &str, at: usize| field(&s, &r, i).caret(&FixedMeasurer, 100.0, at);
    assert_eq!((caret("c", 0), caret("c", 2)), ((34.0, 0), (50.0, 0)));
    assert_eq!(caret("e", 0), (100.0, 0));
    let at = |i: &str, x: f32| field(&s, &r, i).byte_at(&FixedMeasurer, 100.0, 0, x);
    assert_eq!((at("c", 0.0), at("c", 49.0), at("c", 99.0)), (0, 2, 4));
}

#[test]
fn the_caret_finds_its_line_in_a_text_area() {
    let (s, r) = render(
        "<textarea id=t style='font-size:16px;width:80px'>ab abcdefghijkl\nx yz</textarea>",
        800.0,
    );
    let t = field(&s, &r, "t");
    let lines: Vec<&str> = t.lines.iter().map(|l| l.0.as_str()).collect();
    assert_eq!(lines, ["ab ", "abcdefghij", "kl", "x yz"]);
    let caret = |at: usize| t.caret(&FixedMeasurer, 80.0, at);
    assert_eq!(
        (caret(2), caret(3), caret(13)),
        ((16.0, 0), (0.0, 1), (0.0, 2))
    );
    assert_eq!(
        (caret(15), caret(16), caret(20)),
        ((16.0, 2), (0.0, 3), (32.0, 3))
    );
    let at = |line: usize, x: f32| t.byte_at(&FixedMeasurer, 80.0, line, x);
    assert_eq!(
        (at(0, 0.0), at(1, 9.0), at(2, 70.0), at(9, 9.0)),
        (0, 4, 15, 17)
    );
    // From the b to the x: the rest of the first lines and an x.
    let marks = t.marks(&FixedMeasurer, 80.0, 1, 17);
    let want = [
        (0, 8.0, 24.0),
        (1, 0.0, 80.0),
        (2, 0.0, 16.0),
        (2, 16.0, 80.0),
        (3, 0.0, 8.0),
    ];
    assert_eq!(marks, want);
}

#[test]
fn a_field_with_both_directions_is_marked_in_parts() {
    // Two English letters, then two Hebrew ones.
    let fonts = FontSet::new();
    let s = StyledDocument::from_html("<input id=t value='ab\u{5d0}\u{5d1}'>");
    let r = s.render(400.0, &fonts);
    let t = field(&s, &r, "t");
    // From the b to the first Hebrew letter, which is the last on the line.
    let marks = t.marks(&fonts, 200.0, 1, 4);
    assert_eq!(marks.len(), 2, "{marks:?}");
    assert!((marks[1].2 - t.lines[0].1).abs() < 0.1);
}
