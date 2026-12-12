//! W3203 (Experimental `option-error-operators`, `[error.fails]`): `Option.Missing` or
//! `Bool.Unmet` in the E of a public declaration.
//!
//! Every postfix `!` raises the same two errors, so a postfix `?` cannot tell one that its own
//! `!` raised from one that a called function let through. The warning keeps them inside the
//! module where `!` and `?` pass them: in the E of a `pub fn` (its fails clause, or the E inferred
//! without one), and in the fails clauses of the functions of a `pub` trait and of the operations
//! and handler members of a `pub` effect. The fails of the function types inside a signature are
//! not looked at, and an error set type parameter is not a concrete tag.
//!
//! The bundled core is checked too: it sees every experimental feature, and its public API keeps
//! the two errors out of its `fails` as well (`[lib.api-rules]`). The core has no diagnostics, so
//! one there is caught by the compiler's tests before it reaches a user.

use emela_resolve::hir::{DefId, DefModule, ErrorSet, Item, Program, Res, Span};

use crate::decl::signature::Signatures;
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::ty::{Row, Ty, TyCons};

pub(crate) fn check(
    program: &Program,
    sigs: &Signatures,
    cons: &TyCons,
    diags: &mut Vec<Diagnostic>,
) {
    let absence = program.absence_errors();
    if absence.missing.is_none() && absence.unmet.is_none() {
        return;
    }
    let name_of = |tag: DefId| {
        cons.tag_name(tag)
            .cloned()
            .unwrap_or_else(|| program.defs[tag].name.clone())
    };
    let mut warn = |span: Option<Span>, tag: DefId, decl: DefId| {
        diags.push(Diagnostic {
            span,
            kind: DiagnosticKind::PublicAbsence {
                error: name_of(tag),
                decl: program.defs[decl].name.clone(),
            },
        });
    };
    // The tags of a written fails clause, where each is written.
    let written = |fails: &Option<ErrorSet>| -> Vec<(DefId, Span)> {
        fails
            .iter()
            .flat_map(|set| &set.items)
            .filter_map(|&(res, span)| match res {
                Res::Def(def) if absence.contains(def) => Some((def, span)),
                _ => None,
            })
            .collect()
    };
    for (def, item) in program.items.iter() {
        let data = &program.defs[def];
        let DefModule::Source(module) = data.module else {
            continue;
        };
        let Some(items) = program.modules.get(module) else {
            continue;
        };
        if !items.option_error_operators {
            continue;
        }
        let parent_pub = || data.parent.is_some_and(|p| program.defs[p].is_pub);
        match item {
            Item::Fn(f) if data.is_pub => match &f.sig.fails {
                Some(_) => {
                    for (tag, span) in written(&f.sig.fails) {
                        warn(Some(span), tag, def);
                    }
                }
                // The E inferred when the clause is omitted (`[module.pub-signature]`), at the
                // name of the fn.
                None => {
                    let Some(Ty::Fn(f)) = sigs.get(def).map(|s| &s.scheme.ty) else {
                        continue;
                    };
                    for tag in concrete_absence(&f.fails, &absence) {
                        warn(data.span, tag, def);
                    }
                }
            },
            Item::TraitFn(f) if parent_pub() => {
                for (tag, span) in written(&f.sig.fails) {
                    warn(Some(span), tag, def);
                }
            }
            Item::Op(op) if parent_pub() => {
                for (tag, span) in written(&op.sig.fails) {
                    warn(Some(span), tag, def);
                }
            }
            Item::Member(m) if parent_pub() => {
                for (tag, span) in written(&m.sig.fails) {
                    warn(Some(span), tag, def);
                }
            }
            _ => {}
        }
    }
}

/// The absence errors among the concrete tags of `row`.
fn concrete_absence(row: &Row, absence: &emela_resolve::hir::AbsenceErrors) -> Vec<DefId> {
    let mut out: Vec<DefId> = row
        .tags()
        .map(|t| t.def)
        .filter(|&d| absence.contains(d))
        .collect();
    out.dedup();
    out
}
