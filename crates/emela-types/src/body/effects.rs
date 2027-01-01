//! Inference of effect sets R (spec chapter 8, 9.4).
//!
//! As with E, after expression types are inferred the HIR is walked again to compute each
//! expression's R. Constraints go into the same table as E and are solved together in
//! `body/errors.rs`.
//!
//! - The R of `use X` is `{X}`. Even inside a branch it lands in the whole function's R, since
//!   sub-expressions' R flows into the parent (spec 8.2).
//! - A call adds the callee function type's R. A capability operation's type has that effect as
//!   its R.
//! - The R of `with H1, ..., Hn { e }` is `e`'s R minus the provided effects, plus each handler's
//!   dependencies (spec 9.4). Layers expand into their handlers (spec 8.5, `crate::decl::layer`). A
//!   handler dependency met by a handler in the same `with` providing another effect is not
//!   added (spec 14.2). Effects are removed from set variables by replacing them with fresh set
//!   variables whose solutions exclude those effects; nothing is removed from set type
//!   parameters (sets with unknown contents).
//! - A lambda encloses its body's R in its function type.
//! - Calling an operation of a capability adds the capabilities its type records (`RowElem::Cap`,
//!   set variables and the set type parameters of capability parameters, `[effect.use]`). The
//!   `with` that made a capability removes it. A capability parameter's set stays in the R of
//!   its function, and a call puts the argument's set in its place by instantiation.
//! - A closure or a local fn also has in its R the capabilities in the types of the values it
//!   captures (`[effect.use]`).
//! - An item of a `with`, and opening a handler member, also adds the capabilities in the types of
//!   the arguments of the init, whatever the init does with them (captures(H), `[effect.use]`,
//!   [`BodyInfer::arg_caps`]). They are kept apart from the dependencies: they are values from
//!   outside the `with`, so no item of it provides them, they do not take part in the
//!   initialization order, and lowering passes nothing for them.
//! - The `self` of a handler ([`crate::ty::CapId::SelfOf`]) is removed at the end of the body
//!   of its operation, init or release.
//! - The capability sets of the parameters of the init are removed from the R of the init, and
//!   those of the fields from the R of the operation bodies and the release (requires(H),
//!   [`BodyInfer::end_self`]).
//! - A body's R is contained in the declared R. Without a `uses` clause the declared R is a set
//!   variable, and the body's R becomes its solution as is (spec 9.3). The bodies of `main` and
//!   test functions must have an empty R apart from Async (spec 8.3, 13.3), since the runtime
//!   provides Async.
//! - A handler's dependencies are the union of the R of init, release and the operation bodies
//!   (a set variable). An implementation that waits for the host has Async in its R
//!   (spec 8.7).

use emela_resolve::hir::{
    BinaryOp, DefId, DefModule, ExprId, ExprKind, HandlerKind, Item, Res, Stmt, WithItem,
};

use super::handlers::in_provide;
use super::{BodyInfer, Keep, RowDiff, fn_parts};
use crate::decl::layer::{self, PendingWith, Supplier, WithBind, WithInfo};
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::infer::{Origin, SetKind};
use crate::ty::{CapElem, CapId, Row, RowElem, Tag, Ty, caps_in, is_quantified};

