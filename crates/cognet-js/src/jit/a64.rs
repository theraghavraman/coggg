//! Writes machine code for 64-bit ARM processors, among them Apple's.
//! `x64.rs` has the same functions, and says what they do.

use super::asm::*;

pub const S0: G = 0;
pub const S1: G = 1;
pub const S2: G = 2;
pub const S3: G = 3;
pub const S4: G = 4;
pub const VM: G = 19;
pub const REGS: G = 20;
pub const FRAME: G = 21;
/// Those that a call leaves alone come first.
pub const G_HOMES: &[G] = &[
    22, 23, 24, 25, 26, 27, 28, 9, 10, 11, 12, 13, 14, 15, 5, 6, 7, 8,
];
pub const G_VOLATILE: &[G] = &[9, 10, 11, 12, 13, 14, 15, 5, 6, 7, 8];
pub const X0: F = 0;
pub const X1: F = 1;
pub const F_HOMES: &[F] = &[
    8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 2, 3,
    4, 5, 6, 7,
];
pub const F_KEPT: &[F] = &[8, 9, 10, 11, 12, 13, 14, 15];
pub const ARGS: [G; 4] = [0, 1, 2, 3];
/// How long a jump is.
pub const JUMP: usize = 4;

/// For this file's own use: two registers that nothing is kept in, and one
/// for numbers with a point. As an address, 31 is the stack; else it is 0.
const T0: G = 16;
const T1: G = 17;
const TF: F = 31;
const SP: G = 31;
const ZERO: G = 31;
const LINK: G = 30;

// What is to be put in later: how far a jump, a jump on a condition, or a
// place is away.
const FAR: u8 = 0;
const NEAR: u8 = 1;
const PLACE: u8 = 2;

const EQ: u32 = 0;
const NE: u32 = 1;
const VS: u32 = 6;

impl Asm {
    fn op(&mut self, v: u32) {
        self.buf.extend(v.to_le_bytes());
    }
    /// An instruction with three registers.
    fn rrr(&mut self, op: u32, d: u8, a: u8, b: u8) {
        self.op(op | (b as u32) << 16 | (a as u32) << 5 | d as u32);
    }
    fn rr(&mut self, op: u32, d: u8, a: u8) {
        self.op(op | (a as u32) << 5 | d as u32);
    }

    // ---- whole numbers ----

