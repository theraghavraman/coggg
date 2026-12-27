//! Page scripts against CoGgg's document tree.

use coggg_engine::dom::Document;
use coggg_engine::html;
use coggg_script::{collect_scripts, Env, EventInit, PageScript, ScriptSource};

fn env() -> Env {
    Env {
        url: "https://example.com/dir/page.html?q=1#top".into(),
        viewport: (1000.0, 800.0),
        ..Default::default()
    }
}

fn page(html_text: &str) -> (PageScript, Document) {
    (PageScript::new(), html::parse(html_text))
}

fn eval(ps: &mut PageScript, doc: &mut Document, code: &str) -> String {
    let (v, out) = ps.eval(doc, env(), code);
    assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
    v
}

#[test]
fn scripts_read_and_change_the_tree() {
    let (mut ps, mut doc) =
        page(r#"<title>T</title><div id=a class="x y"><p>one</p><p>two</p></div>"#);
    assert_eq!(eval(&mut ps, &mut doc, "document.title"), "T");
    assert_eq!(
        eval(
            &mut ps,
            &mut doc,
            "document.querySelectorAll('#a p').length"
        ),
        "2"
    );
    assert_eq!(
        eval(
            &mut ps,
            &mut doc,
            "document.getElementById('a').classList.contains('y')"
        ),
        "true"
    );
    let (_, out) = ps.eval(
        &mut doc,
        env(),
        "const p = document.createElement('p'); p.textContent = 'three'; p.className = 'new';
         document.getElementById('a').appendChild(p);
         document.querySelector('p').remove();
         document.title = 'Changed'",
    );
    assert!(out.mutated);
    let a = doc.get_element_by_id("a").unwrap();
    assert_eq!(doc.text_content(a), "twothree");
    assert_eq!(doc.title().as_deref(), Some("Changed"));
    // The same node is the same object.
    assert_eq!(
        eval(
            &mut ps,
            &mut doc,
            "document.body.firstChild === document.getElementById('a')"
        ),
        "true"
    );
}

#[test]
fn inner_html_style_dataset_and_attributes() {
    let (mut ps, mut doc) = page("<div id=a data-user-id=7></div>");
    eval(
        &mut ps,
        &mut doc,
        "const a = document.getElementById('a');
         a.innerHTML = '<b>bold</b> &amp; <i>it</i><script>window.ran = 1</script>';
         a.style.backgroundColor = 'red'; a.style.marginTop = '4px';
         a.setAttribute('title', 'hi'); a.dataset.state = 'open'; a.hidden = true;",
    );
    let a = doc.get_element_by_id("a").unwrap();
    let el = doc.element(a).unwrap();
    assert_eq!(
        el.attr("style"),
        Some("background-color: red; margin-top: 4px;")
    );
    assert_eq!(el.attr("data-state"), Some("open"));
    assert!(el.attr("hidden").is_some());
    assert_eq!(
        doc.text_content(a).trim_end_matches("window.ran = 1"),
        "bold & it"
    );
    assert_eq!(
        eval(&mut ps, &mut doc, "typeof window.ran"),
        "undefined",
        "innerHTML scripts don't run"
    );
    assert_eq!(
        eval(
            &mut ps,
            &mut doc,
            "document.getElementById('a').dataset.userId"
        ),
        "7"
    );
    assert_eq!(
        eval(
            &mut ps,
            &mut doc,
            "document.getElementById('a').innerHTML.slice(0, 20)"
        ),
        "<b>bold</b> &amp; <i"
    );
}

#[test]
fn events_bubble_and_can_be_prevented() {
    let (mut ps, mut doc) = page(
        r#"<div id=outer><a id=link href="/x">go</a></div><button id=b onclick="document.body.dataset.inline='1'">b</button>"#,
    );
    eval(
        &mut ps,
        &mut doc,
        "window.log = [];
         document.getElementById('outer').addEventListener('click', e => log.push('outer:' + e.target.id));
         document.getElementById('link').addEventListener('click', e => { log.push('link'); e.preventDefault(); });
         document.addEventListener('click', () => log.push('doc'), true);",
    );
    let link = doc.get_element_by_id("link").unwrap();
    let out = ps.dispatch(&mut doc, env(), link, "click", &EventInit::default());
    assert!(out.default_prevented);
    assert_eq!(
        eval(&mut ps, &mut doc, "log.join(',')"),
        "doc,link,outer:link"
    );
    let b = doc.get_element_by_id("b").unwrap();
    let out = ps.dispatch(&mut doc, env(), b, "click", &EventInit::default());
    assert!(!out.default_prevented);
    assert_eq!(eval(&mut ps, &mut doc, "document.body.dataset.inline"), "1");
}

#[test]
fn page_scripts_run_in_order_and_fire_load_events() {
    let mut doc = html::parse(
        r#"<p id=out></p>
        <script>var order = ['a']; document.addEventListener('DOMContentLoaded', () => order.push('ready'));
        window.addEventListener('load', () => { order.push('load'); document.getElementById('out').textContent = order.join(','); });</script>
        <script type="module">order.push('module')</script>
        <script>order.push('b')</script>"#,
    );
    let scripts: Vec<ScriptSource> = collect_scripts(&mut doc)
        .into_iter()
        .map(|(n, url, text)| ScriptSource {
            node: Some(n),
            url,
            text,
        })
        .collect();
    assert_eq!(scripts.len(), 2, "modules are skipped");
    let mut ps = PageScript::new();
    let out = ps.run(&mut doc, env(), &scripts);
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    let p = doc.get_element_by_id("out").unwrap();
    assert_eq!(doc.text_content(p), "a,b,ready,load");
}

#[test]
fn timers_run_when_due() {
    let (mut ps, mut doc) = page("<p id=p>0</p>");
    eval(
        &mut ps,
        &mut doc,
        "let n = 0; const id = setInterval(() => { n++; document.getElementById('p').textContent = n; if (n === 3) clearInterval(id); }, 100);
         setTimeout(() => document.body.dataset.done = 'yes', 250);",
    );
    // Counted from when they were set, a moment after the script began.
    let first = ps.next_timer().unwrap();
    assert!((100.0..140.0).contains(&first), "{first}");
    for t in [150.0, 250.0, 350.0, 450.0] {
        let mut e = env();
        e.now_ms = t;
        ps.run_timers(&mut doc, e);
    }
    let p = doc.get_element_by_id("p").unwrap();
    assert_eq!(doc.text_content(p), "3");
    assert_eq!(ps.next_timer(), None);
    assert_eq!(eval(&mut ps, &mut doc, "document.body.dataset.done"), "yes");
}

#[test]
fn location_cookies_and_errors() {
    let (mut ps, mut doc) = page("<p>x</p>");
    assert_eq!(
        eval(
            &mut ps,
            &mut doc,
            "location.pathname + location.search + location.hash"
        ),
        "/dir/page.html?q=1#top"
    );
    assert_eq!(
        eval(&mut ps, &mut doc, "new URL('../a?b=2', location.href).href"),
        "https://example.com/a?b=2"
    );
    let (_, out) = ps.eval(
        &mut doc,
        env(),
        "document.cookie = 'theme=dark; path=/'; location.href = 'next.html'",
    );
    assert_eq!(out.set_cookies, vec!["theme=dark; path=/".to_string()]);
    assert_eq!(
        out.navigate,
        Some(("https://example.com/dir/next.html".into(), false))
    );
    let (_, out) = ps.eval(&mut doc, env(), "undefinedFunction()");
    assert!(out.errors[0].contains("ReferenceError"), "{:?}", out.errors);
    let (_, out) = ps.eval(&mut doc, env(), "while (true) {}");
    assert!(!out.errors.is_empty(), "runaway loops are stopped");
}

#[test]
fn inserted_scripts_run_and_external_ones_are_requested() {
    let (mut ps, mut doc) = page("<p id=p></p>");
    let (_, out) = ps.eval(
        &mut doc,
        env(),
        "const s = document.createElement('script'); s.textContent = 'document.getElementById(\"p\").textContent = \"inline ran\"';
         document.body.appendChild(s);
         const e = document.createElement('script'); e.src = '/lib.js'; document.head.appendChild(e);",
    );
    let p = doc.get_element_by_id("p").unwrap();
    assert_eq!(doc.text_content(p), "inline ran");
    let files: Vec<&str> = out.load_scripts.iter().map(|(_, s)| s.as_str()).collect();
    assert_eq!(files, ["/lib.js"]);
}

#[test]
fn scripts_scroll_boxes() {
    let (mut ps, mut doc) = page("<div id=b style='height:20px;overflow:auto'><p>x</p></div>");
    assert_eq!(
        eval(&mut ps, &mut doc, "document.getElementById('b').scrollTop"),
        "0"
    );
    eval(
        &mut ps,
        &mut doc,
        "const b = document.getElementById('b'); b.scrollTop = 40; b.scrollBy(0, 5)",
    );
    assert_eq!(
        eval(&mut ps, &mut doc, "document.getElementById('b').scrollTop"),
        "45"
    );
    let b = doc.get_element_by_id("b").unwrap();
    assert_eq!(doc.scroll.get(&b).copied(), Some(45.0));
}

/// One page must never take the browser down with it (2.2): each of these
/// ends in an error or a stopped page, not a freeze or a crash.
#[test]
fn hostile_scripts_are_contained() {
    use std::time::{Duration, Instant};
    for (code, stops) in [
        // Loops spread over functions, callbacks, promises and built-ins.
        (
            "function f(){for(let i=0;i<1e7;i++);} for(let i=0;i<1e7;i++) f();",
            true,
        ),
        (
            "[1].forEach(function f(){for(let i=0;i<1e6;i++);[1,2].forEach(f)})",
            false,
        ),
        ("function f(){return Promise.resolve().then(f)} f()", true),
        ("Array.prototype.indexOf.call({length:2**53-1},1)", true),
        ("/(a+)+$/.test('a'.repeat(40)+'b')", true),
        (
            "try{for(;;){let x=[1,2,3].map(y=>y)}}catch(e){for(;;);}",
            true,
        ),
        // Growth and nesting.
        ("let s='x';while(true)s+=s", false),
        ("eval('['.repeat(1e5))", false),
        ("eval('1'+'+1'.repeat(1e6))", false),
        ("eval('!'.repeat(1e6)+'1')", false),
        (
            "let o={};for(let i=0;i<1e5;i++)o={o};JSON.stringify(o)",
            false,
        ),
        ("let a=[];for(let i=0;i<1e5;i++)a=[a];String(a)", false),
        ("(function f(){f()})()", false),
    ] {
        let mut doc = coggg_engine::html::parse("<p id=a>text</p>");
        let mut ps = coggg_script::PageScript::new();
        ps.set_time_limits(Duration::from_millis(1500), Duration::from_millis(500));
        let t = Instant::now();
        let out = ps.run(
            &mut doc,
            coggg_script::Env::default(),
            &[coggg_script::ScriptSource {
                node: None,
                url: None,
                text: code.into(),
            }],
        );
        assert!(!out.errors.is_empty(), "{code}");
        if stops {
            assert!(ps.stopped(), "{code}: {:?}", out.errors);
        }
        assert!(t.elapsed() < Duration::from_secs(20), "{code}");
        assert!(doc.get_element_by_id("a").is_some(), "the page is intact");
    }
}

#[test]
fn scripts_cant_nest_elements_without_end() {
    let mut doc = coggg_engine::html::parse("<body><p id=a>text</p>");
    let mut ps = coggg_script::PageScript::new();
    let out = ps.run(
        &mut doc,
        coggg_script::Env::default(),
        &[coggg_script::ScriptSource {
            node: None,
            url: None,
            text: "let p=document.body;for(let i=0;i<3000;i++){let d=document.createElement('div');p.appendChild(d);p=d}".into(),
        }],
    );
    assert!(out.errors.iter().any(|e| e.contains("too deeply")));
    assert!(!doc.limit_depth(coggg_script::MAX_SCRIPT_TREE_DEPTH));
}

#[test]
fn custom_elements_are_upgraded_and_told_what_happens_to_them() {
    let (mut ps, mut doc) = page(
        "<my-menu open=yes><b>old</b></my-menu><div id=d></div>
         <script></script>",
    );
    let define = "
        window.log = [];
        class Menu extends HTMLElement {
            static get observedAttributes() { return ['open']; }
            constructor() { super(); this.made = true; log.push('new ' + this.localName); }
            connectedCallback() { this.innerHTML = '<i>menu</i>'; log.push('in'); }
            disconnectedCallback() { log.push('out'); }
            attributeChangedCallback(n, a, b) { log.push(n + ':' + a + '>' + b); }
            get size() { return this.children.length; }
        }
        customElements.whenDefined('my-menu').then(() => log.push('known'));
        customElements.define('my-menu', Menu);
        log.join(' ')";
    assert_eq!(
        eval(&mut ps, &mut doc, define),
        "new my-menu open:null>yes in"
    );
    assert_eq!(
        eval(
            &mut ps,
            &mut doc,
            "const m = document.querySelector('my-menu');
             [m.made, m.size, m.textContent, m instanceof Menu0(), m === document.querySelector('my-menu')].join(' ');
             function Menu0() { return customElements.get('my-menu'); }"
        ),
        "true 1 menu true true"
    );
    // Inserted, changed and removed ones.
    assert_eq!(
        eval(
            &mut ps,
            &mut doc,
            "log.length = 0;
             const d = document.getElementById('d');
             d.innerHTML = '<p><my-menu></my-menu></p>';
             const e = document.createElement('my-menu');
             d.appendChild(e);
             e.setAttribute('open', 'a'); e.setAttribute('other', 'a'); e.removeAttribute('open');
             e.remove();
             log.join(' ')"
        ),
        "new my-menu in new my-menu in open:null>a open:a>null out"
    );
    assert_eq!(
        eval(
            &mut ps,
            &mut doc,
            "const Made = customElements.get('my-menu');
             const n = new Made();
             [n.localName, n.made, n.isConnected].join(' ')"
        ),
        "my-menu true false"
    );
    // What isn't allowed.
    assert_eq!(
        eval(
            &mut ps,
            &mut doc,
            "const tries = [() => customElements.define('menu', class extends HTMLElement {}),
                 () => customElements.define('my-menu', class extends HTMLElement {}),
                 () => new HTMLElement()];
             tries.map((f) => { try { f(); return 'fine'; } catch (e) { return 'no'; } }).join(' ')"
        ),
        "no no no"
    );
}

