//! `cognet`: the desktop browser.
//!
//! ```text
//! cognet [ADDRESS]                       open a window (default: the bundled demo)
//! cognet --screenshot OUT.png [ACTIONS] [ADDRESS]
//!                                      render headlessly to a PNG
//! cognet --explain ID [ADDRESS]          print the inspector report for #ID
//! cognet --dump-tree [ADDRESS]           print the parsed document tree
//! ```
//! Headless actions run in order: `--size WxH`, `--inspect`, `--click X,Y`,
//! `--hover X,Y`, `--scroll PX`, `--back`, `--forward`, `--address TEXT`,
//! `--select ID` (Inspect an element by id), `--resize WxH`.

// On Windows, a GUI program: no console window opens next to the browser.
// Started from a terminal, it prints there (see `attach_parent_console`).
#![cfg_attr(windows, windows_subsystem = "windows")]

use cognet_browser::{
    bundled::DEMO_URL, load_images_sync, load_page, load_page_opts, parse_address, profile,
    Fetcher, ImageLimits, ImageLoader, Page,
};
use cognet_shell::app::{BrowserApp, CursorKind, Key, Mods};
use cognet_shell::canvas::Canvas;
use cognet_shell::clipboard::SystemClipboard;
use cognet_shell::headless;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use url::Url;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WKey, NamedKey};
use winit::window::{CursorIcon, Window, WindowId};

const HELP: &str = "Cognet 2.0 - a browser with an independently written rendering engine

USAGE:
    cognet [--profile DIR | --private] [--download-dir DIR] [--no-js] [ADDRESS]
    cognet --screenshot OUT.png [--size WxH] [--inspect] [--click X,Y] [--hover X,Y]
         [--scroll PX] [--back] [--forward] [--address TEXT] [--select ID]
         [--resize WxH] [--find TEXT] [--find-next] [--find-prev]
         [--drag X1,Y1,X2,Y2] [--select-all] [--new-tab ADDRESS] [--bookmark]
         [--type TEXT] [--key Enter|Tab|Shift+Tab|Space|Up|Down|...]
         [--eval JS] [--wait MS] [--no-js] [--timing]
         [--profile DIR] [--download-dir DIR] [ADDRESS]
    cognet --explain ELEMENT_ID [--width PX] [ADDRESS]
    cognet --dump-tree [ADDRESS]

ADDRESS defaults to the bundled demo, cognet://demo/index.html.

The window keeps history, bookmarks, cookies and its cache in a profile
folder (on macOS ~/Library/Application Support/Cognet, on Windows
%APPDATA%\\Cognet, elsewhere ~/.local/share/cognet). --profile DIR uses
another folder; --private keeps nothing on disk. The headless tools keep
nothing on disk unless --profile is given.

Links to files Cognet doesn't display (zip, PDF, installers) are saved to
your Downloads folder (COGNET_DOWNLOAD_DIR or --download-dir picks
another); headless runs save them only with --download-dir. Cognet never
opens or runs a downloaded file. cognet://downloads lists them.

Page JavaScript runs in Cognet's script engine against Cognet's own document
tree; --no-js (or COGNET_NO_JS=1) turns it off. Headless: --eval JS prints
the value of JS on the page, --wait MS moves the page's timers forward.

--timing prints where the load's time went (page request, parsing, each
style sheet and script, style, layout, paint and images) to standard error.
Addresses are shown without their query; nothing is saved.

Cognet never checks for updates by itself. Open cognet://update and press
Check now to ask GitHub Releases once whether a newer version is out.
";

enum Action {
    Inspect,
    Click(f32, f32),
    Hover(f32, f32),
    Scroll(f32),
    Back,
    Forward,
    Address(String),
    Select(String),
    Resize(u32, u32),
    Find(String),
    FindStep(bool),
    Drag((f32, f32), (f32, f32)),
    SelectAll,
    NewTab(String),
    Bookmark,
    Type(String),
    Key(String),
    Eval(String),
    Wait(f64),
}

