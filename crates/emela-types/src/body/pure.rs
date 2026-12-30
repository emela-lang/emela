//! Pure (`[type.effect-bound]`): the constraint that every element of an effect set is a host kind.
//!
//! It is checked as Immediate is (`body/suspend.rs`, which records both): after sets are solved,
//! and a set variable not yet generalized gets the bound when it is.

use smol_str::SmolStr;

use super::BodyInfer;
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::ty::{CapId, PURE, Row, RowElem};

impl BodyInfer<'_> {
    /// Checks that the recorded sets are Pure (E4302). Call after sets are solved.
    pub(super) fn check_pures(&mut self) {
        let program = self.program;
        for ob in std::mem::take(&mut self.pures) {
            let row = self.ctx.resolve_row(&ob.row);
            let params = ob.owner.map(|d| self.def_params(d)).unwrap_or_default();
            let mut effects: Vec<SmolStr> = Vec::new();
            let mut caps: Vec<SmolStr> = Vec::new();
            let mut sets: Vec<SmolStr> = Vec::new();
            let add = |list: &mut Vec<SmolStr>, name: SmolStr| {
                if !list.contains(&name) {
                    list.push(name);
                }
            };
            // Async has Io (`[effect.host-access]`), so Io is not listed beside it.
            let beside_async = self.ty_table.cons.async_io.and_then(|(a, io)| {
                let has = row
                    .elems()
                    .iter()
                    .any(|e| matches!(e, RowElem::Tag(t) if t.def == a));
                has.then_some(io)
            });
            for e in row.elems() {
                match e {
                    RowElem::Tag(t) if Some(t.def) == beside_async => {}
                    // A host kind is not an effect (`[effect.host-kind]`).
                    RowElem::Tag(t) if program.is_host_kind(t.def) => {}
                    RowElem::Tag(_) => {
                        let one = Row::from_elems([e.clone()]);
                        let shown = one.display_effects(&self.ty_table.cons, &params);
                        add(&mut effects, SmolStr::new(shown.to_string()));
                    }
                    // The name of an effect inside its provider is the effect (`[type.rules]`).
                    RowElem::Cap(c) if matches!(c.id, CapId::Named { .. }) => {
                        add(&mut effects, program.defs[c.tag.def].name.clone());
                    }
                    RowElem::Cap(c) => add(&mut caps, c.name.clone()),
                    // A capability of a field or a parameter.
                    e if let Some((name, _)) = self.bound_cap(ob.owner, ob.in_init, &params, e) => {
                        add(&mut caps, name);
                    }
                    RowElem::Bound(i) => match params.get(*i as usize) {
                        Some(p) if p.bounds.iter().any(|b| b == PURE) => {}
                        Some(p) => add(&mut sets, p.name.clone()),
                        None => {}
                    },
                    // A set variable to be generalized; it gets the bound at generalization.
                    RowElem::Var(v) => {
                        self.pure_vars.insert(*v);
                    }
                    RowElem::Of(_) => {}
                }
            }
            if effects.is_empty() && caps.is_empty() && sets.is_empty() {
                continue;
            }
            self.diags.push(Diagnostic {
                span: Some(ob.span),
                kind: DiagnosticKind::NotPure {
                    effects,
                    caps,
                    sets,
                    required: ob.required,
                },
            });
        }
    }
}
