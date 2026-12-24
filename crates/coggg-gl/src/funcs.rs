//! Operators, constructors and the functions of the shading language.

use crate::ir::*;
use crate::lex::wrong;
use crate::lower::{Lower, Res, Stage, V};
use crate::ty::*;
use std::f32::consts::{LN_2, LOG2_E, PI};

impl Lower {
    fn map(&mut self, k: K, a: &V) -> V {
        let c = a.c.iter().map(|c| self.b.un(k, *c)).collect();
        V {
            ty: a.ty.clone(),
            c,
        }
    }

    /// Part by part; a single value goes with each part of the other.
    fn zip(&mut self, k: K, a: &V, b: &V) -> Vec<Col> {
        let n = a.c.len().max(b.c.len());
        (0..n)
            .map(|i| {
                let (x, y) = (a.c[i % a.c.len()], b.c[i % b.c.len()]);
                self.b.bi(k, x, y)
            })
            .collect()
    }

    fn sum(&mut self, all: &[(Col, Col)]) -> Col {
        let mut s = self.b.float(0.0);
        for (a, b) in all {
            s = self.b.op(K::FMadd, *a, *b, s);
        }
        s
    }

    fn dot(&mut self, a: &[Col], b: &[Col]) -> Col {
        let all: Vec<_> = a.iter().copied().zip(b.iter().copied()).collect();
        self.sum(&all)
    }

    fn scaled(&mut self, a: &[Col], by: Col) -> Vec<Col> {
        a.iter().map(|c| self.b.bi(K::FMul, *c, by)).collect()
    }

    pub fn unary(&mut self, op: &str, v: V, line: u32) -> Res<V> {
        let zero = self.b.no();
        Ok(match (op, v.ty.base()) {
            ("+", Some(B::Float | B::Int | B::Uint)) => v,
            ("-", Some(B::Float)) => self.map(K::FNeg, &v),
            ("-", Some(B::Int | B::Uint)) => {
                let c = v.c.iter().map(|c| self.b.bi(K::ISub, zero, *c)).collect();
                V { ty: v.ty, c }
            }
            ("~", Some(B::Int | B::Uint)) => {
                let c = v.c.iter().map(|c| self.b.not(*c)).collect();
                V { ty: v.ty, c }
            }
            ("!", Some(B::Bool)) if v.ty.is_scalar() => {
                let c = vec![self.b.not(v.c[0])];
                V { ty: BOOL, c }
            }
            _ => return wrong(line, format!("'{op}' : wrong operand type '{}'", v.ty)),
        })
    }

