//! `coggg`: the desktop browser.
//!
//! ```text
//! coggg [ADDRESS]                       open a window
//! coggg --screenshot OUT.png [ACTIONS] [ADDRESS]
//!                                      render headlessly to a PNG
//! coggg --print-to-pdf OUT.pdf [ACTIONS] [ADDRESS]
//!                                      print headlessly to a PDF
//! coggg --explain ID [ADDRESS]          print the inspector report for #ID
//! coggg --dump-tree [ADDRESS]           print the parsed document tree
//! ```
//! Headless actions run in order: `--size WxH`, `--inspect`, `--click X,Y`,
//! `--hover X,Y`, `--scroll PX`, `--back`, `--forward`, `--address TEXT`,
//! `--select ID` (Inspect an element by id), `--resize WxH`.

// On Windows, a GUI program: no console window opens next to the browser.
// Started from a terminal, it prints there (see `attach_parent_console`).
#![cfg_attr(windows, windows_subsystem = "windows")]

use coggg_browser::{
    bundled::DEMO_URL, load_images_sync, load_page, load_page_for, parse_address, profile, Fetcher,
    ImageLimits, ImageLoader, Page,
};
use coggg_shell::app::{BrowserApp, HostCommand, Key, Mods};
use coggg_shell::canvas::Canvas;
use coggg_shell::clipboard::SystemClipboard;
use coggg_shell::headless;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use url::Url;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WKey, NamedKey};
use winit::window::{CursorIcon, Window, WindowId};

/// Counts memory so a page script can be stopped before it takes it all.
#[global_allocator]
static ALLOCATOR: coggg_script::CountingAllocator = coggg_script::CountingAllocator;

const HELP: &str = concat!(
    "CoGgg ",
    env!("CARGO_PKG_VERSION"),
    " - a browser with an independently written rendering engine

USAGE:
    coggg [--profile DIR | --private] [--download-dir DIR] [--no-js]
         [--extension FOLDER] [--one-process] [--no-sandbox] [--no-gpu]
         [ADDRESS]
    coggg --screenshot OUT.png [--size WxH] [--inspect] [--click X,Y] [--hover X,Y]
         [--click-on SELECTOR] [--double-click-on SELECTOR]
         [--hover-on SELECTOR]
         [--scroll PX] [--back] [--forward] [--reload] [--address TEXT] [--select ID]
         [--resize WxH] [--find TEXT] [--find-next] [--find-prev]
         [--drag X1,Y1,X2,Y2] [--select-all] [--new-tab ADDRESS] [--bookmark]
         [--zoom PERCENT] [--menu] [--right-click X,Y] [--type-address TEXT]
         [--type TEXT] [--key Enter|Tab|Shift+Tab|Space|Up|Down|...]
         [--eval JS] [--wait MS] [--no-js] [--timing]
         [--extension FOLDER] [--extension-button NUMBER]
         [--profile DIR] [--download-dir DIR] [ADDRESS]
    coggg --print-to-pdf OUT.pdf [--paper A4|A3|A5|LETTER|LEGAL[-landscape]]
         [--print-margins MM] [--print-scale PERCENT] [--pages N-M]
         [--print-backgrounds] [the actions of --screenshot] [ADDRESS]
    coggg --explain ELEMENT_ID [--width PX] [ADDRESS]
    coggg --dump-tree [ADDRESS]
    coggg mcp [--profile DIR] [--size WxH] [--no-js] [--download-dir DIR]
    coggg scrape [--read markdown|links|snapshot] [--at-once N] [--wait MS]
         [--profile DIR] ADDRESS...
    coggg cdp [--port N] [--profile DIR] [--no-js] [ADDRESS]

ADDRESS is a web address, a file on this computer, or words to search for.
Without one, the window opens what Settings says (the new tab page at
first) and the headless tools open the tour, coggg://demo/index.html.

The window keeps history, bookmarks, cookies and its cache in a profile
folder (on macOS ~/Library/Application Support/CoGgg, on Windows
%APPDATA%\\CoGgg, elsewhere ~/.local/share/coggg). --profile DIR uses
another folder; --private keeps nothing on disk. The headless tools keep
nothing on disk unless --profile is given.

Links to files CoGgg doesn't display (zip, PDF, installers) are saved to
your Downloads folder (COGGG_DOWNLOAD_DIR or --download-dir picks
another); headless runs save them only with --download-dir. CoGgg never
opens or runs a downloaded file. coggg://downloads lists them.

Page JavaScript runs in CoGgg's script engine against CoGgg's own document
tree; --no-js (or COGGG_NO_JS=1) turns it off, and --no-jit only its machine
code. Headless: --eval JS prints the value of JS on the page, --wait MS moves
the page's timers forward.

--extension adds an extension made for Chrome from its folder or its .zip or
.crx file; coggg://extensions lists what was added. COGGG_EXTENSION_LOG=1
prints what their scripts write.

The window runs each site's pages in a process of its own, a room, in a
sandbox, makes connections in another, and draws the toolbar and tabs itself; coggg://processes lists the
rooms. --one-process (or COGGG_ONE_PROCESS=1) runs every page in the
window's process, as before 3.4; --no-sandbox (or COGGG_NO_SANDBOX=1) keeps
the rooms but starts them without their sandbox.

The window and 3D pictures (WebGL) are drawn with the graphics card where there
is one that works, otherwise with the processor; --no-gpu (or COGGG_NO_GPU=1)
asks for the processor. coggg://processes says which. The headless tools always use the
processor.

Ctrl+P (Cmd+P on a Mac) prints the page: CoGgg writes it as a PDF and the
system's PDF viewer shows it, to print. Ctrl+Shift+P saves the PDF instead.
--print-to-pdf does the same without a window. The paper is A4 with 10 mm
margins unless the page's @page rules or the options say otherwise.
Backgrounds are left out unless --print-backgrounds is given.

coggg mcp runs CoGgg as a Model Context Protocol server for AI agents, over
standard input and output, with no window. Its tools open pages, read them
(a snapshot of their parts with a ref for each, Markdown, links), click,
type, take screenshots and PDFs and run JavaScript. docs/MCP.md says how to
add it to an agent. coggg scrape reads many pages at once (4 at a time
unless --at-once says otherwise) and prints each as a line of JSON with
its Markdown, links or snapshot. coggg cdp lets Puppeteer, Playwright and
other programs made for Chrome drive CoGgg over the DevTools protocol, on
port 9222 of this computer unless --port says otherwise; started with
--remote-debugging-port=N, as those programs start Chrome, it does the same.

--timing prints where the load's time went (page request, parsing, each
style sheet and script, style, layout, paint and images) to standard error.
Addresses are shown without their query; nothing is saved.

