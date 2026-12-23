//! JavaScript modules (2.3), with a table of files standing in for the
//! network.

use cognet_engine::dom::{Document, NodeId};
use cognet_engine::html;
use cognet_script::{is_module, Env, ModuleSource, Outcome, PageModules, PageScript, ScriptSource};
use std::collections::HashMap;

struct Page {
    ps: PageScript,
    doc: Document,
    files: HashMap<String, String>,
    /// Module files asked for, in order.
    asked: Vec<String>,
    total: Vec<Outcome>,
}

fn env() -> Env {
    Env {
        url: "https://example.com/app/index.html".into(),
        viewport: (1000.0, 800.0),
        ..Default::default()
    }
}

impl Page {
    /// Load a page as the shell does; nothing has arrived yet.
    fn open(text: &str, files: &[(&str, &str)]) -> Page {
        let mut doc = html::parse_scripted(text);
        let (mut scripts, mut list, mut map) = (Vec::new(), Vec::new(), None);
        for n in doc.find_all("script") {
            let el = doc.element(n).unwrap().clone();
            let text = doc.text_content(n);
            let src = el.attr("src").map(str::to_string);
            if el.attr("type") == Some("importmap") {
                map = Some(text);
            } else if is_module(el.attr("type")) {
                list.push(ModuleSource { node: n, src, text });
            } else if el.attr("type").is_none() {
                scripts.push(ScriptSource {
                    node: Some(n),
                    url: None,
                    text,
                });
            }
            doc.scripts_run.insert(n);
        }
        let modules = PageModules {
            base: "https://example.com/app/index.html".into(),
            import_map: map,
            list,
        };
        let mut ps = PageScript::new();
        let out = ps.run_page(&mut doc, env(), &scripts, &modules);
        let mut p = Page {
            ps,
            doc,
            files: files
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
            asked: Vec::new(),
            total: Vec::new(),
        };
        p.asked.extend(out.load_modules.clone());
        p.total.push(out);
        p
    }

    /// Hand over the next file asked for. Returns whether there was one.
    fn step(&mut self, last: bool) -> bool {
        let done: usize = self.total.len() - 1;
        if done >= self.asked.len() {
            return false;
        }
        let i = if last { self.asked.len() - 1 } else { done };
        self.asked.swap(done, i);
        let a = self.asked[done].clone();
        let file = match self.files.get(&a) {
            Some(t) => Ok((a.clone(), t.clone())),
            None => Err("HTTP status 404".to_string()),
        };
        let out = self.ps.module_arrived(&mut self.doc, env(), &a, file);
        self.asked.extend(out.load_modules.clone());
        self.total.push(out);
        true
    }

    fn settle(mut self) -> Page {
        while self.step(false) {}
        self
    }

    fn eval(&mut self, code: &str) -> String {
        let (v, out) = self.ps.eval(&mut self.doc, env(), code);
        self.asked.extend(out.load_modules.clone());
        v
    }

    fn errors(&self) -> Vec<String> {
        self.total.iter().flat_map(|o| o.errors.clone()).collect()
    }

    fn done(&self) -> Vec<(NodeId, bool)> {
        self.total
            .iter()
            .flat_map(|o| o.modules_done.clone())
            .collect()
    }
}

const A: &str = "https://example.com/app/";

fn at(name: &str) -> String {
    format!("{A}{name}")
}

#[test]
fn modules_run_in_order_once_what_they_import_is_here() {
    let page = "<script>window.log = ['classic'];
          document.addEventListener('DOMContentLoaded', () => log.push('ready ' + document.readyState));
          addEventListener('load', () => log.push('load'))</script>
        <script type=module src=main.js></script>
        <script type=module>import def, { n as m } from './lib/util.js'; log.push('inline ' + def + m + ' ' + (typeof this));</script>
        <script type=module src=main.js></script>";
    let files = [
        (at("main.js"), "import { n, inc } from './lib/util.js'; import * as all from '/top.js'; inc(); log.push('main ' + n + ' ' + Object.keys(all).join()); export {}".to_string()),
        (at("lib/util.js"), "import '../side.js'; import { late } from './circle.js'; export let n = 1; export const inc = () => { n++ }; export default 'util'; log.push('util ' + late());".into()),
        (at("lib/circle.js"), "import { n } from './util.js'; export function late() { return 'circle' }; export const f = () => n;".into()),
        (at("side.js"), "log.push('side ' + import.meta.url)".into()),
        ("https://example.com/top.js".into(), "export const b = 1; export const a = 2; export { b as c }".into()),
    ];
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    for last_first in [false, true] {
        let mut p = Page::open(page, &files);
        assert_eq!(
            p.eval("log.join(' | ')"),
            "classic",
            "the page doesn't wait"
        );
        assert!(p.ps.waits_for_modules());
        while p.step(last_first) {}
        assert_eq!(p.errors(), Vec::<String>::new());
        assert_eq!(
            p.eval("log.join(' | ')"),
            "classic | side https://example.com/app/side.js | util circle | main 2 a,b,c | inline util2 undefined | ready interactive | load"
        );
        let mut asked = p.asked.clone();
        asked.sort();
        asked.dedup();
        assert_eq!(asked.len(), p.asked.len(), "each file once");
        assert_eq!(p.done().iter().filter(|d| d.1).count(), 3);
    }
}