fn parse_xy(s: &str) -> Result<(f32, f32), String> {
    let (a, b) = s
        .split_once(',')
        .ok_or_else(|| format!("expected X,Y, got {s}"))?;
    Ok((
        a.trim().parse().map_err(|_| format!("bad number in {s}"))?,
        b.trim().parse().map_err(|_| format!("bad number in {s}"))?,
    ))
}

/// A Windows GUI program has no console of its own. When it was started from
/// a terminal, attach to that terminal so `--help`, the headless tools and
/// errors print there. Started from Explorer there is no parent console and
/// this does nothing. Output that is redirected to a file works either way.
#[cfg(windows)]
fn attach_parent_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    // SAFETY: AttachConsole takes a plain integer and touches no memory of
    // ours; failure (no parent console) is reported by its return value,
    // which is ignored on purpose.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() {
    #[cfg(windows)]
    attach_parent_console();
    if let Err(e) = run() {
        eprintln!("cognet: {e}");
        std::process::exit(2);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut screenshot: Option<String> = None;
    let mut explain: Option<String> = None;
    let mut dump = false;
    let mut size = (1280u32, 800u32);
    let mut width = 1000.0f32;
    let mut actions = Vec::new();
    let mut address: Option<String> = None;
    let mut profile_dir: Option<std::path::PathBuf> = None;
    let mut private = false;
    let mut download_dir: Option<std::path::PathBuf> = None;
    let mut no_js = std::env::var_os("COGNET_NO_JS").is_some();
    let mut timing = false;
    let mut i = 0;
    let next = |i: &mut usize| -> Result<String, String> {
        *i += 1;
        args.get(*i)
            .cloned()
            .ok_or_else(|| format!("{} needs a value", args[*i - 1]))
    };
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(());
            }
            "-V" | "--version" => {
                println!("cognet {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--screenshot" => screenshot = Some(next(&mut i)?),
            "--profile" => profile_dir = Some(next(&mut i)?.into()),
            "--private" => private = true,
            "--download-dir" => download_dir = Some(next(&mut i)?.into()),
            "--no-js" => no_js = true,
            "--timing" => timing = true,
            "--eval" => actions.push(Action::Eval(next(&mut i)?)),
            "--wait" => actions.push(Action::Wait(
                next(&mut i)?
                    .parse()
                    .map_err(|_| "--wait needs milliseconds".to_string())?,
            )),
            "--explain" => explain = Some(next(&mut i)?),
            "--dump-tree" => dump = true,
            "--width" => width = next(&mut i)?.parse().map_err(|_| "bad --width")?,
            "--size" => {
                let v = next(&mut i)?;
                let (w, h) = v.split_once('x').ok_or("--size wants WxH")?;
                size = (
                    w.parse().map_err(|_| "bad --size")?,
                    h.parse().map_err(|_| "bad --size")?,
                );
            }
            "--inspect" => actions.push(Action::Inspect),
            "--click" => {
                let (x, y) = parse_xy(&next(&mut i)?)?;
                actions.push(Action::Click(x, y));
            }
            "--hover" => {
                let (x, y) = parse_xy(&next(&mut i)?)?;
                actions.push(Action::Hover(x, y));
            }
            "--scroll" => actions.push(Action::Scroll(
                next(&mut i)?.parse().map_err(|_| "bad --scroll")?,
            )),
            "--back" => actions.push(Action::Back),
            "--forward" => actions.push(Action::Forward),
            "--address" => actions.push(Action::Address(next(&mut i)?)),
            "--select" => actions.push(Action::Select(next(&mut i)?)),
            "--resize" => {
                let v = next(&mut i)?;
                let (w, h) = v.split_once('x').ok_or("--resize wants WxH")?;
                actions.push(Action::Resize(
                    w.parse().map_err(|_| "bad --resize")?,
                    h.parse().map_err(|_| "bad --resize")?,
                ));
            }
            "--find" => actions.push(Action::Find(next(&mut i)?)),
            "--drag" => {
                let v = next(&mut i)?;
                let n: Vec<f32> = v
                    .split(',')
                    .map(|p| p.trim().parse::<f32>())
                    .collect::<Result<_, _>>()
                    .map_err(|_| format!("--drag wants X1,Y1,X2,Y2, got {v}"))?;
                if n.len() != 4 {
                    return Err(format!("--drag wants X1,Y1,X2,Y2, got {v}"));
                }
                actions.push(Action::Drag((n[0], n[1]), (n[2], n[3])));
            }
            "--select-all" => actions.push(Action::SelectAll),
            "--new-tab" => actions.push(Action::NewTab(next(&mut i)?)),
            "--bookmark" => actions.push(Action::Bookmark),
            "--type" => actions.push(Action::Type(next(&mut i)?)),
            "--key" => actions.push(Action::Key(next(&mut i)?)),
            "--find-next" => actions.push(Action::FindStep(true)),
            "--find-prev" => actions.push(Action::FindStep(false)),
            a if a.starts_with("--") => return Err(format!("unknown option {a}\n\n{HELP}")),
            a => address = Some(a.to_string()),
        }
        i += 1;
    }
    let start = match &address {
        Some(a) => parse_address(a).map_err(|e| e.to_string())?,
        None => Url::parse(DEMO_URL).expect("demo url"),
    };

    // Headless runs keep nothing on disk unless a profile is named; the
    // window uses the default profile unless --private is given.
    let headless_fetcher = || {
        let f = match &profile_dir {
            Some(d) => Fetcher::with_profile(d),
            None => Fetcher::new(),
        };
        // Headless runs save files only when asked to.
        f.set_download_dir(download_dir.clone());
        f
    };
    if dump || explain.is_some() {
        let fetcher = headless_fetcher();
        let mut page = load_page(&fetcher, &start);
        if explain.is_some() {
            load_images_sync(&fetcher, &mut page);
        }
        if dump {
            print!("{}", page.styled.doc.dump());
        }
        if let Some(id) = explain {
            let fonts = cognet_engine::FontSet::new();
            let r = page.render(width, &fonts);
            let doc = &page.styled.doc;
            let node = doc
                .get_element_by_id(&id)
                .or_else(|| doc.find_first(&id))
                .ok_or_else(|| format!("no element with id or tag \"{id}\" on {}", page.url))?;
            let e = page
                .styled
                .explain(&r, node)
                .ok_or("element has no style")?;
            print!("{}", e.to_text());
        }
        return Ok(());
    }

    if let Some(out) = screenshot {
        let fetcher = headless_fetcher();
        let mut app = BrowserApp::with_fetcher(fetcher.clone());
        app.set_javascript(!no_js);
        app.set_size(size.0 as f32, size.1 as f32);
        app.navigate_to(start);
        let settle_started = std::time::Instant::now();
        headless::settle(&mut app, &fetcher);
        let settle_time = settle_started.elapsed();
        if timing {
            print_timing(&app, settle_time, size.0);
        }
        for a in actions {
            match a {
                Action::Inspect => app.press(cognet_shell::app::Button::Inspect),
                Action::Click(x, y) => headless::click(&mut app, &fetcher, x, y),
                Action::Hover(x, y) => app.mouse_move(x, y),
                Action::Scroll(px) => app.scroll_by(px),
                Action::Back => app.press(cognet_shell::app::Button::Back),
                Action::Forward => app.press(cognet_shell::app::Button::Forward),
                Action::Address(t) => headless::type_address(&mut app, &fetcher, &t),
                Action::Select(id) => {
                    if !app.select_by_id(&id) {
                        return Err(format!("no element with id \"{id}\""));
                    }
                }
                Action::Resize(w, h) => {
                    size = (w, h);
                    app.set_size(w as f32, h as f32);
                }
                Action::Find(q) => headless::find(&mut app, &q),
                Action::FindStep(fwd) => app.find_step(fwd),
                Action::Drag(a, b) => headless::drag(&mut app, &fetcher, a, b),
                Action::SelectAll => app.select_all_page(),
                Action::NewTab(a) => {
                    let u = parse_address(&a).map_err(|e| e.to_string())?;
                    app.open_tab(u);
                }
                Action::Bookmark => app.toggle_bookmark(),
                Action::Type(t) => headless::type_text(&mut app, &fetcher, &t),
                Action::Key(k) => headless::press_key(&mut app, &fetcher, &k)?,
                Action::Eval(code) => println!("eval: {}", app.eval_script(&code)),
                Action::Wait(ms) => app.advance_script_clock(ms),
            }
            headless::settle(&mut app, &fetcher);
        }
        let frame_started = std::time::Instant::now();
        let canvas = headless::frame(&mut app, size.0, size.1);
        if timing {
            eprintln!(
                "first frame (layout and paint): {:.0} ms",
                frame_started.elapsed().as_secs_f64() * 1000.0
            );
        }
        canvas
            .pixmap
            .save_png(&out)
            .map_err(|e| format!("writing {out}: {e}"))?;
        println!("{}", app.status_text());
        println!(
            "history: {:?}",
            app.nav
                .history
                .entries()
                .iter()
                .map(|u| u.as_str())
                .collect::<Vec<_>>()
        );
        if let Some(t) = app.page_selection_text() {
            println!(
                "selection ({} chars):\n{t}\n-- end of selection --",
                t.chars().count()
            );
        }
        if let Some(f) = &app.find {
            println!("find: \"{}\" {}", f.field.text, f.count_label());
        }
        let (console, errors) = app.script_console();
        for l in console {
            println!("console: {l}");
        }
        for e in errors {
            println!("script error: {e}");
        }
        if let Some(e) = &app.explanation {
            println!("selected: {}", e.start_tag);
            print!("{}", e.to_text());
        }
        return Ok(());
    }

    let event_loop = open_event_loop()?;
    let fetcher = if private {
        Fetcher::new()
    } else {
        match profile_dir.or_else(profile::default_dir) {
            Some(d) => Fetcher::with_profile(&d),
            None => Fetcher::new(),
        }
    };
    // A bug in the engine stops one page, not the browser (see
    // cognet_browser::crash). Reports go to the profile, never in private
    // mode.
    cognet_browser::crash::install_hook();
    if let Some(d) = fetcher.profile().dir() {
        cognet_browser::crash::set_report_dir(d);
    }
    fetcher.set_download_dir(download_dir.or_else(cognet_browser::downloads::default_dir));
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_javascript(!no_js);
    // The window uses the system clipboard, opened on the first Copy, Cut
    // or Paste.
    app.set_clipboard(Box::new(SystemClipboard::default()));
    let mut shell = Shell {
        app,
        fetcher,
        proxy: event_loop.create_proxy(),
        win: None,
        mods: Mods::default(),
        start: Some(start),
        title: String::new(),
        live: Arc::new(Mutex::new(Vec::new())),
    };
    event_loop
        .run_app(&mut shell)
        .map_err(|e| format!("event loop failed: {e}"))
}

