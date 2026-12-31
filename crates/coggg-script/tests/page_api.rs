//! What frameworks and libraries use of the page (2.3). Expected values are
//! what Chrome gives.

use coggg_engine::dom::Document;
use coggg_engine::html;
use coggg_script::{Env, EventInit, PageScript, ScriptSource};

fn env() -> Env {
    Env {
        url: "https://example.com/dir/page.html?q=1".into(),
        viewport: (1000.0, 800.0),
        history_length: 1,
        ..Default::default()
    }
}

struct Page {
    ps: PageScript,
    doc: Document,
}

impl Page {
    fn new(text: &str) -> Page {
        Page {
            ps: PageScript::new(),
            doc: html::parse_scripted(text),
        }
    }

    #[track_caller]
    fn is(&mut self, code: &str, want: &str) {
        let (v, out) = self.ps.eval(&mut self.doc, env(), code);
        assert!(out.errors.is_empty(), "{code}: {:?}", out.errors);
        assert_eq!(v, want, "{code}");
    }
}

#[test]
fn lists_follow_the_tree() {
    let mut p =
        Page::new("<ul id=u><li>1<li>2<li>3</ul><form name=f><input name=q value=v></form>");
    p.is(
        "var u = document.getElementById('u'), k = u.children, l = u.getElementsByTagName('li'), n = 0;
         while (k.length) { u.removeChild(k[0]); n++; }
         [n, k.length, l.length, u.childNodes === u.childNodes, k[0] === undefined].join()",
        "3,0,0,true,true",
    );
    p.is(
        "u.setAttribute('b', 1); u.setAttribute('c', 2);
         var names = [...u.attributes].map(a => a.name + '=' + a.value).join();
         while (u.attributes.length) u.removeAttribute(u.attributes[0].name);
         names + '|' + u.outerHTML",
        "id=u,b=1,c=2|<ul></ul>",
    );
    p.is(
        "document.forms.f.elements.q.value + document.forms.length + (document.forms.nope === undefined)",
        "v1true",
    );
    p.is(
        "u.innerHTML = '<li>1</li><li>2</li>'; u.insertBefore(u.firstChild, u.firstChild);
         u.insertBefore(u.lastChild, u.firstChild); u.innerHTML",
        "<li>2</li><li>1</li>",
    );
}

#[test]
fn templates_keep_their_contents() {
    let mut p = Page::new("<template id=t><li class=a>1</li><li>2</li></template>");
    p.is(
        "var t = document.getElementById('t'), c = t.content.cloneNode(true);
         [t.content === t.content, t.childNodes.length, c.children.length, c.firstChild.className, t.innerHTML].join()",
        "true,0,2,a,<li class=\"a\">1</li><li>2</li>",
    );
    p.is(
        "var d = document.createElement('div'); d.innerHTML = '<template><b>x</b></template>';
         d.firstChild.content; d.cloneNode(true).firstChild.content.firstChild.outerHTML",
        "<b>x</b>",
    );
}

#[test]
fn scripts_put_into_the_page_run_at_once() {
    let mut p = Page::new("<p id=before>b</p>");
    p.is(
        "var s = document.createElement('script'); s.text = 'window.seen = document.currentScript === s';
         document.head.appendChild(s).parentNode.removeChild(s); String(window.seen) + document.currentScript",
        "truenull",
    );
    p.is(
        "var d = document.createElement('div'); d.innerHTML = '<script>window.no = 1</' + 'script>';
         document.body.append(d, d.cloneNode(true)); typeof window.no",
        "undefined",
    );
}

