//! Canvases, the pictures drawn on them, and following the mouse (3.2).

use coggg_browser::Fetcher;
use coggg_shell::app::{BrowserApp, Key, Mods};
use coggg_shell::headless;
use std::path::PathBuf;

struct Page {
    app: BrowserApp,
    fetcher: Fetcher,
    dir: PathBuf,
}

impl Drop for Page {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A page from a file, with other files next to it.
fn page(name: &str, html: &str, files: &[(&str, &[u8])]) -> Page {
    let dir = std::env::temp_dir().join(format!("coggg-draw-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (n, b) in files {
        std::fs::write(dir.join(n), b).unwrap();
    }
    let file = dir.join("index.html");
    let html = format!("<!DOCTYPE html><meta charset=utf-8><style>body{{margin:0}}canvas,img{{display:block}}</style>{html}");
    std::fs::write(&file, html).unwrap();
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(800.0, 700.0);
    let url = url::Url::from_file_path(&file).unwrap();
    headless::type_address(&mut app, &fetcher, url.as_str());
    Page { app, fetcher, dir }
}

impl Page {
    fn eval(&mut self, code: &str) -> String {
        let r = self.app.eval_script(code);
        headless::settle(&mut self.app, &self.fetcher);
        r
    }

    /// The colour shown at a place of the page.
    fn pixel(&mut self, x: f32, y: f32) -> [u8; 3] {
        let c = headless::frame(&mut self.app, 800, 700);
        let r = self.app.page_rect();
        let p = c.pixmap.pixel((r.x + x) as u32, (r.y + y) as u32);
        let p = p.unwrap();
        [p.red(), p.green(), p.blue()]
    }

    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        let r = self.app.page_rect();
        (r.x + x, r.y + y)
    }
}

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255, 255, 255];

fn picture(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    coggg_canvas::png(w, h, &rgba.repeat((w * h) as usize)).unwrap()
}

#[test]
fn what_a_script_draws_is_shown() {
    let mut p = page(
        "shown",
        "<canvas id=c width=100 height=100></canvas><script>
         const x = document.getElementById('c').getContext('2d');
         x.fillStyle = 'red'; x.fillRect(10, 10, 50, 50);
         setTimeout(() => { x.fillStyle = 'blue'; x.fillRect(20, 20, 10, 10); }, 9000);
         </script>",
        &[],
    );
    assert_eq!(p.pixel(12.0, 12.0), RED);
    assert_eq!(p.pixel(25.0, 25.0), RED);
    assert_eq!(p.pixel(80.0, 80.0), WHITE);
    let before = p.app.rendering().map(|r| r.layout.clone());
    headless::wait(&mut p.app, &p.fetcher, 9500.0);
    assert_eq!(p.pixel(25.0, 25.0), BLUE, "a timer drew more");
    let after = p.app.rendering().map(|r| r.layout.clone());
    let same = std::sync::Arc::ptr_eq(&before.unwrap(), &after.unwrap());
    assert!(same, "drawing doesn't lay the page out again");
}

#[test]
fn a_canvas_is_as_large_as_it_says() {
    let mut p = page(
        "size",
        "<canvas id=a></canvas><canvas id=b width=40 height=20 style='width:200px'></canvas>
         <canvas id=c width=40 height=20 style='width:80px;height:80px'></canvas>",
        &[],
    );
    p.eval("0");
    for (id, size) in [("a", "300,150"), ("b", "200,100"), ("c", "80,80")] {
        let got = p.eval(&format!("const {id}1=document.getElementById('{id}'); [{id}1.offsetWidth,{id}1.offsetHeight].join()"));
        assert_eq!(got, size, "#{id}");
    }
    // Stretched to its box.
    p.eval("const x=c.getContext('2d');x.fillStyle='red';x.fillRect(0,0,20,20)");
    let y: f32 = p.eval("c.getBoundingClientRect().top").parse().unwrap();
    assert_eq!(p.pixel(10.0, y + 70.0), RED);
    assert_eq!(p.pixel(70.0, y + 70.0), WHITE);
    // A new size makes it empty and as new.
    p.eval("c.width = 40");
    assert_eq!(p.pixel(10.0, y + 70.0), WHITE);
    assert_eq!(p.eval("x.fillStyle"), "#000000");
}

