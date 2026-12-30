//! The Core IR and lowering from the typed tree.
//!
//! Derive expansion, self tail call loopification (`[fn.loop]`, applied at the end of `lower` and
//! of monomorphization) and layer wiring (`[effect.layer]`) are done here, so backends only see
//! desugared IR.

pub mod build;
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

pub use intrinsics::{Builtin, BuiltinInfo, Sig, SigCons};
pub use ir::dump::dump;
pub use ir::typing::Typer;
pub use ir::*;
pub use lower::{
    LowerError, LowerInput, Lowered, Roots, lib_relative, lower, lower_with, may_need_scheduler,
};
pub use mono::{Generic, Monomorphized, monomorphize, monomorphize_from, monomorphize_traced};
pub use sources::{PRELUDE, ROOTSTOCK, STD, bundled_files, core_source, core_sources, lib_dir};
