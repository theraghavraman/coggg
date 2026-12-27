//! Where lines end, and where what is on them goes (4.2). Letters are 8
//! pixels wide and lines 20 high.

use coggg_engine::{layout::LayoutBox, FixedMeasurer, StyledDocument};

/// The lines of `#a`: where each begins, and its text.
fn lines(html: &str) -> Vec<(f32, String)> {
    let page =
        format!("<!DOCTYPE html><meta charset=utf-8><style>body{{margin:0;font:16px/20px x}}</style><body>{html}");
    let s = StyledDocument::from_html(&page);
    let r = s.render(800.0, &FixedMeasurer);
    let a = s.doc.get_element_by_id("a").expect("no #a");
    fn all(b: &LayoutBox, out: &mut Vec<(f32, String)>) {
        for l in &b.lines {
            let mut parts: Vec<_> = l.fragments.iter().collect();
            parts.sort_by_key(|f| f.order);
            let x = parts.iter().map(|f| f.rect.x).fold(f32::MAX, f32::min);
            out.push((x, parts.iter().map(|f| f.text.as_str()).collect()));
        }
        b.children.iter().for_each(|k| all(k, out));
    }
    let mut out = Vec::new();
    all(r.layout.find(a).unwrap(), &mut out);
    out
}

fn texts(html: &str) -> Vec<String> {
    lines(html).into_iter().map(|l| l.1).collect()
}

/// A block of `n` letters' width with these styles.
fn of(n: usize, style: &str, text: &str) -> Vec<String> {
    texts(&format!(
        "<div id=a style='width:{}px;{style}'>{text}</div>",
        n * 8
    ))
}

fn starts(n: usize, style: &str, text: &str) -> Vec<f32> {
    let html = format!("<div id=a style='width:{}px;{style}'>{text}</div>", n * 8);
    lines(&html).into_iter().map(|l| l.0).collect()
}

fn height(html: &str) -> f32 {
    let page =
        format!("<!DOCTYPE html><style>body{{margin:0;font:16px/20px x}}</style><body>{html}");
    let s = StyledDocument::from_html(&page);
    let a = s.doc.get_element_by_id("a").expect("no #a");
    let r = s.render(800.0, &FixedMeasurer);
    r.layout.find(a).unwrap().dims.content.height
}

#[test]
fn what_lets_a_line_end_is_the_space_and_not_the_word() {
    // The space is outside, so the line may end there.
    assert_eq!(
        of(8, "", "text <nobr>not cut here</nobr> on"),
        ["text", "not cut here", "on"]
    );
    // It is inside, so it may not.
    assert_eq!(
        of(8, "", "text<nobr> not cut</nobr> on"),
        ["text not cut", "on"]
    );
    assert_eq!(
        of(
            4,
            "white-space:nowrap",
            "ab <b style='white-space:normal'>cd ef</b>"
        ),
        ["ab cd", "ef"]
    );
}

#[test]
fn pictures_and_the_letters_beside_them() {
    let i = "<i style='display:inline-block;width:24px;height:5px'></i>";
    assert_eq!(of(4, "", &format!("ab{i}cd")).len(), 3);
    // A comma stays with what is before it, a bracket with what follows.
    assert_eq!(of(4, "", &format!("{i},c")).len(), 1);
    assert_eq!(of(4, "", &format!("({i}")).len(), 1);
    assert_eq!(of(4, "white-space:nowrap", &format!("ab{i}{i}cd")).len(), 1);
}

#[test]
fn between_letters() {
    assert_eq!(of(4, "", "well-known"), ["well-", "known"]);
    assert_eq!(of(4, "", "abc-12"), ["abc-", "12"]);
    // A minus sign stays with its number.
    assert_eq!(of(2, "", "-12"), ["-12"]);
    assert_eq!(of(4, "word-break:break-all", "abcdefg"), ["abcd", "efg"]);
    assert_eq!(
        of(4, "line-break:anywhere", "ab, cdef!"),
        ["ab, ", "cdef", "!"].map(str::trim_end)
    );
    assert_eq!(
        of(4, "overflow-wrap:anywhere", "a bcdefg"),
        ["a", "bcde", "fg"]
    );
    // Also from one element to the next.
    assert_eq!(
        of(2, "word-break:break-all", "a<b>b</b>c<b>d</b>"),
        ["ab", "cd"]
    );
}