    pub fn binary(&mut self, op: &str, a: V, b: V, line: u32) -> Res<V> {
        let no = || {
            wrong(
                line,
                format!("'{op}' : no operation for '{}' and '{}'", a.ty, b.ty),
            )
        };
        let bools = |c| Ok(V { ty: BOOL, c });
        match op {
            "==" | "!=" => {
                if a.ty != b.ty || a.ty.has_sampler() {
                    return no();
                }
                let mut same = self.b.yes();
                let kinds = kinds(&a.ty);
                for ((x, y), kind) in a.c.iter().zip(&b.c).zip(kinds) {
                    let k = if kind == B::Float { K::FEq } else { K::IEq };
                    let e = self.b.bi(k, *x, *y);
                    same = self.b.bi(K::And, same, e);
                }
                let c = if op == "==" { same } else { self.b.not(same) };
                return bools(vec![c]);
            }
            "^^" if a.ty == BOOL && b.ty == BOOL => {
                let c = vec![self.b.bi(K::Xor, a.c[0], b.c[0])];
                return bools(c);
            }
            "<" | ">" | "<=" | ">=" => {
                if a.ty != b.ty || !a.ty.is_scalar() {
                    return no();
                }
                let (x, y) = if op.starts_with('<') {
                    (a.c[0], b.c[0])
                } else {
                    (b.c[0], a.c[0])
                };
                let k = match (op.len(), a.ty.base()) {
                    (1, Some(B::Float)) => K::FLt,
                    (_, Some(B::Float)) => K::FLe,
                    (1, Some(B::Int)) => K::ILt,
                    (_, Some(B::Int)) => K::ILe,
                    (1, Some(B::Uint)) => K::ULt,
                    (_, Some(B::Uint)) => K::ULe,
                    _ => return no(),
                };
                let c = vec![self.b.bi(k, x, y)];
                return bools(c);
            }
            "<<" | ">>" => {
                let (Ty::Vec(x @ (B::Int | B::Uint), n), Ty::Vec(B::Int | B::Uint, m)) =
                    (&a.ty, &b.ty)
                else {
                    return no();
                };
                if m != n && *m != 1 {
                    return no();
                }
                let k = match (op, x) {
                    ("<<", _) => K::Shl,
                    (_, B::Int) => K::IShr,
                    _ => K::UShr,
                };
                let c = self.zip(k, &a, &b);
                return Ok(V { ty: a.ty, c });
            }
            _ => {}
        }
        // Matrices.
        if op == "*" {
            match (&a.ty, &b.ty) {
                (Ty::Mat(c, r), Ty::Vec(B::Float, n)) if n > &1 => {
                    if c != n {
                        return no();
                    }
                    let (n, r) = (*n as usize, *r as usize);
                    let row = |i: usize| (0..n).map(|j| a.c[j * r + i]).collect::<Vec<_>>();
                    let c = (0..r).map(|i| self.dot(&row(i), &b.c)).collect();
                    let ty = Ty::Vec(B::Float, r as u8);
                    return Ok(V { ty, c });
                }
                (Ty::Vec(B::Float, n), Ty::Mat(c, r)) if n > &1 => {
                    if r != n {
                        return no();
                    }
                    let r = *r as usize;
                    let ty = Ty::Vec(B::Float, *c);
                    let c = b.c.chunks(r).map(|col| self.dot(&a.c, col)).collect();
                    return Ok(V { ty, c });
                }
                (Ty::Mat(c1, r1), Ty::Mat(c2, r2)) => {
                    if c1 != r2 {
                        return no();
                    }
                    let (n, r) = (*c1 as usize, *r1 as usize);
                    let ty = Ty::Mat(*c2, *r1);
                    let mut c = Vec::new();
                    for col in b.c.chunks(n) {
                        for i in 0..r {
                            let row: Vec<_> = (0..n).map(|j| a.c[j * r + i]).collect();
                            c.push(self.dot(&row, col));
                        }
                    }
                    return Ok(V { ty, c });
                }
                _ => {}
            }
        }
        let (Some(x), Some(y)) = (a.ty.base(), b.ty.base()) else {
            return no();
        };
        let ty = if a.ty == b.ty || b.ty.is_scalar() {
            a.ty.clone()
        } else if a.ty.is_scalar() {
            b.ty.clone()
        } else {
            return no();
        };
        let k = match (op, x) {
            _ if x != y => return no(),
            ("+", B::Float) => K::FAdd,
            ("-", B::Float) => K::FSub,
            ("*", B::Float) => K::FMul,
            ("/", B::Float) => K::FDiv,
            ("+", B::Int | B::Uint) => K::IAdd,
            ("-", B::Int | B::Uint) => K::ISub,
            ("*", B::Int | B::Uint) => K::IMul,
            ("/", B::Int) => K::IDiv,
            ("/", B::Uint) => K::UDiv,
            ("%", B::Int) => K::IRem,
            ("%", B::Uint) => K::URem,
            ("&", B::Int | B::Uint) => K::And,
            ("|", B::Int | B::Uint) => K::Or,
            ("^", B::Int | B::Uint) => K::Xor,
            _ => return no(),
        };
        let c = self.zip(k, &a, &b);
        Ok(V { ty, c })
    }

    fn cast(&mut self, c: Col, from: B, to: B) -> Col {
        let zero = self.b.no();
        match (from, to) {
            _ if from == to => c,
            (B::Bool, B::Float) => {
                let one = self.b.float(1.0);
                self.b.bi(K::And, c, one)
            }
            (B::Bool, _) => {
                let one = self.b.constant(1);
                self.b.bi(K::And, c, one)
            }
            (B::Float, B::Bool) => self.b.bi(K::FNe, c, zero),
            (_, B::Bool) => self.b.bi(K::INe, c, zero),
            (B::Float, B::Int) => self.b.un(K::FToI, c),
            (B::Float, _) => self.b.un(K::FToU, c),
            (B::Int, B::Float) => self.b.un(K::IToF, c),
            (B::Uint, B::Float) => self.b.un(K::UToF, c),
            _ => c,
        }
    }

