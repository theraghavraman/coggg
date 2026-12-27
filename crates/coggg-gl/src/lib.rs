//! # CoGgg's 3D canvas (3.3)
//!
//! WebGL without a graphics card: [`Context`] keeps the state that scripts
//! set, shaders are compiled to steps that work on 64 pixels at once
//! ([`compile`]), and triangles are filled by all of the processor's cores.
//! There is no unsafe code here, but for one call that depends on what the
//! processor can do, and nothing but Rust's own library.

// Numbers that are none become 0 with `max` and `min`, not with `clamp`; and
// lists that go together are walked by number.
#![allow(clippy::manual_clamp, clippy::needless_range_loop)]
#![allow(clippy::too_many_arguments, clippy::type_complexity)]

mod build;
pub mod card;
pub mod carded;
pub mod context;
pub mod exec;
pub mod format;
mod funcs;
pub mod ir;
mod lex;
mod lower;
pub mod math;
mod parse;
pub mod raster;
pub mod tex;
pub mod ty;
pub mod wgsl;

pub use context::{Context, Wishes, CALLS};
pub use lex::Wrong;
pub use lower::{compile, Stage};
