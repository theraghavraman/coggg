//! Puts steps together: works out at once what is known already, finds what
//! was worked out before, and moves what depends on uniforms alone out of
//! the way. At the end columns get their places.

use crate::ir::*;
use std::collections::HashMap;

pub struct Build {
    pub ops: Vec<Op>,
    pub before: Vec<Op>,
    pub consts: Vec<u32>,
    const_of: HashMap<u32, Col>,
    seen: HashMap<(K, Col, Col, Col), Col>,
    /// What to forget again when a part ends that may be skipped.
    log: Vec<(K, Col, Col, Col)>,
    pub temps: u32,
    pub uniforms: u32,
    pub tables: Vec<Vec<Col>>,
    pub tex: Vec<TexCall>,
    labels: u32,
}

/// Where a trial began.
#[derive(Clone, Copy)]
pub struct Mark {
    ops: usize,
    log: usize,
    tex: usize,
}

#[inline(always)]
pub fn f(v: f32) -> u32 {
    v.to_bits()
}
#[inline(always)]
fn uf(v: u32) -> f32 {
    f32::from_bits(v)
}

/// What a step makes of single values.
#[inline(always)]
pub fn one(k: K, a: u32, b: u32, c: u32) -> u32 {
    use K::*;
    let (x, y, z) = (uf(a), uf(b), uf(c));
    let m = |v: bool| if v { !0 } else { 0 };
    let (i, j) = (a as i32, b as i32);
    match k {
        Mov => a,
        Sel => a & b | !a & c,
        FAdd => f(x + y),
        FSub => f(x - y),
        FMul => f(x * y),
        FDiv => f(x / y),
        FMin => f(if y < x { y } else { x }),
        FMax => f(if x < y { y } else { x }),
        FMod => f(x - y * crate::math::floor(x / y)),
        FPow => f(crate::math::pow(x, y)),
        FAtan2 => f(crate::math::atan2(x, y)),
        FMadd => f(x * y + z),
        FMsub => f(x * y - z),
        FNmadd => f(z - x * y),
        FNeg => a ^ 0x8000_0000,
        FAbs => a & 0x7fff_ffff,
        FSign => f(if x > 0.0 {
            1.0
        } else if x < 0.0 {
            -1.0
        } else {
            0.0
        }),
        FFloor => f(crate::math::floor(x)),
        FCeil => f(-crate::math::floor(-x)),
        FTrunc => {
            let r = crate::math::floor(x.abs());
            f(r) | a & 0x8000_0000
        }
        FRound => f(crate::math::round(x)),
        FSqrt => f(x.sqrt()),
        FInvSqrt => f(1.0 / x.sqrt()),
        FExp2 => f(crate::math::exp2(x)),
        FLog2 => f(crate::math::log2(x)),
        FSin => f(crate::math::sin(x)),
        FCos => f(crate::math::cos(x)),
        FTan => f(crate::math::sin(x) / crate::math::cos(x)),
        FAsin => f(crate::math::asin(x)),
        FAcos => f(std::f32::consts::FRAC_PI_2 - crate::math::asin(x)),
        FAtan => f(crate::math::atan2(x, 1.0)),
        FEq => m(x == y),
        FNe => m(x != y),
        FLt => m(x < y),
        FLe => m(x <= y),
        IAdd => a.wrapping_add(b),
        ISub => a.wrapping_sub(b),
        IMul => a.wrapping_mul(b),
        IDiv => i.checked_div(j).unwrap_or(0) as u32,
        IRem => i.checked_rem(j).unwrap_or(0) as u32,
        UDiv => a.checked_div(b).unwrap_or(0),
        URem => a.checked_rem(b).unwrap_or(0),
        IMin => i.min(j) as u32,
        IMax => i.max(j) as u32,
        UMin => a.min(b),
        UMax => a.max(b),
        IEq => m(a == b),
        INe => m(a != b),
        ILt => m(i < j),
        ILe => m(i <= j),
        ULt => m(a < b),
        ULe => m(a <= b),
        And => a & b,
        Or => a | b,
        Xor => a ^ b,
        AndNot => a & !b,
        Shl => a.wrapping_shl(b),
        IShr => i.wrapping_shr(b) as u32,
        UShr => a.wrapping_shr(b),
        FToI => x as i32 as u32,
        ToHalf => crate::format::to_half(x) as u32,
        OfHalf => crate::format::from_half(a as u16).to_bits(),
        FToU => {
            if x < 0.0 {
                x as i32 as u32
            } else {
                x as u32
            }
        }
        IToF => f(i as f32),
        UToF => f(a as f32),
        DxF | DyF => 0,
        Load | Tex | Jump | JumpNone | Label => 0,
    }
}

