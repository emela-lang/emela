//! E4303 for a `with` in a body that must not suspend (`[effect.decl]`) whose handler waits in its
//! init or its release: for a task or a Queue it was given, say (`[effect.handler]`). Leaving the
//! `with` would then suspend, as with a `suspend handler` member.
//!
//! An init or a release may suspend by the same two conditions as the body of an fn operation: its
//! R is not Immediate, and it contains a call that may suspend, or a `with` of such a handler.

use emela_resolve::hir::{DefId, ExprId, ExprKind, Item, Program};
use la_arena::ArenaMap;
use rustc_hash::FxHashSet;

use crate::body::{NonSuspendingBody, WaitingPart};
use crate::decl::layer::{Supplier, WithInfo};
use crate::decl::signature::Signatures;
use crate::diagnostic::{Diagnostic, DiagnosticKind, SuspendingCall};

/// Called once every body is inferred, since a handler may be opened before the group of
/// definitions that has it. Returns the parts that may suspend, by the handler and whether it is
/// the release ([`crate::ProgramTypes::waiting_parts`]).
pub(crate) fn check(
    program: &Program,
    sigs: &Signatures,
    withs: &ArenaMap<ExprId, WithInfo>,
    parts: &[WaitingPart],
    bodies: Vec<NonSuspendingBody>,
    diags: &mut Vec<Diagnostic>,
) -> FxHashSet<(DefId, bool)> {
    let mut waiting: FxHashSet<(DefId, bool)> = parts
        .iter()
        .filter(|p| p.waits)
        .map(|p| (p.handler, p.release))
        .collect();
    // Leaving a group or a background waits for its tasks (`[task.group]`, `[task.background]`).
    // The runtime implements these handlers, so they have no part.
    let tasks = ["Tasks", "Spawn"].map(|name| program.std_def("Task", name));
    waiting.extend(
        program
            .defs
            .iter()
            .filter(|&(def, _)| {
                matches!(program.item(def), Some(Item::Handler(h)) if h.is_intrinsic)
                    && (sigs.handler_effects(def).iter()).any(|t| tasks.contains(&Some(t.def)))
            })
            .map(|(def, _)| (def, true)),
    );
    loop {
        let more: Vec<_> = parts
            .iter()
            .filter(|p| !waiting.contains(&(p.handler, p.release)))
            .filter(|p| {
                p.withs
                    .iter()
                    .any(|&w| !waiting_items(withs, &waiting, w).is_empty())
            })
            .map(|p| (p.handler, p.release))
            .collect();
        if more.is_empty() {
            break;
        }
        waiting.extend(more);
    }
    for body in bodies {
        for &with in &body.withs {
            let ExprKind::With { handlers, .. } = &program.exprs[with].kind else {
                continue;
            };
            for (item, handler, release) in waiting_items(withs, &waiting, with) {
                let opened = SuspendingCall::Handler {
                    handler: program.defs[handler].name.clone(),
                    release,
                    is_dyn: matches!(program.item(handler), Some(Item::Handler(h)) if h.is_dyn()),
                };
                let mut kind = body.kind.clone();
                if let DiagnosticKind::SuspendingFnOp { call, .. }
                | DiagnosticKind::SuspendingMemberPart { call, .. } = &mut kind
                {
                    *call = opened;
                }
                diags.push(Diagnostic {
                    span: Some(handlers[item].span),
                    kind,
                });
            }
        }
    }
    waiting
}

/// The items of `with` that open a handler with a part in `waiting`, one part per item: the item,
/// the handler and whether the part is the release.
fn waiting_items(
    withs: &ArenaMap<ExprId, WithInfo>,
    waiting: &FxHashSet<(DefId, bool)>,
    with: ExprId,
) -> Vec<(usize, DefId, bool)> {
    let mut out: Vec<(usize, DefId, bool)> = Vec::new();
    for bind in withs.get(with).into_iter().flat_map(|w| &w.binds) {
        let Supplier::Handler(handler) = bind.supplier else {
            continue;
        };
        let part = [false, true]
            .into_iter()
            .find(|&release| waiting.contains(&(handler, release)));
        if let Some(release) = part
            && out.iter().all(|&(item, ..)| item != bind.origin)
        {
            out.push((bind.origin, handler, release));
        }
    }
    out.sort_by_key(|&(item, ..)| item);
    out
}