/// `--timing`: where the first load's time went, on standard error.
/// Addresses carry no query, and no cookies or headers are printed.
fn print_timing(app: &BrowserApp, settle: std::time::Duration, width: u32) {
    let Some(page) = app.page.as_ref() else {
        return;
    };
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
    eprintln!("timing for {}", cognet_browser::redact(&page.url));
    if let Some(e) = &page.error {
        eprintln!("result: error page ({})", e.title());
    }
    eprint!("{}", page.timing.report());
    let t = std::time::Instant::now();
    let fonts = cognet_engine::FontSet::new();
    let _ = page.render(width as f32, &fonts);
    eprintln!("layout at {width} px: {:.0} ms", ms(t.elapsed()));
    let page_total = page.timing.document.unwrap_or_default()
        + page.timing.parse
        + page.timing.resources_wall
        + page.timing.style;
    eprintln!(
        "images and page scripts after the page was shown: {:.0} ms",
        ms(settle.saturating_sub(page_total))
    );
    eprintln!("total until idle: {:.0} ms", ms(settle));
}

/// Connect to the display. On Linux a missing X11 or Wayland client
/// library used to end in a panic naming a `.so` file; say instead which
/// packages to install, and that the headless tools still work (2.0.1).
fn open_event_loop() -> Result<EventLoop<UserEvent>, String> {
    let quiet = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let built = std::panic::catch_unwind(|| EventLoop::<UserEvent>::with_user_event().build());
    std::panic::set_hook(quiet);
    match built {
        Ok(Ok(l)) => Ok(l),
        Ok(Err(e)) => Err(format!("could not open a window: {e}")),
        Err(p) => {
            let msg = p
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| p.downcast_ref::<&str>().copied())
                .unwrap_or("unknown error");
            if msg.contains("could not be loaded") {
                Err(format!(
                    "could not open a window: {msg}\n\
                     The window needs the X11/Wayland client libraries. On Debian or Ubuntu:\n    \
                     sudo apt install libxkbcommon-x11-0 libx11-6 libxcursor1 libxrandr2 libxi6\n\
                     On Fedora: sudo dnf install libxkbcommon-x11 libX11 libXcursor libXrandr libXi\n\
                     The headless tools (--screenshot, --dump-tree) work without them."
                ))
            } else {
                Err(format!("could not open a window: {msg}"))
            }
        }
    }
}

