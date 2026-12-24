//! Does the steps of a compiled shader, each for 64 at once.

use crate::build::one;
use crate::ir::*;
use crate::tex::{Bound, Look};
use std::time::{Duration, Instant};

/// Most rounds all loops of a shader go for 64 pixels, so that one that
/// never ends does.
const MOST_ROUNDS: usize = 1 << 20;

/// How long one drawing may still take.
#[derive(Clone, Copy, Debug)]
pub struct Patience {
    until: Instant,
    rounds: u32,
    /// It took too long.
    pub over: bool,
}

impl Patience {
    pub fn new() -> Patience {
        Patience {
            until: Instant::now() + Duration::from_secs(10),
            rounds: 0,
            over: false,
        }
    }

    pub fn look(&mut self) -> bool {
        self.over = self.over || Instant::now() > self.until;
        self.over
    }

    /// Once more around a loop. Whether to stop.
    #[inline(always)]
    fn round(&mut self) -> bool {
        self.rounds = self.rounds.wrapping_add(1);
        self.over || self.rounds & 0xfff == 0 && self.look()
    }
}

impl Default for Patience {
    fn default() -> Self {
        Patience::new()
    }
}

/// A step's result and the three it reads.
#[inline(always)]
fn four(r: &mut [Column], o: Op) -> (&mut Column, [&Column; 3]) {
    let d = o.d as usize;
    let (low, high) = r.split_at_mut(d);
    let Some((d, high)) = high.split_first_mut() else {
        unreachable!("a column that isn't there")
    };
    let at = low.len();
    let get = |c: Col| {
        let c = c as usize;
        if c < at {
            &low[c]
        } else {
            &high[c - at - 1]
        }
    };
    (d, [get(o.a), get(o.b), get(o.c)])
}

macro_rules! all {
    ($o:expr, $r:expr, [$($k:ident)*]) => {
        match $o.k {
            $(K::$k => {
                let (d, [a, b, c]) = four($r, $o);
                for i in 0..N {
                    d[i] = one(K::$k, a[i], b[i], c[i]);
                }
            })*
            _ => {}
        }
    };
}

/// Where a texture unit's texture of a kind is among those bound.
pub fn slot(unit: usize, dim: crate::ty::Dim) -> usize {
    unit * 4 + dim as usize
}

/// Run `ops` on the columns `r`. `textures` are by [`slot`].
#[inline]
pub fn run(
    ops: &[Op],
    code: &Code,
    r: &mut [Column],
    textures: &[Option<Bound>],
    left: &mut Patience,
) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        /// The same steps, eight values at once instead of four.
        #[target_feature(enable = "avx2")]
        fn eight(
            ops: &[Op],
            code: &Code,
            r: &mut [Column],
            textures: &[Option<Bound>],
            left: &mut Patience,
        ) {
            steps(ops, code, r, textures, left);
        }
        // SAFETY: only for processors that have been asked.
        #[allow(unsafe_code)]
        return unsafe { eight(ops, code, r, textures, left) };
    }
    steps(ops, code, r, textures, left);
}

