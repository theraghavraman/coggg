//! A page at rest causes no work (5.2): nothing wakes the browser until
//! something is due, only what changed is drawn, and a page in a tab behind
//! another one isn't drawn at all.

// What counts how often a process wakes is for Linux, and so is its help.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use coggg_browser::Fetcher;
use coggg_shell::app::BrowserApp;
use coggg_shell::canvas::Canvas;
use coggg_shell::headless;
use coggg_shell::room::host::Rooms;
use std::io::{Read, Write};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use url::Url;

fn open(html: &str) -> BrowserApp {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let file = std::env::temp_dir().join(format!("coggg-rest-{}-{n}.html", std::process::id()));
    std::fs::write(&file, format!("<!DOCTYPE html>{STYLE}{html}")).unwrap();
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(700.0, 500.0);
    app.enable_animations();
    app.navigate_to(Url::from_file_path(&file).unwrap());
    headless::settle(&mut app, &fetcher);
    let _ = std::fs::remove_file(&file);
    app
}

const STYLE: &str = "<style>body { margin: 0; height: 9000px }
    @keyframes turn { to { transform: rotate(360deg) } } @keyframes fade { to { opacity: .2 } }
    .turn { animation: turn 1s linear infinite; width: 20px; height: 20px; border: 3px solid red }
    .fade { animation: fade 1s infinite } .away { position: absolute; top: 7000px }
    .slow { transition: opacity .1s }</style>";

/// When the page wants its next turn, once all it began with is over.
fn next_turn(app: &mut BrowserApp) -> Option<Duration> {
    let mut canvas = Canvas::new(700, 500, 1.0);
    for _ in 0..30 {
        app.advance_script_clock(100.0);
        app.draw(&mut canvas);
    }
    // Frames go by the real clock.
    std::thread::sleep(Duration::from_millis(20));
    app.advance_script_clock(20.0);
    let all = [app.next_frame_in(), app.next_script_timer_in()];
    all.into_iter().flatten().min()
}

#[test]
fn nothing_is_due_in_a_page_at_rest() {
    for html in [
        "<p>Only text",
        "<script>new IntersectionObserver(() => {}).observe(document.body)</script>",
        "<script>new ResizeObserver(() => {}).observe(document.body)</script>",
        "<script>new MutationObserver(() => {}).observe(document, { subtree: true, childList: true })</script>",
        "<script>addEventListener('scroll', () => requestAnimationFrame(() => {}), { passive: true })</script>",
        "<script>let n = 0; const f = () => { if (n++ < 9) setTimeout(f, 20) }; f()</script>",
        "<script>requestIdleCallback(() => {}); requestAnimationFrame(() => {})</script>",
        "<script>matchMedia('(min-width: 9px)').addEventListener('change', () => {})</script>",
        "<p id=p class=slow>x<script>setTimeout(() => p.style.opacity = .5, 50)</script>",
        "<script>document.body.animate({ opacity: [0, 1] }, 100)</script>",
        "<video controls></video>",
        "<div style='position:sticky;top:0'>x</div>",
        // What moves can't be seen.
        "<div style='display:none'><p class=turn></p></div>",
        "<div style='visibility:hidden'><p class=turn></p></div>",
        "<div class=away><p class=turn></p></div>",
        "<div class=away><p class=fade>x</p></div>",
        "<div class=away><p id=p class=turn></p></div><script>p.getAnimations()</script>",
        "<iframe style='margin-top:7000px' srcdoc='<style>@keyframes a { to { opacity: 0 } }</style><p style=\"animation: a 1s infinite\">x'></iframe>",
    ] {
        let mut app = open(html);
        assert_eq!(next_turn(&mut app), None, "{html}");
    }
}

#[test]
fn what_moves_or_waits_goes_on_in_time() {
    let frame = Duration::from_millis(17);
    for (html, most) in [
        ("<p class=turn></p>", frame),
        ("<p class=fade>x</p>", frame),
        ("<script>const f = () => requestAnimationFrame(f); f()</script>", frame),
        ("<script>setInterval(() => {}, 40)</script>", Duration::from_millis(40)),
        ("<iframe srcdoc='<style>@keyframes a { to { opacity: 0 } }</style><p style=\"animation: a 1s infinite\">x'></iframe>", frame),
    ] {
        let mut app = open(html);
        let next = next_turn(&mut app).unwrap_or_else(|| panic!("nothing due in {html}"));
        assert!(next <= most, "{next:?} in {html}");
    }
    // Scrolled to where it can be seen, it moves again.
    let mut app = open("<div class=away><p class=turn></p></div>");
    assert_eq!(next_turn(&mut app), None);
    app.scroll_by(6900.0);
    assert!(next_turn(&mut app).is_some_and(|d| d <= frame));
}