enum UserEvent {
    Loaded(u64, Box<Page>),
    Script(cognet_shell::app::ScriptJob, Result<String, String>),
    ScriptFetch(
        cognet_shell::app::ScriptFetchJob,
        Result<cognet_browser::scriptnet::ScriptResponse, String>,
    ),
    Image(u64, Url, cognet_engine::image::ImageStatus),
}

struct Win {
    window: Rc<Window>,
    _context: softbuffer::Context<Rc<Window>>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    canvas: Canvas,
}

struct Shell {
    app: BrowserApp,
    fetcher: Fetcher,
    proxy: EventLoopProxy<UserEvent>,
    win: Option<Win>,
    mods: Mods,
    start: Option<Url>,
    title: String,
    /// Generations of the pages shown in the tabs, shared with image
    /// workers so they can abandon pages that are gone.
    live: Arc<Mutex<Vec<u64>>>,
}

impl Shell {
    /// Start background fetches for anything the app asked to load.
    fn pump(&mut self) {
        while let Some(job) = self.app.take_fetch_job() {
            let fetcher = self.fetcher.clone();
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                let page = load_page_opts(&fetcher, &job.url, job.reload, job.post);
                let _ = proxy.send_event(UserEvent::Loaded(job.generation, Box::new(page)));
            });
        }
        // Network requests from page scripts, each on its own thread.
        while let Some(job) = self.app.take_script_fetch() {
            let fetcher = self.fetcher.clone();
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                let reply = fetcher.script_request(&job.page_url, &job.request);
                let _ = proxy.send_event(UserEvent::ScriptFetch(job, reply));
            });
        }
        // Scripts the page inserted are fetched on their own threads.
        while let Some(job) = self.app.take_script_job() {
            let fetcher = self.fetcher.clone();
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                let opts = cognet_browser::FetchOptions {
                    first_party: Some(job.page_url.clone()),
                    reload: false,
                    post: None,
                };
                let text = fetcher
                    .fetch_script_with(&job.url, &opts)
                    .map_err(|e| e.to_string());
                let _ = proxy.send_event(UserEvent::Script(job, text));
            });
        }
        // Images are fetched and decoded on one worker thread per page, in
        // document order, and each result is sent back as it finishes.
        while let Some(batch) = self.app.take_image_batch() {
            let fetcher = self.fetcher.clone();
            let proxy = self.proxy.clone();
            let live = self.live.clone();
            let generation = batch.generation;
            std::thread::spawn(move || {
                let mut loader = ImageLoader::new(fetcher, ImageLimits::default())
                    .for_page(&batch.page_url, batch.reload);
                let mut done: Vec<Url> = Vec::new();
                for job in batch.jobs {
                    // The tab navigated away, closed or pressed Stop:
                    // abandon the rest instead of downloading images nobody
                    // will see.
                    let wanted = live
                        .lock()
                        .map(|l| l.contains(&generation))
                        .unwrap_or(false);
                    if !wanted {
                        break;
                    }
                    if done.contains(&job.url) {
                        continue;
                    }
                    let status = loader.load(&job.url);
                    done.push(job.url.clone());
                    if proxy
                        .send_event(UserEvent::Image(generation, job.url, status))
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
    }

    fn after_input(&mut self) {
        if let Ok(mut l) = self.live.lock() {
            *l = self.app.live_generations();
        }
        self.pump();
        if let Some(w) = &self.win {
            let icon = match self.app.cursor() {
                CursorKind::Default => CursorIcon::Default,
                CursorKind::Pointer => CursorIcon::Pointer,
                CursorKind::Text => CursorIcon::Text,
            };
            w.window.set_cursor(icon);
            w.window.request_redraw();
        }
    }

    fn scale(&self) -> f32 {
        self.win
            .as_ref()
            .map(|w| w.window.scale_factor() as f32)
            .unwrap_or(1.0)
    }
}

fn map_key(k: &WKey) -> Key {
    match k {
        WKey::Named(n) => match n {
            NamedKey::Enter => Key::Enter,
            NamedKey::Escape => Key::Escape,
            NamedKey::Backspace => Key::Backspace,
            NamedKey::Delete => Key::Delete,
            NamedKey::ArrowLeft => Key::Left,
            NamedKey::ArrowRight => Key::Right,
            NamedKey::ArrowUp => Key::Up,
            NamedKey::ArrowDown => Key::Down,
            NamedKey::Home => Key::Home,
            NamedKey::End => Key::End,
            NamedKey::PageUp => Key::PageUp,
            NamedKey::PageDown => Key::PageDown,
            NamedKey::Space => Key::Space,
            NamedKey::F5 => Key::F5,
            NamedKey::F12 => Key::F12,
            NamedKey::Tab => Key::Tab,
            _ => Key::Other,
        },
        WKey::Character(s) => {
            if s.as_str() == " " {
                Key::Space
            } else {
                Key::Char(s.to_string())
            }
        }
        _ => Key::Other,
    }
}

impl ApplicationHandler<UserEvent> for Shell {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.win.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Cognet")
            .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 820.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(480.0, 320.0));
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Rc::new(w),
            Err(e) => {
                eprintln!("cognet: could not create a window: {e}");
                event_loop.exit();
                return;
            }
        };
        let context = softbuffer::Context::new(window.clone()).expect("softbuffer context");
        let surface =
            softbuffer::Surface::new(&context, window.clone()).expect("softbuffer surface");
        let size = window.inner_size();
        let scale = window.scale_factor() as f32;
        self.app
            .set_size(size.width as f32 / scale, size.height as f32 / scale);
        self.win = Some(Win {
            window,
            _context: context,
            surface,
            canvas: Canvas::new(size.width, size.height, scale),
        });
        if let Some(start) = self.start.take() {
            self.app.navigate_to(start);
        }
        self.app.enable_animations();
        self.after_input();
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Animated images on screen, or a page timer: wake when the next
        // one is due.
        let wake = match (self.app.next_frame_in(), self.app.next_script_timer_in()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        match wake {
            Some(d) => {
                event_loop.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(
                    std::time::Instant::now() + d,
                ));
            }
            None => event_loop.set_control_flow(winit::event_loop::ControlFlow::Wait),
        }
    }

    fn new_events(&mut self, _event_loop: &ActiveEventLoop, cause: winit::event::StartCause) {
        if let winit::event::StartCause::ResumeTimeReached { .. } = cause {
            if let Some(w) = &self.win {
                w.window.request_redraw();
            }
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        self.guarded("handling a finished download", |shell| {
            shell.on_user_event(event)
        });
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if matches!(event, WindowEvent::CloseRequested) {
            event_loop.exit();
            return;
        }
        let mut quit = false;
        self.guarded("responding to input", |shell| {
            quit = shell.on_window_event(event);
        });
        if quit {
            event_loop.exit();
        }
    }
}

