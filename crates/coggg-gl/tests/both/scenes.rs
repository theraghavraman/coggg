// What drawings leave behind, by the numbers and names WebGL has for things.
// The processor's tests and the graphics card's take this in.

use coggg_gl::{Context, Wishes, CALLS};

const TRIANGLES: f64 = 4.0;
const POINTS: f64 = 0.0;
const ARRAY: u32 = 0x8892;
const TEXTURE: u32 = 0xde1;
const DEPTH_TEST: f64 = 0xb71 as f64;
const BLEND: f64 = 0xbe2 as f64;
const FRAMEBUFFER: f64 = 0x8d40 as f64;

const PLAIN: [&str; 2] = [
    "attribute vec4 a;attribute vec4 c;varying vec4 v;void main(){v=c;gl_Position=a;gl_PointSize=4.0;}",
    "precision highp float;varying vec4 v;void main(){gl_FragColor=v;}",
];

fn wishes() -> Wishes {
    Wishes {
        newer: false,
        alpha: true,
        depth: true,
        stencil: true,
        smooth: false,
        multiplied: true,
        keep: true,
    }
}

struct Gl(Context);

impl Gl {
    fn new(size: u32, w: Wishes) -> Gl {
        let mut g = Gl(new(size, w));
        g.go("viewport", &[0.0, 0.0, size as f64, size as f64]);
        g
    }

    fn go(&mut self, name: &str, a: &[f64]) -> f64 {
        let mut v = [0.0; 10];
        v[..a.len()].copy_from_slice(a);
        let f = CALLS.iter().find(|c| c.0 == name);
        (f.unwrap_or_else(|| panic!("no {name}")).1)(&mut self.0, &v)
    }

    fn program(&mut self, texts: [&str; 2]) -> f64 {
        let p = self.go("createProgram", &[]);
        for (kind, text) in [0x8b31, 0x8b30].into_iter().zip(texts) {
            let s = self.go("createShader", &[kind as f64]);
            self.0.shader_source(s as u32, text);
            self.0.compile(s as u32);
            assert_eq!(self.0.shader_log(s as u32), "");
            self.go("attachShader", &[p, s]);
        }
        self.go("linkProgram", &[p]);
        assert_eq!(self.0.program_log(p as u32), "");
        self.go("useProgram", &[p]);
        p
    }

    /// Four numbers for each corner, to an attribute.
    fn give(&mut self, p: f64, name: &str, data: &[[f32; 4]]) {
        let b = self.go("createBuffer", &[]);
        self.go("bindBuffer", &[ARRAY as f64, b]);
        let bytes: Vec<u8> = data
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        self.0.buffer_data(ARRAY, bytes.len(), Some(&bytes));
        let at = self.0.attrib_location(p as u32, name) as f64;
        self.go("enableVertexAttribArray", &[at, 1.0]);
        self.go("vertexAttribPointer", &[at, 4.0, 5126.0, 0.0, 0.0, 0.0]);
    }

    /// One colour all over, at a depth.
    fn cover(&mut self, z: f32, color: [f32; 4]) {
        let p = self.program(PLAIN);
        let corner = |x, y| [x, y, z, 1.0];
        self.give(
            p,
            "a",
            &[corner(-1.0, -1.0), corner(3.0, -1.0), corner(-1.0, 3.0)],
        );
        self.give(p, "c", &[color; 3]);
        self.go("drawArrays", &[TRIANGLES, 0.0, 3.0, 1.0]);
    }

    fn pixel(&mut self, x: i32, y: i32) -> [u8; 4] {
        let mut out = [0; 4];
        self.0.read_pixels([x, y, 1, 1], (0x1908, 0x1401), &mut out);
        assert_eq!(self.0.take_error(), 0);
        out
    }
}

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];

#[test]
fn two_triangles_with_a_common_side_meet_without_gap_or_overlap() {
    let mut g = Gl::new(40, wishes());
    let p = g.program(PLAIN);
    // A square cut from corner to corner, turned a little, added up.
    let turn = |x: f32, y: f32| [x * 0.7 - y * 0.23, x * 0.23 + y * 0.7, 0.0, 1.0];
    let s = [
        turn(-1.0, -1.0),
        turn(1.0, -1.0),
        turn(1.0, 1.0),
        turn(-1.0, 1.0),
    ];
    g.give(p, "a", &[s[0], s[1], s[2], s[0], s[2], s[3]]);
    g.give(p, "c", &[[0.4; 4]; 6]);
    g.go("enable", &[BLEND, 1.0]);
    g.go("blendFuncSeparate", &[1.0; 4]);
    g.go("drawArrays", &[TRIANGLES, 0.0, 6.0, 1.0]);
    let mut seen = 0;
    for y in 0..40 {
        for x in 0..40 {
            let v = g.pixel(x, y)[0];
            assert!(v == 0 || v == 102, "{v} at {x} {y}");
            seen += (v == 102) as i32;
        }
    }
    // As many pixels as the square is large.
    let area = 4.0 * (0.7f32 * 0.7 + 0.23 * 0.23) * 400.0;
    assert!((seen as f32 - area).abs() < 25.0, "{seen} for {area}");
}