    pub fn imm(&mut self, d: G, v: u64) {
        let part = |i: u32| (v >> (16 * i)) as u32 & 0xFFFF;
        // Begin with all ones if that leaves less to do.
        let ones = (0..4).filter(|i| part(*i) == 0xFFFF).count();
        let zeros = (0..4).filter(|i| part(*i) == 0).count();
        let (skip, first) = if ones > zeros {
            (0xFFFF, 0x9280_0000)
        } else {
            (0, 0xD280_0000)
        };
        let mut begun = false;
        for i in 0..4 {
            let p = part(i);
            if p == skip {
                continue;
            }
            if begun {
                self.op(0xF280_0000 | i << 21 | p << 5 | d as u32);
            } else {
                let p = if skip == 0 { p } else { !p & 0xFFFF };
                self.op(first | i << 21 | p << 5 | d as u32);
                begun = true;
            }
        }
        if !begun {
            self.op(first | d as u32);
        }
    }
    pub fn mov(&mut self, d: G, s: G) {
        if d != s {
            self.rrr(0xAA00_0000, d, ZERO, s);
        }
    }
    pub fn mov32(&mut self, d: G, s: G) {
        self.rrr(0x2A00_0000, d, ZERO, s);
    }
    /// Read or write memory: `op` is the instruction with a place that is
    /// counted in its own size, `size` the power of two that this is.
    fn memory(&mut self, op: u32, size: u32, r: u8, b: G, off: i32) {
        let unit = 1 << size;
        if off >= 0 && off % unit == 0 && off / unit < 4096 {
            self.op(op | ((off / unit) as u32) << 10 | (b as u32) << 5 | r as u32);
        } else if (-256..256).contains(&off) {
            let op = op & !0x0100_0000;
            self.op(op | (off as u32 & 0x1FF) << 12 | (b as u32) << 5 | r as u32);
        } else {
            self.imm(T1, off as i64 as u64);
            let op = op & !0x0100_0000 | 0x0020_6800;
            self.op(op | (T1 as u32) << 16 | (b as u32) << 5 | r as u32);
        }
    }
    pub fn load(&mut self, w: Width, d: G, b: G, off: i32) {
        let (op, size) = match w {
            Width::W64 => (0xF940_0000, 3),
            Width::W32 => (0xB940_0000, 2),
            Width::U16 => (0x7940_0000, 1),
            Width::S16 => (0x79C0_0000, 1),
            Width::U8 => (0x3940_0000, 0),
            Width::S8 => (0x39C0_0000, 0),
        };
        self.memory(op, size, d, b, off);
    }
    pub fn store(&mut self, w: Width, s: G, b: G, off: i32) {
        let (op, size) = match w {
            Width::W64 => (0xF900_0000, 3),
            Width::W32 => (0xB900_0000, 2),
            Width::U16 | Width::S16 => (0x7900_0000, 1),
            Width::U8 | Width::S8 => (0x3900_0000, 0),
        };
        self.memory(op, size, s, b, off);
    }
    pub fn store_imm(&mut self, v: i32, b: G, off: i32) {
        let s = if v == 0 {
            ZERO
        } else {
            self.imm(T0, v as i64 as u64);
            T0
        };
        self.store(Width::W64, s, b, off);
    }
    pub fn store32_imm(&mut self, v: i32, b: G, off: i32) {
        let s = if v == 0 {
            ZERO
        } else {
            self.imm(T0, v as u32 as u64);
            T0
        };
        self.store(Width::W32, s, b, off);
    }
    pub fn index(&mut self, d: G, b: G, i: G, shift: u8) {
        self.rrr(0x8B00_0000 | (shift as u32) << 10, d, b, i);
    }
    pub fn object(&mut self, d: G, b: G, i: G) {
        self.index(T0, i, i, 2);
        self.index(d, b, T0, 4);
    }
    pub fn add64(&mut self, d: G, s: G) {
        self.rrr(0x8B00_0000, d, d, s);
    }
    /// Add or take away, with (`flags`) or without comparing. `wide` for 64
    /// bits.
    fn add_imm(&mut self, wide: bool, flags: bool, d: G, s: G, v: i32) {
        let w = (wide as u32) << 31 | (flags as u32) << 29;
        let n = v.unsigned_abs();
        let sub = if v < 0 { 0x4000_0000 } else { 0 };
        if n < 4096 {
            self.rr(0x1100_0000 | w | sub | n << 10, d, s);
        } else if n & 0xFFF == 0 && n < 1 << 24 {
            self.rr(0x1140_0000 | w | sub | (n >> 12) << 10, d, s);
        } else {
            debug_assert!(s != SP && d != SP || flags);
            self.imm(T1, v as i64 as u64);
            self.rrr(0x0B00_0000 | w, d, s, T1);
        }
    }
    pub fn add64_imm(&mut self, d: G, s: G, v: i32) {
        self.add_imm(true, false, d, s, v);
    }
    pub fn shl64(&mut self, d: G, by: u8) {
        let by = by as u32 & 63;
        self.rr(0xD340_0000 | ((64 - by) & 63) << 16 | (63 - by) << 10, d, d);
    }
    pub fn op32(&mut self, op: Alu, d: G, a: G, b: G) {
        let code = match op {
            Alu::Add => 0x0B00_0000,
            Alu::Sub => 0x4B00_0000,
            Alu::And => 0x0A00_0000,
            Alu::Or => 0x2A00_0000,
            Alu::Xor => 0x4A00_0000,
            Alu::Mul => 0x1B00_7C00,
        };
        self.rrr(code, d, a, b);
    }
    pub fn op32_imm(&mut self, op: Alu, d: G, a: G, v: i32) {
        match op {
            Alu::Add => self.add_imm(false, false, d, a, v),
            Alu::Sub if v != i32::MIN => self.add_imm(false, false, d, a, -v),
            _ => {
                self.imm(T0, v as u32 as u64);
                self.op32(op, d, a, T0);
            }
        }
    }
    pub fn op32_checked(&mut self, op: Alu, d: G, a: G, b: G, t: Label) {
        match op {
            Alu::Mul => {
                // All 64 bits, and see whether 32 are enough.
                self.rrr(0x9B20_7C00, d, a, b);
                self.rrr(0xEB20_C000, ZERO, d, d);
                self.near(NE, t);
                self.mov32(d, d);
            }
            Alu::Sub => {
                self.rrr(0x6B00_0000, d, a, b);
                self.near(VS, t);
            }
            _ => {
                self.rrr(0x2B00_0000, d, a, b);
                self.near(VS, t);
            }
        }
    }
    pub fn op32_imm_checked(&mut self, op: Alu, d: G, a: G, v: i32, t: Label) {
        if op == Alu::Add || (op == Alu::Sub && v != i32::MIN && v != 0) {
            let v = if op == Alu::Add { v } else { -v };
            self.add_imm(false, true, d, a, v);
            self.near(VS, t);
        } else {
            self.imm(T0, v as u32 as u64);
            self.op32_checked(op, d, a, T0, t);
        }
    }
    pub fn shift32(&mut self, op: Sh, d: G, a: G, b: G) {
        let code = match op {
            Sh::Left => 0x1AC0_2000,
            Sh::Right => 0x1AC0_2400,
            Sh::Signed => 0x1AC0_2800,
        };
        self.rrr(code, d, a, b);
    }
    pub fn shift32_imm(&mut self, op: Sh, d: G, a: G, by: u8) {
        let by = by as u32 & 31;
        if by == 0 {
            return self.mov32(d, a);
        }
        let code = match op {
            Sh::Left => 0x5300_0000 | (32 - by) << 16 | (31 - by) << 10,
            Sh::Right => 0x5300_7C00 | by << 16,
            Sh::Signed => 0x1300_7C00 | by << 16,
        };
        self.rr(code, d, a);
    }
    pub fn rest32(&mut self, d: G, a: G, b: G) {
        self.rrr(0x1AC0_0800, T0, a, b);
        self.rrr(0x1B00_8000 | (a as u32) << 10, d, T0, b);
    }