#[test]
fn what_a_script_writes_comes_right_after_it() {
    let mut p = Page::new("<p id=a>a</p><script id=s data-k=v>x</script><p id=z>z</p>");
    let node = p.doc.get_element_by_id("s");
    p.doc.scripts_run.insert(node.unwrap());
    let text = "var k = document.currentScript.dataset.k;
                document.write('<p id=w>wri'); document.write('tten <b>x</b></p><script>window.W = document.getElementById(\"w\").textContent</' + 'script>');
                var seen = W;";
    let source = ScriptSource {
        node,
        url: None,
        text: text.into(),
    };
    let out = p.ps.run(&mut p.doc, env(), &[source]);
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    p.is(
        "[k, seen, document.getElementById('w').previousElementSibling.id, document.body.lastElementChild.id].join()",
        "v,written x,s,z",
    );
}

#[test]
fn styles_are_checked_and_computed() {
    let mut p = Page::new("<div id=d>x</div>");
    p.is(
        "var d = document.getElementById('d'); d.style.color = 'red'; d.style.setProperty('--x', '1');
         d.style.marginTop = '4px'; d.style.width = 'zz'; d.style.willChange = 'top';
         [d.getAttribute('style'), d.style.color, 'color' in d.style, 'nope' in d.style, d.style.width].join('|')",
        "color: red; --x: 1; margin-top: 4px; will-change: top;|red|true|false|",
    );
    p.is(
        "[CSS.supports('display', 'grid'), CSS.supports('(width: 1px) and (color: red)'), CSS.supports('width', 'zz'), CSS.escape('1a.b')].join()",
        "true,true,false,\\31 a\\.b",
    );
}

#[test]
fn events_go_down_and_up() {
    let mut p = Page::new("<div id=d><p><b id=b></b></p></div>");
    p.is(
        "var l = [], d = document.getElementById('d'), b = document.getElementById('b');
         d.addEventListener('x', e => l.push('down' + e.eventPhase), true);
         d.addEventListener('x', e => l.push('up' + e.eventPhase));
         b.addEventListener('x', {handleEvent(e) { l.push('object' + e.detail); return false; }});
         b.addEventListener('x', e => e.preventDefault(), {once: true});
         for (let i = 0; i < 2; i++) l.push(b.dispatchEvent(new CustomEvent('x', {bubbles: true, cancelable: true, detail: i})));
         l.join()",
        "down1,object0,up3,false,down1,object1,up3,true",
    );
    p.is(
        "class M extends EventTarget {} var m = new M, n = 0; m.addEventListener('q', () => n++);
         m.dispatchEvent(new Event('q')); document.body.addEventListener('q', () => n += 10); n",
        "1",
    );
    p.is(
        "var e = document.createEvent('CustomEvent'), r; e.initCustomEvent('z', true, false, 3);
         window.addEventListener('z', x => r = x.detail); d.dispatchEvent(e); String(r) + ('onclick' in d) + ('ontouchstart' in window)",
        "3truefalse",
    );
}

#[test]
fn boxes_change_before_the_click_is_told() {
    let mut p = Page::new(
        "<label id=l for=c>x</label><input type=checkbox id=c>\
         <input type=radio name=r id=r1 checked><input type=radio name=r id=r2>\
         <button id=b><span id=s>go</span></button>",
    );
    p.is(
        "var l = []; const $ = i => document.getElementById(i);
         for (const t of ['click', 'input', 'change']) document.addEventListener(t, e => l.push(t + e.target.id + (e.target.checked ?? '')));
         $('c').click(); $('l').click(); $('r2').click(); $('r2').click(); l.push($('r1').checked);
         $('r1').addEventListener('click', e => e.preventDefault(), {once: true}); $('r1').click();
         l.push($('r1').checked, $('r2').checked); l.join(' ')",
        "clickctrue inputctrue changectrue clickl clickcfalse inputcfalse changecfalse \
         clickr2true inputr2true changer2true clickr2true false clickr1true false true",
    );
    let (_, out) =
        p.ps.eval(&mut p.doc, env(), "$('s').click(); $('b').click(); 1");
    let button = p.doc.get_element_by_id("b").unwrap();
    assert_eq!(out.activate, [button, button]);
}

