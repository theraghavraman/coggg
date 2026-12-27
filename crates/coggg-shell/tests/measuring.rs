//! Where things are and scrolling to them, as scripts see it (4.2).

use coggg_browser::Fetcher;
use coggg_shell::{app::BrowserApp, headless};

struct Page {
    app: BrowserApp,
    fetcher: Fetcher,
}

fn open(html: &str) -> Page {
    open_at(html, "")
}

fn open_at(html: &str, hash: &str) -> Page {
    let dir = std::env::temp_dir().join(format!("coggg-measuring-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let test = format!("{:?}", std::thread::current().id()).replace(['(', ')'], "-");
    let file = dir.join(format!("page-{test}{}.html", html.len()));
    let page =
        format!("<!DOCTYPE html><style>body{{margin:0;font:16px/20px sans-serif}}</style>{html}");
    std::fs::write(&file, page).unwrap();
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(800.0, 600.0);
    let mut url = url::Url::from_file_path(&file).unwrap();
    if !hash.is_empty() {
        url.set_fragment(Some(hash));
    }
    app.navigate_to(url);
    headless::settle(&mut app, &fetcher);
    app.eval_script("var $ = (id) => document.getElementById(id), ids = (l) => [...l].map((e) => e.id || e.localName).join(' ')");
    Page { app, fetcher }
}

impl Page {
    #[track_caller]
    fn is(&mut self, code: &str, want: &str) {
        let got = self.app.eval_script(&format!("String({code})"));
        assert_eq!(got, want, "{code}");
    }

    fn run(&mut self, code: &str) {
        self.app.eval_script(code);
        headless::settle(&mut self.app, &self.fetcher);
    }

    /// Time goes by, a frame at a time.
    fn wait(&mut self, ms: f64) {
        for _ in 0..(ms / 20.0) as usize {
            self.app.advance_script_clock(20.0);
        }
    }
}

#[test]
fn offsets_and_what_they_are_counted_from() {
    let mut p = open(
        "<div id=a style='position:relative;margin:10px 0 0 20px;border:3px solid;padding:5px'>
           <div id=b style='width:50px;height:10px'></div>
           <table id=t cellpadding=0 cellspacing=0><tr><td id=c style='padding:4px'><i id=d>x</i></table>
           <div id=e style='transform:translate(7px)'><b id=f style='position:absolute;left:1px;top:2px'>y</b><b id=g style='position:fixed'>z</b></div>
         </div><p id=h style='position:fixed;margin:0'>w</p><s id=i style='display:none'></s>",
    );
    p.is(
        "$('b').offsetParent.id + ' ' + $('b').offsetLeft + ' ' + $('b').offsetTop",
        "a 5 5",
    );
    p.is(
        "$('a').offsetParent.localName + ' ' + $('a').offsetLeft + ' ' + $('a').offsetTop",
        "body 20 10",
    );
    p.is("$('d').offsetParent.id + ' ' + $('d').offsetLeft", "c 4");
    p.is("$('c').offsetParent.id", "t");
    // What is moved by `transform` holds what is in it.
    p.is(
        "$('f').offsetParent.id + ' ' + $('f').offsetLeft + ' ' + $('f').offsetTop",
        "e 1 2",
    );
    p.is("$('g').offsetParent.id", "e");
    p.is("$('h').offsetParent", "null");
    p.is("$('i').offsetParent + ' ' + $('i').offsetWidth", "null 0");
    p.is("document.body.offsetParent", "null");
}

#[test]
fn a_box_that_is_scrolled_doesnt_change_offsets() {
    let mut p = open(
        "<div id=a style='overflow:auto;width:100px;height:50px'><div style='height:200px'></div><div id=b>x</div></div>",
    );
    p.is("$('b').offsetTop", "200");
    p.run("$('a').scrollTop = 60");
    p.is(
        "$('a').scrollTop + ' ' + $('b').offsetTop + ' ' + $('b').getBoundingClientRect().top",
        "60 200 140",
    );
    p.run("$('a').style.position = 'relative'");
    p.is("$('b').offsetTop + ' ' + $('b').offsetParent.id", "200 a");
}

#[test]
fn elements_with_nothing_in_them_are_somewhere() {
    let mut p = open(
        "<div id=o style='padding:5px'>ab<span id=a></span>cd</div><div id=q style='padding:7px'><span id=b></span></div>
         <div><p id=r style='margin:0;height:30px'></p><a id=c></a></div><div>xy<br id=d></div>",
    );
    p.is("(() => { const r = $('a').getBoundingClientRect(), t = document.createRange(); t.selectNode($('o').firstChild); return r.width === 0 && r.height > 14 && Math.abs(r.left - t.getBoundingClientRect().right) < 0.1; })()", "true");
    p.is(
        "$('a').getClientRects().length + ' ' + $('b').getClientRects().length",
        "1 1",
    );
    p.is(
        "$('b').offsetLeft + ' ' + ($('b').offsetTop - $('q').offsetTop)",
        "7 7",
    );
    p.is("$('c').offsetTop - $('r').offsetTop", "30");
    p.is(
        "$('d').getBoundingClientRect().left > 5 && $('d').getClientRects().length",
        "1",
    );
    // They take no room.
    p.is("$('q').offsetHeight", "14");
}

#[test]
fn an_inline_element_is_as_high_as_its_own_text() {
    let mut p = open(
        "<p><a id=a>x<img id=b style='width:50px;height:80px;margin:0 3px'></a> <u id=c style='padding:6px 0;border:1px solid'>y</u><q id=e>z</q></p>",
    );
    p.is("$('a').getBoundingClientRect().height < 25", "true");
    p.is(
        "$('a').getBoundingClientRect().right - $('b').getBoundingClientRect().right",
        "3",
    );
    p.is(
        "Math.round($('c').getBoundingClientRect().height - $('e').getBoundingClientRect().height)",
        "14",
    );
    p.is("$('c').clientWidth + ' ' + $('c').clientTop", "0 0");
}

#[test]
fn an_element_over_several_lines() {
    let mut p = open("<div style='width:60px'><b id=a>one two three four</b></div>");
    p.is("$('a').getClientRects().length > 1", "true");
    p.is(
        "$('a').getClientRects() instanceof DOMRectList && $('a').getClientRects().item(0).left",
        "0",
    );
    p.is("$('a').getClientRects().item(99)", "null");
    p.is("$('a').offsetHeight > 30", "true");
}

#[test]
fn everything_under_a_point() {
    let mut p = open(
        "<div id=a style='width:200px;height:200px'><p id=b style='margin:0;height:50px'><i id=c><b id=d>word</b></i></p></div>
         <div id=e style='position:absolute;left:0;top:0;width:100px;height:100px'></div>
         <div id=f style='position:absolute;left:0;top:0;width:100px;height:100px;pointer-events:none'></div>",
    );
    p.is(
        "ids(document.elementsFromPoint(5, 10))",
        "e d c b a body html",
    );
    p.is("ids(document.elementsFromPoint(150, 60))", "a body html");
    p.is("document.elementFromPoint(5, 10).id", "e");
    p.is(
        "document.elementsFromPoint(-5, 10).length + ' ' + document.elementFromPoint(-5, 10)",
        "0 null",
    );
    p.is(
        "(() => { try { document.elementFromPoint(NaN, 1) } catch (e) { return e.name } })()",
        "TypeError",
    );
}

#[test]
fn whoever_scrolls_hears_of_it() {
    let mut p = open(
        "<div id=a style='overflow:auto;width:100px;height:50px'><div style='height:300px;width:400px'></div></div>",
    );
    p.run("var log = []; for (const k of ['scroll', 'scrollend']) { $('a').addEventListener(k, (e) => log.push(k + ' ' + e.bubbles)); document.addEventListener(k, (e) => log.push('seen ' + k + ' ' + e.target.id), true); } $('a').scrollTo(10, 40)");
    p.is("$('a').scrollLeft + ' ' + $('a').scrollTop", "10 40");
    p.wait(200.0);
    p.is(
        "log.join()",
        "seen scroll a,scroll false,seen scrollend a,scrollend false",
    );
    // With the wheel, too.
    p.run("log.length = 0");
    p.app.mouse_move(20.0, 80.0);
    p.app.wheel(30.0);
    p.wait(200.0);
    p.is(
        "$('a').scrollTop + ' ' + log.filter((l) => l === 'scroll false').length",
        "70 1",
    );
}

#[test]
fn what_scroll_functions_are_told() {
    let mut p = open("<div style='width:2000px;height:3000px'></div>");
    let threw = |code: &str| {
        format!("(() => {{ try {{ {code}; return 'fine' }} catch (e) {{ return e.name }} }})()")
    };
    p.is(&threw("scrollTo(5)"), "TypeError");
    p.is(&threw("scrollTo({behavior: 'fast'})"), "TypeError");
    p.is(&threw("scrollTo(); scrollTo(null); scrollTo({})"), "fine");
    p.is("(scrollTo(NaN, 50), scrollX + ' ' + scrollY)", "0 50");
    p.is("(scrollBy({top: 25}), scrollY)", "75");
    p.is("(scrollTo({left: 30}), scrollX + ' ' + scrollY)", "30 75");
    p.is("(document.documentElement.scrollTo(0, 1e9), scrollY + innerHeight === document.documentElement.scrollHeight)", "true");
    p.is("document.scrollingElement.localName", "html");
    p.run("var ended; scrollTo(0, 5).then((r) => { ended = r.interrupted })");
    p.is("ended", "false");
    // A box that shows all it has can't be scrolled.
    p.run("document.body.innerHTML = '<div id=v style=\"height:20px\"><p style=\"height:90px\"></p></div>'; $('v').scrollTop = 9");
    p.is("$('v').scrollTop", "0");
}

#[test]
fn smooth_scrolling_takes_a_while() {
    let mut p = open("<div style='height:3000px'></div>");
    p.run("var log = []; addEventListener('scrollend', () => log.push('end ' + scrollY)); scrollTo({top: 1000, behavior: 'smooth'}).then((r) => log.push(r.interrupted))");
    p.wait(100.0);
    p.is("scrollY > 0 && scrollY < 900", "true");
    p.wait(1000.0);
    p.is("scrollY + ' ' + log", "1000 false,end 1000");
    p.run("log = []; onscroll = () => log.push('on'); scrollTo(0, 990)");
    p.wait(40.0);
    p.is("log[0]", "on");
    p.run("onscroll = null; scrollTo(0, 1000)");
    p.wait(200.0);
    // The style can ask for it, and a second one takes over from the first.
    p.run("log = []; document.documentElement.style.scrollBehavior = 'smooth'; scrollTo(0, 0).then((r) => log.push(r.interrupted))");
    p.wait(60.0);
    p.run("scrollTo({top: 1500, behavior: 'instant'})");
    p.is("scrollY + ' ' + log", "1500 true");
}

#[test]
fn scrolling_into_view() {
    let page = "<div id=a style='overflow:auto;height:100px;margin-top:1000px'><div style='height:500px'></div><p id=b style='margin:0;height:20px'></p><div style='height:500px'></div></div><div style='height:2000px'></div>";
    let mut p = open(page);
    p.run("$('b').scrollIntoView()");
    p.is("$('a').scrollTop + ' ' + scrollY", "500 1000");
    p.run("scrollTo(0, 0); $('b').scrollIntoView({block: 'center'})");
    p.is(
        "$('a').scrollTop + ' ' + (scrollY + innerHeight / 2)",
        "460 1050",
    );
    p.run("scrollTo(0, 0); $('a').scrollTop = 0; $('b').scrollIntoView(false)");
    p.is(
        "$('a').scrollTop + ' ' + (scrollY + innerHeight)",
        "420 1100",
    );
    p.run("scrollTo(0, 0); $('a').scrollTop = 0; $('b').scrollIntoView({block: 'nearest', container: 'nearest'})");
    p.is("$('a').scrollTop + ' ' + scrollY", "420 0");
    // It is in view: nothing moves.
    p.run(
        "$('a').scrollTop = 450; $('b').scrollIntoView({block: 'nearest', container: 'nearest'})",
    );
    p.is("$('a').scrollTop", "450");
    p.run("$('b').style.scrollMarginTop = '15px'; document.documentElement.style.scrollPaddingTop = '40px'; $('b').scrollIntoView()");
    p.is("$('a').scrollTop + ' ' + scrollY", "485 960");
    p.is(
        "$('b').scrollParent().id + ' ' + $('a').scrollParent().localName",
        "a html",
    );
}

#[test]
fn links_to_a_part_of_the_page() {
    let page = "<div style='height:1000px'></div><a id=here></a><h2 id=there style='margin:0;scroll-margin-top:30px'>There</h2><div style='height:2000px'></div><a id=l href='#there'>go</a><a id=t href='#'>top</a>";
    let mut p = open_at(page, "here");
    p.is("scrollY", "1000");
    p.run("$('l').click()");
    p.is("scrollY", "970");
    p.run("$('t').click()");
    p.is("scrollY", "0");
    p.run("document.documentElement.style.scrollBehavior = 'smooth'");
    p.app.eval_script("$('l').click()");
    p.wait(100.0);
    p.is("scrollY > 0 && scrollY < 900", "true");
    p.wait(1000.0);
    p.is("scrollY", "970");
}

#[test]
fn whether_something_shows() {
    let mut p = open("<div id=a style='opacity:0'><p id=b>x</p></div><p id=c style='visibility:hidden'>y</p><p id=d hidden>z</p>");
    p.is(
        "['b', 'c', 'd'].map((i) => $(i).checkVisibility())",
        "true,true,false",
    );
    p.is("$('b').checkVisibility({opacityProperty: true}) + ' ' + $('c').checkVisibility({visibilityProperty: true})", "false false");
}

#[test]
fn sizes_inside_and_out() {
    let mut p = open(
        "<div id=a style='width:50px;height:20px;padding:4px;border:3px solid;overflow:hidden'><div style='width:120px;height:90px'></div></div>
         <table id=t style='border:5px solid;width:100px'><tr><td>x</table>",
    );
    p.is(
        "[$('a').clientWidth, $('a').clientHeight, $('a').offsetWidth, $('a').clientTop]",
        "58,28,64,3",
    );
    p.is("[$('a').scrollWidth, $('a').scrollHeight]", "128,98");
    p.is("$('t').clientWidth === $('t').offsetWidth", "true");
}