#[test]
fn scripts_find_unseen_animations_where_they_are() {
    let mut app = open(
        "<div class=away><p id=a class=turn style='animation-duration:10s'></p>
         <p id=b style='animation: fade 1s 3'></p></div><script>
         const told = [];
         for (const k of ['iteration', 'end']) b.addEventListener('animation' + k, (e) => told.push(k + e.elapsedTime));
         const angle = () => { const m = new DOMMatrix(getComputedStyle(a).transform); return Math.round(Math.atan2(m.b, m.a) * 180 / Math.PI) };
         </script>",
    );
    app.advance_script_clock(100.0);
    app.advance_script_clock(100.0);
    let angle = |app: &mut BrowserApp| app.eval_script("angle()").parse::<f64>().unwrap();
    let first = angle(&mut app);
    app.advance_script_clock(1000.0);
    let second = angle(&mut app);
    // 36 degrees in a second, and a bit for how long the program takes.
    let by = second - first;
    assert!((36.0..60.0).contains(&by), "{first} to {second}");
    let next = app.next_script_timer_in().expect("the next round is told");
    assert!(next < Duration::from_secs(1), "{next:?}");
    for _ in 0..4 {
        app.advance_script_clock(1000.0);
    }
    assert_eq!(app.eval_script("told.join()"), "iteration1,iteration2,end3");
}

/// Numbers that look random and are the same each time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n.max(1)
    }
}

#[test]
fn without_news_the_picture_is_the_same() {
    let page = "<div id=box style='overflow:auto;height:60px'><p>1<p>2<p>3<p>4<p>5</div>
        <input id=field value=one><input id=tick type=checkbox><progress id=bar max=9 value=1></progress>
        <canvas id=can width=50 height=50></canvas><dialog id=dia>d</dialog><details id=det><summary>s</summary>t</details>
        <p id=text class=slow>text</p><style id=sheet>#text { color: red }</style><select id=sel><option>a<option>b</select>
        <iframe id=fra srcdoc='<p>in a frame</p>' style='position:absolute;left:400px;top:90px;height:60px'></iframe><textarea id=area>a\nb\nc\nd\ne\nf</textarea>
        <script>let n = 0; const ctx = can.getContext('2d')</script>";
    let steps = [
        "n++",
        "console.log(n)",
        "document.cookie = 'a=' + n",
        "localStorage.n = n",
        "text.offsetHeight",
        "getComputedStyle(text).color",
        "new Image().alt = 'x'",
        "document.createElement('p').textContent = 'x'",
        "box.scrollTop += 7",
        "field.value += 'x'",
        "field.value = 'one'",
        "tick.checked = !tick.checked",
        "tick.indeterminate = !tick.indeterminate",
        "bar.value++",
        "ctx.fillRect(n % 50, 5, 9, 9)",
        "can.width = 40 + n % 9",
        "dia.open ? dia.close() : dia.show()",
        "det.open = !det.open",
        "text.style.opacity = n % 2 ? .4 : 1",
        "text.firstChild.data = 'text ' + n",
        "sheet.textContent = `#text { color: rgb(${n % 200}, 0, 0) }`",
        "sheet.sheet.insertRule(`#text { margin-left: ${n % 30}px }`, sheet.sheet.cssRules.length)",
        "sheet.disabled = !sheet.disabled",
        "sel.selectedIndex ^= 1",
        "fra.contentDocument.body.firstChild.textContent = 'frame ' + n",
        "fra.contentWindow.scrollTo(0, n % 9)",
        "area.scrollTop += 5",
        "field.focus()",
        "field.blur()",
        "field.setSelectionRange(0, 2)",
        "getSelection().selectAllChildren(text)",
        "getSelection().removeAllRanges()",
        "scrollTo(0, n % 40)",
        "text.animate({ transform: ['none', 'translateX(50px)'] }, { duration: 80, fill: 'forwards' })",
        "text.getAnimations().forEach((a) => a.cancel())",
    ];
    let mut app = open(page);
    let mut canvas = Canvas::new(700, 500, 1.0);
    let mut draw = |app: &mut BrowserApp| {
        app.draw(&mut canvas);
        canvas.pixmap.data().to_vec()
    };
    let mut before = draw(&mut app);
    let mut d = Dice(0x9E37_79B9_7F4A_7C15);
    let (mut quiet, mut last) = (0, String::new());
    for i in 0..700 {
        let step = steps[match i < steps.len() * 2 {
            true => i / 2,
            false => d.roll(steps.len()),
        }];
        app.eval_script(&format!("setTimeout(() => {{ n++; {step} }}, 1); 0"));
        app.advance_script_clock([2.0, 30.0][d.roll(2)]);
        app.run_page_scripts();
        let news = app.take_news();
        let after = draw(&mut app);
        // Corners can come out a shade different when they are drawn alone.
        let mut both = before.iter().zip(&after);
        let other = both.position(|(a, b)| a.abs_diff(*b) > 2);
        let at = other.map(|i| (i / 4 % 700, i / 4 / 700));
        assert!(
            news || at.is_none(),
            "step {i}, {step}, after {last}: another picture at {at:?}"
        );
        before = after;
        quiet += u32::from(!news);
        last = step.to_string();
    }
    assert!(quiet > 60, "only {quiet} steps without news");
}