coggg://update asks GitHub Releases once whether a newer version is out. A
build made with an update key also looks once a day and uses the new version
at the next start, unless the settings say no.

For whoever publishes CoGgg: --update-key FILE makes the key for updates,
--sign-update FILE ARCHIVE... writes a release's signed list. See
docs/RELEASING.md.
"
);

fn no_match(selector: &str) -> String {
    format!("nothing shown on the page matches \"{selector}\"")
}

enum Action {
    Inspect,
    Click(f32, f32),
    /// Once, or twice, on the first element a selector finds.
    ClickOn(String, bool),
    HoverOn(String),
    Hover(f32, f32),
    Scroll(f32),
    Back,
    Forward,
    Reload,
    Address(String),
    Select(String),
    Resize(u32, u32),
    Find(String),
    FindStep(bool),
    Drag((f32, f32), (f32, f32)),
    SelectAll,
    NewTab(String),
    Bookmark,
    RightClick(f32, f32),
    Menu,
    Zoom(u16),
    TypeAddress(String),
    Type(String),
    Key(String),
    Eval(String),
    Wait(f64),
    ExtensionButton(u8),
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

/// Report an error CoGgg can't go on from. A Windows program started from
/// Explorer has no console, so it gets a message box too.
fn fatal(message: &str) {
    eprintln!("coggg: {message}");
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(
                window: *mut std::ffi::c_void,
                text: *const u16,
                caption: *const u16,
                kind: u32,
            ) -> i32;
        }
        const MB_ICONERROR: u32 = 0x10;
        // Only when a window was wanted, not for a mistyped option.
        if std::env::args().len() <= 2 {
            let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
            let (text, caption) = (wide(message), wide("CoGgg"));
            // SAFETY: both strings end in a zero and live until it returns.
            unsafe {
                MessageBoxW(
                    std::ptr::null_mut(),
                    text.as_ptr(),
                    caption.as_ptr(),
                    MB_ICONERROR,
                );
            }
        }
    }
}