#[test]
fn pictures_arrive_before_load_and_can_be_drawn() {
    let red = picture(20, 10, [255, 0, 0, 255]);
    let blue = picture(8, 8, [0, 0, 255, 255]);
    let mut p = page(
        "pictures",
        "<img id=i src=red.png><canvas id=c width=100 height=100></canvas><p id=log></p><script>
         const said = [], say = (s) => { said.push(s); log.textContent = said.join(' '); };
         const x = c.getContext('2d');
         say('first:' + i.complete);
         document.addEventListener('DOMContentLoaded', () => say('ready:' + i.complete));
         window.onload = () => { say('load:' + i.complete + ',' + i.naturalWidth + 'x' + i.naturalHeight); x.drawImage(i, 0, 0); };
         const j = new Image(); j.onload = () => { say('blue:' + j.width); x.drawImage(j, 50, 50, 20, 20); };
         j.src = 'blue.png';
         const k = new Image(); k.onerror = () => say('none'); k.src = 'none.png';
         </script>",
        &[("red.png", &red), ("blue.png", &blue)],
    );
    let log = p.eval("log.textContent");
    assert!(log.starts_with("first:false ready:false "), "{log}");
    for part in ["load:true,20x10", "blue:8", "none"] {
        assert!(log.contains(part), "{part} in {log}");
    }
    let y: f32 = p.eval("c.getBoundingClientRect().top").parse().unwrap();
    assert_eq!(p.pixel(5.0, y + 5.0), RED);
    assert_eq!(p.pixel(60.0, y + 60.0), BLUE);
    // The same address again: here at once, and told so again.
    p.eval("const m = new Image(); m.onload = () => say('again'); m.src = 'blue.png'");
    assert!(p.eval("log.textContent").ends_with("again"));
    // A picture from another place (each file is one) can't be read back.
    let r = p.eval("try { x.getImageData(0,0,1,1); 'read' } catch (e) { e.name }");
    assert_eq!(r, "SecurityError");
}

#[test]
fn drawings_become_pictures() {
    let mut p = page(
        "bitmaps",
        "<canvas id=c width=4 height=4></canvas><img id=i><p id=log></p><script>
         const x = c.getContext('2d'); x.fillStyle = 'red'; x.fillRect(0, 0, 4, 4);
         i.src = c.toDataURL();
         i.onload = () => { log.textContent += ' img ' + i.naturalWidth; };
         c.toBlob(async (b) => { const m = await createImageBitmap(b); log.textContent += ' blob ' + b.type + ' ' + m.width; });
         createImageBitmap(c, 1, 1, 2, 2).then((m) => { log.textContent += ' part ' + m.width; });
         </script>",
        &[],
    );
    let log = p.eval("log.textContent");
    for part in ["img 4", "blob image/png 4", "part 2"] {
        assert!(log.contains(part), "{part} in {log}");
    }
    assert_eq!(p.pixel(2.0, 6.0), RED, "the <img> below the canvas");
}

#[test]
fn scripts_follow_the_mouse() {
    let mut p = page(
        "mouse",
        "<div id=a style='width:200px;height:200px;background:#eee'><div id=b style='width:100px;height:100px;background:#ccc'></div></div>
         <script>
         const l = []; const say = (e) => l.push(e.type + '@' + e.target.id + (e.type.endsWith('move') ? ':' + e.offsetX + ',' + e.offsetY + '/' + e.buttons : ''));
         for (const t of ['mousedown','mousemove','mouseup','click','mouseover','mouseout']) a.addEventListener(t, say);
         for (const t of ['mouseenter','mouseleave']) { a.addEventListener(t, (e) => l.push(t + '=a')); b.addEventListener(t, (e) => l.push(t + '=b')); }
         const take = () => l.splice(0).join(' ');
         </script>",
        &[],
    );
    let go = |p: &mut Page, x: f32, y: f32| {
        let (x, y) = p.at(x, y);
        p.app.mouse_move(x, y);
    };
    go(&mut p, 150.0, 150.0);
    assert_eq!(
        p.eval("take()"),
        "mouseover@a mouseenter=a mousemove@a:150,150/0"
    );
    go(&mut p, 50.0, 60.0);
    assert_eq!(
        p.eval("take()"),
        "mouseout@a mouseover@b mouseenter=b mousemove@b:50,60/0"
    );
    let (x, y) = p.at(50.0, 60.0);
    p.app.mouse_down(x, y);
    go(&mut p, 70.0, 80.0);
    p.app.mouse_up();
    assert_eq!(
        p.eval("take()"),
        "mousedown@b mousemove@b:70,80/1 mouseup@b click@b",
        "a drag within an element is a click too"
    );
    go(&mut p, 400.0, 400.0);
    assert_eq!(p.eval("take()"), "mouseout@b mouseleave=b mouseleave=a");
}

