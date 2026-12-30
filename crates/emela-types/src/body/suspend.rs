//! suspend, Async and Immediate (spec 8.4, 8.7, 9.5).
//!
//! Function types carry no suspend flag. That a call may suspend is expressed by the effects in
//! its R (an effect with a suspend fn, or Async); whether an operation suspends is read from its
//! declaration (`OpItem::sig.is_suspend` in the HIR).
//!
//! - When a definition with a type parameter bounded by `R: Immediate` is referenced, the
//!   instantiating set is recorded and checked for Immediate after sets are solved: each effect
//!   must have no suspend fn and not be Async, and each set type parameter must have an
//!   `Immediate` bound. Set variables not yet generalized get the `Immediate` bound when they are
//!   generalized.
//! - Invisible sets from an omitted `uses` on a function-typed parameter of an external function
//!   carry an `Immediate` bound (callbacks must be Immediate, spec 9.5), so the same mechanism
//!   checks them.
//! - Pure (`body/pure.rs`) is recorded in the same place. The invisible sets of a pure fn are
//!   checked for both.
//! - The body of an fn operation implementation must either have an Immediate R or contain no
//!   call that may suspend (E4303, spec 8.1). Whether a call may suspend is decided by the
//!   operation's declaration (`suspend fn` or not) for operation calls, always for
//!   `@external suspend fn`, and by the callee type's R (not Immediate) for functions and
//!   function values.

use emela_resolve::hir::{
    BinaryOp, DefId, ExprId, ExprKind, HandlerKind, Item, LocalKind, Res, Span, WithItem,
};
use smol_str::SmolStr;

use super::{BodyInfer, ImmediateObligation, NonSuspendingBody, WaitingPart};
use crate::decl::lower::{is_immediate_effect, is_immediate_param};
use crate::diagnostic::{Diagnostic, DiagnosticKind, ImmediateSource, PureSource, SuspendingCall};
use crate::ty::{CapElem, IMMEDIATE, PURE, Row, RowElem, Tag, Ty, TyParam, cap_param_name};

