//! WebGL by the graphics card (4.3): the same scenes as the processor's.
//! Runs where there is a card or a driver that draws with the processor
//! (Mesa's llvmpipe); elsewhere it says so and passes.

use coggg_shell::graphics::drawer::{Drawer, Near};

fn new(size: u32, w: Wishes) -> Context {
    let mut c = Context::new(size, size, w);
    // SAFETY: nothing here reads the environment at the same time.
    match Drawer::new() {
        Ok(d) => c.use_card(Box::new(Near(d))),
        Err(why) => eprintln!("no graphics card here, the processor draws: {why}"),
    }
    c
}

include!("../../coggg-gl/tests/both/scenes.rs");

/// Small random numbers, the same each time.
struct Dice(u32);

impl Dice {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut t = (self.0 ^ self.0 >> 15).wrapping_mul(1 | self.0);
        t = t.wrapping_add((t ^ t >> 7).wrapping_mul(61 | t)) ^ t;
        t ^ t >> 14
    }
    fn of(&mut self, n: u32) -> u32 {
        self.next() % n
    }
    fn some<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.of(all.len() as u32) as usize]
    }
    fn part(&mut self) -> f32 {
        self.of(1001) as f32 / 1000.0
    }
    fn wide(&mut self) -> f32 {
        self.part() * 2.4 - 1.2
    }
}

/// The same said to the processor and to the card.
struct Both([Gl; 2]);

impl Both {
    fn all<T>(&mut self, mut f: impl FnMut(&mut Gl) -> T) -> T {
        f(&mut self.0[0]);
        f(&mut self.0[1])
    }
    fn go(&mut self, name: &str, a: &[f64]) -> f64 {
        self.all(|g| g.go(name, a))
    }
}

/// A random sum of what a shader has.
fn sum(d: &mut Dice, deep: u32, newer: bool) -> String {
    let tex = if newer { "texture" } else { "texture2D" };
    if deep == 0 {
        return match d.of(9) {
            0 => format!(
                "vec4({:?},{:?},{:?},{:?})",
                d.part(),
                d.part(),
                d.part(),
                d.part()
            ),
            1 => "v".into(),
            2 => "u".into(),
            3 => "v.wzyx".into(),
            4 => format!("{tex}(t, v.xy)"),
            5 => format!("{tex}(t, v.zw * 1.7 - 0.3)"),
            6 => format!("a[{}]", d.of(4)),
            7 => "vec4(fract(gl_FragCoord.xy * 0.125), v.xy)".into(),
            _ => "a[int(v.x * 3.99)]".into(),
        };
    }
    let s = |d: &mut Dice| sum(d, deep - 1, newer);
    let (a, b) = (s(d), s(d));
    match d.of(19) {
        0 => format!("({a} + {b})"),
        1 => format!("({a} - {b})"),
        2 | 3 => format!("({a} * {b})"),
        4 => format!("mix({a}, {b}, {:?})", d.part()),
        5 => format!("min({a}, {b})"),
        6 => format!("max({a}, {b})"),
        7 => format!("abs({a})"),
        8 => format!("fract({a} * 3.0)"),
        9 => format!("sin({a} * 4.0)"),
        10 => format!("vec4(dot({a}, {b}))"),
        11 => format!("(({a}).x > 0.5 ? {a} : {b})"),
        12 => format!("pow(abs({a}), vec4(1.5))"),
        13 => format!("clamp({a}, 0.1, 0.8)"),
        14 => format!("mod({a}, vec4(0.37))"),
        15 => format!("smoothstep(0.2, 0.7, {a})"),
        16 => format!("vec4(length({a}.xyz), ({b}).yzw)"),
        17 => format!("exp2(-abs({a}))"),
        _ => format!("sqrt(abs({a}))"),
    }
}

fn shaders(d: &mut Dice, newer: bool) -> [String; 2] {
    let (at, out, inn) = if newer {
        ("in", "out", "in")
    } else {
        ("attribute", "varying", "varying")
    };
    let v = if newer { "#version 300 es\n" } else { "" };
    let move_ = d.some(&["", "p.xy += e.xy * 0.5;", "p.xy *= 0.8 + 0.3 * u.x;"]);
    let vertex = format!(
        "{v}{at} vec4 a0; {at} vec4 c; {at} vec2 e; {out} vec4 v; uniform vec4 u;
void main() {{ vec4 p = a0; {move_} v = c; gl_Position = p; gl_PointSize = 1.0 + 9.0 * c.x; }}"
    );
    let end = match d.of(6) {
        0 => "if (o.x > 0.7) discard;",
        1 => "for (int i = 0; i < 9; i++) { if (o.y > 1.0) break; o += vec4(0.05, 0.1, 0.02, 0.0) * float(i); }",
        2 => "int n = int(v.y * 20.0); for (int i = 0; i < 30; i++) { if (i >= n) break; if (i == 3) continue; o.x = fract(o.x + 0.17); }",
        3 if !newer => "if (gl_FrontFacing) o = o.yxzw;",
        _ => "",
    };
    let s = sum(d, 1 + d.0 % 4, newer);
    let (declare, give) = if newer {
        ("out vec4 color;", "color = o;")
    } else {
        ("", "gl_FragColor = o;")
    };
    let fragment = format!(
        "{v}precision highp float; precision highp int; {inn} vec4 v; uniform vec4 u; uniform vec4 a[4]; uniform sampler2D t; {declare}
void main() {{ vec4 o = {s}; {end} {give} }}"
    );
    [vertex, fragment]
}

