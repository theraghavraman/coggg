//! Choosing files to upload (3.8): the window's dialog, `input.files`,
//! reading them, and sending them with a form.

use coggg_browser::Fetcher;
use coggg_shell::app::uploads::Wanted;
use coggg_shell::app::{BrowserApp, HostCommand};
use coggg_shell::headless;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

const PAGE: &str = r#"<!DOCTYPE html><style>body { margin: 0 } input { position: absolute; top: 10px; left: 10px }</style>
<form method=post enctype="multipart/form-data" action="/sent">
<input type=file name=f multiple accept="image/*,.txt" id=f>
<input type=hidden name=t value=hello>
</form>
<script>
const seen = [];
for (const t of ["input", "change", "cancel"]) f.addEventListener(t, () => seen.push(t));
</script>"#;

/// A server for the page that keeps the body of each POST.
fn page(html: &str) -> (BrowserApp, Fetcher, Arc<Mutex<Vec<Vec<u8>>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/", l.local_addr().unwrap());
    let html = html.to_string();
    let posted = Arc::new(Mutex::new(Vec::new()));
    let keep = posted.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
                head.push(b[0]);
            }
            let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
            let len = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            let mut body = vec![0; len];
            let _ = s.read_exact(&mut body);
            let answer = if head.starts_with("post") {
                keep.lock().unwrap().push(body);
                "<p>thanks".to_string()
            } else {
                html.clone()
            };
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(800.0, 600.0);
    headless::type_address(&mut app, &fetcher, &base);
    (app, fetcher, posted)
}

fn eval(app: &mut BrowserApp, f: &Fetcher, code: &str) -> String {
    let r = app.eval_script(code);
    headless::settle(app, f);
    r
}

fn files_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("coggg-uploads-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(d.join("sub")).unwrap();
    std::fs::write(d.join("a.txt"), b"first file").unwrap();
    std::fs::write(d.join("sub").join("b.png"), [0x89, b'P', b'N', b'G']).unwrap();
    d
}

