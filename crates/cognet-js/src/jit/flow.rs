//! What each instruction reads and writes, and which registers are still
//! wanted where.

use crate::code::{Code, Handler, Op, R};

/// A set of registers.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Set(pub [u64; 4]);

impl Set {
    pub const ALL: Set = Set([u64::MAX; 4]);
    pub fn has(&self, r: R) -> bool {
        self.0[r as usize / 64] >> (r % 64) & 1 != 0
    }
    pub fn add(&mut self, r: R) {
        self.0[r as usize / 64] |= 1 << (r % 64);
    }
    pub fn range(&mut self, from: usize, to: usize) {
        for r in from..to.min(256) {
            self.add(r as R);
        }
    }
    fn join(&mut self, o: &Set) -> bool {
        let before = *self;
        for (a, b) in self.0.iter_mut().zip(o.0) {
            *a |= b;
        }
        *self != before
    }
    fn only(&mut self, o: &Set) {
        for (a, b) in self.0.iter_mut().zip(o.0) {
            *a &= b;
        }
    }
}

/// What an instruction reads and writes. `sure` says that this is all; if
/// not, it may do anything to any register.
#[derive(Default)]
pub struct Effect {
    pub reads: Set,
    pub writes: Set,
    pub sure: bool,
    /// Where it jumps, nothing was written.
    pub maybe: bool,
}

pub fn effect(op: Op) -> Effect {
    use Op::*;
    let mut e = Effect {
        sure: true,
        ..Default::default()
    };
    macro_rules! rw {
        ([$($r:expr),*] [$($w:expr),*]) => {{
            $(e.reads.add($r);)*
            $(e.writes.add($w);)*
        }};
    }
    match op {
        Move { d, s } | ToText { d, s } | TypeOf { d, s } | Not { d, s } => rw!([s][d]),
        Neg { d, s }
        | ToNumber { d, s }
        | ToNumeric { d, s }
        | BitNot { d, s }
        | Inc { d, s }
        | Dec { d, s }
        | ToKey { d, s } => rw!([s][d]),
        PostInc { d, s } | PostDec { d, s } => rw!([s] [d, s]),
        K { d, .. }
        | Int { d, .. }
        | Undef { d }
        | Null { d }
        | Bool { d, .. }
        | Empty { d }
        | SaveEnv { d }
        | GetEnv { d, .. }
        | GetEnvChecked { d, .. }
        | GetGlobal { d, .. }
        | TryGlobal { d, .. }
        | DeleteGlobal { d, .. }
        | GetImport { d, .. }
        | NewPrivate { d, .. }
        | NewObject { d, .. }
        | NewArray { d, .. }
        | Closure { d, .. }
        | Regex { d, .. }
        | TemplateObject { d, .. }
        | RestArgs { d, .. }
        | Itself { d }
        | NewTarget { d }
        | ImportMeta { d } => rw!([][d]),
        Clear { a, b } => e.writes.range(a as usize, b as usize),
        PushEnv { .. } | PopEnv { .. } | CloneEnv | Safe | Jump { .. } => {}
        RestoreEnv { s }
        | SetEnv { s, .. }
        | Check { s, .. }
        | CheckUnset { s }
        | SetGlobal { s, .. }
        | InitGlobal { s, .. }
        | NeedObject { s }
        | NeedBase { s }
        | CheckObject { s }
        | Throw { s }
        | Ret { s } => rw!([s] []),
        // A constructor gives back `this`.
        RetUndef => rw!([0] []),
        RetThis { s, this } => rw!([s, this] []),
        Get { d, o, .. } | Length { d, o, .. } => rw!([o][d]),
        Set { o, s, .. } | Define { o, s, .. } | SetProto { o, s } | Spread { o, s } => {
            rw!([o, s] [])
        }
        GetAt { d, o, k } | Delete { d, o, k } | HasPrivate { d, o, k } => rw!([o, k][d]),
        GetPrivate { d, o, k } => rw!([o, k][d]),
        SetAt { o, k, s } | SetPrivate { o, k, s } | AddPrivate { o, k, s } => rw!([o, k, s] []),
        DefineAt { o, k, s } => rw!([o, k, s] []),
        Method { o, k, f, .. } => rw!([o, k, f] []),
        Push { a, s } => rw!([a, s] []),
        PushHole { a } | ListFrom { a, .. } => rw!([a] []),
        SetHome { f, home } => rw!([f, home] []),
        SetFields { class, f } => rw!([class, f] []),
        GetFields { d, class } => rw!([class][d]),
        Text { d, from, n } => {
            e.reads.range(from as usize, from as usize + n as usize);
            e.writes.add(d);
        }
        Call { d, base, n } | New { d, base, n } => {
            e.reads.range(base as usize, base as usize + 2 + n as usize);
            // The function that is called has its registers there.
            e.writes.range(base as usize + 1, 256);
            e.writes.add(d);
        }
        Super { d, base, n, nt } => {
            e.reads.range(base as usize, base as usize + 2 + n as usize);
            e.reads.add(nt);
            e.writes.range(base as usize + 1, 256);
            e.writes.add(d);
        }
        Add { d, a, b }
        | Sub { d, a, b }
        | Mul { d, a, b }
        | Div { d, a, b }
        | Mod { d, a, b }
        | Exp { d, a, b }
        | BitAnd { d, a, b }
        | BitOr { d, a, b }
        | BitXor { d, a, b }
        | Shl { d, a, b }
        | Shr { d, a, b }
        | UShr { d, a, b }
        | Lt { d, a, b }
        | Le { d, a, b }
        | Gt { d, a, b }
        | Ge { d, a, b }
        | Eq { d, a, b }
        | Ne { d, a, b }
        | SEq { d, a, b }
        | SNe { d, a, b }
        | InstanceOf { d, a, b }
        | In { d, a, b } => rw!([a, b][d]),
        AddI { d, a, .. }
        | BitAndI { d, a, .. }
        | ShrI { d, a, .. }
        | ShlI { d, a, .. }
        | UShrI { d, a, .. }
        | BitOrI { d, a, .. }
        | AddN { d, a, .. }
        | MulI { d, a, .. } => rw!([a][d]),
        JTrue { s, .. }
        | JFalse { s, .. }
        | JNullish { s, .. }
        | JNotNullish { s, .. }
        | JUndef { s, .. }
        | JNotUndef { s, .. }
        | JNull { s, .. }
        | JNotNull { s, .. } => rw!([s] []),
        JLt { a, b, .. }
        | JLe { a, b, .. }
        | JGt { a, b, .. }
        | JGe { a, b, .. }
        | JNotLt { a, b, .. }
        | JNotLe { a, b, .. }
        | JNotGt { a, b, .. }
        | JNotGe { a, b, .. }
        | JSEq { a, b, .. }
        | JSNe { a, b, .. }
        | JEq { a, b, .. }
        | JNe { a, b, .. } => rw!([a, b] []),
        JLtI { a, .. }
        | JNotLtI { a, .. }
        | JLeI { a, .. }
        | JNotLeI { a, .. }
        | JGtI { a, .. }
        | JNotGtI { a, .. }
        | JGeI { a, .. }
        | JNotGeI { a, .. }
        | JSEqI { a, .. }
        | JSNeI { a, .. }
        | JEqI { a, .. }
        | JNeI { a, .. } => rw!([a] []),
        Iter { d, s } => rw!([s] [d, d + 1, d + 2]),
        Step { it, d, .. } => {
            rw!([it, it + 1, it + 2] [it + 1, it + 2, d]);
            e.maybe = true;
        }
        Close { it, .. } => rw!([it, it + 1, it + 2] []),
        ForIn { d, s } => rw!([s][d]),
        ForInNext { it, d, .. } => {
            rw!([it][d]);
            e.maybe = true;
        }
        // It looks at all arguments.
        Args { d, .. } => {
            e.reads = self::Set::ALL;
            e.writes.add(d);
        }
        _ => {
            e.reads = self::Set::ALL;
            e.writes = self::Set::ALL;
            e.sure = false;
        }
    }
    e
}