impl Build {
    pub fn new() -> Build {
        Build {
            ops: Vec::new(),
            before: Vec::new(),
            consts: Vec::new(),
            const_of: HashMap::new(),
            seen: HashMap::new(),
            log: Vec::new(),
            temps: 0,
            uniforms: 0,
            tables: Vec::new(),
            tex: Vec::new(),
            labels: 0,
        }
    }

    pub fn constant(&mut self, v: u32) -> Col {
        let n = self.consts.len() as u32;
        *self.const_of.entry(v).or_insert_with(|| {
            self.consts.push(v);
            CONST | n
        })
    }
    pub fn float(&mut self, v: f32) -> Col {
        self.constant(f(v))
    }
    pub fn yes(&mut self) -> Col {
        self.constant(!0)
    }
    pub fn no(&mut self) -> Col {
        self.constant(0)
    }
    /// Its value, if that is known.
    pub fn known(&self, c: Col) -> Option<u32> {
        (c & KIND == CONST).then(|| self.consts[(c & !KIND) as usize])
    }
    fn known_f(&self, c: Col) -> Option<f32> {
        self.known(c).map(uf)
    }

    pub fn temp(&mut self) -> Col {
        self.temps += 1;
        TEMP | (self.temps - 1)
    }
    pub fn uniform(&mut self) -> Col {
        self.uniforms += 1;
        UNIFORM | (self.uniforms - 1)
    }

    pub fn op(&mut self, k: K, a: Col, b: Col, c: Col) -> Col {
        use K::*;
        // `a` first is no other sum than `b` first.
        let both = matches!(
            k,
            FAdd | FMul | IAdd | IMul | And | Or | Xor | IEq | INe | FEq | FNe
        );
        let (a, b) = if both && a > b { (b, a) } else { (a, b) };
        if let (Some(x), Some(y), Some(z)) = (self.known(a), self.known(b), self.known(c)) {
            let v = one(k, x, y, z);
            return self.constant(v);
        }
        if let Some(r) = self.simpler(k, a, b, c) {
            return r;
        }
        if let Some(d) = self.seen.get(&(k, a, b, c)) {
            return *d;
        }
        let same = |x: Col| matches!(x & KIND, CONST | UNIFORM);
        if same(a) && same(b) && same(c) {
            let d = if matches!(k, DxF | DyF) {
                self.no()
            } else {
                let d = self.uniform();
                self.before.push(Op { k, d, a, b, c });
                d
            };
            self.seen.insert((k, a, b, c), d);
            return d;
        }
        let d = self.temp();
        self.ops.push(Op { k, d, a, b, c });
        self.seen.insert((k, a, b, c), d);
        self.log.push((k, a, b, c));
        d
    }

    fn simpler(&mut self, k: K, a: Col, b: Col, c: Col) -> Option<Col> {
        use K::*;
        let (ka, kb) = (self.known(a), self.known(b));
        let (fa, fb) = (self.known_f(a), self.known_f(b));
        let on = Some(!0);
        let off = Some(0);
        Some(match k {
            Mov => a,
            Sel if ka == on || b == c => b,
            Sel if ka == off => c,
            // A colour times nothing is nothing, for shaders' sake.
            FMul if fa == Some(0.0) || fb == Some(0.0) => self.no(),
            FMul if fa == Some(1.0) => b,
            FMul if fb == Some(1.0) => a,
            FDiv if fb == Some(1.0) => a,
            FAdd if fa == Some(0.0) => b,
            FAdd | FSub if fb == Some(0.0) => a,
            FMadd if fa == Some(0.0) || fb == Some(0.0) => c,
            FMadd if fa == Some(1.0) => self.bi(FAdd, b, c),
            FMadd if fb == Some(1.0) => self.bi(FAdd, a, c),
            FMadd if self.known_f(c) == Some(0.0) => self.bi(FMul, a, b),
            FPow if fb == Some(1.0) => a,
            FPow if fb == Some(2.0) => self.bi(FMul, a, a),
            IAdd if ka == off => b,
            IAdd | ISub if kb == off => a,
            And if a == b => a,
            Or if a == b => a,
            And if ka == off || kb == off => self.no(),
            And if ka == on => b,
            And if kb == on => a,
            Or if ka == on || kb == on => self.yes(),
            Or if ka == off => b,
            Or if kb == off => a,
            AndNot if kb == off => a,
            AndNot if kb == on || ka == off || a == b => self.no(),
            _ => return None,
        })
    }

