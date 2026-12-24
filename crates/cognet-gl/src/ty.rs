//! The types of the shading language.

use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum B {
    Float,
    Int,
    Uint,
    Bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Dim {
    D2,
    Cube,
    D3,
    Array,
}

/// What a texture is read as.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Sampler {
    pub dim: Dim,
    pub gives: B,
    pub shadow: bool,
}

#[derive(PartialEq, Debug)]
pub struct Struct {
    pub name: Arc<str>,
    pub fields: Vec<(Arc<str>, Ty)>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Ty {
    Void,
    /// One to four of a kind.
    Vec(B, u8),
    /// Columns and rows.
    Mat(u8, u8),
    Sampler(Sampler),
    Struct(Arc<Struct>),
    Array(Arc<Ty>, usize),
}

pub const FLOAT: Ty = Ty::Vec(B::Float, 1);
pub const INT: Ty = Ty::Vec(B::Int, 1);
pub const UINT: Ty = Ty::Vec(B::Uint, 1);
pub const BOOL: Ty = Ty::Vec(B::Bool, 1);

impl Ty {
    /// How many single values it is made of.
    pub fn size(&self) -> usize {
        match self {
            Ty::Void => 0,
            Ty::Vec(_, n) => *n as usize,
            Ty::Mat(c, r) => (c * r) as usize,
            Ty::Sampler(_) => 1,
            Ty::Struct(s) => s.fields.iter().map(|f| f.1.size()).sum(),
            Ty::Array(t, n) => t.size() * n,
        }
    }

    /// What its values are, if all are the same.
    pub fn base(&self) -> Option<B> {
        match self {
            Ty::Vec(b, _) => Some(*b),
            Ty::Mat(..) => Some(B::Float),
            _ => None,
        }
    }

    pub fn is_scalar(&self) -> bool {
        matches!(self, Ty::Vec(_, 1))
    }

    pub fn has_sampler(&self) -> bool {
        match self {
            Ty::Sampler(_) => true,
            Ty::Struct(s) => s.fields.iter().any(|f| f.1.has_sampler()),
            Ty::Array(t, _) => t.has_sampler(),
            _ => false,
        }
    }

    pub fn named(n: &str) -> Option<Ty> {
        let vec = |b, d: &str| {
            let n = d.parse::<u8>().ok()?;
            (2..=4).contains(&n).then_some(Ty::Vec(b, n))
        };
        Some(match n {
            "void" => Ty::Void,
            "float" => FLOAT,
            "int" => INT,
            "uint" => UINT,
            "bool" => BOOL,
            _ => {
                if let Some(d) = n.strip_prefix("vec") {
                    return vec(B::Float, d);
                }
                if let Some(d) = n.strip_prefix("ivec") {
                    return vec(B::Int, d);
                }
                if let Some(d) = n.strip_prefix("uvec") {
                    return vec(B::Uint, d);
                }
                if let Some(d) = n.strip_prefix("bvec") {
                    return vec(B::Bool, d);
                }
                if let Some(d) = n.strip_prefix("mat") {
                    let b: Vec<u8> = d.bytes().map(|c| c.wrapping_sub(b'0')).collect();
                    let good = |c: u8| (2..=4).contains(&c);
                    return match b.as_slice() {
                        [n] if good(*n) => Some(Ty::Mat(*n, *n)),
                        [c, x, r] if *x == b'x' - b'0' && good(*c) && good(*r) => {
                            Some(Ty::Mat(*c, *r))
                        }
                        _ => None,
                    };
                }
                let (gives, rest) = match n.as_bytes()[0] {
                    b'i' => (B::Int, &n[1..]),
                    b'u' => (B::Uint, &n[1..]),
                    _ => (B::Float, n),
                };
                let (rest, shadow) = match rest.strip_suffix("Shadow") {
                    Some(r) => (r, true),
                    None => (rest, false),
                };
                let dim = match rest {
                    "sampler2D" => Dim::D2,
                    "samplerCube" => Dim::Cube,
                    "sampler3D" => Dim::D3,
                    "sampler2DArray" => Dim::Array,
                    _ => return None,
                };
                Ty::Sampler(Sampler { dim, gives, shadow })
            }
        })
    }

    /// The type WebGL calls it by.
    pub fn gl(&self) -> u32 {
        let of = |b: B, n: u8| match (b, n) {
            (B::Float, 1) => 0x1406,
            (B::Int, 1) => 0x1404,
            (B::Uint, 1) => 0x1405,
            (B::Bool, 1) => 0x8b56,
            (B::Float, n) => 0x8b50 + n as u32 - 2,
            (B::Int, n) => 0x8b53 + n as u32 - 2,
            (B::Bool, n) => 0x8b57 + n as u32 - 2,
            (B::Uint, n) => 0x8dc6 + n as u32 - 2,
        };
        match self {
            Ty::Vec(b, n) => of(*b, *n),
            Ty::Mat(c, r) => match (c, r) {
                (2, 2) => 0x8b5a,
                (3, 3) => 0x8b5b,
                (4, 4) => 0x8b5c,
                (2, 3) => 0x8b65,
                (2, 4) => 0x8b66,
                (3, 2) => 0x8b67,
                (3, 4) => 0x8b68,
                (4, 2) => 0x8b69,
                _ => 0x8b6a,
            },
            Ty::Sampler(s) => match (s.gives, s.dim, s.shadow) {
                (B::Float, Dim::D2, false) => 0x8b5e,
                (B::Float, Dim::D3, _) => 0x8b5f,
                (B::Float, Dim::Cube, false) => 0x8b60,
                (B::Float, Dim::D2, true) => 0x8b62,
                (B::Float, Dim::Array, false) => 0x8dc1,
                (B::Float, Dim::Array, true) => 0x8dc4,
                (B::Float, Dim::Cube, true) => 0x8dc5,
                (B::Int, Dim::D2, _) => 0x8dca,
                (B::Int, Dim::D3, _) => 0x8dcb,
                (B::Int, Dim::Cube, _) => 0x8dcc,
                (B::Int, Dim::Array, _) => 0x8dcf,
                (_, Dim::D2, _) => 0x8dd2,
                (_, Dim::D3, _) => 0x8dd3,
                (_, Dim::Cube, _) => 0x8dd4,
                (_, Dim::Array, _) => 0x8dd7,
            },
            _ => 0,
        }
    }
}

impl std::fmt::Display for Ty {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Ty::Void => f.write_str("void"),
            Ty::Vec(b, 1) => f.write_str(match b {
                B::Float => "float",
                B::Int => "int",
                B::Uint => "uint",
                B::Bool => "bool",
            }),
            Ty::Vec(b, n) => {
                let p = match b {
                    B::Float => "",
                    B::Int => "i",
                    B::Uint => "u",
                    B::Bool => "b",
                };
                write!(f, "{p}vec{n}")
            }
            Ty::Mat(c, r) if c == r => write!(f, "mat{c}"),
            Ty::Mat(c, r) => write!(f, "mat{c}x{r}"),
            Ty::Sampler(_) => f.write_str("sampler"),
            Ty::Struct(s) => f.write_str(&s.name),
            Ty::Array(t, n) => write!(f, "{t}[{n}]"),
        }
    }
}