#[test]
fn chinese_japanese_and_korean() {
    assert_eq!(of(3, "", "日本語の文章"), ["日本語", "の文章"]);
    // No line begins with a full stop.
    assert_eq!(of(3, "", "日本語。文"), ["日本", "語。文"]);
    assert_eq!(
        of(3, "word-break:keep-all", "日本語の文章"),
        ["日本語の文章"]
    );
    assert_eq!(
        of(4, "word-break:keep-all", "한국어 문장은"),
        ["한국어", "문장은"]
    );
    // Small letters may begin one where the rules are easy.
    assert_eq!(of(3, "line-break:strict", "あいうぇお"), ["あい", "うぇお"]);
    assert_eq!(of(3, "line-break:loose", "あいうぇお"), ["あいう", "ぇお"]);
    // A line break in the source is no space between them.
    assert_eq!(of(9, "", "日本\n語"), ["日本語"]);
    assert_eq!(of(9, "", "日本\nab"), ["日本 ab"]);
    assert_eq!(of(9, "", "한국\n어"), ["한국 어"]);
}

#[test]
fn soft_hyphens() {
    let word = "super&shy;cali&shy;fragi";
    assert_eq!(of(10, "", word), ["supercali-", "fragi"]);
    assert_eq!(
        of(10, "hyphenate-character:\"=\"", word),
        ["supercali=", "fragi"]
    );
    assert_eq!(of(10, "hyphens:none", word), ["supercalifragi"]);
    assert_eq!(of(20, "", word), ["supercalifragi"]);
}

#[test]
fn tabs_reach_the_next_stop() {
    let at = |style: &str, text: &str| {
        let html = format!("<div style='white-space:pre;{style}'>{text}<b id=a>x</b></div>");
        let page =
            format!("<!DOCTYPE html><style>body{{margin:0;font:16px/20px x}}</style><body>{html}");
        let s = StyledDocument::from_html(&page);
        let r = s.render(800.0, &FixedMeasurer);
        let a = s.doc.get_element_by_id("a").unwrap();
        r.layout.inline_rects(a)[0].x
    };
    assert_eq!(at("", "\t"), 64.0);
    assert_eq!(at("", "abc\t"), 64.0);
    assert_eq!(at("tab-size:4", "abc\t"), 32.0);
    assert_eq!(at("tab-size:4", "abcd\t"), 64.0);
    assert_eq!(at("tab-size:50px", "abc\t\t"), 100.0);
    assert_eq!(at("tab-size:0", "abc\t"), 24.0);
    // Less than half a letter is too little.
    assert_eq!(at("tab-size:26px", "abc\t"), 52.0);
    assert_eq!(at("white-space:pre-line", "abc\t"), 32.0);
}

#[test]
fn spaces_that_are_kept() {
    // At the end of a line they stick out and don't count.
    assert_eq!(
        starts(4, "white-space:pre-wrap;text-align:right", "ab   cd"),
        [16.0, 16.0]
    );
    // On the last line only those that there is no room for.
    assert_eq!(
        starts(4, "white-space:pre-wrap;text-align:right", "ab "),
        [8.0]
    );
    assert_eq!(
        starts(4, "white-space:pre-wrap;text-align:right", "abc   "),
        [0.0]
    );
    assert_eq!(
        of(4, "white-space:break-spaces", "abc   d"),
        ["abc ", "  d"]
    );
    assert_eq!(of(9, "white-space:pre-line", "a  b \n c"), ["a b", "c"]);
    assert_eq!(
        of(9, "white-space-collapse:preserve-spaces", "a  b\nc"),
        ["a  b c"]
    );
}

#[test]
fn the_two_halves_of_white_space() {
    let s = StyledDocument::from_html(
        "<p id=a style='white-space:pre-wrap;text-wrap:nowrap'><p id=b style='white-space:nowrap'>",
    );
    let r = s.render(800.0, &FixedMeasurer);
    let of = |id: &str| {
        r.styles
            .get(s.doc.get_element_by_id(id).unwrap())
            .unwrap()
            .white_space
    };
    assert!(!of("a").wraps() && !of("a").collapses_spaces());
    assert!(!of("b").wraps() && of("b").collapses_spaces());
}

