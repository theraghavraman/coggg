//! CoGgg desktop shell. [`app::BrowserApp`] holds all browser UI state and
//! draws into a [`canvas::Canvas`]; `main.rs` connects it to a `winit`
//! window, and [`headless`] drives it without one (for screenshots and
//! tests).

pub mod app;
pub mod calls;
pub mod canvas;
pub mod cdp;
pub mod clipboard;
pub mod compose;
pub mod crew;
pub mod extensions;
pub mod gpu;
pub mod graphics;
pub mod mail;
pub mod mcp;
pub mod media;
pub mod network;
pub mod panel;
pub mod print;
pub mod room;
pub mod scrape;
pub mod service;
pub mod textfield;
pub mod tidy;
pub mod update;
pub mod webtests;

pub mod headless {
    use crate::app::{BrowserApp, Key, Mods};
    use crate::canvas::Canvas;
    use coggg_browser::{load_page_for, Fetcher, ImageLimits, ImageLoader};
    use std::time::{Duration, Instant};

    const MAX_STEPS: usize = 1000;
    /// How many requests of scripts at the same time.
    const AT_ONCE: usize = 24;
    /// Most timers one wait runs one by one.
    const MAX_WAITS: usize = 5000;
    /// Rounds of timers that are due at once: some pages never stop.
    const MAX_ROUNDS: usize = 50;
    /// How long to wait for what runs beside the page (sockets, workers):
    /// while it is at work, and once it is quiet.
    const PATIENCE: Duration = Duration::from_secs(15);
    const QUIET: Duration = Duration::from_millis(40);

    /// Let `ms` milliseconds of the page's time go by, one timer after the
    /// other, without waiting for them.
    pub fn wait(app: &mut BrowserApp, fetcher: &Fetcher, ms: f64) {
        let mut left = ms;
        for _ in 0..MAX_WAITS {
            // The background scripts of extensions have clocks of their own,
            // and so have films.
            if !fetcher.extensions().active().is_empty() || app.mail().is_ticking() {
                let begun = Instant::now();
                settle(app, fetcher);
                app.run_script_timers();
                std::thread::sleep(Duration::from_millis(5));
                left -= begun.elapsed().as_secs_f64() * 1000.0;
                if left <= 0.0 {
                    return;
                }
                continue;
            }
            let next = app.next_script_timer_in().map(|d| d.as_millis() as f64);
            let Some(step) = next.map(|t| t.max(1.0)).filter(|t| *t < left) else {
                break;
            };
            app.advance_script_clock(step);
            // What waiting for workers took has gone by for the page too.
            let begun = Instant::now();
            settle(app, fetcher);
            left -= step + begun.elapsed().as_secs_f64() * 1000.0;
        }
        app.advance_script_clock(left.max(0.0));
    }

    /// Run pending page and image loads synchronously until the app is
    /// idle. The window does the same work on background threads.
    ///
    /// A page can go on asking for files for ever (a script that loads
    /// itself again): that ends here after [`MAX_STEPS`] of them.
    pub fn settle(app: &mut BrowserApp, fetcher: &Fetcher) {
        let mut rounds = 0;
        let mut steps = 0;
        let begun = Instant::now();
        app.sync_extensions();
        while steps < MAX_STEPS {
            steps += 1;
            if let Some(job) = app.take_fetch_job() {
                let page = load_page_for(fetcher, &job.url, &job.options());
                app.finish_load(job.generation, page);
                continue;
            }
            // All that the scripts have asked for, at once.
            let next = std::iter::from_fn(|| app.take_script_fetch());
            let jobs: Vec<_> = next.take(AT_ONCE).collect();
            if !jobs.is_empty() {
                let ask = |job: &crate::app::ScriptFetchJob| {
                    let fetcher = fetcher.on_behalf(&job.behalf);
                    fetcher.script_request(&job.page_url, &job.request)
                };
                let replies: Vec<_> = match &jobs[..] {
                    [one] => vec![ask(one)],
                    all => std::thread::scope(|s| {
                        let asked: Vec<_> = all.iter().map(|j| s.spawn(|| ask(j))).collect();
                        let lost = |_| Err("the request broke off".to_string());
                        let done = asked.into_iter().map(|a| a.join().unwrap_or_else(lost));
                        done.collect()
                    }),
                };
                steps += jobs.len();
                for (job, reply) in jobs.iter().zip(replies) {
                    app.finish_script_fetch(job, reply);
                }
                continue;
            }
            if let Some(job) = app.take_script_job() {
                let text = BrowserApp::fetch_script_job(fetcher, &job);
                app.finish_script(&job, text);
                continue;
            }
            // What scripts do bit by bit, such as the requests of a database.
            if begun.elapsed() < PATIENCE && app.scripts_busy() {
                app.run_script_timers();
                steps -= 1;
                continue;
            }
            // Timers already due (setTimeout 0, a just-finished interval).
            let due = |app: &mut BrowserApp| {
                let next = app.next_script_timer_in();
                next.is_some_and(|d| d.as_millis() == 0)
            };
            if rounds < MAX_ROUNDS && due(app) {
                app.run_script_timers();
                rounds += 1;
                continue;
            }
            if !app.mail().is_empty() && begun.elapsed() < PATIENCE {
                app.read_mail();
                steps -= 1;
                continue;
            }
            // Only now, once for all that the scripts have done.
            app.catch_up();
            if let Some(job) = app.take_font_job() {
                let font = job.load(fetcher);
                app.finish_font(&job, font);
                continue;
            }
            if let Some(batch) = app.take_image_batch() {
                let own = fetcher.on_behalf(&batch.behalf);
                let mut loader = ImageLoader::new(own, ImageLimits::default())
                    .for_page(&batch.page_url, batch.reload)
                    .with_policies(&batch.jobs);
                let urls: Vec<_> = batch.jobs.into_iter().map(|j| j.url).collect();
                loader.load_all(&urls, &|| true, &mut |url, status| {
                    app.finish_image(batch.generation, url, status)
                });
                continue;
            }
            // Threads beside the page: an answer may be on its way.
            if app.has_beside() && begun.elapsed() < PATIENCE {
                let most = match app.mail().is_expected() {
                    true => PATIENCE,
                    // It is never quiet while a film plays.
                    false if app.mail().is_ticking() => break,
                    false => QUIET,
                };
                if app.mail().wait(most) || most == PATIENCE {
                    steps -= 1;
                    continue;
                }
            }
            break;
        }
    }

