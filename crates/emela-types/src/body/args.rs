//! Arguments: matched to the parameters by position and label, and checked against their types,
//! capability arguments included.

use emela_resolve::hir::{Arg, DefId, ExprId, ExprKind, Label, Res, Span};
use smol_str::SmolStr;

use super::{Assigned, BodyInfer};
use crate::FnTy;
use crate::decl::lower::is_immediate_effect;
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::ty::{CapElem, CapId, Row, RowElem, Tag, Ty};

/// An argument passed to a parameter whose function type writes effects out in its R
/// (`[effect.escape]`).
pub(super) struct Provision {
    pub(super) arg: ExprId,
    /// The effects written out.
    pub(super) written: Vec<Tag>,
    /// The R of the callee ([`Callee::own`]).
    pub(super) own: Row,
}

/// The function being called, for the arguments checked next ([`BodyInfer::check_args`]).
pub(super) struct Callee {
    /// Its R at the call.
    pub(super) uses: Row,
    /// Its own R, which tells the effects that it does not provide. The effects that a set type
    /// parameter stands for at the call are not in it, so a declared R is without its variables; an
    /// inferred one is known once the sets are solved. `None` when the callee runs none of its
    /// arguments: a constructor only holds them, and a handler member is opened.
    pub(super) own: Option<Row>,
    /// The operation called. The type arguments of its effect can bring effects into the types of
    /// its parameters (`Tasks[{}, { Files }]`), and those are not written out there.
    pub(super) op: Option<DefId>,
}

