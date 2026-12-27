//! Where a caret stands and goes (4.1), with letters 8 px wide.

use coggg_engine::caret::{By, Rows, Spot};
use coggg_engine::dom::{Document, NodeData, NodeId};
use coggg_engine::text::FixedMeasurer;
use coggg_engine::{html, Rendering, StyledDocument};

struct Page {
    s: StyledDocument,
    r: Rendering,
    rows: Rows,
}

fn open(body: &str, width: f32) -> Page {
    let text = format!("<!DOCTYPE html>{body}");
    let sheets = coggg_engine::css::parse_stylesheet(
        "body, p, div { margin: 0; font: 16px/20px sans-serif }",
        coggg_engine::css::Origin::Author,
        "t",
        None,
    );
    let s = StyledDocument::new(html::parse(&text), vec![sheets]);
    let r = s.render(width, &FixedMeasurer);
    let host = s
        .doc
        .live_nodes()
        .into_iter()
        .find_map(|n| s.doc.editing_host(n));
    let rows = Rows::of(&s.doc, &r.styles, &r.layout, &FixedMeasurer, host);
    Page { s, r, rows }
}

impl Page {
    fn doc(&self) -> &Document {
        &self.s.doc
    }

    /// The text that holds `part`, and the place `at` in it.
    fn text(&self, part: &str, at: usize) -> Spot {
        let is =
            |n: &NodeId| matches!(&self.doc().node(*n).data, NodeData::Text(t) if t.contains(part));
        Spot::new(self.doc().live_nodes().into_iter().find(is).unwrap(), at)
    }

    fn step(&self, s: Spot, by: By, on: bool) -> Option<(String, usize)> {
        let to = self.rows.step(self.doc(), s, by, on, None)?;
        Some((self.name(to.node), to.at))
    }

    fn name(&self, n: NodeId) -> String {
        match &self.doc().node(n).data {
            NodeData::Text(t) => t.to_string(),
            _ => self.doc().tag(n).unwrap_or("").to_string(),
        }
    }

    fn x_y(&self, s: Spot) -> (f32, f32) {
        let r = self.rows.rect(self.doc(), s).unwrap();
        (r.x, r.y + r.height / 2.0)
    }
}

fn at(name: &str, i: usize) -> Option<(String, usize)> {
    Some((name.into(), i))
}

#[test]
fn letters_are_where_they_are_shown() {
    let p = open(
        "<div contenteditable>  one\n   two  <b>three</b></div>",
        800.0,
    );
    let t = p.text("one", 0);
    // The spaces before it aren't shown.
    assert_eq!(p.x_y(t), (0.0, 10.0));
    assert_eq!(p.x_y(Spot { at: 2, ..t }), (0.0, 10.0));
    assert_eq!(p.x_y(Spot { at: 5, ..t }).0, 24.0);
    // Four of them between the words are one.
    assert_eq!(p.x_y(Spot { at: 9, ..t }).0, 32.0);
    assert_eq!(p.x_y(p.text("three", 1)).0, 72.0);
    assert_eq!(
        p.step(Spot { at: 5, ..t }, By::Letter, true),
        at("  one\n   two  ", 9)
    );
    let there = p.rows.at_point(33.0, 10.0).unwrap();
    assert_eq!(
        (p.name(there.node), there.at),
        ("  one\n   two  ".into(), 9)
    );
}

#[test]
fn what_is_typed_between_two_elements_goes_on_with_the_first() {
    let p = open("<div contenteditable>ab<b>cd</b>ef</div>", 800.0);
    assert_eq!(p.step(p.text("ab", 1), By::Letter, true), at("ab", 2));
    assert_eq!(p.step(p.text("ab", 2), By::Letter, true), at("cd", 1));
    assert_eq!(p.step(p.text("ef", 1), By::Letter, false), at("cd", 2));
    assert_eq!(p.step(p.text("cd", 1), By::Letter, false), at("ab", 2));
}

#[test]
fn up_and_down_and_to_the_ends() {
    // Ten letters to a line.
    let p = open("<div contenteditable>one two three four<p>five</div>", 80.0);
    let t = p.text("one", 1);
    let text = "one two three four";
    assert_eq!(p.step(t, By::Line, true), at(text, 9));
    assert_eq!(p.step(Spot { at: 9, ..t }, By::Line, true), at("five", 1));
    assert_eq!(p.step(p.text("five", 3), By::Line, false), at(text, 11));
    assert_eq!(p.step(t, By::Line, false), None);
    assert_eq!(p.step(t, By::LineEnd, true), at(text, 7));
    assert_eq!(p.step(Spot { at: 9, ..t }, By::LineEnd, false), at(text, 8));
    assert_eq!(p.step(t, By::Block, true), at(text, 18));
    assert_eq!(p.step(t, By::All, true), at("five", 4));
    assert_eq!(p.step(p.text("five", 4), By::All, false), at(text, 0));
    assert_eq!(p.step(p.text("five", 4), By::Letter, true), None);
}