impl BodyInfer<'_> {
    /// A reference to `def` instantiated type parameters `params` with the sets `rows`. Records
    /// the instantiations of set type parameters with an `Immediate` bound, to check later.
    /// For an external function, the External of its module may be in the R of a callback
    /// (`[ext.boundary]`, `[effect.external]`): the host calls it as a host side effect that a
    /// handler of that module gave the host.
    pub(super) fn require_immediate(
        &mut self,
        def: DefId,
        params: &[TyParam],
        rows: &[Row],
        span: Span,
    ) {
        let program = self.program;
        let external = matches!(program.item(def), Some(Item::Fn(f)) if f.is_external);
        for (p, row) in params.iter().zip(rows) {
            let pure = p.bounds.iter().any(|b| b == PURE);
            if !pure && !p.bounds.iter().any(|b| b == IMMEDIATE) {
                continue;
            }
            let callee = program.defs[def].name.clone();
            // An external function's invisible sets (`R(f)`) are callback Rs. Written type
            // parameters are reported as bounds.
            let borrowed = external && self.borrowed_param(def, &p.name);
            let source = if external && p.name.contains('(') {
                ImmediateSource::ExternalCallback { callee }
            } else {
                ImmediateSource::Bound {
                    param: p.name.clone(),
                    callee,
                }
            };
            let allowed_external = match program.defs[def].module {
                emela_resolve::hir::DefModule::Source(m) if external => program.external_effect(m),
                _ => None,
            };
            if pure {
                let callback = matches!(source, ImmediateSource::ExternalCallback { .. });
                let form = match program.item(def) {
                    Some(Item::Fn(f)) if callback => f.pure_form(),
                    _ => None,
                };
                self.pures.push(super::pure::PureObligation {
                    row: row.clone(),
                    span,
                    owner: self.current,
                    in_init: self.in_init.is_some(),
                    required: match form {
                        Some(form) => PureSource::Callback {
                            callee: program.defs[def].name.clone(),
                            form,
                        },
                        None => PureSource::Bound {
                            param: p.name.clone(),
                            callee: program.defs[def].name.clone(),
                        },
                    },
                    borrowed,
                    allowed_external,
                });
                // A Pure set is Immediate (`[type.effect-bound]`), so Immediate is checked apart
                // only for a callback, whose effects that are not Immediate are reported for it.
                if form.is_none() {
                    continue;
                }
            }
            self.immediates.push(ImmediateObligation {
                pure,
                row: row.clone(),
                span,
                owner: self.current,
                in_init: self.in_init.is_some(),
                source,
                borrowed,
                allowed_external,
            });
        }
    }

    /// Whether the parameter of the external function `def` that the invisible set `set` (`R(f)`)
    /// belongs to is `@borrowed` (`[ext.boundary]`).
    fn borrowed_param(&self, def: DefId, set: &str) -> bool {
        let program = self.program;
        let Some(Item::Fn(f)) = program.item(def) else {
            return false;
        };
        let name = set
            .split_once('(')
            .map(|(_, rest)| rest.trim_end_matches(')'))
            .and_then(|rest| rest.split(',').next())
            .unwrap_or_default();
        f.sig
            .params
            .iter()
            .any(|p| p.borrowed.is_some() && program.locals[p.local].name == name)
    }

    /// Checks that the recorded sets are Immediate (E4302). Call after sets are solved.
    pub(super) fn check_immediates(&mut self) {
        let program = self.program;
        for ob in std::mem::take(&mut self.immediates) {
            let row = self.ctx.resolve_row(&ob.row);
            let params = ob.owner.map(|d| self.def_params(d)).unwrap_or_default();
            let mut effects: Vec<SmolStr> = Vec::new();
            let mut sets: Vec<SmolStr> = Vec::new();
            // The R of a callback cannot contain an effect, since the host passes no handlers
            // (`[ext.boundary]`). A capability is allowed: the callback reaches its handler
            // through it. Host effects (Async, Io) are left to the check of Immediate. The External
            // of the module of the external function is allowed; that of another module is
            // shown with its module (`Log.External`, `[effect.external]`).
            let mut callback: Vec<SmolStr> = Vec::new();
            let mut callback_defs: Vec<DefId> = Vec::new();
            // The first of them, with its type arguments, for the help.
            let mut first: Option<SmolStr> = None;
            let mut externals: Vec<SmolStr> = Vec::new();
            if let ImmediateSource::ExternalCallback { .. } = &ob.source {
                for e in row.elems() {
                    if let RowElem::Tag(effect) = e
                        && !program.is_host_effect(effect.def)
                        && Some(effect.def) != ob.allowed_external
                    {
                        let name = match program.external_module(effect.def) {
                            Some(m) => {
                                let module = program.modules[m].name.to_string();
                                if !externals.iter().any(|x| x == &module) {
                                    externals.push(module.clone().into());
                                }
                                SmolStr::from(format!("{module}.External"))
                            }
                            None => program.defs[effect.def].name.clone(),
                        };
                        first.get_or_insert_with(|| {
                            Row::of_tag(effect.clone())
                                .display_effects(&self.ty_table.cons, &params)
                                .to_string()
                                .into()
                        });
                        if !callback.contains(&name) {
                            callback.push(name);
                            callback_defs.push(effect.def);
                        }
                    }
                }
            }
            // Nor a capability, since the host may keep the callback after the with of the
            // capability has ended, unless the parameter is `@borrowed`.
            if let ImmediateSource::ExternalCallback { callee } = &ob.source
                && !ob.borrowed
            {
                let mut caps: Vec<SmolStr> = Vec::new();
                for c in row.caps() {
                    if matches!(c.id, crate::ty::CapId::Named { .. }) {
                        continue;
                    }
                    if !caps.contains(&c.name) {
                        caps.push(c.name.clone());
                    }
                }
                for e in row.elems() {
                    if let Some((name, _)) = self.bound_cap(ob.owner, ob.in_init, &params, e)
                        && !caps.contains(&name)
                    {
                        caps.push(name);
                    }
                }
                if !caps.is_empty() {
                    self.diags.push(Diagnostic {
                        span: Some(ob.span),
                        kind: DiagnosticKind::CallbackCapabilities {
                            caps,
                            callee: callee.clone(),
                        },
                    });
                }
            }
            if !callback.is_empty() {
                let ImmediateSource::ExternalCallback { callee } = &ob.source else {
                    unreachable!("only callbacks are collected");
                };
                self.diags.push(Diagnostic {
                    span: Some(ob.span),
                    kind: DiagnosticKind::CallbackEffects {
                        externals,
                        effects: callback.clone(),
                        callee: Some(callee.clone()),
                        first: first.unwrap_or_default(),
                    },
                });
            }
            for e in row.elems() {
                match e {
                    RowElem::Tag(effect) if callback_defs.contains(&effect.def) => {}
                    // A capability counts as its effect (`[effect.use]`).
                    RowElem::Tag(effect) | RowElem::Cap(CapElem { tag: effect, .. })
                        if !is_immediate_effect(program, effect.def) =>
                    {
                        let name = &program.defs[effect.def].name;
                        if !effects.contains(name) {
                            effects.push(name.clone());
                        }
                    }
                    // So does a capability of a field or a parameter.
                    e if let Some((_, tags)) = self.bound_cap(ob.owner, ob.in_init, &params, e) => {
                        for effect in tags {
                            let name = &program.defs[effect.def].name;
                            if !is_immediate_effect(program, effect.def) && !effects.contains(name)
                            {
                                effects.push(name.clone());
                            }
                        }
                    }
                    RowElem::Bound(i) => match params.get(*i as usize) {
                        Some(p) if is_immediate_param(p) => {}
                        // Reported for Pure alone, which is what the set must be.
                        Some(_) if ob.pure => {}
                        Some(p) => sets.push(p.name.clone()),
                        None => {}
                    },
                    // A set variable to be generalized; it gets the bound at generalization.
                    RowElem::Var(v) => {
                        self.immediate_vars.insert(*v);
                    }
                    _ => {}
                }
            }
            if effects.is_empty() && sets.is_empty() {
                continue;
            }
            self.diags.push(Diagnostic {
                span: Some(ob.span),
                kind: DiagnosticKind::NotImmediate {
                    effects,
                    sets,
                    required: ob.source,
                },
            });
        }
    }
}