#[test]
fn what_is_in_front_stays() {
    let mut g = Gl::new(8, wishes());
    g.go("enable", &[DEPTH_TEST, 1.0]);
    g.go("clear", &[0x4100 as f64]);
    g.cover(0.2, RED);
    g.cover(0.5, GREEN);
    assert_eq!(g.pixel(3, 3), [255, 0, 0, 255]);
    g.cover(-0.5, GREEN);
    assert_eq!(g.pixel(3, 3), [0, 255, 0, 255]);
    // Without writing depth a later one still comes through.
    g.go("depthMask", &[0.0]);
    g.cover(-0.9, RED);
    g.cover(-0.7, GREEN);
    assert_eq!(g.pixel(3, 3), [0, 255, 0, 255]);
}

#[test]
fn colours_are_mixed_as_asked() {
    let mut g = Gl::new(8, wishes());
    g.go("clearColor", &[0.0, 0.0, 1.0, 1.0]);
    g.go("clear", &[0x4000 as f64]);
    g.go("enable", &[BLEND, 1.0]);
    g.go("blendFuncSeparate", &[770.0, 771.0, 1.0, 771.0]);
    g.cover(0.0, [1.0, 0.0, 0.0, 0.25]);
    assert_eq!(g.pixel(0, 0), [64, 0, 191, 255]);
    g.go("colorMask", &[0.0, 1.0, 0.0, 0.0]);
    g.cover(0.0, [1.0, 1.0, 1.0, 1.0]);
    assert_eq!(g.pixel(0, 0), [64, 255, 191, 255]);
}

#[test]
fn values_go_evenly_in_space_and_not_on_the_screen() {
    let mut g = Gl::new(64, wishes());
    let p = g.program(PLAIN);
    // The right side is three times as far away.
    let (l, r) = (1.0f32, 3.0f32);
    g.give(
        p,
        "a",
        &[
            [-l, -l, 0.0, l],
            [r, -r, 0.0, r],
            [-l, l, 0.0, l],
            [-l, l, 0.0, l],
            [r, -r, 0.0, r],
            [r, r, 0.0, r],
        ],
    );
    let (a, b) = ([0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]);
    g.give(p, "c", &[a, b, a, a, b, b]);
    g.go("drawArrays", &[TRIANGLES, 0.0, 6.0, 1.0]);
    // In the middle of the screen it is a quarter of the way.
    let v = g.pixel(32, 20)[0] as f32 / 255.0;
    assert!((v - 0.254).abs() < 0.01, "{v}");
}

#[test]
fn points_are_squares() {
    let mut g = Gl::new(16, wishes());
    let p = g.program(PLAIN);
    g.give(p, "a", &[[0.0, 0.0, 0.0, 1.0]]);
    g.give(p, "c", &[RED]);
    g.go("drawArrays", &[POINTS, 0.0, 1.0, 1.0]);
    let row = |g: &mut Gl, y| {
        (0..16)
            .filter(|x| g.pixel(*x, y)[0] == 255)
            .collect::<Vec<_>>()
    };
    assert_eq!(row(&mut g, 7), [6, 7, 8, 9]);
    assert_eq!(row(&mut g, 5), []);
}

#[test]
fn edges_are_smooth_when_asked_for() {
    let mut g = Gl::new(
        16,
        Wishes {
            smooth: true,
            ..wishes()
        },
    );
    let p = g.program(PLAIN);
    g.give(
        p,
        "a",
        &[
            [-1.0, -1.0, 0.0, 1.0],
            [1.0, -1.0, 0.0, 1.0],
            [-1.0, 1.0, 0.0, 1.0],
        ],
    );
    g.give(p, "c", &[[1.0; 4]; 3]);
    g.go("drawArrays", &[TRIANGLES, 0.0, 3.0, 1.0]);
    let shown = g.0.show();
    let at = |x: usize, y: usize| shown[(y * 16 + x) * 4];
    // From the top: the long side goes down to the right.
    assert_eq!((at(2, 10), at(12, 5)), (255, 0));
    assert!((64..=191).contains(&at(5, 5)), "{}", at(5, 5));
}

