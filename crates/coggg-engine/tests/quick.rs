//! Pages that change: what is worked out quickly has to come out as if
//! everything was done again. Random changes to random pages are made and
//! compared (4.0).

use coggg_engine::dom::{ElementData, NodeData, NodeId, Ns};
use coggg_engine::{FixedMeasurer, StyledDocument};

/// Numbers that look random and are the same each time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n.max(1)
    }
    fn pick<'a>(&mut self, l: &[&'a str]) -> &'a str {
        l[self.roll(l.len())]
    }
}

const CLASSES: &[&str] = &["a", "b", "c", "d", "row", "col", "fl", "ab", "x y", "grid"];

const RULES: &[&str] = &[
    ".a { color: red } .b { color: green } .a .b { color: blue; margin: 3px }",
    ".a > .c { padding: 4px } .c + .d { border: 1px solid } .a ~ .b { font-weight: bold }",
    ".row { display: flex; gap: 5px } .row > * { flex: 1 } .col { width: 40% }",
    "p:first-child { margin-top: 0 } div:last-child { margin-bottom: 9px } li:nth-child(2n) { color: gray }",
    ".fl { float: left; width: 60px } .ab { position: absolute; top: 5px; left: 9px }",
    ".b::before { content: 'x' } .c:hover::after { content: attr(title) } .d::after { content: '' ; display: block }",
    "div:has(> .a) { background: yellow } .b:has(+ .c) { text-indent: 5px } body:has(.x) p { color: teal }",
    ".x { --k: 7px; font-size: 20px } .y { padding: var(--k, 2px); width: 5em }",
    "p:empty { height: 11px } span:not(.a) { letter-spacing: 1px } :is(.a, .b) > span { color: brown }",
    "[title] { border-left: 2px solid red } [title=t1] ~ p { margin-left: 8px } #i3 > p { color: navy }",
    ".c { overflow: hidden; height: 50px } .d { overflow: auto; max-height: 40px }",
    ".b { transition: color 1s } .d:hover { color: orange } .a:hover .c { display: none }",
    ".grid { display: grid; grid-template-columns: 1fr 2fr; gap: 3px } .grid > .a { grid-column: 2 }",
    ".y { position: relative; top: 3px } .x { display: inline-block; vertical-align: top }",
    "li.b { list-style-type: decimal } .a li { display: list-item } ul.c { padding: 0 }",
    ":not(p):nth-last-child(2) { padding-top: 1px } p + p { margin-top: 2px } .b:only-child { color: lime }",
    "html { font-size: 15px } p { font-size: 1.1rem } .row p { width: 50% } .col { height: 100% }",
    ".c { position: sticky; top: 4px } .d { position: fixed; right: 3px; width: 50px } .ab { position: static; float: right; clear: left }",
    "section { column-count: 2 } .a { opacity: .5 } .b { z-index: 2; position: relative } ul { list-style: upper-roman inside }",
    ".grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(70px, 1fr)); height: 120px } .row { display: flex; flex-wrap: wrap; align-items: center; height: 90px }",
    ".col { display: flex; flex-direction: column; min-height: 80px; justify-content: space-between } .fl { height: 50%; margin: auto }",
    "td { vertical-align: middle; border: 1px solid } table { border-collapse: collapse; width: 90% } tr.b { height: 40px }",
    "h2 { margin: 1em 5% } .a { margin: -4px 0 } .b { width: fit-content; max-width: 70% } .c { white-space: pre-wrap } .d { text-align: center; line-height: 2 }",
    "@media (min-width: 600px) { .a { padding: 6px } .row { display: block } } .b { font-size: 3vw } .c { width: calc(50% - 3px); box-sizing: border-box }",
    "ol { counter-reset: n } li::before { counter-increment: n; content: counter(n) } .x { counter-increment: n 2 } bdi::after { content: counter(n) }",
    ".a { border-radius: 6px; background: #eee } .b { box-shadow: 1px 2px 3px red } .c { overflow: hidden; border-radius: 9px } .d { background: linear-gradient(red, blue) }",
    ".a { visibility: hidden } .b { visibility: visible; text-decoration: underline } .d { filter: blur(1px) } .x { text-shadow: 1px 1px 2px gray }",
    "span.a { opacity: .4 } .fl { opacity: .7 } .c { clip-path: inset(2px) } body { background: #fafafa }",
    ".b { animation: go 4s infinite } @keyframes go { to { color: red; background: blue; opacity: .2 } } .c { animation: by 3s infinite } @keyframes by { to { transform: translate(9px); left: 5px } }",
    ".a { text-wrap: balance } .b { text-align: justify; text-align-last: center } .c { white-space: pre-wrap; tab-size: 3 } .d { display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2; overflow: hidden }",
    "input, textarea, img { height: 60% } .row { display: flex; height: 70px } .grid { display: grid; height: 90px } .b { contain: layout } .c { align-content: center; height: 80px }",
    ".a { width: min-content } .b { width: max-content; max-width: 100% } .c { min-height: 50%; aspect-ratio: 2 } .d { overflow-wrap: anywhere; text-indent: 9px hanging } .fl { float: right; shape-margin: 0 }",
    ".d { display: table } .a.b { display: contents } .c .d { transform: translate(3px, 4px) }",
    ".b { animation: go 4s infinite } .d { transition: background 2s } .d:hover { background: red } @keyframes go { to { background: blue; opacity: .2 } } .a, p { background-color: inherit; opacity: inherit }",
    ".a { --k: 3px; --m: var(--k) } .b { --k: initial } .c { padding: var(--m, 1px); color: var(--n, currentColor); outline: 1px solid } .d { --n: blue } .x { --m: 5em; margin: var(--m) }",
    ".row, .d { container-type: inline-size } @container (min-width: 200px) { .a { color: purple; width: 20cqw } p { --k: 2cqi } } p { margin-left: var(--k, 0) }",
    ".d { animation: turn 2s infinite } @keyframes turn { to { --k: 20px } } .a { height: var(--k, 4px) } .c { --m: var(--k); width: calc(var(--m, 1px) * 2) }",
    ":nth-child(3n+1) { --q: 4px; text-indent: var(--q) } :nth-last-of-type(2) { color: olive } :first-child > * { font-size: 1.1em } .b { border-top: 2px solid }",
];

