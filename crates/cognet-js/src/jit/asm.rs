//! What both kinds of processors have in common for `x64.rs` and `a64.rs`.

/// A register for whole numbers and addresses, and one for numbers with a
/// point.
pub type G = u8;
pub type F = u8;

/// A place in the code, known sooner or later.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Label(pub u32);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Width {
    W64,
    W32,
    U16,
    S16,
    U8,
    S8,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Alu {
    Add,
    Sub,
    Mul,
    And,
    Or,
    Xor,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sh {
    Left,
    Signed,
    Right,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fop {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Round {
    Down,
    Up,
    Zero,
}

/// How two whole numbers compare; the last four without a sign.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cond {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Below,
    Above,
    AboveEq,
}

/// How two numbers compare. `NotLt` isn't `Ge`: with NaN neither `Lt` nor
/// `Ge` is so.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Rel {
    Lt,
    Le,
    Gt,
    Ge,
    NotLt,
    NotLe,
    NotGt,
    NotGe,
    Eq,
    Ne,
}

impl Rel {
    /// The same for whole numbers.
    pub fn cond(self) -> Cond {
        match self {
            Rel::Lt | Rel::NotGe => Cond::Lt,
            Rel::Le | Rel::NotGt => Cond::Le,
            Rel::Gt | Rel::NotLe => Cond::Gt,
            Rel::Ge | Rel::NotLt => Cond::Ge,
            Rel::Eq => Cond::Eq,
            Rel::Ne => Cond::Ne,
        }
    }
}

const UNKNOWN: u32 = u32::MAX;

#[derive(Default)]
pub struct Asm {
    pub buf: Vec<u8>,
    labels: Vec<u32>,
    /// Where an address is still missing: place, label, and what kind.
    pub(super) fixups: Vec<(u32, u32, u8)>,
}

impl Asm {
    /// Begin again, with so many labels.
    pub fn clear(&mut self, labels: usize) {
        self.buf.clear();
        self.fixups.clear();
        self.labels.clear();
        self.labels.resize(labels, UNKNOWN);
    }
    pub fn label(&mut self) -> Label {
        self.labels.push(UNKNOWN);
        Label(self.labels.len() as u32 - 1)
    }
    /// The label is here.
    pub fn bind(&mut self, l: Label) {
        debug_assert_eq!(self.labels[l.0 as usize], UNKNOWN);
        self.labels[l.0 as usize] = self.buf.len() as u32;
    }
    pub fn place(&self, l: Label) -> usize {
        self.labels[l.0 as usize] as usize
    }
    /// All labels are known: put them in. `false` if one is missing or too
    /// far away.
    pub fn finish(&mut self) -> bool {
        for (at, l, kind) in std::mem::take(&mut self.fixups) {
            let t = self.labels[l as usize];
            if t == UNKNOWN || !Self::reaches(at, kind, t) {
                return false;
            }
            self.patch(at, kind, t);
        }
        true
    }
    #[cfg(target_arch = "x86_64")]
    fn reaches(_: u32, _: u8, _: u32) -> bool {
        true
    }
}