/// Many random drawings, by both. How many pictures were the same but for
/// a few pixels, and what the others were.
fn compare(from: u32, to: u32) -> (usize, Vec<String>) {
    let (mut same, mut others) = (0, Vec::new());
    for seed in from..to {
        let mut d = Dice(seed.wrapping_mul(7919));
        let mut said = Vec::new();
        let mut lines = false;
        let newer = d.of(2) == 0;
        let w = Wishes {
            newer,
            alpha: d.of(4) > 0,
            smooth: d.of(3) == 0,
            multiplied: d.of(2) == 0,
            ..wishes()
        };
        const SIZE: u32 = 48;
        let by_hand = Gl(Context::new(SIZE, SIZE, w));
        let mut b = Both([by_hand, Gl(new(SIZE, w))]);
        if !b.0[1].0.on_card() {
            return (to as usize - from as usize, vec![]);
        }
        b.go("viewport", &[0.0, 0.0, SIZE as f64, SIZE as f64]);
        // A texture, sometimes with smaller ones, sometimes drawn itself.
        let (tw, th) = (d.some(&[8u32, 16, 7]), d.some(&[8u32, 16, 12]));
        let bytes: Vec<u8> = (0..tw * th * 4).map(|_| d.of(256) as u8).collect();
        let t = b.go("createTexture", &[]);
        b.go("bindTexture", &[TEXTURE as f64, t]);
        let size = [tw as usize, th as usize, 1];
        b.all(|g| {
            g.0.tex_image(
                TEXTURE,
                0,
                0x1908,
                size,
                (0x1908, 0x1401),
                Some(&bytes),
                None,
            )
        });
        let mips = d.of(2) == 0 && (newer || tw != 7 && th != 12);
        let small = if mips {
            b.go("generateMipmap", &[TEXTURE as f64]);
            d.some(&[0x2600, 0x2601, 0x2700, 0x2701, 0x2702, 0x2703])
        } else {
            d.some(&[0x2600, 0x2601])
        };
        b.go(
            "texParameter",
            &[TEXTURE as f64, 0x2801 as f64, small as f64],
        );
        let large = d.some(&[0x2600, 0x2601]) as f64;
        b.go("texParameter", &[TEXTURE as f64, 0x2800 as f64, large]);
        for side in [0x2802, 0x2803] {
            let wrap = d.some(&[0x2901, 0x812f, 0x8370]) as f64;
            b.go("texParameter", &[TEXTURE as f64, side as f64, wrap]);
        }
        said.push(format!(
            "newer {newer} smooth {} mips {mips} {small:x}",
            w.smooth
        ));
        // Sometimes into a texture first, and from there to the screen.
        let far = d.of(3) == 0;
        let goal = far.then(|| {
            let t = b.go("createTexture", &[]);
            b.go("activeTexture", &[0x84c1 as f64]);
            b.go("bindTexture", &[TEXTURE as f64, t]);
            let size = [SIZE as usize, SIZE as usize, 1];
            b.all(|g| {
                g.0.tex_image(TEXTURE, 0, 0x1908, size, (0x1908, 0x1401), None, None)
            });
            b.go(
                "texParameter",
                &[TEXTURE as f64, 0x2801 as f64, 0x2601 as f64],
            );
            b.go(
                "texParameter",
                &[TEXTURE as f64, 0x2802 as f64, 0x812f as f64],
            );
            b.go(
                "texParameter",
                &[TEXTURE as f64, 0x2803 as f64, 0x812f as f64],
            );
            let f = b.go("createFramebuffer", &[]);
            b.go("bindFramebuffer", &[FRAMEBUFFER, f]);
            b.go(
                "attach",
                &[FRAMEBUFFER, 0x8ce0 as f64, 1.0, t, 0.0, TEXTURE as f64, 0.0],
            );
            let r = b.go("createRenderbuffer", &[]);
            b.go("bindRenderbuffer", &[0x8d41 as f64, r]);
            b.go(
                "renderbufferStorage",
                &[0x84f9 as f64, 0.0, SIZE as f64, SIZE as f64],
            );
            b.go(
                "attach",
                &[FRAMEBUFFER, 0x821a as f64, 0.0, r, 0.0, 0.0, 0.0],
            );
            b.go("activeTexture", &[0x84c0 as f64]);
            t
        });
        b.go(
            "clearColor",
            &[d.part() as f64, d.part() as f64, 0.2, d.part() as f64],
        );
        b.go("clear", &[0x4500 as f64]);
        for _ in 0..1 + d.of(3) {
            let texts = shaders(&mut d, newer);
            said.push(texts.join("\n"));
            let p = b.all(|g| g.program([&texts[0], &texts[1]]));
            let u: Vec<u32> = (0..4).map(|_| d.part().to_bits()).collect();
            let a: Vec<u32> = (0..16).map(|_| d.part().to_bits()).collect();
            b.all(|g| {
                let at = g.0.uniform_location(p as u32, "u");
                g.0.set_uniform(at, 4, false, None, &u);
                let at = g.0.uniform_location(p as u32, "a[0]");
                g.0.set_uniform(at, 4, false, None, &a);
                let _ = g.0.take_error();
            });
            let mode = d.some(&[4, 4, 4, 5, 6, 0, 1, 2, 3]);
            lines |= matches!(mode, 1..=3);
            let n = 3 + d.of(12);
            let deep = d.of(2) == 0;
            let points: Vec<[f32; 4]> = (0..n)
                .map(|_| {
                    let w = if deep { 0.5 + d.part() * 2.0 } else { 1.0 };
                    [d.wide() * w, d.wide() * w, d.wide() * w * 0.7, w]
                })
                .collect();
            let colors: Vec<[f32; 4]> = (0..n)
                .map(|_| [d.part(), d.part(), d.part(), d.part()])
                .collect();
            b.all(|g| {
                g.give(p, "a0", &points);
                g.give(p, "c", &colors);
            });
            // Bytes, and for copies.
            let each = newer && mode != 0 && d.of(2) == 0;
            let copies = if each { 1 + d.of(3) } else { 1 };
            let small: Vec<u8> = (0..64).map(|_| d.of(256) as u8).collect();
            b.all(|g| {
                let at = g.0.attrib_location(p as u32, "e");
                if at < 0 {
                    return;
                }
                let x = g.go("createBuffer", &[]);
                g.go("bindBuffer", &[ARRAY as f64, x]);
                g.0.buffer_data(ARRAY, 64, Some(&small));
                g.go("enableVertexAttribArray", &[at as f64, 1.0]);
                g.go(
                    "vertexAttribPointer",
                    &[at as f64, 2.0, 0x1400 as f64, 1.0, 4.0, 0.0],
                );
                g.go("vertexAttribDivisor", &[at as f64, each as u32 as f64]);
            });
            let set = |b: &mut Both, what: u32, on: bool| {
                b.go("enable", &[what as f64, on as u32 as f64]);
            };
            let blends = d.of(2) == 0;
            set(&mut b, 0xbe2, blends);
            let f = |d: &mut Dice| {
                d.some(&[
                    0, 1, 0x300, 0x301, 0x302, 0x303, 0x304, 0x305, 0x306, 0x307, 0x8001, 0x8002,
                ]) as f64
            };
            let v = [f(&mut d), f(&mut d), f(&mut d), f(&mut d)];
            b.go("blendFuncSeparate", &v);
            let h = |d: &mut Dice| d.some(&[0x8006, 0x8006, 0x800a, 0x800b]) as f64;
            let how = [h(&mut d), h(&mut d)];
            b.go("blendEquationSeparate", &how);
            b.go("blendColor", &[0.3, 0.6, 0.9, 0.5]);
            let tests = d.of(2) == 0;
            set(&mut b, 0xb71, tests);
            b.go("depthFunc", &[(0x200 + d.of(8)) as f64]);
            b.go("depthMask", &[(d.of(3) > 0) as u32 as f64]);
            let cuts = d.of(3) == 0;
            set(&mut b, 0xc11, cuts);
            let s = [
                d.of(20) as f64,
                d.of(20) as f64,
                d.of(40) as f64,
                d.of(40) as f64,
            ];
            b.go("scissor", &s);
            let culls = d.of(3) == 0;
            set(&mut b, 0xb44, culls);
            b.go("cullFace", &[d.some(&[0x404, 0x405, 0x408]) as f64]);
            b.go("frontFace", &[d.some(&[0x900, 0x901]) as f64]);
            let mask: Vec<f64> = (0..4).map(|_| (d.of(5) > 0) as u32 as f64).collect();
            b.go("colorMask", &mask);
            let stencils = d.of(3) == 0;
            set(&mut b, 0xb90, stencils);
            let ops = [0u32, 0x1e00, 0x1e01, 0x1e02, 0x1e03, 0x8507, 0x8508, 0x150a];
            let v = [0x408, 0x200 + d.of(8), d.of(3), 255];
            b.go("stencilFuncSeparate", &v.map(|v| v as f64));
            for side in [0x404u32, 0x405] {
                let v = [side, d.some(&ops), d.some(&ops), d.some(&ops)];
                b.go("stencilOpSeparate", &v.map(|v| v as f64));
            }
            let view = d.of(4) == 0;
            let v = if view {
                [d.of(20) as f64 - 5.0, d.of(20) as f64 - 5.0, 30.0, 41.0]
            } else {
                [0.0, 0.0, SIZE as f64, SIZE as f64]
            };
            b.go("viewport", &v);
            said.push(format!(
                "mode {mode} n {n} copies {copies} each {each} blend {blends} {how:?} depth {tests} scissor {cuts} cull {culls} stencil {stencils} view {view} mask {mask:?}"
            ));
            if mode != 0 && d.of(2) == 0 {
                let list: Vec<u8> = (0..n * 2)
                    .flat_map(|_| (d.of(n) as u16).to_le_bytes())
                    .collect();
                b.all(|g| {
                    let x = g.go("createBuffer", &[]);
                    g.go("bindBuffer", &[0x8893 as f64, x]);
                    g.0.buffer_data(0x8893, list.len(), Some(&list));
                });
                b.go(
                    "drawElements",
                    &[
                        mode as f64,
                        (n * 2 - 2) as f64,
                        0x1403 as f64,
                        4.0,
                        copies as f64,
                    ],
                );
            } else {
                let first = d.of(2);
                b.go(
                    "drawArrays",
                    &[mode as f64, first as f64, (n - first) as f64, copies as f64],
                );
            }
            let errors = [b.0[0].0.take_error(), b.0[1].0.take_error()];
            if errors[0] != errors[1] {
                said.push(format!("ERRORS {errors:?}"));
            }
        }
        for what in [0xbe2, 0xb71, 0xc11, 0xb44, 0xb90] {
            b.go("enable", &[what as f64, 0.0]);
        }
        b.go("colorMask", &[1.0; 4]);
        b.go("viewport", &[0.0, 0.0, SIZE as f64, SIZE as f64]);
        if let Some(t) = goal {
            // Onto the screen: copied, or as a texture with smaller sizes.
            if newer && d.of(2) == 0 {
                said.push("blit".into());
                b.go("bindFramebuffer", &[0x8ca9 as f64, 0.0]);
                let far = SIZE as f64;
                b.go(
                    "blitFramebuffer",
                    &[
                        0.0,
                        0.0,
                        far,
                        far,
                        far,
                        0.0,
                        0.0,
                        far,
                        0x4000 as f64,
                        0x2600 as f64,
                    ],
                );
                let e = b.go("getError", &[]);
                if e != 0.0 {
                    said.push(format!("blit error {e}"));
                }
                b.go("bindFramebuffer", &[FRAMEBUFFER, 0.0]);
            } else {
                b.go("bindFramebuffer", &[FRAMEBUFFER, 0.0]);
                b.go("bindTexture", &[TEXTURE as f64, t]);
                if newer {
                    b.go("generateMipmap", &[TEXTURE as f64]);
                    b.go(
                        "texParameter",
                        &[TEXTURE as f64, 0x2801 as f64, 0x2701 as f64],
                    );
                }
                let p = b.all(|g| {
                    g.program([
                        "attribute vec4 a;varying vec2 v;void main(){v=a.xy;gl_Position=vec4(a.xy*2.0-1.0,0.0,1.0);}",
                        "precision highp float;varying vec2 v;uniform sampler2D t;void main(){gl_FragColor=texture2D(t,v*2.0);}",
                    ])
                });
                b.all(|g| {
                    g.give(
                        p,
                        "a",
                        &[[0.0; 4], [2.0, 0.0, 0.0, 0.0], [0.0, 2.0, 0.0, 0.0]],
                    )
                });
                b.go("drawArrays", &[TRIANGLES, 0.0, 3.0, 1.0]);
            }
        }
        // As the page shows it, or as scripts read it.
        let on = b.0[1].0.on_card();
        let [x, y] = if d.of(2) == 0 {
            [0, 1].map(|i: usize| b.0[i].0.show())
        } else {
            [0, 1].map(|i: usize| {
                let mut out = vec![0; (SIZE * SIZE * 4) as usize];
                b.0[i]
                    .0
                    .read_pixels([0, 0, SIZE as i32, SIZE as i32], (0x1908, 0x1401), &mut out);
                out
            })
        };
        let differs = |a: &[u8], b: &[u8]| a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > 6);
        let n = x
            .chunks(4)
            .zip(y.chunks(4))
            .filter(|(a, b)| differs(a, b))
            .count();
        if !on {
            said.push("NOT ON CARD".into());
        }
        // Which pixels a thin line goes through is not quite agreed on.
        let few = if lines { 200 } else { 40 };
        if n <= few && on && !said.iter().any(|s| s.contains("ERRORS")) {
            same += 1;
        } else {
            others.push(format!(
                "--- {seed}: {n} pixels differ\n{}",
                said.join("\n")
            ));
        }
    }
    (same, others)
}