const TAGS: &[&str] = &[
    "div", "div", "div", "p", "span", "span", "ul", "li", "b", "section", "ol", "textarea",
    "table", "tr", "td", "h2", "img", "input", "bdi", "button", "br",
];

fn words(d: &mut Dice) -> String {
    let n = d.roll(9);
    let all = [
        "one",
        "some",
        "longer",
        "word",
        "page",
        "of",
        "it",
        "\u{5d0}\u{5d1}",
        "never-ending",
    ];
    (0..n).map(|_| d.pick(&all)).collect::<Vec<_>>().join(" ")
}

fn part(d: &mut Dice, depth: usize, out: &mut String) {
    let tag = d.pick(TAGS);
    let mut attrs = String::new();
    if d.roll(3) > 0 {
        attrs.push_str(&format!(" class=\"{}\"", d.pick(CLASSES)));
    }
    if d.roll(6) == 0 {
        attrs.push_str(&format!(" title=t{}", d.roll(3)));
    }
    if d.roll(9) == 0 {
        attrs.push_str(&format!(" id=i{}", d.roll(6)));
    }
    if d.roll(12) == 0 {
        attrs.push_str(d.pick(&[
            " dir=auto",
            " dir=rtl",
            " style='width:80px'",
            " style='float:right'",
            " hidden",
        ]));
    }
    out.push_str(&format!("<{tag}{attrs}>"));
    if matches!(tag, "img" | "input") {
        return;
    }
    if matches!(tag, "div" | "p" | "span" | "section") && d.roll(8) == 0 {
        let css = d.pick(&[
            "::slotted(p) { color: red }",
            ":host { display: flex }",
            ":host(.a) { padding: 3px }",
            ".b { float: left }",
        ]);
        out.push_str(&format!("<template shadowrootmode=open><style>{css} .a {{ margin: 2px }}</style><p class=b>in</p>"));
        out.push_str(d.pick(&[
            "<slot></slot>",
            "<div class=a><slot name=s>else</slot></div><slot></slot>",
            "",
        ]));
        out.push_str("</template>");
    }
    for _ in 0..d.roll(5) {
        if depth > 5 || d.roll(2) == 0 {
            out.push_str(&words(d));
        } else {
            part(d, depth + 1, out);
        }
    }
    out.push_str(&format!("</{tag}>"));
}

fn page(d: &mut Dice) -> StyledDocument {
    let mut css = String::new();
    for r in RULES {
        if d.roll(3) == 0 {
            css.push_str(r);
        }
    }
    let mut body = String::new();
    for _ in 0..d.roll(12) + 3 {
        part(d, 0, &mut body);
    }
    StyledDocument::from_html(&format!(
        "<!DOCTYPE html><style>{css}</style><body>{body}</body>"
    ))
}