#[test]
fn alignment_of_the_last_line() {
    let two = "ab cd ef";
    assert_eq!(starts(6, "text-align:right", two), [8.0, 32.0]);
    assert_eq!(
        starts(6, "text-align:right;text-align-last:left", two),
        [8.0, 0.0]
    );
    assert_eq!(
        starts(6, "text-align:justify;text-align-last:center", two),
        [0.0, 16.0]
    );
    let end = |style: &str, text: &str| {
        let html = format!("<div style='width:80px;{style}'>{text} <b id=a>z</b></div>");
        let page =
            format!("<!DOCTYPE html><style>body{{margin:0;font:16px/20px x}}</style><body>{html}");
        let s = StyledDocument::from_html(&page);
        let r = s.render(800.0, &FixedMeasurer);
        let a = s.doc.get_element_by_id("a").unwrap();
        r.layout.inline_rects(a)[0].right()
    };
    assert_eq!(end("text-align:justify", "a b"), 40.0);
    assert_eq!(end("text-align:justify-all", "a b"), 80.0);
    assert_eq!(end("text-align-last:justify", "a b"), 80.0);
    assert_eq!(
        end("text-align-last:justify;text-justify:none", "a b"),
        40.0
    );
    assert_eq!(
        end(
            "text-align-last:justify;text-justify:inter-character",
            "a b"
        ),
        80.0
    );
}

#[test]
fn indents() {
    let three = "ab cd<br>ef";
    assert_eq!(starts(4, "text-indent:8px", three), [8.0, 0.0, 0.0]);
    assert_eq!(starts(4, "text-indent:8px hanging", three), [0.0, 8.0, 8.0]);
    assert_eq!(
        starts(4, "text-indent:8px each-line", three),
        [8.0, 0.0, 8.0]
    );
    assert_eq!(
        starts(4, "text-indent:8px hanging each-line", three),
        [0.0, 8.0, 0.0]
    );
}

#[test]
fn balanced_lines_are_about_as_long() {
    let text = "aa bb cc dd ee";
    assert_eq!(of(12, "", text), ["aa bb cc dd", "ee"]);
    assert_eq!(of(12, "text-wrap:balance", text), ["aa bb cc", "dd ee"]);
    // The box is as wide as before, and so is what lines are aligned in.
    assert_eq!(
        starts(12, "text-wrap:balance;text-align:right", text),
        [32.0, 56.0]
    );
    assert_eq!(of(20, "text-wrap:balance", text), [text]);
}

#[test]
fn letters_in_other_forms() {
    assert_eq!(
        of(20, "text-transform:full-width", "ab 1"),
        ["ａｂ\u{3000}１"]
    );
    assert_eq!(of(20, "text-transform:full-size-kana", "ぁっ"), ["あつ"]);
    assert_eq!(
        of(20, "text-transform:uppercase full-width", "ab"),
        ["ＡＢ"]
    );
    assert_eq!(
        of(20, "text-transform:capitalize", "one two-three"),
        ["One Two-Three"]
    );
}

#[test]
fn only_so_many_lines_show() {
    const BOX: &str = "display:-webkit-box;-webkit-box-orient:vertical;overflow:hidden";
    let html = |n: &str, text: &str| {
        format!("<div id=a style='width:48px;{BOX};-webkit-line-clamp:{n}'>{text}</div>")
    };
    let text = "ab cd ef gh ij kl";
    assert_eq!(height(&html("2", text)), 40.0);
    assert_eq!(texts(&html("2", text))[..2], ["ab cd", "ef gh…"]);
    assert_eq!(texts(&html("1", text))[0], "ab cd…");
    assert_eq!(texts(&html("1", "abcdefgh ij"))[0], "abcde…");
    // As many as there are, or none to cut.
    assert_eq!(height(&html("3", text)), 60.0);
    assert_eq!(texts(&html("3", text)), ["ab cd", "ef gh", "ij kl"]);
    assert_eq!(height(&html("none", text)), 60.0);
    // The lines of the blocks in it count, too.
    let blocks = "<p style='margin:0 0 7px'>ab cd ef</p><p style='margin:0'>gh ij kl</p>";
    assert_eq!(height(&html("3", blocks)), 67.0);
    assert_eq!(texts(&html("3", blocks))[2], "gh ij…");
    // Without the old kind of box there is no such thing.
    let plain = format!("<div id=a style='width:48px;-webkit-line-clamp:2'>{text}</div>");
    assert_eq!(height(&plain), 60.0);
}

#[test]
fn ways_with_text_come_from_around_it() {
    let html = "<div style='width:80px;text-align-last:right;hyphens:none;tab-size:2'><p id=a>ab</p></div>";
    assert_eq!(lines(html), [(64.0, "ab".to_string())]);
}