/// The capability sets that `Bound(i)` names in a part of a handler.
#[derive(Clone, Copy)]
pub(super) enum SetsOf {
    /// Those of its fields: an operation body, the release.
    Fields(DefId),
    /// Those of the parameters of its init.
    Init(DefId),
}

impl<'a> BodyInfer<'a> {
    /// The set of a field that `elem` is in an operation body or the release of the handler
    /// `fields` ([`Self::field_sets`]).
    pub(super) fn field_set(&self, fields: Option<DefId>, elem: &RowElem) -> Option<&'a TyParam> {
        let (Some(handler), RowElem::Bound(i)) = (fields, elem) else {
            return None;
        };
        if !matches!(self.program.item(handler), Some(Item::Handler(_))) {
            return None;
        }
        let ty_table = self.ty_table;
        let visible = ty_table.decl_caps(handler)?.visible;
        let params = &ty_table.cons[ty_table.con(handler)?].params;
        params.get(*i as usize).filter(|_| *i as usize >= visible)
    }

    /// The capability that the set `elem` stands for in `owner`, if it does: the name it is
    /// written with and its effects. It is a parameter of the init of the handler `owner` in the
    /// init (`in_init`), a field of the handler elsewhere in it ([`Self::field_set`]), and a
    /// parameter of a function, whose type parameters are `params`.
    pub(super) fn bound_cap<'p>(
        &self,
        owner: Option<DefId>,
        in_init: bool,
        params: &'p [TyParam],
        elem: &RowElem,
    ) -> Option<(SmolStr, &'p [Tag])>
    where
        'a: 'p,
    {
        let RowElem::Bound(i) = elem else {
            return None;
        };
        let i = *i as usize;
        if in_init {
            let init = self.sigs.init_params(owner?)?;
            return Some((init.cap_names.get(i)?.clone(), init.cap_effects.get(i)?));
        }
        if let Some(p) = self.field_set(owner, elem) {
            let name = SmolStr::new(format!("self.{}", cap_param_name(&p.name)));
            return Some((name, p.caps.as_deref().unwrap_or_default()));
        }
        let p = params.get(i)?;
        Some((cap_param_name(&p.name).into(), p.caps.as_deref()?))
    }

    /// The effects of the capability set that `elem` is in a part of a handler: of a field in an
    /// operation body or the release, of a parameter in the init.
    pub(super) fn part_set(&self, sets: Option<SetsOf>, elem: &RowElem) -> Option<&'a [Tag]> {
        match (sets?, elem) {
            (SetsOf::Fields(handler), _) => self.field_set(Some(handler), elem)?.caps.as_deref(),
            (SetsOf::Init(handler), RowElem::Bound(i)) => {
                let params = self.sigs.init_params(handler)?;
                params.cap_effects.get(*i as usize).map(Vec::as_slice)
            }
            _ => None,
        }
    }

    /// The effects that decide whether a call with `elem` in its R may suspend: an effect, or
    /// the effect of a capability (`[effect.use]`). Those of the declared type for a capability
    /// in a field, or in a parameter of an init, of the handler `sets` names.
    pub(super) fn deciding_effects<'e>(&self, sets: Option<SetsOf>, elem: &'e RowElem) -> &'e [Tag]
    where
        'a: 'e,
    {
        match elem.effect_tag() {
            Some(tag) => std::slice::from_ref(tag),
            None => self.part_set(sets, elem).unwrap_or_default(),
        }
    }

    /// Checks that fn operation implementation bodies do not suspend (E4303, spec 8.1). For an fn
    /// operation, "the caller continues as soon as the handler returns a value", so callers are
    /// emitted assuming no suspension. Call after sets are solved.
    ///
    /// Passes if the body's R is Immediate or the body contains no call that may suspend; either
    /// alone guarantees the body does not suspend. The latter looks at each call in the body
    /// ([`Self::suspending_call`]). Calls inside a lambda's body count where the lambda is called,
    /// as a call of a function value. If neither holds, each call that may suspend is reported.
    ///
    /// The init and the release of an inner handler that implements a handler member without
    /// `suspend` are checked the same way (`[effect.decl]`).
    ///
    /// A `with` that opens a handler whose init or release may suspend is a call that may suspend
    /// too. Whether one does is known only once every handler is inferred, so the bodies are kept
    /// for it ([`crate::check::waiting_handlers`]).
    pub(super) fn check_fn_op_bodies(&mut self) {
        let program = self.program;
        self.find_waiting_parts();
        type Body = (DefId, Option<usize>, ExprId, Option<SetsOf>);
        let mut bodies: Vec<Body> = self
            .handler_bodies
            .iter()
            .filter(|b| !b.suspend)
            .map(|b| {
                (
                    b.handler,
                    Some(b.index),
                    b.body,
                    Some(self.part_sets(b.handler, true)),
                )
            })
            .collect();
        bodies.extend(
            self.handler_parts
                .iter()
                .filter(|p| {
                    matches!(
                        program.item(self.part_owner(p.handler)),
                        Some(Item::Handler(h)) if matches!(
                            h.member,
                            Some(Res::Def(m)) if matches!(
                                program.item(m),
                                Some(Item::Member(m)) if !m.sig.is_suspend
                            )
                        )
                    )
                })
                .map(|p| {
                    (
                        p.handler,
                        None,
                        p.body,
                        Some(self.part_sets(p.handler, p.release)),
                    )
                }),
        );
        for (handler, index, body, sets) in bodies {
            let owner = match index {
                Some(_) => handler,
                None => self.part_owner(handler),
            };
            let Some(Item::Handler(h)) = program.item(owner) else {
                continue;
            };
            // If the body's R is Immediate, the body does not suspend even if it contains calls
            // that may (inside a `with` of a handler that does not wait), so pass without
            // looking at the calls.
            if self.immediate_body(body, sets) {
                continue;
            }
            let report = |call: SuspendingCall| match index {
                Some(index) => DiagnosticKind::SuspendingFnOp {
                    op: h.ops[index].name.name.clone(),
                    call,
                },
                None => {
                    let member = match h.member {
                        Some(Res::Def(m)) => m,
                        _ => unreachable!("an inner handler of a handler member"),
                    };
                    DiagnosticKind::SuspendingMemberPart {
                        is_dyn: h.is_dyn(),
                        member: program.defs[member].name.clone(),
                        effect: program.defs[member]
                            .parent
                            .map(|e| program.defs[e].name.clone())
                            .unwrap_or_default(),
                        call,
                    }
                }
            };
            let (calls, withs) = self.suspending_calls(body, sets);
            for (span, call) in calls {
                self.diags.push(Diagnostic {
                    span: Some(span),
                    kind: report(call),
                });
            }
            if !withs.is_empty() {
                // The call is filled in per item.
                let kind = report(SuspendingCall::Handler {
                    handler: SmolStr::default(),
                    release: false,
                });
                self.non_suspending_bodies
                    .push(NonSuspendingBody { withs, kind });
            }
        }
    }

    /// The handler that opening runs the init or the release of `handler` for: the `dyn handler`
    /// around a `provide` (`[effect.dyn-handler]`).
    fn part_owner(&self, handler: DefId) -> DefId {
        match self.program.item(handler) {
            Some(Item::Handler(h)) if h.kind == HandlerKind::Provide => {
                self.program.defs[handler].parent.unwrap_or(handler)
            }
            _ => handler,
        }
    }

    /// What the sets `Bound(i)` are in a body of `handler`: those of the parameters of the
    /// `dyn handler` around it ([`Program::sets_owner`]), if there is one.
    pub(super) fn part_sets(&self, handler: DefId, fields: bool) -> SetsOf {
        match self.program.sets_owner(handler) {
            Some(owner) => SetsOf::Init(owner),
            None if fields => SetsOf::Fields(handler),
            None => SetsOf::Init(handler),
        }
    }

    /// Records which inits and releases of the group's handlers may suspend.
    fn find_waiting_parts(&mut self) {
        let parts: Vec<_> = self
            .handler_parts
            .iter()
            .map(|p| (p.handler, p.body, p.release))
            .collect();
        for (handler, body, release) in parts {
            let sets = Some(self.part_sets(handler, release));
            if self.immediate_body(body, sets) {
                continue;
            }
            let (calls, withs) = self.suspending_calls(body, sets);
            self.waiting_parts.push(WaitingPart {
                handler: self.part_owner(handler),
                release,
                waits: !calls.is_empty(),
                withs,
            });
        }
    }

    /// Whether the R of `body` is Immediate.
    fn immediate_body(&mut self, body: ExprId, sets: Option<SetsOf>) -> bool {
        let row = self
            .expr_effects
            .get(body)
            .cloned()
            .map(|r| self.ctx.resolve_row(&r));
        row.is_some_and(|r| {
            r.elems().iter().all(|e| {
                self.deciding_effects(sets, e)
                    .iter()
                    .all(|effect| is_immediate_effect(self.program, effect.def))
            })
        })
    }

    /// The calls in `body` that may suspend, in source order, and the `with` expressions in it.
    fn suspending_calls(
        &mut self,
        body: ExprId,
        sets: Option<SetsOf>,
    ) -> (Vec<(Span, SuspendingCall)>, Vec<ExprId>) {
        let program = self.program;
        let mut calls = Vec::new();
        let mut withs = Vec::new();
        let mut stack = vec![body];
        while let Some(expr) = stack.pop() {
            let callee = match &program.exprs[expr].kind {
                ExprKind::Call { callee, .. } => Some(*callee),
                // `x |> f` is `f(x)`. If the right side is a call, count that call expression.
                ExprKind::Binary {
                    op: BinaryOp::Pipe,
                    rhs,
                    ..
                } if !matches!(program.exprs[*rhs].kind, ExprKind::Call { .. }) => Some(*rhs),
                _ => None,
            };
            if let Some(call) = callee.and_then(|c| self.suspending_call(c, sets)) {
                calls.push((program.exprs[expr].span, call));
            }
            // Opening a suspend handler member as an item of `with` may suspend, there and
            // where the `with` ends (`[effect.decl]`).
            if let ExprKind::With { handlers, .. } = &program.exprs[expr].kind {
                withs.push(expr);
                for (i, item) in handlers.iter().enumerate() {
                    if let Some(call) = self.suspending_member_item(expr, handlers, i) {
                        calls.push((item.span, call));
                    }
                }
            }
            // Push in reverse so reports come in source order.
            stack.extend(self.sub_exprs(expr).into_iter().rev());
        }
        (calls, withs)
    }

    /// Why a call of `callee` may suspend, if it may (spec 8.1).
    ///
    /// - A capability operation call may suspend if the operation is declared `suspend fn`.
    /// - A call of an `@external suspend fn` may suspend.
    /// - A call of a function or function value may suspend if the callee type's R is not
    ///   Immediate. Not suspending is never inferred from the function's body, since signatures
    ///   carry no suspension marker.
    ///
    /// `sets` tells which part of a handler has the call.
    fn suspending_call(&mut self, callee: ExprId, sets: Option<SetsOf>) -> Option<SuspendingCall> {
        let program = self.program;
        if let Some(&member) = self.member_opens.get(callee) {
            return self.suspending_member(member);
        }
        if let Some(&op) = self.ops.get(callee) {
            let Some(Item::Op(o)) = program.item(op) else {
                return None;
            };
            if !o.sig.is_suspend {
                return None;
            }
            let data = &program.defs[op];
            let effect = data
                .parent
                .map(|e| program.defs[e].name.clone())
                .unwrap_or_default();
            return Some(SuspendingCall::Op {
                effect,
                op: data.name.clone(),
            });
        }
        // The local fn that a `for` is lowered to. `for` is no name that a program can give one.
        if let ExprKind::Path(Res::Local(l)) = program.exprs[callee].kind
            && program.locals[l].kind == LocalKind::Loop
            && program.locals[l].name == "for"
        {
            return Some(SuspendingCall::For);
        }
        let named = self.callee_def(callee);
        if let Some(def) = named
            && let Some(Item::Fn(f)) = program.item(def)
            && f.is_external
            && f.sig.is_suspend
        {
            return Some(SuspendingCall::External {
                callee: program.defs[def].name.clone(),
            });
        }
        let ty = self.exprs.get(callee).cloned().unwrap_or(Ty::Error);
        let Ty::Fn(f) = self.ctx.shallow_resolved(ty) else {
            return None;
        };
        let row = self.ctx.resolve_row(&f.uses);
        let mut effects: Vec<SmolStr> = Vec::new();
        let deciding = row
            .elems()
            .iter()
            .flat_map(|e| self.deciding_effects(sets, e));
        for effect in deciding {
            let name = &program.defs[effect.def].name;
            if !is_immediate_effect(program, effect.def) && !effects.contains(name) {
                effects.push(name.clone());
            }
        }
        if effects.is_empty() {
            return None;
        }
        let callee = match program.exprs[callee].kind {
            ExprKind::Path(Res::Local(l)) => Some(program.locals[l].name.clone()),
            _ => self
                .callee_def(callee)
                .map(|def| program.defs[def].name.clone()),
        };
        Some(SuspendingCall::Fn { callee, effects })
    }
}

