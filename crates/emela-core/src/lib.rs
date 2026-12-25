//! The Core IR and lowering from the typed tree.
//!
//! Derive expansion, self tail call loopification (spec 6.8, applied once at the end of `lower`)
//! and layer wiring (spec 8.5) are done here, so backends only see desugared IR.

pub mod build;
mod exhaustion;
pub mod intrinsics;
mod ir;
mod lower;
mod mono;
pub mod named;
pub mod opt;
mod sources;
pub mod tail;

#[cfg(test)]
mod tests;

pub use exhaustion::remove_with_ends;
pub use intrinsics::{Builtin, BuiltinInfo, Sig, SigCons};
pub use ir::dump::dump;
pub use ir::typing::Typer;
pub use ir::*;
pub use lower::{LowerError, LowerInput, Lowered, Roots, lower, lower_with};
pub use mono::{Monomorphized, monomorphize, monomorphize_from, monomorphize_traced};
pub use sources::{PRELUDE, ROOTSTOCK, STD, bundled_files, core_source, core_sources, lib_dir};