    /// `vec3(…)` and the like.
    pub fn construct(&mut self, ty: Ty, vals: Vec<V>, line: u32) -> Res<V> {
        let Some(to) = ty.base() else {
            return wrong(line, format!("'{ty}' : cannot be constructed"));
        };
        let size = ty.size();
        if vals.is_empty() {
            return wrong(
                line,
                "'constructor' : not enough data provided for construction",
            );
        }
        // A matrix from a matrix keeps what is in the same place.
        if let (
            Ty::Mat(c, r),
            [V {
                ty: Ty::Mat(c2, r2),
                c: old,
            }],
        ) = (&ty, vals.as_slice())
        {
            let (one, zero) = (self.b.float(1.0), self.b.no());
            let mut out = Vec::new();
            for i in 0..*c {
                for j in 0..*r {
                    out.push(if i < *c2 && j < *r2 {
                        old[(i * r2 + j) as usize]
                    } else if i == j {
                        one
                    } else {
                        zero
                    });
                }
            }
            return Ok(V { ty, c: out });
        }
        let mut all = Vec::new();
        let count = vals.len();
        for (i, v) in vals.iter().enumerate() {
            let Some(from) = v.ty.base() else {
                return wrong(line, "'constructor' : cannot convert parameter type");
            };
            if all.len() >= size {
                return wrong(
                    line,
                    format!("'constructor' : too many arguments ({i} were enough)"),
                );
            }
            for c in &v.c {
                let c = self.cast(*c, from, to);
                all.push(c);
            }
        }
        if count == 1 && all.len() == 1 && size > 1 {
            let one = all[0];
            if let Ty::Mat(c, r) = ty {
                let zero = self.b.no();
                let at = |i| if i % (r as usize + 1) == 0 { one } else { zero };
                let c = (0..(c * r) as usize).map(at).collect();
                return Ok(V { ty, c });
            }
            all = vec![one; size];
        }
        if all.len() < size {
            return wrong(
                line,
                "'constructor' : not enough data provided for construction",
            );
        }
        all.truncate(size);
        Ok(V { ty, c: all })
    }

    fn length(&mut self, a: &[Col]) -> Col {
        if a.len() == 1 {
            return self.b.un(K::FAbs, a[0]);
        }
        let d = self.dot(a, a);
        self.b.un(K::FSqrt, d)
    }

