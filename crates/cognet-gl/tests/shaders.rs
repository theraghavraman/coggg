//! Shaders, compiled and run for 64 pixels, against what they should give.

use cognet_gl::exec::{run, Patience};
use cognet_gl::ir::{Column, N};
use cognet_gl::{compile, Stage};

/// The colour a fragment shader gives where `x` is 0, 1, 2 … 63.
fn colors(text: &str) -> Vec<[f32; 4]> {
    let code = compile(text, Stage::Fragment).unwrap_or_else(|e| panic!("{e:?}\n{text}"));
    let mut r: Vec<Column> = vec![[0; N]; code.columns];
    for (c, v) in r.iter_mut().zip(&code.consts) {
        *c = [*v; N];
    }
    // Uniforms count from 1 in the order they are declared.
    for (u, at) in &code.uniform_cols {
        let whole = code.uniforms.iter().rev().find(|x| x.at <= *u);
        let int = whole.is_some_and(|u| u.ty.to_string().contains("int"));
        let v = u + 1;
        r[*at as usize] = [if int { v } else { (v as f32).to_bits() }; N];
    }
    let mut left = Patience::new();
    run(&code.before, &code, &mut r, &[], &mut left);
    for i in &code.inputs {
        let int = i.ty.to_string().contains("int");
        r[i.cols[0] as usize] =
            std::array::from_fn(|k| if int { k as u32 } else { (k as f32).to_bits() });
    }
    run(&code.ops, &code, &mut r, &[], &mut left);
    let killed = code.killed.map(|k| r[k as usize]);
    let o = &code.outputs[0].cols;
    (0..N)
        .map(|i| {
            if killed.is_some_and(|k| k[i] != 0) {
                return [-1.0; 4];
            }
            std::array::from_fn(|k| o.get(k).map_or(0.0, |c| f32::from_bits(r[*c as usize][i])))
        })
        .collect()
}

#[track_caller]
fn check(body: &str, want: impl Fn(f32) -> [f32; 4]) {
    let text = if body.contains("void main") {
        body.to_string()
    } else {
        format!("precision mediump float; varying float x;\nvoid main() {{ {body} }}")
    };
    for (i, c) in colors(&text).into_iter().enumerate() {
        let w = want(i as f32);
        let near = c
            .iter()
            .zip(w)
            .all(|(a, b)| (a - b).abs() <= 1e-4 * b.abs().max(1.0));
        assert!(near, "x = {i}: {c:?}, not {w:?}\n{body}");
    }
}

fn b(v: bool) -> f32 {
    v as u32 as f32
}

#[test]
fn sums_and_vectors() {
    check(
        "gl_FragColor = vec4(x, x + 1.0, x * 2.0 - 1.0, x / 4.0);",
        |x| [x, x + 1.0, x * 2.0 - 1.0, x / 4.0],
    );
    check("vec3 a = vec3(1.0, x, 3.0); a.zx += 2.0; a.y *= a.x; gl_FragColor = vec4(a.bgr, dot(a, a.yyy));", |x| {
        let (r, g, z) = (3.0, x * 3.0, 5.0);
        [z, g, r, (r + g + z) * g]
    });
    check("mat3 m = mat3(1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, x); vec3 v = m * vec3(1.0, 0.5, 2.0); vec3 w = vec3(1.0, 0.5, 2.0) * m; gl_FragColor = vec4(v.xz, w.y, m[1][2]);", |x| {
        [1.0 + 2.0 + 14.0, 3.0 + 3.0 + 2.0 * x, 4.0 + 2.5 + 12.0, 6.0]
    });
    check(
        "mat2 a = mat2(x, 1.0, 2.0, 3.0); mat2 b = a * a; gl_FragColor = vec4(b[0], b[1]);",
        |x| [x * x + 2.0, x + 3.0, 2.0 * x + 6.0, 11.0],
    );
    check(
        "gl_FragColor = vec4(normalize(vec3(3.0, 0.0, 4.0)), length(vec2(x, x)));",
        |x| [0.6, 0.0, 0.8, x * 2f32.sqrt()],
    );
    check(
        "gl_FragColor = vec4(mod(x, 7.0), fract(x * 0.3), clamp(x, 5.0, 9.0), mix(1.0, 3.0, x));",
        |x| [x % 7.0, (x * 0.3).fract(), x.clamp(5.0, 9.0), 1.0 + 2.0 * x],
    );
    check("gl_FragColor = vec4(smoothstep(10.0, 20.0, x), step(5.0, x), sign(x - 3.0), float(int(x) / 3));", |x| {
        let t = ((x - 10.0) / 10.0).clamp(0.0, 1.0);
        [t * t * (3.0 - 2.0 * t), b(x >= 5.0), (x - 3.0).signum() * b(x != 3.0), (x / 3.0).floor()]
    });
    check("gl_FragColor = vec4(cross(vec3(1, 2, x), vec3(3, 4, 5)), reflect(vec2(1, x), vec2(0, 1)).y);", |x| {
        [10.0 - 4.0 * x, 3.0 * x - 5.0, -2.0, -x]
    });
    check(
        "bvec3 c = lessThan(vec3(x), vec3(3, 10, 70)); gl_FragColor = vec4(c, any(c) && !all(c));",
        |x| [b(x < 3.0), b(x < 10.0), b(x < 70.0), b(x >= 3.0)],
    );
}