    /// Click at a window point, as a mouse would (move, then press).
    pub fn click(app: &mut BrowserApp, fetcher: &Fetcher, x: f32, y: f32) {
        app.mouse_move(x, y);
        app.mouse_down(x, y);
        app.mouse_up();
        settle(app, fetcher);
        app.mouse_move(x, y);
    }

    /// Press at one window point, drag to another and release, as a mouse
    /// selecting text does.
    pub fn drag(app: &mut BrowserApp, fetcher: &Fetcher, from: (f32, f32), to: (f32, f32)) {
        app.mouse_move(from.0, from.1);
        app.mouse_down(from.0, from.1);
        // Move in a few steps, like a real pointer.
        for i in 1..=4 {
            let t = i as f32 / 4.0;
            app.mouse_move(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        }
        app.mouse_up();
        settle(app, fetcher);
    }

    /// Type into the address bar and press Enter.
    pub fn type_address(app: &mut BrowserApp, fetcher: &Fetcher, text: &str) {
        app.key(
            Key::Char("l".into()),
            Mods {
                ctrl: true,
                ..Mods::default()
            },
        );
        app.key(Key::Char(text.into()), Mods::default());
        app.key(Key::Enter, Mods::default());
        settle(app, fetcher);
    }

    /// Open find-in-page and type a query, as Cmd+F (Ctrl+F) and typing do.
    pub fn find(app: &mut BrowserApp, query: &str) {
        app.key(
            Key::Char("f".into()),
            Mods {
                ctrl: true,
                ..Mods::default()
            },
        );
        app.key(Key::Char(query.into()), Mods::default());
    }

    /// Type text into whatever has the keyboard (a page's form field).
    pub fn type_text(app: &mut BrowserApp, fetcher: &Fetcher, text: &str) {
        for c in text.chars() {
            let key = if c == ' ' {
                Key::Space
            } else {
                Key::Char(c.to_string())
            };
            app.key(key, Mods::default());
        }
        settle(app, fetcher);
    }

    /// Press a named key: Enter, Tab, Shift+Tab, Space, Escape, Up, Down,
    /// Left, Right, Backspace.
    pub fn press_key(app: &mut BrowserApp, fetcher: &Fetcher, name: &str) -> Result<(), String> {
        let mut mods = Mods::default();
        let mut k = name;
        if let Some(rest) = name.strip_prefix("Shift+") {
            mods.shift = true;
            k = rest;
        }
        let key = match k.to_ascii_lowercase().as_str() {
            "enter" => Key::Enter,
            "tab" => Key::Tab,
            "space" => Key::Space,
            "escape" | "esc" => Key::Escape,
            "up" => Key::Up,
            "down" => Key::Down,
            "left" => Key::Left,
            "right" => Key::Right,
            "backspace" => Key::Backspace,
            "delete" => Key::Delete,
            "home" => Key::Home,
            "end" => Key::End,
            _ => return Err(format!("unknown key {name}")),
        };
        app.key(key, mods);
        settle(app, fetcher);
        Ok(())
    }

    /// Draw a frame of the given logical size.
    pub fn frame(app: &mut BrowserApp, w: u32, h: u32) -> Canvas {
        let mut canvas = Canvas::new(w, h, 1.0);
        app.set_size(w as f32, h as f32);
        app.draw(&mut canvas);
        canvas
    }
}