#[test]
fn values_defaults_and_carets_of_fields() {
    let mut p = Page::new("<input id=i value=one><textarea id=t>two</textarea><select id=s><option value=1>a<option value=2 selected>b</select>");
    p.is(
        "var i = document.getElementById('i'), t = document.getElementById('t'), s = document.getElementById('s');
         [i.selectionStart, i.defaultValue, t.defaultValue, s.selectedIndex, s.options.length, 'value' in document.body].join()",
        "0,one,two,1,2,false",
    );
    p.is(
        "i.value = 'three'; t.value = 'four'; s.value = '1';
         [i.value, i.defaultValue, i.getAttribute('value'), i.selectionStart, t.selectionEnd, s.selectedIndex].join()",
        "three,one,one,5,4,0",
    );
    let (_, out) =
        p.ps.eval(&mut p.doc, env(), "i.setSelectionRange(1, 3); i.focus(); 1");
    let i = p.doc.get_element_by_id("i").unwrap();
    assert_eq!((out.focus, out.caret), (Some(Some(i)), Some((i, 1, 3))));
}

#[test]
fn changes_are_seen_by_those_who_watch() {
    let mut p = Page::new("<div id=d></div>");
    p.is(
        "var d = document.getElementById('d'), seen = [];
         new MutationObserver(l => { for (const r of l) seen.push(r.type + (r.attributeName || '') + r.addedNodes.length + r.removedNodes.length + (r.oldValue || '')); })
             .observe(d, {childList: true, attributes: true, attributeOldValue: true, subtree: true, characterData: true});
         d.append('a'); d.id = 'z'; d.firstChild.data = 'b'; d.innerHTML = '<i></i>'; d.firstChild.className = 'q'; 1",
        "1",
    );
    p.is(
        "seen.join(' ')",
        "childList10 attributesid00d characterData00 childList11 attributesclass00",
    );
}

#[test]
fn walking_and_comparing() {
    let mut p = Page::new("<div id=d>a<b>b<i>c</i></b><!--x-->d</div>");
    p.is(
        "var d = document.getElementById('d'), w = document.createTreeWalker(d, NodeFilter.SHOW_TEXT), t = '';
         while (w.nextNode()) t += w.currentNode.data; while (w.previousNode()) t += w.currentNode.data;
         var b = d.querySelector('b'), i = d.querySelector('i');
         [t, b.compareDocumentPosition(i), i.compareDocumentPosition(b), b.compareDocumentPosition(d.lastChild), d.contains(i)].join()",
        "abcdcba,20,10,4,true",
    );
    p.is(
        "var s = document.createElementNS('http://www.w3.org/2000/svg', 'linearGradient');
         [s.tagName, s instanceof SVGElement, d instanceof HTMLDivElement, document.ownerDocument, String(d), document.createElement('x-y') instanceof HTMLElement].join()",
        "linearGradient,true,true,,[object HTMLDivElement],true",
    );
    p.is(
        "var x = new DOMParser().parseFromString('<title>q</title><p class=z>hi</p>', 'text/html');
         var h = document.implementation.createHTMLDocument(''); h.body.innerHTML = '<form></form><form></form>';
         x.title + x.querySelector('.z').textContent + document.querySelectorAll('.z').length + h.body.childNodes.length",
        "qhi02",
    );
}

