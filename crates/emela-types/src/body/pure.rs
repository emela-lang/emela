//! Pure (Experimental `generator`, `[type.effect-bound]`): the constraint that an effect set has no
//! effect, label or capability.
//!
//! It is checked as Immediate is (`body/suspend.rs`): the set that instantiates `R: Pure` is
//! recorded where the definition is referenced and checked after sets are solved, and a set
//! variable not yet generalized gets the bound when it is.

use emela_resolve::hir::{DefId, Span};
use smol_str::SmolStr;

use super::BodyInfer;
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::ty::{PURE, Row, RowElem, TyParam, cap_param_name};

/// An effect set required to be `Pure`.
pub(super) struct PureObligation {
    /// The instantiated set.
    row: Row,
    /// The span of the reference.
    span: Span,
    /// The definition being inferred (`RowElem::Bound` in `row` refers to its type parameters).
    owner: Option<DefId>,
    param: SmolStr,
    callee: SmolStr,
}

impl BodyInfer<'_> {
    /// Records that `row`, which instantiates the type parameter `param` of `def` at `span`, must
    /// be Pure.
    pub(super) fn require_pure(&mut self, def: DefId, param: &TyParam, row: &Row, span: Span) {
        self.pures.push(PureObligation {
            row: row.clone(),
            span,
            owner: self.current,
            param: param.name.clone(),
            callee: self.program.defs[def].name.clone(),
        });
    }

    /// Checks that the recorded sets are Pure (E4302). Call after sets are solved.
    pub(super) fn check_pures(&mut self) {
        let program = self.program;
        for ob in std::mem::take(&mut self.pures) {
            let row = self.ctx.resolve_row(&ob.row).names_as_effects();
            let params = ob.owner.map(|d| self.def_params(d)).unwrap_or_default();
            // Io that Async implies is not shown (`[effect.async]`).
            let waits = row
                .tags()
                .any(|t| program.prelude_def("Async") == Some(t.def));
            let mut effects: Vec<SmolStr> = Vec::new();
            let mut sets: Vec<SmolStr> = Vec::new();
            for e in row.elems() {
                match e {
                    // A host kind is not an effect (`[effect.host-kind]`).
                    RowElem::Tag(t) if program.is_host_kind(t.def) => {}
                    RowElem::Tag(t) if waits && program.tracked_io() == Some(t.def) => {}
                    RowElem::Tag(_) => {
                        let one = Row::from_elems([e.clone()]);
                        let shown = one.display_effects(&self.ty_table.cons, &params);
                        effects.push(SmolStr::new(shown.to_string()));
                    }
                    RowElem::Cap(c) => effects.push(c.name.clone()),
                    RowElem::Bound(i) => match params.get(*i as usize) {
                        Some(p) if p.bounds.iter().any(|b| b == PURE) => {}
                        // The set of a capability parameter is a capability.
                        Some(p) if p.caps.is_some() => {
                            effects.push(SmolStr::new(cap_param_name(&p.name)));
                        }
                        Some(p) => sets.push(p.name.clone()),
                        None => {}
                    },
                    RowElem::Var(v) => {
                        self.pure_vars.insert(*v);
                    }
                    RowElem::Of(_) => {}
                }
            }
            if effects.is_empty() && sets.is_empty() {
                continue;
            }
            self.diags.push(Diagnostic {
                span: Some(ob.span),
                kind: DiagnosticKind::NotPure {
                    effects,
                    sets,
                    param: ob.param,
                    callee: ob.callee,
                },
            });
        }
    }
}
