//! Cognet JS: a JavaScript engine written from scratch.
#![forbid(unsafe_code)]
// `!(a < b)` is not `a >= b` in a language with NaN, and `from_…` names
// what a value or a piece of text begins as.
#![allow(clippy::neg_cmp_op_on_partial_ord, clippy::wrong_self_convention)]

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
pub mod lexer;
pub mod modules;
pub mod names;
pub mod object;
pub mod ops;
mod parse_expr;
mod parse_ts;
pub mod parser;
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