#[test]
fn the_card_draws_random_scenes_as_the_processor_does() {
    let number = |n: &str, or: u32| {
        std::env::var(n)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(or)
    };
    let (from, to) = (number("GL_FROM", 0), number("GL_TO", 120));
    let (same, others) = compare(from, to);
    let all = (to - from) as usize;
    for o in others.iter().take(number("GL_SHOW", 5) as usize) {
        eprintln!("{o}");
    }
    let numbers: Vec<&str> = others.iter().filter_map(|o| o.lines().next()).collect();
    eprintln!("{same} of {all} the same; {numbers:?}");
    assert!(same * 100 >= all * 95, "{same} of {all}");
}

/// The numbers and names of what the scenes below use.
const T: f64 = TEXTURE as f64;
const CUBE: f64 = 0x8513 as f64;
const DEEP: f64 = 0x806f as f64;
const LAYERS: f64 = 0x8c1a as f64;
const NEAREST: f64 = 0x2600 as f64;
const LINEAR: f64 = 0x2601 as f64;
const RGBA: u32 = 0x1908;
const BYTES: u32 = 0x1401;
const FLOATS: u32 = 0x1406;

impl Gl {
    /// A program that covers everything: `v` goes from 0 to 1 each way.
    fn whole(&mut self, head: &str, body: &str) -> f64 {
        let text = format!(
            "#version 300 es\nprecision highp float;precision highp int;precision highp sampler3D;precision highp sampler2DArray;precision highp sampler2DShadow;precision highp usampler2D;precision highp isampler2D;in vec2 v;{head}\nvoid main(){{{body}}}"
        );
        self.program([
            "#version 300 es\nout vec2 v;void main(){v=vec2(gl_VertexID%2,gl_VertexID/2)*2.0;gl_Position=vec4(v*2.0-1.0,0.25,1.0);}",
            &text,
        ])
    }
    fn draw(&mut self) {
        self.go("drawArrays", &[TRIANGLES, 0.0, 3.0, 1.0]);
    }
    fn number(&mut self, p: f64, name: &str, v: i32) {
        let at = self.0.uniform_location(p as u32, name);
        self.0.set_uniform(at, 1, true, None, &[v as u32]);
    }
    fn floats(&mut self, p: f64, name: &str, size: usize, matrix: Option<bool>, v: &[f32]) {
        let at = self.0.uniform_location(p as u32, name);
        assert!(at >= 0, "{name}");
        let v: Vec<u32> = v.iter().map(|v| v.to_bits()).collect();
        self.0.set_uniform(at, size, false, matrix, &v);
    }
    /// A texture with filters and edges as asked, in the unit now active.
    fn texture(&mut self, target: f64, small: f64, large: f64, wrap: u32) -> f64 {
        let t = self.go("createTexture", &[]);
        self.go("bindTexture", &[target, t]);
        self.go("texParameter", &[target, 0x2801 as f64, small]);
        self.go("texParameter", &[target, 0x2800 as f64, large]);
        for n in [0x2802, 0x2803, 0x8072] {
            self.go("texParameter", &[target, n as f64, wrap as f64]);
        }
        t
    }
    fn unit(&mut self, n: u32) {
        self.go("activeTexture", &[(0x84c0 + n) as f64]);
    }
    /// A frame with textures to draw to.
    fn frame(&mut self, colors: &[(f64, f64)], depth: Option<f64>) -> f64 {
        let f = self.go("createFramebuffer", &[]);
        self.go("bindFramebuffer", &[FRAMEBUFFER, f]);
        for (i, (t, target)) in colors.iter().enumerate() {
            self.go(
                "attach",
                &[FRAMEBUFFER, (0x8ce0 + i) as f64, 1.0, *t, 0.0, *target, 0.0],
            );
            self.go("drawBuffer", &[i as f64, (0x8ce0 + i) as f64]);
        }
        if let Some(t) = depth {
            self.go("attach", &[FRAMEBUFFER, 0x8d00 as f64, 1.0, t, 0.0, T, 0.0]);
        }
        assert_eq!(
            self.go("checkFramebufferStatus", &[FRAMEBUFFER]),
            0x8cd5 as f64
        );
        f
    }
    fn screen(&mut self) {
        self.go("bindFramebuffer", &[FRAMEBUFFER, 0.0]);
    }
    fn image(
        &mut self,
        target: u32,
        kind: u32,
        size: [usize; 3],
        shape: (u32, u32),
        data: Option<&[u8]>,
    ) {
        self.0.tex_image(target, 0, kind, size, shape, data, None);
        assert_eq!(self.0.take_error(), 0, "{kind:x}");
    }
}