fn main() {
    // A room for the pages of one site (3.4): see `coggg_shell::room`.
    if std::env::args().nth(1).as_deref() == Some("--room") {
        std::process::exit(coggg_shell::room::child::run());
    }
    // The decoders of films and sounds (3.6): see `coggg_shell::media`.
    if std::env::args().nth(1).as_deref() == Some("--media") {
        std::process::exit(coggg_shell::media::process::run());
    }
    // What draws 3D canvases with the graphics card (4.3).
    if std::env::args().nth(1).as_deref() == Some("--graphics") {
        std::process::exit(coggg_shell::graphics::process::run());
    }
    // What opens the microphone (5.1): see `coggg_shell::calls`.
    if std::env::args().nth(1).as_deref() == Some("--microphone") {
        std::process::exit(coggg_shell::calls::microphone::run());
    }
    // What makes the connections (5.0): see `coggg_shell::network`.
    if std::env::args().nth(1).as_deref() == Some("--network") {
        std::process::exit(coggg_shell::network::run());
    }
    #[cfg(windows)]
    attach_parent_console();
    if let Err(e) = run() {
        fatal(&e);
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
    let mut print_to: Option<String> = None;
    let mut paper_name: Option<String> = None;
    let mut print_backgrounds = false;
    let mut print_scale: Option<f32> = None;
    let mut print_margins: Option<f32> = None;
    let mut print_pages: Option<(usize, usize)> = None;
    let mut download_dir: Option<std::path::PathBuf> = None;
    let mut no_js = std::env::var_os("COGGG_NO_JS").is_some();
    let mut timing = false;
    let mut extensions: Vec<String> = Vec::new();
    let mut one_process = std::env::var_os("COGGG_ONE_PROCESS").is_some();
    let mut no_sandbox = std::env::var_os("COGGG_NO_SANDBOX").is_some();
    let mut i = 0;
    let next = |i: &mut usize| -> Result<String, String> {
        *i += 1;
        args.get(*i)
            .cloned()
            .ok_or_else(|| format!("{} needs a value", args[*i - 1]))
    };
    // For programs made to drive Chrome (5.4): see `coggg_shell::cdp`.
    if args.first().is_some_and(|a| a == "cdp") {
        return coggg_shell::cdp::serve(&args[1..]);
    }
    if args
        .iter()
        .any(|a| a.starts_with("--remote-debugging-port="))
    {
        return coggg_shell::cdp::serve(&args);
    }
    // For AI agents (5.4): see `coggg_shell::mcp`.
    if args.first().is_some_and(|a| a == "mcp") {
        return coggg_shell::mcp::serve(&args[1..]);
    }
    if args.first().is_some_and(|a| a == "scrape") {
        return coggg_shell::scrape::run(&args[1..]);
    }
    if args.first().is_some_and(|a| a == "--web-tests") {
        coggg_browser::net::use_test_names();
        coggg_shell::webtests::run();
        return Ok(());
    }
    match args.first().map(String::as_str) {
        Some("--update-key") => {
            return coggg_shell::update::make_key(args.get(1).ok_or("--update-key needs a file")?)
        }
        Some("--sign-update") => return coggg_shell::update::sign(&args[1..]),
        _ => {}
    }
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(());
            }
            "-V" | "--version" => {
                println!("coggg {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--screenshot" => screenshot = Some(next(&mut i)?),
            "--print-to-pdf" => print_to = Some(next(&mut i)?),
            "--paper" => paper_name = Some(next(&mut i)?),
            "--print-backgrounds" => print_backgrounds = true,
            "--print-scale" => {
                print_scale = Some(
                    next(&mut i)?
                        .trim_end_matches('%')
                        .parse::<f32>()
                        .map_err(|_| "--print-scale wants a percentage")?
                        / 100.0,
                )
            }
            "--print-margins" => {
                print_margins = Some(
                    next(&mut i)?
                        .trim_end_matches("mm")
                        .parse::<f32>()
                        .map_err(|_| "--print-margins wants millimetres")?,
                )
            }
            "--pages" => {
                let v = next(&mut i)?;
                let (a, b) = v.split_once('-').unwrap_or((&v, &v));
                print_pages = Some((
                    a.trim().parse().map_err(|_| "--pages wants N or N-M")?,
                    b.trim().parse().map_err(|_| "--pages wants N or N-M")?,
                ));
            }
            "--profile" => profile_dir = Some(next(&mut i)?.into()),
            "--private" => private = true,
            "--download-dir" => download_dir = Some(next(&mut i)?.into()),
            "--extension" => extensions.push(next(&mut i)?),
            "--extension-button" => actions.push(Action::ExtensionButton(
                next(&mut i)?
                    .parse()
                    .map_err(|_| "--extension-button wants a number, from 0")?,
            )),
            "--no-js" => no_js = true,
            "--one-process" => one_process = true,
            "--no-sandbox" => no_sandbox = true,
            // Before any page is loaded, so before any engine looks.
            "--no-jit" => std::env::set_var("COGGG_JS_NO_JIT", "1"),
            "--no-gpu" => std::env::set_var("COGGG_NO_GPU", "1"),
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
            "--click-on" => actions.push(Action::ClickOn(next(&mut i)?, false)),
            "--double-click-on" => actions.push(Action::ClickOn(next(&mut i)?, true)),
            "--hover-on" => actions.push(Action::HoverOn(next(&mut i)?)),
            "--reload" => actions.push(Action::Reload),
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
            "--right-click" => {
                let (x, y) = parse_xy(&next(&mut i)?)?;
                actions.push(Action::RightClick(x, y));
            }
            "--menu" => actions.push(Action::Menu),
            "--type-address" => actions.push(Action::TypeAddress(next(&mut i)?)),
            "--zoom" => actions.push(Action::Zoom(
                next(&mut i)?
                    .trim_end_matches('%')
                    .parse()
                    .map_err(|_| "--zoom wants a percentage")?,
            )),
            "--type" => actions.push(Action::Type(next(&mut i)?)),
            "--key" => actions.push(Action::Key(next(&mut i)?)),
            "--find-next" => actions.push(Action::FindStep(true)),
            "--find-prev" => actions.push(Action::FindStep(false)),
            a if a.starts_with("--") => return Err(format!("unknown option {a}\n\n{HELP}")),
            a => address = Some(a.to_string()),
        }
        i += 1;
    }
    // A file named on the command line, then an address, then words.
    let named = match &address {
        Some(a) => Some(match std::fs::canonicalize(a) {
            Ok(p) if !a.contains("://") => {
                Url::from_file_path(p).map_err(|()| format!("can't open {a}"))?
            }
            _ => match parse_address(a) {
                Ok(u) => u,
                Err(e) if a.contains("://") => return Err(e.to_string()),
                Err(_) => coggg_browser::settings::Settings::default()
                    .resolve_input(a)
                    .map_err(|e| e.to_string())?,
            },
        }),
        None => None,
    };
    let start = named
        .clone()
        .unwrap_or_else(|| Url::parse(DEMO_URL).expect("demo url"));

    // The network has a process of its own (5.0).
    if !one_process {
        let exe = coggg_shell::room::host::Rooms::default_exe();
        coggg_shell::network::use_it(exe, no_sandbox);
    }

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
            coggg_browser::load_fonts_sync(&fetcher, &mut page);
        }
        if dump {
            print!("{}", page.styled.doc.dump());
        }
        if let Some(id) = explain {
            let fonts = coggg_engine::FontSet::new();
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

    if screenshot.is_some() || print_to.is_some() {
        let fetcher = headless_fetcher();
        for dir in &extensions {
            fetcher.extensions().add(dir)?;
        }
        let mut app = BrowserApp::with_fetcher(fetcher.clone());
        if no_js {
            app.force_no_javascript();
        }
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
                Action::Inspect => app.press(coggg_shell::app::Button::Inspect),
                Action::Click(x, y) => headless::click(&mut app, &fetcher, x, y),
                Action::ClickOn(selector, twice) => {
                    let (x, y) = app.point_of(&selector).ok_or(no_match(&selector))?;
                    headless::click(&mut app, &fetcher, x, y);
                    if twice {
                        headless::click(&mut app, &fetcher, x, y);
                    }
                }
                Action::Hover(x, y) => app.mouse_move(x, y),
                Action::HoverOn(selector) => {
                    let (x, y) = app.point_of(&selector).ok_or(no_match(&selector))?;
                    app.mouse_move(x, y);
                }
                Action::Scroll(px) => app.scroll_by(px),
                Action::Back => app.press(coggg_shell::app::Button::Back),
                Action::Forward => app.press(coggg_shell::app::Button::Forward),
                Action::Reload => app.press(coggg_shell::app::Button::Reload),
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
                Action::RightClick(x, y) => app.context_menu(x, y),
                Action::Menu => app.toggle_main_menu(),
                Action::Zoom(p) => app.set_zoom_percent(p),
                Action::TypeAddress(t) => {
                    app.focus_address();
                    app.address.set_text("");
                    app.key(Key::Char(t), Mods::default());
                }
                Action::Type(t) => headless::type_text(&mut app, &fetcher, &t),
                Action::Key(k) => headless::press_key(&mut app, &fetcher, &k)?,
                Action::Eval(code) => println!("eval: {}", app.eval_script(&code)),
                Action::ExtensionButton(n) => {
                    app.press(coggg_shell::app::Button::Extension(n));
                }
                Action::Wait(ms) => headless::wait(&mut app, &fetcher, ms),
            }
            headless::settle(&mut app, &fetcher);
        }
        if let Some(to) = &print_to {
            let mut paper = app.page_paper();
            if let Some(name) = &paper_name {
                let (name, turned) = match name.strip_suffix("-landscape") {
                    Some(n) => (n, true),
                    None => (name.as_str(), false),
                };
                let sized = coggg_shell::print::Paper::sized(name, turned);
                (paper.width, paper.height) = (sized.width, sized.height);
            }
            if let Some(mm) = print_margins {
                paper.margins = [mm * coggg_shell::print::PX_PER_MM; 4];
            }
            paper.scale = print_scale.unwrap_or(1.0).clamp(0.1, 10.0);
            paper.backgrounds = print_backgrounds;
            paper.range = print_pages;
            let pdf = app.print_pdf(&paper).ok_or("there is no page to print")?;
            std::fs::write(to, &pdf).map_err(|e| format!("writing {to}: {e}"))?;
            headless::settle(&mut app, &fetcher);
        }
        if let Some(out) = &screenshot {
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
                .save_png(out)
                .map_err(|e| format!("writing {out}: {e}"))?;
        }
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
    // The first start after the browser was renamed: Cognet's profile
    // becomes CoGgg's.
    let moved = (!private && profile_dir.is_none())
        .then(profile::move_old_profile)
        .flatten();
    if let Some(m) = &moved {
        eprintln!("{m}");
    }
    // A new version that waits takes this one's place before any window opens
    // (5.0), and is started with the same words.
    if let Some(exe) = coggg_shell::update::at_start(private) {
        let again = std::process::Command::new(exe)
            .args(std::env::args_os().skip(1))
            .spawn();
        if again.is_ok() {
            return Ok(());
        }
    }
    let fetcher = if private {
        Fetcher::new()
    } else {
        match profile_dir.or_else(profile::default_dir) {
            Some(d) => Fetcher::with_profile(&d),
            None => Fetcher::new(),
        }
    };
    for dir in &extensions {
        fetcher.extensions().add(dir)?;
    }
    // A bug in the engine stops one page, not the browser (see
    // coggg_browser::crash). Reports go to the profile, never in private
    // mode.
    coggg_browser::crash::install_hook();
    if let Some(d) = fetcher.profile().dir() {
        coggg_browser::crash::set_report_dir(d);
    }
    fetcher.set_download_dir(download_dir.or_else(coggg_browser::downloads::default_dir));
    coggg_shell::update::keep_looking(&fetcher);
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    if let Some(m) = &moved {
        app.set_status(m);
    }
    if no_js {
        app.force_no_javascript();
    }
    app.set_private(private);
    // Pages run in rooms of their own, one process per site (3.4).
    if !one_process {
        let proxy = Mutex::new(event_loop.create_proxy());
        let wake = move || {
            let p = proxy.lock().unwrap_or_else(|e| e.into_inner());
            let _ = p.send_event(UserEvent::Rooms);
        };
        let mut rooms = coggg_shell::room::host::Rooms::new(
            coggg_shell::room::host::Rooms::default_exe(),
            fetcher.clone(),
            Arc::new(wake),
        );
        rooms.sandbox = !no_sandbox;
        rooms
            .javascript
            .set(!no_js && fetcher.settings().javascript);
        app.rooms = Some(Rc::new(rooms));
        app.note_processes();
    } else {
        coggg_shell::media::line::be_heard();
    }
    // The window uses the system clipboard, opened on the first Copy, Cut
    // or Paste.
    app.set_clipboard(Box::new(SystemClipboard::default()));
    // What to open: the address given, else what Settings says.
    let session = fetcher.load_session();
    let size = session
        .as_deref()
        .and_then(BrowserApp::session_size)
        .unwrap_or((1280.0, 820.0));
    app.set_last_session(session);
    let settings = fetcher.settings();
    use coggg_browser::settings::Startup;
    let restore = named.is_none() && settings.startup == Startup::Restore;
    let home = Url::parse(&settings.home)
        .ok()
        .filter(|_| settings.startup == Startup::Home);
    let start = named
        .or(home)
        .unwrap_or_else(|| Url::parse(coggg_shell::app::NEW_TAB_URL).expect("new tab url"));
    let mut shell = Shell {
        app,
        size,
        restore: restore && !private,
        session: String::new(),
        fullscreen: false,
        frame_log: std::env::var_os("COGGG_FRAME_TIMES")
            .and_then(|p| std::fs::File::create(p).ok())
            .map(std::io::LineWriter::new),
        dropped: Vec::new(),
        page_fullscreen: false,
        fetcher,
        proxy: event_loop.create_proxy(),
        win: None,
        mods: Mods::default(),
        start: Some(start),
        title: String::new(),
        live: Arc::new(Mutex::new(Vec::new())),
        access: None,
        redraw_at: None,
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
    eprintln!("timing for {}", coggg_browser::redact(&page.url));
    if let Some(e) = &page.error {
        eprintln!("result: error page ({})", e.title());
    }
    eprint!("{}", page.timing.report());
    let t = std::time::Instant::now();
    let fonts = coggg_engine::FontSet::new();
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
                     The headless tools (--screenshot, --print-to-pdf, --dump-tree) work without them."
                ))
            } else {
                Err(format!("could not open a window: {msg}"))
            }
        }
    }
}

