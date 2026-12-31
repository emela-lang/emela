//! Handler bodies: init, release and the operation bodies, and the handlers that a handler's init
//! provides to its members (`[effect.handler]`).

use emela_resolve::hir::{
    DefId, DefModule, ExprId, ExprKind, HandlerItem, HandlerKind, Item, LocalKind, MemberKind,
    Param, Program, Res, Stmt,
};
use rustc_hash::FxHashSet;
use smol_str::SmolStr;

use super::{BodyInfer, HandlerBody, HandlerPart};
use crate::decl::layer::Supplier;
use crate::decl::lower::is_intrinsic_effect;
use crate::diagnostic::{Diagnostic, DiagnosticKind, HandlerBodyPart, UsedByName};
use crate::infer::SetKind;
use crate::sparse::SparseMap;
use crate::ty::{CapElem, CapId, Row, RowElem, Tag, Ty, TyParam, substitute, substitute_bound};

impl BodyInfer<'_> {
    /// Infers a handler's init, release and operation bodies (spec 8.4).
    ///
    /// - init's value is the handler value. If the handler has fields, init is required (E4006).
    /// - `self` in release and operation bodies is the handler value. release's value is dropped.
    /// - Operation parameter and return types come from the effect operation's declaration. The
    ///   value of the body is the result of the operation, also of a suspend fn.
    /// - Handlers for a host effect cannot be written (`[effect.host]`).
    pub(super) fn infer_handler(&mut self, def: DefId, item: &HandlerItem) {
        let program = self.program;
        // The runtime implements a built-in handler (`Queue`, `[kw.annotation]`): it has no
        // init, release or operations to check.
        if item.is_intrinsic {
            return;
        }
        let span = program.defs[def].span;
        // The effects listed after `:` (`[effect.handler]`); one that did not resolve leaves the
        // handler unchecked, as name resolution has reported it.
        let mut effects: Vec<DefId> = Vec::with_capacity(item.effects.len());
        for e in &item.effects {
            let Res::Def(effect) = e.res else {
                return;
            };
            if program.is_provided_by_host(effect) {
                self.diags.push(Diagnostic {
                    span,
                    kind: DiagnosticKind::HostEffectHandler {
                        handler: program.defs[def].name.clone(),
                        effect: program.defs[effect].name.clone(),
                        is_member: false,
                    },
                });
                return;
            }
            // Only a built-in handler, or the scope function, provides a built-in effect
            // (`Tasks`, `[task.group]`; `Queue`, `[task.queue]`).
            if is_intrinsic_effect(program, effect) {
                let name = program.defs[effect].name.clone();
                self.diags.push(Diagnostic {
                    span,
                    kind: DiagnosticKind::IntrinsicHandler {
                        handler: program.defs[def].name.clone(),
                        provider: self
                            .builtins
                            .provider(effect)
                            .cloned()
                            .unwrap_or(name.clone()),
                        effect: name,
                        is_member: false,
                    },
                });
                return;
            }
            // A handler of a label is E4003 (signatures); its operations are not looked up.
            if crate::decl::signature::is_label(program, effect) {
                return;
            }
            if !effects.contains(&effect) {
                effects.push(effect);
            }
        }
        if effects.is_empty() {
            return;
        }
        let handler_ty = self.ty_table.self_ty(def).unwrap_or(Ty::Error);
        if item.is_dyn() {
            self.infer_dyn_handler(def, item);
            return;
        }
        let outer_self = self.self_handler.replace(def);
        match item.init {
            Some(init) => {
                let params = self.sigs.init_params(def).map(|p| p.tys.clone());
                for (i, p) in item.init_params.iter().enumerate() {
                    let ty = params
                        .as_ref()
                        .and_then(|tys| tys.get(i).cloned())
                        .unwrap_or(Ty::Error);
                    self.set_local(p.local, ty);
                }
                self.in_init = Some(def);
                // The sets of the fields are decided by what the init gives them; the fields
                // given cannot record a capability of a with inside the init (E4405).
                let made = self.fresh_hidden_caps(def, &handler_ty);
                self.check_expr(init, &made);
                self.in_init = None;
                self.handler_parts.push(HandlerPart {
                    handler: def,
                    body: init,
                    release: false,
                });
            }
            None if !item.fields.is_empty() => self.diags.push(Diagnostic {
                span,
                kind: DiagnosticKind::MissingInit {
                    handler: program.defs[def].name.clone(),
                },
            }),
            None => {}
        }
        if let Some((self_local, body)) = item.release {
            self.set_local(self_local, handler_ty.clone());
            self.self_owner.insert(self_local, def);
            self.infer_expr(body);
            self.handler_parts.push(HandlerPart {
                handler: def,
                body,
                release: true,
            });
        }
        // The operations of every listed effect, in the order of the effects
        // (`[effect.handler]`). A missing handler member is E4001 too, listed after the
        // operations.
        let inner_member = |inner: DefId| match program.item(inner) {
            Some(Item::Handler(h)) => h.member,
            _ => None,
        };
        let declared = |members: bool| -> Vec<DefId> {
            effects
                .iter()
                .flat_map(|&effect| match program.item(effect) {
                    Some(Item::Effect(e)) if members => e.members.as_slice(),
                    Some(Item::Effect(e)) => e.ops.as_slice(),
                    _ => &[],
                })
                .copied()
                .collect()
        };
        let (ops, members) = (declared(false), declared(true));
        // An operation whose name another listed effect has too is E4012
        // (`check_listed_effect`), not missing.
        let missing: Vec<SmolStr> = ops
            .iter()
            .filter(|&&op| !item.ops.iter().any(|h| h.op == Res::Def(op)))
            .map(|&op| program.defs[op].name.clone())
            .filter(|name| {
                ops.iter()
                    .filter(|&&o| program.defs[o].name == *name)
                    .count()
                    == 1
            })
            .collect();
        let missing_members: Vec<SmolStr> = members
            .iter()
            .filter(|&&m| {
                !item
                    .inner
                    .iter()
                    .any(|&i| inner_member(i) == Some(Res::Def(m)))
            })
            .map(|&m| program.defs[m].name.clone())
            .collect();
        for (k, &inner) in item.inner.iter().enumerate() {
            if let Some(Res::Def(m)) = inner_member(inner)
                && item.inner[..k]
                    .iter()
                    .any(|&i| inner_member(i) == Some(Res::Def(m)))
            {
                self.diags.push(Diagnostic {
                    span: program.defs[inner].span,
                    kind: DiagnosticKind::DuplicateHandlerOp {
                        op: program.defs[m].name.clone(),
                    },
                });
            }
        }
        if let Some(Res::Def(member)) = item.member {
            self.check_inner_handler(def, member, item);
        }
        if !missing.is_empty() || !missing_members.is_empty() {
            self.diags.push(Diagnostic {
                span,
                kind: DiagnosticKind::MissingHandlerOps {
                    handler: program.defs[def].name.clone(),
                    ops: missing,
                    members: missing_members,
                },
            });
        }

        for (index, hop) in item.ops.iter().enumerate() {
            self.set_local(hop.self_local, handler_ty.clone());
            self.self_owner.insert(hop.self_local, def);
            let op = match hop.op {
                Res::Def(op) if item.ops[..index].iter().any(|h| h.op == hop.op) => {
                    self.diags.push(Diagnostic {
                        span: Some(hop.name.span),
                        kind: DiagnosticKind::DuplicateHandlerOp {
                            op: program.defs[op].name.clone(),
                        },
                    });
                    None
                }
                Res::Def(op) => Some(op),
                // Name resolution has reported this.
                _ => None,
            };
            let declared = match op.and_then(|op| program.item(op)) {
                Some(Item::Op(o)) => Some(o),
                _ => None,
            };
            // The value of the body is the result of the operation, whether it is a suspend fn or
            // not. The form before 0.30, `suspend fn` with `resume` as the last parameter, is
            // E4017, and its body is not checked against the result.
            let old_resume = match declared {
                Some(o) if hop.is_suspend && hop.params.len() == o.sig.params.len() + 1 => {
                    hop.params.last()
                }
                _ => None,
            };
            if hop.is_suspend {
                self.diags.push(Diagnostic {
                    span: Some(hop.name.span),
                    kind: DiagnosticKind::SuspendImpl {
                        op: hop.name.name.clone(),
                        takes_resume: old_resume.is_some(),
                    },
                });
            }
            // Effect type parameters are replaced with the types written in the handler head
            // for the effect that declares the operation (spec 8.1).
            let effect_args = op
                .and_then(|op| self.sigs.handler_effect_of(program, def, op))
                .map(|t| t.args.clone())
                .unwrap_or_default();
            // A capability-bound type of the effect in the result records the handler's
            // `self` (`[effect.handler]`).
            let mut rigid = Vec::new();
            let f = match op.and_then(|op| self.sigs.get(op)).map(|s| {
                let ty = substitute_bound(&s.scheme.ty, &effect_args);
                // A capability parameter is an unknown set in the implementation
                // (`[effect.handler]`), which ends with the body.
                let ty = match hop.body {
                    Some(body) => {
                        let rows: Vec<Row> = s
                            .scheme
                            .params
                            .iter()
                            .enumerate()
                            .map(|(i, p)| match &p.caps {
                                Some(tags) if p.name != "C(self)" => {
                                    let cap = CapElem {
                                        id: CapId::Rigid {
                                            binder: body,
                                            index: i as u32,
                                        },
                                        name: p
                                            .name
                                            .trim_start_matches("C(")
                                            .trim_end_matches(')')
                                            .into(),
                                        tag: tags.first().cloned().unwrap_or_else(|| Tag::new(def)),
                                    };
                                    rigid.push(cap.clone());
                                    Row::from_elems([RowElem::Cap(cap)])
                                }
                                _ => Row::from_elems([RowElem::Bound(i as u32)]),
                            })
                            .collect();
                        substitute(&ty, &[], &rows)
                    }
                    None => ty,
                };
                match s.scheme.params.last() {
                    Some(p) if p.name == "C(self)" => {
                        let recv = s.scheme.params.len() - 1;
                        let mut rows: Vec<Row> = (0..recv)
                            .map(|i| Row::from_elems([RowElem::Bound(i as u32)]))
                            .collect();
                        rows.push(Row::from_elems([RowElem::Cap(CapElem {
                            id: CapId::SelfOf(def),
                            name: SmolStr::new("self"),
                            tag: p
                                .caps
                                .as_ref()
                                .and_then(|t| t.first().cloned())
                                .unwrap_or_else(|| Tag::new(def)),
                        })]));
                        substitute(&ty, &[], &rows)
                    }
                    _ => ty,
                }
            }) {
                Some(Ty::Fn(f)) => Some(*f),
                _ => None,
            };
            let Some(f) = f else {
                // Operations whose type cannot be determined still have their expressions
                // inferred and types recorded.
                for p in &hop.params {
                    self.set_local(p.local, Ty::Error);
                }
                if let Some(body) = hop.body {
                    self.infer_expr(body);
                }
                continue;
            };
            let params = f.params.clone();
            if hop.params.len() != params.len() && old_resume.is_none() {
                self.diags.push(Diagnostic {
                    span: Some(hop.name.span),
                    kind: DiagnosticKind::HandlerOpArgCount {
                        op: hop.name.name.clone(),
                        member: false,
                        expected: params.len(),
                        found: hop.params.len(),
                    },
                });
            }
            // The capability parameters above belong to the scope of the body, so a written
            // parameter type, whose omitted sets are fresh set variables, is lowered inside it.
            if let Some(body) = hop.body {
                self.ctx.enter_scope(body);
            }
            // A written parameter type MUST be the declared one
            // (`[effect.handler]`); the parameter has the declared type either way.
            for (i, p) in hop.params.iter().enumerate() {
                let ty = params.get(i).cloned().unwrap_or(Ty::Error);
                if let Some(written) = p.ty {
                    let written_ty = self.lower_type(written);
                    let span = program.types[written]
                        .span
                        .unwrap_or(program.locals[p.local].span);
                    self.expect_written_at(span, &ty, &written_ty);
                }
                self.set_local(p.local, ty);
            }
            let Some(body) = hop.body else {
                continue;
            };
            if !rigid.is_empty() {
                self.quantified_lambdas.insert(body, rigid);
            }
            if program.delegations.contains_idx(body) {
                self.delegated.insert(body, f.clone());
            }
            if old_resume.is_some() {
                self.infer_expr(body);
            } else {
                self.check_expr(body, &f.ret);
            }
            self.ctx.exit_scope();
            self.handler_bodies.push(HandlerBody {
                handler: def,
                index,
                body,
                fails: f.fails.clone(),
                suspend: declared.is_some_and(|o| o.sig.is_suspend),
            });
        }
        self.self_handler = outer_self;
    }

    /// The setup of a `dyn handler` (`[effect.dyn-handler]`): its body, where each `provide` has
    /// the type Never and is inferred in place ([`Self::infer_in_provide`]).
    fn infer_dyn_handler(&mut self, def: DefId, item: &HandlerItem) {
        let program = self.program;
        let data = &program.defs[def];
        if let HandlerKind::Dyn {
            suspend: Some(_), ..
        } = item.kind
        {
            self.diags.push(Diagnostic {
                span: data.span,
                kind: DiagnosticKind::SuspendDynHandler {
                    handler: data.name.clone(),
                    member: item.member.is_some(),
                },
            });
        }
        // The syntax has reported a missing body.
        let Some(body) = item.init else {
            return;
        };
        let mut rigid = Vec::new();
        let tys = match item.member {
            Some(Res::Def(member)) => {
                self.check_inner_handler(def, member, item);
                let sets = self.sigs.init_params(def);
                // The capability sets of the parameters are unknown in the implementation, as
                // those of the parameters of an operation are, and end with it.
                for (i, tags) in sets.iter().flat_map(|p| p.cap_effects.iter()).enumerate() {
                    rigid.push(CapElem {
                        id: CapId::Rigid {
                            binder: body,
                            index: i as u32,
                        },
                        name: sets.expect("it has sets").cap_names[i].clone(),
                        tag: tags.first().cloned().unwrap_or_else(|| Tag::new(def)),
                    });
                }
                let rows: Vec<Row> = (rigid.iter().cloned())
                    .map(|cap| Row::from_elems([RowElem::Cap(cap)]))
                    .collect();
                self.inner_member_ty(def, member).map(|f| {
                    let tys = f.params.iter();
                    tys.map(|t| substitute(t, &[], &rows)).collect::<Vec<_>>()
                })
            }
            // Name resolution has reported this.
            Some(_) => None,
            None => Some(
                self.sigs
                    .init_params(def)
                    .map_or(Vec::new(), |p| p.tys.clone()),
            ),
        };
        if let Some(tys) = &tys
            && tys.len() != item.init_params.len()
        {
            self.diags.push(Diagnostic {
                span: data.span,
                kind: DiagnosticKind::HandlerOpArgCount {
                    op: data.name.clone(),
                    member: true,
                    expected: tys.len(),
                    found: item.init_params.len(),
                },
            });
        }
        // The whole body sees the parameters of the top-level handler.
        let outer_init = self.in_init;
        if item.member.is_none() {
            self.in_init = Some(def);
        }
        let outer_dyn = std::mem::replace(&mut self.in_dyn, true);
        let outer_self = self.self_handler.take();
        self.ctx.enter_scope(body);
        for (i, p) in item.init_params.iter().enumerate() {
            let ty = (tys.as_ref())
                .and_then(|tys| tys.get(i).cloned())
                .unwrap_or(Ty::Error);
            if item.member.is_some()
                && let Some(written) = p.ty
            {
                let written_ty = self.lower_type(written);
                let span = program.types[written]
                    .span
                    .unwrap_or(program.locals[p.local].span);
                self.expect_written_at(span, &ty, &written_ty);
            }
            self.set_local(p.local, ty);
        }
        if !rigid.is_empty() {
            self.quantified_lambdas.insert(body, rigid);
        }
        self.infer_expr(body);
        self.ctx.exit_scope();
        self.self_handler = outer_self;
        self.in_dyn = outer_dyn;
        self.in_init = outer_init;
        self.dyn_handlers.push(def);
        self.handler_parts.push(HandlerPart {
            handler: def,
            body,
            release: false,
        });
    }

    /// Infers a `provide`, or a member implemented in one, where the `provide` is written: its
    /// bodies use the types of the locals around it, and belong to the group of the top-level
    /// `dyn handler` (`[effect.dyn-handler]`).
    pub(super) fn infer_in_provide(&mut self, def: DefId) {
        let program = self.program;
        let Some(Item::Handler(item)) = program.item(def) else {
            return;
        };
        let uses = self.ctx.new_row_var();
        let fails = self.ctx.new_row_var();
        self.pending_handlers.push((def, uses, fails));
        self.infer_handler(def, item);
        for &inner in &item.inner {
            self.infer_in_provide(inner);
        }
    }

    /// E4019: a provide position of a `dyn handler` that is neither `provide` nor of type Never
    /// (`[effect.dyn-handler]`).
    pub(super) fn check_provide_positions(&mut self) {
        let program = self.program;
        for def in std::mem::take(&mut self.dyn_handlers) {
            let Some(Item::Handler(item)) = program.item(def) else {
                continue;
            };
            let (HandlerKind::Dyn { positions, .. }, Some(body)) = (&item.kind, item.init) else {
                continue;
            };
            let mut stack = vec![body];
            // The outermost expression written at each position.
            let mut at: Vec<Option<ExprId>> = vec![None; positions.len()];
            while let Some(expr) = stack.pop() {
                let e = &program.exprs[expr];
                if let Some(i) = positions.iter().position(|p| *p == e.span) {
                    // A block and its only statement do not have the same span, but an expression
                    // that lowering makes has that of what it comes from.
                    at[i].get_or_insert(expr);
                }
                if !matches!(e.kind, ExprKind::Provide { .. }) {
                    stack.extend(program.child_exprs(expr));
                }
            }
            for expr in at.into_iter().flatten() {
                let ty = self.exprs.get(expr).map(|t| self.ctx.resolve(t));
                if matches!(ty, None | Some(Ty::Never | Ty::Error)) {
                    continue;
                }
                let is_loop = matches!(
                    &program.exprs[expr].kind,
                    ExprKind::Block(b) if matches!(
                        b.stmts.as_slice(),
                        [Stmt::LocalFn(f)] if program.locals[f.local].kind == LocalKind::Loop
                    )
                );
                self.diags.push(Diagnostic {
                    span: Some(program.exprs[expr].span),
                    kind: DiagnosticKind::MissingProvide { is_loop },
                });
            }
        }
    }

    /// The effects used by name where a handler can only use the capabilities it captures: E4301
    /// in the operations and the members of a `provide` and in a `dyn handler` member of a
    /// `handler` (`[effect.dyn-handler]`), and W4003 in the other bodies of a `handler` in a
    /// module that enables `dyn-handler` (`[effect.handler]`). The host provides the host effects
    /// and the host kinds, and the declaration of the handler the External of its module.
    pub(super) fn check_used_by_name(&mut self) {
        let program = self.program;
        let mut bodies: Vec<(DefId, ExprId, HandlerBodyPart, bool)> = Vec::new();
        let item = |def: DefId| match program.item(def) {
            Some(Item::Handler(h)) => Some(h),
            _ => None,
        };
        let name = |def: DefId| program.defs[def].name.clone();
        for b in &self.handler_bodies {
            let Some(h) = item(b.handler) else { continue };
            let closed = in_provide(program, b.handler);
            let op = h.ops[b.index].name.name.clone();
            bodies.push((b.handler, b.body, HandlerBodyPart::Operation(op), closed));
        }
        for p in &self.handler_parts {
            let Some(h) = item(p.handler) else { continue };
            // The `release` of a `provide` is found from the setup that it is in, whose `with`s
            // provide their effects to it.
            if h.member.is_none() || h.kind == HandlerKind::Provide {
                continue;
            }
            let closed = h.is_dyn();
            let part = match (p.release, closed) {
                (true, _) => HandlerBodyPart::Release(name(p.handler)),
                (false, true) => HandlerBodyPart::Setup(name(p.handler)),
                (false, false) => HandlerBodyPart::Init(name(p.handler)),
            };
            bodies.push((p.handler, p.body, part, closed));
        }
        if bodies.is_empty() {
            return;
        }
        let rows = self.resolved_rows(SetKind::Effects);
        let closed_bodies: Vec<ExprId> = (bodies.iter())
            .filter(|(.., closed)| *closed)
            .map(|&(_, body, ..)| body)
            .collect();
        self.check_through_aliases(&closed_bodies, &rows);
        for (handler, body, part, closed) in bodies {
            let DefModule::Source(module) = program.defs[handler].module else {
                continue;
            };
            // What the bundled sources do is not the program's.
            if !closed
                && program
                    .modules
                    .get(module)
                    .is_none_or(|items| items.is_core)
            {
                continue;
            }
            let external = program.external_effect(module);
            let by_name: Vec<RowElem> = (rows.get(body).into_iter())
                .flat_map(|row| row.elems())
                .filter(|e| match e {
                    RowElem::Tag(t) => {
                        !program.is_provided_by_host(t.def)
                            && external != Some(t.def)
                            && !t.args.contains(&Ty::Error)
                    }
                    _ => false,
                })
                .cloned()
                .collect();
            let top = program.outermost_handler(handler);
            // The type parameters in the effects are those of the top-level handler.
            let params = self.def_params(top);
            let mut uses = Vec::new();
            for (origin, elems) in self.uses_by_name(&rows, body, &by_name) {
                // What the setup leaves to a `provide` is used in its `release`.
                let ExprKind::Provide { handler } = program.exprs[origin].kind else {
                    uses.push((origin, elems, part.clone(), body));
                    continue;
                };
                let Some((_, release)) = item(handler).and_then(|h| h.release) else {
                    continue;
                };
                let owner = program.defs[handler].parent.unwrap_or(handler);
                let part = HandlerBodyPart::Release(name(owner));
                uses.extend(
                    (self.uses_by_name(&rows, release, &elems).into_iter())
                        .map(|(origin, elems)| (origin, elems, part.clone(), release)),
                );
            }
            for (origin, elems, part, body) in uses {
                let through = match &program.exprs[origin].kind {
                    // An expression that opens a handler member (`Files.Open(path)`) names the
                    // effect of the member itself, as an item of a with does.
                    ExprKind::Call { callee, .. } => self.member_opens.get(*callee).is_none(),
                    ExprKind::Binary { .. } => true,
                    ExprKind::With { handlers, .. } => handlers.iter().any(|i| {
                        let opens = |res: Res| matches!(res, Res::Def(d) if matches!(program.item(d), Some(Item::Handler(_) | Item::Layer(_))));
                        opens(i.res) || i.by.is_some_and(|(res, _)| opens(res))
                    }),
                    _ => false,
                };
                let cons = &self.ty_table.cons;
                let is_generic = matches!(elems.first(), Some(RowElem::Tag(t))
                    if program.is_generic_effect(t.def));
                let provide = elems.first().map_or_else(SmolStr::default, |e| {
                    self.effect_to_provide(rows.get(body), e, &params)
                });
                let effects = (elems.into_iter())
                    .map(|e| {
                        let row = Row::from_elems([e]);
                        SmolStr::new(row.display_effects(cons, &params).to_string())
                    })
                    .collect();
                self.diags.push(Diagnostic {
                    span: Some(program.exprs[origin].span),
                    kind: DiagnosticKind::UsedByName(Box::new(UsedByName {
                        part,
                        effects,
                        provide,
                        is_generic,
                        handler: name(top),
                        is_dyn: item(top).is_some_and(HandlerItem::is_dyn),
                        through,
                        deprecated: !closed,
                    })),
                });
            }
        }
    }

    /// The effect `elem` as an item of a with writes it, for the help. The name of an effect that a
    /// capability-bound type records has no type arguments (`[type.rules]`), and an item needs them
    /// (E4008): they are those of the only other use of the effect in `body`, the R of the body, or
    /// `...` when that does not tell them. `bound` names the type parameters of the handler.
    fn effect_to_provide(&self, body: Option<&Row>, elem: &RowElem, bound: &[TyParam]) -> SmolStr {
        let program = self.program;
        let cons = &self.ty_table.cons;
        let show = |e: &RowElem| {
            let row = Row::from_elems([e.clone()]);
            SmolStr::new(row.display_effects(cons, bound).to_string())
        };
        let RowElem::Tag(tag) = elem else {
            return show(elem);
        };
        let params = crate::decl::lower::effect_params(program, tag.def).len();
        if params == 0 || !tag.args.is_empty() {
            return show(elem);
        }
        let mut written = (body.into_iter().flat_map(|row| row.elems()))
            .filter(|e| matches!(e, RowElem::Tag(t) if t.def == tag.def && !t.args.is_empty()));
        match (written.next(), written.next()) {
            (Some(only), None) => show(only),
            _ => {
                let holes = vec!["..."; params].join(", ");
                SmolStr::new(format!("{}[{holes}]", program.defs[tag.def].name))
            }
        }
    }

    /// Finds the items that open a handler member through an effect alias (E4404) where opening it
    /// through the effect is allowed: the effect is in none of `rows`, the R of the `bodies` that
    /// cannot use an effect by name.
    ///
    /// Where a function that contains the item has the effect in a written set, a call of it does
    /// not tell which item the effect comes from. The effect is then taken to be the item's if it
    /// is left in the R of the body by any use, which is E4301 there and has the same help.
    fn check_through_aliases(&mut self, bodies: &[ExprId], rows: &SparseMap<ExprId, Row>) {
        let program = self.program;
        let mut used: FxHashSet<ExprId> = (bodies.iter())
            .filter_map(|&body| rows.get(body))
            .flat_map(Row::caps)
            .filter_map(|c| match c.id {
                CapId::Named { provider, .. } => Some(provider),
                _ => None,
            })
            .collect();
        for (alias, tag) in std::mem::take(&mut self.written_aliases) {
            let at = program.exprs[alias].span;
            // The operations of a `provide` are inside the setup, and bodies of their own.
            let body = (bodies.iter().copied())
                .filter(|&b| {
                    let span = program.exprs[b].span;
                    span.module == at.module && span.range.contains_range(at.range)
                })
                .min_by_key(|&b| program.exprs[b].span.range.len());
            if let Some(row) = body.and_then(|b| rows.get(b))
                && self.ctx.row_has_tag(row, &tag)
            {
                used.insert(alias);
            }
        }
        let allowed = (self.through_aliases.iter()).filter(|alias| !used.contains(alias));
        self.by_name = allowed.map(|&alias| program.exprs[alias].span).collect();
    }

    /// Every expression in `body` that uses one of `effects` by name, in source order, with those
    /// it uses. What a `with` provides by name to its body is not used by name outside.
    fn uses_by_name(
        &self,
        rows: &SparseMap<ExprId, Row>,
        body: ExprId,
        effects: &[RowElem],
    ) -> Vec<(ExprId, Vec<RowElem>)> {
        let mut out = Vec::new();
        let mut stack = vec![(body, effects.to_vec())];
        while let Some((expr, effects)) = stack.pop() {
            let mut own = effects.clone();
            let mut inner = Vec::new();
            for sub in self.sub_exprs(expr) {
                let Some(row) = rows.get(sub) else { continue };
                let provided = match &self.program.exprs[expr].kind {
                    ExprKind::With { body, .. } if *body == sub => self.with_handlers.get(expr),
                    _ => None,
                };
                let used: Vec<RowElem> = (effects.iter())
                    .filter(|e| row.contains(e))
                    .filter(|e| {
                        !provided.is_some_and(|info| {
                            (info.binds.iter())
                                .any(|b| b.named && RowElem::Tag(b.effect.clone()) == **e)
                        })
                    })
                    .cloned()
                    .collect();
                if !used.is_empty() {
                    own.retain(|e| !used.contains(e));
                    inner.push((sub, used));
                }
            }
            // An item of a `with` uses what it names or its handler requires, also when the body
            // uses it again.
            if let Some(info) = self.with_handlers.get(expr) {
                let of_item = |e: &RowElem| {
                    info.binds.iter().any(|b| match &b.supplier {
                        Supplier::Effect(tag) => RowElem::Tag(tag.clone()) == *e,
                        Supplier::Handler(h) => self.handler_deps(*h).contains(e),
                        _ => false,
                    })
                };
                own = (effects.iter())
                    .filter(|e| own.contains(e) || of_item(e))
                    .cloned()
                    .collect();
            }
            if !own.is_empty() {
                out.push((expr, own));
            }
            stack.extend(inner.into_iter().rev());
        }
        out
    }

    /// See [`crate::decl::signature::Signatures::inner_member_ty`].
    pub(super) fn inner_member_ty(
        &mut self,
        handler: DefId,
        member: DefId,
    ) -> Option<crate::ty::FnTy> {
        let ty = self.sigs.inner_member_ty(self.program, handler, member)?;
        match self.ctx.resolve(&ty) {
            Ty::Fn(f) => Some(*f),
            _ => None,
        }
    }

    /// An inner handler implements the handler member of its name (`[effect.handler]`): it
    /// implements the effect the member declares, and its init takes the member's parameters with
    /// the same names and types (E4011).
    pub(super) fn check_inner_handler(&mut self, def: DefId, member: DefId, item: &HandlerItem) {
        let program = self.program;
        let Some(f) = self.inner_member_ty(def, member) else {
            return;
        };
        let Some(Item::Member(m)) = program.item(member) else {
            return;
        };
        let has_state = item.init.is_some() || !item.fields.is_empty() || item.release.is_some();
        let fits = match (m.kind, &item.kind) {
            (MemberKind::Dyn, HandlerKind::Dyn { .. })
            | (MemberKind::Static, HandlerKind::StaticMember)
            | (MemberKind::Init, HandlerKind::Plain) => true,
            // `handler M: E { ... }` with operations and members only.
            (MemberKind::Static, HandlerKind::Plain) => !has_state,
            _ => false,
        };
        let cons = &self.ty_table.cons;
        let effect = program.defs[member]
            .parent
            .map(|e| program.defs[e].name.clone())
            .unwrap_or_default();
        let mismatch = |reason| DiagnosticKind::InnerHandlerMismatch {
            handler: program.defs[def].name.clone(),
            member: program.defs[member].name.clone(),
            effect: effect.clone(),
            reason: Box::new(reason),
        };
        if !fits {
            self.diags.push(Diagnostic {
                span: program.defs[def].span,
                kind: mismatch(crate::diagnostic::InnerHandlerMismatch::Form { member: m.kind }),
            });
            return;
        }
        // The effects and the parameters of the other forms are those of the member.
        if item.kind != HandlerKind::Plain {
            return;
        }
        // The inner handler implements the same effects as the member, in any order.
        let own = self.sigs.handler_effects(def);
        if let Ty::Cap(expected, _) = &f.ret
            && !own.is_empty()
            && !matches!(Ty::cap(own.iter().cloned(), Row::empty()), Ty::Cap(own, _) if own == *expected)
        {
            let show = |ts: &[Tag]| {
                let parts: Vec<String> = ts
                    .iter()
                    .map(|t| {
                        Row::of_tag(t.clone())
                            .display_effects(cons, &[])
                            .to_string()
                    })
                    .collect();
                SmolStr::new(parts.join(" + "))
            };
            self.diags.push(Diagnostic {
                span: program.defs[def].span,
                kind: mismatch(crate::diagnostic::InnerHandlerMismatch::Effect {
                    expected: show(expected),
                    found: show(own),
                }),
            });
        }
        let names = |ps: &[Param]| -> Vec<SmolStr> {
            ps.iter()
                .map(|p| program.locals[p.local].name.clone())
                .collect()
        };
        let show_params = |names: &[SmolStr], tys: &[Ty]| -> SmolStr {
            let parts: Vec<String> = names
                .iter()
                .zip(tys)
                .map(|(n, t)| format!("{n}: {}", t.display(cons)))
                .collect();
            SmolStr::new(format!("({})", parts.join(", ")))
        };
        let expected_names = names(&m.sig.params);
        let expected = show_params(&expected_names, &f.params);
        let found = match item.init {
            Some(_) => {
                let tys = self
                    .sigs
                    .init_params(def)
                    .map(|p| p.tys.clone())
                    .unwrap_or_default();
                let found_names = names(&item.init_params);
                let same = found_names == expected_names && tys == f.params;
                (!same).then(|| Some(show_params(&found_names, &tys)))
            }
            // Without an init, the handler takes no arguments.
            None => (!f.params.is_empty()).then_some(None),
        };
        if let Some(found) = found {
            self.diags.push(Diagnostic {
                span: program.defs[def].span,
                kind: mismatch(crate::diagnostic::InnerHandlerMismatch::Params {
                    params: expected,
                    found,
                }),
            });
        }
    }

    /// A handler's dependencies (the union of the R of init, release and the operation bodies):
    /// computed in an earlier group, or a set variable within this group. Empty for handlers not
    /// inferred (Async handlers).
    pub(super) fn handler_deps(&self, handler: DefId) -> Row {
        if let Some(row) = self.handler_facts.uses.get(handler) {
            return row.clone();
        }
        match self.pending_handlers.iter().find(|(h, _, _)| *h == handler) {
            Some(&(_, v, _)) => Row::var(v),
            None => Row::empty(),
        }
    }

    /// `ty`, the type `def` names, with its hidden capability sets replaced by fresh set variables.
    pub(super) fn fresh_hidden_caps(&mut self, def: DefId, ty: &Ty) -> Ty {
        let (Ty::Named(con, args), Some(caps)) = (ty, self.ty_table.decl_caps(def)) else {
            return ty.clone();
        };
        let visible = caps.visible;
        let args = args
            .iter()
            .enumerate()
            .map(|(i, a)| {
                if i >= visible {
                    Ty::Set(SetKind::Caps, Row::var(self.ctx.new_row_var()))
                } else {
                    a.clone()
                }
            })
            .collect::<Vec<_>>();
        Ty::named(*con, args)
    }
}

/// Whether `handler` is a `provide` or a member implemented in one (`[effect.dyn-handler]`). It is
/// inferred with the `dyn handler` around it, and has no group of its own.
pub(crate) fn in_provide(program: &Program, mut handler: DefId) -> bool {
    loop {
        match program.item(handler) {
            Some(Item::Handler(h)) if h.kind == HandlerKind::Provide => return true,
            Some(Item::Handler(_)) => {}
            _ => return false,
        }
        match program.defs[handler].parent {
            Some(outer) => handler = outer,
            None => return false,
        }
    }
}
