//! Cognet JS: a JavaScript engine written from scratch.
//!
//! There is no unsafe code in it, except in [`jit`], which makes machine code;
//! without the feature of that name, there is none at all.
#![cfg_attr(not(feature = "jit"), forbid(unsafe_code))]
#![cfg_attr(feature = "jit", deny(unsafe_code))]
// `!(a < b)` is not `a >= b` in a language with NaN, and `from_…` names
// what a value or a piece of text begins as.
#![allow(clippy::neg_cmp_op_on_partial_ord, clippy::wrong_self_convention)]

#[cfg(feature = "jit")]
#[allow(unsafe_code)]
pub mod alloc;
pub mod ast;
pub mod bigint;
mod builtins;
pub mod cli;
pub mod code;
mod comp_expr;
pub mod compiler;
pub mod conv;
pub mod date;
pub mod heap;
#[cfg(all(
    feature = "jit",
    any(target_arch = "x86_64", target_arch = "aarch64"),
    any(unix, all(windows, target_arch = "x86_64")),
))]
#[allow(unsafe_code)]
pub mod jit;
#[cfg(not(all(
    feature = "jit",
    any(target_arch = "x86_64", target_arch = "aarch64"),
    any(unix, all(windows, target_arch = "x86_64")),
)))]
#[path = "nojit.rs"]
pub mod jit;
pub mod lexer;
pub mod modules;
pub mod names;
pub mod object;
pub mod ops;
mod parse_expr;
mod parse_ts;
pub mod parser;
pub mod realm;
pub mod regexp;
pub mod resolve;
mod run;
#[cfg(feature = "stats")]
pub use run::stats;
pub mod stack;
pub mod string;
pub mod unicode;
pub mod value;
pub mod vm;
pub mod wasm;