/// Stack of the threads that build pages.
const PAGE_STACK: usize = 8 * 1024 * 1024;

enum UserEvent {
    Loaded(u64, Box<Page>),
    /// What there is so far of a page that is still arriving.
    Early(u64, Box<Page>),
    Script(
        Box<coggg_shell::app::ScriptJob>,
        coggg_shell::app::ScriptFile,
    ),
    /// Parts of an answer to a page script's request have arrived.
    ScriptFetch(
        Arc<coggg_shell::app::ScriptFetchJob>,
        Arc<Mutex<Vec<coggg_shell::mail::Waiting>>>,
    ),
    Image(u64, Url, coggg_engine::image::ImageStatus),
    /// Something that runs beside a page has left word for it.
    Mail,
    /// A room has news (3.4).
    Rooms,
    Font(
        Box<coggg_shell::app::FontJob>,
        Result<Arc<coggg_engine::webfont::FontData>, String>,
    ),
    /// The system's screen reader asks or acts (3.8).
    Access(accesskit_winit::Event),
}

impl From<accesskit_winit::Event> for UserEvent {
    fn from(e: accesskit_winit::Event) -> UserEvent {
        UserEvent::Access(e)
    }
}

/// How the window's picture gets onto the screen (3.7).
enum Show {
    /// With the graphics card.
    Gpu(Box<coggg_shell::gpu::Gpu>),
    /// With the processor.
    Cpu {
        _context: softbuffer::Context<Rc<Window>>,
        surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    },
}