    // ---- comparing and going elsewhere ----

    pub fn cmp32(&mut self, a: G, b: G) {
        self.rrr(0x6B00_0000, ZERO, a, b);
    }
    pub fn cmp32_imm(&mut self, a: G, v: i32) {
        if v == i32::MIN {
            self.imm(T1, v as u32 as u64);
            self.cmp32(a, T1);
        } else if v == 0 {
            self.rr(0x7100_0000, ZERO, a);
        } else {
            self.add_imm(false, true, ZERO, a, -v);
        }
    }
    pub fn cmp64_zero(&mut self, a: G) {
        self.rr(0xF100_0000, ZERO, a);
    }
    pub fn cmp_mem_imm(&mut self, b: G, off: i32, v: i32) {
        self.load(Width::W32, T0, b, off);
        self.cmp32_imm(T0, v);
    }
    pub fn cmp64_mem(&mut self, a: G, b: G, off: i32) {
        self.load(Width::W64, T0, b, off);
        self.rrr(0xEB00_0000, ZERO, a, T0);
    }
    pub fn test_imm(&mut self, a: G, bits: i32) {
        self.imm(T0, bits as u32 as u64);
        self.rrr(0x6A00_0000, ZERO, a, T0);
    }
    fn code(c: Cond) -> u32 {
        match c {
            Cond::Eq => EQ,
            Cond::Ne => NE,
            Cond::AboveEq => 2,
            Cond::Below => 3,
            Cond::Above => 8,
            Cond::Ge => 10,
            Cond::Lt => 11,
            Cond::Gt => 12,
            Cond::Le => 13,
        }
    }
    fn fix(&mut self, t: Label, kind: u8, op: u32) {
        self.fixups.push((self.buf.len() as u32, t.0, kind));
        self.op(op);
    }
    fn near(&mut self, code: u32, t: Label) {
        self.fix(t, NEAR, 0x5400_0000 | code);
    }
    pub fn jump_if(&mut self, c: Cond, t: Label) {
        self.near(Self::code(c), t);
    }
    pub fn jump(&mut self, t: Label) {
        self.fix(t, FAR, 0x1400_0000);
    }
    pub fn jump_to(&mut self, g: G) {
        self.rr(0xD61F_0000, 0, g);
    }
    pub fn call(&mut self, t: Label) {
        self.fix(t, FAR, 0x9400_0000);
    }
    pub fn call_address(&mut self, at: u64) {
        self.imm(T0, at);
        self.rr(0xD63F_0000, 0, T0);
    }
    pub fn ret(&mut self) {
        self.rr(0xD65F_0000, 0, LINK);
    }
    pub fn address(&mut self, d: G, t: Label) {
        self.fix(t, PLACE, 0x1000_0000 | d as u32);
    }
    pub fn set_if(&mut self, d: G, c: Cond) {
        self.set_code(d, Self::code(c));
    }
    fn set_code(&mut self, d: G, code: u32) {
        self.rrr(0x1A80_0400 | (code ^ 1) << 12, d, ZERO, ZERO);
    }
    pub fn count(&mut self, b: G, off: i32, up: bool) {
        self.load(Width::W64, T0, b, off);
        self.add_imm(true, true, T0, T0, if up { 1 } else { -1 });
        self.store(Width::W64, T0, b, off);
    }
    pub fn count32_down(&mut self, b: G, off: i32) {
        self.load(Width::W32, T0, b, off);
        self.add_imm(false, true, T0, T0, -1);
        self.store(Width::W32, T0, b, off);
    }

