//! CoGgg desktop shell. [`app::BrowserApp`] holds all browser UI state and
//! draws into a [`canvas::Canvas`]; `main.rs` connects it to a `winit`
//! window, and [`headless`] drives it without one (for screenshots and
//! tests).

pub mod app;
pub mod calls;
pub mod canvas;
pub mod clipboard;
pub mod compose;
pub mod crew;
pub mod extensions;
pub mod gpu;
pub mod graphics;
pub mod mail;
pub mod media;
pub mod network;
pub mod panel;
pub mod print;
pub mod room;
pub mod service;
pub mod textfield;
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

    /// A key with what is held down beside it, as `--key` names it: `Enter`,
    /// `Shift+Tab`, `Ctrl+F`, `Option+Left`, `Command+Shift+T`, `Ctrl++`.
    /// Also where the key is on a keyboard, as pages are told (`KeyF`).
    pub fn parse_key(name: &str) -> Result<(Key, Mods, String), String> {
        let unknown = || format!("unknown key {name}");
        let mut mods = Mods::default();
        let mut k = name;
        // A `+` at the very start of what is left is the key itself.
        while let Some(at) = k.find('+').filter(|at| *at > 0) {
            let held = match k[..at].to_ascii_lowercase().as_str() {
                "shift" => &mut mods.shift,
                "ctrl" | "control" => &mut mods.ctrl,
                "option" | "alt" => &mut mods.alt,
                "command" | "cmd" | "meta" => &mut mods.meta,
                _ => return Err(unknown()),
            };
            *held = true;
            k = &k[at + 1..];
        }
        let (key, place) = match k.to_ascii_lowercase().as_str() {
            "enter" => (Key::Enter, "Enter"),
            "tab" => (Key::Tab, "Tab"),
            "space" => (Key::Space, "Space"),
            "escape" | "esc" => (Key::Escape, "Escape"),
            "up" => (Key::Up, "ArrowUp"),
            "down" => (Key::Down, "ArrowDown"),
            "left" => (Key::Left, "ArrowLeft"),
            "right" => (Key::Right, "ArrowRight"),
            "backspace" => (Key::Backspace, "Backspace"),
            "delete" => (Key::Delete, "Delete"),
            "home" => (Key::Home, "Home"),
            "end" => (Key::End, "End"),
            "pageup" => (Key::PageUp, "PageUp"),
            "pagedown" => (Key::PageDown, "PageDown"),
            "f5" => (Key::F5, "F5"),
            "f6" => (Key::F6, "F6"),
            "f11" => (Key::F11, "F11"),
            "f12" => (Key::F12, "F12"),
            one => {
                let mut all = one.chars();
                let (Some(c), None) = (all.next(), all.next()) else {
                    return Err(unknown());
                };
                if c.is_whitespace() || c.is_control() {
                    return Err(unknown());
                }
                let place = match c {
                    'a'..='z' => format!("Key{}", c.to_ascii_uppercase()),
                    '0'..='9' => format!("Digit{c}"),
                    _ => String::new(),
                };
                // `Ctrl+F` is the key with an F on it, which gives an `f`
                // and only with Shift an `F`, as from a keyboard.
                let text = match mods.shift {
                    true => one.to_uppercase(),
                    false => one.to_string(),
                };
                return Ok((Key::Char(text), mods, place));
            }
        };
        Ok((key, mods, place.to_string()))
    }

    /// Press a key and let it go; [`parse_key`] says how it is named.
    pub fn press_key(app: &mut BrowserApp, fetcher: &Fetcher, name: &str) -> Result<(), String> {
        let (key, mods, place) = parse_key(name)?;
        let before = std::mem::replace(&mut app.key_place, (place, false));
        app.key(key, mods);
        app.key_place = before;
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