/// The system's dialog for choosing files to upload (3.8), over the window.
/// `COGGG_PICK_FILES` (paths, as in `PATH`) answers in its place, for tests.
fn pick_files(
    window: Option<&Window>,
    wanted: &coggg_shell::app::uploads::Wanted,
) -> Vec<(std::path::PathBuf, String)> {
    use coggg_shell::app::uploads::folder_files;
    let plain = |p: std::path::PathBuf| (p, String::new());
    if let Some(list) = std::env::var_os("COGGG_PICK_FILES") {
        let paths: Vec<_> = std::env::split_paths(&list).collect();
        return match wanted.folder {
            true => paths.iter().flat_map(|p| folder_files(p)).collect(),
            false => paths.into_iter().map(plain).collect(),
        };
    }
    let mut d = rfd::FileDialog::new();
    if let Some(w) = window {
        d = d.set_parent(w);
    }
    if !wanted.endings.is_empty() {
        d = d
            .add_filter("Files the page takes", &wanted.endings)
            .add_filter("All files", &["*"]);
    }
    if wanted.folder {
        d.pick_folder()
            .map(|f| folder_files(&f))
            .unwrap_or_default()
    } else if wanted.multiple {
        d.pick_files()
            .unwrap_or_default()
            .into_iter()
            .map(plain)
            .collect()
    } else {
        d.pick_file().into_iter().map(plain).collect()
    }
}

/// A printed page: the system's PDF viewer gets it to print, or the user
/// saves it. Saving is what is left when nothing can print it.
fn printed(window: Option<&Window>, pdf: &[u8], name: &str, save: bool) -> String {
    if !save {
        let dir = std::env::temp_dir().join("coggg-printing");
        let path = dir.join(name);
        let shown = std::fs::create_dir_all(&dir).is_ok()
            && std::fs::write(&path, pdf).is_ok()
            && open_with_system(&path);
        if shown {
            return format!("{name} is open in the system's viewer, to print");
        }
    }
    let to = match std::env::var_os("COGGG_SAVE_PDF") {
        Some(p) => Some(std::path::PathBuf::from(p)),
        None => {
            let mut d = rfd::FileDialog::new()
                .set_file_name(name)
                .add_filter("PDF", &["pdf"]);
            if let Some(w) = window {
                d = d.set_parent(w);
            }
            d.save_file()
        }
    };
    match to {
        Some(p) => match std::fs::write(&p, pdf) {
            Ok(()) => format!("Saved {}", p.display()),
            Err(e) => format!("Could not save {}: {e}", p.display()),
        },
        None => "Not printed".into(),
    }
}