#[inline(always)]
fn steps(
    ops: &[Op],
    code: &Code,
    r: &mut [Column],
    textures: &[Option<Bound>],
    left: &mut Patience,
) {
    let (mut at, mut rounds) = (0, 0);
    while let Some(&o) = ops.get(at) {
        at += 1;
        match o.k {
            K::Jump => {
                if (o.a as usize) < at {
                    rounds += 1;
                    if rounds > MOST_ROUNDS || left.round() {
                        return;
                    }
                }
                at = o.a as usize;
            }
            K::JumpNone => {
                if r[o.a as usize].iter().all(|m| *m == 0) {
                    at = o.b as usize;
                }
            }
            K::Load => {
                let table = &code.tables[o.a as usize];
                let last = table.len() as i32 - 1;
                let which = r[o.b as usize];
                let of = |i: u32| table[(i as i32).clamp(0, last) as usize] as usize;
                if which.iter().all(|w| *w == which[0]) {
                    r[o.d as usize] = r[of(which[0])];
                } else {
                    let out: Column = std::array::from_fn(|i| r[of(which[i])][i]);
                    r[o.d as usize] = out;
                }
            }
            K::Tex => texture(&code.tex[o.a as usize], r, textures),
            K::DxF => {
                let (d, [a, ..]) = four(r, o);
                for (d, a) in d.chunks_exact_mut(4).zip(a.chunks_exact(4)) {
                    let f = |i: usize| f32::from_bits(a[i]);
                    let (x, y) = ((f(1) - f(0)).to_bits(), (f(3) - f(2)).to_bits());
                    d.copy_from_slice(&[x, x, y, y]);
                }
            }
            K::DyF => {
                let (d, [a, ..]) = four(r, o);
                for (d, a) in d.chunks_exact_mut(4).zip(a.chunks_exact(4)) {
                    let f = |i: usize| f32::from_bits(a[i]);
                    let (x, y) = ((f(2) - f(0)).to_bits(), (f(3) - f(1)).to_bits());
                    d.copy_from_slice(&[x, y, x, y]);
                }
            }
            #[rustfmt::skip]
            _ => all!(o, r, [
                Mov Sel FAdd FSub FMul FDiv FMin FMax FMod FPow FAtan2 FMadd FMsub FNmadd
                FNeg FAbs FSign FFloor FCeil FTrunc FRound FSqrt FInvSqrt
                FExp2 FLog2 FSin FCos FTan FAsin FAcos FAtan
                FEq FNe FLt FLe
                IAdd ISub IMul IDiv IRem UDiv URem IMin IMax UMin UMax
                IEq INe ILt ILe ULt ULe
                And Or Xor AndNot Shl IShr UShr
                FToI FToU IToF UToF ToHalf OfHalf
            ]),
        }
    }
}

#[inline(always)]
fn floats(c: &Column) -> [f32; N] {
    let mut o = [0.0; N];
    for i in 0..N {
        o[i] = f32::from_bits(c[i]);
    }
    o
}

#[inline(always)]
fn texture(t: &TexCall, r: &mut [Column], textures: &[Option<Bound>]) {
    let unit = r[t.sampler as usize][0] as usize;
    let bound = textures.get(slot(unit, t.dim)).and_then(Option::as_ref);
    let float = |c: Col| floats(&r[c as usize]);
    let mut out = [[0u32; N]; 4];
    let Some(bound) = bound.filter(|b| b.dim() == t.dim) else {
        // Nothing there: black.
        out[3] = [1f32.to_bits(); N];
        give(t, r, out);
        return;
    };
    match t.lod {
        Lod::Size(l) => {
            let l = r[l as usize];
            for i in 0..N {
                let s = bound.size(l[i]);
                for (o, s) in out.iter_mut().zip(s) {
                    o[i] = s;
                }
            }
        }
        Lod::Fetch(l) => {
            let l = r[l as usize];
            let at = t.coords.map(|c| r[c as usize]);
            for i in 0..N {
                let p = std::array::from_fn(|k| at[k][i] as i32 + t.offset[k]);
                let c = bound.fetch(p, l[i]);
                for (o, c) in out.iter_mut().zip(c) {
                    o[i] = c;
                }
            }
        }
        lod => {
            let look = Look {
                at: t.coords.map(float),
                compare: t.compare.map(float),
                lod: match lod {
                    Lod::At(c) => Some(float(c)),
                    _ => None,
                },
                bias: match lod {
                    Lod::Auto(Some(c)) => Some(float(c)),
                    _ => None,
                },
                grad: match lod {
                    Lod::Grad(g) => Some(g.map(float)),
                    _ => None,
                },
                offset: t.offset,
                want: t.d.map(|d| d != NOBODY),
            };
            bound.sample(&look, &mut out);
        }
    }
    give(t, r, out);
}

#[inline(always)]
fn give(t: &TexCall, r: &mut [Column], out: [Column; 4]) {
    for (d, o) in t.d.iter().zip(&out) {
        if *d != NOBODY {
            r[*d as usize] = *o;
        }
    }
}
