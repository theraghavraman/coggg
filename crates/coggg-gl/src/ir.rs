//! What a shader is once it is compiled: steps that each work on one column
//! of values, the same value for 64 pixels or corners at once.

use crate::ty::{Dim, B};

/// Pixels or corners worked on at once: 16 squares of 2 by 2.
pub const N: usize = 64;

/// One value for each of them; floats by their bits, true as all ones.
pub type Column = [u32; N];

/// A column, by its number.
pub type Col = u32;
/// No column: nobody needs it.
pub const NOBODY: Col = u32::MAX;

/// While a shader is compiled the highest bits say what a column is.
pub const KIND: u32 = 3 << 30;
pub const TEMP: u32 = 0;
pub const CONST: u32 = 1 << 30;
/// Uniforms, and what is worked out from them alone, once for a drawing.
pub const UNIFORM: u32 = 2 << 30;
pub const INPUT: u32 = 3 << 30;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[rustfmt::skip]
pub enum K {
    Mov, Sel,
    FAdd, FSub, FMul, FDiv, FMin, FMax, FMod, FPow, FAtan2,
    /// `a b + c`, `a b - c` and `c - a b`.
    FMadd, FMsub, FNmadd,
    FNeg, FAbs, FSign, FFloor, FCeil, FTrunc, FRound, FSqrt, FInvSqrt,
    FExp2, FLog2, FSin, FCos, FTan, FAsin, FAcos, FAtan,
    FEq, FNe, FLt, FLe,
    IAdd, ISub, IMul, IDiv, IRem, UDiv, URem, IMin, IMax, UMin, UMax,
    IEq, INe, ILt, ILe, ULt, ULe,
    And, Or, Xor, AndNot, Shl, IShr, UShr,
    FToI, FToU, IToF, UToF, ToHalf, OfHalf,
    DxF, DyF,
    /// `a` is the table, `b` which of it.
    Load,
    /// `a` is which of the texture calls.
    Tex,
    Jump, JumpNone, Label,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Op {
    pub k: K,
    pub d: Col,
    pub a: Col,
    pub b: Col,
    pub c: Col,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Lod {
    /// From how far apart neighbours are, and a bias.
    Auto(Option<Col>),
    At(Col),
    /// Changes to the right and down: two or three each.
    Grad([Col; 6]),
    /// One pixel of a level, by whole numbers.
    Fetch(Col),
    /// Not a colour but how large a level is.
    Size(Col),
}

#[derive(Clone, PartialEq, Debug)]
pub struct TexCall {
    /// The uniform that says which unit.
    pub sampler: Col,
    pub dim: Dim,
    pub gives: B,
    pub coords: [Col; 3],
    pub compare: Option<Col>,
    pub lod: Lod,
    pub offset: [i32; 3],
    /// Some may be [`NOBODY`]'s.
    pub d: [Col; 4],
}

/// How one input or output of a shader is called and where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    pub name: String,
    pub ty: crate::ty::Ty,
    pub location: Option<u32>,
    pub flat: bool,
    pub cols: Vec<Col>,
}

/// A uniform, or one member of a structure or block.
#[derive(Clone, Debug, PartialEq)]
pub struct Uniform {
    pub name: String,
    pub ty: crate::ty::Ty,
    /// The first of its values.
    pub at: u32,
    /// Of a block: which, and where in its buffer the value begins, how far
    /// apart array elements and matrix columns are, and rows first.
    pub block: Option<(usize, u32, u32, u32, bool)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UniformBlock {
    pub name: String,
    pub size: u32,
}

/// A compiled shader.
#[derive(Clone, Debug, Default)]
pub struct Code {
    pub version: u32,
    /// Done once for a drawing, then for each 64 pixels or corners.
    pub before: Vec<Op>,
    pub ops: Vec<Op>,
    pub tex: Vec<TexCall>,
    pub tables: Vec<Vec<Col>>,
    /// The columns from the start: constants, uniforms with what comes from
    /// them, inputs, and the rest.
    pub consts: Vec<u32>,
    /// For each value of the uniforms, its column, if it is used.
    pub uniform_cols: Vec<(u32, Col)>,
    pub columns: usize,
    /// How many of them are constants and uniforms.
    pub settled: usize,
    /// Which of the inputs any step reads, while it is compiled.
    pub read: Vec<bool>,
    pub uniforms: Vec<Uniform>,
    pub uniform_size: usize,
    pub blocks: Vec<UniformBlock>,
    pub inputs: Vec<Port>,
    pub outputs: Vec<Port>,
    /// `gl_Position`, then `gl_PointSize`; or `gl_FragDepth`.
    pub position: Vec<Col>,
    pub size: Option<Col>,
    pub depth: Option<Col>,
    /// Those that `discard` took out.
    pub killed: Option<Col>,
    pub frag_coord: Vec<Col>,
    pub front: Option<Col>,
    pub point: Vec<Col>,
    pub vertex_id: Option<Col>,
    pub instance_id: Option<Col>,
}