#[test]
fn some_go_one_way_and_some_another() {
    check("float a = 1.0; if (x < 10.0) a = x; else if (x > 50.0) { a = 2.0 * x; } gl_FragColor = vec4(a);", |x| {
        [if x < 10.0 { x } else if x > 50.0 { 2.0 * x } else { 1.0 }; 4]
    });
    check("float s = 0.0; for (int i = 0; i < 10; i++) { if (float(i) > x) break; if (i == 3) continue; s += float(i); } gl_FragColor = vec4(s);", |x| {
        [(0..10).filter(|i| *i as f32 <= x && *i != 3).sum::<i32>() as f32; 4]
    });
    check("float s = 0.0, k = x; while (k > 0.5) { k *= 0.5; s += 1.0; if (s > 4.0) { s = 100.0; break; } } gl_FragColor = vec4(s, k, 0, 0);", |x| {
        let (mut s, mut k) = (0.0, x);
        while k > 0.5 {
            k *= 0.5;
            s += 1.0;
            if s > 4.0 {
                s = 100.0;
                break;
            }
        }
        [s, k, 0.0, 0.0]
    });
    check("precision highp float; varying float x; float f(float v) { if (v < 5.0) return -1.0; for (int i = 0; i < 100; i++) { v -= 7.0; if (v < 0.0) return float(i); } return 1000.0; } void main() { gl_FragColor = vec4(f(x), f(x * 100.0), f(1.0), x); if (x > 60.0) discard; }", |x| {
        if x > 60.0 {
            return [-1.0; 4];
        }
        let f = |mut v: f32| {
            if v < 5.0 {
                return -1.0;
            }
            for i in 0..100 {
                v -= 7.0;
                if v < 0.0 {
                    return i as f32;
                }
            }
            1000.0
        };
        [f(x), f(x * 100.0), f(1.0), x]
    });
    check("float a = 0.0, b = 1.0; for (int i = 0; i < 1000; i++) { if (float(i) >= x) break; float t = a; a = b; b = t + 0.001 * b; } gl_FragColor = vec4(a, b, 0, 0);", |x| {
        let (mut a, mut b) = (0.0f32, 1.0f32);
        for _ in 0..x as i32 {
            (a, b) = (b, a + 0.001 * b);
        }
        [a, b, 0.0, 0.0]
    });
    check("float n = 0.0; bool c = x > 3.0 && (n++ > -1.0); gl_FragColor = vec4(n, c, x > 9.0 ? x : -x, 0);", |x| {
        [b(x > 3.0), b(x > 3.0), if x > 9.0 { x } else { -x }, 0.0]
    });
    // Loops in loops, with what is known only while it runs.
    check("float s = 0.0; int n = int(x); for (int i = 0; i < n; i++) { int j = i; do { s += 1.0; j--; if (j == 5) break; } while (j > 0); } gl_FragColor = vec4(s);", |x| {
        let mut s = 0.0;
        for i in 0..x as i32 {
            let mut j = i;
            loop {
                s += 1.0;
                j -= 1;
                if j == 5 || j <= 0 {
                    break;
                }
            }
        }
        [s; 4]
    });
}