    /// The functions every shader has.
    pub fn builtin(&mut self, n: &str, v: &[V], line: u32) -> Res<Option<V>> {
        if n.starts_with("tex") {
            return self.textures(n, v, line);
        }
        let float = |v: &V| matches!(v.ty, Ty::Vec(B::Float, _));
        let floats = v.iter().all(float) && !v.is_empty();
        let of = |i: usize| v[i].ty.clone();
        let some = |ty: Ty, c: Vec<Col>| Ok(Some(V { ty, c }));
        let single = |c: Col| {
            Ok(Some(V {
                ty: FLOAT,
                c: vec![c],
            }))
        };
        // One float vector in, the same out.
        if floats && v.len() == 1 {
            let k = match n {
                "sin" => K::FSin,
                "cos" => K::FCos,
                "tan" => K::FTan,
                "asin" => K::FAsin,
                "acos" => K::FAcos,
                "atan" => K::FAtan,
                "sqrt" => K::FSqrt,
                "inversesqrt" => K::FInvSqrt,
                "exp2" => K::FExp2,
                "log2" => K::FLog2,
                "abs" => K::FAbs,
                "sign" => K::FSign,
                "floor" => K::FFloor,
                "ceil" => K::FCeil,
                "trunc" => K::FTrunc,
                "round" | "roundEven" => K::FRound,
                "dFdx" => K::DxF,
                "dFdy" => K::DyF,
                _ => K::Mov,
            };
            if k != K::Mov {
                return Ok(Some(self.map(k, &v[0])));
            }
            let a = &v[0];
            let by = |l: &mut Lower, f: f32| {
                let f = l.b.float(f);
                V {
                    ty: a.ty.clone(),
                    c: l.scaled(&a.c, f),
                }
            };
            let each = |l: &mut Lower, f: &dyn Fn(&mut Lower, Col) -> Col| {
                let c = a.c.iter().map(|c| f(l, *c)).collect();
                Ok(Some(V {
                    ty: a.ty.clone(),
                    c,
                }))
            };
            match n {
                "radians" => return Ok(Some(by(self, PI / 180.0))),
                "degrees" => return Ok(Some(by(self, 180.0 / PI))),
                "exp" => {
                    let x = by(self, LOG2_E);
                    return Ok(Some(self.map(K::FExp2, &x)));
                }
                "log" => {
                    let x = self.map(K::FLog2, a);
                    let f = self.b.float(LN_2);
                    let c = self.scaled(&x.c, f);
                    return some(of(0), c);
                }
                "fract" => {
                    return each(self, &|l, c| {
                        let f = l.b.un(K::FFloor, c);
                        l.b.bi(K::FSub, c, f)
                    })
                }
                "fwidth" => {
                    return each(self, &|l, c| {
                        let (x, y) = (l.b.un(K::DxF, c), l.b.un(K::DyF, c));
                        let (x, y) = (l.b.un(K::FAbs, x), l.b.un(K::FAbs, y));
                        l.b.bi(K::FAdd, x, y)
                    })
                }
                "sinh" | "cosh" | "tanh" => {
                    return each(self, &|l, c| {
                        let e = l.b.float(LOG2_E);
                        let up = l.b.bi(K::FMul, c, e);
                        let down = l.b.un(K::FNeg, up);
                        let (up, down) = (l.b.un(K::FExp2, up), l.b.un(K::FExp2, down));
                        let (s, c) = (l.b.bi(K::FSub, up, down), l.b.bi(K::FAdd, up, down));
                        let half = l.b.float(0.5);
                        match n {
                            "sinh" => l.b.bi(K::FMul, s, half),
                            "cosh" => l.b.bi(K::FMul, c, half),
                            _ => l.b.bi(K::FDiv, s, c),
                        }
                    })
                }
                "asinh" | "acosh" => {
                    return each(self, &|l, c| {
                        let one = l.b.float(if n == "asinh" { 1.0 } else { -1.0 });
                        let r = l.b.op(K::FMadd, c, c, one);
                        let r = l.b.un(K::FSqrt, r);
                        let r = l.b.bi(K::FAdd, c, r);
                        let r = l.b.un(K::FLog2, r);
                        let f = l.b.float(LN_2);
                        l.b.bi(K::FMul, r, f)
                    })
                }
                "atanh" => {
                    return each(self, &|l, c| {
                        let one = l.b.float(1.0);
                        let (a, b) = (l.b.bi(K::FAdd, one, c), l.b.bi(K::FSub, one, c));
                        let r = l.b.bi(K::FDiv, a, b);
                        let r = l.b.un(K::FLog2, r);
                        let f = l.b.float(LN_2 / 2.0);
                        l.b.bi(K::FMul, r, f)
                    })
                }
                "isnan" | "isinf" => {
                    let c = a.c.iter().map(|c| {
                        if n == "isnan" {
                            return self.b.bi(K::FNe, *c, *c);
                        }
                        let x = self.b.un(K::FAbs, *c);
                        let i = self.b.float(f32::INFINITY);
                        self.b.bi(K::FEq, x, i)
                    });
                    let c: Vec<Col> = c.collect();
                    return some(Ty::Vec(B::Bool, c.len() as u8), c);
                }
                "floatBitsToInt" => return some(Ty::Vec(B::Int, a.c.len() as u8), a.c.clone()),
                "floatBitsToUint" => return some(Ty::Vec(B::Uint, a.c.len() as u8), a.c.clone()),
                "length" => {
                    let c = self.length(&a.c);
                    return single(c);
                }
                "normalize" => {
                    let d = self.dot(&a.c, &a.c);
                    let r = self.b.un(K::FInvSqrt, d);
                    let c = self.scaled(&a.c, r);
                    return some(of(0), c);
                }
                _ => {}
            }
        }
        // Several float vectors of one size, or single values among them.
        let size = v.iter().map(|v| v.c.len()).max().unwrap_or(0);
        let fits = v.iter().all(|v| v.c.len() == size || v.c.len() == 1);
        let all_same = v.iter().all(|x| x.ty == v[0].ty);
        if floats && fits && v.len() == 2 {
            let k = match n {
                "min" => K::FMin,
                "max" => K::FMax,
                "mod" => K::FMod,
                "pow" => K::FPow,
                "atan" => K::FAtan2,
                _ => K::Mov,
            };
            if k != K::Mov && v[0].c.len() == size {
                let c = self.zip(k, &v[0], &v[1]);
                return some(of(0), c);
            }
            if n == "step" && v[1].c.len() == size {
                let on = self.zip(K::FLe, &v[0], &v[1]);
                let c = on
                    .iter()
                    .map(|c| self.cast(*c, B::Bool, B::Float))
                    .collect();
                return some(of(1), c);
            }
        }
        if floats && fits && v.len() == 3 {
            let at = |i: usize, j: usize| v[i].c[j % v[i].c.len()];
            match n {
                "clamp" if v[0].c.len() == size => {
                    let c = (0..size).map(|i| {
                        let x = self.b.bi(K::FMax, at(0, i), at(1, i));
                        self.b.bi(K::FMin, x, at(2, i))
                    });
                    let c = c.collect();
                    return some(of(0), c);
                }
                "mix" if v[0].c.len() == size && v[1].c.len() == size => {
                    let c = (0..size).map(|i| {
                        // Exact at both ends.
                        let one = self.b.float(1.0);
                        let t = at(2, i);
                        let rest = self.b.bi(K::FSub, one, t);
                        let b = self.b.bi(K::FMul, at(1, i), t);
                        self.b.op(K::FMadd, at(0, i), rest, b)
                    });
                    let c = c.collect();
                    return some(of(0), c);
                }
                "smoothstep" if v[2].c.len() == size => {
                    let c = (0..size).map(|i| {
                        let (a, b, x) = (at(0, i), at(1, i), at(2, i));
                        let (zero, one) = (self.b.no(), self.b.float(1.0));
                        let (p, q) = (self.b.bi(K::FSub, x, a), self.b.bi(K::FSub, b, a));
                        let t = self.b.bi(K::FDiv, p, q);
                        let t = self.b.bi(K::FMax, t, zero);
                        let t = self.b.bi(K::FMin, t, one);
                        let (two, three) = (self.b.float(-2.0), self.b.float(3.0));
                        let u = self.b.op(K::FMadd, t, two, three);
                        let t2 = self.b.bi(K::FMul, t, t);
                        self.b.bi(K::FMul, t2, u)
                    });
                    let c = c.collect();
                    return some(of(2), c);
                }
                "refract" if v[0].ty == v[1].ty && v[2].ty == FLOAT => {
                    let (i, nn, eta) = (&v[0].c, &v[1].c, v[2].c[0]);
                    let d = self.dot(nn, i);
                    let one = self.b.float(1.0);
                    let d2 = self.b.bi(K::FMul, d, d);
                    let rest = self.b.bi(K::FSub, one, d2);
                    let e2 = self.b.bi(K::FMul, eta, eta);
                    let x = self.b.bi(K::FMul, e2, rest);
                    let k = self.b.bi(K::FSub, one, x);
                    let zero = self.b.no();
                    let none = self.b.bi(K::FLt, k, zero);
                    let root = self.b.un(K::FSqrt, k);
                    let by = self.b.op(K::FMadd, eta, d, root);
                    let c = i.iter().zip(nn).map(|(i, n)| {
                        let a = self.b.bi(K::FMul, eta, *i);
                        let b = self.b.bi(K::FMul, by, *n);
                        let r = self.b.bi(K::FSub, a, b);
                        self.b.op(K::Sel, none, zero, r)
                    });
                    let c = c.collect();
                    return some(of(0), c);
                }
                "faceforward" if all_same => {
                    let d = self.dot(&v[2].c, &v[1].c);
                    let zero = self.b.no();
                    let on = self.b.bi(K::FLt, d, zero);
                    let c = v[0].c.iter().map(|c| {
                        let m = self.b.un(K::FNeg, *c);
                        self.b.op(K::Sel, on, *c, m)
                    });
                    let c = c.collect();
                    return some(of(0), c);
                }
                _ => {}
            }
        }
        if floats && v.len() == 2 && all_same {
            let (a, b) = (&v[0].c, &v[1].c);
            match n {
                "dot" => {
                    let d = self.dot(a, b);
                    return single(d);
                }
                "distance" => {
                    let d = self.zip(K::FSub, &v[0], &v[1]);
                    let d = self.length(&d);
                    return single(d);
                }
                "cross" if a.len() == 3 => {
                    let c = [(1, 2), (2, 0), (0, 1)].map(|(i, j)| {
                        let x = self.b.bi(K::FMul, a[i], b[j]);
                        let y = self.b.bi(K::FMul, a[j], b[i]);
                        self.b.bi(K::FSub, x, y)
                    });
                    return some(of(0), c.to_vec());
                }
                "reflect" => {
                    let d = self.dot(b, a);
                    let two = self.b.float(-2.0);
                    let d = self.b.bi(K::FMul, d, two);
                    let c = a.iter().zip(b).map(|(i, n)| self.b.op(K::FMadd, d, *n, *i));
                    let c = c.collect();
                    return some(of(0), c);
                }
                _ => {}
            }
        }
        // Whole numbers.
        let whole = v
            .iter()
            .all(|v| matches!(v.ty, Ty::Vec(B::Int | B::Uint, _)));
        if whole && !v.is_empty() && fits {
            let int = v[0].ty.base() == Some(B::Int);
            let (min, max) = if int {
                (K::IMin, K::IMax)
            } else {
                (K::UMin, K::UMax)
            };
            match (n, v.len()) {
                ("abs", 1) if int => {
                    let c = v[0].c.iter().map(|c| {
                        let zero = self.b.no();
                        let m = self.b.bi(K::ISub, zero, *c);
                        self.b.bi(K::IMax, *c, m)
                    });
                    let c = c.collect();
                    return some(of(0), c);
                }
                ("sign", 1) if int => {
                    let c = v[0].c.iter().map(|c| {
                        let (one, minus) = (self.b.constant(1), self.b.yes());
                        let x = self.b.bi(K::IMin, *c, one);
                        self.b.bi(K::IMax, x, minus)
                    });
                    let c = c.collect();
                    return some(of(0), c);
                }
                ("min", 2) => {
                    let c = self.zip(min, &v[0], &v[1]);
                    return some(of(0), c);
                }
                ("max", 2) => {
                    let c = self.zip(max, &v[0], &v[1]);
                    return some(of(0), c);
                }
                ("clamp", 3) => {
                    let c = self.zip(max, &v[0], &v[1]);
                    let c = self.zip(min, &V { ty: of(0), c }, &v[2]);
                    return some(of(0), c);
                }
                ("intBitsToFloat" | "uintBitsToFloat", 1) => {
                    return some(Ty::Vec(B::Float, v[0].c.len() as u8), v[0].c.clone())
                }
                _ => {}
            }
        }
        // `mix` that chooses.
        if n == "mix"
            && v.len() == 3
            && matches!(v[2].ty, Ty::Vec(B::Bool, _))
            && v[0].ty == v[1].ty
        {
            let c = (0..v[0].c.len()).map(|i| {
                self.b
                    .op(K::Sel, v[2].c[i % v[2].c.len()], v[1].c[i], v[0].c[i])
            });
            let c = c.collect();
            return some(of(0), c);
        }
        if let [v] = v {
            if let Some(v) = self.packs(n, v) {
                return Ok(Some(v));
            }
        }
        // Comparisons of whole vectors.
        let k = match (n, v.first().and_then(|v| v.ty.base())) {
            ("lessThan" | "greaterThan", Some(B::Float)) => K::FLt,
            ("lessThanEqual" | "greaterThanEqual", Some(B::Float)) => K::FLe,
            ("lessThan" | "greaterThan", Some(B::Int)) => K::ILt,
            ("lessThanEqual" | "greaterThanEqual", Some(B::Int)) => K::ILe,
            ("lessThan" | "greaterThan", Some(B::Uint)) => K::ULt,
            ("lessThanEqual" | "greaterThanEqual", Some(B::Uint)) => K::ULe,
            ("equal", Some(B::Float)) => K::FEq,
            ("notEqual", Some(B::Float)) => K::FNe,
            ("equal", Some(_)) => K::IEq,
            ("notEqual", Some(_)) => K::INe,
            _ => K::Mov,
        };
        if k != K::Mov && v.len() == 2 && all_same && size > 1 {
            let (a, b) = if n.starts_with("greater") {
                (1, 0)
            } else {
                (0, 1)
            };
            let c = self.zip(k, &v[a], &v[b]);
            return some(Ty::Vec(B::Bool, size as u8), c);
        }
        if let [V {
            ty: Ty::Vec(B::Bool, _),
            c,
        }] = v
        {
            let k = match n {
                "any" => K::Or,
                "all" => K::And,
                "not" => {
                    let c = c.iter().map(|c| self.b.not(*c)).collect();
                    return some(of(0), c);
                }
                _ => return Ok(None),
            };
            let mut r = c[0];
            for c in &c[1..] {
                r = self.b.bi(k, r, *c);
            }
            return some(BOOL, vec![r]);
        }
        self.matrices(n, v)
    }