impl BodyInfer<'_> {
    /// Why opening `member` may suspend: it is a `suspend handler` (`[effect.decl]`).
    fn suspending_member(&self, member: DefId) -> Option<SuspendingCall> {
        let program = self.program;
        let Some(Item::Member(m)) = program.item(member) else {
            return None;
        };
        m.sig.is_suspend.then(|| SuspendingCall::Member {
            effect: program.defs[member]
                .parent
                .map(|e| program.defs[e].name.clone())
                .unwrap_or_default(),
            member: program.defs[member].name.clone(),
        })
    }

    /// Why the `i`-th item of the `with` `expr` may suspend: it opens a `suspend handler` member,
    /// and no later item overrides it (`[effect.with]`).
    fn suspending_member_item(
        &self,
        expr: ExprId,
        items: &[WithItem],
        i: usize,
    ) -> Option<SuspendingCall> {
        let insts = self.item_insts(expr, items);
        let entries =
            crate::decl::layer::with_entries(self.program, self.sigs, self.ty_table, items, &insts);
        if !crate::decl::layer::item_evaluated(self.program, &entries, items, &insts, i) {
            return None;
        }
        if let Some(member) = self.member_item(&items[i]) {
            return self.suspending_member(member);
        }
        // A layer item may open a `suspend handler` member (`[effect.decl]`, `[effect.layer]`).
        entries.iter().find_map(|e| {
            if e.origin != i {
                return None;
            }
            match e.supplier {
                crate::decl::layer::Supplier::Member { member, .. } => {
                    self.suspending_member(member)
                }
                _ => None,
            }
        })
    }
}