fn noise(n: usize, seed: u32) -> Vec<u8> {
    let mut d = Dice(seed);
    (0..n).map(|_| d.of(256) as u8).collect()
}

fn as_bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// Draw a scene by the processor and by the card: the pictures are the same
/// but for `few` pixels, and the card has done it all.
fn both(few: usize, scene: impl Fn(&mut Gl)) {
    by_both(few, true, scene);
}

/// The same; where the card `stays` or gives back to the processor.
fn by_both(few: usize, stays: bool, scene: impl Fn(&mut Gl)) {
    const SIZE: u32 = 48;
    let w = || Wishes {
        newer: true,
        ..wishes()
    };
    let mut by_hand = Gl(Context::new(SIZE, SIZE, w()));
    by_hand.go("viewport", &[0.0, 0.0, SIZE as f64, SIZE as f64]);
    let mut by_card = Gl::new(SIZE, w());
    if !by_card.0.on_card() {
        return;
    }
    let [a, b] = [&mut by_hand, &mut by_card].map(|g| {
        scene(g);
        assert_eq!(g.0.take_error(), 0);
        g.screen();
        let mut out = vec![0; (SIZE * SIZE * 4) as usize];
        g.0.read_pixels([0, 0, SIZE as i32, SIZE as i32], (RGBA, BYTES), &mut out);
        out
    });
    assert_eq!(by_card.0.on_card(), stays, "whether the card went on");
    let first = &a[..4];
    assert!(a.chunks(4).any(|p| p != first), "nothing to see: {first:?}");
    let far: Vec<_> = (a.chunks(4).zip(b.chunks(4)).enumerate())
        .filter(|(_, (a, b))| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 4))
        .map(|(i, (a, b))| (i % SIZE as usize, i / SIZE as usize, a.to_vec(), b.to_vec()))
        .collect();
    assert!(
        far.len() <= few,
        "{} differ: {:?}",
        far.len(),
        &far[..far.len().min(6)]
    );
}

