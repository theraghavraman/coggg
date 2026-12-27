//! A compiled shader as text in WGSL, the language graphics cards' drivers
//! are reached through (4.3). Every column of the steps becomes a variable
//! of 32 bits; what the processor does for 64 at once the card does for one.

use crate::card::Taste;
use crate::ir::*;
use crate::ty::Dim;
use std::fmt::Write;

/// Numbers in front of the uniforms: how the view lies in the target (four
/// floats), then the size of a pixel in it (two floats), the first corner,
/// and a zero.
pub const AHEAD: u32 = 8;

/// Most rounds of a loop for one pixel.
const MOST_ROUNDS: u32 = 1 << 16;

/// A texture as a shader sees it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Eye {
    pub unit: usize,
    pub dim: Dim,
    /// The number of its place, and as what it is read; none if there is
    /// nothing.
    pub seen: Option<(u32, Taste)>,
}

/// Where what goes from corners to pixels is: smooth values four by four,
/// then those that are the same all over a triangle.
pub fn places(flat: &[bool]) -> (Vec<(usize, usize)>, usize, usize) {
    let smooth = flat.iter().filter(|f| !**f).count().div_ceil(4);
    let (mut a, mut b) = (0, 0);
    let at = |f: &bool| {
        let (n, from) = if *f { (&mut b, smooth) } else { (&mut a, 0) };
        *n += 1;
        (from + (*n - 1) / 4, (*n - 1) % 4)
    };
    let all: Vec<_> = flat.iter().map(at).collect();
    let flats = flat.iter().filter(|f| **f).count().div_ceil(4);
    (all, smooth, flats)
}

const XYZW: [char; 4] = ['x', 'y', 'z', 'w'];

const HELP: &str = "
fn fmod(x: f32, y: f32) -> f32 { return x - y * floor(x / y); }
fn fpow(x: f32, y: f32) -> f32 { if (x == 0.0 && y > 0.0) { return 0.0; } return exp2(y * log2(x)); }
fn yes(b: bool) -> u32 { return select(0u, 0xffffffffu, b); }
fn idiv(a: i32, b: i32) -> u32 { if (b == 0) { return 0u; } if (b == -1) { return u32(0) - bitcast<u32>(a); } return bitcast<u32>(a / b); }
fn irem(a: i32, b: i32) -> u32 { if (b == 0 || b == -1) { return 0u; } return bitcast<u32>(a - (a / b) * b); }
fn udiv(a: u32, b: u32) -> u32 { if (b == 0u) { return 0u; } return a / b; }
fn urem(a: u32, b: u32) -> u32 { if (b == 0u) { return 0u; } return a % b; }
fn shl(a: u32, b: u32) -> u32 { return a << (b & 31u); }
fn ishr(a: i32, b: u32) -> u32 { return bitcast<u32>(a >> (b & 31u)); }
fn ushr(a: u32, b: u32) -> u32 { return a >> (b & 31u); }
fn ftou(x: f32) -> u32 { if (x < 0.0) { return bitcast<u32>(i32(x)); } return u32(x); }
fn at(i: u32) -> u32 { return U.v[i >> 2u][i & 3u]; }
fn nth(i: u32, last: i32) -> u32 { return u32(clamp(bitcast<i32>(i), 0, last)); }
";

struct Text<'a> {
    code: &'a Code,
    out: String,
    eyes: &'a [Eye],
    /// Which eye each texture call has.
    calls: &'a [usize],
    vertex: bool,
    loops: Vec<(usize, usize)>,
    rounds: u32,
}

/// The number of a uniform's column among the uniforms.
fn uniform(code: &Code, c: Col) -> Option<u32> {
    let (c, from) = (c as usize, code.consts.len());
    (c >= from && c < code.settled).then(|| (c - from) as u32 + AHEAD)
}

