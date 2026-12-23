//! Arithmetic the way WebAssembly wants it.

/// Why a program stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trap {
    Unreachable,
    Memory,
    Table,
    Elements,
    Divide,
    Overflow,
    Conversion,
    NullCall,
    Signature,
    Null,
    Cast,
    ArrayBounds,
    ArraySize,
    Data,
    Unaligned,
    NotShared,
    Text,
}

impl Trap {
    /// As the other engines say it.
    pub fn message(self) -> &'static str {
        match self {
            Trap::Unreachable => "unreachable",
            Trap::Memory => "memory access out of bounds",
            Trap::Table => "table index is out of bounds",
            Trap::Elements => "table or element segment access out of bounds",
            Trap::Divide => "divide by zero",
            Trap::Overflow => "divide result unrepresentable",
            Trap::Conversion => "float unrepresentable in integer range",
            Trap::NullCall => "null function or function signature mismatch",
            Trap::Signature => "null function or function signature mismatch",
            Trap::Null => "dereferencing a null pointer",
            Trap::Cast => "illegal cast",
            Trap::ArrayBounds => "array element access out of bounds",
            Trap::ArraySize => "requested new array is too large",
            Trap::Data => "data segment out of bounds",
            Trap::Unaligned => "operation does not support unaligned accesses",
            Trap::NotShared => "Atomics.wait cannot be called in this context",
            Trap::Text => "string offset or type is wrong",
        }
    }
}

macro_rules! least_and_most {
    ($min:ident, $max:ident, $t:ty) => {
        pub fn $min(a: $t, b: $t) -> $t {
            if a.is_nan() || b.is_nan() {
                a + b
            } else if a == b {
                // -0 is less than 0.
                if a.is_sign_negative() {
                    a
                } else {
                    b
                }
            } else if a < b {
                a
            } else {
                b
            }
        }
        pub fn $max(a: $t, b: $t) -> $t {
            if a.is_nan() || b.is_nan() {
                a + b
            } else if a == b {
                if a.is_sign_negative() {
                    b
                } else {
                    a
                }
            } else if a > b {
                a
            } else {
                b
            }
        }
    };
}
least_and_most!(min32, max32, f32);
least_and_most!(min64, max64, f64);

/// Make a not-a-number quiet, as every calculation does.
#[inline]
pub fn quiet32(v: f32) -> f32 {
    if v.is_nan() {
        f32::from_bits(v.to_bits() | 0x40_0000)
    } else {
        v
    }
}
#[inline]
pub fn quiet64(v: f64) -> f64 {
    if v.is_nan() {
        f64::from_bits(v.to_bits() | 0x8_0000_0000_0000)
    } else {
        v
    }
}

pub fn round32(op: u8, v: f32) -> f32 {
    quiet32(match op {
        0 => v.ceil(),
        1 => v.floor(),
        2 => v.trunc(),
        _ => v.round_ties_even(),
    })
}
pub fn round64(op: u8, v: f64) -> f64 {
    quiet64(match op {
        0 => v.ceil(),
        1 => v.floor(),
        2 => v.trunc(),
        _ => v.round_ties_even(),
    })
}

/// To a whole number, or a trap if it doesn't fit.
macro_rules! exact {
    ($v:expr, $t:ty, $low:expr, $high:expr) => {{
        let v = $v.trunc();
        if v.is_nan() {
            return Err(Trap::Conversion);
        }
        if !($low..$high).contains(&v) {
            return Err(Trap::Conversion);
        }
        v as $t
    }};
}

const TWO31: f64 = 2147483648.0;
const TWO32: f64 = 4294967296.0;
const TWO63: f64 = 9223372036854775808.0;
const TWO64: f64 = 18446744073709551616.0;

/// The conversions that aren't instructions of their own.
pub fn convert(op: u8, s: u64) -> Result<u64, Trap> {
    let x = f32::from_bits(s as u32);
    let y = f64::from_bits(s);
    let small = |v: f32| v.to_bits() as u64;
    Ok(match op {
        0x8d..=0x90 => small(round32(op - 0x8d, x)),
        0x9b..=0x9e => round64(op - 0x9b, y).to_bits(),
        0xa8 => exact!(x as f64, i32, -TWO31, TWO31) as u32 as u64,
        0xa9 => exact!(x as f64, u32, 0.0, TWO32) as u64,
        0xaa => exact!(y, i32, -TWO31, TWO31) as u32 as u64,
        0xab => exact!(y, u32, 0.0, TWO32) as u64,
        0xae => exact!(x as f64, i64, -TWO63, TWO63) as u64,
        0xaf => exact!(x as f64, u64, 0.0, TWO64),
        0xb0 => exact!(y, i64, -TWO63, TWO63) as u64,
        0xb1 => exact!(y, u64, 0.0, TWO64),
        0xb4 => small(s as i64 as f32),
        0xb5 => small(s as f32),
        0xb9 => (s as i64 as f64).to_bits(),
        0xba => (s as f64).to_bits(),
        // Those that take the nearest that fits.
        0xe0 => x as i32 as u32 as u64,
        0xe1 => x as u32 as u64,
        0xe2 => y as i32 as u32 as u64,
        0xe3 => y as u32 as u64,
        0xe4 => x as i64 as u64,
        0xe5 => x as u64,
        0xe6 => y as i64 as u64,
        0xe7 => y as u64,
        _ => unreachable!("conversion {op:x}"),
    })
}