#[test]
fn both_look_into_cubes_and_deep_and_layered_textures() {
    both(30, |g| {
        g.texture(CUBE, LINEAR, LINEAR, 0x812f);
        for side in 0..6 {
            g.image(
                0x8515 + side,
                RGBA,
                [4, 4, 1],
                (RGBA, BYTES),
                Some(&noise(64, side)),
            );
        }
        g.whole("uniform samplerCube t;out vec4 o;", "vec2 p=v*6.0;vec3 q=vec3(fract(p)*2.0-1.0,0.6);o=texture(t,p.x>3.0?q:p.y>3.0?-q.yzx:q.zxy);");
        g.draw();
    });
    both(30, |g| {
        g.texture(DEEP, LINEAR, LINEAR, 0x2901);
        g.image(
            0x806f,
            0x8058,
            [5, 4, 3],
            (RGBA, BYTES),
            Some(&noise(240, 4)),
        );
        g.whole(
            "uniform sampler3D t;out vec4 o;",
            "o=texture(t,vec3(v*2.0,v.x+v.y));",
        );
        g.draw();
    });
    both(30, |g| {
        g.texture(LAYERS, 0x2703 as f64, NEAREST, 0x812f);
        g.go("texStorage", &[LAYERS, 3.0, 0x8058 as f64, 8.0, 8.0, 3.0]);
        g.0.tex_part(
            0x8c1a,
            0,
            [0; 3],
            [8, 8, 3],
            (RGBA, BYTES),
            &noise(768, 5),
            None,
        );
        g.go("generateMipmap", &[LAYERS]);
        g.whole("uniform sampler2DArray t;out vec4 o;", "o=v.y>0.5?texture(t,vec3(v.x*3.0,v.y,floor(v.x*3.0))):textureLod(t,vec3(v,1.0),v.x*2.0);");
        g.draw();
    });
}

#[test]
fn both_cast_shadows() {
    both(60, |g| {
        let d = g.texture(T, LINEAR, LINEAR, 0x812f);
        g.image(TEXTURE, 0x81a6, [32, 32, 1], (0x1902, 0x1405), None);
        g.go("texParameter", &[T, 0x884c as f64, 0x884e as f64]);
        g.go("texParameter", &[T, 0x884d as f64, 0x203 as f64]);
        g.frame(&[], Some(d));
        g.go("viewport", &[0.0, 0.0, 32.0, 32.0]);
        g.go("enable", &[DEPTH_TEST, 1.0]);
        g.go("clear", &[0x100 as f64]);
        g.go("enable", &[0x8037 as f64, 1.0]);
        g.go("polygonOffset", &[1.5, 4.0]);
        let p = g.program(PLAIN);
        g.give(
            p,
            "a",
            &[
                [-0.6, -0.7, -0.4, 1.0],
                [0.8, -0.2, 0.5, 1.0],
                [-0.1, 0.7, 0.1, 1.0],
            ],
        );
        g.give(p, "c", &[RED; 3]);
        g.draw();
        g.go("enable", &[0x8037 as f64, 0.0]);
        g.screen();
        g.go("viewport", &[0.0, 0.0, 48.0, 48.0]);
        g.go("enable", &[DEPTH_TEST, 0.0]);
        g.go("bindTexture", &[T, d]);
        g.whole(
            "uniform sampler2DShadow t;out vec4 o;",
            "o=vec4(texture(t,vec3(v,0.55)),textureLod(t,vec3(v,0.7),0.0),v.x,1.0);",
        );
        g.draw();
        // And as plain numbers.
        g.go("texParameter", &[T, 0x884c as f64, 0.0]);
        g.go("texParameter", &[T, 0x2801 as f64, NEAREST]);
        g.go("texParameter", &[T, 0x2800 as f64, NEAREST]);
        g.go("viewport", &[24.0, 0.0, 24.0, 24.0]);
        g.whole(
            "uniform sampler2D t;out vec4 o;",
            "o=vec4(texture(t,v).r,fract(texture(t,v).r*8.0),0.0,1.0);",
        );
        g.draw();
    });
}