/// One random change, as a script would make it.
fn change(p: &mut StyledDocument, d: &mut Dice) -> String {
    let body = p.doc.body().unwrap();
    let all: Vec<NodeId> = p.doc.descendants(body);
    let made = |n: &NodeId| {
        p.doc.is_generated(*n) || p.doc.parent(*n).is_some_and(|q| p.doc.is_generated(q))
    };
    let all: Vec<NodeId> = all.into_iter().filter(|n| !made(n)).collect();
    let elements: Vec<NodeId> = all
        .iter()
        .copied()
        .filter(|n| p.doc.element(*n).is_some())
        .collect();
    let texts: Vec<NodeId> = all
        .iter()
        .copied()
        .filter(|n| p.doc.element(*n).is_none())
        .collect();
    let e = elements[d.roll(elements.len())];
    let what = d.roll(12);
    let label = p.doc.label(e);
    match what {
        0..=2 if !texts.is_empty() => {
            let t = texts[d.roll(texts.len())];
            let w = words(d);
            p.doc.set_text(t, &w);
            format!("text {} = {w}", t.0)
        }
        3 | 4 => {
            let c = d.pick(CLASSES);
            p.doc.set_attr(e, "class", c);
            format!("{label} ({}) class = {c}", e.0)
        }
        5 => {
            let (n, v) = [
                ("title", "t1"),
                ("title", "zz"),
                ("id", "i3"),
                ("style", "margin:7px"),
                ("style", "display:none"),
                ("dir", "auto"),
                ("value", "typed"),
                ("slot", "s"),
                ("colspan", "2"),
            ][d.roll(9)];
            p.doc.set_attr(e, n, v);
            format!("{label} ({}) {n} = {v}", e.0)
        }
        6 => {
            let n = ["class", "title", "style", "id", "hidden"][d.roll(5)];
            p.doc.remove_attr(e, n);
            format!("{label} ({}) without {n}", e.0)
        }
        7 if e != body => {
            p.doc.detach(e);
            format!("{label} ({}) away", e.0)
        }
        8 if e != body => {
            let to = elements[d.roll(elements.len())];
            if p.doc.contains(e, to) {
                return "nothing".into();
            }
            p.doc.detach(e);
            p.doc.append(to, e);
            format!("{label} ({}) moved into {}", e.0, to.0)
        }
        9 => {
            let old = p.doc.state.clone();
            let hover = (d.roll(4) > 0).then_some(e);
            p.doc.state = coggg_engine::dom::DynamicState { hover, ..old };
            format!("hover {label}")
        }
        10 if e != body => {
            let new = p.doc.duplicate(e, true);
            let up = p.doc.parent(e).unwrap();
            p.doc.insert_before(up, new, e);
            format!("{label} ({}) twice", e.0)
        }
        _ => {
            let new = p.doc.create(NodeData::Element(ElementData {
                tag: d.pick(TAGS).into(),
                attrs: vec![("class".into(), d.pick(CLASSES).into())],
                ns: Ns::Html,
            }));
            let w = words(d);
            p.doc.set_text_children(new, &w);
            let kids = p.doc.node(e).children.clone();
            match kids.get(d.roll(kids.len() + 1)) {
                Some(k) if !p.doc.is_generated(*k) => p.doc.insert_before(e, new, *k),
                _ => p.doc.append(e, new),
            }
            format!("new {} in {label} ({})", p.doc.label(new), e.0)
        }
    }
}

#[test]
fn random_changes_come_out_as_if_all_was_done_again() {
    let set = |n: &str, or: u64| {
        std::env::var(n)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(or)
    };
    let (from, count) = (set("QUICK_FROM", 1), set("QUICK_COUNT", 150));
    coggg_engine::check_quick(true);
    let m = FixedMeasurer;
    for seed in from..from + count {
        let mut d = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut p = page(&mut d);
        let mut width = [320.0, 700.0, 1100.0][d.roll(3)];
        let mut log = Vec::new();
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut now = 0.0;
            p.begin();
            p.render(width, &m);
            for _ in 0..12 {
                for _ in 0..d.roll(3) + 1 {
                    log.push(change(&mut p, &mut d));
                }
                if std::env::var_os("QUICK_SHOW").is_some() {
                    std::fs::write(
                        "/tmp/quick.html",
                        p.doc.outer_html(p.doc.document_element().unwrap()),
                    )
                    .unwrap();
                }
                if d.roll(15) == 0 {
                    width = 1000.0 - width / 2.0;
                    log.push(format!("{width} wide"));
                }
                p.restyle();
                let mut r = p.render(width, &m);
                log.push("--".into());
                for _ in 0..3 {
                    let at = (
                        d.roll(width as usize) as f32,
                        d.roll(r.layout.height as usize + 9) as f32,
                    );
                    coggg_engine::hit::hit_test_at(&r.layout, at, (0.0, 0.0));
                }
                if p.doc.motion.lock().waits() || d.roll(3) == 0 {
                    now += 100.0 + d.roll(900) as f64;
                    p.doc.motion.lock().tick(now);
                    p.animate(&mut r, &m, &Default::default());
                }
            }
        }));
        if run.is_err() {
            panic!("seed {seed}: after {log:#?}");
        }
    }
}
