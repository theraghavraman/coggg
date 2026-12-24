//! What WebAssembly is translated to: instructions on registers, eight
//! bytes each. A register has 64 bits; a small value in it has zeros above,
//! and a vector takes two.

/// A register: a variable or a place for what is being computed.
pub type S = u16;

/// Registers a function may have.
pub const MOST_REGISTERS: u32 = 60_000;

macro_rules! ops {
    ($($(#[$a:meta])* $name:ident { $($f:ident: $t:ty),* } $($kind:ident)?;)*) => {
        #[derive(Clone, Copy, Debug)]
        pub enum Op {
            $($(#[$a])* $name { $($f: $t),* },)*
        }

        impl Op {
            /// Where the result goes, for an instruction that has one and
            /// does nothing else.
            pub fn result(&mut self) -> Option<&mut S> {
                match self {
                    $(ops!(@one $name d $($kind)?) => ops!(@ans d $($kind)?),)*
                }
            }
        }
    };
    (@one $name:ident $d:ident pure) => { Op::$name { $d, .. } };
    (@one $name:ident $d:ident) => { Op::$name { .. } };
    (@ans $d:ident pure) => { Some($d) };
    (@ans $d:ident) => { None };
}

ops! {
    Unreachable {};
    /// More operands of the instruction before it.
    More { x: S, v: u32 };

    Move { d: S, s: S } pure;
    MoveV { d: S, s: S } pure;
    /// Registers from `s` on, in rising order.
    MoveMany { d: S, s: S, n: S };
    Const { d: S, v: u32 } pure;
    ConstS { d: S, v: i32 } pure;
    /// From the module's pool.
    ConstP { d: S, i: u32 } pure;
    ConstV { d: S, i: u32 } pure;
    /// `c` is in the next one.
    Select { d: S, a: S, b: S } pure;
    SelectV { d: S, a: S, b: S } pure;

    // Going elsewhere, counted from the next instruction.
    Jump { t: i32 };
    BrIf { c: S, t: i32 };
    BrIfNot { c: S, t: i32 };
    /// One of the `n + 1` jumps that follow.
    BrTable { i: S, n: u32 };
    BrEq { a: S, b: S, t: i16 };
    BrNe { a: S, b: S, t: i16 };
    BrLtU { a: S, b: S, t: i16 };
    BrLeU { a: S, b: S, t: i16 };
    BrLtS32 { a: S, b: S, t: i16 };
    BrLeS32 { a: S, b: S, t: i16 };
    BrLtS64 { a: S, b: S, t: i16 };
    BrLeS64 { a: S, b: S, t: i16 };
    BrEqI32 { a: S, v: i16, t: i16 };
    BrNeI32 { a: S, v: i16, t: i16 };
    BrLtSI32 { a: S, v: i16, t: i16 };
    BrGtSI32 { a: S, v: i16, t: i16 };
    BrLtUI32 { a: S, v: i16, t: i16 };
    BrGtUI32 { a: S, v: i16, t: i16 };
    BrEqI64 { a: S, v: i16, t: i16 };
    BrNeI64 { a: S, v: i16, t: i16 };
    BrLtSI64 { a: S, v: i16, t: i16 };
    BrGtSI64 { a: S, v: i16, t: i16 };
    BrLtUI64 { a: S, v: i16, t: i16 };
    BrGtUI64 { a: S, v: i16, t: i16 };

    // Calls: arguments from `base` on, results in the same place.
    Call { base: S, f: u32 };
    CallImport { base: S, f: u32 };
    /// One that the engine provides.
    CallBuiltin { base: S, f: u32 };
    /// Then `More { table, type }`.
    CallIndirect { base: S, i: S };
    /// Then `More { _, type }`.
    CallRef { base: S, r: S };
    /// These go on only if the function isn't in the same instance and was
    /// called the usual way.
    TailCall { base: S, f: u32 };
    TailIndirect { base: S, i: S };
    TailRef { base: S, r: S };
    Ret {};
    Ret1 { s: S };
    RetMany { s: S, n: S };

    // Exceptions.
    Throw { base: S, tag: u32 };
    ThrowRef { s: S };

    // Integers.
    And { d: S, a: S, b: S } pure;
    Or { d: S, a: S, b: S } pure;
    Xor { d: S, a: S, b: S } pure;
    Eq { d: S, a: S, b: S } pure;
    Ne { d: S, a: S, b: S } pure;
    LtU { d: S, a: S, b: S } pure;
    LeU { d: S, a: S, b: S } pure;
    Add32 { d: S, a: S, b: S } pure;
    Sub32 { d: S, a: S, b: S } pure;
    Mul32 { d: S, a: S, b: S } pure;
    DivS32 { d: S, a: S, b: S } pure;
    DivU32 { d: S, a: S, b: S } pure;
    RemS32 { d: S, a: S, b: S } pure;
    RemU32 { d: S, a: S, b: S } pure;
    Shl32 { d: S, a: S, b: S } pure;
    ShrS32 { d: S, a: S, b: S } pure;
    ShrU32 { d: S, a: S, b: S } pure;
    Rotl32 { d: S, a: S, b: S } pure;
    Rotr32 { d: S, a: S, b: S } pure;
    LtS32 { d: S, a: S, b: S } pure;
    LeS32 { d: S, a: S, b: S } pure;
    Add64 { d: S, a: S, b: S } pure;
    Sub64 { d: S, a: S, b: S } pure;
    Mul64 { d: S, a: S, b: S } pure;
    DivS64 { d: S, a: S, b: S } pure;
    DivU64 { d: S, a: S, b: S } pure;
    RemS64 { d: S, a: S, b: S } pure;
    RemU64 { d: S, a: S, b: S } pure;
    Shl64 { d: S, a: S, b: S } pure;
    ShrS64 { d: S, a: S, b: S } pure;
    ShrU64 { d: S, a: S, b: S } pure;
    Rotl64 { d: S, a: S, b: S } pure;
    Rotr64 { d: S, a: S, b: S } pure;
    LtS64 { d: S, a: S, b: S } pure;
    LeS64 { d: S, a: S, b: S } pure;

    // The same with a small number.
    AddI32 { d: S, a: S, v: i16 } pure;
    MulI32 { d: S, a: S, v: i16 } pure;
    AndI32 { d: S, a: S, v: i16 } pure;
    OrI32 { d: S, a: S, v: i16 } pure;
    XorI32 { d: S, a: S, v: i16 } pure;
    ShlI32 { d: S, a: S, v: i16 } pure;
    ShrSI32 { d: S, a: S, v: i16 } pure;
    ShrUI32 { d: S, a: S, v: i16 } pure;
    RotlI32 { d: S, a: S, v: i16 } pure;
    EqI32 { d: S, a: S, v: i16 } pure;
    NeI32 { d: S, a: S, v: i16 } pure;
    LtSI32 { d: S, a: S, v: i16 } pure;
    GtSI32 { d: S, a: S, v: i16 } pure;
    LtUI32 { d: S, a: S, v: i16 } pure;
    GtUI32 { d: S, a: S, v: i16 } pure;
    AddI64 { d: S, a: S, v: i16 } pure;
    MulI64 { d: S, a: S, v: i16 } pure;
    AndI64 { d: S, a: S, v: i16 } pure;
    OrI64 { d: S, a: S, v: i16 } pure;
    XorI64 { d: S, a: S, v: i16 } pure;
    ShlI64 { d: S, a: S, v: i16 } pure;
    ShrSI64 { d: S, a: S, v: i16 } pure;
    ShrUI64 { d: S, a: S, v: i16 } pure;
    RotlI64 { d: S, a: S, v: i16 } pure;
    EqI64 { d: S, a: S, v: i16 } pure;
    NeI64 { d: S, a: S, v: i16 } pure;
    LtSI64 { d: S, a: S, v: i16 } pure;
    GtSI64 { d: S, a: S, v: i16 } pure;
    LtUI64 { d: S, a: S, v: i16 } pure;
    GtUI64 { d: S, a: S, v: i16 } pure;

    Clz32 { d: S, s: S } pure;
    Ctz32 { d: S, s: S } pure;
    Popcnt { d: S, s: S } pure;
    Clz64 { d: S, s: S } pure;
    Ctz64 { d: S, s: S } pure;
    Ext8S32 { d: S, s: S } pure;
    Ext16S32 { d: S, s: S } pure;
    Ext8S64 { d: S, s: S } pure;
    Ext16S64 { d: S, s: S } pure;
    Ext32S64 { d: S, s: S } pure;
    Wrap { d: S, s: S } pure;

    // Fractions.
    AddF32 { d: S, a: S, b: S } pure;
    SubF32 { d: S, a: S, b: S } pure;
    MulF32 { d: S, a: S, b: S } pure;
    DivF32 { d: S, a: S, b: S } pure;
    MinF32 { d: S, a: S, b: S } pure;
    MaxF32 { d: S, a: S, b: S } pure;
    CopysignF32 { d: S, a: S, b: S } pure;
    EqF32 { d: S, a: S, b: S } pure;
    NeF32 { d: S, a: S, b: S } pure;
    LtF32 { d: S, a: S, b: S } pure;
    LeF32 { d: S, a: S, b: S } pure;
    AddF64 { d: S, a: S, b: S } pure;
    SubF64 { d: S, a: S, b: S } pure;
    MulF64 { d: S, a: S, b: S } pure;
    DivF64 { d: S, a: S, b: S } pure;
    MinF64 { d: S, a: S, b: S } pure;
    MaxF64 { d: S, a: S, b: S } pure;
    CopysignF64 { d: S, a: S, b: S } pure;
    EqF64 { d: S, a: S, b: S } pure;
    NeF64 { d: S, a: S, b: S } pure;
    LtF64 { d: S, a: S, b: S } pure;
    LeF64 { d: S, a: S, b: S } pure;
    AbsF32 { d: S, s: S } pure;
    NegF32 { d: S, s: S } pure;
    SqrtF32 { d: S, s: S } pure;
    AbsF64 { d: S, s: S } pure;
    NegF64 { d: S, s: S } pure;
    SqrtF64 { d: S, s: S } pure;
    F64FromS32 { d: S, s: S } pure;
    F64FromU32 { d: S, s: S } pure;
    F32FromS32 { d: S, s: S } pure;
    F32FromU32 { d: S, s: S } pure;
    F32FromF64 { d: S, s: S } pure;
    F64FromF32 { d: S, s: S } pure;
    /// The other roundings and conversions, by their number in WebAssembly;
    /// those after 0xfc have 0xe0 added.
    Conv { op: u8, d: S, s: S } pure;

    // The first memory, if its addresses have 32 bits.
    Load8U { d: S, a: S, off: u16 } pure;
    Load16U { d: S, a: S, off: u16 } pure;
    Load32 { d: S, a: S, off: u16 } pure;
    Load64 { d: S, a: S, off: u16 } pure;
    Load8S32 { d: S, a: S, off: u16 } pure;
    Load16S32 { d: S, a: S, off: u16 } pure;
    Load8S64 { d: S, a: S, off: u16 } pure;
    Load16S64 { d: S, a: S, off: u16 } pure;
    Load32S64 { d: S, a: S, off: u16 } pure;
    LoadV { d: S, a: S, off: u16 } pure;
    Store8 { a: S, s: S, off: u16 };
    Store16 { a: S, s: S, off: u16 };
    Store32 { a: S, s: S, off: u16 };
    Store64 { a: S, s: S, off: u16 };
    StoreV { a: S, s: S, off: u16 };
    /// At `a + b`.
    Load8UAt { d: S, a: S, b: S } pure;
    Load32At { d: S, a: S, b: S } pure;
    Load64At { d: S, a: S, b: S } pure;
    /// Any memory instruction, by its number in WebAssembly; the address is
    /// in `a`. Then `More { memory, offset in the pool }`.
    Mem { op: u8, d: S, a: S };
    /// The same for those after 0xfd; then `More { lane, offset }` too.
    MemV { op: u8, d: S, a: S };
    /// The same for those after 0xfe; operands from `a` on.
    Atomic { op: u8, a: S };
    MemorySize { d: S, m: u32 } pure;
    MemoryGrow { a: S, m: u32 };

    GlobalGet { d: S, i: u32 } pure;
    GlobalSet { s: S, i: u32 };
    GlobalGetV { d: S, i: u32 } pure;
    GlobalSetV { s: S, i: u32 };
    SharedGet { d: S, i: u32 } pure;
    SharedSet { s: S, i: u32 };
    /// By number, wherever it is: for initial values.
    AnyGlobal { d: S, i: u32 };

    TableGet { d: S, i: S, t: S };
    TableSet { i: S, s: S, t: S };
    /// Those after 0xfc for whole ranges, by their number; operands from
    /// `a` on. Then `More` with the two numbers.
    Bulk { op: u8, a: S };

    // References.
    RefFunc { d: S, f: u32 } pure;
    NotNull { s: S };
    I31 { d: S, s: S } pure;
    I31Get { d: S, s: S, signed: bool } pure;
    /// Then `More { nullable, heap type }`.
    Test { d: S, s: S } pure;
    Cast { s: S };
    BrCast { s: S, t: i32 };
    BrCastFail { s: S, t: i32 };
    StructGet { d: S, s: S, i: u16 } pure;
    StructSet { s: S, v: S, i: u16 };
    StructGetV { d: S, s: S, i: u16 } pure;
    StructSetV { s: S, v: S, i: u16 };
    /// Fields from `a` on; the result there too.
    StructNew { a: S, ty: u32 };
    StructNewDefault { d: S, ty: u32 };
    ArrayLen { d: S, s: S } pure;
    ArrayGet { d: S, s: S, i: S } pure;
    ArraySet { s: S, i: S, v: S };
    ArrayGetV { d: S, s: S, i: S } pure;
    ArraySetV { s: S, i: S, v: S };
    /// The others for arrays, by their number after 0xfb; operands from `a`
    /// on. Then `More { x, v }`, twice.
    Array { op: u8, a: S };

    // Vectors, by their number after 0xfd.
    V1 { op: u8, d: S, a: S } pure;
    V2 { op: u8, d: S, a: S, b: S } pure;
    /// `c` is in the next one.
    V3 { op: u8, d: S, a: S, b: S } pure;
    /// Those from 0x100 on.
    Relaxed2 { op: u8, d: S, a: S, b: S } pure;
    Relaxed3 { op: u8, d: S, a: S, b: S } pure;
    /// The number is one of the second operand; `b` is a lane.
    VLane { op: u8, d: S, a: S, b: S } pure;
    /// The lanes are in the pool: `More { b, index }`.
    Shuffle { d: S, a: S } pure;
}

/// Marks a heap type that is not in `Types`.
pub const PLAIN: u32 = 1 << 31;

/// What catches exceptions between two instructions.
#[derive(Clone, Copy, Debug)]
pub struct Handler {
    pub from: u32,
    pub to: u32,
    /// How many blocks are around it.
    pub depth: u32,
    pub what: Catches,
    /// Where the program goes on.
    pub target: u32,
    /// Where the exception's values go, and the exception itself.
    pub values: S,
    pub exn: Option<S>,
}

#[derive(Clone, Copy, Debug)]
pub enum Catches {
    Tag(u32),
    All,
    /// Nothing, but only handlers with at most this depth may look now.
    Delegate(u32),
}

#[cfg(test)]
mod tests {
    #[test]
    fn small_enough() {
        assert_eq!(std::mem::size_of::<super::Op>(), 8);
    }
}