#[test]
fn arrays_structures_and_functions() {
    check("float a[4]; for (int i = 0; i < 4; i++) a[i] = float(i * i); int k = int(mod(x, 4.0)); a[k] += 100.0; gl_FragColor = vec4(a[0], a[1], a[k], a[3]);", |x| {
        let k = x as usize % 4;
        let mut a = [0.0, 1.0, 4.0, 9.0];
        a[k] += 100.0;
        [a[0], a[1], a[k], a[3]]
    });
    check("precision mediump float; varying float x; struct L { vec3 c; float d; }; struct M { L l[2]; mat2 m; }; uniform M u; uniform vec4 w[3];
        L make(float d) { L l = L(vec3(d), 2.0 * d); l.c.y = 7.0; return l; }
        void swap(inout float a, inout float b, out float c) { float t = a; a = b; b = t; c = a + b; }
        void main() { L l = make(x); float p = x, q = 2.0, r; swap(p, q, r); int i = int(mod(x, 3.0));
          gl_FragColor = vec4(l.c.y + l.d, u.l[1].d + p, w[i].z + q, r + u.m[1].x); }", |x| {
        let i = x as i32 % 3;
        [7.0 + 2.0 * x, 8.0 + 2.0, (13 + i * 4 + 2) as f32 + x, x + 2.0 + 11.0]
    });
    check("precision mediump float; varying float x; float g; float add(float a) { g += a; return g; } float add(vec2 a) { return add(a.x) + add(a.y); }
        void main() { g = 1.0; float r = add(vec2(x, 2.0)); gl_FragColor = vec4(g, r, 0, 0); }", |x| [x + 3.0, 2.0 * x + 4.0, 0.0, 0.0]);
}

#[test]
fn the_newer_language() {
    check("#version 300 es
        precision highp float; in float x; layout(location = 0) out vec4 o; const int N = 3; const float T[N] = float[N](5.0, 6.0, 7.0);
        void main() { int i = int(x); uint u = uint(i) * 3u; int s = 0;
          switch (i % 5) { case 0: s = 1; case 1: s += 10; break; case 2: s = 3; break; default: s = 9; }
          o = vec4(T[i % N], float((u >> 1u) ^ 5u), float(s), float(~i & 0xF) + float(T.length())); }", |x| {
        let i = x as i32;
        let s = match i % 5 {
            0 => 11,
            1 => 10,
            2 => 3,
            _ => 9,
        };
        [5.0 + (i % 3) as f32, (((i * 3) >> 1) ^ 5) as f32, s as f32, ((!i & 15) + 3) as f32]
    });
    check("#version 300 es
        precision highp float; flat in int x; out vec4 o;
        void main() { mat3 m = mat3(2, 0, 1, 0, 3, 0, 1, 0, float(x) + 1.0); mat3 i = inverse(m) * m; vec2 f; vec2 g = modf(vec2(float(x) * 0.25, -1.5), f);
          o = vec4(i[0][0] + i[1][1] + i[2][2] + i[2][0], determinant(m), g.x + f.y, floatBitsToInt(1.0) == 0x3f800000); }", |x| {
        [if x == 0.0 { 3.0 } else { 3.0 }, 2.0 * 3.0 * (x + 1.0) - 3.0, (x * 0.25).fract() - 1.0, 1.0]
    });
    let t = "#version 300 es\nprecision highp float; out vec4 o; layout(std140) uniform A { float a; vec3 b; mat3 c; float d[2]; } inst; uniform B { vec2 e; vec2 f; }; void main() { o = vec4(inst.b, f.y); }";
    let code = compile(t, Stage::Fragment).unwrap();
    let at: Vec<_> = code
        .uniforms
        .iter()
        .map(|u| (u.name.as_str(), u.block.unwrap().0, u.block.unwrap().1))
        .collect();
    assert_eq!(
        at,
        [
            ("A.a", 0, 0),
            ("A.b", 0, 16),
            ("A.c", 0, 32),
            ("A.d", 0, 80),
            ("e", 1, 0),
            ("f", 1, 8)
        ]
    );
    assert_eq!((code.blocks[0].size, code.blocks[1].size), (112, 16));
}

#[test]
fn what_is_wrong_is_said() {
    for (text, line, what) in [
        ("void main() {\n x = 1.0; }", 2, "'x' : undeclared"),
        (
            "void main() { gl_FragColor = vec3(1); }",
            1,
            "cannot convert from 'vec3' to 'vec4'",
        ),
        (
            "void main() { float a = 1; }",
            1,
            "cannot convert from 'int' to 'float'",
        ),
        (
            "uniform float u;\nvoid main() {\n\n u = 1.0; }",
            4,
            "l-value",
        ),
        ("void main() { foo(1.0); }", 1, "'foo' : no matching"),
        ("void main() { float a = 1.0 + ; }", 1, "syntax error"),
        (
            "float f(float a) { return f(a); } void main() { gl_FragColor = vec4(f(1.0)); }",
            1,
            "recursive",
        ),
        ("float x;", 0, "'main'"),
    ] {
        let e = compile(text, Stage::Fragment).unwrap_err();
        assert!(e.line == line && e.what.contains(what), "{text}: {e:?}");
    }
}
