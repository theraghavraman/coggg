//! Offline fixtures for the reading problems found on real documentation
//! pages (pypi.org project pages) in Cognet 0.3. Each test reproduces one
//! problem in a few lines of HTML.

use cognet_engine::image::{ImageEntry, ImageFormat, ImageSet, ImageStatus, RgbaImage};
use cognet_engine::inspect::BoxInfo;
use cognet_engine::style::{FontFamily, Position, Property};
use cognet_engine::{FixedMeasurer, Paint, StyledDocument};
use std::sync::Arc;

fn styled(html: &str) -> StyledDocument {
    StyledDocument::from_html(html)
}

fn family(s: &StyledDocument, r: &cognet_engine::Rendering, id: &str) -> FontFamily {
    let _ = r;
    let n = s.doc.get_element_by_id(id).unwrap();
    s.styles_at(1000.0).get(n).unwrap().font_family
}

#[test]
fn named_fonts_cognet_lacks_fall_through_to_the_generic_family() {
    // pypi.org: `.docutils.literal, code, pre { font-family: Source Code Pro,
    // monospace }` rendered code in the sans face.
    let s = styled(
        r#"<style>
        code { font-family: "Source Code Pro", monospace }
        .unquoted { font-family: Source Code Pro, monospace }
        .body { font-family: Source Sans\ 3, Helvetica, arial, sans-serif }
        .serif { font-family: "Iowan Old Style", Georgia, serif }
        .unknown { font-family: "Inter" }
        .fira { font-family: "Fira Code" }
        </style>
        <p><code id=c>x</code> <span class=unquoted id=u>y</span> <span class=body id=b>z</span>
        <span class=serif id=s>w</span> <span class=unknown id=k>v</span> <span class=fira id=f>u</span></p>"#,
    );
    let r = s.render(1000.0, &FixedMeasurer);
    assert_eq!(family(&s, &r, "c"), FontFamily::Monospace);
    assert_eq!(family(&s, &r, "u"), FontFamily::Monospace);
    assert_eq!(family(&s, &r, "b"), FontFamily::SansSerif);
    assert_eq!(family(&s, &r, "s"), FontFamily::Serif);
    // Only names Cognet doesn't know: still valid, drawn in the sans face.
    assert_eq!(family(&s, &r, "k"), FontFamily::SansSerif);
    // A "… Code" font with no generic fallback is a code font.
    assert_eq!(family(&s, &r, "f"), FontFamily::Monospace);
    // The code fragment is painted with the mono face.
    let code = s.doc.get_element_by_id("c").unwrap();
    let mono = r.display.items.iter().any(|it| {
        it.node == Some(code)
            || matches!(&it.paint, Paint::Text { text, font, .. } if text == "x" && font.mono)
    });
    assert!(mono);
}