#[test]
fn words() {
    let p = open(
        "<div contenteditable>one, two <b>th</b>ree<p>four</div>",
        800.0,
    );
    let t = p.text("one", 0);
    assert_eq!(p.step(t, By::Word, true), at("one, two ", 3));
    assert_eq!(
        p.step(Spot { at: 3, ..t }, By::Word, true),
        at("one, two ", 8)
    );
    assert_eq!(p.step(Spot { at: 8, ..t }, By::Word, true), at("ree", 3));
    assert_eq!(
        p.step(p.text("ree", 3), By::Word, false),
        at("one, two ", 9)
    );
    assert_eq!(p.step(p.text("ree", 3), By::Word, true), at("four", 4));
    let (a, b) = p.rows.word_around(p.doc(), p.text("ree", 1)).unwrap();
    assert_eq!((a.at, p.name(b.node), b.at), (9, "ree".to_string(), 3));
}

#[test]
fn empty_lines_have_a_place() {
    let p = open(
        "<div contenteditable><p>a</p><p><br></p><p>b<br><br>c</p></div>",
        800.0,
    );
    assert_eq!(p.step(p.text("a", 1), By::Letter, true), at("p", 0));
    let empty = p
        .rows
        .step(p.doc(), p.text("a", 1), By::Letter, true, None)
        .unwrap();
    assert_eq!(p.x_y(empty), (0.0, 30.0));
    assert_eq!(p.step(empty, By::Letter, true), at("b", 0));
    assert_eq!(p.step(p.text("b", 1), By::Letter, true), at("p", 2));
    assert_eq!(p.step(p.text("b", 1), By::Line, true), at("p", 2));
    // Nothing at all in it yet: there is room for a line.
    let p = open("<div contenteditable></div>", 800.0);
    let host = p.doc().find_first("div").unwrap();
    assert_eq!(p.x_y(Spot::new(host, 0)), (0.0, 10.0));
    assert_eq!(p.r.layout.find(host).unwrap().dims.content.height, 20.0);
    let p = open("<div></div>", 800.0);
    let plain = p.doc().find_first("div").unwrap();
    assert_eq!(p.r.layout.find(plain).unwrap().dims.content.height, 0.0);
}

#[test]
fn line_breaks_in_the_text_itself() {
    let p = open(
        "<div contenteditable style='white-space:pre-wrap'>a  b\n\n\tc</div>",
        800.0,
    );
    let t = p.text("a", 0);
    let y = |i: usize| p.x_y(Spot { at: i, ..t });
    assert_eq!(y(2), (16.0, 10.0));
    assert_eq!(y(3), (24.0, 10.0));
    assert_eq!(y(4), (32.0, 10.0));
    assert_eq!(y(5), (0.0, 30.0));
    assert_eq!(y(6), (0.0, 50.0));
    // A tab reaches to the next multiple of eight letters.
    assert_eq!(y(7), (64.0, 50.0));
    assert_eq!(p.step(Spot { at: 5, ..t }, By::Letter, true).unwrap().1, 6);
}

#[test]
fn a_line_cut_within_a_word_has_the_same_place_twice() {
    let p = open(
        "<div contenteditable style='overflow-wrap:anywhere'>abcdefghijklmno</div>",
        80.0,
    );
    let t = p.text("abc", 10);
    assert_eq!(p.x_y(t), (0.0, 30.0));
    assert_eq!(p.x_y(Spot { up: true, ..t }), (80.0, 10.0));
    let end = p
        .rows
        .step(p.doc(), p.text("abc", 3), By::LineEnd, true, None)
        .unwrap();
    assert_eq!((end.at, end.up), (10, true));
    let on = p.rows.step(p.doc(), end, By::Letter, true, None).unwrap();
    assert_eq!((on.at, on.up), (11, false));
}

#[test]
fn things_are_passed_in_one_step() {
    let p = open(
        "<div contenteditable>a<span contenteditable=false>@some one</span>b<img width=30 height=10>c</div>",
        800.0,
    );
    assert_eq!(p.step(p.text("a", 1), By::Letter, true), at("div", 2));
    assert_eq!(p.step(p.text("b", 1), By::Letter, true), at("div", 4));
    assert_eq!(p.step(p.text("c", 0), By::Letter, false), at("b", 1));
    let island = p.text("@some", 3).node;
    assert!(!p.doc().is_editable(island));
}

#[test]
fn a_letter_of_several_characters_is_one_step() {
    // कि is two characters, नमस्ते has a mark that joins two letters.
    let p = open("<div contenteditable>किa👩‍👩‍👧b</div>", 800.0);
    let t = p.text("a", 0);
    assert_eq!(p.step(Spot { at: 2, ..t }, By::Letter, true).unwrap().1, 3);
    let family = "👩‍👩‍👧".encode_utf16().count();
    // The measurer of tests gives each character room; the real one doesn't.
    assert!(p
        .rows
        .rect(
            p.doc(),
            Spot {
                at: 3 + family,
                ..t
            }
        )
        .is_some());
}

#[test]
fn what_is_marked_is_a_box_on_each_line() {
    let p = open(
        "<div contenteditable>one two three<p><br></p><p>four</p></div>",
        80.0,
    );
    let r = p.rows.rects(p.doc(), p.text("one", 4), p.text("four", 2));
    let r: Vec<_> = r
        .iter()
        .map(|r| (r.x, r.y + r.height / 2.0, r.width))
        .collect();
    assert_eq!(r.len(), 4, "{r:?}");
    assert_eq!(r[0], (32.0, 10.0, 24.0));
    assert_eq!(r[1], (0.0, 30.0, 40.0));
    assert_eq!((r[2].0, r[2].1), (0.0, 50.0));
    assert_eq!(r[3], (0.0, 70.0, 16.0));
}