impl BodyInfer<'_> {
    /// Computes the R of inferred definition bodies and adds constraints that they are contained
    /// in the declared R.
    pub(super) fn infer_effects(&mut self) {
        let program = self.program;
        for def in self.defs.clone() {
            self.current = Some(def);
            self.ctx.reset_scopes();
            match program.item(def) {
                Some(Item::Fn(_) | Item::TraitFn(_)) | None => {
                    let Some(parts) = fn_parts(program, def) else {
                        continue;
                    };
                    let Some(body) = parts.body else {
                        continue;
                    };
                    let declared = match self.def_ty(def).map(|ty| self.ctx.shallow_resolved(ty)) {
                        Some(Ty::Fn(f)) => f.uses,
                        _ => continue,
                    };
                    let row = self.expr_effects(body);
                    let closed = self.closed.get(&def);
                    if let Some(context) = closed {
                        // The entry provides its host effects (`[effect.host]`): Async and
                        // ProcessHost for main and tests, Async for an `@export` fn, and what an
                        // entry adapter declares.
                        let mut allowed = Row::empty();
                        for name in context.provided_hosts() {
                            if let Some(host) = program.prelude_def(&name) {
                                allowed.insert(RowElem::Tag(Tag::new(host)));
                            }
                        }
                        self.ctx.add_subset_of(
                            SetKind::Effects,
                            row.clone(),
                            allowed,
                            Origin::Closed(def),
                        );
                    }
                    // When `main` or a test function has a `uses` clause, only report that it is
                    // not empty.
                    if closed.is_none() || parts.sig.is_none_or(|sig| sig.uses.is_none()) {
                        self.ctx
                            .add_subset_of(SetKind::Effects, row, declared, Origin::Body(def));
                    }
                }
                // The arguments of a layer's items cannot have effects (`[effect.layer]`).
                Some(Item::Layer(item)) => {
                    for (member, m) in item.members.iter().enumerate() {
                        for arg in m.args.iter().flat_map(|a| &a.args) {
                            let row = self.expr_effects(arg.value);
                            let origin = Origin::LayerArg {
                                layer: def,
                                member,
                                arg: arg.value,
                            };
                            self.ctx
                                .add_subset_of(SetKind::Effects, row, Row::empty(), origin);
                        }
                    }
                }
                // A const's value cannot have effects (spec 5.6).
                Some(Item::Const(item)) => {
                    let row = self.expr_effects(item.value);
                    self.ctx
                        .add_subset_of(SetKind::Effects, row, Row::empty(), Origin::Body(def));
                }
                Some(Item::Handler(_)) => {
                    self.handler_body_effects(def);
                }
                _ => {}
            }
        }
    }

    /// The R of the bodies of the handler `def`, which its dependencies contain. Returns the R of
    /// the `release` of a `provide`, which is in the setup around it instead
    /// (`[effect.dyn-handler]`).
    fn handler_body_effects(&mut self, def: DefId) -> Row {
        let program = self.program;
        let deps = self.handler_deps(def);
        let Some(Item::Handler(item)) = program.item(def) else {
            return Row::empty();
        };
        let is_provide = item.kind == HandlerKind::Provide;
        let bodies: Vec<(usize, ExprId)> = self
            .handler_bodies
            .iter()
            .filter(|b| b.handler == def)
            .map(|b| (b.index, b.body))
            .collect();
        for (index, body) in bodies {
            // An unnamed `with` around a `provide` does not provide its effects to the operations
            // inside (`[effect.dyn-handler]`).
            let withs = std::mem::take(&mut self.with_stack);
            self.ctx.enter_scope(body);
            let row = self.expr_effects(body);
            self.ctx.exit_scope();
            self.with_stack = withs;
            let row = self.end_self(&row, def, true, Vec::new());
            // The capability parameters end with the body (`[effect.handler]`).
            let rigid = self.rigid_of(body);
            let row = self.subtract_elems(&row, &rigid);
            self.ctx.add_subset_of(
                SetKind::Effects,
                row,
                deps.clone(),
                Origin::HandlerOp {
                    handler: def,
                    index,
                },
            );
        }
        // The R of init and release bodies are dependencies too (spec 9.4). release
        // may call suspend operations (spec 8.4).
        let parts: Vec<(ExprId, bool)> = self
            .handler_parts
            .iter()
            .filter(|p| p.handler == def)
            .map(|p| (p.body, p.release))
            .collect();
        let mut released = Row::empty();
        for (body, release) in parts {
            let setup = item.is_dyn();
            if setup {
                self.ctx.enter_scope(body);
            }
            let row = self.expr_effects(body);
            if setup {
                self.ctx.exit_scope();
            }
            // The parameters of a member that is a `dyn handler` end with its setup.
            let rigid = self.rigid_of(body);
            let row = self.end_self(&row, def, release, rigid);
            if is_provide {
                released = row;
                continue;
            }
            self.ctx
                .add_subset_of(SetKind::Effects, row, deps.clone(), Origin::HandlerPart);
        }
        // The requirements of the inner handlers are the outer handler's; they are
        // provided where the outer handler is (`[effect.handler]`). The `with` that opens the
        // handler has only the host effects of a member that uses no effect by name (E4301).
        for &inner in &item.inner {
            if in_provide(program, inner) {
                let withs = std::mem::take(&mut self.with_stack);
                self.handler_body_effects(inner);
                self.with_stack = withs;
            }
            let mut row = self.handler_deps(inner);
            if matches!(program.item(inner), Some(Item::Handler(h)) if h.is_dyn()) {
                row = self.host_part(&row);
            }
            self.ctx
                .add_subset_of(SetKind::Effects, row, deps.clone(), Origin::HandlerPart);
        }
        released
    }

    /// The host effects and the host kinds of `row`.
    fn host_part(&mut self, row: &Row) -> Row {
        let mut out = Row::empty();
        for e in self.ctx.resolve_row(row).elems() {
            match e {
                RowElem::Var(v) => {
                    let d = self.ctx.new_effect_row_var();
                    self.row_diffs.push(RowDiff {
                        dst: d,
                        src: *v,
                        minus: Vec::new(),
                        own: Vec::new(),
                        keep: Keep::Hosts,
                    });
                    out.insert(RowElem::Var(d));
                }
                RowElem::Tag(t) if self.program.is_provided_by_host(t.def) => {
                    out.insert(e.clone());
                }
                _ => {}
            }
        }
        out
    }

    /// Sub-expressions' R flows into the parent (spec 9.4). Records the computed R per
    /// expression.
    fn expr_effects(&mut self, expr: ExprId) -> Row {
        let program = self.program;
        let row = match &program.exprs[expr].kind {
            // `use` of a host effect or of External is an error (E4402) and not added to R.
            ExprKind::Use {
                effect: Res::Def(effect),
                ..
            } if program.is_provided_by_host(*effect) => Row::empty(),
            // A label, which has no type arguments. Its capability is one of its underlying effect
            // (`[effect.label]`).
            ExprKind::Use {
                effect: Res::Def(effect),
                ..
            } if self.sigs.label_base(*effect).is_some() => Row::of_tag(Tag::new(*effect)),
            // The capability value type's tag (`State[Int]` for effects with type arguments,
            // spec 8.1).
            ExprKind::Use { .. } => match self.exprs.get(expr) {
                Some(Ty::Cap(tags, _)) => Row::from_elems(tags.iter().cloned().map(RowElem::Tag)),
                _ => Row::empty(),
            },
            // The body's R is enclosed in the lambda type's R; it surfaces when the lambda is
            // called (spec 9.4). The `with`s around the lambda do not provide it
            // (`[effect.with]`), so `use E` inside has no root outside.
            ExprKind::Lambda { body, .. } => {
                let outer = self.binder.replace(expr);
                let withs = std::mem::take(&mut self.with_stack);
                self.ctx.enter_scope(expr);
                let mut body_row = self.expr_effects(*body);
                self.ctx.exit_scope();
                self.with_stack = withs;
                self.binder = outer;
                body_row.extend(&self.captured_caps(expr, &body_row));
                // The unknown sets of a closure checked against a quantified function type are
                // in the R of that type; the side that calls it provides them (`[type.rules]`).
                if let Some(rigid) = self.quantified_lambdas.get(&expr).cloned() {
                    let rigid: Vec<RowElem> = rigid.into_iter().map(RowElem::Cap).collect();
                    body_row = self.subtract_elems(&body_row, &rigid);
                }
                if let Some(&(_, v)) = self.lambda_rows.get(expr) {
                    self.ctx
                        .add_subset_of(SetKind::Effects, body_row, Row::var(v), Origin::Lambda);
                }
                Row::empty()
            }
            // The body's R of a local fn is enclosed in its type's R, as for a lambda
            // (`[fn.local]`). The block's R does not include it (`sub_exprs`).
            ExprKind::Block(block) => {
                for stmt in &block.stmts {
                    if let Stmt::LocalFn(f) = stmt
                        && let Some(info) = self.local_fns.get(f.local)
                    {
                        let (body, uses) = (info.body, info.uses.clone());
                        let outer = self.binder.replace(body);
                        let withs = std::mem::take(&mut self.with_stack);
                        self.ctx.enter_scope(body);
                        let mut body_row = self.expr_effects(body);
                        self.ctx.exit_scope();
                        self.with_stack = withs;
                        self.binder = outer;
                        body_row.extend(&self.captured_caps(body, &body_row));
                        self.ctx.add_subset_of(
                            SetKind::Effects,
                            body_row,
                            uses,
                            Origin::LocalFn(f.local),
                        );
                    }
                }
                self.sub_effects(expr)
            }
            ExprKind::With { handlers, body } => self.with_effects(expr, handlers, *body),
            // The `release` runs where the `dyn handler` ends, inside the `with`s around the
            // `provide`; the operations run where they are called (`[effect.dyn-handler]`).
            ExprKind::Provide { handler } => {
                let released = self.handler_body_effects(*handler);
                let deps = self.handler_deps(*handler);
                let hosts = self.host_part(&deps);
                if let Some(outer) = program.defs[*handler].parent {
                    let outer = self.handler_deps(outer);
                    self.ctx
                        .add_subset_of(SetKind::Effects, hosts, outer, Origin::HandlerPart);
                }
                released
            }
            // `x.op` without a call, through an effect alias: a function value that resolves
            // E when it is called (`[effect.use]`). E is in the R of its type, not in
            // the R of the function that makes it.
            ExprKind::Field { base, .. }
                if self.ops.get(expr).is_some()
                    && program.alias_uses.get(*base).is_some()
                    && !self.called.contains(&expr) =>
            {
                Row::empty()
            }
            ExprKind::Call { callee, .. } => {
                self.called.insert(*callee);
                let mut row = self.sub_effects(expr);
                let uses = self.callee_uses(*callee);
                row.extend(&uses);
                row
            }
            // `x |> f(a)` is `f(x, a)`. If the right side is a call, that call expression adds
            // the callee's R.
            ExprKind::Binary {
                op: BinaryOp::Pipe,
                rhs,
                ..
            } => {
                if matches!(program.exprs[*rhs].kind, ExprKind::Call { .. }) {
                    self.piped_calls.insert(*rhs, expr);
                } else {
                    self.called.insert(*rhs);
                }
                let mut row = self.sub_effects(expr);
                if !matches!(program.exprs[*rhs].kind, ExprKind::Call { .. }) {
                    let uses = self.callee_uses(*rhs);
                    row.extend(&uses);
                }
                row
            }
            _ => self.sub_effects(expr),
        };
        self.expr_effects.insert(expr, row.clone());
        row
    }

    fn sub_effects(&mut self, expr: ExprId) -> Row {
        let mut row = Row::empty();
        for e in self.sub_exprs(expr) {
            row.append(self.expr_effects(e));
        }
        row
    }

    pub(super) fn callee_uses(&mut self, callee: ExprId) -> Row {
        let ty = self.exprs.get(callee);
        match ty.map(|ty| self.ctx.shallow_resolve(ty)).as_deref() {
            Some(Ty::Fn(f)) => f.uses.clone(),
            _ => Row::empty(),
        }
    }

    /// The R of `with H1, ..., Hn { body }` (spec 8.3, 8.5, 9.4). Layers are expanded, and for
    /// providers of the same effect the later one is kept (`crate::decl::layer::with_entries`).
    ///
    /// An item `x = E` provides nothing by name and depends on `E` (`[effect.with]`). `X by S`
    /// provides X alone and depends on what S depends on: a handler's dependencies, or the effect
    /// or label S. A capability as S has no dependencies, and is captured (`[effect.label]`).
    ///
    /// The arguments of init are evaluated outside the `with`, so their R is added as is: the
    /// items of the same `with` do not provide it. The R of the arguments of a handler a later
    /// item overrides is not added, since they are not evaluated (`[effect.with]`).
    fn with_effects(&mut self, expr: ExprId, items: &[WithItem], body: ExprId) -> Row {
        let program = self.program;
        let arg_rows: Vec<Vec<Row>> = items
            .iter()
            .map(|item| {
                layer::item_args(item)
                    .map(|arg| self.expr_effects(arg))
                    .collect()
            })
            .collect();
        let insts = self.item_insts(expr, items);
        let entries = layer::with_entries(program, self.sigs, self.ty_table, items, &insts);
        let provides: Vec<Tag> = entries
            .iter()
            .filter(|e| e.named)
            .map(|e| e.effect.clone())
            .collect();
        self.with_stack.push((expr, provides.clone()));
        self.ctx.enter_scope(expr);
        let body_row = self.expr_effects(body);
        self.ctx.exit_scope();
        self.with_stack.pop();
        layer::check_provided_once(program, self.ty_table, items, &insts, &mut self.diags);
        // requires(H) instantiated with the type arguments of the item, and with the capability
        // sets that the arguments of init give its parameters (`[type.rules]`). An item that
        // opens a handler member requires the effect or the label that declares it, or the
        // capability it is opened through (`[effect.with]`, `[dyn.with]`).
        let opened = self.with_members.get(expr).cloned().unwrap_or_default();
        let deps: Vec<Row> = entries
            .iter()
            .map(|e| match &e.supplier {
                Supplier::Handler(h) => {
                    if let Some(row) = self.builtin_handler_sets(*h, &e.ty_args, SetKind::Effects) {
                        return row;
                    }
                    let deps = self.handler_deps(*h);
                    let rows = self.item_cap_rows(expr, e);
                    let at = (*h, self.entry_span(expr, e));
                    self.instantiate_facts(deps, at, &e.ty_args, &rows, SetKind::Effects)
                }
                Supplier::Effect(t) => Row::of_tag(t.clone()),
                Supplier::Cap(_) => Row::empty(),
                Supplier::Member { item, .. } => e
                    .member_uses
                    .clone()
                    .or_else(|| {
                        opened
                            .iter()
                            .find(|(i, _)| i == item)
                            .map(|(_, f)| f.uses.clone())
                    })
                    .unwrap_or_default(),
            })
            .collect();
        self.check_several_fits(expr, &entries, &body_row, &deps);
        let provided = provides;
        // The effects it provides, and the capabilities it made (`[effect.with]`), are removed
        // at once: a set variable made outside the `with` cannot have its capabilities, even on
        // the way (`[effect.escape]`).
        let mut minus: Vec<RowElem> = provided.iter().cloned().map(RowElem::Tag).collect();
        // The X of an item whose source is reported is not reported as not provided too.
        minus.extend(insts.unserved().cloned().map(RowElem::Tag));
        // The handler members that an init opened through this `with`'s handlers end with it too
        // (`[effect.handler]`, [`crate::ty::OPENED_IN_INIT`]).
        minus.extend(
            (0..items.len() as u32)
                .chain([crate::ty::OPENED_IN_INIT])
                .map(|i| {
                    RowElem::Cap(CapElem {
                        id: CapId::Item {
                            with: expr,
                            item: i,
                        },
                        name: Default::default(),
                        tag: Tag::new(self.current.expect("a `with` is inside a definition")),
                    })
                }),
        );
        let mut row = self.subtract_elems(&body_row, &minus);
        // Handler dependencies may be met by handlers in the same `with` providing other effects
        // (spec 14.2). Those on the handler's own effects, all those of a handler of several effects,
        // are met from outside (`[effect.handler]`, `[effect.with]`). Dependencies a layer leaves
        // unmet also remain (spec 8.5).
        for (entry, deps) in entries.iter().zip(&deps) {
            let others: Vec<Tag> = provided
                .iter()
                .filter(|e| !entry.own.contains(e))
                .cloned()
                .collect();
            // The tasks of a built-in handler may use the capabilities of the items before it
            // (`[task.group]`); they are met in the same `with`. Its own and those of the items after it
            // are removed too, so that they do not leave through the R of the `with`: the set type
            // argument of the item reports them (`check_task_items`).
            if let Supplier::Handler(h) = &entry.supplier
                && self
                    .builtin_handler_sets(*h, &entry.ty_args, SetKind::Effects)
                    .is_some()
            {
                let own = entry
                    .own
                    .iter()
                    .filter(|t| entry.named && self.is_group(t.def));
                let others = others.into_iter().chain(own.cloned());
                let mut minus: Vec<RowElem> = others.map(RowElem::Tag).collect();
                minus.extend((0..items.len() as u32).map(|i| {
                    RowElem::Cap(CapElem {
                        id: CapId::Item {
                            with: expr,
                            item: i,
                        },
                        name: Default::default(),
                        tag: Tag::new(self.current.expect("a `with` is inside a definition")),
                    })
                }));
                // A capability the tasks cannot have is reported at the item.
                self.ctx.push_hint(entry.span);
                let deps = self.subtract_elems(deps, &minus);
                self.ctx.pop_hint();
                row.extend(&deps);
                continue;
            }
            row.extend(&self.without_met(deps, &others, &entry.own));
        }
        // After the effects above are compared, which may determine type arguments.
        for entry in &entries {
            let captured = match &entry.supplier {
                Supplier::Member { item, .. } => match &entry.member_arg_caps {
                    Some(caps) => caps.clone(),
                    None => {
                        let params = opened
                            .iter()
                            .find(|(i, _)| i == item)
                            .map_or(&[][..], |(_, f)| &f.params);
                        self.arg_caps(params)
                    }
                },
                Supplier::Handler(h) => {
                    let rows = self.item_cap_rows(expr, entry);
                    let params = layer::init_param_types(self.sigs, *h, &entry.ty_args, &rows);
                    self.arg_caps(&params)
                }
                Supplier::Effect(_) => Row::empty(),
                Supplier::Cap(cap) => {
                    let ty = self.exprs.get(*cap).cloned();
                    self.arg_caps(ty.as_slice())
                }
            };
            row.extend(&captured);
        }
        let initialized: Vec<bool> = (0..items.len())
            .map(|i| layer::item_evaluated(program, &entries, items, &insts, i))
            .collect();
        for (rows, &init) in arg_rows.iter().zip(&initialized) {
            if init {
                for r in rows {
                    row.extend(r);
                }
            }
        }
        self.withs.push(PendingWith {
            expr,
            body,
            entries,
            deps,
            initialized,
        });
        row
    }

    /// The unknown capability sets of the parameters of `body`, which end with it.
    fn rigid_of(&self, body: ExprId) -> Vec<RowElem> {
        let rigid = self.quantified_lambdas.get(&body).into_iter().flatten();
        rigid.cloned().map(RowElem::Cap).collect()
    }

    /// `row` without the `self` of the handler `def` ([`CapId::SelfOf`]): it ends with the body
    /// of the operation, the init or the release (`[effect.handler]`). Also without the sets
    /// `Bound(i)`: of its fields in an operation body or the release (`fields`,
    /// [`BodyInfer::field_sets`]), and of the parameters of the init in the init. They are values
    /// that the handler holds or is given, and those given are captured by the item
    /// ([`BodyInfer::arg_caps`]).
    ///
    /// The External of the module of the handler is removed too: only the init, the release and
    /// the operation bodies of the handlers of a module remove it, before requires(H) is computed
    /// (`[effect.external]`). It stays in the types of the closures and local fns written in the
    /// body, and enters this R where they are called.
    ///
    /// `minus` is removed in the same step. The set variable that a step makes is outside the scope
    /// of the body, so what a later step would remove from it is reported as leaving (E4405).
    fn end_self(&mut self, row: &Row, def: DefId, fields: bool, mut minus: Vec<RowElem>) -> Row {
        minus.push(RowElem::Cap(CapElem {
            id: CapId::SelfOf(def),
            name: Default::default(),
            tag: Tag::new(def),
        }));
        if fields {
            minus.extend(self.field_sets(def));
        } else {
            let caps = self.sigs.init_params(def).map_or(0, |p| p.caps);
            minus.extend((0..caps as u32).map(RowElem::Bound));
        }
        if let DefModule::Source(module) = self.program.defs[def].module
            && let Some(external) = self.program.external_effect(module)
        {
            minus.push(RowElem::Tag(Tag::new(external)));
        }
        self.subtract_elems(row, &minus)
    }

    /// The capabilities in the types of the values that the closure or local fn `binder`
    /// captures (`[effect.use]`): they are in its R. A captured `self` is the capability of its
    /// handler.
    fn captured_caps(&mut self, binder: ExprId, existing: &Row) -> Row {
        let mut out = Row::empty();
        let mut fn_param_caps = Row::empty();
        for local in self.captured_locals(binder) {
            if let Some(&def) = self.self_owner.get(local) {
                // In R the capability counts as the effect it serves (`[effect.handler]`,
                // `[effect.use]`). When the body already recorded the capability, its tags are
                // the operations it actually calls: capturing `self` adds no effect of its own.
                let cap = CapElem {
                    id: CapId::SelfOf(def),
                    name: "self".into(),
                    tag: self.self_cap_tag(def),
                };
                if !existing.has_cap(&cap) && !out.has_cap(&cap) {
                    out.insert(RowElem::Cap(cap));
                }
                continue;
            }
            let Some(ty) = self.locals.get(local).cloned() else {
                continue;
            };
            let ty = self.ctx.resolve(&ty);
            caps_in(&ty, false, &mut out, &mut fn_param_caps);
        }
        out.extend(&self.without_quantified(&fn_param_caps));
        out
    }

    /// captures(H) of an item of a `with`, or of a handler member that is opened (`[type.rules]`):
    /// the capabilities in the types `params` of the parameters of the init, once its arguments
    /// are checked.
    pub(super) fn arg_caps(&mut self, params: &[Ty]) -> Row {
        let mut out = Row::empty();
        let mut in_fn_params = Row::empty();
        for ty in params {
            let ty = self.ctx.resolve(ty);
            caps_in(&ty, false, &mut out, &mut in_fn_params);
        }
        out.extend(&self.without_quantified(&in_fn_params));
        out
    }

    /// `caps`, the capability sets inside the parameters of the function types in the type of a
    /// value ([`caps_in`]), without those that are not capabilities ([`is_quantified`]).
    fn without_quantified(&mut self, caps: &Row) -> Row {
        let mut out = Row::empty();
        for e in caps.elems() {
            match e {
                e if is_quantified(e) => {}
                RowElem::Var(v) => {
                    let d = self.ctx.new_effect_row_var();
                    self.row_diffs.push(RowDiff {
                        dst: d,
                        src: *v,
                        minus: Vec::new(),
                        own: Vec::new(),
                        keep: Keep::NotQuantified,
                    });
                    out.insert(RowElem::Var(d));
                }
                e => out.insert(e.clone()),
            }
        }
        out
    }

    /// The local variables referred to inside `binder` (the expression of a closure, or the body
    /// of a local fn) that are bound outside it.
    fn captured_locals(&self, binder: ExprId) -> Vec<emela_resolve::hir::LocalId> {
        let program = self.program;
        let span = program.exprs[binder].span;
        // Bound in `binder` or in a closure or local fn inside it.
        let bound_inside = |local: emela_resolve::hir::LocalId| match self.local_binder.get(local) {
            Some(Some(b)) => {
                *b == binder || {
                    let s = program.exprs[*b].span;
                    s.module == span.module && span.range.contains_range(s.range)
                }
            }
            _ => false,
        };
        let mut out = Vec::new();
        let mut stack = vec![binder];
        while let Some(e) = stack.pop() {
            if let ExprKind::Path(Res::Local(local)) = program.exprs[e].kind
                && !bound_inside(local)
                && !out.contains(&local)
            {
                out.push(local);
            }
            stack.extend(self.sub_exprs(e));
            match &program.exprs[e].kind {
                ExprKind::Lambda { body, .. } => stack.push(*body),
                ExprKind::Block(block) => {
                    for stmt in &block.stmts {
                        if let Stmt::LocalFn(f) = stmt {
                            stack.push(f.body);
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Removes tags and capabilities from `row`, as [`Self::without_met`] does tags. A tag removes
    /// only the same tag, and a capability only the same variable.
    fn subtract_elems(&mut self, row: &Row, minus: &[RowElem]) -> Row {
        let mut out = Row::empty();
        for e in self.ctx.resolve_row(row).elems() {
            let removed = match e {
                RowElem::Tag(t) => minus
                    .iter()
                    .any(|m| matches!(m, RowElem::Tag(m) if self.ctx.same_tag(m, t))),
                RowElem::Cap(c) => minus.iter().any(|m| match m {
                    RowElem::Cap(m) => m.same(c),
                    // In R, the name of an effect is the effect (`[type.rules]`).
                    RowElem::Tag(m) => {
                        matches!(c.id, CapId::Named { .. }) && self.ctx.same_tag(m, &c.tag)
                    }
                    _ => false,
                }),
                RowElem::Bound(_) => minus.contains(e),
                RowElem::Var(v) => {
                    let d = self.ctx.new_effect_row_var();
                    self.row_diffs.push(RowDiff {
                        dst: d,
                        src: *v,
                        minus: minus.to_vec(),
                        own: Vec::new(),
                        keep: Keep::All,
                    });
                    out.insert(RowElem::Var(d));
                    continue;
                }
                _ => false,
            };
            if !removed {
                out.insert(e.clone());
            }
        }
        out
    }

    /// `row`, the requirements of an item, without those that the effects `tags` of the other items
    /// meet. The requirements on `own`, the effects of the item itself, are left
    /// ([`Self::on_own_effect`]).
    ///
    /// Inference set variables are replaced with fresh ones whose solutions exclude what is met;
    /// nothing is removed from set type parameters. Effects with type arguments are removed only
    /// with matching type arguments (spec 8.1); undetermined type arguments are unified first
    /// (`InferCtx::same_tag`).
    fn without_met(&mut self, row: &Row, tags: &[Tag], own: &[Tag]) -> Row {
        let minus: Vec<RowElem> = tags.iter().cloned().map(RowElem::Tag).collect();
        let mut out = Row::empty();
        for e in self.ctx.resolve_row(row).elems() {
            match e {
                RowElem::Var(v) if !minus.is_empty() => {
                    let d = self.ctx.new_effect_row_var();
                    self.row_diffs.push(RowDiff {
                        dst: d,
                        src: *v,
                        minus: minus.clone(),
                        own: own.to_vec(),
                        keep: Keep::All,
                    });
                    out.insert(RowElem::Var(d));
                }
                e if self.removed(e, &minus, own) => {}
                e => out.insert(e.clone()),
            }
        }
        out
    }

    /// Whether the element `e` of the requirements of an item is one on the effects `own` of the item
    /// itself, which only the outer side meets (`[effect.with]`), whatever the other items provide.
    pub(super) fn on_own_effect(&mut self, e: &RowElem, own: &[Tag]) -> bool {
        let tag = match e {
            RowElem::Tag(t) => t,
            // In R, the name of an effect is the effect (`[type.rules]`).
            RowElem::Cap(c) if matches!(c.id, CapId::Named { .. }) => &c.tag,
            _ => return false,
        };
        let tag = tag.map_args(|a| self.ctx.resolve(a));
        own.iter()
            .any(|o| layer::meets(&tag, &o.map_args(|a| self.ctx.resolve(a))))
    }

    /// Decides the initialization order of handlers listed in the same `with` (spec 14.2); a
    /// dependency cycle is E4101. Checked with the solved dependencies after sets are solved.
    /// Cycles only inside a layer are reported at the layer declaration.
    pub(super) fn check_handler_cycles(&mut self) {
        let program = self.program;
        for w in std::mem::take(&mut self.withs) {
            let PendingWith {
                expr,
                body,
                entries,
                deps,
                initialized,
            } = w;
            let deps: Vec<Row> = deps.iter().map(|d| self.ctx.resolve_row(d)).collect();
            // The effects of items whose type arguments are inferred (`Holds(v: 41)`,
            // `Tasks`) are compared with the dependencies once solved, as the type checker
            // matched them (`[effect.with]`, issue #1157).
            let entries: Vec<layer::Entry> = entries
                .into_iter()
                .map(|e| layer::Entry {
                    effect: e.effect.map_args(|a| self.ctx.resolve(a)),
                    own: e
                        .own
                        .iter()
                        .map(|t| t.map_args(|a| self.ctx.resolve(a)))
                        .collect(),
                    ..e
                })
                .collect();
            let order = match layer::init_order(&entries, &deps, Some(expr)) {
                Ok(order) => order,
                Err(cycle) => {
                    if !layer::same_inner_layer(&entries, &cycle) {
                        self.diags
                            .push(layer::cycle_diagnostic(program, &entries, &cycle));
                    }
                    (0..entries.len()).collect()
                }
            };
            let body_row = self
                .expr_effects
                .get(body)
                .map(|r| self.ctx.resolve_row(r))
                .unwrap_or_default();
            // An item that opens a handler member of a label uses the label through its
            // requirement in `deps`; an overridden one is not opened and uses nothing
            // (`[effect.label]`, `[effect.with]`).
            self.unused_providers(expr, &entries, &deps, &body_row);
            let binds: Vec<WithBind> = order
                .iter()
                .map(|&i| WithBind {
                    effect: entries[i].effect.clone(),
                    supplier: self.resolve_supplier(&entries[i].supplier),
                    ty_args: entries[i]
                        .ty_args
                        .iter()
                        .map(|t| self.ctx.resolve(t))
                        .collect(),
                    args: entries[i].args,
                    named: entries[i].named,
                    origin: entries[i].origin,
                    layer_path: entries[i].layer_path.clone(),
                })
                .collect();
            self.with_handlers
                .insert(expr, WithInfo { binds, initialized });
        }
    }

    /// `supplier` with the type arguments of the effect that it names, or whose handler member it
    /// opens, resolved: those of a provider with type parameters (`Store[T]`) and of `x = Tasks`
    /// are known only once sets are solved, after the item is inferred (`[effect.handler]`).
    pub(super) fn resolve_supplier(&mut self, supplier: &Supplier) -> Supplier {
        match supplier {
            Supplier::Member {
                member,
                provider: layer::MemberProvider::Effect(tag),
                item,
            } => Supplier::Member {
                member: *member,
                provider: layer::MemberProvider::Effect(tag.map_args(|a| self.ctx.resolve(a))),
                item: *item,
            },
            Supplier::Effect(tag) => Supplier::Effect(tag.map_args(|a| self.ctx.resolve(a))),
            supplier => supplier.clone(),
        }
    }

    /// W4201 for the items `X by S` of the `with` `expr` whose X neither the body nor the
    /// requirements of another item have (`[effect.label]`). An item that a later one overrides
    /// counts by its X as the others do. Only when the body's R has no hidden set
    /// (`f()` with `f`'s R a set parameter), which may have X. An X with an error in its type
    /// arguments (`State[]`, `State[List[]]`), or the same effect with one in the body or in a
    /// requirement, may be a match and is not reported.
    fn unused_providers(
        &mut self,
        expr: ExprId,
        entries: &[layer::Entry],
        deps: &[Row],
        body: &Row,
    ) {
        let hidden =
            |e: &RowElem| matches!(e, RowElem::Var(_) | RowElem::Bound(_)) || is_quantified(e);
        if body.elems().iter().any(hidden) {
            return;
        }
        let items: Vec<(usize, Tag, Option<DefId>)> = self
            .item_insts
            .get(expr)
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(i, inst)| {
                let served = inst.served.as_ref()?;
                let item = (i, served.effect.clone(), inst.owner);
                served.source.is_some().then_some(item)
            })
            .collect();
        for (origin, x, owner) in items {
            let x = [x.map_args(|a| self.ctx.resolve(a))];
            let mut rows = deps.iter().chain([body]);
            if has_error_arg(&x[0])
                || rows.any(|r| {
                    r.effect_tags()
                        .any(|t| t.def == x[0].def && has_error_arg(t))
                })
            {
                continue;
            }
            let used = body.elems().iter().any(|e| self.on_own_effect(e, &x))
                || entries.iter().zip(deps).any(|(entry, deps)| {
                    entry.origin != origin
                        && !entry.own.iter().any(|t| layer::meets(&x[0], t))
                        && deps.elems().iter().any(|e| self.on_own_effect(e, &x))
                });
            if used {
                continue;
            }
            let ExprKind::With { handlers, .. } = &self.program.exprs[expr].kind else {
                continue;
            };
            let span = handlers[origin].span;
            let [x] = x;
            let effect = self.show_tag_in(&x, owner);
            self.diags.push(Diagnostic {
                span: Some(span),
                kind: DiagnosticKind::UnusedProvider {
                    effect,
                    is_label: self.sigs.label_base(x.def).is_some(),
                },
            });
        }
    }
}

/// Whether a type argument of `tag`, or a type inside one, is an error.
fn has_error_arg(tag: &Tag) -> bool {
    let mut found = false;
    for arg in &tag.args {
        arg.visit(&mut |t| found |= matches!(t, Ty::Error));
    }
    found
}