impl Text<'_> {
    fn bits(&self, c: Col) -> String {
        if let Some(v) = self.code.consts.get(c as usize) {
            return format!("{v}u");
        }
        match uniform(self.code, c) {
            Some(i) => format!("U.v[{}].{}", i / 4, XYZW[i as usize % 4]),
            None => format!("c{c}"),
        }
    }

    fn float(&self, c: Col) -> String {
        match self.code.consts.get(c as usize) {
            Some(v) if f32::from_bits(*v).is_finite() => {
                format!("({:?}f)", f32::from_bits(*v))
            }
            // Not known before the shader runs, or it isn't taken.
            Some(v) => format!("bitcast<f32>(U.v[1].w | {v}u)"),
            None => format!("bitcast<f32>({})", self.bits(c)),
        }
    }

    fn whole(&self, c: Col) -> String {
        format!("bitcast<i32>({})", self.bits(c))
    }

    fn block(&mut self, mut at: usize, end: usize, within: usize) {
        while at < end {
            let top = self.loops.iter().copied();
            let top = top.filter(|(from, to)| *from == at && *to < within);
            if let Some((_, to)) = top.max_by_key(|l| l.1) {
                self.rounds += 1;
                let n = self.rounds;
                let _ = writeln!(
                    self.out,
                    "var n{n} = 0u; loop {{ n{n}++; if (n{n} > {MOST_ROUNDS}u) {{ break; }}"
                );
                self.block(at, to, to);
                self.out.push_str("}\n");
                at = to + 1;
                continue;
            }
            let o = self.code.ops[at];
            if o.k == K::JumpNone {
                let (m, to) = (self.bits(o.a), o.b as usize);
                if to > within {
                    let _ = writeln!(self.out, "if ({m} == 0u) {{ break; }}");
                    at += 1;
                } else {
                    let _ = writeln!(self.out, "if ({m} != 0u) {{");
                    self.block(at + 1, to, within);
                    self.out.push_str("}\n");
                    at = to;
                }
                continue;
            }
            self.step(o);
            at += 1;
        }
    }

    fn step(&mut self, o: Op) {
        use K::*;
        let f = |c| self.float(c);
        let (u, i) = (|c| self.bits(c), |c| self.whole(c));
        let two = |s: &str| format!("bitcast<u32>({} {s} {})", f(o.a), f(o.b));
        let one = |s: &str| format!("bitcast<u32>({s}({}))", f(o.a));
        let test = |s: &str| format!("yes({} {s} {})", f(o.a), f(o.b));
        let whole = |s: &str| format!("({} {s} {})", u(o.a), u(o.b));
        let signed = |s: &str| format!("bitcast<u32>({s}({}, {}))", i(o.a), i(o.b));
        let v = match o.k {
            Jump | JumpNone | Label => return,
            Tex => {
                let t = self.texture(o.a as usize);
                self.out.push_str(&t);
                return;
            }
            Load => {
                let (made, v) = self.load(o.a as usize, o.b);
                let _ = writeln!(self.out, "{{ {made} c{} = {v}; }}", o.d);
                return;
            }
            Mov => u(o.a),
            Sel => format!("(({0} & {1}) | (~{0} & {2}))", u(o.a), u(o.b), u(o.c)),
            FAdd => two("+"),
            FSub => two("-"),
            FMul => two("*"),
            FDiv => two("/"),
            FMin => format!("bitcast<u32>(min({}, {}))", f(o.a), f(o.b)),
            FMax => format!("bitcast<u32>(max({}, {}))", f(o.a), f(o.b)),
            FMod => format!("bitcast<u32>(fmod({}, {}))", f(o.a), f(o.b)),
            FPow => format!("bitcast<u32>(fpow({}, {}))", f(o.a), f(o.b)),
            FAtan2 => format!("bitcast<u32>(atan2({}, {}))", f(o.a), f(o.b)),
            FMadd => format!("bitcast<u32>({} * {} + {})", f(o.a), f(o.b), f(o.c)),
            FMsub => format!("bitcast<u32>({} * {} - {})", f(o.a), f(o.b), f(o.c)),
            FNmadd => format!("bitcast<u32>({2} - {0} * {1})", f(o.a), f(o.b), f(o.c)),
            FNeg => format!("({} ^ 0x80000000u)", u(o.a)),
            FAbs => format!("({} & 0x7fffffffu)", u(o.a)),
            FSign => one("sign"),
            FFloor => one("floor"),
            FCeil => one("ceil"),
            FTrunc => one("trunc"),
            FRound => one("round"),
            FSqrt => one("sqrt"),
            FInvSqrt => one("inverseSqrt"),
            FExp2 => one("exp2"),
            FLog2 => one("log2"),
            FSin => one("sin"),
            FCos => one("cos"),
            FTan => one("tan"),
            FAsin => one("asin"),
            FAcos => one("acos"),
            FAtan => one("atan"),
            FEq => test("=="),
            FNe => test("!="),
            FLt => test("<"),
            FLe => test("<="),
            IAdd => whole("+"),
            ISub => whole("-"),
            IMul => whole("*"),
            IDiv => format!("idiv({}, {})", i(o.a), i(o.b)),
            IRem => format!("irem({}, {})", i(o.a), i(o.b)),
            UDiv => format!("udiv({}, {})", u(o.a), u(o.b)),
            URem => format!("urem({}, {})", u(o.a), u(o.b)),
            IMin => signed("min"),
            IMax => signed("max"),
            UMin => format!("min({}, {})", u(o.a), u(o.b)),
            UMax => format!("max({}, {})", u(o.a), u(o.b)),
            IEq => format!("yes({} == {})", u(o.a), u(o.b)),
            INe => format!("yes({} != {})", u(o.a), u(o.b)),
            ILt => format!("yes({} < {})", i(o.a), i(o.b)),
            ILe => format!("yes({} <= {})", i(o.a), i(o.b)),
            ULt => format!("yes({} < {})", u(o.a), u(o.b)),
            ULe => format!("yes({} <= {})", u(o.a), u(o.b)),
            And => whole("&"),
            Or => whole("|"),
            Xor => whole("^"),
            AndNot => format!("({} & ~{})", u(o.a), u(o.b)),
            Shl => format!("shl({}, {})", u(o.a), u(o.b)),
            IShr => format!("ishr({}, {})", i(o.a), u(o.b)),
            UShr => format!("ushr({}, {})", u(o.a), u(o.b)),
            FToI => format!("bitcast<u32>(i32({}))", f(o.a)),
            FToU => format!("ftou({})", f(o.a)),
            IToF => format!("bitcast<u32>(f32({}))", i(o.a)),
            UToF => format!("bitcast<u32>(f32({}))", u(o.a)),
            ToHalf => format!("(pack2x16float(vec2<f32>({}, 0.0)) & 0xffffu)", f(o.a)),
            OfHalf => format!("bitcast<u32>(unpack2x16float({}).x)", u(o.a)),
            DxF if self.vertex => "0u".into(),
            DyF if self.vertex => "0u".into(),
            DxF => one("dpdx"),
            DyF => one("dpdy"),
        };
        let _ = writeln!(self.out, "c{} = {v};", o.d);
    }

    /// One of a table.
    fn load(&self, table: usize, which: Col) -> (String, String) {
        let t = &self.code.tables[table];
        let nth = format!("nth({}, {})", self.bits(which), t.len() as i32 - 1);
        // Uniforms at the same distance from each other.
        let all: Option<Vec<u32>> = t.iter().map(|c| uniform(self.code, *c)).collect();
        if let Some(all) = all.filter(|a| a.len() > 1 && a[1] > a[0]) {
            let step = all[1] - all[0];
            if all.windows(2).all(|w| w[1].wrapping_sub(w[0]) == step) {
                let v = format!("at({}u + {nth} * {step}u)", all[0]);
                return (String::new(), v);
            }
        }
        let all: Vec<String> = t.iter().map(|c| self.bits(*c)).collect();
        let made = format!("var t = array<u32, {}>({});", t.len(), all.join(", "));
        (made, format!("t[{nth}]"))
    }

    fn texture(&self, call: usize) -> String {
        let t = &self.code.tex[call];
        let eye = self.eyes[self.calls[call]];
        let mut s = String::from("{ ");
        let give = |s: &mut String, v: [String; 4]| {
            for (d, v) in t.d.iter().zip(v) {
                if *d != NOBODY {
                    let _ = write!(s, "c{d} = {v}; ");
                }
            }
            s.push_str("}\n");
        };
        let one = || "1065353216u".to_string();
        let none = || "0u".to_string();
        let Some((n, taste)) = eye.seen else {
            give(&mut s, [none(), none(), none(), one()]);
            return s;
        };
        let texel = |s: &mut String, e: String| {
            let _ = write!(s, "let r = {e}; ");
            match taste {
                Taste::Depth | Taste::Compare => {
                    give(s, ["bitcast<u32>(r)".into(), none(), none(), one()])
                }
                Taste::Whole => give(s, XYZW.map(|k| format!("r.{k}"))),
                _ => give(s, XYZW.map(|k| format!("bitcast<u32>(r.{k})"))),
            }
        };
        let deep = matches!(taste, Taste::Depth | Taste::Compare);
        let [x, y, z] = t.coords;
        let o = t.offset;
        match t.lod {
            Lod::Size(l) => {
                let _ = write!(s, "let q = textureDimensions(T{n}, {}); ", self.bits(l));
                let third = match t.dim {
                    Dim::D3 => "q.z".into(),
                    Dim::Array => format!("textureNumLayers(T{n})"),
                    _ => "1u".to_string(),
                };
                give(&mut s, ["q.x".into(), "q.y".into(), third, none()]);
            }
            Lod::Fetch(l) => {
                let (a, b, c) = (self.whole(x), self.whole(y), self.whole(z));
                let place = match t.dim {
                    Dim::D3 => format!("vec3<i32>({a} + {}, {b} + {}, {c} + {})", o[0], o[1], o[2]),
                    Dim::Array => format!("vec2<i32>({a} + {}, {b} + {}), {c}", o[0], o[1]),
                    _ => format!("vec2<i32>({a} + {}, {b} + {})", o[0], o[1]),
                };
                let e = format!("textureLoad(T{n}, {place}, {})", self.whole(l));
                texel(&mut s, e);
            }
            lod => {
                let (a, b, c) = (self.float(x), self.float(y), self.float(z));
                let place = match t.dim {
                    Dim::D2 => format!("vec2<f32>({a}, {b})"),
                    Dim::Array => format!("vec2<f32>({a}, {b}), i32(round({c}))"),
                    _ => format!("vec3<f32>({a}, {b}, {c})"),
                };
                let offset = match t.dim {
                    _ if o == [0; 3] => String::new(),
                    Dim::Cube => String::new(),
                    Dim::D3 => format!(", vec3<i32>({}, {}, {})", o[0], o[1], o[2]),
                    _ => format!(", vec2<i32>({}, {})", o[0], o[1]),
                };
                let wide = |g: &[Col]| {
                    let v: Vec<String> = g.iter().map(|c| self.float(*c)).collect();
                    if matches!(t.dim, Dim::D2 | Dim::Array) {
                        format!("vec2<f32>({}, {})", v[0], v[1])
                    } else {
                        format!("vec3<f32>({}, {}, {})", v[0], v[1], v[2])
                    }
                };
                let e = if taste == Taste::Compare {
                    let r = t.compare.map_or("0.0".into(), |c| self.float(c));
                    format!("textureSampleCompareLevel(T{n}, S{n}, {place}, {r}{offset})")
                } else if deep {
                    format!("textureSampleLevel(T{n}, S{n}, {place}, 0{offset})")
                } else {
                    match lod {
                        Lod::At(l) => format!(
                            "textureSampleLevel(T{n}, S{n}, {place}, {}{offset})",
                            self.float(l)
                        ),
                        Lod::Grad(g) => format!(
                            "textureSampleGrad(T{n}, S{n}, {place}, {}, {}{offset})",
                            wide(&g[..3]),
                            wide(&g[3..])
                        ),
                        _ if self.vertex => {
                            format!("textureSampleLevel(T{n}, S{n}, {place}, 0.0{offset})")
                        }
                        Lod::Auto(Some(b)) => format!(
                            "textureSampleBias(T{n}, S{n}, {place}, clamp({}, -15.99, 15.99){offset})",
                            self.float(b)
                        ),
                        _ => format!("textureSample(T{n}, S{n}, {place}{offset})"),
                    }
                };
                texel(&mut s, e);
            }
        }
        s
    }

    /// What is in front of the function: uniforms and pictures.
    fn head(&self) -> String {
        let n = (self.code.settled - self.code.consts.len()) as u32 + AHEAD;
        let mut s = format!(
            "struct Uniforms {{ v: array<vec4<u32>, {}> }};\n@group(0) @binding({}) var<uniform> U: Uniforms;\n",
            n.div_ceil(4),
            !self.vertex as u32
        );
        for e in self.eyes {
            let Some((n, taste)) = e.seen else { continue };
            let shape = match e.dim {
                Dim::D2 => "2d",
                Dim::Cube => "cube",
                Dim::D3 => "3d",
                Dim::Array => "2d_array",
            };
            let (kind, feel) = match taste {
                Taste::Smooth | Taste::Sharp => (format!("texture_{shape}<f32>"), "sampler"),
                Taste::Whole => (format!("texture_{shape}<u32>"), "sampler"),
                Taste::Depth => (format!("texture_depth_{shape}"), "sampler"),
                Taste::Compare => (format!("texture_depth_{shape}"), "sampler_comparison"),
            };
            let _ = writeln!(
                s,
                "@group(1) @binding({}) var T{n}: {kind};\n@group(1) @binding({}) var S{n}: {feel};",
                n * 2,
                n * 2 + 1
            );
        }
        s.push_str(HELP);
        s
    }

    /// The variables: all that the steps write or are given.
    fn variables(&self) -> String {
        let mut s = String::new();
        for c in self.code.settled..self.code.columns {
            let _ = writeln!(s, "var c{c} = 0u;");
        }
        s
    }

    fn all(&mut self) {
        self.block(0, self.code.ops.len(), usize::MAX);
    }
}