    pub fn un(&mut self, k: K, a: Col) -> Col {
        let z = self.no();
        self.op(k, a, z, z)
    }
    pub fn bi(&mut self, k: K, a: Col, b: Col) -> Col {
        let z = self.no();
        self.op(k, a, b, z)
    }
    pub fn not(&mut self, a: Col) -> Col {
        let y = self.yes();
        self.bi(K::AndNot, y, a)
    }
    pub fn mov(&mut self, d: Col, a: Col) {
        let z = self.no();
        self.push(K::Mov, d, a, z);
    }
    pub fn push(&mut self, k: K, d: Col, a: Col, b: Col) {
        let c = self.no();
        self.ops.push(Op { k, d, a, b, c });
    }

    pub fn load(&mut self, table: Vec<Col>, which: Col) -> Col {
        if let Some(i) = self.known(which) {
            let i = (i as i32).clamp(0, table.len() as i32 - 1);
            return table[i as usize];
        }
        let t = self.tables.len() as u32;
        self.tables.push(table);
        let d = self.temp();
        self.push(K::Load, d, t, which);
        d
    }

    pub fn texture(&mut self, mut t: TexCall) -> [Col; 4] {
        t.d = std::array::from_fn(|_| self.temp());
        let (d, n) = (t.d, self.tex.len() as u32);
        self.tex.push(t);
        self.push(K::Tex, d[0], n, 0);
        d
    }

    pub fn label(&mut self) -> u32 {
        self.labels += 1;
        self.labels - 1
    }

    pub fn mark(&self) -> Mark {
        Mark {
            ops: self.ops.len(),
            log: self.log.len(),
            tex: self.tex.len(),
        }
    }
    pub fn since(&self, m: Mark) -> &[Op] {
        &self.ops[m.ops..]
    }
    pub fn undo(&mut self, m: Mark) {
        self.ops.truncate(m.ops);
        self.tex.truncate(m.tex);
        self.forget(m);
    }
    /// Steps since then may not have been done: don't rely on them.
    pub fn forget(&mut self, m: Mark) {
        for k in self.log.drain(m.log..) {
            self.seen.remove(&k);
        }
    }
    pub fn insert(&mut self, m: Mark, ops: Vec<Op>) {
        self.ops.splice(m.ops..m.ops, ops);
    }

    /// Each column that a step reads.
    fn reads(o: &Op, tables: &[Vec<Col>], tex: &[TexCall], mut f: impl FnMut(Col)) {
        match o.k {
            K::Label | K::Jump => {}
            K::JumpNone => f(o.a),
            K::Load => {
                f(o.b);
                tables[o.a as usize].iter().for_each(|c| f(*c));
            }
            K::Tex => {
                let t = &tex[o.a as usize];
                f(t.sampler);
                t.coords.iter().chain(&t.compare).for_each(|c| f(*c));
                match &t.lod {
                    Lod::Auto(b) => b.iter().for_each(|c| f(*c)),
                    Lod::At(c) | Lod::Fetch(c) | Lod::Size(c) => f(*c),
                    Lod::Grad(g) => g.iter().for_each(|c| f(*c)),
                }
            }
            _ => {
                f(o.a);
                f(o.b);
                f(o.c);
            }
        }
    }

    /// Make one step of a product and the sum it is for.
    fn join(&mut self, roots: &[Col]) {
        let n = self.temps as usize;
        let (mut reads, mut writes) = (vec![0u32; n], vec![0u32; n]);
        let mut read = |c: Col| {
            if c & KIND == TEMP {
                reads[c as usize] += 1;
            }
        };
        roots.iter().for_each(|c| read(*c));
        for o in &self.ops {
            Build::reads(o, &self.tables, &self.tex, &mut read);
            match o.k {
                K::Jump | K::JumpNone | K::Label => {}
                K::Tex => self.tex[o.a as usize]
                    .d
                    .iter()
                    .filter(|d| **d != NOBODY)
                    .for_each(|d| writes[*d as usize] += 1),
                _ => writes[o.d as usize] += 1,
            }
        }
        // Where in this stretch without jumps a product was made.
        let mut made: HashMap<Col, usize> = HashMap::new();
        let mut gone = vec![false; self.ops.len()];
        for i in 0..self.ops.len() {
            let o = self.ops[i];
            let find = |c: Col| {
                let once = c & KIND == TEMP && reads[c as usize] == 1 && writes[c as usize] == 1;
                let j = *made.get(&c).filter(|_| once)?;
                let m = self.ops[j];
                // What it is made of must still be the same.
                let still = [m.a, m.b].iter().all(|x| {
                    let often = x & KIND == TEMP && writes[*x as usize] > 1;
                    !often
                        || self.ops[j + 1..i].iter().all(|p| {
                            p.d != *x || matches!(p.k, K::Jump | K::JumpNone | K::Label | K::Tex)
                        })
                });
                still.then_some((j, m))
            };
            let new = match o.k {
                K::Jump | K::JumpNone | K::Label => {
                    made.clear();
                    continue;
                }
                K::FMul => {
                    made.insert(o.d, i);
                    continue;
                }
                K::FAdd => find(o.a)
                    .map(|m| (K::FMadd, m, o.b))
                    .or_else(|| find(o.b).map(|m| (K::FMadd, m, o.a))),
                K::FSub => find(o.a)
                    .map(|m| (K::FMsub, m, o.b))
                    .or_else(|| find(o.b).map(|m| (K::FNmadd, m, o.a))),
                _ => None,
            };
            if let Some((k, (j, m), c)) = new {
                gone[j] = true;
                self.ops[i] = Op {
                    k,
                    d: o.d,
                    a: m.a,
                    b: m.b,
                    c,
                };
            }
        }
        let mut gone = gone.into_iter();
        self.ops.retain(|_| !gone.next().unwrap_or(false));
    }