#[test]
fn a_captured_pointer_stays_with_its_element() {
    let mut p = page(
        "capture",
        "<div id=a style='width:100px;height:100px;background:#eee'></div><script>
         const l = [];
         a.addEventListener('pointerdown', (e) => { a.setPointerCapture(e.pointerId); l.push('down'); });
         a.addEventListener('pointermove', (e) => l.push(e.clientX + (a.hasPointerCapture(1) ? '!' : '')));
         a.addEventListener('pointerup', () => l.push('up'));
         a.addEventListener('lostpointercapture', () => l.push('lost'));
         </script>",
        &[],
    );
    let (x, y) = p.at(50.0, 50.0);
    p.app.mouse_move(x, y);
    p.app.mouse_down(x, y);
    let (x, y) = p.at(300.0, 300.0);
    p.app.mouse_move(x, y);
    p.app.mouse_up();
    p.app.mouse_move(x + 1.0, y);
    assert_eq!(p.eval("l.join(' ')"), "50 down 300! up lost");
}

#[test]
fn the_wheel_and_keys_can_be_kept_by_a_script() {
    let mut p = page(
        "wheel",
        "<div id=a style='height:3000px'></div><script>
         let n = 0, keep = false; const l = [];
         addEventListener('wheel', (e) => { n += e.deltaY; if (keep) e.preventDefault(); }, { passive: false });
         for (const t of ['keydown', 'keyup']) addEventListener(t, (e) => l.push([t, e.key, e.code, e.keyCode, e.repeat].join()));
         addEventListener('contextmenu', (e) => { l.push('menu ' + e.button); e.preventDefault(); });
         </script>",
        &[],
    );
    let (x, y) = p.at(50.0, 50.0);
    p.app.mouse_move(x, y);
    p.app.wheel(100.0);
    assert_eq!((p.eval("n"), p.app.scroll_y), ("100".into(), 100.0));
    p.eval("keep = true");
    p.app.wheel(100.0);
    assert_eq!((p.eval("n"), p.app.scroll_y), ("200".into(), 100.0));
    p.app.keys_released = true;
    p.app.key_place = ("KeyW".into(), false);
    p.app.key(Key::Char("w".into()), Mods::default());
    p.app.key_place = ("KeyW".into(), true);
    p.app.key(Key::Char("w".into()), Mods::default());
    p.app.key_up(Key::Char("w".into()), Mods::default());
    assert_eq!(
        p.eval("l.splice(0).join(' ')"),
        "keydown,w,KeyW,87,false keydown,w,KeyW,87,true keyup,w,KeyW,87,false"
    );
    p.app.context_menu(x, y);
    assert_eq!(p.eval("l.join()"), "menu 2");
    assert!(p.app.menu().is_none(), "the page's own menu instead");
}

#[test]
fn what_scripts_do_to_a_drawings_numbers_shows() {
    let mut p = page(
        "svg-numbers",
        "<svg id=s width=300 height=300 style='display:block'><defs>
           <linearGradient id=g><stop offset=0.5 stop-color='#f00'/><stop offset=0.5 stop-color='#00f'/></linearGradient></defs>
           <rect id=r width=100 height=100 fill='url(#g)'/></svg>",
        &[],
    );
    const BLUE: [u8; 3] = [0, 0, 255];
    assert_eq!((p.pixel(10.0, 10.0), p.pixel(90.0, 10.0)), (RED, BLUE));
    p.eval("t = s.createSVGTransform(); t.setRotate(90, 0.5, 0.5); g.gradientTransform.baseVal.initialize(t); 1");
    assert_eq!((p.pixel(90.0, 10.0), p.pixel(10.0, 90.0)), (RED, BLUE));
    p.eval("t = s.createSVGTransform(); t.setTranslate(100, 100); r.transform.baseVal.appendItem(t); r.width.baseVal.value = 200; 1");
    assert_eq!((p.pixel(90.0, 10.0), p.pixel(290.0, 110.0)), (WHITE, RED));
}