    // ---- numbers with a point ----

    pub fn fload(&mut self, d: F, b: G, off: i32) {
        self.memory(0xFD40_0000, 3, d, b, off);
    }
    pub fn fstore(&mut self, s: F, b: G, off: i32) {
        self.memory(0xFD00_0000, 3, s, b, off);
    }
    pub fn fload32(&mut self, d: F, b: G, off: i32) {
        self.memory(0xBD40_0000, 2, d, b, off);
        self.rr(0x1E22_C000, d, d);
    }
    pub fn fstore32(&mut self, s: F, b: G, off: i32) {
        self.rr(0x1E62_4000, TF, s);
        self.memory(0xBD00_0000, 2, TF, b, off);
    }
    pub fn fmov(&mut self, d: F, s: F) {
        if d != s {
            self.rr(0x1E60_4000, d, s);
        }
    }
    pub fn fop(&mut self, op: Fop, d: F, a: F, b: F) {
        let code = match op {
            Fop::Add => 0x1E60_2800,
            Fop::Sub => 0x1E60_3800,
            Fop::Mul => 0x1E60_0800,
            Fop::Div => 0x1E60_1800,
        };
        self.rrr(code, d, a, b);
    }
    pub fn fsqrt(&mut self, d: F, s: F) {
        self.rr(0x1E61_C000, d, s);
    }
    pub fn fround(&mut self, r: Round, d: F, s: F) {
        let code = match r {
            Round::Down => 0x1E65_4000,
            Round::Up => 0x1E64_C000,
            Round::Zero => 0x1E65_C000,
        };
        self.rr(code, d, s);
    }
    pub fn supported() -> bool {
        true
    }
    pub fn fneg(&mut self, d: F, s: F) {
        self.rr(0x1E61_4000, d, s);
    }
    pub fn fabs(&mut self, d: F, s: F) {
        self.rr(0x1E60_C000, d, s);
    }
    pub fn fbits(&mut self, d: F, s: G) {
        self.rr(0x9E67_0000, d, s);
    }
    pub fn bits(&mut self, d: G, s: F) {
        self.rr(0x9E66_0000, d, s);
    }
    pub fn fimm(&mut self, d: F, v: f64) {
        if v.to_bits() == 0 {
            self.fbits(d, ZERO);
        } else {
            self.imm(T0, v.to_bits());
            self.fbits(d, T0);
        }
    }
    pub fn from_int(&mut self, d: F, s: G) {
        self.rr(0x1E62_0000, d, s);
    }
    pub fn from_uint(&mut self, d: F, s: G) {
        self.rr(0x1E63_0000, d, s);
    }
    pub fn to_int_exact(&mut self, d: G, s: F, t: Label) {
        self.rr(0x1E78_0000, d, s);
        self.from_int(TF, d);
        self.compare(TF, s);
        self.near(NE, t);
    }
    pub fn to_int32(&mut self, d: G, s: F, t: Label) {
        // What doesn't fit 64 bits becomes the largest or smallest that does:
        // the first comparison overflows for one, the second for the other.
        self.rr(0x9E78_0000, d, s);
        self.add_imm(true, true, ZERO, d, -1);
        self.rr(0xBA41_7801, 0, d);
        self.near(VS, t);
        self.mov32(d, d);
    }
    /// The nearest whole number from 0 to 255, for clamped bytes: 0 for what
    /// isn't a number. Uses X1 and S0; `s` isn't X1.
    pub fn to_byte(&mut self, d: G, s: F) {
        self.fimm(X1, 255.0);
        self.rrr(0x1E60_5800, X1, X1, s);
        self.rr(0x1E61_0000, d, X1);
    }
    fn compare(&mut self, a: F, b: F) {
        self.rrr(0x1E60_2000, 0, a, b);
    }
    /// What isn't a number compares as neither less, equal nor more.
    fn rel(r: Rel) -> u32 {
        match r {
            Rel::Lt => 4,
            Rel::Le => 9,
            Rel::Gt => 12,
            Rel::Ge => 10,
            Rel::NotLt => 5,
            Rel::NotLe => 8,
            Rel::NotGt => 13,
            Rel::NotGe => 11,
            Rel::Eq => EQ,
            Rel::Ne => NE,
        }
    }
    pub fn fjump(&mut self, r: Rel, a: F, b: F, t: Label) {
        self.compare(a, b);
        self.near(Self::rel(r), t);
    }
    pub fn fset(&mut self, r: Rel, d: G, a: F, b: F) {
        self.compare(a, b);
        self.set_code(d, Self::rel(r));
    }