#[test]
fn html_is_read_for_the_element_it_is_put_into() {
    let mut p = Page::new(
        "<!DOCTYPE html><table id=t><tr id=r><td>1</table><svg id=s><a/><title>t</title></svg>
         <math><mi>x</mi></math><div id=d></div>",
    );
    p.is(
        "var $ = (i) => document.getElementById(i);
         $('r').innerHTML = '<td>2<td>3'; $('d').innerHTML = '<td>4'; [$('r').cells.length, $('d').innerHTML].join()",
        "2,4",
    );
    p.is(
        "$('r').outerHTML = '<tr><td>5<tr><td>6'; $('t').rows.length + $('t').textContent",
        "256",
    );
    p.is(
        "$('t').tBodies[0].insertAdjacentHTML('beforeend', '<tr><td>7'); $('t').rows.length",
        "3",
    );
    p.is(
        "var f = document.createElement('template'); f.innerHTML = '<tr><td>8'; f.content.firstChild.localName",
        "tr",
    );
    p.is(
        "var r = document.createRange(), q = r.createContextualFragment('<td>9</td>').firstChild.nodeName;
         r.selectNodeContents($('t').rows[0]); q + r.createContextualFragment('<td>9</td>').firstChild.localName",
        "#texttd",
    );
    // What is in a drawing or a formula is of its language.
    p.is(
        "var ns = (e) => e.namespaceURI.replace(/.*\\//, '');
         [...$('s').children, document.querySelector('mi'), $('d')].map(ns).join()",
        "svg,svg,MathML,xhtml",
    );
    p.is(
        "var g = document.createElementNS('http://www.w3.org/2000/svg', 'g');
         g.innerHTML = '<path/><clippath viewbox=\"0\"/>'; g.outerHTML + ns(g.lastChild) + g.lastChild.localName",
        "<g><path></path><clipPath viewBox=\"0\"></clipPath></g>svgclipPath",
    );
}

#[test]
fn the_address_and_what_goes_with_it() {
    let mut p = Page::new("<p>x</p>");
    let code = "history.pushState({n: 1}, '', '?p=1'); history.replaceState({n: 2}, ''); location.hash = 'h';
                var refused; try { history.pushState(0, '', 'https://other.example/'); } catch (e) { refused = e.name; }
                [location.href, history.length, refused].join()";
    let (v, out) = p.ps.eval(&mut p.doc, env(), code);
    assert_eq!(v, "https://example.com/dir/page.html?p=1#h,3,SecurityError");
    let moves: Vec<_> = out
        .moves
        .iter()
        .map(|m| (m.url.as_str(), m.push, m.jump, m.state.as_deref()))
        .collect();
    let page = "https://example.com/dir/page.html?p=1";
    assert_eq!(
        moves,
        [
            (page, true, false, Some("{\"n\":1}")),
            (page, false, false, Some("{\"n\":2}")),
            ("https://example.com/dir/page.html?p=1#h", true, true, None),
        ]
    );
}

#[test]
fn storage_is_the_sites() {
    let mut p = Page::new("");
    let areas: [coggg_script::StorageArea; 2] = Default::default();
    p.ps.set_storage(areas.clone());
    p.is(
        "localStorage.setItem('a', 1); localStorage.b = 'two'; delete localStorage.nope; sessionStorage.c = 3;
         [localStorage.a, localStorage.getItem('b'), localStorage.length, Object.keys(localStorage).sort().join('+'), localStorage.getItem('zz'), 'a' in localStorage].join()",
        "1,two,2,a+b,,true",
    );
    p.is(
        "var full; try { localStorage.big = 'x'.repeat(6e6); } catch (e) { full = e.name; } full + localStorage.length",
        "QuotaExceededError2",
    );
    // Another page of the site.
    let mut other = Page::new("");
    other.ps.set_storage(areas);
    other.is("localStorage.a + sessionStorage.c", "13");
    other.is("localStorage.clear(); localStorage.length", "0");
    p.is("localStorage.length", "0");
}

#[test]
fn errors_are_told_in_words() {
    let mut p = Page::new("");
    let code = "var told; window.onerror = (m, u, line, col, e) => { told = [m, line, e instanceof TypeError].join('|'); };
                setTimeout(() => { null.x; }); 1";
    p.is(code, "1");
    let later = Env {
        now_ms: p.ps.next_timer().expect("the error callback was scheduled"),
        ..env()
    };
    let out = p.ps.run_timers(&mut p.doc, later);
    assert!(
        out.errors
            .first()
            .is_some_and(|error| error.starts_with("TypeError: ")),
        "{:?}",
        out.errors
    );
    let (told, _) = p.ps.eval(&mut p.doc, env(), "told");
    assert!(told.starts_with("Uncaught TypeError: "), "{told}");
    assert!(told.ends_with("|2|true"), "{told}");
}