#[test]
fn a_click_asks_for_files_and_the_page_reads_and_sends_them() {
    let dir = files_dir("form");
    let (mut app, f, posted) = page(PAGE);
    let top = app.chrome_height();
    // Without a click, a script may not ask.
    std::thread::sleep(std::time::Duration::from_millis(5100));
    assert_eq!(
        eval(
            &mut app,
            &f,
            "try { f.showPicker(); 'shown' } catch (e) { e.name }"
        ),
        "NotAllowedError"
    );
    assert!(app.take_host_command().is_none());
    assert_eq!(eval(&mut app, &f, "f.files.length"), "0");
    // A click on the button asks the window for its dialog.
    headless::click(&mut app, &f, 20.0, top + 18.0);
    let asked = app.take_host_command();
    let Some(HostCommand::PickFiles(Wanted {
        multiple,
        folder,
        endings,
    })) = asked
    else {
        panic!("no dialog: {asked:?}");
    };
    assert!(multiple && !folder);
    assert!(endings.contains(&"png".to_string()) && endings.contains(&"txt".to_string()));
    app.files_chosen(vec![
        (dir.join("a.txt"), String::new()),
        (dir.join("sub/b.png"), String::new()),
    ]);
    headless::settle(&mut app, &f);
    assert_eq!(eval(&mut app, &f, "seen.join()"), "input,change");
    assert_eq!(
        eval(
            &mut app,
            &f,
            "[f.files.length, f.files[0].name, f.files[0].size, f.files[0].type, \
             f.files.item(1).type, f.files === f.files, f.files instanceof FileList].join()"
        ),
        "2,a.txt,10,text/plain,image/png,true,true"
    );
    // Reading it goes through the window.
    eval(
        &mut app,
        &f,
        "f.files[0].text().then((t) => seen.push(t)); \
         const r = new FileReader(); r.onload = () => seen.push(r.result.byteLength); \
         r.readAsArrayBuffer(f.files[1].slice(1, 3)); 0",
    );
    headless::settle(&mut app, &f);
    assert_eq!(
        eval(&mut app, &f, "seen.slice(2).sort().join()"),
        "2,first file"
    );
    // The form sends their contents.
    eval(&mut app, &f, "document.forms[0].submit(); 0");
    headless::settle(&mut app, &f);
    for _ in 0..50 {
        if !posted.lock().unwrap().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        headless::settle(&mut app, &f);
    }
    let body = String::from_utf8_lossy(&posted.lock().unwrap()[0]).into_owned();
    assert!(
        body.contains(
            "name=\"f\"; filename=\"a.txt\"\r\nContent-Type: text/plain\r\n\r\nfirst file\r\n"
        ),
        "{body}"
    );
    assert!(
        body.contains("filename=\"b.png\"\r\nContent-Type: image/png\r\n\r\n\u{fffd}PNG\r\n"),
        "{body}"
    );
    assert!(body.contains("name=\"t\"\r\n\r\nhello\r\n"), "{body}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nothing_chosen_is_a_cancel() {
    let (mut app, f, _) = page(PAGE);
    let top = app.chrome_height();
    headless::click(&mut app, &f, 20.0, top + 18.0);
    assert!(matches!(
        app.take_host_command(),
        Some(HostCommand::PickFiles(_))
    ));
    app.files_chosen(Vec::new());
    headless::settle(&mut app, &f);
    assert_eq!(
        eval(&mut app, &f, "seen.join() + f.files.length"),
        "cancel0"
    );
}

#[test]
fn a_folder_gives_all_its_files() {
    let dir = files_dir("folder");
    let files = coggg_shell::app::uploads::folder_files(&dir);
    let name = dir.file_name().unwrap().to_string_lossy().into_owned();
    let paths: Vec<_> = files.iter().map(|(_, r)| r.clone()).collect();
    assert_eq!(
        paths,
        [format!("{name}/a.txt"), format!("{name}/sub/b.png")]
    );
    let (mut app, f, _) =
        page(r#"<input type=file webkitdirectory id=f style="position:absolute;top:0;left:0">"#);
    let top = app.chrome_height();
    headless::click(&mut app, &f, 10.0, top + 8.0);
    assert!(matches!(
        app.take_host_command(),
        Some(HostCommand::PickFiles(Wanted { folder: true, .. }))
    ));
    app.files_chosen(files);
    headless::settle(&mut app, &f);
    assert_eq!(
        eval(
            &mut app,
            &f,
            "[...f.files].map((x) => x.webkitRelativePath).join()"
        ),
        format!("{name}/a.txt,{name}/sub/b.png")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn files_dropped_on_a_page_reach_its_drop_zone_or_its_file_input() {
    let dir = files_dir("drop");
    let (mut app, f, _) = page(
        r#"<!DOCTYPE html><style>body { margin: 0 } #zone { position: absolute; top: 100px; left: 0; width: 300px; height: 100px }
        #f { position: absolute; top: 10px; left: 10px }</style>
        <input type=file id=f><div id=zone></div>
        <script>
        const got = [];
        zone.addEventListener("dragover", (e) => e.preventDefault());
        zone.addEventListener("drop", (e) => {
          e.preventDefault();
          const file = e.dataTransfer.files[0];
          got.push(e.dataTransfer.types.join(), e.dataTransfer.files.length, e.dataTransfer.items[0].kind);
          file.text().then((t) => got.push(file.name, t));
        });
        </script>"#,
    );
    let top = app.chrome_height();
    // On the drop zone: the page takes them.
    app.mouse_move(50.0, top + 150.0);
    assert!(app.files_dropped(vec![dir.join("a.txt"), dir.join("sub/b.png")]));
    headless::settle(&mut app, &f);
    assert_eq!(
        eval(&mut app, &f, "got.join()"),
        "Files,2,file,a.txt,first file"
    );
    // On the file input: its files.
    app.mouse_move(20.0, top + 18.0);
    assert!(app.files_dropped(vec![dir.join("a.txt")]));
    headless::settle(&mut app, &f);
    assert_eq!(eval(&mut app, &f, "f.files[0].name"), "a.txt");
    // Where nothing takes them, the window opens the file.
    app.mouse_move(500.0, top + 400.0);
    assert!(!app.files_dropped(vec![dir.join("a.txt")]));
}