    fn matrices(&mut self, n: &str, v: &[V]) -> Res<Option<V>> {
        let some = |ty: Ty, c: Vec<Col>| Ok(Some(V { ty, c }));
        match (n, v) {
            ("matrixCompMult", [a, b]) if a.ty == b.ty && matches!(a.ty, Ty::Mat(..)) => {
                let c = self.zip(K::FMul, a, b);
                some(a.ty.clone(), c)
            }
            (
                "transpose",
                [V {
                    ty: Ty::Mat(c, r),
                    c: a,
                }],
            ) => {
                let (c, r) = (*c as usize, *r as usize);
                let out = (0..r)
                    .flat_map(|j| (0..c).map(move |i| a[i * r + j]))
                    .collect();
                some(Ty::Mat(r as u8, c as u8), out)
            }
            (
                "outerProduct",
                [V {
                    ty: Ty::Vec(B::Float, r),
                    c: a,
                }, V {
                    ty: Ty::Vec(B::Float, c),
                    c: b,
                }],
            ) => {
                let mut out = Vec::new();
                for b in b {
                    out.extend(self.scaled(a, *b));
                }
                some(Ty::Mat(*c, *r), out)
            }
            (
                "determinant" | "inverse",
                [V {
                    ty: Ty::Mat(c, r),
                    c: a,
                }],
            ) if c == r => {
                let n_ = *c as usize;
                let mut parts = Vec::new();
                // What is left of row and column, for each place.
                for i in 0..n_ {
                    for j in 0..n_ {
                        let rest: Vec<Col> = (0..n_ * n_)
                            .filter(|k| k / n_ != i && k % n_ != j)
                            .map(|k| a[k])
                            .collect();
                        let d = self.determinant(&rest, n_ - 1);
                        parts.push(if (i + j) % 2 == 1 {
                            self.b.un(K::FNeg, d)
                        } else {
                            d
                        });
                    }
                }
                let det = self.dot(&a[..n_], &parts[..n_]);
                if n == "determinant" {
                    return some(FLOAT, vec![det]);
                }
                let one = self.b.float(1.0);
                let by = self.b.bi(K::FDiv, one, det);
                let c = (0..n_ * n_).map(|k| self.b.bi(K::FMul, parts[(k % n_) * n_ + k / n_], by));
                let c = c.collect();
                some(v[0].ty.clone(), c)
            }
            _ => Ok(None),
        }
    }

