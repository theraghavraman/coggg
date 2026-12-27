//! How long the window takes for a small change to a large page, and to
//! scroll it: `cargo run --release -p coggg-shell --example change`.

use coggg_browser::Fetcher;
use coggg_shell::app::BrowserApp;
use coggg_shell::canvas::Canvas;
use coggg_shell::headless;
use std::time::Instant;

const PAGE: &str = r#"<!DOCTYPE html><style>body{margin:0}
.row{display:flex;gap:8px;padding:6px} .row p{flex:1;margin:0} .row a:hover{color:red}
header{position:fixed;top:0;right:0;background:#fff}</style><header>On top</header><body><script>
let h = '';
for (let i = 0; i < 3300; i++) h += `<div class="row" id=r${i}><b>${i}</b><p>Some words of story ${i} that go on <i>for a bit</i> longer.</p><a href=#${i}>open</a><span class=n>note</span></div>`;
document.body.insertAdjacentHTML('beforeend', h);
</script></body>"#;

fn main() {
    let file = std::env::temp_dir().join(format!("coggg-change-{}.html", std::process::id()));
    std::fs::write(&file, PAGE).expect("write the page");
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(1280.0, 800.0);
    let url = url::Url::from_file_path(&file).expect("a path");
    app.navigate_to(url);
    headless::settle(&mut app, &fetcher);
    let _ = std::fs::remove_file(&file);
    let mut canvas = Canvas::new(1280, 800, 1.0);
    app.draw(&mut canvas);
    // Only what is asked for, so often: for a profiler.
    let only = std::env::args().nth(1);
    let times: usize = std::env::args()
        .nth(2)
        .map_or(20, |n| n.parse().expect("a number"));
    let time = |what: &str, app: &mut BrowserApp, each: &dyn Fn(&mut BrowserApp, usize)| {
        if only.as_ref().is_some_and(|o| o != what) {
            return;
        }
        let mut canvas = Canvas::new(1280, 800, 1.0);
        app.draw(&mut canvas);
        let (mut script, mut draw) = (0.0, 0.0);
        for i in 0..times {
            let t = Instant::now();
            each(app, i);
            script += t.elapsed().as_secs_f64() * 1000.0;
            let t = Instant::now();
            app.draw(&mut canvas);
            draw += t.elapsed().as_secs_f64() * 1000.0;
        }
        let n = times as f64;
        println!(
            "{what:<22}{:>8.2} ms, then drawn in {:>6.2} ms, {} pixels",
            script / n,
            draw / n,
            app.drawn_parts
        );
    };
    time("nothing", &mut app, &|_, _| {});
    time("one word", &mut app, &|app, i| {
        app.eval_script(&format!(
            "document.getElementById('r{}').querySelector('b').textContent = 'word {i}'",
            i % 9 + 2
        ));
    });
    time("a word and its place", &mut app, &|app, i| {
        app.eval_script(&format!(
            "document.getElementById('r{}').querySelector('b').textContent = 'more {i}'; document.body.offsetHeight",
            i % 9 + 2
        ));
    });
    time("a taller row", &mut app, &|app, i| {
        app.eval_script(&format!(
            "document.getElementById('r5').style.paddingTop = '{}px'",
            i + 7
        ));
    });
    time("scrolling", &mut app, &|app, _| app.scroll_by(40.0));
}