/// Open a file with the program the system has for it.
fn open_with_system(path: &std::path::Path) -> bool {
    let mut c = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else {
        std::process::Command::new("xdg-open")
    };
    c.arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Show with the processor.
fn by_processor(window: &Rc<Window>) -> Result<Show, String> {
    let c = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
    let s = softbuffer::Surface::new(&c, window.clone()).map_err(|e| e.to_string())?;
    Ok(Show::Cpu {
        _context: c,
        surface: s,
    })
}

struct Win {
    // Before the window: the card's surface points to it.
    show: Show,
    window: Rc<Window>,
    canvas: Canvas,
}

struct Shell {
    app: BrowserApp,
    /// The window's size when it opens, in logical pixels.
    size: (f64, f64),
    /// Bring back the last session's tabs at start.
    restore: bool,
    /// The session as last written to disk.
    session: String,
    fullscreen: bool,
    /// Where to write how long each picture of the window took
    /// (`COGGG_FRAME_TIMES`), for measuring.
    frame_log: Option<std::io::LineWriter<std::fs::File>>,
    /// Files dropped on the window, not yet taken.
    dropped: Vec<std::path::PathBuf>,
    /// The window fills the screen because an element of a page does.
    page_fullscreen: bool,
    fetcher: Fetcher,
    proxy: EventLoopProxy<UserEvent>,
    win: Option<Win>,
    mods: Mods,
    start: Option<Url>,
    title: String,
    /// Generations of the pages shown in the tabs, shared with image
    /// workers so they can abandon pages that are gone.
    live: Arc<Mutex<Vec<u64>>>,
    /// What tells the system's screen reader what the window shows.
    access: Option<accesskit_winit::Adapter>,
    /// The last picture couldn't be shown: when to try again.
    redraw_at: Option<std::time::Instant>,
}

/// How long the graphics card gets to be ready again.
const REDRAW_AFTER: std::time::Duration = std::time::Duration::from_millis(50);

impl Shell {
    /// Tell the screen reader what changed, if it asks.
    fn tell_screen_reader(&mut self) {
        if let Some(a) = self.access.as_mut() {
            if let Some(update) = self.app.access_update() {
                a.update_if_active(|| update);
            }
        }
    }

    /// Start background fetches for anything the app asked to load.
    fn pump(&mut self) {
        if let Ok(mut l) = self.live.lock() {
            *l = self.app.live_generations();
        }
        while let Some(job) = self.app.take_fetch_job() {
            let fetcher = self.fetcher.clone();
            let proxy = self.proxy.clone();
            // Parsing and styling recurse into nested elements: give them
            // the same room the main thread has.
            let _ = std::thread::Builder::new()
                .name("page".into())
                .stack_size(PAGE_STACK)
                .spawn(move || {
                    let (early, n) = (proxy.clone(), job.generation);
                    let opts = job.options_with(move |page| {
                        let _ = early.send_event(UserEvent::Early(n, Box::new(page)));
                    });
                    let page = load_page_for(&fetcher, &job.url, &opts);
                    let _ = proxy.send_event(UserEvent::Loaded(job.generation, Box::new(page)));
                });
        }
        // Fonts, a few at a time; the page shows other letters until then.
        while let Some(job) = self.app.take_font_job() {
            let fetcher = self.fetcher.clone();
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                let font = job.load(&fetcher);
                let _ = proxy.send_event(UserEvent::Font(Box::new(job), font));
            });
        }
        // Network requests from page scripts, each on its own thread.
        while let Some(job) = self.app.take_script_fetch() {
            let fetcher = self.fetcher.on_behalf(&job.behalf);
            let proxy = self.proxy.clone();
            let live = self.live.clone();
            std::thread::spawn(move || {
                let job = Arc::new(job);
                let parts: Arc<Mutex<Vec<_>>> = Arc::default();
                fetcher.script_stream(&job.page_url, &job.request, &mut |part| {
                    let (part, more) = coggg_shell::mail::Waiting::new(part);
                    // What the window hasn't taken yet waits together.
                    let first = {
                        let mut parts = parts.lock().unwrap_or_else(|e| e.into_inner());
                        parts.push(part);
                        parts.len() == 1
                    };
                    let live = live.lock().unwrap_or_else(|e| e.into_inner());
                    let wanted = live.contains(&job.generation)
                        && !job.stop.load(std::sync::atomic::Ordering::Relaxed);
                    wanted
                        && (!first
                            || proxy
                                .send_event(UserEvent::ScriptFetch(job.clone(), parts.clone()))
                                .is_ok())
                        && more
                });
            });
        }
        // Scripts the page inserted are fetched on their own threads.
        while let Some(job) = self.app.take_script_job() {
            let fetcher = self.fetcher.clone();
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                let text = BrowserApp::fetch_script_job(&fetcher, &job);
                let _ = proxy.send_event(UserEvent::Script(Box::new(job), text));
            });
        }
        // Images are fetched and decoded on worker threads, several at a
        // time, and each result is sent back as it finishes.
        while let Some(batch) = self.app.take_image_batch() {
            let fetcher = self.fetcher.on_behalf(&batch.behalf);
            let proxy = self.proxy.clone();
            let live = self.live.clone();
            let generation = batch.generation;
            std::thread::spawn(move || {
                let mut loader = ImageLoader::new(fetcher, ImageLimits::default())
                    .for_page(&batch.page_url, batch.reload)
                    .with_policies(&batch.jobs);
                let urls: Vec<Url> = batch.jobs.into_iter().map(|j| j.url).collect();
                // The tab navigated away, closed or pressed Stop: abandon
                // the rest instead of downloading images nobody will see.
                let wanted = || {
                    live.lock()
                        .map(|l| l.contains(&generation))
                        .unwrap_or(false)
                };
                loader.load_all(&urls, &wanted, &mut |url, status| {
                    let _ = proxy.send_event(UserEvent::Image(generation, url.clone(), status));
                });
            });
        }
    }

    fn after_input(&mut self) {
        self.app.sync_extensions();
        self.pump();
        while let Some(c) = self.app.take_host_command() {
            self.host_command(c);
        }
        // Keep the open tabs on disk, so a crash or a power cut loses
        // nothing. The window's size alone waits for the exit.
        let session = self.app.session_text();
        let tabs = |s: &str| s.split_once('\n').map(|x| x.1.to_string());
        if tabs(&session) != tabs(&self.session) {
            self.fetcher.save_session(&session);
            self.session = session;
        }
        let typing = self.app.text_area();
        if let Some(w) = &self.win {
            // Input methods place their candidates next to the text.
            if let Some(r) = typing {
                w.window.set_ime_cursor_area(
                    winit::dpi::LogicalPosition::new(r.x, r.y),
                    winit::dpi::LogicalSize::new(r.width.max(1.0), r.height.max(1.0)),
                );
            }
            let kind = self.app.cursor();
            // `cursor: none` hides it; the rest are the system's own.
            w.window.set_cursor_visible(kind.name() != "none");
            let icon = kind.name().parse().unwrap_or(CursorIcon::Default);
            w.window.set_cursor(icon);
            w.window.request_redraw();
        }
    }

    fn host_command(&mut self, c: HostCommand) {
        match c {
            HostCommand::NewPrivateWindow => {
                // A separate process shares nothing with this one.
                let started = std::env::current_exe()
                    .and_then(|exe| std::process::Command::new(exe).arg("--private").spawn());
                if let Err(e) = started {
                    self.app.status_message = Some(format!("Could not open a private window: {e}"));
                }
            }
            HostCommand::ToggleFullscreen => {
                self.page_fullscreen = false;
                self.set_fullscreen(!self.fullscreen);
            }
            HostCommand::PageFullscreen(on) => {
                // The window goes back only if it was the page that made it
                // fill the screen.
                if on && !self.fullscreen {
                    self.page_fullscreen = true;
                    self.set_fullscreen(true);
                } else if !on && std::mem::take(&mut self.page_fullscreen) {
                    self.set_fullscreen(false);
                }
            }
            HostCommand::Printed(pdf, name, save) => {
                let window = self.win.as_ref().map(|w| w.window.clone());
                self.app.status_message = Some(printed(window.as_deref(), &pdf, &name, save));
            }
            HostCommand::PickFiles(wanted) => {
                let window = self.win.as_ref().map(|w| w.window.clone());
                let chosen = pick_files(window.as_deref(), &wanted);
                self.app.files_chosen(chosen);
                self.after_input();
            }
        }
    }

    fn set_fullscreen(&mut self, on: bool) {
        self.fullscreen = on;
        if let Some(w) = &self.win {
            w.window
                .set_fullscreen(on.then_some(winit::window::Fullscreen::Borderless(None)));
        }
    }

    fn scale(&self) -> f32 {
        self.win
            .as_ref()
            .map(|w| w.window.scale_factor() as f32)
            .unwrap_or(1.0)
    }
}