    fn determinant(&mut self, a: &[Col], n: usize) -> Col {
        if n == 1 {
            return a[0];
        }
        if n == 2 {
            let x = self.b.bi(K::FMul, a[0], a[3]);
            let y = self.b.bi(K::FMul, a[1], a[2]);
            return self.b.bi(K::FSub, x, y);
        }
        let mut sum = self.b.float(0.0);
        for j in 0..n {
            let rest: Vec<Col> = (n..n * n).filter(|k| k % n != j).map(|k| a[k]).collect();
            let d = self.determinant(&rest, n - 1);
            let p = self.b.bi(K::FMul, a[j], d);
            sum = self
                .b
                .bi(if j % 2 == 0 { K::FAdd } else { K::FSub }, sum, p);
        }
        sum
    }

    fn textures(&mut self, n: &str, v: &[V], line: u32) -> Res<Option<V>> {
        let Some(V {
            ty: Ty::Sampler(s),
            c,
        }) = v.first()
        else {
            return Ok(None);
        };
        let sampler = c[0];
        if sampler & KIND != UNIFORM {
            return wrong(line, "sampler arrays may only be indexed with constants");
        }
        let (s, rest) = (*s, &v[1..]);
        let old = match n {
            _ if n.starts_with("texture2D") => Some(Dim::D2),
            _ if n.starts_with("textureCube") => Some(Dim::Cube),
            _ => None,
        };
        if old.is_some_and(|d| d != s.dim) {
            return Ok(None);
        }
        let plain = n
            .replacen("texture2D", "texture", 1)
            .replacen("textureCube", "texture", 1);
        let plain = plain.trim_end_matches("EXT");
        let zero = self.b.no();
        let two = s.dim == Dim::D2;
        let dims = if two { 2 } else { 3 };
        let mut t = TexCall {
            sampler,
            dim: s.dim,
            gives: s.gives,
            coords: [zero; 3],
            compare: None,
            lod: Lod::Auto(None),
            offset: [0; 3],
            d: [0; 4],
        };
        let mut left = rest.iter();
        if plain == "textureSize" {
            let lod = left.next().map_or(zero, |v| v.c[0]);
            t.lod = Lod::Size(lod);
            let d = self.b.texture(t);
            let n = if matches!(s.dim, Dim::D3 | Dim::Array) {
                3
            } else {
                2
            };
            return Ok(Some(V {
                ty: Ty::Vec(B::Int, n),
                c: d[..n as usize].to_vec(),
            }));
        }
        let Some(p) = left.next() else {
            return Ok(None);
        };
        let mut at = p.c.clone();
        let fetch = plain.starts_with("texelFetch");
        if p.ty.base() != Some(if fetch { B::Int } else { B::Float }) {
            return Ok(None);
        }
        if plain.contains("Proj") {
            let Some(q) = at.pop() else { return Ok(None) };
            // `vec4` for two dimensions: the third isn't looked at.
            let keep = dims + s.shadow as usize;
            at.truncate(keep);
            at = at.iter().map(|c| self.b.bi(K::FDiv, *c, q)).collect();
        }
        if at.len() != dims + s.shadow as usize {
            return Ok(None);
        }
        if s.shadow {
            t.compare = at.pop();
        }
        t.coords[..at.len()].copy_from_slice(&at);
        if fetch {
            let Some(l) = left.next() else {
                return Ok(None);
            };
            t.lod = Lod::Fetch(l.c[0]);
        } else if plain.contains("Lod") {
            let Some(l) = left.next() else {
                return Ok(None);
            };
            t.lod = Lod::At(l.c[0]);
        } else if plain.contains("Grad") {
            let (Some(x), Some(y)) = (left.next(), left.next()) else {
                return Ok(None);
            };
            let mut g = [zero; 6];
            for i in 0..x.c.len().min(3) {
                g[i] = x.c[i];
                g[i + 3] = y.c[i.min(y.c.len() - 1)];
            }
            t.lod = Lod::Grad(g);
        }
        if plain.contains("Offset") {
            let Some(o) = left.next() else {
                return Ok(None);
            };
            for (i, c) in o.c.iter().take(3).enumerate() {
                match self.b.known(*c) {
                    Some(v) => t.offset[i] = v as i32,
                    None => return wrong(line, "a texture's offset must be a constant"),
                }
            }
        }
        if let Some(b) = left.next() {
            if !matches!(t.lod, Lod::Auto(_)) || b.ty != FLOAT {
                return Ok(None);
            }
            t.lod = Lod::Auto(Some(b.c[0]));
        }
        if self.stage == Stage::Vertex {
            // Corners have no neighbours.
            if let Lod::Auto(b) = t.lod {
                t.lod = Lod::At(b.unwrap_or(zero));
            }
        }
        if !matches!(
            plain,
            "texture"
                | "textureProj"
                | "textureLod"
                | "textureProjLod"
                | "textureGrad"
                | "textureProjGrad"
                | "textureOffset"
                | "textureProjOffset"
                | "textureLodOffset"
                | "textureProjLodOffset"
                | "textureGradOffset"
                | "textureProjGradOffset"
                | "texelFetch"
                | "texelFetchOffset"
        ) {
            return Ok(None);
        }
        let d = self.b.texture(t);
        Ok(Some(if s.shadow {
            V {
                ty: FLOAT,
                c: vec![d[0]],
            }
        } else {
            V {
                ty: Ty::Vec(s.gives, 4),
                c: d.to_vec(),
            }
        }))
    }
}

