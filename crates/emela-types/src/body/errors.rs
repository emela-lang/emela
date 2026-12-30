//! Inference of error sets E (spec chapter 7, 9.4).
//!
//! After expression types are inferred, the HIR is walked again to compute each expression's E.
//! A call's E is the callee function type's E, so this is easier once types are settled.
//!
//! E is determined by the inclusion constraints collected during unification (when a function
//! value is placed where a function type is expected) and the ones added here (a definition
//! body's E ⊆ the declared E, a lambda body's E ⊆ the lambda type's E). Lower bounds are
//! collected per set variable, the least solution is computed, and then every constraint is
//! checked.
//!
//! - If `sup` of a constraint `sub ⊆ sup` has a set variable, the elements of `sub` not in `sup`
//!   become lower bounds of a set variable in `sup`, minus the tags of `sup` (passing a function
//!   to a parameter of type `fails Timeout | E` puts everything but Timeout into `E`, spec 7.4).
//!   Of more than one (`{ M, R }`) it is the first, unless another constraint already puts the
//!   element into one of them, or the first cannot take it: it has to be `Immediate` or `Pure`,
//!   or is contained in a fixed set without the element. The declared E and R of a local fn are
//!   the exception: the set variables in them are the sets of its parameters, which get only what
//!   the calls pass, so the constraint is only checked (`BodyInfer::is_declared_local_set`).
//! - `escape` removes from the inner expression's E the tags whose values the arms fully catch.
//!   Set variables are replaced with fresh set variables whose solutions exclude those tags.
//!   Nothing is removed from set type parameters (sets with unknown contents) (spec 7.3).
//! - In the type of a definition being generalized, a set variable in a negative position (the E
//!   of a function-typed parameter) with neither lower nor upper bounds is generalized into a set
//!   type parameter instead of becoming empty. Other set variables take the least solution.
//!   A negative-position set variable that does have a lower bound (`|g| { if c { g } else
//!   { f } }`) is not generalized, so the type is not the most general one (an approximation).
//!
//! Constraints on effect sets R (`body/effects.rs`) go into the same table and are solved here
//! together. E and R get separate set variables, so they never mix.

use std::borrow::Cow;

use crate::sparse::SparseMap;
use crate::ty::{CapElem, CapId, Row, RowElem, RowVar, Tag, Ty, TyParam, is_quantified};
use emela_resolve::hir::{
    Arm, BinaryOp, Block, DefId, DefKind, DefModule, ExprId, ExprKind, Item, LocalId, PatId,
    PatKind, Program, Res, Span, Stmt, StrPart, WithItem,
};
use rustc_hash::{FxHashMap, FxHashSet};
use smol_str::SmolStr;

use super::{BodyInfer, FnParts, Keep, RowDiff, fn_parts};
use crate::diagnostic::LeakFrom;
use crate::diagnostic::{BoundItem, EffectContext, IoSource, LayerArg};
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::exhaustiveness::coverage::Shapes;
use crate::infer::{Origin, SetKind, Subset};

/// One lower bound of a set variable: the elements of `elem` minus the elements in `minus`.
struct Lower {
    elem: RowElem,
    /// Tags and capabilities.
    minus: Vec<RowElem>,
    /// Effects that `minus` does not remove ([`RowDiff`]).
    own: Vec<Tag>,
    /// The elements of a solution that it stands for ([`RowDiff`]).
    keep: Keep,
    /// Where the constraint comes from, for a capability that leaves (`[effect.escape]`).
    span: Option<Span>,
}

/// An element of the E or R of a body that has sets inside its type arguments, compared with a
/// declared set ([`Origin::InnerSets`]).
pub(super) struct InnerSets {
    kind: SetKind,
    elem: RowElem,
    body: ExprId,
    /// The definition whose type parameters the sets name.
    def: Option<DefId>,
}

/// Which effect of a declared set to compare one with that can be several of them, as they differ
/// only in the sets inside their type arguments ([`BodyInfer::compare_inner_sets`]).
#[derive(Clone, Copy)]
pub(super) enum Choice {
    /// None in this round.
    Wait,
    /// The one that fits the solution best ([`BodyInfer::closest`]).
    Closest,
    /// The first one, whatever the solution is.
    First,
}

/// An `escape`, kept for the W3201 check after the error sets are solved.
pub(super) struct Escape {
    /// The inner expression.
    pub(super) inner: ExprId,
    /// The arms above the first arm `_` that catch an error: pattern and tag.
    pub(super) caught: Vec<(PatId, DefId)>,
    /// The pattern of the first arm `_` without a guard.
    pub(super) wildcard: Option<PatId>,
}