#[test]
fn keys_have_their_numbers() {
    let mut p = Page::new("<input id=i>");
    p.is(
        "var l = []; for (const t of ['keydown', 'keypress']) document.addEventListener(t, e => l.push(e.type + e.key + e.keyCode + '/' + e.which + '/' + e.charCode)); 1",
        "1",
    );
    let i = p.doc.get_element_by_id("i").unwrap();
    for (kind, key) in [("keydown", "a"), ("keypress", "a"), ("keydown", "Enter")] {
        let init = EventInit {
            key: key.into(),
            ..Default::default()
        };
        p.ps.dispatch(&mut p.doc, env(), i, kind, &init);
    }
    p.is(
        "l.join(' ')",
        "keydowna65/65/0 keypressa97/97/97 keydownEnter13/13/0",
    );
}

#[test]
fn times_go_by_the_steps_of_the_load() {
    let mut p = Page::new("<p>x</p>");
    p.is(
        "performance.mark('ready', { startTime: 30 });
         var m = performance.measure('all', 'navigationStart', 'ready'), t = performance.timing;
         [m.startTime, m.duration, t.navigationStart > 1e12, t.responseEnd - t.navigationStart, t.loadEventEnd].join()",
        "0,30,true,0,0",
    );
    p.is(
        "['loadEventEnd', 'nothing'].map((k) => { try { performance.measure('m', k); } catch (e) { return e.name; } }).join()",
        "InvalidAccessError,SyntaxError",
    );
}

#[test]
fn a_submit_button_clicked_by_a_script_submits_at_once() {
    let mut p = Page::new(
        "<form id=f action='javascript:'><input type=HIDDEN id=i name=n></form>\
         <form id=g><input type=submit id=k></form>",
    );
    // The page's own handler hears of it before click() returns, with the
    // button; a cancelled submission sends nothing.
    p.is(
        "const $ = i => document.getElementById(i); let l = [];
         $('f').onsubmit = e => { l.push(e.submitter.id); e.preventDefault(); };
         $('i').type = 'submit'; $('i').click(); l.push('after');
         l.join(' ')",
        "i after",
    );
    let (_, out) = p.ps.eval(&mut p.doc, env(), "$('k').click(); 1");
    let k = p.doc.get_element_by_id("k").unwrap();
    assert_eq!(out.sent_by, [k]);
    assert!(out.activate.is_empty());
}

#[test]
fn a_typed_value_is_not_the_value_attribute() {
    let mut p = Page::new("<input id=a value=first>");
    p.is(
        "const i = document.createElement('input'); i.type = 'text'; i.value = 'test';
         const a = document.getElementById('a'); a.value = 'typed';
         [i.hasAttribute('value'), i.value, a.hasAttribute('value'), a.getAttribute('value'), a.value].join(' ')",
        "false test true first typed",
    );
}

#[test]
fn an_event_does_not_look_for_named_elements_on_its_way() {
    let mut p = Page::new("<form id=f><input id=i></form><img name=onbang>");
    // Custom events have no handler property: `document.onbang` is the
    // image, and is no handler. Known handlers still run.
    p.is(
        "const i = document.getElementById('i'); let l = [];
         document.getElementById('f').onclick = () => l.push('click');
         i.dispatchEvent(new CustomEvent('bang', { bubbles: true }));
         i.dispatchEvent(new MouseEvent('click', { bubbles: true }));
         l.push(typeof document.onbang); l.join(' ')",
        "click object",
    );
}
