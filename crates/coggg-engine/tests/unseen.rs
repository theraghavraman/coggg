//! Animations that nobody can see (5.2): the page needs no new pictures
//! while only those run, and what has `display: none` has none.

use coggg_engine::layout::Rect;
use coggg_engine::{FixedMeasurer, NodeId, Rendering, StyledDocument};

const RULES: &str = "<!DOCTYPE html><style>
    * { margin: 0; padding: 0 } body { font-size: 10px; line-height: 10px; height: 9000px }
    @keyframes turn { to { transform: rotate(360deg) } }
    @keyframes fade { 0% { opacity: .2 } 50% { opacity: 1 } 100% { opacity: .2 } }
    @keyframes come { from { transform: translateY(5000px) } to { transform: none } }
    @keyframes back { from { transform: translateY(-5000px) } }
    @keyframes grow { to { height: 50px } }
    @keyframes show { to { visibility: visible } }
    @keyframes far { to { box-shadow: 0 -5000px red } }
    .turn { animation: turn 1s linear infinite } .fade { animation: fade 1s infinite }
    .come { animation: come 1s infinite } .back { animation: back 1s infinite }
    .over { animation: back 1s cubic-bezier(.5, -3, .5, 3) infinite }
    .grow { animation: grow 1s infinite } .show { animation: show 1s infinite }
    .far { animation: far 1s infinite }
    .away { position: absolute; left: 0; top: 7000px } .left { position: absolute; left: -9999px }
    b { display: block; width: 20px; height: 20px }
    </style>";

fn page(html: &str) -> (StyledDocument, Rendering) {
    let mut s = StyledDocument::from_html(&format!("{RULES}{html}"));
    s.viewport_height = 600.0;
    s.begin();
    let mut r = s.render(800.0, &FixedMeasurer);
    s.doc.motion.lock().tick(100.0);
    s.animate(&mut r, &FixedMeasurer, &Default::default());
    (s, r)
}

fn runs(p: &StyledDocument) -> usize {
    let m = p.doc.motion.lock();
    m.anims.values().filter(|a| a.runs(m.now)).count()
}

/// Whether the page may rest, scrolled down by `y`.
fn unseen(html: &str, y: f32) -> bool {
    let (s, r) = page(html);
    assert!(runs(&s) > 0, "nothing runs in {html}");
    s.moves_unseen(&r, Rect::new(0.0, y, 800.0, 600.0))
}

#[test]
fn what_is_far_away_hidden_or_cut_off_is_unseen() {
    for html in [
        "<div class=away><b class=turn></b></div>",
        "<div class=away><b class=fade>x</b></div>",
        "<div class=left><b class=fade>x</b></div>",
        "<div class=left><b class=turn></b></div>",
        "<div style='visibility:hidden'><b class=fade>x</b></div>",
        "<div style='position:absolute;width:1px;height:1px'><b class=turn>x</b></div>",
        "<div style='opacity:0'><b class=turn>x</b></div>",
        "<div style='height:0;overflow:hidden'><b class=fade>x</b></div>",
        "<div style='position:fixed;top:-2000px'><b class=turn>x</b></div>",
    ] {
        assert!(unseen(html, 0.0), "{html}");
    }
    // Once the page is scrolled there, it can be seen; what is fixed stays
    // where it is.
    assert!(!unseen("<div class=away><b class=turn></b></div>", 6800.0));
    assert!(unseen(
        "<div style='position:fixed;top:-2000px'><b class=turn>x</b></div>",
        6800.0
    ));
}

#[test]
fn what_can_be_seen_or_may_come_is_not() {
    for html in [
        "<b class=turn></b>",
        "<b class=fade>x</b>",
        // Nothing of it shows now, but it will.
        "<b style='opacity:0' class=fade>x</b>",
        "<b style='visibility:hidden' class=show>x</b>",
        "<div style='visibility:hidden'><b class=fade><i style='visibility:visible'>x</i></b></div>",
        "<b class=come>x</b>",
        "<div style='position:absolute;top:5100px'><b class=back>x</b></div>",
        "<div class=away><b class=over>x</b></div>",
        "<div class=away><b class=far>x</b></div>",
        // What is around it brings it here.
        "<div style='position:absolute;top:5100px' class=back><b class=fade>x</b></div>",
        "<div style='position:absolute;top:5100px;transform:translateY(-5000px)'><b class=fade>x</b></div>",
        // It isn't in the box that cuts others off, nor where its parent is.
        "<div style='height:0;overflow:hidden'><b style='position:absolute;top:0' class=fade>x</b></div>",
        "<b style='margin-top:7000px' class=fade>x<i style='position:absolute;top:0'>y</i></b>",
        "<div class=away><b class=fade>x<i style='position:fixed;top:0'>y</i></b></div>",
        // The rest of the page moves along.
        "<b class=grow>x</b><p>y",
    ] {
        assert!(!unseen(html, 0.0), "{html}");
    }
    // The page's background goes on below what it is set on.
    assert!(!unseen(
        "<style>html { height: 9000px } body { height: 50px; animation: paint 1s infinite }
         @keyframes paint { to { background-color: red } }</style>",
        5000.0
    ));
    // One that can be seen is enough.
    assert!(!unseen(
        "<div class=away><b class=turn></b></div><b class=turn></b>",
        0.0
    ));
}

#[test]
fn nothing_moves_where_nothing_is_shown() {
    let (mut s, r) = page(
        "<div id=o style='display:none'><p id=m><b class=turn></b></p></div>
         <style>#t { transition: opacity 1s }</style>",
    );
    assert_eq!(runs(&s), 0);
    let o: NodeId = s.doc.get_element_by_id("o").unwrap();
    let mut before = r;
    for (style, want) in [("", 1), ("display:none", 0), ("", 1)] {
        s.doc.set_attr(o, "style", style);
        s.restyle();
        before = s.render(800.0, &FixedMeasurer);
        assert_eq!(runs(&s), want, "{style:?}");
    }
    // It goes on from its beginning.
    let m = s.doc.motion.lock();
    let a = m.anims.values().next().unwrap();
    assert!(a.pending || a.time(m.now) == Some(0.0), "{a:?}");
    drop(m);
    drop(before);
}

#[test]
fn the_next_news_of_animations() {
    let (s, _) = page("<b style='animation: fade 2s 1s 3'>x</b>");
    {
        // They begin and are told about with the first frames.
        let mut m = s.doc.motion.lock();
        m.take_notices();
        assert_eq!(m.next_news(false), Some(1100.0));
        m.tick(1200.0);
        assert_eq!(m.next_news(false), None, "`animationstart` is to be told");
        m.take_notices();
        assert_eq!(m.next_news(false), Some(7100.0));
        assert_eq!(m.next_news(true), Some(3100.0));
        m.tick(8000.0);
        m.take_notices();
        assert_eq!(m.next_news(true), Some(f64::INFINITY));
    }
}