#[test]
fn a_texture_is_drawn_to_and_then_from() {
    let mut g = Gl::new(8, wishes());
    let t = g.go("createTexture", &[]);
    g.go("bindTexture", &[TEXTURE as f64, t]);
    g.0.tex_image(TEXTURE, 0, 0x1908, [4, 4, 1], (0x1908, 0x1401), None, None);
    for k in [0x2800, 0x2801] {
        g.go("texParameter", &[TEXTURE as f64, k as f64, 0x2600 as f64]);
    }
    let f = g.go("createFramebuffer", &[]);
    g.go("bindFramebuffer", &[FRAMEBUFFER, f]);
    g.go(
        "attach",
        &[FRAMEBUFFER, 0x8ce0 as f64, TEXTURE as f64, t, 0.0, 0.0],
    );
    assert_eq!(
        g.go("checkFramebufferStatus", &[FRAMEBUFFER]),
        0x8cd5 as f64
    );
    g.go("viewport", &[0.0, 0.0, 2.0, 4.0]);
    g.cover(0.0, GREEN);
    g.go("bindFramebuffer", &[FRAMEBUFFER, 0.0]);
    g.go("viewport", &[0.0, 0.0, 8.0, 8.0]);
    let p = g.program([
        "attribute vec4 a;varying vec2 v;void main(){v=a.xy*0.5+0.5;gl_Position=a;}",
        "precision mediump float;varying vec2 v;uniform sampler2D s;void main(){gl_FragColor=vec4(texture2D(s,v).rgb,1.0);}",
    ]);
    g.give(
        p,
        "a",
        &[
            [-1.0, -1.0, 0.0, 1.0],
            [3.0, -1.0, 0.0, 1.0],
            [-1.0, 3.0, 0.0, 1.0],
        ],
    );
    g.go("drawArrays", &[TRIANGLES, 0.0, 3.0, 1.0]);
    assert_eq!(g.pixel(1, 6), [0, 255, 0, 255]);
    assert_eq!(g.pixel(6, 6), [0, 0, 0, 255]);
}

#[test]
fn smaller_sizes_of_a_texture_are_means() {
    let mut g = Gl::new(4, wishes());
    let t = g.go("createTexture", &[]);
    g.go("bindTexture", &[TEXTURE as f64, t]);
    // Black and white columns.
    let data: Vec<u8> = (0..64 * 64)
        .flat_map(|i| [if i % 2 == 0 { 0 } else { 255 }; 4])
        .collect();
    g.0.tex_image(
        TEXTURE,
        0,
        0x1908,
        [64, 64, 1],
        (0x1908, 0x1401),
        Some(&data),
        None,
    );
    g.go("generateMipmap", &[TEXTURE as f64]);
    let p = g.program([
        "attribute vec4 a;varying vec2 v;void main(){v=a.xy*0.5+0.5;gl_Position=a;}",
        "precision mediump float;varying vec2 v;uniform sampler2D s;void main(){gl_FragColor=texture2D(s,v);}",
    ]);
    g.give(
        p,
        "a",
        &[
            [-1.0, -1.0, 0.0, 1.0],
            [3.0, -1.0, 0.0, 1.0],
            [-1.0, 3.0, 0.0, 1.0],
        ],
    );
    g.go("drawArrays", &[TRIANGLES, 0.0, 3.0, 1.0]);
    for x in 0..4 {
        let v = g.pixel(x, 1)[0];
        assert!((126..=129).contains(&v), "{v}");
    }
}

#[test]
fn nonsense_is_an_error_and_no_more() {
    let mut g = Gl::new(8, wishes());
    // Nothing there to draw with.
    g.go("drawArrays", &[TRIANGLES, 0.0, 3.0, 1.0]);
    assert_eq!(g.0.take_error(), 0x502);
    let p = g.program(PLAIN);
    g.give(p, "a", &[RED; 3]);
    g.give(p, "c", &[RED; 3]);
    // More corners than the buffers have.
    g.go("drawArrays", &[TRIANGLES, 0.0, 3000.0, 1.0]);
    assert_eq!(g.0.take_error(), 0x502);
    g.go("drawArrays", &[TRIANGLES, 2e9, 2e9, 1.0]);
    assert_eq!(g.0.take_error(), 0x502);
    // Numbers of every kind for every call.
    let odd = [
        0.0,
        1.0,
        -1.0,
        3.0,
        1e9,
        -1e9,
        4294967295.0,
        36160.0,
        3553.0,
        34962.0,
    ];
    for (i, (name, f)) in CALLS.iter().enumerate() {
        for k in 0..60 {
            let a: [f64; 10] =
                std::array::from_fn(|j| odd[(i * 7 + k * (j + 3) + j * j) % odd.len()]);
            f(&mut g.0, &a);
            let _ = (name, g.0.take_error());
        }
    }
    g.0.show();
}

#[test]
fn a_shader_that_never_ends_does() {
    let mut g = Gl::new(4, wishes());
    let p = g.program([
        "attribute vec4 a;void main(){gl_Position=a;}",
        "precision highp float;void main(){float x=gl_FragCoord.x;while(x>0.0){x=x*2.0+1.0;if(x>1e30)x=1.0;}gl_FragColor=vec4(x);}",
    ]);
    g.give(
        p,
        "a",
        &[
            [-1.0, -1.0, 0.0, 1.0],
            [3.0, -1.0, 0.0, 1.0],
            [-1.0, 3.0, 0.0, 1.0],
        ],
    );
    g.go("drawArrays", &[TRIANGLES, 0.0, 3.0, 1.0]);
    assert_eq!(g.0.take_error(), 0);
}