#[test]
fn elements_are_reachable_by_their_id() {
    let (mut ps, mut doc) = page("<p id=total>5</p><p id=name>n</p><p id=mine>m</p>");
    assert_eq!(eval(&mut ps, &mut doc, "total.textContent"), "5");
    assert_eq!(
        eval(
            &mut ps,
            &mut doc,
            "window.total === document.getElementById('total')"
        ),
        "true"
    );
    // The page's own names win, and unknown ones are still errors.
    assert_eq!(
        eval(
            &mut ps,
            &mut doc,
            "var mine = 7; total = 8;
             let e = ''; try { nothing } catch (x) { e = x.name }
             [mine, total, e, typeof nothing, 'total' in window, String(window)].join(' ')"
        ),
        "7 8 ReferenceError undefined true [object Window]"
    );
}

#[test]
fn window_listeners_need_no_window_in_front() {
    let (mut ps, mut doc) = page("<p>x</p>");
    let code = "let n = 0; const f = () => n++;
        addEventListener('custom', f);
        window.addEventListener('custom', () => n += 10);
        dispatchEvent(new Event('custom'));
        removeEventListener('custom', f);
        window.dispatchEvent(new Event('custom')); n";
    assert_eq!(eval(&mut ps, &mut doc, code), "21");
}

#[test]
fn watchers_hear_what_was_beside_a_node() {
    let mut ps = PageScript::new();
    let mut doc = html::parse("<ul id=u><li id=a><li id=b><li id=c></ul>");
    let code = "const seen = []; new MutationObserver((l) => { for (const r of l) seen.push([...r.addedNodes].map((n) => '+' + n.id).join('') + [...r.removedNodes].map((n) => '-' + n.id).join('') + ' ' + (r.previousSibling || {}).id + ' ' + (r.nextSibling || {}).id); }).observe(u, { childList: true });
        b.remove(); u.append(a); u.insertAdjacentHTML('afterbegin', '<li id=d>');";
    let (_, out) = ps.eval(&mut doc, env(), code);
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    let (v, _) = ps.eval(&mut doc, env(), "seen.join()");
    assert_eq!(v, "-b a c,-a undefined c,+a c undefined,+d undefined c");
}