/// Whether nothing comes right after it.
pub fn ends(op: Op) -> bool {
    matches!(
        op,
        Op::Jump { .. } | Op::Ret { .. } | Op::RetUndef | Op::RetThis { .. } | Op::Throw { .. }
    )
}

pub fn target(mut op: Op) -> Option<usize> {
    op.target().map(|t| *t as usize)
}

/// For each instruction, the registers whose values may still be read from
/// there on.
pub fn wanted(code: &Code) -> Vec<Set> {
    let n = code.ops.len();
    let mut want = vec![Set::default(); n + 1];
    // What each does, looked up once: does the next one follow, where does it
    // jump, what is written for sure and what is read.
    let does: Vec<_> = code
        .ops
        .iter()
        .map(|&op| {
            let e = effect(op);
            let sure = e.sure && !e.maybe;
            let kept = Set(e.writes.0.map(|w| if sure { !w } else { u64::MAX }));
            (!ends(op), target(op), kept, e.reads)
        })
        .collect();
    // The handlers there, for stretches that have the same ones.
    let mut edges: Vec<usize> = code
        .handlers
        .iter()
        .flat_map(|h| [h.from as usize, h.to as usize])
        .chain([0, n])
        .collect();
    edges.sort_unstable();
    edges.dedup();
    let stretches: Vec<_> = edges
        .windows(2)
        .map(|w| {
            let here = |h: &&Handler| h.from as usize <= w[0] && w[0] < h.to as usize;
            (w[0]..w[1], code.handlers.iter().filter(here).collect())
        })
        .collect::<Vec<(_, Vec<&Handler>)>>();
    loop {
        let mut changed = false;
        for (pcs, handlers) in stretches.iter().rev() {
            for pc in pcs.clone().rev() {
                let (goes_on, to, kept, reads) = &does[pc];
                let mut s = if *goes_on {
                    want[pc + 1]
                } else {
                    Set::default()
                };
                if let Some(t) = to {
                    let there = want[*t];
                    s.join(&there);
                }
                s.only(kept);
                s.join(reads);
                // An error goes on at the handler with what is there by then.
                for h in handlers {
                    let there = want[h.target as usize];
                    s.join(&there);
                    s.add(h.env);
                }
                changed |= want[pc].join(&s);
            }
        }
        if !changed {
            return want;
        }
    }
}
