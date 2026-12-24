//! Canvases in 3D (3.3).

use cognet_browser::Fetcher;
use cognet_shell::app::BrowserApp;
use cognet_shell::headless;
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

/// What every page here has: `start(canvas)` gives a context with a program
/// that paints a triangle over all of it in the colour `u`.
const COMMON: &str = r#"
function start(canvas, kind = "webgl", o = {}) {
  const gl = canvas.getContext(kind, o), p = gl.createProgram();
  for (const [t, s] of [[gl.VERTEX_SHADER, "attribute vec2 a; void main() { gl_Position = vec4(a, 0, 1); }"], [gl.FRAGMENT_SHADER, "precision mediump float; uniform vec4 u; void main() { gl_FragColor = u; }"]]) {
    const x = gl.createShader(t); gl.shaderSource(x, s); gl.compileShader(x); gl.attachShader(p, x);
  }
  gl.linkProgram(p); gl.useProgram(p);
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
  gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  gl.paint = (...c) => { gl.uniform4f(gl.getUniformLocation(p, "u"), ...c); gl.drawArrays(gl.TRIANGLES, 0, 3); };
  gl.p = p;
  return gl;
}
"#;

fn page(name: &str, html: &str, files: &[(&str, &str)]) -> Page {
    let dir = std::env::temp_dir().join(format!("cognet-3d-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (n, b) in files {
        std::fs::write(dir.join(n), b).unwrap();
    }
    let file = dir.join("index.html");
    let html = format!("<!DOCTYPE html><meta charset=utf-8><style>body{{margin:0}}canvas,img{{display:block}}</style><script>{COMMON}</script>{html}");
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

    fn pixel(&mut self, x: f32, y: f32) -> [u8; 3] {
        let c = headless::frame(&mut self.app, 800, 700);
        let r = self.app.page_rect();
        let p = c.pixmap.pixel((r.x + x) as u32, (r.y + y) as u32);
        let p = p.unwrap();
        [p.red(), p.green(), p.blue()]
    }
}

#[test]
fn what_is_drawn_in_3d_is_shown() {
    let mut p = page(
        "shown",
        "<canvas id=c width=100 height=80></canvas><script>
         const gl = start(c); gl.paint(1, 0, 0, 1);
         gl.enable(gl.SCISSOR_TEST); gl.scissor(0, 0, 50, 40); gl.paint(0, 0, 1, 1);
         </script>",
        &[],
    );
    // From the bottom, as WebGL counts.
    assert_eq!(p.pixel(20.0, 60.0), [0, 0, 255]);
    assert_eq!(p.pixel(20.0, 20.0), [255, 0, 0]);
    assert_eq!(p.pixel(70.0, 60.0), [255, 0, 0]);
    assert_eq!(p.pixel(120.0, 60.0), [255, 255, 255]);
    // Another colour later, and another size, which empties it.
    p.eval("gl.disable(gl.SCISSOR_TEST); gl.paint(0, 1, 0, 1)");
    assert_eq!(p.pixel(20.0, 60.0), [0, 255, 0]);
    p.eval("c.width = 200");
    assert_eq!(p.pixel(20.0, 60.0), [255, 255, 255]);
    assert_eq!(
        p.eval("[gl.drawingBufferWidth, gl.drawingBufferHeight].join()"),
        "200,80"
    );
}

#[test]
fn other_canvases_and_pictures_take_it_and_are_taken() {
    let mut p = page(
        "taken",
        "<canvas id=c width=40 height=40></canvas><canvas id=d width=40 height=40></canvas><script>
         const gl = start(c, 'webgl2', { preserveDrawingBuffer: true }); gl.paint(0, 0.5, 0, 0.5);
         const g = d.getContext('2d'); g.fillStyle = 'white'; g.fillRect(0, 0, 40, 40); g.drawImage(c, 0, 0);
         const one = new Uint8Array(4); gl.readPixels(5, 5, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, one);
         // And back: a red corner becomes a texture.
         const s = document.createElement('canvas'); s.width = s.height = 2; const q = s.getContext('2d'); q.fillStyle = 'red'; q.fillRect(0, 0, 1, 1);
         const t = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, t); gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, s);
         const f = gl.createFramebuffer(); gl.bindFramebuffer(gl.FRAMEBUFFER, f); gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, t, 0);
         const all = new Uint8Array(16); gl.readPixels(0, 0, 2, 2, gl.RGBA, gl.UNSIGNED_BYTE, all);
         </script>",
        &[],
    );
    assert_eq!(p.eval("Array.from(one).join()"), "0,128,0,128");
    assert_eq!(
        p.eval("Array.from(all).join()"),
        "255,0,0,255,0,0,0,0,0,0,0,0,0,0,0,0"
    );
    assert_eq!(
        p.eval("Array.from(g.getImageData(3, 3, 1, 1).data).join()"),
        "127,255,127,255"
    );
    assert_eq!(p.pixel(10.0, 50.0), [127, 255, 127]);
    assert_eq!(
        p.eval("gl.getError() + ' ' + (c.toDataURL().length > 90)"),
        "0 true"
    );
}

#[test]
fn a_script_learns_about_its_programs() {
    let mut p = page(
        "programs",
        "<canvas id=c></canvas><script>
         const gl = start(c, 'webgl2');
         const bad = gl.createShader(gl.FRAGMENT_SHADER); gl.shaderSource(bad, 'void main() { gl_FragColor = nothing; }'); gl.compileShader(bad);
         </script>",
        &[],
    );
    assert_eq!(p.eval("gl.getShaderParameter(bad, gl.COMPILE_STATUS) + ' ' + /nothing/.test(gl.getShaderInfoLog(bad))"), "false true");
    assert_eq!(p.eval("const u = gl.getActiveUniform(gl.p, 0); [u.name, u.size, u.type === gl.FLOAT_VEC4, gl.getAttribLocation(gl.p, 'a')].join()"), "u,1,true,0");
    assert_eq!(p.eval("c.getContext('2d') + ' ' + (c.getContext('webgl2') === gl) + ' ' + (gl instanceof WebGL2RenderingContext)"), "null true true");
    assert_eq!(
        p.eval(
            "gl.enable(12345); gl.getError() === gl.INVALID_ENUM && gl.getError() === gl.NO_ERROR"
        ),
        "true"
    );
}

#[test]
fn a_worker_draws_in_3d() {
    let worker = format!(
        "{COMMON}onmessage = (e) => {{ const gl = start(e.data); gl.paint(1, 0, 1, 1); postMessage('drawn'); }}"
    );
    let mut p = page(
        "worker",
        "<canvas id=c width=60 height=60></canvas><script>
         const o = c.transferControlToOffscreen(), w = new Worker('w.js'); let said = '';
         w.onmessage = (e) => { said = e.data; }; w.postMessage(o, [o]);
         </script>",
        &[("w.js", &worker)],
    );
    for _ in 0..200 {
        if p.eval("said") == "drawn" && p.pixel(30.0, 30.0) == [255, 0, 255] {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        headless::settle(&mut p.app, &p.fetcher);
    }
    panic!("{} {:?}", p.eval("said"), p.pixel(30.0, 30.0));
}