#[test]
fn both_draw_large_numbers_and_to_several_goals() {
    both(10, |g| {
        let mut goals = Vec::new();
        for (kind, shape) in [(0x881a, FLOATS), (0x8814, FLOATS), (0x8058, BYTES)] {
            let t = g.texture(T, NEAREST, NEAREST, 0x812f);
            g.image(TEXTURE, kind, [48, 48, 1], (RGBA, shape), None);
            goals.push((t, T));
        }
        g.frame(&goals, None);
        g.go("clearBuffer", &[1.0, 0.0, 2.0, 3.0, 4.0, 1.0]);
        g.go("enable", &[BLEND, 1.0]);
        g.go("blendFuncSeparate", &[1.0; 4]);
        g.whole(
            "layout(location=0) out vec4 a;layout(location=1) out vec4 b;layout(location=2) out vec4 c;",
            "if(v.x+v.y>1.3)discard;a=vec4(v*40.0-20.0,3.0,1.0);b=vec4(0.25,v.y,-1.0,0.0);c=vec4(v,0.5,1.0);",
        );
        g.draw();
        g.go("enable", &[BLEND, 0.0]);
        g.screen();
        let p = g.whole(
            "uniform sampler2D a,b,c;out vec4 o;",
            "vec4 x=texture(a,v);o=v.y<0.33?x/(1.0+abs(x)):v.y<0.66?texture(b,v)/5.0:texture(c,v);o.a=1.0;",
        );
        for (i, n) in ["a", "b", "c"].into_iter().enumerate() {
            g.unit(i as u32);
            g.go("bindTexture", &[T, goals[i].0]);
            g.number(p, n, i as i32);
        }
        g.draw();
    });
}

#[test]
fn both_copy_between_smooth_and_plain_frames() {
    both(60, |g| {
        let f = g.go("createFramebuffer", &[]);
        g.go("bindFramebuffer", &[FRAMEBUFFER, f]);
        for (at, kind) in [(0x8ce0u32, 0x8058u32), (0x821a, 0x88f0)] {
            let r = g.go("createRenderbuffer", &[]);
            g.go("bindRenderbuffer", &[0x8d41 as f64, r]);
            g.go("renderbufferStorage", &[kind as f64, 4.0, 48.0, 48.0]);
            g.go("attach", &[FRAMEBUFFER, at as f64, 0.0, r, 0.0, 0.0, 0.0]);
        }
        g.go("clearColor", &[0.1, 0.2, 0.3, 1.0]);
        g.go("clear", &[0x4500 as f64]);
        g.go("enable", &[DEPTH_TEST, 1.0]);
        let p = g.program(PLAIN);
        g.give(
            p,
            "a",
            &[
                [-0.9, -0.7, -0.4, 1.0],
                [0.8, -0.2, 0.5, 1.0],
                [-0.1, 0.9, 0.1, 1.0],
            ],
        );
        g.give(p, "c", &[RED, GREEN, [0.0, 0.0, 1.0, 1.0]]);
        g.draw();
        g.go("bindFramebuffer", &[0x8ca9 as f64, 0.0]);
        g.go(
            "blitFramebuffer",
            &[
                0.0,
                0.0,
                48.0,
                48.0,
                0.0,
                0.0,
                48.0,
                48.0,
                0x4000 as f64,
                NEAREST,
            ],
        );
        // From the screen to a texture, and a part of it back.
        g.screen();
        g.go("enable", &[DEPTH_TEST, 0.0]);
        g.texture(T, LINEAR, LINEAR, 0x812f);
        g.image(
            TEXTURE,
            0x8058,
            [30, 30, 1],
            (RGBA, BYTES),
            Some(&noise(3600, 9)),
        );
        g.go(
            "copyTexSubImage",
            &[T, 0.0, 3.0, 4.0, 0.0, 10.0, 8.0, 20.0, 22.0],
        );
        g.0.tex_part(
            TEXTURE,
            0,
            [5, 6, 0],
            [4, 4, 1],
            (RGBA, BYTES),
            &noise(64, 2),
            None,
        );
        g.go("viewport", &[24.0, 24.0, 24.0, 24.0]);
        g.whole("uniform sampler2D t;out vec4 o;", "o=texture(t,v);");
        g.draw();
        g.go(
            "copyTexImage2D",
            &[T, 0.0, 0x1907 as f64, 20.0, 20.0, 16.0, 16.0],
        );
        g.go("viewport", &[0.0, 24.0, 20.0, 20.0]);
        g.draw();
    });
}

#[test]
fn both_know_bright_and_small_kinds_of_texture() {
    // Each kind, how it is given, and bytes a pixel.
    let kinds: [(u32, u32, u32, usize); 16] = [
        (0x8c43, RGBA, BYTES, 4),
        (0x8c41, 0x1907, BYTES, 3),
        (0x1909, 0x1909, BYTES, 1),
        (0x1906, 0x1906, BYTES, 1),
        (0x190a, 0x190a, BYTES, 2),
        (0x1907, 0x1907, BYTES, 3),
        (0x8d62, 0x1907, 0x8363, 2),
        (0x8056, RGBA, 0x8033, 2),
        (0x8057, RGBA, 0x8034, 2),
        (0x8229, 0x1903, BYTES, 1),
        (0x822b, 0x8227, BYTES, 2),
        (0x8f97, RGBA, 0x1400, 4),
        (0x8059, RGBA, 0x8368, 4),
        (0x8c3a, 0x1907, 0x8c3b, 4),
        (0x8c3d, 0x1907, 0x8c3e, 4),
        (0x881a, RGBA, 0x140b, 8),
    ];
    for (n, (kind, shape, ty, bytes)) in kinds.into_iter().enumerate() {
        both(60, |g| {
            g.texture(
                T,
                NEAREST,
                if n % 2 == 0 { LINEAR } else { NEAREST },
                0x8370,
            );
            let mut data = noise(8 * 8 * bytes, n as u32);
            if kind == 0x881a {
                // No infinities.
                data.iter_mut()
                    .skip(1)
                    .step_by(2)
                    .for_each(|b| *b = *b & 0x80 | 0x30 | *b & 15);
            }
            g.image(TEXTURE, kind, [8, 8, 1], (shape, ty), Some(&data));
            g.whole(
                "uniform sampler2D t;out vec4 o;",
                "o=texture(t,v*1.613)*0.7+0.1;",
            );
            g.draw();
        });
    }
    // Drawn to as light, not as numbers.
    both(10, |g| {
        let t = g.texture(T, NEAREST, NEAREST, 0x812f);
        g.image(TEXTURE, 0x8c43, [48, 48, 1], (RGBA, BYTES), None);
        g.frame(&[(t, T)], None);
        g.whole("out vec4 o;", "o=vec4(v,0.2,1.0);");
        g.draw();
        g.go("enable", &[BLEND, 1.0]);
        g.go("blendFuncSeparate", &[0x302 as f64, 0x303 as f64, 1.0, 1.0]);
        g.whole("out vec4 o;", "o=vec4(0.8,v.y,0.1,v.x);");
        g.draw();
        g.go("enable", &[BLEND, 0.0]);
        g.go("bindFramebuffer", &[0x8ca9 as f64, 0.0]);
        g.go(
            "blitFramebuffer",
            &[
                0.0,
                0.0,
                48.0,
                48.0,
                0.0,
                0.0,
                48.0,
                48.0,
                0x4000 as f64,
                NEAREST,
            ],
        );
    });
}