/// What each single value of a type is.
impl Lower {
    /// Two numbers in one word, and back.
    fn packs(&mut self, n: &str, v: &V) -> Option<V> {
        let b = &mut self.b;
        let (sixteen, low) = (b.constant(16), b.constant(0xffff));
        if v.ty == Ty::Vec(B::Float, 2) {
            let one = b.float(1.0);
            let half = [0, 1].map(|i| match n {
                "packHalf2x16" => Some(b.un(K::ToHalf, v.c[i])),
                "packUnorm2x16" | "packSnorm2x16" => {
                    let signed = n == "packSnorm2x16";
                    let (least, by) = if signed {
                        (-1.0, 32767.0)
                    } else {
                        (0.0, 65535.0)
                    };
                    let (least, by) = (b.float(least), b.float(by));
                    let x = b.bi(K::FMax, v.c[i], least);
                    let x = b.bi(K::FMin, x, one);
                    let x = b.bi(K::FMul, x, by);
                    let x = b.un(K::FRound, x);
                    Some(b.un(K::FToI, x))
                }
                _ => None,
            });
            let [Some(x), Some(y)] = half else {
                return None;
            };
            let (x, y) = (b.bi(K::And, x, low), b.bi(K::Shl, y, sixteen));
            return Some(V {
                ty: Ty::Vec(B::Uint, 1),
                c: vec![b.bi(K::Or, x, y)],
            });
        }
        if v.ty != Ty::Vec(B::Uint, 1) {
            return None;
        }
        let word = v.c[0];
        let c = [0, 1].map(|i| match n {
            "unpackHalf2x16" => {
                let x = if i == 0 {
                    b.bi(K::And, word, low)
                } else {
                    b.bi(K::UShr, word, sixteen)
                };
                Some(b.un(K::OfHalf, x))
            }
            "unpackUnorm2x16" => {
                let x = if i == 0 {
                    b.bi(K::And, word, low)
                } else {
                    b.bi(K::UShr, word, sixteen)
                };
                let (x, by) = (b.un(K::UToF, x), b.float(1.0 / 65535.0));
                Some(b.bi(K::FMul, x, by))
            }
            "unpackSnorm2x16" => {
                let x = if i == 0 {
                    b.bi(K::Shl, word, sixteen)
                } else {
                    word
                };
                let x = b.bi(K::IShr, x, sixteen);
                let (x, by, least) = (b.un(K::IToF, x), b.float(1.0 / 32767.0), b.float(-1.0));
                let x = b.bi(K::FMul, x, by);
                Some(b.bi(K::FMax, x, least))
            }
            _ => None,
        });
        let [Some(x), Some(y)] = c else { return None };
        Some(V {
            ty: Ty::Vec(B::Float, 2),
            c: vec![x, y],
        })
    }
}

fn kinds(ty: &Ty) -> Vec<B> {
    match ty {
        Ty::Struct(s) => s.fields.iter().flat_map(|f| kinds(&f.1)).collect(),
        Ty::Array(t, n) => std::iter::repeat_n(kinds(t), *n).flatten().collect(),
        t => vec![t.base().unwrap_or(B::Int); t.size()],
    }
}