fn text<'a>(code: &'a Code, eyes: &'a [Eye], calls: &'a [usize], vertex: bool) -> Text<'a> {
    let jumps = code.ops.iter().enumerate();
    Text {
        code,
        out: String::new(),
        eyes,
        calls,
        vertex,
        loops: jumps
            .filter(|(i, o)| o.k == K::Jump && o.a as usize <= *i)
            .map(|(i, o)| (o.a as usize, i))
            .collect(),
        rounds: 0,
    }
}

/// Where the numbers of corners go: the columns of each, and whether they
/// are whole.
pub type Given<'a> = (&'a [Col], bool);

/// The vertex shader. `sent` are its columns that go on, `flat` which of
/// them aren't smooth. With `squares` each copy is a point.
pub fn vertex(
    code: &Code,
    given: &[Given],
    (sent, flat): (&[Col], &[bool]),
    squares: bool,
    (eyes, calls): (&[Eye], &[usize]),
) -> String {
    let mut t = text(code, eyes, calls, true);
    let mut s = t.head();
    s.push_str("struct In { @builtin(vertex_index) i: u32, @builtin(instance_index) j: u32,\n");
    let vec = |n: usize, ty: &str| match n {
        1 => ty.to_string(),
        n => format!("vec{n}<{ty}>"),
    };
    for (i, (cols, whole)) in given.iter().enumerate() {
        let ty = vec(cols.len(), if *whole { "u32" } else { "f32" });
        let _ = writeln!(s, "@location({i}) a{i}: {ty},");
    }
    s.push_str("};\nstruct Out { @builtin(position) at: vec4<f32>,\n");
    let (places, smooth, flats) = places(flat);
    for i in 0..smooth {
        let _ = writeln!(s, "@location({i}) v{i}: vec4<f32>,");
    }
    for i in smooth..smooth + flats {
        let _ = writeln!(s, "@location({i}) @interpolate(flat) v{i}: vec4<u32>,");
    }
    if squares {
        let _ = writeln!(s, "@location({}) p: vec2<f32>,", smooth + flats);
    }
    s.push_str("};\n@vertex fn main(g: In) -> Out {\n");
    s.push_str(&t.variables());
    for (i, (cols, whole)) in given.iter().enumerate() {
        for (k, c) in cols.iter().enumerate() {
            let part = if cols.len() == 1 {
                format!("g.a{i}")
            } else {
                format!("g.a{i}.{}", XYZW[k])
            };
            let _ = if *whole {
                writeln!(s, "c{c} = {part};")
            } else {
                writeln!(s, "c{c} = bitcast<u32>({part});")
            };
        }
    }
    if let Some(c) = code.vertex_id {
        let i = if squares { "g.j + U.v[1].z" } else { "g.i" };
        let _ = writeln!(s, "c{c} = {i};");
    }
    if let Some(c) = code.instance_id {
        let i = if squares { "0u" } else { "g.j" };
        let _ = writeln!(s, "c{c} = {i};");
    }
    t.all();
    s.push_str(&t.out);
    let p: Vec<String> = code.position.iter().map(|c| t.float(*c)).collect();
    let _ = writeln!(s, "var o: Out;\nvar p = vec4<f32>({});", p.join(", "));
    if squares {
        let size = code.size.map_or("1.0".into(), |c| t.float(c));
        let _ = writeln!(
            s,
            "let q = vec2<f32>(f32(g.i & 1u), f32(g.i >> 1u)) * 2.0 - 1.0;
let h = clamp({size}, 1.0, 1024.0) * 0.5;
if (p.w <= 0.0 || abs(p.x) > p.w || abs(p.y) > p.w || abs(p.z) > p.w) {{ p = vec4<f32>(3.0, 3.0, 3.0, 1.0); }}
p.x += q.x * h * p.w * bitcast<f32>(U.v[1].x);
p.y += q.y * h * p.w * bitcast<f32>(U.v[1].y);
o.p = vec2<f32>((q.x + 1.0) * 0.5, (1.0 - q.y) * 0.5);"
        );
    }
    // The view within the target; row 0 is the lowest here, the highest
    // there.
    s.push_str(
        "let v = bitcast<vec4<f32>>(U.v[0]);
o.at = vec4<f32>(p.x * v.x + p.w * v.y, -(p.y * v.z + p.w * v.w), (p.z + p.w) * 0.5, p.w);\n",
    );
    let mut parts = vec![["0"; 4].map(String::from); smooth + flats];
    for ((c, (slot, k)), f) in sent.iter().zip(&places).zip(flat) {
        parts[*slot][*k] = if *f { t.bits(*c) } else { t.float(*c) };
    }
    for (i, p) in parts.iter().enumerate() {
        let ty = if i < smooth { "f32" } else { "u32" };
        let _ = writeln!(s, "o.v{i} = vec4<{ty}>({});", p.join(", "));
    }
    s.push_str("return o;\n}\n");
    s
}