#[test]
fn a_page_behind_another_isnt_drawn_and_hears_of_it() {
    let mut app = open(
        "<p class=turn></p><script>let n = 0; const f = () => { n++; requestAnimationFrame(f) }; f();
         const told = []; addEventListener('visibilitychange', () => told.push(document.visibilityState + document.hidden));
         </script>",
    );
    let frames = |app: &mut BrowserApp| app.eval_script("n").parse::<u32>().unwrap();
    app.advance_script_clock(20.0);
    app.set_away(true);
    let before = frames(&mut app);
    for _ in 0..9 {
        app.advance_script_clock(20.0);
    }
    assert_eq!(frames(&mut app), before);
    assert_eq!(app.next_script_timer_in(), None);
    app.set_away(false);
    assert!(app.take_news(), "it is drawn again");
    app.advance_script_clock(20.0);
    app.advance_script_clock(20.0);
    assert!(frames(&mut app) > before);
    assert_eq!(app.eval_script("told.join()"), "hiddentrue,visiblefalse");
}

// ---------------------------------------------------- in rooms of their own

fn serve(html: &'static str) -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let _ = s.read(&mut [0; 4096]);
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close";
            let _ = write!(s, "{head}\r\nContent-Length: {}\r\n\r\n{html}", html.len());
        }
    });
    port
}

fn window() -> (BrowserApp, Fetcher) {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(700.0, 500.0);
    let exe = env!("CARGO_BIN_EXE_coggg").into();
    let mut rooms = Rooms::new(exe, fetcher.clone(), Arc::new(|| {}));
    rooms.sandbox = std::env::var_os("COGGG_TEST_NO_SANDBOX").is_none();
    app.rooms = Some(Rc::new(rooms));
    (app, fetcher)
}