#[test]
fn both_read_blocks_and_matrices() {
    both(10, |g| {
        let p = g.whole(
            "layout(std140) uniform One{vec3 a;float b;mat3 m;vec2 l[3];};layout(std140) uniform Two{ivec4 n;bool on;} two;uniform mat2x3 q;uniform mat4 r;uniform float f[3];uniform bvec2 yes;out vec4 o;",
            "int i=int(v.x*2.99);vec3 c=m*vec3(v,1.0)*a+vec3(l[i],b);o=vec4(c*0.3+q*v*0.2,1.0);if(two.on)o.rg+=vec2(two.n.xw)*0.1;o.b+=f[i]+r[i][3];if(yes.y&&!yes.x)o.r*=0.5;",
        );
        let mut one = vec![0f32; 64 + 32];
        one[..4].copy_from_slice(&[0.5, 0.9, 0.7, 0.2]);
        for i in 0..3 {
            one[4 + i * 4..7 + i * 4].copy_from_slice(&[0.1 * i as f32, 0.4, 0.3 - 0.1 * i as f32]);
            one[16 + i * 4..18 + i * 4].copy_from_slice(&[0.2 * i as f32, 0.5 - 0.2 * i as f32]);
        }
        let mut bytes = as_bytes(&one);
        for (i, v) in [1i32, 2, 3, -2, 1].iter().enumerate() {
            bytes[256 + i * 4..260 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        let b = g.go("createBuffer", &[]);
        g.go("bindBuffer", &[0x8a11 as f64, b]);
        g.0.buffer_data(0x8a11, bytes.len(), Some(&bytes));
        for (n, name) in ["One", "Two"].into_iter().enumerate() {
            let at =
                g.0.blocks(p as u32)
                    .iter()
                    .position(|b| b.0 == name)
                    .unwrap();
            g.go("uniformBlockBinding", &[p, at as f64, 3.0 + n as f64]);
            g.go(
                "bindBufferRange",
                &[
                    0x8a11 as f64,
                    3.0 + n as f64,
                    b,
                    n as f64 * 256.0,
                    if n == 0 { 256.0 } else { 32.0 },
                ],
            );
        }
        g.floats(p, "q", 6, Some(false), &[0.1, 0.9, 0.3, 0.7, 0.2, 0.4]);
        let r: Vec<f32> = (0..16).map(|i| i as f32 / 40.0).collect();
        g.floats(p, "r", 16, Some(true), &r);
        g.floats(p, "f[0]", 1, None, &[0.0, 0.3, 0.1]);
        let at = g.0.uniform_location(p as u32, "yes");
        g.0.set_uniform(at, 2, true, None, &[0, 7]);
        g.draw();
        // Changed in place, for the next drawing.
        g.0.buffer_part(0x8a11, 0, &as_bytes(&[0.9, 0.1, 0.3]));
        g.go("viewport", &[0.0, 0.0, 24.0, 24.0]);
        g.draw();
    });
    both(20, |g| {
        // A matrix for each copy.
        let p = g.program([
            "#version 300 es\nin vec4 a;in mat4 m;in ivec2 w;flat out ivec2 f;out vec3 c;void main(){gl_Position=m*a;f=w+gl_InstanceID;c=a.xyz+0.5;}",
            "#version 300 es\nprecision highp float;flat in ivec2 f;in vec3 c;out vec4 o;void main(){o=vec4(c.xy,float(f.x&3)*0.25,float(f.y)*0.2);}",
        ]);
        g.give(
            p,
            "a",
            &[
                [-0.4, -0.4, 0.0, 1.0],
                [0.4, -0.4, 0.0, 1.0],
                [0.0, 0.4, 0.0, 1.0],
            ],
        );
        let mut all = Vec::new();
        for i in 0..3 {
            let (s, c) = (i as f32).sin_cos();
            all.extend([
                c,
                s,
                0.0,
                0.0,
                -s,
                c,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
                i as f32 * 0.4 - 0.4,
                0.1,
                0.0,
                1.0,
            ]);
        }
        let b = g.go("createBuffer", &[]);
        g.go("bindBuffer", &[ARRAY as f64, b]);
        g.0.buffer_data(ARRAY, 192, Some(&as_bytes(&all)));
        let at = g.0.attrib_location(p as u32, "m") as f64;
        for i in 0..4 {
            let i = i as f64;
            g.go("enableVertexAttribArray", &[at + i, 1.0]);
            g.go(
                "vertexAttribPointer",
                &[at + i, 4.0, FLOATS as f64, 0.0, 64.0, i * 16.0],
            );
            g.go("vertexAttribDivisor", &[at + i, 1.0]);
        }
        let b = g.go("createBuffer", &[]);
        g.go("bindBuffer", &[ARRAY as f64, b]);
        g.0.buffer_data(ARRAY, 6, Some(&[1, 2, 3, 0, 7, 3]));
        let at = g.0.attrib_location(p as u32, "w") as f64;
        g.go("enableVertexAttribArray", &[at, 1.0]);
        g.go(
            "vertexAttribPointer",
            &[at, 2.0, 0x1400 as f64, 0.0, 0.0, 0.0, 1.0],
        );
        g.go("drawArrays", &[TRIANGLES, 0.0, 3.0, 3.0]);
    });
}

#[test]
fn whole_numbers_in_textures_are_for_the_processor() {
    // What the card drew before is still there.
    by_both(10, false, |g| {
        g.go("clearColor", &[0.3, 0.1, 0.7, 1.0]);
        g.go("clear", &[0x4000 as f64]);
        g.whole("out vec4 o;", "if(v.y<0.8)discard;o=vec4(v,0.0,1.0);");
        g.draw();
        g.go("scissor", &[0.0, 0.0, 48.0, 30.0]);
        g.go("enable", &[0xc11 as f64, 1.0]);
        let t = g.texture(T, NEAREST, NEAREST, 0x812f);
        g.image(
            TEXTURE,
            0x8d7c,
            [8, 8, 1],
            (0x8d99, BYTES),
            Some(&noise(256, 3)),
        );
        let far = g.texture(T, NEAREST, NEAREST, 0x812f);
        g.image(TEXTURE, 0x8d82, [48, 48, 1], (0x8d99, 0x1404), None);
        g.go("bindTexture", &[T, t]);
        g.frame(&[(far, T)], None);
        g.go("clearBuffer", &[0.0, 1.0, -7.0, 1.0, 2.0, 3.0]);
        let p = g.whole(
            "uniform usampler2D t;out ivec4 o;",
            "uvec4 c=texelFetch(t,ivec2(v*8.0),0);ivec2 s=textureSize(t,0);if(v.y>0.8)discard;o=ivec4(int(c.r>>2)-s.x,int(c.g^c.b),int(c.b%7u)*-3/2,floatBitsToInt(v.x)>>20);",
        );
        g.number(p, "t", 0);
        g.draw();
        g.screen();
        g.go("bindTexture", &[T, far]);
        g.whole(
            "uniform isampler2D t;out vec4 o;",
            "ivec4 c=texture(t,v);o=vec4(float(c.r)/64.0+0.2,float(c.g)/255.0,float(-c.b)/9.0,float(c.a-900)/200.0);uint h=uint(c.g)*2654435761u;o.a=float(h>>24)/255.0;o.b+=unpackHalf2x16(packHalf2x16(v)).y*0.2;",
        );
        g.draw();
    });
}

#[test]
fn both_choose_the_same_size_of_a_texture() {
    both(60, |g| {
        g.texture(T, 0x2703 as f64, LINEAR, 0x2901);
        g.image(
            TEXTURE,
            0x8058,
            [16, 16, 1],
            (RGBA, BYTES),
            Some(&noise(1024, 8)),
        );
        g.go("generateMipmap", &[T]);
        g.go("texParameter", &[T, 0x813b as f64, 2.5]);
        let s = g.go("createSampler", &[]);
        for (n, v) in [
            (0x2801, 0x2701),
            (0x2800, 0x2600),
            (0x2802, 0x8370),
            (0x2803, 0x812f),
        ] {
            g.go("samplerParameter", &[s, n as f64, v as f64]);
        }
        g.unit(1);
        let t = g.texture(T, LINEAR, LINEAR, 0x2901);
        g.image(
            TEXTURE,
            0x8058,
            [16, 16, 1],
            (RGBA, BYTES),
            Some(&noise(1024, 8)),
        );
        g.go("generateMipmap", &[T]);
        g.go("bindTexture", &[T, t]);
        g.go("bindSampler", &[1.0, s]);
        let p = g.whole(
            "uniform sampler2D t,u;out vec4 o;",
            "vec2 q=v*vec2(3.0,1.5);vec4 a=texture(t,q*2.0);vec4 b=textureGrad(t,q,vec2(0.1,0.0),vec2(0.0,0.2));vec4 c=textureOffset(u,v*2.017,ivec2(1,-2));vec4 d=textureProj(t,vec3(v,1.0+v.x));o=v.x<0.5?(v.y<0.5?a:b):(v.y<0.5?c:d);o.a=clamp(length(vec2(dFdx(q.x),dFdy(q.y)))*4.0+fwidth(v.x),0.0,1.0);",
        );
        g.number(p, "u", 1);
        g.draw();
    });
    // Only some of the sizes.
    both(60, |g| {
        g.texture(T, 0x2702 as f64, NEAREST, 0x812f);
        g.image(
            TEXTURE,
            0x8058,
            [16, 16, 1],
            (RGBA, BYTES),
            Some(&noise(1024, 6)),
        );
        g.go("generateMipmap", &[T]);
        g.go("texParameter", &[T, 0x813c as f64, 1.0]);
        g.go("texParameter", &[T, 0x813d as f64, 2.0]);
        g.whole(
            "uniform sampler2D t;out vec4 o;",
            "o=textureLod(t,v,v.y*4.0-0.5);",
        );
        g.draw();
    });
}

#[test]
fn both_keep_depths_that_shaders_give() {
    both(20, |g| {
        g.go("clear", &[0x4500 as f64]);
        g.go("enable", &[DEPTH_TEST, 1.0]);
        g.whole("out vec4 o;", "gl_FragDepth=v.x;o=vec4(1.0,v.y,0.0,1.0);");
        g.draw();
        g.go("depthRange", &[0.2, 0.7]);
        g.go("depthFunc", &[0x203 as f64]);
        let p = g.program(PLAIN);
        g.give(
            p,
            "a",
            &[
                [-0.9, -0.9, -0.9, 1.0],
                [0.9, -0.5, 0.9, 1.0],
                [0.0, 0.9, 0.0, 1.0],
            ],
        );
        g.give(p, "c", &[[0.0, 0.3, 1.0, 1.0]; 3]);
        g.draw();
        g.go("depthRange", &[0.0, 1.0]);
        g.go("scissor", &[4.0, 4.0, 12.0, 9.0]);
        g.go("enable", &[0xc11 as f64, 1.0]);
        g.go("clearColor", &[0.2, 0.7, 0.4, 0.5]);
        g.go("colorMask", &[1.0, 0.0, 1.0, 1.0]);
        g.go("clear", &[0x4000 as f64]);
    });
}