    // ---- in and out ----

    pub fn gate(&mut self) -> Label {
        const GS: [G; 12] = [29, 30, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28];
        let size = (GS.len() + F_KEPT.len()) as i32 * 8;
        self.add64_imm(SP, SP, -size);
        self.saved(&GS, F_KEPT, true);
        self.mov(VM, ARGS[0]);
        self.mov(REGS, ARGS[1]);
        self.mov(FRAME, ARGS[2]);
        self.imm(S0, 1 << 30);
        self.jump_to(ARGS[3]);
        let out = self.label();
        self.bind(out);
        self.saved(&GS, F_KEPT, false);
        self.add64_imm(SP, SP, size);
        self.ret();
        out
    }
    pub fn land(&mut self, off: i32, how: u64, out: Label) {
        self.store(Width::W64, S0, VM, off);
        self.store(Width::W64, S1, VM, off + 8);
        self.imm(S0, how);
        self.jump(out);
    }
    pub fn save(&mut self, gs: &[G], fs: &[F]) {
        let (all, size) = Self::room(gs, fs);
        self.add64_imm(SP, SP, -size);
        self.saved(&all, fs, true);
    }
    pub fn unsave(&mut self, gs: &[G], fs: &[F]) {
        let (all, size) = Self::room(gs, fs);
        self.saved(&all, fs, false);
        self.add64_imm(SP, SP, size);
        self.ret();
    }
    /// What has to be saved, with where to go back to; and the space it needs.
    fn room(gs: &[G], fs: &[F]) -> (Vec<G>, i32) {
        let mut all = vec![LINK];
        all.extend(gs);
        let n = (all.len() + fs.len()).next_multiple_of(2);
        (all, n as i32 * 8)
    }
    fn saved(&mut self, gs: &[G], fs: &[F], store: bool) {
        for (i, g) in gs.iter().enumerate() {
            let off = i as i32 * 8;
            if store {
                self.store(Width::W64, *g, SP, off);
            } else {
                self.load(Width::W64, *g, SP, off);
            }
        }
        for (i, f) in fs.iter().enumerate() {
            let off = (gs.len() + i) as i32 * 8;
            if store {
                self.fstore(*f, SP, off);
            } else {
                self.fload(*f, SP, off);
            }
        }
    }

    pub(super) fn reaches(at: u32, kind: u8, t: u32) -> bool {
        let far = t as i64 - at as i64;
        let most = if kind == FAR { 1 << 27 } else { 1 << 20 };
        (-most..most).contains(&far)
    }
    pub(super) fn patch(&mut self, at: u32, kind: u8, target: u32) {
        let far = target.wrapping_sub(at);
        let bits = match kind {
            FAR => far >> 2 & 0x03FF_FFFF,
            NEAR => (far >> 2 & 0x7_FFFF) << 5,
            _ => (far & 3) << 29 | (far >> 2 & 0x7_FFFF) << 5,
        };
        let at = at as usize;
        let old = [0, 1, 2, 3].map(|i| self.buf[at + i]);
        let new = u32::from_le_bytes(old) | bits;
        self.buf[at..at + 4].copy_from_slice(&new.to_le_bytes());
    }
}