impl Shell {
    /// Run an event handler; a bug in the engine on the current page
    /// replaces that page with Cognet's crash page and keeps the window open.
    fn guarded(&mut self, stage: &str, f: impl FnOnce(&mut Shell)) {
        let url = self.app.current_url();
        let r = cognet_browser::crash::guard(stage, url.as_ref(), || f(self));
        if let Err(c) = r {
            self.app.page_crashed(&c);
            self.after_input();
        }
    }

    fn on_user_event(&mut self, event: UserEvent) {
        match event {
            UserEvent::Loaded(generation, page) => {
                self.app.finish_load(generation, *page);
                self.after_input();
            }
            UserEvent::Image(generation, url, status) => {
                self.app.finish_image(generation, &url, status);
                self.after_input();
            }
            UserEvent::Script(job, text) => {
                self.app.finish_script(&job, text);
                self.after_input();
            }
            UserEvent::ScriptFetch(job, reply) => {
                self.app.finish_script_fetch(&job, reply);
                self.after_input();
            }
        }
    }

    /// Returns true when the window should close.
    fn on_window_event(&mut self, event: WindowEvent) -> bool {
        let scale = self.scale();
        match event {
            WindowEvent::Resized(size) => {
                self.app
                    .set_size(size.width as f32 / scale, size.height as f32 / scale);
                self.after_input();
            }
            WindowEvent::ScaleFactorChanged { .. } => self.after_input(),
            WindowEvent::ModifiersChanged(m) => {
                let s = m.state();
                self.mods = Mods {
                    ctrl: s.control_key(),
                    alt: s.alt_key(),
                    shift: s.shift_key(),
                    meta: s.super_key(),
                };
                self.app.set_modifiers(self.mods);
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.app
                    .mouse_move(position.x as f32 / scale, position.y as f32 / scale);
                self.after_input();
            }
            WindowEvent::CursorLeft { .. } => {
                self.app.mouse_move(-1.0, -1.0);
                self.after_input();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } => {
                match button {
                    MouseButton::Left => {
                        let (x, y) = self.last_mouse();
                        self.app.mouse_down(x, y);
                    }
                    MouseButton::Middle => {
                        let (x, y) = self.last_mouse();
                        self.app.middle_click(x, y);
                    }
                    MouseButton::Back => self.app.press(cognet_shell::app::Button::Back),
                    MouseButton::Forward => self.app.press(cognet_shell::app::Button::Forward),
                    _ => {}
                }
                self.after_input();
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                self.app.mouse_up();
                self.after_input();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y * 48.0,
                    MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / scale,
                };
                self.app.wheel(dy);
                self.after_input();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed {
                    if std::env::var_os("COGNET_DEBUG_KEYS").is_some() {
                        eprintln!("key {:?} mods {:?}", event.logical_key, self.mods);
                    }
                    self.app.key(map_key(&event.logical_key), self.mods);
                    if self.app.quit_requested {
                        return true;
                    }
                    self.after_input();
                }
            }
            WindowEvent::RedrawRequested => {
                let Some(w) = self.win.as_mut() else {
                    return false;
                };
                let size = w.window.inner_size();
                let (Some(pw), Some(ph)) =
                    (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
                else {
                    return false;
                };
                if w.surface.resize(pw, ph).is_err() {
                    return false;
                }
                let scale = w.window.scale_factor() as f32;
                w.canvas.resize(size.width, size.height, scale);
                self.app.draw(&mut w.canvas);
                if let Ok(mut buffer) = w.surface.buffer_mut() {
                    w.canvas.copy_to_xrgb(&mut buffer);
                    let _ = buffer.present();
                }
                let title = self.app.window_title();
                if title != self.title {
                    w.window.set_title(&title);
                    self.title = title;
                }
            }
            _ => {}
        }
        false
    }

    fn last_mouse(&self) -> (f32, f32) {
        self.app.mouse_position()
    }
}