/// Where a key is, as pages name it.
fn place(k: &winit::keyboard::PhysicalKey) -> String {
    let winit::keyboard::PhysicalKey::Code(code) = k else {
        return String::new();
    };
    match format!("{code:?}").as_str() {
        "SuperLeft" => "MetaLeft".into(),
        "SuperRight" => "MetaRight".into(),
        name => name.into(),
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
            NamedKey::F6 => Key::F6,
            NamedKey::F11 => Key::F11,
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
            .with_title("CoGgg")
            .with_window_icon(window_icon())
            .with_inner_size(winit::dpi::LogicalSize::new(self.size.0, self.size.1))
            .with_min_inner_size(winit::dpi::LogicalSize::new(480.0, 320.0))
            // Shown once the screen reader's part is in place.
            .with_visible(false);
        // The name the desktop file uses, so the window gets its icon.
        #[cfg(target_os = "linux")]
        let attrs = {
            use winit::platform::{wayland, x11};
            let attrs = wayland::WindowAttributesExtWayland::with_name(attrs, "coggg", "coggg");
            x11::WindowAttributesExtX11::with_name(attrs, "coggg", "coggg")
        };
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Rc::new(w),
            Err(e) => {
                fatal(&format!("could not create a window: {e}"));
                event_loop.exit();
                return;
            }
        };
        self.access = Some(accesskit_winit::Adapter::with_event_loop_proxy(
            event_loop,
            &window,
            self.proxy.clone(),
        ));
        window.set_visible(true);
        window.set_ime_allowed(true);
        let card = if std::env::var_os("COGGG_NO_GPU").is_some() {
            Err("not asked for (--no-gpu)".to_string())
        } else {
            coggg_shell::gpu::Gpu::new(event_loop, &window)
        };
        let show = match card {
            Ok(g) => {
                self.fetcher
                    .set_drawing(&format!("the graphics card: {}", g.name));
                Ok(Show::Gpu(Box::new(g)))
            }
            Err(why) => {
                self.fetcher
                    .set_drawing(&format!("the processor (no graphics card: {why})"));
                by_processor(&window)
            }
        };
        let show = match show {
            Ok(v) => v,
            Err(e) => {
                fatal(&format!("could not draw in the window: {e}"));
                event_loop.exit();
                return;
            }
        };
        let size = window.inner_size();
        let scale = window.scale_factor() as f32;
        self.app
            .set_size(size.width as f32 / scale, size.height as f32 / scale);
        self.win = Some(Win {
            window,
            show,
            canvas: Canvas::new(size.width, size.height, scale),
        });
        if let Some(start) = self.start.take() {
            let blank = start.as_str() == coggg_shell::app::NEW_TAB_URL;
            self.app.navigate_to(start);
            if self.restore {
                self.app.restore_last_session();
            } else if blank {
                self.app.focus_address();
            }
        }
        self.app.enable_animations();
        let proxy = Mutex::new(self.proxy.clone());
        self.app.mail().set_wake(Box::new(move || {
            let proxy = proxy.lock().unwrap_or_else(|e| e.into_inner());
            let _ = proxy.send_event(UserEvent::Mail);
        }));
        self.after_input();
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let dropped = std::mem::take(&mut self.dropped);
        if let Some(first) = dropped.first().cloned() {
            // On a file input they are its files (3.8); elsewhere the first
            // one is opened.
            if !self.app.files_dropped(dropped) {
                if let Ok(u) = Url::from_file_path(first) {
                    self.app.navigate_to(u);
                }
            }
            self.after_input();
        }
        // Animated images on screen, or a page timer: wake when the next
        // one is due.
        let wake = match (self.app.next_frame_in(), self.app.next_script_timer_in()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let wake = wake.map(|d| std::time::Instant::now() + d);
        match wake.into_iter().chain(self.redraw_at).min() {
            Some(t) => {
                event_loop.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(t));
            }
            None => event_loop.set_control_flow(winit::event_loop::ControlFlow::Wait),
        }
    }

    fn new_events(&mut self, _event_loop: &ActiveEventLoop, cause: winit::event::StartCause) {
        if let winit::event::StartCause::ResumeTimeReached { .. } = cause {
            // A page timer, or the next picture of an animation. What a
            // timer asks for (a page, a file, a request) starts now, not at
            // the next mouse move.
            self.guarded("running the page's timers", |shell| {
                shell.app.run_page_scripts();
                if shell.app.has_work() {
                    shell.after_input();
                } else if let Some(w) = &shell.win {
                    w.window.request_redraw();
                }
            });
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(r) = &self.app.rooms {
            r.end_all();
        }
        let session = self.app.session_text();
        self.fetcher.save_session(&session);
        self.fetcher.storage().save();
        // An unfinished download is removed rather than left half written.
        let active = self.fetcher.active_downloads();
        for d in &active {
            d.cancel();
        }
        if !active.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        self.guarded("handling a finished download", |shell| {
            shell.on_user_event(event)
        });
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if let (Some(a), Some(w)) = (self.access.as_mut(), self.win.as_ref()) {
            a.process_event(&w.window, &event);
        }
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

/// The icon for the title bar and task bar (Windows and X11; a Mac and
/// Wayland take it from the installed app).
fn window_icon() -> Option<winit::window::Icon> {
    let png = include_bytes!("../../../assets/icon/coggg-64.png");
    let img = coggg_browser::images::decode(png, &ImageLimits::default()).ok()?;
    winit::window::Icon::from_rgba(img.pixels, img.width, img.height).ok()
}

impl Shell {
    /// Run an event handler; a bug in the engine on the current page
    /// replaces that page with CoGgg's crash page and keeps the window open.
    fn guarded(&mut self, stage: &str, f: impl FnOnce(&mut Shell)) {
        let url = self.app.current_url();
        let r = coggg_browser::crash::guard(stage, url.as_ref(), || f(self));
        if let Err(c) = r {
            self.app.page_crashed(&c);
            self.after_input();
        }
    }

    fn on_user_event(&mut self, event: UserEvent) {
        match event {
            UserEvent::Access(e) => {
                use accesskit_winit::WindowEvent as A;
                match e.window_event {
                    A::InitialTreeRequested => self.app.set_accessibility(true),
                    A::AccessibilityDeactivated => self.app.set_accessibility(false),
                    A::ActionRequested(req) => {
                        self.app.access_action(req);
                        self.after_input();
                    }
                }
                self.tell_screen_reader();
            }
            UserEvent::Loaded(generation, page) => {
                self.app.finish_load(generation, *page);
                self.after_input();
            }
            UserEvent::Early(generation, page) => {
                self.app.show_early(generation, *page);
                self.after_input();
            }
            UserEvent::Mail => {
                self.app.read_mail();
                self.after_input();
            }
            UserEvent::Rooms => {
                if self.app.room_news() {
                    self.after_input();
                }
            }
            UserEvent::Image(generation, url, status) => {
                self.app.finish_image(generation, &url, status);
                self.after_input();
            }
            UserEvent::Font(job, font) => {
                self.app.finish_font(&job, font);
                self.after_input();
            }
            UserEvent::Script(job, text) => {
                self.app.finish_script(&job, text);
                self.after_input();
            }
            UserEvent::ScriptFetch(job, parts) => {
                let parts = std::mem::take(&mut *parts.lock().unwrap_or_else(|e| e.into_inner()));
                let parts = parts.into_iter().map(|p| p.take()).collect();
                self.app.script_fetch_parts(&job, parts);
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
            WindowEvent::ScaleFactorChanged { .. } | WindowEvent::Occluded(false) => {
                self.after_input()
            }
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
            // While a button is held the mouse may leave the window: keep
            // dragging.
            WindowEvent::CursorLeft { .. } if self.app.is_dragging() => {}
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
                    MouseButton::Right => {
                        let (x, y) = self.last_mouse();
                        self.app.context_menu(x, y);
                    }
                    // Ctrl+click is a right click on a Mac.
                    MouseButton::Left if cfg!(target_os = "macos") && self.mods.ctrl => {
                        let (x, y) = self.last_mouse();
                        self.app.context_menu(x, y);
                    }
                    MouseButton::Left => {
                        let (x, y) = self.last_mouse();
                        self.app.mouse_down(x, y);
                        if self.app.quit_requested {
                            return true;
                        }
                    }
                    MouseButton::Middle => {
                        let (x, y) = self.last_mouse();
                        self.app.middle_click(x, y);
                    }
                    MouseButton::Back => self.app.press(coggg_shell::app::Button::Back),
                    MouseButton::Forward => self.app.press(coggg_shell::app::Button::Forward),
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
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (-x * 48.0, -y * 48.0),
                    MouseScrollDelta::PixelDelta(p) => {
                        (-(p.x as f32) / scale, -(p.y as f32) / scale)
                    }
                };
                self.app.wheel_both(dx, dy);
                self.after_input();
            }
            WindowEvent::Focused(on) => {
                self.app.window_focus(on);
                self.after_input();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                self.app.keys_released = true;
                self.app.key_place = (place(&event.physical_key), event.repeat);
                if event.state == ElementState::Released {
                    self.app.key_up(map_key(&event.logical_key), self.mods);
                    self.after_input();
                    return false;
                }
                if event.state == ElementState::Pressed {
                    if std::env::var_os("COGGG_DEBUG_KEYS").is_some() {
                        eprintln!("key {:?} mods {:?}", event.logical_key, self.mods);
                    }
                    // AltGr is reported as Ctrl+Alt on Windows: a key that
                    // types something with it is text, not a shortcut.
                    let types = event
                        .text
                        .as_ref()
                        .is_some_and(|t| t.chars().all(|c| !c.is_control()));
                    let mods = if self.mods.ctrl && self.mods.alt && types {
                        Mods {
                            ctrl: false,
                            alt: false,
                            ..self.mods
                        }
                    } else {
                        self.mods
                    };
                    self.app.key(map_key(&event.logical_key), mods);
                    if self.app.quit_requested {
                        return true;
                    }
                    self.after_input();
                }
            }
            WindowEvent::Ime(winit::event::Ime::Commit(text)) => {
                self.app.text_input(&text);
                self.after_input();
            }
            WindowEvent::Ime(winit::event::Ime::Preedit(text, _)) => {
                self.app.set_preedit(Some(text));
                self.after_input();
            }
            WindowEvent::Ime(_) => {
                self.app.set_preedit(None);
                self.after_input();
            }
            WindowEvent::DroppedFile(path) => {
                // Several files come one by one: they are taken together
                // once all are there.
                self.dropped.push(path);
                if let Some(w) = &self.win {
                    w.window.request_redraw();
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
                let began = std::time::Instant::now();
                let scale = w.window.scale_factor() as f32;
                w.canvas.resize(size.width, size.height, scale);
                self.app.gpu_page = matches!(w.show, Show::Gpu(_));
                self.app.draw(&mut w.canvas);
                let mut lost = false;
                match &mut w.show {
                    Show::Gpu(g) => {
                        let page = self.app.page_layer();
                        let data = w.canvas.pixmap.data();
                        use coggg_shell::gpu::Shown;
                        self.redraw_at = None;
                        match g.show((size.width, size.height, data), page) {
                            Shown::Yes => {}
                            Shown::Again => {
                                lost = g.broken();
                                w.window.request_redraw();
                            }
                            Shown::Later => self.redraw_at = Some(began + REDRAW_AFTER),
                            // `Occluded` says when it can be seen again.
                            Shown::Covered => {}
                        }
                    }
                    Show::Cpu { surface, .. } => {
                        if surface.resize(pw, ph).is_err() {
                            return false;
                        }
                        if let Ok(mut buffer) = surface.buffer_mut() {
                            w.canvas.copy_to_xrgb(&mut buffer);
                            let _ = buffer.present();
                        }
                    }
                }
                if lost {
                    // The card is gone: go on with the processor.
                    if let Ok(cpu) = by_processor(&w.window) {
                        w.show = cpu;
                        self.fetcher
                            .set_drawing("the processor (the graphics card was lost)");
                    }
                }
                if let Some(log) = self.frame_log.as_mut() {
                    use std::io::Write;
                    let _ = writeln!(log, "{}", began.elapsed().as_micros());
                }
                let title = self.app.window_title();
                if title != self.title {
                    w.window.set_title(&title);
                    self.title = title;
                }
                self.tell_screen_reader();
                // Scripts that ran for this picture may have asked for more.
                if self.app.has_work() {
                    self.after_input();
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
