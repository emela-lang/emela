//! Pure (`[type.effect-bound]`): the constraint that every element of an effect set is a host kind.
//!
//! It is checked as Immediate is (`body/suspend.rs`, which records both): after sets are solved,
//! and a set variable not yet generalized gets the bound when it is.

use emela_resolve::hir::{DefId, Span};
use smol_str::SmolStr;

use super::BodyInfer;
use crate::decl::lower::is_immediate_effect;
use crate::diagnostic::{Diagnostic, DiagnosticKind, PureSource};
use crate::ty::{CapId, PURE, Row, RowElem};

/// An effect set required to be `Pure`.
pub(super) struct PureObligation {
    /// The instantiated set.
    pub(super) row: Row,
    /// The span of the reference.
    pub(super) span: Span,
    /// The definition being inferred (`RowElem::Bound` in `row` refers to its type parameters).
    pub(super) owner: Option<DefId>,
    /// Whether the reference is in the init of the handler `owner`, where `RowElem::Bound` in
    /// `row` refers to the sets of init's parameters.
    pub(super) in_init: bool,
    pub(super) required: PureSource,
    /// For a callback of a pure fn: whether its parameter is `@borrowed`.
    pub(super) borrowed: bool,
    /// For a callback of a pure fn: the External of the module that declares it.
    pub(super) allowed_external: Option<DefId>,
}

impl BodyInfer<'_> {
    /// Checks that the recorded sets are Pure (E4302). Call after sets are solved.
    ///
    /// A callback of a pure fn follows the rules for a callback of any external function too, and
    /// what they report is not reported again: an effect that is not Immediate (E4302), an effect
    /// of the program, the External of another module, and a capability of a parameter that is
    /// not `@borrowed` (E5003, `[ext.boundary]`).
    pub(super) fn check_pures(&mut self) {
        let program = self.program;
        for ob in std::mem::take(&mut self.pures) {
            let callback = matches!(ob.required, PureSource::Callback { .. });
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
                    RowElem::Tag(t)
                        if callback
                            && (!is_immediate_effect(program, t.def)
                                || !(program.is_host_effect(t.def)
                                    || ob.allowed_external == Some(t.def))) => {}
                    RowElem::Tag(_) => {
                        let one = Row::from_elems([e.clone()]);
                        let shown = one.display_effects(&self.ty_table.cons, &params);
                        add(&mut effects, SmolStr::new(shown.to_string()));
                    }
                    RowElem::Cap(c)
                        if callback
                            && c.tag
                                .as_ref()
                                .is_some_and(|t| !is_immediate_effect(program, t.def)) => {}
                    // The name of an effect inside its provider is the effect (`[type.rules]`).
                    RowElem::Cap(c) if matches!(c.id, CapId::Named { .. }) => {
                        if let Some(t) = &c.tag {
                            add(&mut effects, program.defs[t.def].name.clone());
                        }
                    }
                    RowElem::Cap(_) if callback && !ob.borrowed => {}
                    RowElem::Cap(c) => add(&mut caps, c.name.clone()),
                    // A capability of a field or a parameter.
                    RowElem::BoundCap(_, tag)
                        if let Some((name, _)) =
                            self.bound_cap(ob.owner, ob.in_init, &params, e) =>
                    {
                        let immediate = tag
                            .as_ref()
                            .is_none_or(|t| is_immediate_effect(program, t.def));
                        if !callback || (ob.borrowed && immediate) {
                            add(&mut caps, name);
                        }
                    }
                    e if let Some((name, tags)) =
                        self.bound_cap(ob.owner, ob.in_init, &params, e) =>
                    {
                        let immediate = tags.iter().all(|t| is_immediate_effect(program, t.def));
                        if !callback || (ob.borrowed && immediate) {
                            add(&mut caps, name);
                        }
                    }
                    RowElem::Bound(i) | RowElem::BoundCap(i, _) => match params.get(*i as usize) {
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
