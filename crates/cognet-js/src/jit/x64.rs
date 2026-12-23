//! Writes machine code for x86-64. `a64.rs` has the same functions for ARM,
//! so that the compiler doesn't need to know which it is.

use super::asm::*;

pub const S0: G = 0; // rax
pub const S1: G = 1; // rcx
pub const S2: G = 2; // rdx
pub const S3: G = 6; // rsi
pub const S4: G = 7; // rdi
/// The engine, the running function's registers, and its frame.
pub const VM: G = 3; // rbx
pub const REGS: G = 5; // rbp
pub const FRAME: G = 15;
/// Those that hold a program's whole numbers and objects. The ones that a call
/// leaves alone come first.
pub const G_HOMES: &[G] = &[12, 13, 14, 8, 9, 10, 11];
/// And those it may change.
pub const G_VOLATILE: &[G] = &[8, 9, 10, 11];
pub const X0: F = 0;
pub const X1: F = 1;
pub const F_HOMES: &[F] = &[2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
pub const F_KEPT: &[F] = &[];
/// Where a function called from here finds its arguments.
pub const ARGS: [G; 4] = [7, 6, 2, 1];
const RSP: G = 4;
/// How long a jump is.
pub const JUMP: usize = 5;

impl Asm {
    fn u8(&mut self, b: u8) {
        self.buf.push(b);
    }
    fn u32(&mut self, v: u32) {
        self.buf.extend(v.to_le_bytes());
    }

    /// `op` with a register and a register or memory. `op`: up to three
    /// bytes, the last one first; `pre`: a byte that goes before all.
    fn rr(&mut self, pre: u8, w: bool, op: &[u8], reg: u8, rm: u8, byte: bool) {
        if pre != 0 {
            self.u8(pre);
        }
        let rex = 0x40 | (w as u8) << 3 | (reg >> 3) << 2 | (rm >> 3);
        if rex != 0x40 || (byte && (reg | rm) >= 4) {
            self.u8(rex);
        }
        self.buf.extend(op);
        self.u8(0xC0 | (reg & 7) << 3 | (rm & 7));
    }
    #[allow(clippy::too_many_arguments)]
    fn rm(&mut self, pre: u8, w: bool, op: &[u8], reg: u8, b: G, off: i32, byte: bool) {
        if pre != 0 {
            self.u8(pre);
        }
        let rex = 0x40 | (w as u8) << 3 | (reg >> 3) << 2 | (b >> 3);
        if rex != 0x40 || (byte && reg >= 4) {
            self.u8(rex);
        }
        self.buf.extend(op);
        let small = i8::try_from(off).is_ok();
        let mode = if off == 0 && b & 7 != 5 {
            0
        } else if small {
            1
        } else {
            2
        };
        self.u8(mode << 6 | (reg & 7) << 3 | (b & 7));
        if b & 7 == RSP {
            self.u8(0x24);
        }
        match mode {
            0 => {}
            1 => self.u8(off as u8),
            _ => self.u32(off as u32),
        }
    }

    // ---- whole numbers ----

    pub fn imm(&mut self, d: G, v: u64) {
        if v == 0 {
            self.rr(0, false, &[0x31], d, d, false);
        } else if v <= u32::MAX as u64 {
            if d >= 8 {
                self.u8(0x41);
            }
            self.u8(0xB8 | (d & 7));
            self.u32(v as u32);
        } else {
            self.u8(0x48 | (d >> 3));
            self.u8(0xB8 | (d & 7));
            self.buf.extend(v.to_le_bytes());
        }
    }
    pub fn mov(&mut self, d: G, s: G) {
        if d != s {
            self.rr(0, true, &[0x89], s, d, false);
        }
    }
    /// The upper half becomes 0.
    pub fn mov32(&mut self, d: G, s: G) {
        self.rr(0, false, &[0x89], s, d, false);
    }
    pub fn load(&mut self, w: Width, d: G, b: G, off: i32) {
        match w {
            Width::W64 => self.rm(0, true, &[0x8B], d, b, off, false),
            Width::W32 => self.rm(0, false, &[0x8B], d, b, off, false),
            Width::U16 => self.rm(0, false, &[0x0F, 0xB7], d, b, off, false),
            Width::S16 => self.rm(0, false, &[0x0F, 0xBF], d, b, off, false),
            Width::U8 => self.rm(0, false, &[0x0F, 0xB6], d, b, off, false),
            Width::S8 => self.rm(0, false, &[0x0F, 0xBE], d, b, off, false),
        }
    }
    pub fn store(&mut self, w: Width, s: G, b: G, off: i32) {
        match w {
            Width::W64 => self.rm(0, true, &[0x89], s, b, off, false),
            Width::W32 => self.rm(0, false, &[0x89], s, b, off, false),
            Width::U16 | Width::S16 => self.rm(0x66, false, &[0x89], s, b, off, false),
            Width::U8 | Width::S8 => self.rm(0, false, &[0x88], s, b, off, true),
        }
    }
    /// Store a small number, 64 bits wide.
    pub fn store_imm(&mut self, v: i32, b: G, off: i32) {
        self.rm(0, true, &[0xC7], 0, b, off, false);
        self.u32(v as u32);
    }
    pub fn store32_imm(&mut self, v: i32, b: G, off: i32) {
        self.rm(0, false, &[0xC7], 0, b, off, false);
        self.u32(v as u32);
    }
    /// `d = b + i * 2^shift`; `d` may be `b` or `i`.
    pub fn index(&mut self, d: G, b: G, i: G, shift: u8) {
        if shift <= 3 {
            let rex = 0x48 | (d >> 3) << 2 | (i >> 3) << 1 | (b >> 3);
            self.u8(rex);
            self.u8(0x8D);
            let mode = if b & 7 == 5 { 1 } else { 0 };
            self.u8(mode << 6 | (d & 7) << 3 | 4);
            self.u8(shift << 6 | (i & 7) << 3 | (b & 7));
            if mode == 1 {
                self.u8(0);
            }
        } else {
            debug_assert!(d != b || d == i);
            self.mov(d, i);
            self.shift64(d, shift);
            self.rr(0, true, &[0x01], b, d, false);
        }
    }
    fn shift64(&mut self, d: G, by: u8) {
        self.rr(0, true, &[0xC1], 4, d, false);
        self.u8(by);
    }
    /// `d = b + i * 80`, the size of an object. `d` isn't `b`.
    pub fn object(&mut self, d: G, b: G, i: G) {
        self.index(d, i, i, 2);
        self.shift64(d, 4);
        self.rr(0, true, &[0x01], b, d, false);
    }
    pub fn add64(&mut self, d: G, s: G) {
        self.rr(0, true, &[0x01], s, d, false);
    }
    pub fn add64_imm(&mut self, d: G, s: G, v: i32) {
        if d == s {
            self.group1(true, 0, d, v);
        } else {
            self.rm(0, true, &[0x8D], d, s, v, false);
        }
    }
    /// Shift 64 bits to the left.
    pub fn shl64(&mut self, d: G, by: u8) {
        self.shift64(d, by);
    }
    fn group1(&mut self, w: bool, op: u8, d: G, v: i32) {
        if i8::try_from(v).is_ok() {
            self.rr(0, w, &[0x83], op, d, false);
            self.u8(v as u8);
        } else {
            self.rr(0, w, &[0x81], op, d, false);
            self.u32(v as u32);
        }
    }
    pub fn op32(&mut self, op: Alu, d: G, a: G, b: G) {
        let code: &[u8] = match op {
            Alu::Add => &[0x03],
            Alu::Sub => &[0x2B],
            Alu::And => &[0x23],
            Alu::Or => &[0x0B],
            Alu::Xor => &[0x33],
            Alu::Mul => &[0x0F, 0xAF],
        };
        if d == a {
            self.rr(0, false, code, d, b, false);
        } else if d == b {
            if matches!(op, Alu::Sub) {
                // d = a - d: turn the sign, then add.
                self.rr(0, false, &[0xF7], 3, d, false);
                self.rr(0, false, &[0x03], d, a, false);
            } else {
                self.rr(0, false, code, d, a, false);
            }
        } else {
            self.mov32(d, a);
            self.rr(0, false, code, d, b, false);
        }
    }
    pub fn op32_imm(&mut self, op: Alu, d: G, a: G, v: i32) {
        if matches!(op, Alu::Mul) {
            self.rr(0, false, &[0x69], d, a, false);
            self.u32(v as u32);
            return;
        }
        if d != a {
            self.mov32(d, a);
        }
        let n = match op {
            Alu::Add => 0,
            Alu::Or => 1,
            Alu::And => 4,
            Alu::Sub => 5,
            _ => 6,
        };
        self.group1(false, n, d, v);
    }
    /// The same, and on to `t` if it doesn't fit 32 bits. `d` is changed
    /// then too, and is neither `a` nor `b`.
    pub fn op32_checked(&mut self, op: Alu, d: G, a: G, b: G, t: Label) {
        debug_assert!(d != a && d != b);
        self.op32(op, d, a, b);
        self.jcc(0, t);
    }
    pub fn op32_imm_checked(&mut self, op: Alu, d: G, a: G, v: i32, t: Label) {
        debug_assert!(d != a);
        self.op32_imm(op, d, a, v);
        self.jcc(0, t);
    }
    /// Shift by a register; uses S1. `d` isn't `b` or S1.
    pub fn shift32(&mut self, op: Sh, d: G, a: G, b: G) {
        self.mov32(S1, b);
        if d != a {
            self.mov32(d, a);
        }
        let n = Self::shift_code(op);
        self.rr(0, false, &[0xD3], n, d, false);
    }
    pub fn shift32_imm(&mut self, op: Sh, d: G, a: G, by: u8) {
        self.mov32(d, a);
        if by != 0 {
            let n = Self::shift_code(op);
            self.rr(0, false, &[0xC1], n, d, false);
            self.u8(by);
        }
    }
    fn shift_code(op: Sh) -> u8 {
        match op {
            Sh::Left => 4,
            Sh::Right => 5,
            Sh::Signed => 7,
        }
    }
    /// The rest of `a / b`, both more than 0. Uses S0 and S2; `b` is neither.
    pub fn rest32(&mut self, d: G, a: G, b: G) {
        self.mov32(0, a);
        self.rr(0, false, &[0x31], 2, 2, false);
        self.rr(0, false, &[0xF7], 6, b, false);
        self.mov32(d, 2);
    }

    // ---- comparing and going elsewhere ----

    pub fn cmp32(&mut self, a: G, b: G) {
        self.rr(0, false, &[0x3B], a, b, false);
    }
    pub fn cmp32_imm(&mut self, a: G, v: i32) {
        if v == 0 {
            self.rr(0, false, &[0x85], a, a, false);
        } else {
            self.group1(false, 7, a, v);
        }
    }
    pub fn cmp64_zero(&mut self, a: G) {
        self.rr(0, true, &[0x85], a, a, false);
    }
    /// Compare 32 bits in memory with a number.
    pub fn cmp_mem_imm(&mut self, b: G, off: i32, v: i32) {
        if i8::try_from(v).is_ok() {
            self.rm(0, false, &[0x83], 7, b, off, false);
            self.u8(v as u8);
        } else {
            self.rm(0, false, &[0x81], 7, b, off, false);
            self.u32(v as u32);
        }
    }
    /// Compare 64 bits of a register with memory.
    pub fn cmp64_mem(&mut self, a: G, b: G, off: i32) {
        self.rm(0, true, &[0x3B], a, b, off, false);
    }
    /// Are any of these bits set? Then `Ne`.
    pub fn test_imm(&mut self, a: G, bits: i32) {
        self.rr(0, false, &[0xF7], 0, a, false);
        self.u32(bits as u32);
    }
    fn code(c: Cond) -> u8 {
        match c {
            Cond::Eq => 4,
            Cond::Ne => 5,
            Cond::Lt => 12,
            Cond::Ge => 13,
            Cond::Le => 14,
            Cond::Gt => 15,
            Cond::Below => 2,
            Cond::AboveEq => 3,
            Cond::Above => 7,
        }
    }
    fn jcc(&mut self, n: u8, t: Label) {
        self.u8(0x0F);
        self.u8(0x80 | n);
        self.fix(t);
    }
    fn fix(&mut self, t: Label) {
        self.fixups.push((self.buf.len() as u32, t.0, 0));
        self.u32(0);
    }
    pub fn jump_if(&mut self, c: Cond, t: Label) {
        self.jcc(Self::code(c), t);
    }
    pub fn jump(&mut self, t: Label) {
        self.u8(0xE9);
        self.fix(t);
    }
    pub fn jump_to(&mut self, g: G) {
        self.rr(0, false, &[0xFF], 4, g, false);
    }
    pub fn call(&mut self, t: Label) {
        self.u8(0xE8);
        self.fix(t);
    }
    /// Call a function of the engine; uses S0.
    pub fn call_address(&mut self, at: u64) {
        self.imm(S0, at);
        self.rr(0, false, &[0xFF], 2, S0, false);
    }
    pub fn ret(&mut self) {
        self.u8(0xC3);
    }
    /// The address of a label.
    pub fn address(&mut self, d: G, t: Label) {
        self.u8(0x48 | (d >> 3) << 2);
        self.u8(0x8D);
        self.u8((d & 7) << 3 | 5);
        self.fix(t);
    }
    /// 1 if so, else 0.
    pub fn set_if(&mut self, d: G, c: Cond) {
        self.set_code(d, Self::code(c));
    }
    fn set_code(&mut self, d: G, n: u8) {
        self.rr(0, false, &[0x0F, 0x90 | n], 0, d, true);
        self.rr(0, false, &[0x0F, 0xB6], d, d, true);
    }
    /// One more (or fewer) of 64 bits in memory; compares with 0.
    pub fn count(&mut self, b: G, off: i32, up: bool) {
        self.rm(0, true, &[0xFF], !up as u8, b, off, false);
    }
    /// One fewer of 32 bits in memory; compares with 0.
    pub fn count32_down(&mut self, b: G, off: i32) {
        self.rm(0, false, &[0xFF], 1, b, off, false);
    }

    // ---- numbers with a point ----

    pub fn fload(&mut self, d: F, b: G, off: i32) {
        self.rm(0xF2, false, &[0x0F, 0x10], d, b, off, false);
    }
    pub fn fstore(&mut self, s: F, b: G, off: i32) {
        self.rm(0xF2, false, &[0x0F, 0x11], s, b, off, false);
    }
    /// From 32 bits, and to them (which changes X0 if it isn't `s`).
    pub fn fload32(&mut self, d: F, b: G, off: i32) {
        self.rm(0xF3, false, &[0x0F, 0x5A], d, b, off, false);
    }
    pub fn fstore32(&mut self, s: F, b: G, off: i32) {
        self.rr(0xF2, false, &[0x0F, 0x5A], X0, s, false);
        self.rm(0xF3, false, &[0x0F, 0x11], X0, b, off, false);
    }
    pub fn fmov(&mut self, d: F, s: F) {
        if d != s {
            self.rr(0, false, &[0x0F, 0x28], d, s, false);
        }
    }
    /// `d` isn't `b` unless it is `a` too, or the order doesn't matter.
    pub fn fop(&mut self, op: Fop, d: F, a: F, b: F) {
        let n = match op {
            Fop::Add => 0x58,
            Fop::Mul => 0x59,
            Fop::Sub => 0x5C,
            Fop::Div => 0x5E,
        };
        if d == b && d != a {
            if matches!(op, Fop::Add | Fop::Mul) {
                self.rr(0xF2, false, &[0x0F, n], d, a, false);
            } else {
                debug_assert!(a != X0 && b != X0);
                self.fmov(X0, b);
                self.fmov(d, a);
                self.rr(0xF2, false, &[0x0F, n], d, X0, false);
            }
            return;
        }
        self.fmov(d, a);
        self.rr(0xF2, false, &[0x0F, n], d, b, false);
    }
    pub fn fsqrt(&mut self, d: F, s: F) {
        self.rr(0xF2, false, &[0x0F, 0x51], d, s, false);
    }
    /// Needs SSE 4.1; see `supported`.
    pub fn fround(&mut self, r: Round, d: F, s: F) {
        self.rr(0x66, false, &[0x0F, 0x3A, 0x0B], d, s, false);
        self.u8(match r {
            Round::Down => 9,
            Round::Up => 10,
            Round::Zero => 11,
        });
    }
    pub fn supported() -> bool {
        std::arch::is_x86_feature_detected!("sse4.1")
    }
    /// Uses S0 and X0; `s` isn't X0.
    pub fn fneg(&mut self, d: F, s: F) {
        self.imm(S0, 1 << 63);
        self.fbits(X0, S0);
        if d == s {
            self.rr(0x66, false, &[0x0F, 0x57], d, X0, false);
        } else {
            self.fmov(d, s);
            self.rr(0x66, false, &[0x0F, 0x57], d, X0, false);
        }
    }
    pub fn fabs(&mut self, d: F, s: F) {
        self.imm(S0, !(1 << 63));
        self.fbits(X0, S0);
        self.fmov(d, s);
        self.rr(0x66, false, &[0x0F, 0x54], d, X0, false);
    }
    /// The bits of a whole register, as they are.
    pub fn fbits(&mut self, d: F, s: G) {
        self.rr(0x66, true, &[0x0F, 0x6E], d, s, false);
    }
    pub fn bits(&mut self, d: G, s: F) {
        self.rr(0x66, true, &[0x0F, 0x7E], s, d, false);
    }
    /// Uses S0.
    pub fn fimm(&mut self, d: F, v: f64) {
        if v.to_bits() == 0 {
            self.rr(0, false, &[0x0F, 0x57], d, d, false);
        } else {
            self.imm(S0, v.to_bits());
            self.fbits(d, S0);
        }
    }
    pub fn from_int(&mut self, d: F, s: G) {
        self.rr(0, false, &[0x0F, 0x57], d, d, false);
        self.rr(0xF2, false, &[0x0F, 0x2A], d, s, false);
    }
    /// From 32 bits without a sign; the upper half of `s` is 0.
    pub fn from_uint(&mut self, d: F, s: G) {
        self.rr(0, false, &[0x0F, 0x57], d, d, false);
        self.rr(0xF2, true, &[0x0F, 0x2A], d, s, false);
    }
    /// The whole number that `s` is, or on to `t` if it isn't one of 32
    /// bits. A minus in front of 0 is lost. Uses X1; `s` isn't that.
    pub fn to_int_exact(&mut self, d: G, s: F, t: Label) {
        self.rr(0xF2, false, &[0x0F, 0x2C], d, s, false);
        self.from_int(X1, d);
        self.rr(0x66, false, &[0x0F, 0x2E], X1, s, false);
        self.jcc(5, t);
        self.jcc(10, t);
    }
    /// `ToInt32`, or on to `t` for very large numbers.
    pub fn to_int32(&mut self, d: G, s: F, t: Label) {
        self.rr(0xF2, true, &[0x0F, 0x2C], d, s, false);
        self.group1(true, 7, d, 1);
        self.jcc(0, t);
        self.mov32(d, d);
    }
    /// The nearest whole number from 0 to 255, for clamped bytes: 0 for what
    /// isn't a number. Uses X0, X1 and S0; `s` isn't X1.
    pub fn to_byte(&mut self, d: G, s: F) {
        self.fimm(X1, 255.0);
        // Both of these take the second one if either is no number.
        self.rr(0xF2, false, &[0x0F, 0x5D], X1, s, false);
        self.fimm(X0, 0.0);
        self.rr(0xF2, false, &[0x0F, 0x5F], X1, X0, false);
        self.rr(0xF2, false, &[0x0F, 0x2D], d, X1, false);
    }
    /// Compare, and go to `t` if it is so. What isn't a number is never less,
    /// equal or more.
    pub fn fjump(&mut self, r: Rel, a: F, b: F, t: Label) {
        let (x, y, n) = match r {
            Rel::Lt => (b, a, 7),
            Rel::Le => (b, a, 3),
            Rel::Gt => (a, b, 7),
            Rel::Ge => (a, b, 3),
            Rel::NotLt => (b, a, 6),
            Rel::NotLe => (b, a, 2),
            Rel::NotGt => (a, b, 6),
            Rel::NotGe => (a, b, 2),
            Rel::Eq | Rel::Ne => (a, b, 0),
        };
        self.rr(0x66, false, &[0x0F, 0x2E], x, y, false);
        match r {
            Rel::Eq => {
                let no = self.label();
                self.jcc(10, no);
                self.jcc(4, t);
                self.bind(no);
            }
            Rel::Ne => {
                self.jcc(10, t);
                self.jcc(5, t);
            }
            _ => self.jcc(n, t),
        }
    }
    /// 1 or 0 instead of going somewhere. Not for `Eq` and `Ne`.
    pub fn fset(&mut self, r: Rel, d: G, a: F, b: F) {
        let (x, y, n) = match r {
            Rel::Lt => (b, a, 7),
            Rel::Le => (b, a, 3),
            Rel::Gt => (a, b, 7),
            _ => (a, b, 3),
        };
        self.rr(0x66, false, &[0x0F, 0x2E], x, y, false);
        self.set_code(d, n);
    }

    // ---- in and out ----

    fn push(&mut self, g: G) {
        if g >= 8 {
            self.u8(0x41);
        }
        self.u8(0x50 | (g & 7));
    }
    fn pop(&mut self, g: G) {
        if g >= 8 {
            self.u8(0x41);
        }
        self.u8(0x58 | (g & 7));
    }
    /// The way in: a function that takes the engine, the registers, the frame
    /// and where to go. The way out, with a number for whoever called, is at
    /// the label.
    pub fn gate(&mut self) -> Label {
        const SAVED: [G; 6] = [3, 5, 12, 13, 14, 15];
        for g in SAVED {
            self.push(g);
        }
        self.group1(true, 5, RSP, 8);
        self.mov(VM, ARGS[0]);
        self.mov(REGS, ARGS[1]);
        self.mov(FRAME, ARGS[2]);
        // All arguments are there.
        self.imm(S0, 1 << 30);
        self.jump_to(ARGS[3]);
        let out = self.label();
        self.bind(out);
        self.group1(true, 0, RSP, 8);
        for g in SAVED.into_iter().rev() {
            self.pop(g);
        }
        self.ret();
        out
    }
    /// A function that Rust called is done: put what it gives away, and go
    /// back with this number.
    pub fn land(&mut self, off: i32, how: u64, out: Label) {
        self.store(Width::W64, S0, VM, off);
        self.store(Width::W64, S1, VM, off + 8);
        self.imm(S0, how);
        self.jump(out);
    }
    /// Around a call that must leave these alone.
    pub fn save(&mut self, gs: &[G], fs: &[F]) {
        // The return address makes it odd.
        let n = (gs.len() + fs.len()) as i32 | 1;
        self.group1(true, 5, RSP, n * 8);
        self.saved(gs, fs, true);
    }
    pub fn unsave(&mut self, gs: &[G], fs: &[F]) {
        self.saved(gs, fs, false);
        let n = (gs.len() + fs.len()) as i32 | 1;
        self.group1(true, 0, RSP, n * 8);
        self.ret();
    }
    fn saved(&mut self, gs: &[G], fs: &[F], store: bool) {
        for (i, g) in gs.iter().enumerate() {
            let off = i as i32 * 8;
            if store {
                self.store(Width::W64, *g, RSP, off);
            } else {
                self.load(Width::W64, *g, RSP, off);
            }
        }
        for (i, f) in fs.iter().enumerate() {
            let off = (gs.len() + i) as i32 * 8;
            if store {
                self.fstore(*f, RSP, off);
            } else {
                self.fload(*f, RSP, off);
            }
        }
    }

    /// Put addresses where labels were meant.
    pub(super) fn patch(&mut self, at: u32, _: u8, target: u32) {
        let v = target.wrapping_sub(at + 4);
        self.buf[at as usize..][..4].copy_from_slice(&v.to_le_bytes());
    }
}