impl BodyInfer<'_> {
    /// The effects that the function type `f` of the `index`-th parameter of `callee` writes out
    /// in its R.
    fn written_effects(&self, callee: &Callee, index: usize, f: &FnTy) -> Vec<Tag> {
        let declared = callee.op.and_then(|op| self.sigs.get(op));
        let is_written = |t: &Tag| match declared.map(|sig| &sig.scheme.ty) {
            Some(Ty::Fn(op)) => match op.params.get(index) {
                Some(Ty::Fn(p)) => p.uses.tags().any(|d| d.def == t.def),
                _ => false,
            },
            _ => true,
        };
        f.uses.tags().filter(|t| is_written(t)).cloned().collect()
    }

    /// Assigns `args` to the parameters `params` ([`Self::assign_args`]), reports a wrong number
    /// of them at `span` (E3101), checks each argument against its parameter's type and infers
    /// the extra ones (spec 6.2). `defaults` are the indices of the `params` that have a default
    /// value: the place of one that is not passed stays empty, and lowering puts the value there. In a
    /// module that does not enable the feature, every parameter is passed (`[fn.args]`).
    /// Returns the arguments in parameter order. Shared by calls and the arguments of init
    /// (`[effect.handler]`).
    pub(super) fn check_args(
        &mut self,
        callee_name: Option<&SmolStr>,
        labels: Option<&[Option<SmolStr>]>,
        params: &[Ty],
        defaults: &[usize],
        args: &[Arg],
        span: Span,
    ) -> Vec<Option<ExprId>> {
        let assigned = self.assign_args(
            callee_name,
            labels,
            params.len(),
            args.iter().map(|arg| (arg.label.as_ref(), arg.value)),
        );
        let enabled = self.sees_feature(emela_resolve::DEFAULT_ARGUMENTS);
        let optional = if enabled { defaults } else { &[] };
        let missing: Vec<usize> = (assigned.slots.iter().enumerate())
            .filter(|(i, slot)| slot.is_none() && !optional.contains(i))
            .map(|(i, _)| i)
            .collect();
        if !assigned.reported && (assigned.too_many || !missing.is_empty()) {
            let (max, found) = (params.len(), args.len());
            let min = max - optional.len();
            let kind = match callee_name {
                // The feature would accept the call.
                Some(callee)
                    if !enabled
                        && !assigned.too_many
                        && missing.iter().all(|i| defaults.contains(i)) =>
                {
                    DiagnosticKind::DefaultsNotEnabled {
                        callee: callee.clone(),
                        expected: max,
                        found,
                    }
                }
                Some(callee) if !optional.is_empty() => {
                    let callee = callee.clone();
                    if (min..=max).contains(&found) {
                        // The number is right, but these are not among the arguments.
                        let label = |&i: &usize| labels?.get(i)?.clone();
                        let params = missing.iter().filter_map(label).collect();
                        DiagnosticKind::MissingArgs { callee, params }
                    } else {
                        DiagnosticKind::ArgCountOutOfRange {
                            callee,
                            min,
                            max,
                            found,
                        }
                    }
                }
                _ => DiagnosticKind::WrongArgCount {
                    callee: callee_name.cloned(),
                    expected: max,
                    found,
                },
            };
            self.diags.push(Diagnostic {
                span: Some(span),
                kind,
            });
        }
        let callee = self.callee.take();
        for (index, (slot, param_ty)) in assigned.slots.iter().zip(params).enumerate() {
            if let Some(arg) = slot {
                // A function whose parameter's R writes out an effect that its own R does not
                // have provides that effect by name to the argument (`[effect.escape]`).
                if let Some(callee) = &callee
                    && let Ty::Fn(f) = self.ctx.shallow_resolved(param_ty.clone())
                {
                    let written = self.written_effects(callee, index, &f);
                    if matches!(self.program.exprs[*arg].kind, ExprKind::Lambda { .. }) {
                        let own = |t: &Tag| callee.uses.effect_tags().any(|o| o.def == t.def);
                        let provided: Vec<Tag> =
                            written.iter().filter(|t| !own(t)).cloned().collect();
                        if !provided.is_empty() {
                            self.provided_to_lambda = Some(provided);
                        }
                    }
                    if let Some(own) = &callee.own
                        && !written.is_empty()
                    {
                        self.provisions.push(Provision {
                            arg: *arg,
                            written,
                            own: own.clone(),
                        });
                    }
                }
                if let Ty::Cap(wanted, _) = &*self.ctx.shallow_resolve(param_ty) {
                    self.check_cap_arg(*arg, wanted, param_ty);
                } else {
                    self.check_expr(*arg, param_ty);
                }
            }
        }
        for extra in assigned.extra {
            self.infer_expr(extra);
        }
        assigned.slots
    }

    /// An argument passed to a parameter of type `use F1 + ... + Fm` (`[effect.use]`). A
    /// capability of `use E1 + ... + En` can be passed when every Fi is one of the Ej; when the
    /// parameter has fewer effects, the argument is recorded in `narrowings`, and only the
    /// operations of the Fi can be called through the parameter. A capability without some Fi is
    /// E4403. Anything else is checked against the parameter type as usual.
    pub(super) fn check_cap_arg(&mut self, arg: ExprId, wanted: &[Tag], param_ty: &Ty) {
        let actual = self.infer_expr(arg);
        let actual = self.self_as_capability(arg, actual);
        let span = self.program.exprs[arg].span;
        let Ty::Cap(have, have_caps) = self.ctx.shallow_resolve(&actual).into_owned() else {
            self.coerce_at(span, param_ty, &actual);
            return;
        };
        let wanted_caps = match &*self.ctx.shallow_resolve(param_ty) {
            Ty::Cap(_, caps) => caps.clone(),
            _ => Row::empty(),
        };
        let mut missing = Vec::new();
        let mut matched = Vec::with_capacity(wanted.len());
        for w in wanted {
            match have
                .iter()
                .find(|h| h.def == w.def && h.args.len() == w.args.len())
            {
                Some(h) => matched.push((w.clone(), h.clone())),
                None => missing.push(self.program.defs[w.def].name.clone()),
            }
        }
        if !missing.is_empty() {
            let cons = &self.ty_table.cons;
            let expected = SmolStr::new(self.ctx.resolve(param_ty).display(cons).to_string());
            let found = SmolStr::new(self.ctx.resolve(&actual).display(cons).to_string());
            self.diags.push(Diagnostic {
                span: Some(span),
                kind: DiagnosticKind::MissingCapabilityEffects {
                    expected,
                    found,
                    missing,
                },
            });
            return;
        }
        // The type arguments of each effect kept must match (spec 8.1), and the capabilities
        // the argument may be go into the set of the parameter (`[type.rules]`).
        // `self` of a handler that implements several effects is one capability in R; record the
        // effect it is passed as, and among them one that may suspend if there is one (E4302,
        // E4303, `[effect.use]`).
        let passed_caps = if have_caps.caps().any(|c| matches!(c.id, CapId::SelfOf(_))) {
            let tag = matched
                .iter()
                .map(|(w, _)| w)
                .find(|w| !is_immediate_effect(self.program, w.def))
                .or_else(|| matched.first().map(|(w, _)| w))
                .cloned();
            match tag {
                Some(tag) => Row::from_elems(have_caps.elems().iter().map(|e| match e {
                    RowElem::Cap(c) if matches!(c.id, CapId::SelfOf(_)) => RowElem::Cap(CapElem {
                        tag: tag.clone(),
                        ..c.clone()
                    }),
                    e => e.clone(),
                })),
                None => have_caps.clone(),
            }
        } else {
            have_caps.clone()
        };
        for (w, h) in &matched {
            self.coerce_at(
                span,
                &Ty::cap([w.clone()], wanted_caps.clone()),
                &Ty::cap([h.clone()], passed_caps.clone()),
            );
        }
        if have.len() > wanted.len() {
            self.narrowings.insert(arg, wanted.to_vec());
        }
    }

    /// `self` in an operation body or in release, passed to a parameter of type `use E`, is the
    /// capability of the handler (`[effect.handler]`): its type is recorded as such, and lowering
    /// makes the handler's value from the state.
    pub(super) fn self_as_capability(&mut self, arg: ExprId, actual: Ty) -> Ty {
        let program = self.program;
        let ExprKind::Path(Res::Local(l)) = program.exprs[arg].kind else {
            return actual;
        };
        let Some(&handler) = self.self_owner.get(l) else {
            return actual;
        };
        let tags = self.sigs.handler_effects(handler).to_vec();
        if tags.is_empty() {
            return actual;
        }
        let cap = Ty::cap(
            tags,
            Row::from_elems([RowElem::Cap(CapElem {
                id: CapId::SelfOf(handler),
                name: SmolStr::new("self"),
                tag: self.self_cap_tag(handler),
            })]),
        );
        self.exprs.insert(arg, cap.clone());
        self.self_caps.insert(arg);
        cap
    }

    /// Reorders arguments by parameter position: positional arguments from the front, named
    /// arguments by label. Used both for call arguments (`ExprId`) and constructor pattern
    /// arguments (`PatId`).
    ///
    /// `labels` are the callee's parameter labels, or `None` for a value not referred to by name
    /// (a local variable, a lambda). Label errors are reported here; count errors are reported by
    /// the caller, since calls and patterns have different rules.
    pub(super) fn assign_args<'l, T: Copy>(
        &mut self,
        callee_name: Option<&SmolStr>,
        labels: Option<&[Option<SmolStr>]>,
        n_params: usize,
        args: impl IntoIterator<Item = (Option<&'l Label>, T)>,
    ) -> Assigned<T> {
        let mut assigned = Assigned {
            slots: vec![None; n_params],
            extra: Vec::new(),
            reported: false,
            too_many: false,
        };
        let mut next_positional = 0;
        let mut seen_named = false;

        for (label, value) in args {
            match label {
                None => {
                    // A positional argument after a named one is E1107 (already reported
                    // by the parser): infer it without a slot, so it cannot overwrite a
                    // named argument's slot or add count and type cascades (#954).
                    if seen_named {
                        assigned.extra.push(value);
                        assigned.reported = true;
                    } else if next_positional < n_params {
                        assigned.slots[next_positional] = Some(value);
                    } else {
                        assigned.extra.push(value);
                        assigned.too_many = true;
                    }
                    next_positional += 1;
                }
                Some(label) => {
                    seen_named = true;
                    match label_slot(callee_name, labels, &assigned.slots, &label.name) {
                        Ok(i) => assigned.slots[i] = Some(value),
                        Err(kind) => {
                            self.diags.push(Diagnostic {
                                span: Some(label.span),
                                kind,
                            });
                            assigned.reported = true;
                            assigned.extra.push(value);
                        }
                    }
                }
            }
        }

        assigned
    }
}

/// The position for a named argument, or the diagnostic explaining why it cannot be placed.
fn label_slot<T>(
    callee_name: Option<&SmolStr>,
    labels: Option<&[Option<SmolStr>]>,
    slots: &[Option<T>],
    label: &SmolStr,
) -> Result<usize, DiagnosticKind> {
    let labels = labels.ok_or_else(|| DiagnosticKind::LabelOnUnnamedCallee {
        label: label.clone(),
    })?;

    let i = labels
        .iter()
        .position(|l| l.as_ref() == Some(label))
        .ok_or_else(|| DiagnosticKind::UnknownLabel {
            callee: callee_name.cloned().unwrap_or_default(),
            label: label.clone(),
        })?;

    if slots[i].is_some() {
        return Err(DiagnosticKind::DuplicateArg {
            label: label.clone(),
        });
    }

    Ok(i)
}