/// Let the window go on until `done`, or ten seconds.
fn wait(app: &mut BrowserApp, f: &Fetcher, done: impl Fn(&BrowserApp) -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(10);
    let mut canvas = Canvas::new(700, 500, 1.0);
    while Instant::now() < until {
        app.room_news();
        headless::settle(app, f);
        app.draw(&mut canvas);
        if done(app) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

fn titled(want: &'static str) -> impl Fn(&BrowserApp) -> bool {
    move |a| a.remote_page().is_some_and(|p| p.1 == want && !p.2)
}

/// How often a process's main thread went to sleep: each time it was woken,
/// once.
#[cfg(target_os = "linux")]
fn sleeps(pid: u32) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/status")).unwrap();
    let line = status
        .lines()
        .find(|l| l.starts_with("voluntary_ctxt_switches"));
    line.unwrap().split('\t').nth(1).unwrap().parse().unwrap()
}

/// How often it does in three seconds, once a page has come to rest.
#[cfg(target_os = "linux")]
fn woken(pid: u32) -> u64 {
    std::thread::sleep(Duration::from_millis(1500));
    let before = sleeps(pid);
    std::thread::sleep(Duration::from_secs(3));
    sleeps(pid) - before
}

#[cfg(target_os = "linux")]
#[test]
fn nothing_wakes_the_process_of_a_page_at_rest() {
    let port = serve(
        "<title>Rest</title><style>@keyframes a { to { opacity: 0 } } p { animation: a 1s infinite }</style>
         <div style='display:none'><p>x</div><div style='position:absolute;top:7000px'><p>x</div>At rest
         <script>addEventListener('scroll', () => {}); new IntersectionObserver(() => {}).observe(document.body)</script>",
    );
    let (mut app, f) = window();
    app.navigate_to(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
    assert!(wait(&mut app, &f, titled("Rest")));
    let pid = app.rooms.clone().unwrap().list()[0].2;
    let n = woken(pid);
    assert!(n < 2, "woken {n} times in three seconds");
}

#[cfg(target_os = "linux")]
#[test]
fn a_page_behind_another_sleeps_and_comes_back() {
    let moving = serve(
        "<title>Moves</title><p id=p>0<script>let n = 0; const f = () => { p.textContent = ++n; requestAnimationFrame(f) }; f();
         document.onvisibilitychange = () => document.title += document.hidden ? ' away' : ' back'</script>",
    );
    let still = serve("<title>Still</title>Still");
    let (mut app, f) = window();
    app.navigate_to(Url::parse(&format!("http://127.0.0.1:{moving}/")).unwrap());
    assert!(wait(&mut app, &f, titled("Moves")));
    let pid = app.rooms.clone().unwrap().list()[0].2;
    app.open_tab(Url::parse(&format!("http://localhost:{still}/")).unwrap());
    assert!(wait(&mut app, &f, titled("Still")));
    let n = woken(pid);
    assert!(n < 2, "woken {n} times in three seconds behind another tab");
    app.select_tab(0);
    assert!(
        wait(&mut app, &f, titled("Moves away back")),
        "{:?}",
        app.remote_page()
    );
    let pictures = app.remote_counts().unwrap().0;
    assert!(wait(&mut app, &f, |a| {
        a.remote_counts().is_some_and(|c| c.0 > pictures + 5)
    }));
}

/// Tabs of one site share a room, but only one of them is in front.
#[cfg(target_os = "linux")]
#[test]
fn pages_of_one_site_hear_which_of_them_is_shown() {
    let port = serve(
        "<title>One</title><script>
         addEventListener('visibilitychange', () => { document.title += document.hidden ? ' away' : ' back' })</script>",
    );
    let at = |path: &str| Url::parse(&format!("http://127.0.0.1:{port}/{path}")).unwrap();
    let (mut app, f) = window();
    app.navigate_to(at("a"));
    assert!(wait(&mut app, &f, titled("One")));
    // A page of CoGgg's own, another of the site, and back.
    app.open_new_tab();
    assert!(wait(&mut app, &f, |a| a.page.is_some()));
    app.navigate_to(at("b"));
    assert!(wait(&mut app, &f, titled("One")));
    app.select_tab(0);
    let back = titled("One away back");
    assert!(wait(&mut app, &f, back), "{:?}", app.remote_page());
    app.select_tab(1);
    let back = titled("One away back");
    assert!(wait(&mut app, &f, back), "{:?}", app.remote_page());
    app.close_tab(1);
    let back = titled("One away back away back");
    assert!(wait(&mut app, &f, back), "{:?}", app.remote_page());
}

/// A frame that goes to another page needs nothing else to happen for it, and
/// frames of time go on there at once.
#[cfg(target_os = "linux")]
#[test]
fn a_frame_goes_on_with_its_next_page() {
    let port = serve(
        "<title>One</title><body><script>
         const frames = (n, then) => requestAnimationFrame(() => n ? frames(n - 1, then) : then());
         if (!location.search) {
           const f = document.createElement('iframe');
           f.src = '?1';
           self.next = () => { f.src = '?2' };
           document.body.append(f);
         } else if (location.search === '?1') {
           frames(120, () => Promise.resolve().then(parent.next));
         } else {
           frames(20, () => { parent.document.title = performance.now() < 1500 ? 'Two' : 'Late' });
         }</script>",
    );
    let (mut app, f) = window();
    app.navigate_to(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
    let there = wait(&mut app, &f, titled("Two"));
    assert!(there, "{:?}", app.remote_page());
}