#[test]
fn screen_reader_only_text_is_not_rendered() {
    // pypi.org: `.sr-only` labels and `.skip-to-content` showed up as stray
    // text ("Search PyPI", "Skip to main content") in the page.
    let s = styled(
        r##"<style>
        body { margin: 0 } p { margin: 0 }
        .sr-only { position: absolute; width: 1px; height: 1px; margin: -1px; overflow: hidden; }
        .skip { position: absolute; left: -10000px; top: auto; }
        .offtop { position: fixed; top: -9999px; }
        .badge { position: absolute; padding: 0 4px; }
        .tiny-inflow { width: 1px; height: 1px; }
        </style>
        <a id=skip class=skip href="#main">Skip to main content</a>
        <p id=p><label id=label class=sr-only>Search the docs</label>Search
        <span id=fixed class=offtop>Off the top</span><span id=badge class=badge>New</span>
        <span id=inflow class=tiny-inflow>Still here</span></p>"##,
    );
    let r = s.render(1000.0, &FixedMeasurer);
    let text: String = r
        .display
        .items
        .iter()
        .filter_map(|it| match &it.paint {
            Paint::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    for gone in ["Skip", "docs", "Off the top"] {
        assert!(!text.contains(gone), "{gone:?} still painted in {text:?}");
    }
    // Positioned elements with a normal size stay (Cognet keeps them in flow),
    // and a 1px box that isn't positioned is not the pattern.
    assert!(text.contains("New"));
    assert!(text.contains("Still"));

    // The inspector says why the label has no box, and keeps its display.
    let label = s.doc.get_element_by_id("label").unwrap();
    let e = s.explain(&r, label).unwrap();
    match &e.box_info {
        BoxInfo::NotRendered(why) => assert!(why.contains("visually hidden"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(e
        .style_notes
        .iter()
        .any(|n| n.contains("position: absolute with a 1px×1px box")));
    let display = e.property(Property::Display).unwrap();
    assert_eq!(display.value, "inline");
    let pos = e.property(Property::Position).unwrap();
    assert_eq!(pos.value, "absolute");
    let st = s.styles_at(1000.0);
    let skip = s.doc.get_element_by_id("skip").unwrap();
    assert_eq!(st.get(skip).unwrap().position, Position::Absolute);
    assert!(st.get(skip).unwrap().hidden);
}

#[test]
fn inline_images_in_flex_items_paint_where_their_line_is() {
    // pypi.org: README badges (inline images) inside the description, an
    // item of a column flex container, were painted where the item was first
    // laid out, before the container moved it down, and overlapped the
    // heading above.
    let s = styled(
        r#"<style>
        body { margin: 0 } p, h1 { margin: 0 }
        .cols { display: flex; flex-direction: column; gap: 40px }
        .main { flex-grow: 3; flex-basis: 0px } .side { flex-grow: 1; flex-basis: 0px }
        </style>
        <p>Header text above the two columns.</p><p>More header text.</p>
        <div class=cols><div class=side>Side</div><div class=main><h1>Title</h1>
        <p><img id=ok src=ok.png alt=OK width=40><img id=bad src=bad.png alt=Broken></p></div></div>"#,
    );
    let mut set = ImageSet::default();
    for (id, status) in [
        (
            "ok",
            ImageStatus::Loaded(Arc::new(RgbaImage {
                width: 10,
                height: 10,
                pixels: vec![255; 400],
                format: ImageFormat::Png,
                encoded_bytes: 10,
                has_alpha: false,
                density: 1,
                frames: Vec::new(),
                live: None,
            })),
        ),
        ("bad", ImageStatus::Failed("blocked".into())),
    ] {
        let n = s.doc.get_element_by_id(id).unwrap();
        set.insert(
            n,
            ImageEntry {
                src: format!("{id}.png"),
                url: None,
                status,
            },
        );
    }
    let r = s.render_with_images(1000.0, &FixedMeasurer, &set);
    let h1 = r.layout.find(s.doc.find_first("h1").unwrap()).unwrap();
    let h1_bottom = h1.dims.border_box().bottom();
    for id in ["ok", "bad"] {
        let n = s.doc.get_element_by_id(id).unwrap();
        let frag = r.layout.inline_rects(n)[0];
        assert!(frag.y >= h1_bottom, "{id} fragment above the heading");
        // Every paint command of the image lies inside its fragment.
        for it in r.display.items.iter().filter(|it| it.node == Some(n)) {
            let b = it.bounds();
            assert!(
                b.x >= frag.x - 0.01
                    && b.y >= frag.y - 0.01
                    && b.right() <= frag.right() + 0.01
                    && b.bottom() <= frag.bottom() + 0.01,
                "{id}: {b:?} outside {frag:?}"
            );
        }
    }
}

#[test]
fn bundled_reading_demo_shows_each_fix() {
    let s = styled(include_str!("../../../demo/reading.html"));
    let r = s.render(1000.0, &FixedMeasurer);
    let st = s.styles_at(1000.0);
    let code = s.doc.get_element_by_id("code-block").unwrap();
    assert_eq!(st.get(code).unwrap().font_family, FontFamily::Monospace);
    for id in ["skip", "search-label", "sr-hint"] {
        let n = s.doc.get_element_by_id(id).unwrap();
        assert!(matches!(
            s.explain(&r, n).unwrap().box_info,
            BoxInfo::NotRendered(_)
        ));
    }
    // The absolutely positioned badge is blockified and painted where its
    // containing block puts it, not hidden.
    let pos = s.doc.get_element_by_id("positioned").unwrap();
    let badge = r.layout.find(pos).expect("badge laid out");
    assert!(badge.dims.content.width > 0.0 && !badge.lines.is_empty());
}
