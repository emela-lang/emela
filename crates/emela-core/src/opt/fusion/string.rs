//! String builder fusion: a chain of `String.append` calls into one `concat`.
//!
//! `String.append` copies both operands into a new String, so
//! `String.append(String.append(a, b), c)` copies `a` and `b` once into an intermediate string
//! and then copies that string and `c` again. The chain can be one `Expr::Concat` instead: the
//! LIR lowering already builds a three-or-more-part interpolation as one `RuntimeOp::Concat`,
//! whose runtime adds up the byte lengths, allocates one String and copies every part into it
//! (the `from_core::concat` module of `emela-lir`).
//!
//! The leaves of the append tree are collected left to right. An append evaluates its left
//! operand before its right one, so the left-to-right order of the leaves is the evaluation order
//! of the original expression, whatever the tree's association. The leaves are kept as
//! `StrPart::Value` even when one is a string literal: the LIR's own normalization merges
//! adjacent texts and drops empty ones for interpolation, and this law does not add or remove
//! any other shortcut.
//!
//! A chain of two leaves is left alone: one `String.append` already copies once and allocates
//! once, and interpolation lowers two pieces to one append for the same reason.
//!
//! This is the body of the registry entry [`LawId::StringConcat`]; the registry's flags, order
//! and budget are in [`super`], and the contract text of the law is beside its entry in
//! [`super::law`].

use crate::intrinsics::Builtin;
use crate::ir::{Expr, Lit, Module, StrPart, TypeId};
use crate::opt::{CoreFns, PassStats, each_body};

use super::LawRun;

/// Rewrites a chain of three or more `String.append` operands to one `Expr::Concat`.
///
/// Preconditions: every leaf of the append tree is a String and the tree has at least three
/// leaves.
/// Postconditions: the result is one `Expr::Concat` whose value parts are the leaves in
/// left-to-right order; the intermediate appends and their strings are not made.
/// Preserves: evaluation order, effects, failures, suspension points and drop points of the
/// leaves, and the byte content of the result.
/// Deopt: a single append and a two-leaf chain are left alone.
/// Measures: [`Stats::string_concat`](crate::opt::Stats::string_concat) and one String per site
/// in the C allocation report.
pub(super) fn concat(m: &mut Module, _core_fns: &CoreFns) -> LawRun {
    let mut changed = 0;
    each_body(m, &mut |_, e| rewrite(e, &mut changed));
    LawRun {
        applied: changed,
        stats: PassStats {
            string_concat: changed,
            ..PassStats::default()
        },
    }
}

/// Rewrites `e` if it is the root of a long enough append tree, then its children.
///
/// The rewrite is top-down: the outermost append tree is flattened in one step, so an inner
/// append node is never counted separately. Recursing into the replacement reaches an append
/// chain inside a leaf (for example inside a `let` body), which a second run would otherwise
/// have to find, so the law is idempotent.
fn rewrite(e: &mut Expr, changed: &mut u32) {
    if leaves(e) >= 3 {
        let mut parts = Vec::new();
        flatten(std::mem::replace(e, Expr::Lit(Lit::Unit)), &mut parts);
        *e = Expr::Concat(parts);
        *changed += 1;
    }
    crate::tail::for_each_child_mut(e, &mut |c| rewrite(c, changed));
}

/// How many leaves the `String.append` tree at `e` has. An expression that is not an append is a
/// tree of one leaf.
fn leaves(e: &Expr) -> usize {
    match e {
        Expr::Builtin {
            op: Builtin::StringAppend,
            args,
            ..
        } => args.iter().map(leaves).sum(),
        _ => 1,
    }
}

/// Moves the leaves of the `String.append` tree `e` to `parts`, in evaluation order.
fn flatten(e: Expr, parts: &mut Vec<StrPart>) {
    match e {
        Expr::Builtin {
            op: Builtin::StringAppend,
            args,
            ..
        } => {
            for operand in args {
                flatten(operand, parts);
            }
        }
        leaf => parts.push(StrPart::Value(leaf, TypeId::STRING)),
    }
}