    /// Leave out what nobody needs, and give the columns their places.
    /// `inputs` are how many there are; `out` says which columns are wanted
    /// in the end, and is told where they are then.
    pub fn finish(
        mut self,
        inputs: u32,
        code: &mut Code,
        wanted: &mut dyn FnMut(&mut dyn FnMut(&mut Col)),
    ) {
        let mut needed = vec![false; self.temps as usize];
        let mut uniform = vec![false; self.uniforms as usize];
        let mut read = vec![false; inputs as usize];
        let mut roots = Vec::new();
        wanted(&mut |c| roots.push(*c));
        let mut mark = |c: Col, needed: &mut Vec<bool>| -> bool {
            let at = (c & !KIND) as usize;
            match c & KIND {
                TEMP => !std::mem::replace(&mut needed[at], true),
                UNIFORM => {
                    uniform[at] = true;
                    false
                }
                _ => false,
            }
        };
        let note = |c: Col, read: &mut Vec<bool>| {
            if c & KIND == INPUT {
                read[(c & !KIND) as usize] = true;
            }
        };
        roots.iter().for_each(|c| {
            mark(*c, &mut needed);
        });
        // Until nothing new is needed: values go round in loops.
        loop {
            let mut more = false;
            for o in self.ops.iter().rev() {
                let used = match o.k {
                    K::Jump | K::JumpNone | K::Label => true,
                    K::Tex => self.tex[o.a as usize].d.iter().any(|d| needed[*d as usize]),
                    _ => needed[(o.d & !KIND) as usize],
                };
                if used {
                    Build::reads(o, &self.tables, &self.tex, |c| {
                        note(c, &mut read);
                        more |= mark(c, &mut needed)
                    });
                }
            }
            if !more {
                break;
            }
        }
        let tex = &self.tex;
        self.ops.retain(|o| match o.k {
            K::Jump | K::JumpNone | K::Label => true,
            K::Tex => tex[o.a as usize].d.iter().any(|d| needed[*d as usize]),
            _ => needed[o.d as usize],
        });
        for t in &mut self.tex {
            t.d.iter_mut()
                .filter(|d| !needed[**d as usize])
                .for_each(|d| *d = NOBODY);
        }
        self.join(&roots);
        for o in self.before.iter().rev() {
            if uniform[(o.d & !KIND) as usize] {
                for c in [o.a, o.b, o.c] {
                    if c & KIND == UNIFORM {
                        uniform[(c & !KIND) as usize] = true;
                    }
                }
            }
        }
        self.before.retain(|o| uniform[(o.d & !KIND) as usize]);
        // Jumps go to places, not to labels.
        let mut places = vec![0; self.labels as usize];
        let mut n = 0;
        for o in &self.ops {
            if o.k == K::Label {
                places[o.a as usize] = n;
            } else {
                n += 1;
            }
        }
        self.ops.retain(|o| o.k != K::Label);
        for o in &mut self.ops {
            match o.k {
                K::Jump => o.a = places[o.a as usize],
                K::JumpNone => o.b = places[o.b as usize],
                _ => {}
            }
        }
        // From where to where each is needed; in a loop to its end, if it
        // was there before.
        let temps = self.temps as usize;
        let (mut first, mut last) = (vec![usize::MAX; temps], vec![0usize; temps]);
        for (i, o) in self.ops.iter().enumerate() {
            let mut born = |d: Col| {
                let d = d as usize;
                first[d] = first[d].min(i);
                last[d] = last[d].max(i);
            };
            match o.k {
                K::Jump | K::JumpNone => {}
                K::Tex => self.tex[o.a as usize]
                    .d
                    .iter()
                    .filter(|d| **d != NOBODY)
                    .for_each(|d| born(*d)),
                _ => born(o.d),
            }
            Build::reads(o, &self.tables, &self.tex, |c| {
                if c & KIND == TEMP {
                    last[c as usize] = i;
                    first[c as usize] = first[c as usize].min(i);
                }
            });
        }
        let end = self.ops.len();
        for c in &roots {
            if c & KIND == TEMP {
                last[*c as usize] = end;
                first[*c as usize] = first[*c as usize].min(end);
            }
        }
        let loops: Vec<(usize, usize)> = self
            .ops
            .iter()
            .enumerate()
            .filter(|(i, o)| o.k == K::Jump && (o.a as usize) <= *i)
            .map(|(i, o)| (o.a as usize, i))
            .collect();
        loop {
            let mut more = false;
            for &(from, to) in &loops {
                for t in 0..temps {
                    if first[t] < from && last[t] >= from && last[t] < to {
                        last[t] = to;
                        more = true;
                    }
                }
            }
            if !more {
                break;
            }
        }
        // Constants, uniforms, inputs, then the rest, which share places.
        let consts = self.consts.len() as u32;
        let mut place = vec![0u32; self.uniforms as usize];
        let mut at = consts;
        for (u, p) in uniform.iter().zip(&mut place) {
            if *u {
                *p = at;
                at += 1;
            }
        }
        let first_input = at;
        let base = at + inputs;
        let mut order: Vec<usize> = (0..temps).filter(|t| first[*t] != usize::MAX).collect();
        order.sort_by_key(|t| first[*t]);
        let mut spot = vec![0u32; temps];
        let mut free: Vec<u32> = Vec::new();
        let mut busy: std::collections::BinaryHeap<std::cmp::Reverse<(usize, u32)>> =
            Default::default();
        let mut most = 0;
        for t in order {
            while let Some(std::cmp::Reverse((l, s))) = busy.peek().copied() {
                // Not the place that the same step still reads.
                if l >= first[t] {
                    break;
                }
                busy.pop();
                free.push(s);
            }
            let s = free.pop().unwrap_or_else(|| {
                most += 1;
                most - 1
            });
            spot[t] = base + s;
            busy.push(std::cmp::Reverse((last[t], s)));
        }
        let settle = |c: &mut Col| {
            let i = *c & !KIND;
            *c = match *c & KIND {
                TEMP => spot[i as usize],
                CONST => i,
                UNIFORM => place[i as usize],
                _ => first_input + i,
            }
        };
        for o in self.ops.iter_mut().chain(&mut self.before) {
            match o.k {
                K::Jump => {}
                K::JumpNone => settle(&mut o.a),
                K::Load => {
                    settle(&mut o.d);
                    settle(&mut o.b);
                }
                K::Tex => {}
                _ => [&mut o.d, &mut o.a, &mut o.b, &mut o.c]
                    .into_iter()
                    .for_each(settle),
            }
        }
        let kept: Vec<bool> = {
            let mut k = vec![false; self.tables.len()];
            let loads = self.ops.iter().filter(|o| o.k == K::Load);
            loads.for_each(|o| k[o.a as usize] = true);
            k
        };
        for (t, k) in self.tables.iter_mut().zip(kept) {
            if k {
                t.iter_mut().for_each(settle);
            } else {
                t.clear();
            }
        }
        for t in &mut self.tex {
            settle(&mut t.sampler);
            t.coords.iter_mut().chain(&mut t.compare).for_each(settle);
            t.d.iter_mut().filter(|d| **d != NOBODY).for_each(settle);
            match &mut t.lod {
                Lod::Auto(b) => b.iter_mut().for_each(settle),
                Lod::At(c) | Lod::Fetch(c) | Lod::Size(c) => settle(c),
                Lod::Grad(g) => g.iter_mut().for_each(settle),
            }
        }
        wanted(&mut |c| settle(c));
        let used = uniform.iter().zip(&place).enumerate();
        code.uniform_cols = used
            .filter(|(_, (u, _))| **u)
            .map(|(i, (_, p))| (i as u32, *p))
            .collect();
        code.consts = self.consts;
        code.settled = first_input as usize;
        code.before = self.before;
        code.ops = self.ops;
        code.tables = self.tables;
        code.tex = self.tex;
        code.columns = (base + most) as usize;
        code.read = read;
    }
}