#[test]
fn import_maps_and_names() {
    let mut p = Page::open(
        "<script type=importmap>{ \"imports\": { \"vue\": \"./vendor/vue.js\", \"lib/\": \"https://cdn.example/lib/\", \"lib/one\": \"/one.js\" },
             \"scopes\": { \"/app/vendor/\": { \"dep\": \"./vendor/dep.js\" } } }</script>
         <script>window.log = []</script>
         <script type=module>import v from 'vue'; import x from 'lib/x.js'; import one from 'lib/one'; log.push(v, x, one)</script>
         <script type=module>import 'dep'</script>",
        &[
            (&at("vendor/vue.js"), "import d from 'dep'; export default 'vue+' + d"),
            (&at("vendor/dep.js"), "export default 'dep'"),
            ("https://cdn.example/lib/x.js", "export default 'x'"),
            ("https://example.com/one.js", "export default 'one'"),
        ],
    )
    .settle();
    assert_eq!(p.eval("log.join()"), "vue+dep,x,one");
    let e = p.errors();
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(e[0].contains("\"dep\" is neither an address nor in the import map"));
}

#[test]
fn dynamic_import_waits_for_the_file() {
    let mut p = Page::open(
        "<script>window.log = []; import('./chunk.js').then((m) => log.push('classic ' + m.default));</script>
         <script type=module>
           const m = await import('./chunk.js'); log.push('module ' + m.default);
           import('./missing.js').catch((e) => log.push('caught ' + (e instanceof TypeError)));
         </script>
         <script type=module>log.push('next')</script>",
        &[
            (&at("chunk.js"), "import { x } from './part.js'; export default x * 2"),
            (&at("part.js"), "export const x = 21"),
        ],
    );
    assert_eq!(p.eval("log.join(' | ')"), "next");
    let mut p = p.settle();
    assert_eq!(p.errors(), Vec::<String>::new());
    assert_eq!(
        p.eval("log.sort().join(' | ')"),
        "caught true | classic 42 | module 42 | next"
    );
    // Here already: no second request.
    let asked = p.asked.len();
    p.eval("import('/app/chunk.js').then((m) => window.again = m.default); 0");
    assert_eq!(p.eval("again"), "42");
    assert_eq!(p.asked.len(), asked);
}

#[test]
fn modules_that_scripts_insert() {
    let mut p = Page::open(
        "<script>window.log = [];
           for (const [k, v] of [['src', 'late.js'], ['textContent', \"import './late.js'; log.push('text')\"]]) {
             const s = document.createElement('script'); s.type = 'module'; s[k] = v; document.head.appendChild(s);
           }
           const old = document.createElement('script'); old.noModule = true; old.textContent = 'log.push(1)'; document.head.appendChild(old);
           log.push(HTMLScriptElement.supports('module'), 'noModule' in HTMLScriptElement.prototype);</script>",
        &[(&at("late.js"), "log.push('late')")],
    )
    .settle();
    assert_eq!(p.eval("log.join()"), "true,true,late,text");
    assert_eq!(p.done().len(), 2);
}

#[test]
fn failures_are_told_and_dont_stop_the_rest() {
    let mut p = Page::open(
        "<script>window.log = []; addEventListener('load', () => log.push('load'))</script>
         <script type=module src=gone.js></script>
         <script type=module>import './broken.js'</script>
         <script type=module>import { nope } from './fine.js'</script>
         <script type=module>throw new Error('oops')</script>
         <script type=module>import './fine.js'; log.push('last')</script>",
        &[
            (&at("broken.js"), "let = ;"),
            (&at("fine.js"), "export const x = 1"),
        ],
    )
    .settle();
    assert_eq!(p.eval("log.join()"), "last,load");
    let e = p.errors();
    assert_eq!(e.len(), 4, "{e:?}");
    assert!(e[0].contains("Could not load module https://example.com/app/gone.js: HTTP status 404"));
    assert!(e[1].contains("broken.js"), "{}", e[1]);
    assert!(e[3].contains("oops"), "{}", e[3]);
    assert_eq!(
        p.done().iter().map(|d| d.1).collect::<Vec<_>>(),
        [false, false, false, false, true]
    );
}

#[test]
fn a_module_without_end_is_stopped() {
    let mut doc = html::parse_scripted("<p>x</p>");
    let mut ps = PageScript::new();
    let limit = std::time::Duration::from_millis(300);
    ps.set_time_limits(limit, limit);
    let node = doc.body().unwrap();
    let list = vec![ModuleSource {
        node,
        src: None,
        text: "for (;;) await null".into(),
    }];
    let modules = PageModules {
        base: env().url,
        import_map: None,
        list,
    };
    let t = std::time::Instant::now();
    ps.run_page(&mut doc, env(), &[], &modules);
    assert!(ps.stopped());
    assert!(t.elapsed().as_secs() < 5);
}

#[test]
fn every_way_to_write_an_export() {
    let p = Page::open(
        "<p id=p></p><script type=module>
            import f, {one, renamed} from './a.js'; import * as all from './b.js';
            (async () => { document.getElementById('p').textContent = [await f(), one, renamed, all.default, all.x].join(); })();
         </script>",
        &[
            // No space, no semicolon, the file ends there.
            ("https://example.com/app/a.js", "const one=1,two=2;export default async()=>'f';export{one,two as renamed}"),
            ("https://example.com/app/b.js", "export default 5;export var x=6"),
        ],
    );
    let mut p = p.settle();
    assert!(p.errors().is_empty(), "{:?}", p.errors());
    assert_eq!(
        p.eval("document.getElementById('p').textContent"),
        "f,1,2,5,6"
    );
}