impl BodyInfer<'_> {
    /// Computes the E of inferred definition bodies and adds constraints that they are contained
    /// in the declared E.
    pub(super) fn infer_errors(&mut self) {
        let program = self.program;
        for def in self.defs.clone() {
            self.current = Some(def);
            let (body, declared) = match program.item(def) {
                Some(Item::Fn(_) | Item::TraitFn(_)) | None => {
                    let Some(body) = fn_parts(program, def).and_then(|p| p.body) else {
                        continue;
                    };
                    let declared = match self.def_ty(def).map(|ty| self.ctx.shallow_resolved(ty)) {
                        Some(Ty::Fn(f)) => f.fails,
                        _ => continue,
                    };
                    (body, declared)
                }
                // A const's value cannot fail (spec 5.6).
                Some(Item::Const(item)) => (item.value, Row::empty()),
                // A handler operation body's E must not exceed the operation's declared E
                // (spec 8.1).
                Some(Item::Handler(_)) => {
                    self.handler_body_errors(def);
                    continue;
                }
                // The arguments of a layer's items cannot fail (`[effect.layer]`).
                Some(Item::Layer(item)) => {
                    for (member, m) in item.members.iter().enumerate() {
                        for arg in m.args.iter().flat_map(|a| &a.args) {
                            let row = self.expr_row(arg.value);
                            let origin = Origin::LayerArg {
                                layer: def,
                                member,
                                arg: arg.value,
                            };
                            self.ctx.add_subset(row, Row::empty(), origin);
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            let row = self.expr_row(body);
            self.ctx.add_subset(row, declared, Origin::Body(def));
        }
    }

    /// The E of the bodies of a `provide`, or of a member implemented in one.
    fn provide_errors(&mut self, def: DefId) {
        self.handler_body_errors(def);
        if let Some(Item::Handler(item)) = self.program.item(def) {
            for &inner in &item.inner {
                self.provide_errors(inner);
            }
        }
    }

    /// The E of the bodies of the handler `def`.
    fn handler_body_errors(&mut self, def: DefId) {
        let bodies: Vec<(usize, ExprId, Row)> = self
            .handler_bodies
            .iter()
            .filter(|b| b.handler == def)
            .map(|b| (b.index, b.body, b.fails.clone()))
            .collect();
        for (index, body, fails) in bodies {
            let row = self.expr_row(body);
            self.ctx.add_subset(
                row,
                fails,
                Origin::HandlerOp {
                    handler: def,
                    index,
                },
            );
        }
        // init's E goes into the E of `with` (spec 9.4); release's E is empty
        // (spec 8.4).
        let parts: Vec<(ExprId, bool)> = self
            .handler_parts
            .iter()
            .filter(|p| p.handler == def)
            .map(|p| (p.body, p.release))
            .collect();
        for (body, release) in parts {
            let row = self.expr_row(body);
            if release {
                self.ctx.add_subset(row, Row::empty(), Origin::Release(def));
            } else {
                // The init of an inner handler fails as its handler member declares
                // (`[effect.decl]`).
                if let Some(f) = self.inner_init_fails(def) {
                    self.ctx.add_subset(row.clone(), f, Origin::MemberInit(def));
                }
                let fails = self.handler_init_fails(def);
                self.ctx.add_subset(row, fails, Origin::HandlerPart);
            }
        }
    }

    /// The declared type, or the monomorphic type within the group.
    pub(super) fn def_ty(&self, def: DefId) -> Option<Ty> {
        match self.sigs.get(def) {
            Some(sig) => Some(sig.scheme.ty.clone()),
            None => self.pending_ty(def).map(|(ty, _)| ty),
        }
    }

    /// The definition's type parameters (the names of `Bound(i)`).
    pub(super) fn def_params(&self, def: DefId) -> Vec<TyParam> {
        // The type parameters of a handler, with their bounds (`[effect.handler]`); those of its
        // outer handler for an inner handler.
        if self.program.defs[def].kind == emela_resolve::hir::DefKind::Handler {
            return match self.ty_table.con(def) {
                Some(id) => self.ty_table.cons[id].params.clone(),
                None => Vec::new(),
            };
        }
        match self.sigs.get(def) {
            Some(sig) => sig.scheme.params.clone(),
            None => self
                .pending_ty(def)
                .map(|(_, params)| params)
                .unwrap_or_default(),
        }
    }

    /// Sub-expressions' E flows into the parent (spec 9.4). Records the computed E per
    /// expression.
    fn expr_row(&mut self, expr: ExprId) -> Row {
        let program = self.program;
        let e = &program.exprs[expr];
        let row = match &e.kind {
            ExprKind::Missing
            | ExprKind::Lit(_)
            | ExprKind::Path(_)
            | ExprKind::Unit
            | ExprKind::Use { .. } => Row::empty(),
            ExprKind::Interpolated(parts) => {
                let mut row = Row::empty();
                for part in parts {
                    if let StrPart::Interp(e) = part {
                        row.append(self.expr_row(*e));
                    }
                }
                row
            }
            ExprKind::Field { base, .. } => self.expr_row(*base),
            ExprKind::Call { callee, args } => {
                let mut row = self.expr_row(*callee);
                for arg in args {
                    row.append(self.expr_row(arg.value));
                }
                row.append(self.callee_fails(*callee, e.span));
                row
            }
            ExprKind::Unary { operand, .. } => self.expr_row(*operand),
            ExprKind::Binary {
                op: emela_resolve::hir::BinaryOp::Pipe,
                lhs,
                rhs,
            } => {
                // `x |> f(a)` is `f(x, a)`. The right side's call expression records E without
                // the left side's.
                let mut row = self.expr_row(*lhs);
                let rhs_row = match &program.exprs[*rhs].kind {
                    ExprKind::Call { callee, args } => {
                        let mut r = self.expr_row(*callee);
                        for arg in args {
                            r.append(self.expr_row(arg.value));
                        }
                        r.append(self.callee_fails(*callee, e.span));
                        self.expr_rows.insert(*rhs, r.clone());
                        r
                    }
                    _ => {
                        let mut r = self.expr_row(*rhs);
                        r.append(self.callee_fails(*rhs, e.span));
                        r
                    }
                };
                row.extend(&rhs_row);
                row
            }
            ExprKind::Binary { lhs, rhs, .. } => self.expr_row(*lhs).union(&self.expr_row(*rhs)),
            ExprKind::Tuple(elems) => self.rows_of(elems),
            ExprKind::List { elems, rest } => {
                let mut row = self.rows_of(elems);
                if let Some(rest) = rest {
                    row.append(self.expr_row(*rest));
                }
                row
            }
            ExprKind::Block(block) => self.block_row(block),
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let mut row = self.expr_row(*cond);
                row.append(self.expr_row(*then_branch));
                if let Some(e) = else_branch {
                    row.append(self.expr_row(*e));
                }
                row
            }
            ExprKind::Match { scrutinee, arms } => {
                let mut row = self.expr_row(*scrutinee);
                for arm in arms {
                    if let Some(guard) = arm.guard {
                        row.append(self.expr_row(guard));
                    }
                    row.append(self.expr_row(arm.body));
                }
                row
            }
            ExprKind::Escape { expr: inner, arms } => {
                let inner_row = self.expr_row(*inner);
                // The first arm `_` without a guard handles every error that reaches it, so the
                // arms below it never run (`[error.escape]`).
                let wildcard = arms.iter().position(|arm| {
                    arm.guard.is_none() && matches!(program.pats[arm.pat].kind, PatKind::Wild)
                });
                let reachable = &arms[..wildcard.unwrap_or(arms.len())];
                let caught: Vec<(PatId, DefId)> = reachable
                    .iter()
                    .filter_map(|arm| match &program.pats[arm.pat].kind {
                        PatKind::Ctor {
                            res: Res::Def(def), ..
                        } if program.defs[*def].kind == DefKind::Error => Some((arm.pat, *def)),
                        _ => None,
                    })
                    .collect();
                // Only errors whose values the arms fully catch are removed from E (spec 7.3).
                // Errors caught only partially (`NotFound(id: 1)`, guarded arms) stay in E, and
                // unmatched values propagate.
                let tags = self.escaped_tags(reachable, &caught);
                // The fields of an error caught by its constructor record the capabilities its
                // tag records (`[type.rules]`): the tag in E is compared with that of the pattern,
                // whose sets take those of the tag.
                for &(pat, def) in &caught {
                    if let Some(Ty::Named(_, args)) = self.pats.get(pat).cloned()
                        && !args.is_empty()
                    {
                        let rest = Row::var(self.ctx.new_row_var());
                        let mut sup = Row::of_tag(Tag::with_args(def, args));
                        sup.extend(&rest);
                        self.ctx.add_subset(inner_row.clone(), sup, Origin::Lambda);
                    }
                }
                // If some arm is a variable or a guarded `_` (E3203), treat everything as caught
                // so errors do not cascade.
                let broken = arms.iter().any(|arm| match &program.pats[arm.pat].kind {
                    PatKind::Ctor { .. } | PatKind::Missing => false,
                    PatKind::Wild => arm.guard.is_some(),
                    _ => true,
                });
                // An arm `_` removes every tag and every set variable, opaque or not: the E of
                // the escape is the E of its arms alone (`[type.rules]`).
                let inner_row = if broken || wildcard.is_some() {
                    Row::empty()
                } else {
                    inner_row
                };
                let mut row = self.without_tags(&inner_row, &tags);
                for arm in arms {
                    if let Some(guard) = arm.guard {
                        row.append(self.expr_row(guard));
                    }
                    row.append(self.expr_row(arm.body));
                }
                let wildcard = wildcard.map(|i| arms[i].pat);
                self.escapes.push(Escape {
                    inner: *inner,
                    caught,
                    wildcard,
                });
                row
            }
            // `e!` fails as `e` does, and with the absence it diverts (`[type.rules]`).
            ExprKind::Divert(inner) => {
                let mut row = self.expr_row(*inner);
                row.append(self.divert_row(*inner));
                row
            }
            // `e?` and `e?T?` stand for an escape around `e` that catches one error
            // (`[error.escape]`). `e?` removes `Option.Missing`.
            ExprKind::Rejoin { expr: inner, error } => {
                let inner_row = self.expr_row(*inner);
                let tags = match error {
                    Some((Res::Def(t), span)) => {
                        self.named_rejoins.push((*inner, *span, *t));
                        vec![*t]
                    }
                    // A name that is not an error (E2106): treat everything as caught so that
                    // errors do not cascade.
                    Some(_) => return self.record_row(expr, Row::empty()),
                    None => self.program.option_missing().into_iter().collect(),
                };
                self.without_tags(&inner_row, &tags)
            }
            ExprKind::Fail(inner) => {
                let mut row = self.expr_row(*inner);
                let ty = self.exprs.get(*inner).cloned().unwrap_or(Ty::Error);
                let ty = self.ctx.resolve(&ty);
                if self.is_error_ty(&ty) {
                    row.insert(RowElem::Of(ty));
                } else {
                    self.diags.push(Diagnostic {
                        span: Some(program.exprs[*inner].span),
                        kind: DiagnosticKind::NotAnError { found: ty },
                    });
                }
                row
            }
            ExprKind::Assert(e) => self.expr_row(*e),
            ExprKind::Update { ctor, fields, base } => {
                let mut row = self.expr_row(*ctor);
                for field in fields {
                    row.append(self.expr_row(field.value));
                }
                row.append(self.expr_row(*base));
                row
            }
            // `provide` has an empty E in the setup (`[effect.dyn-handler]`).
            ExprKind::Provide { handler } => {
                self.provide_errors(*handler);
                Row::empty()
            }
            // The E of `with` is the body's E plus the init E of the listed handlers and the E of
            // the arguments of their inits (spec 9.4). The arguments of a handler a later item
            // overrides are not evaluated (`[effect.with]`).
            ExprKind::With { handlers, body } => {
                let insts = self.item_insts(expr, handlers);
                let entries = crate::decl::layer::with_entries(
                    program,
                    self.sigs,
                    self.ty_table,
                    handlers,
                    &insts,
                );
                let mut row = Row::empty();
                let evaluated: Vec<bool> = (0..handlers.len())
                    .map(|i| {
                        crate::decl::layer::item_evaluated(program, &entries, handlers, &insts, i)
                    })
                    .collect();
                for (i, item) in handlers.iter().enumerate() {
                    let initialized = evaluated[i];
                    for arg in crate::decl::layer::item_args(item) {
                        let arg_row = self.expr_row(arg);
                        if initialized {
                            row.extend(&arg_row);
                        }
                    }
                }
                row.append(self.expr_row(*body));
                for entry in entries {
                    if let Some(h) = entry.handler() {
                        // The tasks of a built-in handler fail the `with` (`[task.group]`).
                        if let Some(fails) =
                            self.builtin_handler_sets(h, &entry.ty_args, crate::ty::SetKind::Errors)
                        {
                            row.extend(&fails);
                            continue;
                        }
                        // An error of init can record a capability init receives: it is the
                        // argument's capability at the item, as in requires(H).
                        let fails = self.handler_init_fails(h);
                        let rows = self.item_cap_rows(expr, &entry);
                        let at = (h, self.entry_span(expr, &entry));
                        let fails = self.instantiate_facts(
                            fails,
                            at,
                            &entry.ty_args,
                            &rows,
                            crate::ty::SetKind::Errors,
                        );
                        row.extend(&fails);
                    }
                    if let Some(fails) = &entry.member_fails {
                        row.extend(fails);
                    }
                }
                // Opening a handler member fails as its init may (`[type.rules]`), unless a later
                // item overrides the item and it is not opened (`[effect.with]`).
                for (i, f) in self.with_members.get(expr).cloned().unwrap_or_default() {
                    if evaluated[i] {
                        row.extend(&f.fails);
                    }
                }
                row
            }
            // The body's E is enclosed in the lambda type's E; it surfaces when the lambda is
            // called (spec 9.4).
            ExprKind::Lambda { body, .. } => {
                let body_row = self.expr_row(*body);
                if let Some(&(v, _)) = self.lambda_rows.get(expr) {
                    self.ctx.add_subset(body_row, Row::var(v), Origin::Lambda);
                }
                Row::empty()
            }
        };
        self.record_row(expr, row)
    }

    /// Records the E of `expr` ([`Self::expr_row`]).
    fn record_row(&mut self, expr: ExprId, row: Row) -> Row {
        self.expr_rows.insert(expr, row.clone());
        row
    }

    /// `row` without the tags `tags`, as an `escape` that fully catches them leaves it
    /// (`[error.escape]`). A set variable is replaced with one whose solution excludes them.
    /// Nothing is removed from set type parameters or error type parameters (spec 7.3).
    pub(super) fn without_tags(&mut self, row: &Row, tags: &[DefId]) -> Row {
        let mut out = Row::empty();
        for e in self.ctx.resolve_row(row).elems() {
            match e {
                RowElem::Tag(t) if tags.contains(&t.def) => {}
                RowElem::Var(v) if !tags.is_empty() => {
                    let d = self.ctx.new_row_var_in_scope_of(*v);
                    let minus = tags.iter().map(|&t| RowElem::Tag(Tag::new(t))).collect();
                    self.row_diffs.push(RowDiff {
                        dst: d,
                        src: *v,
                        minus,
                        own: Vec::new(),
                        keep: Keep::All,
                    });
                    out.insert(RowElem::Var(d));
                }
                e => out.insert(e.clone()),
            }
        }
        out
    }

    fn rows_of(&mut self, exprs: &[ExprId]) -> Row {
        let mut row = Row::empty();
        for &e in exprs {
            row.append(self.expr_row(e));
        }
        row
    }

    fn block_row(&mut self, block: &Block) -> Row {
        let mut row = Row::empty();
        for stmt in &block.stmts {
            match stmt {
                Stmt::Let { value, .. } => row.append(self.expr_row(*value)),
                Stmt::LocalFn(f) => self.local_fn_errors(f.local),
                Stmt::Expr(e) => row.append(self.expr_row(*e)),
            }
        }
        if let Some(tail) = block.tail {
            row.append(self.expr_row(tail));
        }
        row
    }

    /// The E of the body of a local fn is enclosed in its type's E; it surfaces where the local
    /// fn is called, and the declaration has none (`[fn.local]`).
    fn local_fn_errors(&mut self, local: LocalId) {
        let Some(info) = self.local_fns.get(local) else {
            return;
        };
        let (body, fails) = (info.body, info.fails.clone());
        let row = self.expr_row(body);
        self.ctx.add_subset(row, fails, Origin::LocalFn(local));
    }

    /// Errors of the body of a local fn not contained in its declared E (E3201), reported as
    /// for a top-level fn.
    fn report_local_fn_errors(&mut self, local: LocalId, missing: &[RowElem]) {
        let Some(info) = self.local_fns.get(local) else {
            return;
        };
        if !info.fails_declared {
            return;
        }
        let (body, written) = (info.body, info.fails_written);
        self.push_unhandled(body, written, None, missing);
    }

    /// Effects of the body of a local fn not contained in its `uses` clause (E4301).
    fn report_local_fn_effects(&mut self, local: LocalId, missing: &[RowElem]) {
        let Some(info) = self.local_fns.get(local) else {
            return;
        };
        if !info.uses_written {
            return;
        }
        let body = info.body;
        let params = self
            .local_owner
            .get(local)
            .map(|&def| self.def_params(def))
            .unwrap_or_default();
        self.push_unhandled_effects(body, &params, missing, EffectContext::Declared);
    }

    /// The callee function type's E. If a single-error type parameter is instantiated with a
    /// non-error type, pushes E3202 at `span` (the call expression).
    fn callee_fails(&mut self, callee: ExprId, span: Span) -> Row {
        let ty = self.exprs.get(callee);
        let fails = match ty.map(|ty| self.ctx.shallow_resolve(ty)).as_deref() {
            Some(Ty::Fn(f)) => f.fails.clone(),
            _ => return Row::empty(),
        };
        let mut row = Row::empty();
        for e in fails.elems() {
            if let RowElem::Of(ty) = e {
                let ty = self.ctx.resolve(ty);
                if !self.is_error_ty(&ty) {
                    self.diags.push(Diagnostic {
                        span: Some(span),
                        kind: DiagnosticKind::NotAnError { found: ty },
                    });
                    continue;
                }
            }
            row.insert(e.clone());
        }
        row
    }

    /// Whether the type can be used as an error type: a named error type, a type parameter, or a
    /// type variable not yet determined. `Never` and `Ty::Error` are accepted (adding nothing to
    /// E) so errors do not cascade.
    fn is_error_ty(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Named(con, _) => self.ctx.error_tag(*con).is_some(),
            Ty::Bound(_) | Ty::Var(_) | Ty::Never | Ty::Error => true,
            _ => false,
        }
    }

    /// Tags are matched including type arguments; if those are not determined yet, unification is
    /// tried (spec 8.1, `InferCtx::same_tag`). A capability is contained only in a set that has
    /// the same capability: it is not widened to its effect (`[effect.use]`). The name of an
    /// effect inside its provider ([`CapId::Named`]) is contained in a set that has the name of
    /// the effect: it is the same name, seen from inside the provider. Whether it leaves its
    /// provider is checked separately (`[effect.escape]`).
    fn contains_elem(&mut self, kind: SetKind, row: &Row, e: &RowElem) -> bool {
        match e {
            // In a capability set the name of an effect is the effect, whatever its type
            // arguments (`[type.rules]`).
            RowElem::Tag(t) if kind == SetKind::Caps => row.elems().iter().any(|r| match r {
                RowElem::Tag(r) => r.def == t.def,
                RowElem::Cap(c) => matches!(c.id, CapId::Named { .. }) && c.tag.def == t.def,
                _ => false,
            }),
            RowElem::Cap(c) if kind == SetKind::Caps && matches!(c.id, CapId::Named { .. }) => {
                row.contains(e)
                    || row
                        .elems()
                        .iter()
                        .any(|r| matches!(r, RowElem::Tag(r) if r.def == c.tag.def))
            }
            RowElem::Tag(t) => {
                self.ctx.row_has_tag(row, t)
                    || row.caps().any(|c| {
                        matches!(c.id, CapId::Named { .. }) && c.tag.def == t.def && {
                            let c = c.tag.clone();
                            self.ctx.same_tag(&c, t)
                        }
                    })
            }
            RowElem::Cap(c) if matches!(c.id, CapId::Named { .. }) => {
                row.contains(e) || self.ctx.row_has_tag(row, &c.tag)
            }
            e => row.contains(e),
        }
    }

    /// Whether `minus` removes the element `a` of a lower bound ([`Lower`]), which is not a
    /// requirement on one of the effects `own` ([`Self::on_own_effect`]). The comparison with `minus`
    /// may determine the type arguments of `a`, and only then show that it is one.
    pub(super) fn removed(&mut self, a: &RowElem, minus: &[RowElem], own: &[Tag]) -> bool {
        !self.on_own_effect(a, own) && self.in_minus(a, minus) && !self.on_own_effect(a, own)
    }

    fn in_minus(&mut self, a: &RowElem, minus: &[RowElem]) -> bool {
        match a {
            RowElem::Tag(t) => minus
                .iter()
                .any(|m| matches!(m, RowElem::Tag(m) if self.ctx.same_tag(m, t))),
            RowElem::Cap(c) => minus.iter().any(|m| match m {
                RowElem::Cap(m) => m.same(c),
                RowElem::Tag(m) => {
                    matches!(c.id, CapId::Named { .. }) && self.ctx.same_tag(m, &c.tag)
                }
                _ => false,
            }),
            // The set of a field of a handler, removed at the end of its operation body or
            // release (`end_self`).
            RowElem::Bound(_) => minus.contains(a),
            _ => false,
        }
    }

    /// Solves the inclusion constraints and pushes diagnostics for unsatisfied ones. Later
    /// `resolve` calls use the solution.
    ///
    /// Constraints added while solving are kept, not dropped: for tags with set type arguments
    /// they are the whole point of the comparison. While solving, a constraint already recorded
    /// is not added again, so the rounds end.
    pub(super) fn solve_errors(&mut self) {
        let row_diffs = std::mem::take(&mut self.row_diffs);
        let growing = self.solve_group(&row_diffs);
        let subsets = self.ctx.finish_solving();
        self.report_growing(&growing);

        self.check_subsets(&subsets);
        self.check_releases_yield();
    }

    /// E4016: Yield in the R of a release (`[api.std.generator]`), at each expression that
    /// requires it, also through a capability in a field of the handler. A `yield` that a
    /// Generator inside the release answers is not in its R.
    fn check_releases_yield(&mut self) {
        let Some(yield_) = self.program.std_def("Generator", "Yield") else {
            return;
        };
        let releases: Vec<(DefId, ExprId)> = self
            .handler_parts
            .iter()
            .filter(|p| p.release)
            .map(|p| (p.handler, p.body))
            .collect();
        if releases.is_empty() {
            return;
        }
        let rows = self.resolved_rows(SetKind::Effects);
        for (handler, body) in releases {
            let yields: Vec<RowElem> = rows
                .get(body)
                .into_iter()
                .flat_map(|row| row.elems())
                .filter(|e| match e.effect_tag() {
                    Some(t) => t.def == yield_,
                    // The set of a field: the R of the release leaves it out, since the with that
                    // opens the handler has it, but the release may still call it.
                    None => self
                        .part_set(Some(self.part_sets(handler, true)), e)
                        .is_some_and(|tags| tags.iter().any(|t| t.def == yield_)),
                })
                .cloned()
                .collect();
            for (origin, _) in self.group_by_origin(&rows, body, &yields) {
                self.diags.push(Diagnostic {
                    span: Some(self.program.exprs[origin].span),
                    kind: DiagnosticKind::ReleaseYields {
                        handler: self.program.defs[handler].name.clone(),
                    },
                });
            }
        }
    }

    /// What a lower bound with `keep` stands for in place of the element `a` of a solution, if
    /// anything.
    fn kept<'a>(&self, keep: Keep, a: &'a RowElem) -> Option<Cow<'a, RowElem>> {
        match keep {
            Keep::All => Some(Cow::Borrowed(a)),
            Keep::NotQuantified => (!is_quantified(a)).then_some(Cow::Borrowed(a)),
            Keep::Opened(site) => self.open_sites[site].opened(a).map(Cow::Owned),
            Keep::Hosts => match a {
                RowElem::Tag(t) if self.program.is_provided_by_host(t.def) => {
                    Some(Cow::Borrowed(a))
                }
                _ => None,
            },
        }
    }

    /// The least sets that satisfy `lowers`.
    fn settled(&mut self, lowers: &FxHashMap<RowVar, Vec<Lower>>) -> FxHashMap<RowVar, Row> {
        let mut solution: FxHashMap<RowVar, Row> = FxHashMap::default();
        loop {
            let mut changed = false;
            for (v, entries) in lowers {
                for lower in entries {
                    let atoms = match &lower.elem {
                        RowElem::Var(w) => solution.get(w).cloned().unwrap_or_default(),
                        e => self.ctx.resolve_row(&Row::from_elems([e.clone()])),
                    };
                    for a in atoms.elems() {
                        let Some(a) = self.kept(lower.keep, a) else {
                            continue;
                        };
                        let a = &*a;
                        if self.removed(a, &lower.minus, &lower.own) {
                            continue;
                        }
                        let target = solution.entry(*v).or_default();
                        if !target.contains(a) {
                            target.insert(a.clone());
                            changed = true;
                        }
                    }
                }
            }
            if !changed {
                return solution;
            }
        }
    }

    /// Computes the least solution of the constraints collected so far. Also records where each
    /// capability first entered each set variable ([`BodyInfer::cap_provenance`]). Returns whether
    /// a comparison waits, as `choice` says ([`Self::compare_inner_sets`]).
    pub(super) fn solve_round(&mut self, row_diffs: &[RowDiff], choice: Choice) -> bool {
        // Start from the set variables, not from the previous round's solution.
        let subsets = self.ctx.start_round();

        // The set variables that must stay Immediate. In `Node[{ M, R }]` with `R: Immediate`, what
        // the other set has more goes to `M`.
        let rows = (self.immediates.iter().map(|ob| &ob.row))
            .chain(self.pures.iter().map(|ob| &ob.row))
            .cloned()
            .collect::<Vec<_>>();
        let restrained: FxHashSet<RowVar> = (rows.iter())
            .flat_map(|row| self.ctx.resolve_row(row).vars().collect::<Vec<_>>())
            .collect();

        // Lower bounds of set variables.
        let mut lowers: FxHashMap<RowVar, Vec<Lower>> = FxHashMap::default();
        // Those that more than one set variable could take, with all of these: the first one takes
        // it unless another constraint has one of them take it.
        let mut choices: Vec<(Vec<RowVar>, Lower)> = Vec::new();
        // The fixed sets that a set variable is contained in. What is not in them goes to another.
        let mut ceilings: FxHashMap<RowVar, Vec<(SetKind, Row)>> = FxHashMap::default();
        for diff in row_diffs.iter().cloned() {
            lowers.entry(diff.dst).or_default().push(Lower {
                elem: RowElem::Var(diff.src),
                minus: diff.minus,
                own: diff.own,
                keep: diff.keep,
                span: None,
            });
        }
        // Set variables with an upper bound (contained in a set without set variables, or in a
        // declared set of a local fn that does not hold them). Not generalized.
        let mut upper: FxHashSet<RowVar> = FxHashSet::default();
        // The constraints on those sets.
        let mut fixed: Vec<(&Subset, Row, Row)> = Vec::new();
        for c in &subsets {
            let sub = self.ctx.resolve_row(&c.sub);
            let sup = self.ctx.resolve_row(&c.sup);
            let declared = self.is_declared_local_set(c);
            let mut vars: Vec<RowVar> = sup.vars().filter(|_| !declared).collect();
            vars.sort_by_key(|v| restrained.contains(v));
            match vars.first().copied() {
                Some(v) => {
                    let minus: Vec<RowElem> = sup
                        .elems()
                        .iter()
                        .filter(|e| e.effect_tag().is_some())
                        .cloned()
                        .collect();
                    for e in sub.elems() {
                        if !self.contains_elem(c.kind, &sup, e) {
                            let lower = Lower {
                                elem: e.clone(),
                                minus: minus.clone(),
                                own: Vec::new(),
                                keep: Keep::All,
                                span: match &c.origin {
                                    Origin::Coerce { .. } | Origin::InnerSets { .. } => {
                                        self.origin_span(&c.origin)
                                    }
                                    _ => None,
                                },
                            };
                            if vars.len() == 1 {
                                lowers.entry(v).or_default().push(lower);
                            } else {
                                choices.push((vars.clone(), lower));
                            }
                        }
                    }
                }
                None => {
                    // A declared set of a local fn holds the sets of its parameters, which the
                    // body uses through them: they are not bounded by it.
                    upper.extend(sub.vars().filter(|v| !sup.contains(&RowElem::Var(*v))));
                    if !declared {
                        for v in sub.vars() {
                            ceilings.entry(v).or_default().push((c.kind, sup.clone()));
                        }
                    }
                    fixed.push((c, sub, sup));
                }
            }
        }

        if !choices.is_empty() {
            // What a set variable is contained in is contained in the ceilings of that.
            loop {
                let mut added = Vec::new();
                for (v, entries) in &lowers {
                    let Some(above) = ceilings.get(v) else {
                        continue;
                    };
                    let same =
                        |l: &&Lower| l.minus.is_empty() && !matches!(l.keep, Keep::Opened(_));
                    for lower in entries.iter().filter(same) {
                        if let RowElem::Var(w) = lower.elem {
                            let below = ceilings.get(&w);
                            let new = above
                                .iter()
                                .filter(|c| below.is_none_or(|b| !b.contains(c)));
                            added.extend(new.map(|c| (w, c.clone())));
                        }
                    }
                }
                if added.is_empty() {
                    break;
                }
                for (w, ceiling) in added {
                    let all = ceilings.entry(w).or_default();
                    if !all.contains(&ceiling) {
                        all.push(ceiling);
                    }
                }
            }
            let settled = self.settled(&lowers);
            for (vars, lower) in choices {
                let taken = vars.iter().any(|v| match &lower.elem {
                    // All of it that has to go into one of them: an entry without some tags of
                    // it (`minus`) does not do.
                    RowElem::Var(w) => lowers.get(v).is_some_and(|entries| {
                        entries.iter().any(|l| {
                            matches!(l.elem, RowElem::Var(x) if x == *w)
                                && matches!(l.keep, Keep::All)
                                && l.minus.iter().all(|e| lower.minus.contains(e))
                        })
                    }),
                    e => settled.get(v).is_some_and(|row| row.contains(e)),
                });
                if !taken {
                    // Of another variable, all that it can become has to fit, without what `minus`
                    // removes.
                    let most = match &lower.elem {
                        RowElem::Var(w) => (ceilings.get(w).into_iter().flatten())
                            .map(|(kind, row)| {
                                let left = (row.elems().iter())
                                    .filter(|e| !self.removed(e, &lower.minus, &lower.own))
                                    .cloned();
                                (*kind, Row::from_elems(left))
                            })
                            .collect(),
                        e => vec![(SetKind::Effects, Row::from_elems([e.clone()]))],
                    };
                    let free = vars.iter().find(|v| {
                        (ceilings.get(v).into_iter().flatten()).all(|(kind, row)| {
                            (most.iter()).any(|(_, most)| {
                                (most.elems().iter()).all(|e| self.contains_elem(*kind, row, e))
                            })
                        })
                    });
                    let v = *free.unwrap_or(&vars[0]);
                    lowers.entry(v).or_default().push(lower);
                }
            }
        }

        // Set variables to generalize.
        let mut negative = Vec::new();
        for (_, ty, _) in self.pending.clone() {
            self.negative_row_vars(&ty, true, &mut negative);
        }
        let mut solution: FxHashMap<RowVar, Row> = FxHashMap::default();
        for v in negative {
            if !lowers.contains_key(&v) && !upper.contains(&v) {
                solution.insert(v, Row::var(v));
            }
        }

        // Where each tag that records capabilities first entered each set variable, and the
        // order in which they entered. A tag that entered without a position is not recorded, so
        // that it does not hide the position of a later tag that records the same capability.
        let records_caps = |t: &Tag| {
            t.args
                .iter()
                .any(|a| matches!(a, Ty::Set(SetKind::Caps, _)))
        };
        let mut tag_spans: FxHashMap<(RowVar, Tag), Span> = FxHashMap::default();
        let mut tag_order: Vec<(RowVar, Tag, Span)> = Vec::new();
        // The least solution: widen the union of lower bounds until nothing changes. The set
        // variables are visited in the order they were made, not in the order of the hash map:
        // where an element first enters a set variable is where E4405 is reported.
        let mut order: Vec<RowVar> = lowers.keys().copied().collect();
        order.sort_by_key(|v| v.index());
        loop {
            let mut changed = false;
            for &v in &order {
                let entries = &lowers[&v];
                for lower in entries {
                    let (atoms, from) = match &lower.elem {
                        RowElem::Var(w) => (solution.get(w).cloned().unwrap_or_default(), Some(*w)),
                        e => (self.ctx.resolve_row(&Row::from_elems([e.clone()])), None),
                    };
                    for a in atoms.elems() {
                        let Some(a) = self.kept(lower.keep, a) else {
                            continue;
                        };
                        let a = &*a;
                        if self.removed(a, &lower.minus, &lower.own) {
                            continue;
                        }
                        let target = solution.entry(v).or_default();
                        if !target.contains(a) {
                            target.insert(a.clone());
                            changed = true;
                            match a {
                                RowElem::Cap(c) => {
                                    let span = lower.span.or_else(|| {
                                        from.and_then(|w| {
                                            self.cap_provenance.get(&(w, c.id)).copied()
                                        })
                                        .flatten()
                                    });
                                    self.cap_provenance.entry((v, c.id)).or_insert(span);
                                }
                                RowElem::Tag(t) if records_caps(t) => {
                                    let span = lower.span.or_else(|| {
                                        from.and_then(|w| tag_spans.get(&(w, t.clone())).copied())
                                    });
                                    if let Some(span) = span {
                                        tag_spans.insert((v, t.clone()), span);
                                        tag_order.push((v, t.clone(), span));
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let mut waits = false;
        for (c, sub, sup) in fixed {
            let mut elems = sub.clone();
            for v in sub.vars() {
                elems.extend(solution.get(&v).unwrap_or(&Row::empty()));
            }
            waits |= self.compare_inner_sets(c, &elems, &sup, &mut solution, choice);
        }
        self.ctx.set_row_solution(solution);
        // The capabilities that an error tag records in its set type arguments (`[type.rules]`)
        // are known once those sets are solved. They entered the set variable where the first tag
        // that records them did.
        for (v, tag, span) in tag_order {
            for arg in &tag.args {
                if let Ty::Set(SetKind::Caps, r) = arg {
                    for c in self.ctx.resolve_row(r).caps() {
                        let entry = self.cap_provenance.entry((v, c.id)).or_insert(None);
                        if entry.is_none() {
                            *entry = Some(span);
                        }
                    }
                }
            }
        }
        waits
    }

    /// Compares the elements of `sub` that have sets inside their type arguments with `sup`, for a
    /// constraint `c` whose `sup` takes no more elements.
    ///
    /// `State[fn() -> Int]` is contained when its sets are those of the other tag, and
    /// `Tasks[E, R]` when they are contained in those (`InferCtx::same_tag`). Comparing them adds
    /// constraints on the inner sets. They have to be added while solving: only those are solved
    /// and checked.
    ///
    /// The comparison determines the types that are not yet (`State[?A]`), which can turn out to
    /// have sets.
    ///
    /// Several effects of `sup` can differ only in their inner sets. `choice` is which one to
    /// compare with. Returns whether that waits.
    fn compare_inner_sets(
        &mut self,
        c: &Subset,
        sub: &Row,
        sup: &Row,
        solution: &mut FxHashMap<RowVar, Row>,
        choice: Choice,
    ) -> bool {
        // A capability set has the effects without their type arguments (`Self::contains_elem`).
        if c.kind == SetKind::Caps {
            return false;
        }
        let mut waits = false;
        for e in sub.elems() {
            let tag = match e {
                RowElem::Tag(tag) => tag,
                RowElem::Cap(cap) if matches!(cap.id, CapId::Named { .. }) => &cap.tag,
                _ => continue,
            };
            let mut sets = false;
            for arg in &tag.args {
                arg.visit(&mut |ty| {
                    sets |= matches!(ty, Ty::Set(..) | Ty::Fn(_) | Ty::Cap(..) | Ty::Var(_));
                });
            }
            if !sets || sup.contains(e) {
                continue;
            }
            let mut same = same_effects(sup, e);
            if same.len() > 1 {
                same.retain(|t| self.ctx.tag_inclusions(t, tag).is_some());
            }
            let to = match (same.as_slice(), choice) {
                ([], _) => continue,
                ([only], _) => only,
                ([first, ..], Choice::First) => first,
                (several, Choice::Closest) => self.closest(several, tag, solution),
                (_, Choice::Wait) => {
                    waits = true;
                    continue;
                }
            };
            let saved = self.ctx.origin();
            let def = match &c.origin {
                Origin::Coerce { def, .. } => *def,
                _ => None,
            };
            self.ctx.set_origin(self.origin_span(&c.origin), def);
            let count = self.ctx.subset_count();
            self.ctx.same_tag(to, tag);
            self.ctx.set_origin(saved.0, saved.1);
            if self.ctx.subset_count() == count {
                continue;
            }
            // A constraint whose subset is the set of the expected side compares the other way.
            let (index, outer) = match (&c.origin, self.origin_body(&c.origin)) {
                (&Origin::InnerSets { index, swapped }, _) => (index, swapped),
                (_, Some((body, def))) => {
                    self.inner_sets.push(InnerSets {
                        kind: c.kind,
                        elem: e.clone(),
                        body,
                        def,
                    });
                    (self.inner_sets.len() - 1, false)
                }
                (&Origin::Coerce { span, def, swapped }, None) => {
                    let origin = |inner| Origin::Coerce {
                        span,
                        def,
                        swapped: swapped != inner,
                    };
                    self.ctx.set_origins_after(count, origin);
                    continue;
                }
                (_, None) => continue,
            };
            let origin = |inner| Origin::InnerSets {
                index,
                swapped: outer != inner,
            };
            self.ctx.set_origins_after(count, origin);
        }
        waits
    }

    /// Which of the effects `same` to compare `tag` with: the first one whose inner sets are those
    /// that `tag` has in `solution`, or else the first one whose can be when the set variables
    /// become larger, or else the first one, for the report.
    fn closest<'a>(
        &mut self,
        same: &[&'a Tag],
        tag: &Tag,
        solution: &mut FxHashMap<RowVar, Row>,
    ) -> &'a Tag {
        let inclusions = same.iter().map(|t| self.ctx.tag_inclusions(t, tag));
        let inclusions: Vec<Vec<(Row, Row)>> = inclusions.map(Option::unwrap_or_default).collect();
        let index = self.ctx.with_row_solution(solution, |ctx| {
            let mut find = |larger: bool| {
                inclusions.iter().position(|inclusions| {
                    inclusions.iter().all(|(sub, sup)| {
                        larger && sup.vars().next().is_some() || {
                            let (sub, sup) = (ctx.resolve_row(sub), ctx.resolve_row(sup));
                            sub.elems().iter().all(|e| sup.contains(e))
                        }
                    })
                })
            };
            find(false).or_else(|| find(true)).unwrap_or(0)
        });
        self.ctx.take_cyclic_rows();
        same[index]
    }

    /// The body whose E or R is the subset of a constraint with this origin, and the definition
    /// whose type parameters it names.
    fn origin_body(&self, origin: &Origin) -> Option<(ExprId, Option<DefId>)> {
        let program = self.program;
        let part = |handler: DefId, release: bool| {
            (self.handler_parts.iter())
                .find(|p| p.handler == handler && p.release == release)
                .map(|p| (p.body, Some(handler)))
        };
        match *origin {
            Origin::Body(def) | Origin::Closed(def) => {
                let body = match program.item(def) {
                    Some(Item::Const(item)) => Some(item.value),
                    _ => fn_parts(program, def).and_then(|p| p.body),
                };
                Some((body?, Some(def)))
            }
            Origin::LocalFn(local) => {
                let body = self.local_fns.get(local)?.body;
                Some((body, self.local_owner.get(local).copied()))
            }
            Origin::HandlerOp { handler, index } => (self.handler_bodies.iter())
                .find(|b| b.handler == handler && b.index == index)
                .map(|b| (b.body, Some(handler))),
            Origin::Release(handler) => part(handler, true),
            Origin::MemberInit(handler) => part(handler, false),
            Origin::LayerArg { arg, .. } => Some((arg, None)),
            Origin::Coerce { .. }
            | Origin::InnerSets { .. }
            | Origin::HandlerPart
            | Origin::Lambda
            | Origin::Instance => None,
        }
    }

    /// Whether `c` contains the E or R of the body of a local fn in its declared E (`-> T` is
    /// written) or its written `uses` (`[fn.local]`).
    ///
    /// The declared set also holds the sets of the parameters ([`Omitted::Local`]): the capability
    /// sets in the parameter types (`x: use E`, `b: DbBox` with a field of type `use Db`), and
    /// the omitted E and R of a function that the body can call through a parameter
    /// (`f: fn() -> Int`). They are set variables, since a local fn is not generalized, but they
    /// stand for what the calls pass, as the invisible set type parameters of a top-level fn do.
    /// So the body does not add to them, nor bound them: the constraint is only checked, against
    /// the sets that the calls give them. An element that the body adds and a call also passes in
    /// such a set is not told apart, since sets are compared by their elements.
    ///
    /// [`Omitted::Local`]: crate::decl::lower::Omitted::Local
    fn is_declared_local_set(&self, c: &Subset) -> bool {
        let Origin::LocalFn(local) = c.origin else {
            return false;
        };
        self.local_fns.get(local).is_some_and(|info| match c.kind {
            SetKind::Errors => info.fails_declared,
            SetKind::Effects => info.uses_written,
            SetKind::Caps => false,
        })
    }

    /// Records the items that open a handler member through an effect alias
    /// ([`BodyInfer::through_aliases`]) whose effect is in `sub` as their own name of it, and in
    /// `sup`, which contains `sub`, only as the effect: `sup` is written in the source, and what
    /// has it no longer tells that it comes from the item.
    fn note_written_sets(&mut self, sub: &Row, sup: &Row) {
        if self.through_aliases.is_empty() {
            return;
        }
        for c in sub.caps() {
            if let CapId::Named { provider, .. } = c.id
                && self.through_aliases.contains(&provider)
                && !sup.has_cap(c)
                && self.ctx.row_has_tag(sup, &c.tag)
            {
                self.written_aliases.push((provider, c.tag.clone()));
            }
        }
    }

    /// Pushes diagnostics for constraints the solution does not satisfy.
    fn check_subsets(&mut self, subsets: &[Subset]) {
        let mut rows = Vec::new();
        for c in subsets {
            let sub = self.ctx.resolve_row(&c.sub);
            let sup = self.ctx.resolve_row(&c.sup);
            self.note_written_sets(&sub, &sup);
            let missing: Vec<RowElem> = sub
                .elems()
                .iter()
                .filter(|e| !self.contains_elem(c.kind, &sup, e))
                .cloned()
                .collect();
            if missing.is_empty() {
                continue;
            }
            let origin = match c.origin {
                Origin::InnerSets { index, swapped } => &Origin::Coerce {
                    span: Some(self.locate_inner_sets(index, &mut rows)),
                    def: self.inner_sets[index].def,
                    swapped,
                },
                _ => &c.origin,
            };
            if c.kind == SetKind::Caps {
                self.report_caps(origin, &sup, &missing);
                continue;
            }
            // In R, the name of an effect is the effect (`[type.rules]`).
            let missing: Vec<RowElem> = match c.kind {
                SetKind::Effects => Row::from_elems(missing).names_as_effects().elems().to_vec(),
                _ => missing,
            };
            // A capability that leaves the body of a definition, or that is in the R of a
            // function value where only its effect is expected, does not fit by itself
            // (`[effect.use]`).
            let (caps, missing): (Vec<RowElem>, Vec<RowElem>) = missing
                .into_iter()
                .partition(|e| matches!(e, RowElem::Cap(_)));
            if !caps.is_empty() {
                match origin {
                    Origin::Coerce { span, def, swapped } => {
                        // One made inside what does not fit leaves what made it.
                        let from = self.origin_span(&c.origin);
                        if missing.is_empty() && caps.iter().all(|e| self.made_inside(e, from)) {
                            let caps = Row::from_elems(caps);
                            self.leaving.extend(caps.caps().map(|c| (c.clone(), *span)));
                            continue;
                        }
                        let params = def.map(|d| self.def_params(d)).unwrap_or_default();
                        let cons = &self.ty_table.cons;
                        let widened = caps.iter().any(|e| match e {
                            RowElem::Cap(cap) => sup.tags().any(|t| t.def == cap.tag.def),
                            _ => false,
                        });
                        let (expected, found) = if *swapped { (&sub, &sup) } else { (&sup, &sub) };
                        self.push_coerce_mismatch(Diagnostic {
                            span: *span,
                            kind: DiagnosticKind::EffectSetMismatch {
                                expected: SmolStr::new(
                                    expected.display_uses(cons, &params).to_string(),
                                ),
                                found: SmolStr::new(found.display_uses(cons, &params).to_string()),
                                widened,
                                external: external_module(self.program, found.elems()),
                            },
                        });
                        continue;
                    }
                    origin => {
                        let span = self.origin_span(origin);
                        for e in &caps {
                            let RowElem::Cap(cap) = e else {
                                continue;
                            };
                            match cap.id {
                                CapId::Skolem(i) => {
                                    self.reused_skolems.push((i, cap.clone(), span))
                                }
                                _ => self.push_leak(cap, span),
                            }
                        }
                    }
                }
                if missing.is_empty() {
                    continue;
                }
            }
            match (origin, c.kind) {
                (Origin::Body(def), SetKind::Errors) => self.report_unhandled(*def, &missing),
                (Origin::HandlerOp { handler, index }, SetKind::Errors) => {
                    self.report_unhandled_op(*handler, *index, &missing)
                }
                (Origin::Release(handler), _) => self.report_release_fails(*handler, &missing),
                (Origin::MemberInit(handler), _) => {
                    self.report_unhandled_member_init(*handler, &missing)
                }
                (Origin::Body(def), SetKind::Effects) => {
                    let context = match self.program.item(*def) {
                        Some(Item::Const(_)) => EffectContext::Const,
                        _ => EffectContext::Declared,
                    };
                    self.report_unhandled_effects(*def, &missing, context);
                }
                (&Origin::LayerArg { layer, member, arg }, kind) => {
                    let context = self.layer_arg(layer, member);
                    match kind {
                        SetKind::Errors => self.push_unhandled(arg, false, Some(context), &missing),
                        SetKind::Effects | SetKind::Caps => self.push_unhandled_effects(
                            arg,
                            &[],
                            &missing,
                            EffectContext::LayerArg(Box::new(context)),
                        ),
                    }
                }
                (Origin::Closed(def), _) => {
                    if let Some(context) = self.closed.get(def).cloned() {
                        self.report_unhandled_effects(*def, &missing, context);
                    }
                }
                (Origin::Coerce { span, def, swapped }, kind) => {
                    let params = def.map(|d| self.def_params(d)).unwrap_or_default();
                    let cons = &self.ty_table.cons;
                    let (expected, found) = if *swapped { (&sub, &sup) } else { (&sup, &sub) };
                    let kind = match kind {
                        SetKind::Errors => DiagnosticKind::ErrorSetMismatch {
                            expected: SmolStr::new(
                                expected.display_with(cons, &params).to_string(),
                            ),
                            found: SmolStr::new(found.display_with(cons, &params).to_string()),
                        },
                        SetKind::Effects | SetKind::Caps => DiagnosticKind::EffectSetMismatch {
                            expected: SmolStr::new(
                                expected.display_uses(cons, &params).to_string(),
                            ),
                            found: SmolStr::new(found.display_uses(cons, &params).to_string()),
                            widened: false,
                            external: external_module(self.program, found.elems()),
                        },
                    };
                    self.push_coerce_mismatch(Diagnostic { span: *span, kind });
                }
                (Origin::LocalFn(local), SetKind::Errors) => {
                    self.report_local_fn_errors(*local, &missing)
                }
                (Origin::LocalFn(local), SetKind::Effects) => {
                    self.report_local_fn_effects(*local, &missing)
                }
                // Lambda types' E and R, handler dependencies and the E and R of references
                // within the group are set variables, so these always hold. `InnerSets` has
                // become `Coerce` above.
                (
                    Origin::Lambda
                    | Origin::HandlerPart
                    | Origin::Instance
                    | Origin::InnerSets { .. },
                    _,
                )
                | (Origin::HandlerOp { .. }, SetKind::Effects)
                | (_, SetKind::Caps) => {}
            }
        }

        self.check_unraised();
    }

    /// Collects set variables in negative positions (the E and R of function-typed parameters).
    /// Inside type arguments of named types, both positions count.
    fn negative_row_vars(&mut self, ty: &Ty, positive: bool, out: &mut Vec<RowVar>) {
        match &*self.ctx.shallow_resolve(ty) {
            Ty::Fn(f) => {
                if !positive {
                    for v in f.fails.vars().chain(f.uses.vars()) {
                        if !out.contains(&v) {
                            out.push(v);
                        }
                    }
                }
                for p in &f.params {
                    self.negative_row_vars(p, !positive, out);
                }
                self.negative_row_vars(&f.ret, positive, out);
            }
            Ty::Named(_, args) => {
                for a in args {
                    self.negative_row_vars(a, false, out);
                    self.negative_row_vars(a, true, out);
                }
            }
            // Set type arguments of named types count as both positions (called from both
            // above).
            Ty::Set(_, row) if !positive => {
                for v in row.vars() {
                    if !out.contains(&v) {
                        out.push(v);
                    }
                }
            }
            Ty::List(elem) => self.negative_row_vars(elem, positive, out),
            Ty::Tuple(elems) => {
                for e in elems {
                    self.negative_row_vars(e, positive, out);
                }
            }
            _ => {}
        }
    }

    /// Body errors not contained in the declared E (E3201). For each error, finds the expression
    /// that raised it (`fail` or a call) and groups errors from the same expression into one
    /// diagnostic.
    fn report_unhandled(&mut self, def: DefId, missing: &[RowElem]) {
        let program = self.program;
        let (body, declared) = match program.item(def) {
            Some(Item::Const(item)) => (item.value, false),
            _ => match fn_parts(program, def) {
                Some(FnParts {
                    body: Some(body),
                    sig,
                    ..
                }) => (body, sig.is_some_and(|s| s.fails.is_some())),
                _ => return,
            },
        };
        self.push_unhandled(body, declared, None, missing);
    }

    /// The layer item whose arguments are being reported.
    fn layer_arg(&self, layer: DefId, member: usize) -> LayerArg {
        let program = self.program;
        let handler = crate::decl::layer::layer_member_as_written(program, layer, member);
        LayerArg {
            layer: program.defs[layer].name.clone(),
            layer_item: crate::decl::layer::item_as_opened(
                program,
                layer,
                &program.defs[layer].name,
            ),
            handler: if handler.is_empty() {
                SmolStr::new("?")
            } else {
                handler
            },
        }
    }

    /// Errors of a handler operation body not contained in the effect operation's declared E
    /// (E3201, spec 8.1).
    fn report_unhandled_op(&mut self, handler: DefId, index: usize, missing: &[RowElem]) {
        let program = self.program;
        let Some(Item::Handler(item)) = program.item(handler) else {
            return;
        };
        let Some(body) = item.ops[index].body else {
            return;
        };
        let declared = match item.ops[index].op {
            Res::Def(op) => matches!(program.item(op), Some(Item::Op(o)) if o.sig.fails.is_some()),
            _ => false,
        };
        self.push_unhandled(body, declared, None, missing);
    }

    /// The E of the init of an inner handler that is not in the `fails` of its handler member
    /// (`[effect.decl]`), reported as for an operation body.
    fn report_unhandled_member_init(&mut self, handler: DefId, missing: &[RowElem]) {
        let program = self.program;
        let Some(Item::Handler(item)) = program.item(handler) else {
            return;
        };
        let Some(init) = item.init else {
            return;
        };
        let declared = match item.member {
            Some(Res::Def(m)) => {
                matches!(program.item(m), Some(Item::Member(m)) if m.sig.fails.is_some())
            }
            _ => self.sigs.dyn_fails(handler).is_some(),
        };
        self.push_unhandled(init, declared, None, missing);
    }

    /// E4007, spec 8.4. Grouped by the expression that raised each error.
    fn report_release_fails(&mut self, handler: DefId, missing: &[RowElem]) {
        let program = self.program;
        let Some(Item::Handler(item)) = program.item(handler) else {
            return;
        };
        let Some((_, body)) = item.release else {
            return;
        };
        let rows = self.resolved_rows(SetKind::Errors);
        let cons = &self.ty_table.cons;
        for (origin, elems) in self.group_by_origin(&rows, body, missing) {
            let errors = elems
                .iter()
                .map(|e| {
                    let row = Row::from_elems([e.clone()]);
                    SmolStr::new(row.display_with(cons, &[]).to_string())
                })
                .collect();
            self.diags.push(Diagnostic {
                span: Some(self.program.exprs[origin].span),
                kind: DiagnosticKind::ReleaseFails {
                    handler: program.defs[handler].name.clone(),
                    errors,
                },
            });
        }
    }

    /// Pushes E3201, grouped by the expression that raised each error.
    fn push_unhandled(
        &mut self,
        body: ExprId,
        declared: bool,
        layer_arg: Option<LayerArg>,
        missing: &[RowElem],
    ) {
        // Handler operations have no type parameters.
        let params = self.current_params(body).unwrap_or_default();
        let rows = self.resolved_rows(SetKind::Errors);
        let cons = &self.ty_table.cons;
        for (origin, elems) in self.group_by_origin(&rows, body, missing) {
            let errors = elems
                .iter()
                .map(|e| {
                    let row = Row::from_elems([e.clone()]);
                    SmolStr::new(row.display_with(cons, &params).to_string())
                })
                .collect();
            self.diags.push(Diagnostic {
                span: Some(self.program.exprs[origin].span),
                kind: DiagnosticKind::UnhandledErrors {
                    errors,
                    declared,
                    layer_arg: layer_arg.clone(),
                },
            });
        }
    }

    /// The body's R not contained in the R the declaration or context allows (E4301). For each
    /// effect, finds the expression that required it (`use` or a call) and groups effects from the
    /// same expression into one diagnostic.
    pub(super) fn report_unhandled_effects(
        &mut self,
        def: DefId,
        missing: &[RowElem],
        context: EffectContext,
    ) {
        let body = match self.program.item(def) {
            Some(Item::Const(item)) => item.value,
            _ => match fn_parts(self.program, def).and_then(|p| p.body) {
                Some(body) => body,
                None => return,
            },
        };
        let params = self.def_params(def);
        self.push_unhandled_effects(body, &params, missing, context);
    }

    /// E4301 for the effects `missing` of `body`, grouped by the expression that required them.
    fn push_unhandled_effects(
        &mut self,
        body: ExprId,
        params: &[TyParam],
        missing: &[RowElem],
        context: EffectContext,
    ) {
        let rows = self.resolved_rows(SetKind::Effects);
        let cons = &self.ty_table.cons;
        let async_io = cons.async_io;
        for (origin, mut elems) in self.group_by_origin(&rows, body, missing) {
            // The mistake in the type arguments of the effect is already reported.
            elems.retain(|e| match e {
                RowElem::Tag(t) => !t.args.contains(&Ty::Error),
                _ => true,
            });
            if elems.is_empty() {
                continue;
            }
            // Async has Io (`[effect.async]`), so it is reported alone.
            let has = |def: DefId| {
                elems
                    .iter()
                    .any(|e| matches!(e, RowElem::Tag(t) if t.def == def))
            };
            if let Some((_, io)) = async_io.filter(|(a, _)| has(*a)) {
                elems.retain(|e| !matches!(e, RowElem::Tag(t) if t.def == io));
            }
            let effects = elems
                .iter()
                .map(|e| {
                    let row = Row::from_elems([e.clone()]);
                    SmolStr::new(row.display_effects(cons, params).to_string())
                })
                .collect();
            let started = self.started_from(origin, &elems);
            let program = self.program;
            let hosts = elems
                .iter()
                .filter_map(|e| match e {
                    RowElem::Tag(t) if program.is_host_effect(t.def) => {
                        Some(program.defs[t.def].name.clone())
                    }
                    _ => None,
                })
                .collect();
            let process = elems.iter().any(|e| {
                matches!(e, RowElem::Tag(t) | RowElem::Cap(CapElem { tag: t, .. })
                    if is_process_effect(program, t.def))
                    && self.under_platform(&rows, body, e)
            });
            let bound = elems
                .iter()
                .find_map(|e| self.bound_provider(&rows, body, e))
                .map(Box::new);
            let external = external_module(program, &elems).map(Box::new);
            let io = elems
                .iter()
                .find(|e| matches!(e, RowElem::Tag(t) if program.prelude_def("Io") == Some(t.def)))
                .map(|e| Box::new(self.io_source(&rows, started.unwrap_or(origin), e)));
            self.diags.push(Diagnostic {
                span: Some(self.program.exprs[started.unwrap_or(origin)].span),
                kind: DiagnosticKind::UnhandledEffects {
                    effects,
                    context: context.clone(),
                    in_task: started.is_some(),
                    hosts,
                    process,
                    bound,
                    external,
                    io,
                },
            });
        }
    }

    /// Where the Io (`io`) that `expr` adds comes from (`[effect.host-access]`): the item of the
    /// innermost with whose handler requires it, the first of them in source order, or the
    /// function whose call adds it. `expr` is where [`Self::origin_of`] stops, or a call of
    /// `start`, whose task is searched.
    fn io_source(&mut self, rows: &SparseMap<ExprId, Row>, expr: ExprId, io: &RowElem) -> IoSource {
        let program = self.program;
        match &program.exprs[expr].kind {
            ExprKind::With { handlers, .. } => {
                let insts = self.item_insts(expr, handlers);
                let entries = crate::decl::layer::with_entries(
                    program,
                    self.sigs,
                    self.ty_table,
                    handlers,
                    &insts,
                );
                let mut requires: Vec<usize> = Vec::new();
                for e in &entries {
                    if let Some(h) = e.handler()
                        && self.ctx.resolve_row(&self.handler_deps(h)).contains(io)
                    {
                        requires.push(e.origin);
                    }
                }
                // An item that opens a handler member requires what the member declares.
                for (i, f) in self.with_members.get(expr).cloned().unwrap_or_default() {
                    if self.ctx.resolve_row(&f.uses).contains(io) {
                        requires.push(i);
                    }
                }
                let item = requires.into_iter().min().map(|i| &handlers[i]);
                match item.and_then(|item| self.item_name(item)) {
                    Some(name) => IoSource::Named(name),
                    None => IoSource::Call,
                }
            }
            ExprKind::Call { callee, args } => {
                // A task: what the function given to `start` reaches.
                if !rows.get(expr).is_some_and(|r| r.contains(io))
                    && let Some(task) = args.first()
                {
                    return match &program.exprs[task.value].kind {
                        ExprKind::Lambda { body, .. } => {
                            let origin = self.origin_of(rows, *body, io);
                            self.io_source(rows, origin, io)
                        }
                        _ => self.named_source(task.value),
                    };
                }
                self.named_source(*callee)
            }
            ExprKind::Binary {
                op: BinaryOp::Pipe,
                rhs,
                ..
            } => self.named_source(*rhs),
            _ => self.named_source(expr),
        }
    }

    /// The name of the function that `callee` refers to.
    fn named_source(&self, callee: ExprId) -> IoSource {
        let program = self.program;
        match &program.exprs[callee].kind {
            ExprKind::Path(Res::Local(l)) => IoSource::Named(program.locals[*l].name.clone()),
            _ => match self.callee_def(callee) {
                Some(def) => IoSource::Named(program.defs[def].name.clone()),
                None => IoSource::Call,
            },
        }
    }

    /// The handler or the layer that an item of a with lists, as named there: the one after `by`
    /// for an item `X by S`.
    fn item_name(&self, item: &WithItem) -> Option<SmolStr> {
        match item.supplier().0 {
            Res::Def(d) => Some(self.program.defs[d].name.clone()),
            // A member of a capability (`fs.Open(path)`).
            _ => item.supplier_cap().map(|(_, member)| member.name.clone()),
        }
    }

    /// If `origin` is a `with` whose items start tasks (`Tasks`, `Task.Background`) and some
    /// of `elems` are required by a task started in its body (through the R of the item,
    /// `[task.group]`), the call of `start` that started it: E4301 points there, with the note
    /// that tasks get their handlers from outside the `with`.
    fn started_from(&mut self, origin: ExprId, elems: &[RowElem]) -> Option<ExprId> {
        let program = self.program;
        let ExprKind::With { body, .. } = &program.exprs[origin].kind else {
            return None;
        };
        let within = program.exprs[*body].span;
        let calls: Vec<(ExprId, Option<ExprId>)> = self
            .calls
            .iter()
            .map(|(call, args)| (call, args.first().copied().flatten()))
            .collect();
        let mut found: Option<ExprId> = None;
        for (call, f) in calls {
            let span = program.exprs[call].span;
            if span.module != within.module || !within.range.contains_range(span.range) {
                continue;
            }
            let ExprKind::Call { callee, .. } = &program.exprs[call].kind else {
                continue;
            };
            let Some(&op) = self.ops.get(*callee) else {
                continue;
            };
            let builtin = program.defs[op]
                .parent
                .is_some_and(|e| crate::decl::lower::is_intrinsic_effect(program, e));
            if !builtin || program.defs[op].name != "start" {
                continue;
            }
            let Some(ty) = f.and_then(|f| self.exprs.get(f).cloned()) else {
                continue;
            };
            let Ty::Fn(f) = self.ctx.resolve(&ty) else {
                continue;
            };
            let uses = self.ctx.resolve_row(&f.uses);
            let needs = elems.iter().any(|e| match e {
                RowElem::Tag(t) => uses.tags().any(|u| u.def == t.def),
                e => uses.elems().contains(e),
            });
            if needs
                && found.is_none_or(|c| program.exprs[c].span.range.start() > span.range.start())
            {
                found = Some(call);
            }
        }
        found
    }

    /// Each expression's E (R if `kind` says so), with set variables solved.
    pub(super) fn resolved_rows(&mut self, kind: SetKind) -> SparseMap<ExprId, Row> {
        let table = match kind {
            SetKind::Errors => &self.expr_rows,
            SetKind::Effects | SetKind::Caps => &self.expr_effects,
        };
        let mut rows = SparseMap::default();
        for (expr, row) in table.iter() {
            rows.insert(expr, self.ctx.resolve_row(row));
        }
        rows
    }

    /// The place to report a mismatch of [`Self::inner_sets`]`[i]` at: the expression that the
    /// element comes from ([`Self::origin_of`]). `rows` has the resolved rows made so far.
    fn locate_inner_sets(
        &mut self,
        i: usize,
        rows: &mut Vec<(SetKind, SparseMap<ExprId, Row>)>,
    ) -> Span {
        let InnerSets {
            kind,
            ref elem,
            body,
            ..
        } = self.inner_sets[i];
        let elem = self.ctx.resolve_row(&Row::from_elems([elem.clone()]));
        if !rows.iter().any(|(k, _)| *k == kind) {
            rows.push((kind, self.resolved_rows(kind)));
        }
        let at = (rows.iter().find(|(k, _)| *k == kind))
            .zip(elem.elems().first())
            .map_or(body, |((_, rows), e)| self.origin_of(rows, body, e));
        self.program.exprs[at].span
    }

    /// Groups missing elements by the expression that raised them ([`Self::origin_of`]).
    pub(super) fn group_by_origin(
        &self,
        rows: &SparseMap<ExprId, Row>,
        body: ExprId,
        missing: &[RowElem],
    ) -> Vec<(ExprId, Vec<RowElem>)> {
        let mut groups: Vec<(ExprId, Vec<RowElem>)> = Vec::new();
        for e in missing {
            let origin = self.origin_of(rows, body, e);
            match groups.iter_mut().find(|(o, _)| *o == origin) {
                Some((_, elems)) => elems.push(e.clone()),
                None => groups.push((origin, vec![e.clone()])),
            }
        }
        groups
    }

    /// `None` unless `body` is the body of a fn or const (that is, for handler operations). The
    /// body of a local fn has the type parameters of the definition it is in.
    fn current_params(&self, body: ExprId) -> Option<Vec<TyParam>> {
        let program = self.program;
        if let Some((local, _)) = self.local_fns.iter().find(|(_, info)| info.body == body) {
            return self.local_owner.get(local).map(|&def| self.def_params(def));
        }
        let def = self.defs.iter().copied().find(|&d| match program.item(d) {
            Some(Item::Const(item)) => item.value == body,
            _ => fn_parts(program, d).is_some_and(|p| p.body == Some(body)),
        })?;
        Some(self.def_params(def))
    }

    /// The expression that raised error `elem`: follows the first sub-expression in source order
    /// whose E contains `elem`, and returns the one that cannot be followed further (`fail` or a
    /// call).
    fn origin_of(&self, rows: &SparseMap<ExprId, Row>, expr: ExprId, elem: &RowElem) -> ExprId {
        let mut current = expr;
        loop {
            let next = self
                .sub_exprs(current)
                .into_iter()
                .find(|&e| rows.get(e).is_some_and(|row| row.contains(elem)));
            match next {
                Some(next) => current = next,
                None => return current,
            }
        }
    }

    /// Whether a `with` on the way from `expr` to the origin of `elem` ([`Self::origin_of`])
    /// lists the layer `Platform` of `Std.Platform`.
    fn under_platform(&self, rows: &SparseMap<ExprId, Row>, expr: ExprId, elem: &RowElem) -> bool {
        let program = self.program;
        let mut current = expr;
        loop {
            if let ExprKind::With { handlers, .. } = &program.exprs[current].kind
                && handlers.iter().any(|h| {
                    matches!(h.supplier().0, Res::Def(d) if is_std_def(program, d, "Platform", "Platform"))
                })
            {
                return true;
            }
            let next = self
                .sub_exprs(current)
                .into_iter()
                .find(|&e| rows.get(e).is_some_and(|row| row.contains(elem)));
            match next {
                Some(next) => current = next,
                None => return false,
            }
        }
    }

    /// The first bound item that opens a handler of the effect of `elem` in a `with` on the way from `expr` to the
    /// origin of `elem` ([`Self::origin_of`]), searched for as [`Self::under_platform`] does. A
    /// bound item provides nothing by name (`[effect.with]`), so E4301 names it, but not an item
    /// `x = E`, which requires the effect. The search stays inside the body being reported.
    fn bound_provider(
        &self,
        rows: &SparseMap<ExprId, Row>,
        expr: ExprId,
        elem: &RowElem,
    ) -> Option<BoundItem> {
        let RowElem::Tag(tag) = elem else {
            return None;
        };
        let program = self.program;
        let mut current = expr;
        loop {
            if let ExprKind::With { handlers, .. } = &program.exprs[current].kind {
                let insts = self.item_insts(current, handlers);
                let entries = crate::decl::layer::with_entries(
                    program,
                    self.sigs,
                    self.ty_table,
                    handlers,
                    &insts,
                );
                let found = entries.iter().find_map(|e| {
                    let item = &handlers[e.origin];
                    let local = item.bind?;
                    let opens = !matches!(
                        e.supplier,
                        crate::decl::layer::Supplier::Effect(_)
                            | crate::decl::layer::Supplier::Cap(_)
                    );
                    (opens && !e.named && e.effect.def == tag.def).then(|| BoundItem {
                        span: item.span,
                        name: program.locals[local].name.clone(),
                        effect: program.defs[tag.def].name.clone(),
                    })
                });
                if found.is_some() {
                    return found;
                }
            }
            current = self
                .sub_exprs(current)
                .into_iter()
                .find(|&e| rows.get(e).is_some_and(|row| row.contains(elem)))?;
        }
    }

    /// Sub-expressions whose E (R) flows into this one, in source order. Lambda bodies are
    /// excluded.
    pub(super) fn sub_exprs(&self, expr: ExprId) -> Vec<ExprId> {
        let program = self.program;
        let mut out = Vec::new();
        match &program.exprs[expr].kind {
            ExprKind::Missing
            | ExprKind::Lit(_)
            | ExprKind::Path(_)
            | ExprKind::Unit
            | ExprKind::Use { .. }
            | ExprKind::Provide { .. }
            | ExprKind::Lambda { .. } => {}
            ExprKind::Interpolated(parts) => {
                for part in parts {
                    if let StrPart::Interp(e) = part {
                        out.push(*e);
                    }
                }
            }
            ExprKind::Field { base, .. } => out.push(*base),
            ExprKind::Call { callee, args } => {
                out.push(*callee);
                out.extend(args.iter().map(|a| a.value));
            }
            ExprKind::Unary { operand, .. } => out.push(*operand),
            ExprKind::Binary { lhs, rhs, .. } => out.extend([*lhs, *rhs]),
            ExprKind::Tuple(elems) => out.extend(elems),
            ExprKind::List { elems, rest } => {
                out.extend(elems);
                out.extend(rest);
            }
            ExprKind::Block(block) => {
                // The body of a local fn is excluded, as a lambda body is.
                for stmt in &block.stmts {
                    match stmt {
                        Stmt::Let { value, .. } => out.push(*value),
                        Stmt::LocalFn(_) => {}
                        Stmt::Expr(e) => out.push(*e),
                    }
                }
                out.extend(block.tail);
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                out.extend([*cond, *then_branch]);
                out.extend(else_branch);
            }
            ExprKind::Match {
                scrutinee: inner,
                arms,
            }
            | ExprKind::Escape { expr: inner, arms } => {
                out.push(*inner);
                for arm in arms {
                    out.extend(arm.guard);
                    out.push(arm.body);
                }
            }
            ExprKind::Fail(e)
            | ExprKind::Assert(e)
            | ExprKind::Divert(e)
            | ExprKind::Rejoin { expr: e, .. } => out.push(*e),
            ExprKind::Update { ctor, fields, base } => {
                out.push(*ctor);
                out.extend(fields.iter().map(|f| f.value));
                out.push(*base);
            }
            // The arguments of a handler a later item overrides are not evaluated
            // (`[effect.with]`), so no error or call in them is reported.
            ExprKind::With { handlers, body } => {
                out.extend(crate::decl::layer::evaluated_args(
                    self.program,
                    self.sigs,
                    self.ty_table,
                    handlers,
                    &self.item_insts(expr, handlers),
                ));
                out.push(*body);
            }
        }
        out
    }

    /// Errors whose values the `escape` arms fully catch (spec 7.3). Collects the arms per error
    /// and keeps those with no missing values by the exhaustiveness check. Errors have no type
    /// parameters, so this need not wait for types to settle.
    fn escaped_tags(&self, arms: &[Arm], caught: &[(PatId, DefId)]) -> Vec<DefId> {
        let shapes = Shapes {
            program: self.program,
            ty_table: self.ty_table,
            sigs: self.sigs,
            module: &self.module,
            hide_handlers: false,
        };
        let mut tags: Vec<DefId> = Vec::new();
        for &(_, def) in caught {
            if tags.contains(&def) {
                continue;
            }
            let Some(ty) = self.ty_table.self_ty(def) else {
                continue;
            };
            let group: Vec<Arm> = arms
                .iter()
                .filter(|arm| caught.iter().any(|&(p, d)| p == arm.pat && d == def))
                .cloned()
                .collect();
            if shapes.check_arms(&ty, &group).is_exhaustive() {
                tags.push(def);
            }
        }
        tags
    }

    /// Warns when an `escape` arm catches an error the inner expression cannot raise (W3201), and
    /// when an arm `_` is on an inner expression whose E is empty. No warning if the inner E has a
    /// set with unknown contents (a set type parameter, an error type parameter, a set variable to
    /// be generalized), since it may be caught at run time. Arms below `_` are not looked at: they
    /// are W3101 instead (`[error.escape]`).
    fn check_unraised(&mut self) {
        // `?T?` on an operand that never raises `T`, as for an escape arm.
        for (inner, span, tag) in std::mem::take(&mut self.named_rejoins) {
            let Some(row) = self.expr_rows.get(inner).cloned() else {
                continue;
            };
            let row = self.ctx.resolve_row(&row);
            if row.elems().iter().any(|e| !matches!(e, RowElem::Tag(_)))
                || row.tags().any(|t| t.def == tag)
            {
                continue;
            }
            let error = self
                .ty_table
                .cons
                .tag_name(tag)
                .cloned()
                .unwrap_or_else(|| self.program.defs[tag].name.clone());
            self.diags.push(Diagnostic {
                span: Some(span),
                kind: DiagnosticKind::RejoinUnraised { error },
            });
        }
        for Escape {
            inner,
            caught,
            wildcard,
        } in std::mem::take(&mut self.escapes)
        {
            let Some(row) = self.expr_rows.get(inner).cloned() else {
                continue;
            };
            let row = self.ctx.resolve_row(&row);
            if row.elems().iter().any(|e| !matches!(e, RowElem::Tag(_))) {
                continue;
            }
            // The arm `_` does not catch a `break` (`[fn.loop]`).
            let break_ = self.program.std_def("Generator", "Break");
            if let Some(pat) = wildcard
                && row.tags().all(|t| Some(t.def) == break_)
            {
                self.diags.push(Diagnostic {
                    span: Some(self.program.pats[pat].span),
                    kind: DiagnosticKind::NoErrorRaised,
                });
            }
            for (pat, tag) in caught {
                // A tag may record the capability sets of the error's fields.
                if !row.tags().any(|t| t.def == tag) {
                    let error = self.program.defs[tag].name.clone();
                    self.diags.push(Diagnostic {
                        span: Some(self.program.pats[pat].span),
                        kind: DiagnosticKind::UnraisedError { error },
                    });
                }
            }
        }
    }
}

/// Whether `def` is `name` in the bundled module `Std.<module>`. `Std` cannot be the root name of a
/// project or a dependency (spec 4.1), so the module name identifies the bundled one.
fn is_std_def(program: &Program, def: DefId, module: &str, name: &str) -> bool {
    let data = &program.defs[def];
    data.name == name
        && matches!(data.module, DefModule::Source(m)
            if program.modules.get(m).is_some_and(|items| items.name.segments() == ["Std", module]))
}

/// Whether `effect` is one that the layer `Process` of `Std.Process` provides and `Platform` does
/// not (`[lib.layers]`): the effects of the handlers that need a process.
fn is_process_effect(program: &Program, effect: DefId) -> bool {
    ["Args", "Stdin", "Stdout", "Stderr"]
        .iter()
        .any(|name| is_std_def(program, effect, "Process", name))
        || is_std_def(program, effect, "Env", "Env")
        || is_std_def(program, effect, "FileSystem", "FileSystem")
        || is_std_def(program, effect, "Tcp", "Tcp")
}

/// Capabilities that do not fit (E4405, `[effect.escape]`).
impl BodyInfer<'_> {
    /// Reports a capability set `missing` that is not contained in `sup` (`[type.rules]`): a
    /// capability that goes into a set fixed outside what made it leaks (E4405); a name or the set
    /// of a parameter is a mismatch of sets.
    fn report_caps(&mut self, origin: &Origin, sup: &Row, missing: &[RowElem]) {
        let span = self.origin_span(origin);
        let mut others = Vec::new();
        for e in missing {
            match e {
                RowElem::Cap(cap) => self.push_leak(cap, span),
                e => others.push(e.clone()),
            }
        }
        if others.is_empty() {
            return;
        }
        let params = match origin {
            Origin::Coerce { def: Some(d), .. } => self.def_params(*d),
            _ => Vec::new(),
        };
        let cons = &self.ty_table.cons;
        self.diags.push(Diagnostic {
            span,
            kind: DiagnosticKind::CapabilitySetMismatch {
                expected: SmolStr::new(sup.display_uses(cons, &params).to_string()),
                found: SmolStr::new(
                    Row::from_elems(others)
                        .display_uses(cons, &params)
                        .to_string(),
                ),
            },
        });
    }

    /// Pushes a set mismatch of a coercion unless the same one is already there. A written type
    /// compared with the declared one both ways ([`crate::infer::InferCtx::unify_exact`]) gives a
    /// pair of constraints, and when neither set contains the other both fail; reported with the
    /// declared set as the expected one, the two are the same diagnostic.
    fn push_coerce_mismatch(&mut self, diag: Diagnostic) {
        if !self.diags.contains(&diag) {
            self.diags.push(diag);
        }
    }

    /// The span a constraint is reported at.
    fn origin_span(&self, origin: &Origin) -> Option<Span> {
        let program = self.program;
        match origin {
            Origin::Coerce { span, .. } => *span,
            Origin::InnerSets { index, .. } => {
                Some(program.exprs[self.inner_sets[*index].body].span)
            }
            Origin::Body(def) | Origin::Closed(def) => fn_parts(program, *def)
                .and_then(|p| p.body)
                .map(|b| program.exprs[b].span)
                .or(program.defs[*def].span),
            Origin::LocalFn(local) => Some(program.locals[*local].span),
            Origin::LayerArg { arg, .. } => Some(program.exprs[*arg].span),
            Origin::HandlerOp { handler, .. }
            | Origin::Release(handler)
            | Origin::MemberInit(handler) => program.defs[*handler].span,
            Origin::HandlerPart | Origin::Lambda | Origin::Instance => None,
        }
    }

    /// E4405 for the capability `cap` at `span`, once per capability: the first place found is
    /// where it leaves.
    pub(super) fn push_leak(&mut self, cap: &CapElem, span: Option<Span>) {
        let program = self.program;
        let span = match cap.id {
            CapId::Skolem(i) => {
                self.leaked_skolems.push(i);
                span.or_else(|| self.skolem_place(i))
            }
            _ => span,
        };
        let (from, made_at) = match cap.id {
            CapId::Item { with, item } => {
                let made_at = match &program.exprs[with].kind {
                    // A handler member opened through the `with`'s handlers: the items.
                    ExprKind::With { handlers, .. } if item == crate::ty::OPENED_IN_INIT => {
                        handlers.first().zip(handlers.last()).map(|(a, b)| Span {
                            module: a.span.module,
                            range: a.span.range.cover(b.span.range),
                        })
                    }
                    ExprKind::With { handlers, .. } => handlers.get(item as usize).map(|i| i.span),
                    _ => None,
                };
                let from = match program.aliased_call(with) {
                    Some(_) => LeakFrom::AliasedCall,
                    None => LeakFrom::With,
                };
                (from, made_at)
            }
            CapId::Named { provider, .. } => match &program.exprs[provider].kind {
                ExprKind::With { handlers, .. } => (
                    LeakFrom::With,
                    handlers
                        .first()
                        .map(|i| i.span)
                        .or(Some(program.exprs[provider].span)),
                ),
                _ => (
                    LeakFrom::Call(self.receiving_callee(provider)),
                    Some(program.exprs[provider].span),
                ),
            },
            CapId::SelfOf(handler) => (LeakFrom::Handler(program.defs[handler].name.clone()), None),
            CapId::Rigid { binder, .. } => (
                LeakFrom::Call(self.receiving_callee(binder)),
                Some(program.exprs[binder].span),
            ),
            CapId::Quant(_) | CapId::Skolem(_) => (LeakFrom::QuantifiedKept, None),
        };
        let name = match cap.id {
            // The set has no name in the source: the effect says what leaves.
            CapId::Quant(_) | CapId::Skolem(_) => program.defs[cap.tag.def].name.clone(),
            _ => cap.name.clone(),
        };
        let kind = DiagnosticKind::CapabilityLeak {
            cap: name,
            from,
            made_at,
        };
        let seen = |d: &Diagnostic| match (&d.kind, &kind) {
            (
                DiagnosticKind::CapabilityLeak {
                    cap: a, made_at: x, ..
                },
                DiagnosticKind::CapabilityLeak {
                    cap: b, made_at: y, ..
                },
            ) => a == b && x == y,
            _ => false,
        };
        if self.diags.iter().any(seen) {
            return;
        }
        self.diags.push(Diagnostic { span, kind });
    }

    /// Whether `e` is a capability that a `with` inside the expression at `span` made.
    fn made_inside(&self, e: &RowElem, span: Option<Span>) -> bool {
        let RowElem::Cap(cap) = e else {
            return false;
        };
        let CapId::Item { with, .. } = cap.id else {
            return false;
        };
        let made = self.program.exprs[with].span;
        span.is_some_and(|s| s.module == made.module && s.range.contains_range(made.range))
    }

    /// The function that the closure `lambda` is passed to (`List.map`), for messages.
    fn receiving_callee(&self, lambda: ExprId) -> SmolStr {
        let program = self.program;
        for (call, args) in self.calls.iter() {
            if !args.contains(&Some(lambda)) {
                continue;
            }
            let callee = match &program.exprs[call].kind {
                ExprKind::Call { callee, .. } => *callee,
                ExprKind::Binary { rhs, .. } => match &program.exprs[*rhs].kind {
                    ExprKind::Call { callee, .. } => *callee,
                    _ => *rhs,
                },
                _ => continue,
            };
            if let ExprKind::Path(Res::Def(def)) = program.exprs[callee].kind {
                return crate::decl::builtin::qualified_name(program, def);
            }
        }
        SmolStr::new("the function")
    }
}

/// Capabilities that leave what made them (E4405, `[effect.escape]`).
impl BodyInfer<'_> {
    /// Once the sets are solved: a set variable made outside the scope of a capability that its
    /// solution has, a capability that a binding put into a type variable made outside its scope
    /// ([`crate::scopes`]), and the value of a `with` body that has a capability of that `with`.
    pub(super) fn check_leaks(&mut self) {
        self.check_task_items();
        self.check_with_values();
        self.check_skolemized();
        for (cap, span) in self.ctx.take_escapes() {
            self.push_leak(&cap, span);
        }
        for (v, row) in self.ctx.solution_entries() {
            let effects = self.ctx.is_effect_var(v);
            // The sets an error tag records (`[type.rules]`).
            let mut in_tags: Vec<CapElem> = Vec::new();
            for t in row.tags() {
                for a in &t.args {
                    if let Ty::Set(SetKind::Caps, r) = a {
                        let r = self.ctx.resolve_row(r);
                        in_tags.extend(r.caps().cloned());
                    }
                }
            }
            for c in row.caps().chain(in_tags.iter()) {
                if effects && matches!(c.id, CapId::Named { .. }) {
                    continue;
                }
                // The set type argument of a built-in handler at an item may have the
                // capabilities of the items before it (`[task.group]`).
                if let CapId::Item { with, item } = c.id
                    && self
                        .item_set_vars
                        .get(&v)
                        .is_some_and(|&(w, i)| w == with && item < i)
                {
                    continue;
                }
                if !self.ctx.may_hold(v, c) {
                    if effects && let CapId::Skolem(i) = c.id {
                        let span = self.ctx.row_var_span(v);
                        self.reused_skolems.push((i, c.clone(), span));
                        continue;
                    }
                    let span = self
                        .cap_provenance
                        .get(&(v, c.id))
                        .copied()
                        .flatten()
                        .or(self.ctx.row_var_span(v));
                    self.push_leak(c, span);
                }
            }
        }
        for (cap, span) in std::mem::take(&mut self.leaving) {
            self.push_leak(&cap, span);
        }
    }

    /// E4405 for each function that was placed at a quantified function type, where it receives a
    /// skolem, and whose R brings the skolem to another use ([`LeakFrom::QuantifiedReuse`]).
    /// Reported where the function was placed, unless the skolem leaves through a value or a leak
    /// is reported there already: that is the cause.
    pub(super) fn report_reused(&mut self) {
        let leaked = std::mem::take(&mut self.leaked_skolems);
        let mut reused = std::mem::take(&mut self.reused_skolems);
        if reused.is_empty() {
            return;
        }
        for entry in self.withs.iter().flat_map(|w| &w.entries) {
            let crate::decl::layer::Supplier::Handler(h) = entry.supplier else {
                continue;
            };
            for c in (self.handler_facts.uses.get(h).into_iter()).flat_map(|row| row.caps()) {
                if let CapId::Skolem(i) = c.id {
                    self.foreign_skolems.entry(i).or_insert(entry.span);
                }
            }
        }
        // Of one skolem, the entry that has a place comes first.
        reused.sort_by_key(|&(i, _, span)| (i, span.is_none()));
        reused.dedup_by_key(|&mut (i, ..)| i);
        for (i, cap, place) in reused {
            let span = self.skolem_place(i).or(place);
            if leaked.contains(&i) {
                // The leak through the value may have been found where nothing has a span.
                for d in &mut self.diags {
                    if let DiagnosticKind::CapabilityLeak {
                        from: LeakFrom::QuantifiedKept,
                        ..
                    } = d.kind
                    {
                        d.span = d.span.or(span);
                    }
                }
                continue;
            }
            let reported = |d: &Diagnostic| {
                d.span == span && matches!(d.kind, DiagnosticKind::CapabilityLeak { .. })
            };
            if span.is_some() && self.diags.iter().any(reported) {
                continue;
            }
            self.diags.push(Diagnostic {
                span,
                kind: DiagnosticKind::CapabilityLeak {
                    cap: self.program.defs[cap.tag.def].name.clone(),
                    from: if self.foreign_skolems.contains_key(&i) {
                        LeakFrom::QuantifiedKept
                    } else {
                        LeakFrom::QuantifiedReuse
                    },
                    made_at: None,
                },
            });
        }
    }

    /// Where the skolem `i` comes from: the reference to the definition whose type has it, or the
    /// function that it was made for.
    fn skolem_place(&self, i: u32) -> Option<Span> {
        self.foreign_skolems
            .get(&i)
            .copied()
            .or_else(|| self.ctx.skolem_span(i))
    }

    /// Reports the set variables whose solutions contain themselves (E3002,
    /// [`DiagnosticKind::InfiniteSet`]).
    ///
    /// A capability in a type argument fixed outside what made it leaves it (`[effect.with]`,
    /// `[effect.escape]`), and so does a capability in its own type argument
    /// (`x.put(|| x.put(..))` with `x: Sink[fn() -> Bool]`). [`Self::check_leaks`] reports that
    /// as the cause, so a set that contains itself only through a capability is not reported
    /// again here.
    pub(super) fn check_infinite_sets(&mut self) {
        let mut vars: Vec<RowVar> = self
            .ctx
            .solution_entries()
            .into_iter()
            .map(|(v, _)| v)
            .collect();
        vars.sort_by_key(|v| v.index());
        for &v in &vars {
            self.ctx.resolve_row(&Row::var(v));
        }
        let cyclic = self.ctx.take_cyclic_rows().into_iter();
        let mut cyclic: Vec<(RowVar, Row)> = cyclic
            .map(|v| (v, self.ctx.resolve_row(&Row::var(v))))
            .collect();
        cyclic.append(&mut self.infinite_sets);
        cyclic.retain(|(v, _)| !self.leaked_items.contains(v));
        cyclic.sort_by_key(|(v, _)| v.index());
        let mut spans: Vec<Option<Span>> = Vec::new();
        for (v, set) in cyclic {
            if !occurs_outside_caps(&set, v) {
                continue;
            }
            // The variables of one cycle are made at the same expressions: one report each.
            let span = self.ctx.row_var_span(v);
            if spans.contains(&span) {
                continue;
            }
            spans.push(span);
            self.diags.push(Diagnostic {
                span,
                kind: DiagnosticKind::InfiniteSet {
                    var: v,
                    set,
                    effects: self.ctx.is_effect_var(v),
                },
            });
        }
        self.ctx.take_cyclic_rows();
    }

    /// The R of the tasks of a group or a background is provided outside its with, and by the
    /// items before it (`[task.group]`): its own capability, that of an item after it, or one of a with
    /// inside its body leaves through the set type argument of the item, and so does the name of the
    /// effect that it provides. Reported at the item, before the same leak is found where the R of
    /// the with flows.
    fn check_task_items(&mut self) {
        let program = self.program;
        let vars: Vec<(crate::ty::RowVar, (ExprId, u32))> =
            self.item_set_vars.iter().map(|(v, w)| (*v, *w)).collect();
        for (v, (with, i)) in vars {
            let ExprKind::With { handlers, .. } = &program.exprs[with].kind else {
                continue;
            };
            let span = handlers.get(i as usize).map(|h| h.span);
            let row = self.ctx.resolve_row(&Row::var(v));
            for c in row.caps() {
                let allowed =
                    matches!(c.id, CapId::Item { with: w, item } if w == with && item < i);
                if !allowed && !self.ctx.may_hold(v, c) {
                    let own =
                        matches!(c.id, CapId::Item { with: w, item } if w == with && item == i);
                    let entered = self.cap_provenance.get(&(v, c.id)).copied().flatten();
                    self.push_leak(c, entered.filter(|_| own).or(span));
                }
            }
            let own = self.group_by_name(with, handlers, i as usize);
            if let Some(t) = row.tags().find(|t| Some(t.def) == own) {
                let cap = CapElem {
                    id: CapId::Item { with, item: i },
                    name: program.defs[t.def].name.clone(),
                    tag: t.clone(),
                };
                self.push_leak(&cap, span);
                self.leaked_items.insert(v);
            }
        }
        // An unnamed group or background with explicit set type arguments
        // (`Tasks[{}, { Tasks[{}, {}] }]()`) has no set variable in `item_set_vars`; check its
        // fixed R for its own effect here too.
        let fixed_with: Vec<(ExprId, u32, Span, DefId, Row)> = self
            .withs
            .iter()
            .flat_map(|w| {
                w.entries.iter().filter_map(|e| {
                    if e.from_layer || !e.named || !self.is_group(e.effect.def) {
                        return None;
                    }
                    let crate::decl::layer::Supplier::Handler(h) = e.supplier else {
                        return None;
                    };
                    let row = self.builtin_handler_sets(h, &e.ty_args, SetKind::Effects)?;
                    if matches!(row.elems(), [RowElem::Var(_)]) {
                        return None;
                    }
                    Some((w.expr, e.origin as u32, e.span, e.effect.def, row))
                })
            })
            .collect();
        for (with, i, span, own, row) in fixed_with {
            let row = self.ctx.resolve_row(&row);
            if let Some(t) = row.tags().find(|t| t.def == own) {
                let cap = CapElem {
                    id: CapId::Item { with, item: i },
                    name: program.defs[t.def].name.clone(),
                    tag: t.clone(),
                };
                self.push_leak(&cap, Some(span));
            }
        }
        // A group or background inside a layer provides its effect by name; check its explicit R
        // once at the layer declaration (`[effect.layer]`, `[task.group]`).
        let fixed_layer: Vec<(Option<Span>, DefId, Row)> = self
            .layer_insts
            .iter()
            .flat_map(|(_, insts)| {
                insts.iter().filter_map(|inst| {
                    let h = inst.handler?;
                    let own = self
                        .sigs
                        .handler_effects(h)
                        .iter()
                        .find(|t| self.is_group(t.def))?
                        .def;
                    let row = self.builtin_handler_sets(h, &inst.args, SetKind::Effects)?;
                    Some((inst.span, own, row))
                })
            })
            .collect();
        for (span, own, row) in fixed_layer {
            let row = self.ctx.resolve_row(&row);
            if let Some(t) = row.tags().find(|t| t.def == own) {
                self.diags.push(Diagnostic {
                    span,
                    kind: DiagnosticKind::CapabilityLeak {
                        cap: program.defs[t.def].name.clone(),
                        from: LeakFrom::With,
                        made_at: span,
                    },
                });
            }
        }
    }

    /// The effect that the group or the background at the item `i` of `with` provides by name.
    fn group_by_name(&self, with: ExprId, items: &[WithItem], i: usize) -> Option<DefId> {
        let insts = self.item_insts(with, items);
        let entries =
            crate::decl::layer::with_entries(self.program, self.sigs, self.ty_table, items, &insts);
        let entry = entries.iter().find(|e| e.origin == i && e.named)?;
        self.is_group(entry.effect.def).then_some(entry.effect.def)
    }

    /// Whether `effect` is that of a group or a background (`[task.group]`, `[task.background]`).
    pub(super) fn is_group(&self, effect: DefId) -> bool {
        ["Tasks", "Spawn"]
            .iter()
            .any(|name| self.program.std_def("Task", name) == Some(effect))
    }

    /// A function placed at a quantified function type does not return what it receives, nor fail
    /// with it (`[type.rules]`): `pressed(same)` with `fn same(t: Ticket) -> Ticket { t }`.
    fn check_skolemized(&mut self) {
        for f in self.ctx.take_skolemized() {
            let mut found = Vec::new();
            caps_of(&self.ctx.resolve(&f.ret), &mut found);
            let fails = self.ctx.resolve_row(&f.fails);
            for a in fails.tags().flat_map(|t| &t.args) {
                caps_of(a, &mut found);
            }
            let leaving = found.into_iter().find_map(|e| match e {
                RowElem::Cap(c) if matches!(c.id, CapId::Skolem(i) if f.skolems.contains(&i)) => {
                    Some(c)
                }
                _ => None,
            });
            let Some(cap) = leaving else {
                continue;
            };
            let diag = Diagnostic {
                span: f.span,
                kind: DiagnosticKind::CapabilityLeak {
                    // The set has no name in the source: the effect says what leaves.
                    cap: self.program.defs[cap.tag.def].name.clone(),
                    from: LeakFrom::Quantified,
                    made_at: None,
                },
            };
            if !self.diags.contains(&diag) {
                self.diags.push(diag);
            }
        }
    }

    /// The value of a `with` body cannot have a capability that the `with` made, nor the name of
    /// an effect that it provides by name, in its type; neither can the E (the capabilities an
    /// error records) or the R of the `with` (`[effect.escape]`).
    fn check_with_values(&mut self) {
        let program = self.program;
        let withs: Vec<ExprId> = self.withs.iter().map(|w| w.expr).collect();
        for with in withs {
            let ExprKind::With { handlers, body } = &program.exprs[with].kind else {
                continue;
            };
            let Some(ty) = self.exprs.get(*body).cloned() else {
                continue;
            };
            let ty = self.ctx.resolve(&ty);
            let insts = self.item_insts(with, handlers);
            let provides: Vec<Tag> = crate::decl::layer::with_entries(
                program,
                self.sigs,
                self.ty_table,
                handlers,
                &insts,
            )
            .into_iter()
            .filter(|e| e.named)
            .map(|e| e.effect.map_args(|a| self.ctx.resolve(a)))
            .collect();
            let mut found = Vec::new();
            caps_of(&ty, &mut found);
            // The E of the `with`: the capabilities an error records (`[type.rules]`).
            if let Some(row) = self.expr_rows.get(with).cloned() {
                let row = self.ctx.resolve_row(&row);
                for t in row.tags() {
                    for a in &t.args {
                        caps_of(a, &mut found);
                    }
                }
            }
            // The R of the `with`: the type arguments of its effects (`State[use Logger]`).
            if let Some(row) = self.expr_effects.get(with).cloned() {
                let row = self.ctx.resolve_row(&row);
                for t in row.tags() {
                    for a in &t.args {
                        caps_of(a, &mut found);
                    }
                }
                found.extend(row.caps().cloned().map(RowElem::Cap));
            }
            let span = Some(tail_span(program, *body));
            for e in found {
                match e {
                    RowElem::Cap(c) => {
                        let own = match c.id {
                            CapId::Item { with: w, .. } => w == with,
                            CapId::Named { provider, .. } => provider == with,
                            _ => false,
                        };
                        if own {
                            self.push_leak(&c, span);
                        }
                    }
                    RowElem::Tag(t) if provides.iter().any(|p| p.def == t.def) => {
                        let cap = CapElem {
                            id: CapId::Named {
                                provider: with,
                                effect: t.def,
                            },
                            name: program.defs[t.def].name.clone(),
                            tag: t,
                        };
                        self.push_leak(&cap, span);
                    }
                    _ => {}
                }
            }
        }
    }
}

/// The elements of the capability sets in `ty`, and the capabilities in the R of its function
/// types.
fn caps_of(ty: &Ty, out: &mut Vec<RowElem>) {
    match ty {
        Ty::Cap(_, caps) | Ty::Set(SetKind::Caps, caps) => out.extend(caps.elems().iter().cloned()),
        Ty::Fn(f) => out.extend(f.uses.caps().cloned().map(RowElem::Cap)),
        _ => {}
    }
    ty.for_each_child(|child| caps_of(child, out));
}

/// The last expression of a body: where its value comes from.
fn tail_span(program: &Program, body: ExprId) -> Span {
    match &program.exprs[body].kind {
        ExprKind::Block(block) => match block.tail {
            Some(tail) => tail_span(program, tail),
            None => program.exprs[body].span,
        },
        _ => program.exprs[body].span,
    }
}

/// The name of the module whose External is among `elems` (`[effect.external]`), for the help of
/// E4301 and E4301.
fn external_module(program: &emela_resolve::hir::Program, elems: &[RowElem]) -> Option<SmolStr> {
    elems.iter().find_map(|e| match e {
        RowElem::Tag(t) => program
            .external_module(t.def)
            .map(|m| SmolStr::new(program.modules[m].name.to_string())),
        _ => None,
    })
}

/// The effects of `row` that its element `e` is compared with ([`BodyInfer::contains_elem`]) if it is
/// in there with other type arguments.
fn same_effects<'a>(row: &'a Row, e: &RowElem) -> Vec<&'a Tag> {
    let named = (row.caps())
        .filter(|c| matches!(e, RowElem::Tag(_)) && matches!(c.id, CapId::Named { .. }))
        .map(|c| &c.tag);
    let def = e.effect_tag().map(|t| t.def);
    (row.tags().chain(named))
        .filter(|t| Some(t.def) == def)
        .collect()
}

/// Whether the set variable `v` occurs in `row` other than inside a capability (`RowElem::Cap`,
/// `Ty::Cap`) ([`BodyInfer::check_infinite_sets`]).
fn occurs_outside_caps(row: &Row, v: RowVar) -> bool {
    row.elems().iter().any(|e| match e {
        RowElem::Var(w) => *w == v,
        RowElem::Of(ty) => ty_occurs_outside_caps(ty, v),
        RowElem::Tag(t) => t.args.iter().any(|a| ty_occurs_outside_caps(a, v)),
        RowElem::Cap(_) | RowElem::Bound(_) => false,
    })
}

fn ty_occurs_outside_caps(ty: &Ty, v: RowVar) -> bool {
    match ty {
        Ty::Cap(..) => false,
        Ty::Fn(f) => {
            f.params.iter().any(|p| ty_occurs_outside_caps(p, v))
                || ty_occurs_outside_caps(&f.ret, v)
                || occurs_outside_caps(&f.fails, v)
                || occurs_outside_caps(&f.uses, v)
        }
        Ty::Set(_, row) => occurs_outside_caps(row, v),
        ty => {
            let mut found = false;
            ty.for_each_child(|child| found = found || ty_occurs_outside_caps(child, v));
            found
        }
    }
}

#[cfg(test)]
mod tests;
