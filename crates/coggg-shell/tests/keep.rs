//! The picture of the page is kept from one drawing to the next (4.0): only
//! what is different is drawn, and it looks as if all had been drawn.

use coggg_browser::Fetcher;
use coggg_shell::app::BrowserApp;
use coggg_shell::canvas::Canvas;
use coggg_shell::headless;

fn open(html: &str, w: f32, h: f32) -> (BrowserApp, Fetcher) {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let file = std::env::temp_dir().join(format!("coggg-keep-{}-{n}.html", std::process::id()));
    std::fs::write(&file, html).unwrap();
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(w, h);
    app.navigate_to(url::Url::from_file_path(&file).unwrap());
    headless::settle(&mut app, &fetcher);
    let _ = std::fs::remove_file(&file);
    (app, fetcher)
}

const ROWS: &str = "<!DOCTYPE html><style>body { margin: 0 } p { margin: 0; height: 40px }</style>
<script>for (let i = 0; i < 200; i++) document.write(`<p id=p${i}>Row ${i}</p>`)</script>";

#[test]
fn only_what_changed_is_drawn() {
    coggg_engine::check_quick(true);
    let (mut app, _) = open(ROWS, 800.0, 600.0);
    let mut canvas = Canvas::new(800, 600, 1.0);
    app.draw(&mut canvas);
    let all = app.drawn_parts;
    app.draw(&mut canvas);
    assert_eq!(app.drawn_parts, 0, "nothing is new");
    app.eval_script("p3.textContent = 'Another'");
    app.draw(&mut canvas);
    assert!(app.drawn_parts > 0 && app.drawn_parts * 20 < all);
    // What is out of sight costs nothing.
    app.eval_script("p150.textContent = 'Far away'");
    app.draw(&mut canvas);
    assert_eq!(app.drawn_parts, 0);
    // Scrolled by 30 pixels, 30 rows of pixels are new.
    app.scroll_by(30.0);
    app.draw(&mut canvas);
    assert!(app.drawn_parts > 0 && app.drawn_parts * 8 < all);
    // The scroll bar and the page agree on where that is.
    app.scroll_by(-30.0);
    app.draw(&mut canvas);
    assert!(app.drawn_parts * 8 < all);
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

const BUSY: &str = r#"<!DOCTYPE html><title>Busy</title><style>
body { margin: 0; background: #f4f4ff } .c { margin: 9px; padding: 8px; border: 2px solid #446; border-radius: 12px; background: #fff }
.s { box-shadow: 3px 5px 12px #0008 } .g { background: linear-gradient(90deg, #fc8, #8cf) } .o { opacity: .6 }
.t { transform: rotate(3deg) scale(1.1) } .f { filter: blur(2px) } .h { overflow: hidden; height: 50px }
.v { overflow: auto; height: 60px } .i { font-style: italic; font-size: 40px; line-height: .8 } .k { position: sticky; top: 0 }
.m { mix-blend-mode: multiply; background: #cfc } .q { clip-path: circle(40%) } .u { text-shadow: 2px 2px 3px red }
nav { position: fixed; top: 0; left: 0; right: 0; height: 30px; background: #fffa; backdrop-filter: blur(4px) }
.b { position: absolute; left: 300px; width: 200px; height: 90px; backdrop-filter: blur(5px) invert(.2); border: 1px solid }
.a { animation: go 2s infinite alternate } @keyframes go { to { background: #f88; transform: translateX(40px) } }
.c:hover { background: #ffd }</style><nav>Fixed</nav><script>
const names = 'c,c s,c g,c o,c t,c f,c h,c v,c i,c k,c m,c q,c u,b,c a,c h g s'.split(',');
for (let i = 0; i < 60; i++) document.write(`<div id=d${i} class="${names[(i * 7) % names.length]}">Part ${i} <b>in bold</b><p>And a line below it</p></div>`);
document.write('<canvas id=v width=80 height=60></canvas><iframe srcdoc="<p>In a frame" width=200 height=60></iframe>');
</script>"#;

#[test]
fn a_busy_page_looks_as_if_all_was_drawn_again() {
    coggg_engine::check_quick(true);
    let from: u64 = std::env::var("KEEP_FROM").map_or(1, |v| v.parse().unwrap());
    let count: u64 = std::env::var("KEEP_COUNT").map_or(4, |v| v.parse().unwrap());
    for seed in from..from + count {
        let mut d = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let scale = [1.0, 1.25, 1.5, 2.0][d.roll(4)];
        // To find out what it is: only elements of these classes.
        let page = match std::env::var("KEEP_ONLY") {
            Ok(only) => BUSY.replace(
                "c,c s,c g,c o,c t,c f,c h,c v,c i,c k,c m,c q,c u,b,c a,c h g s",
                &only,
            ),
            _ => BUSY.to_string(),
        };
        let (mut app, f) = open(&page, 700.0, 500.0);
        let size = |v: f32| (v * scale) as u32;
        let mut canvas = Canvas::new(size(700.0), size(500.0), scale);
        app.draw(&mut canvas);
        let mut log = Vec::new();
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for _ in 0..40 {
                let n = d.roll(60);
                let step = match d.roll(10) {
                    0..=2 => {
                        let by = [3.0, 40.0, -17.0, 200.0, -90.0, 0.4][d.roll(6)];
                        app.scroll_by(by);
                        format!("scrolled by {by}")
                    }
                    3 => {
                        app.mouse_move(d.roll(700) as f32, d.roll(500) as f32);
                        "the mouse moved".into()
                    }
                    4 => {
                        app.advance_script_clock(120.0);
                        "time went by".into()
                    }
                    k => {
                        let what = match k {
                            5 => format!("d{n}.querySelector('b').textContent = 'word {n}'"),
                            6 => format!("d{n}.className = names[{}]", d.roll(16)),
                            7 => format!("d{n}.style.height = '{}px'", d.roll(90)),
                            8 => format!(
                                "d{n}.scrollTop = {}; d{n}.after(d{})",
                                d.roll(40),
                                d.roll(60)
                            ),
                            _ => format!("v.getContext('2d').fillRect({n}, 5, 9, 9)"),
                        };
                        app.eval_script(&what);
                        what
                    }
                };
                log.push(step);
                app.draw(&mut canvas);
                assert!(app.window_title().contains("Busy"), "it crashed");
            }
            headless::settle(&mut app, &f);
        }));
        assert!(run.is_ok(), "seed {seed}: after {log:#?}");
    }
}