/// The fragment shader. `flat` as for the vertex shader, `cols` where the
/// values go. `whole` says for each target whether it holds whole numbers.
pub fn fragment(
    code: &Code,
    (cols, flat): (&[Col], &[bool]),
    squares: bool,
    whole: &[Option<bool>],
    (eyes, calls): (&[Eye], &[usize]),
) -> String {
    let mut t = text(code, eyes, calls, false);
    let mut s = t.head();
    s.push_str(
        "struct In { @builtin(position) at: vec4<f32>, @builtin(front_facing) front: bool,\n",
    );
    let (places, smooth, flats) = places(flat);
    for i in 0..smooth {
        let _ = writeln!(s, "@location({i}) v{i}: vec4<f32>,");
    }
    for i in smooth..smooth + flats {
        let _ = writeln!(s, "@location({i}) @interpolate(flat) v{i}: vec4<u32>,");
    }
    if squares {
        let _ = writeln!(s, "@location({}) p: vec2<f32>,", smooth + flats);
    }
    s.push_str("};\n");
    let port = |i: usize| {
        let mut all = code.outputs.iter();
        all.find(|p| p.location.unwrap_or(0) as usize == i)
    };
    let mut gives = String::new();
    let mut end = String::new();
    for (i, w) in whole.iter().enumerate() {
        let (Some(w), Some(p)) = (w, port(i)) else {
            continue;
        };
        let ty = if *w { "u32" } else { "f32" };
        let _ = writeln!(gives, "@location({i}) o{i}: vec4<{ty}>,");
        let part = |k: usize| match p.cols.get(k) {
            Some(c) if *w => t.bits(*c),
            Some(c) => t.float(*c),
            None => ((k == 3) as u32).to_string(),
        };
        let all = [0, 1, 2, 3].map(part).join(", ");
        let _ = writeln!(end, "o.o{i} = vec4<{ty}>({all});");
    }
    if let Some(d) = code.depth {
        gives.push_str("@builtin(frag_depth) depth: f32,\n");
        let _ = writeln!(end, "o.depth = clamp({}, 0.0, 1.0);", t.float(d));
    }
    let none = gives.is_empty();
    if none {
        s.push_str("@fragment fn main(g: In) {\n");
    } else {
        let _ = write!(
            s,
            "struct Out {{\n{gives}}};\n@fragment fn main(g: In) -> Out {{\n"
        );
    }
    s.push_str(&t.variables());
    for ((c, (slot, k)), f) in cols.iter().zip(&places).zip(flat) {
        if *c == Col::MAX {
            continue;
        }
        let part = format!("g.v{slot}.{}", XYZW[*k]);
        let _ = if *f {
            writeln!(s, "c{c} = {part};")
        } else {
            writeln!(s, "c{c} = bitcast<u32>({part});")
        };
    }
    for (k, c) in code.point.iter().enumerate() {
        if squares {
            let _ = writeln!(s, "c{c} = bitcast<u32>(g.p.{});", XYZW[k]);
        }
    }
    for (k, c) in code.frag_coord.iter().enumerate() {
        let _ = writeln!(s, "c{c} = bitcast<u32>(g.at.{});", XYZW[k]);
    }
    if let Some(c) = code.front {
        let _ = writeln!(s, "c{c} = yes(g.front);");
    }
    t.all();
    s.push_str(&t.out);
    if let Some(k) = code.killed {
        let _ = writeln!(s, "if ({} != 0u) {{ discard; }}", t.bits(k));
    }
    if none {
        s.push_str("}\n");
    } else {
        let _ = write!(s, "var o: Out;\n{end}return o;\n}}\n");
    }
    s
}
