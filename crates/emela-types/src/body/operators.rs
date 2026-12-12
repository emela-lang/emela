//! Postfix `!` and `?` (Experimental `option-error-operators`, `[error.escape]`,
//! `[type.rules]`).
//!
//! - `e!` diverts the absence held by an Option, a Result or a Bool into `fails`. Its type comes
//!   from the type of `e`. When that is still a type variable where `e!` is inferred, the result
//!   is a fresh type variable, decided once the definition's types are inferred
//!   ([`BodyInfer::finish_diverts`]).
//! - `e?T?` is `Result[A, T]`, known from the name alone.
//! - `e?` is `Option[A]` or `Bool`, depending on which of `Option.Missing` and `Bool.Unmet` is a
//!   concrete tag of the E of `e`. E is solved only after the types of the whole group are
//!   inferred (`body/errors.rs`), so the result is decided early only when the absence errors
//!   that the operand certainly raises can already be seen ([`BodyInfer::absence_seen`]): its
//!   own `!`, `fail` of one of them, or a call whose function type names one. Otherwise the
//!   result is a fresh type variable, unified once E is solved ([`BodyInfer::check_rejoins`]).
//!   Either way the solved E decides what is reported. An expression that needs the type of a
//!   deferred `e?` before that (a field or a method call on it) cannot see it yet: this is an
//!   approximation of `[type.rules]`, which a type annotation works around.

use emela_resolve::hir::{DefId, ExprId, ExprKind, Res, Span, Stmt};
use smol_str::SmolStr;

use super::BodyInfer;
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::ty::{Prim, Row, RowElem, Ty};

/// A postfix `!` whose operand's type was a type variable where it was inferred.
pub(super) struct PendingDivert {
    pub(super) expr: ExprId,
    pub(super) operand: ExprId,
    /// The type `e!` was given: a fresh type variable.
    pub(super) result: Ty,
}

/// A postfix `?` (`e?`), checked once the error sets are solved.
pub(super) struct Rejoin {
    pub(super) expr: ExprId,
    pub(super) operand: ExprId,
    /// The type of the operand (the `A` of `Option[A]`).
    pub(super) value: Ty,
    /// The type `e?` was given: `Option[A]`, `Bool`, or a fresh type variable.
    pub(super) result: Ty,
}

/// Which of the absence errors an operand certainly raises ([`BodyInfer::absence_seen`]).
#[derive(Default, Clone, Copy)]
struct Seen {
    missing: bool,
    unmet: bool,
}

impl BodyInfer<'_> {
    /// `Option[A]`.
    fn option_of(&self, a: Ty) -> Ty {
        match self
            .program
            .prelude_def("Option")
            .and_then(|d| self.ty_table.con(d))
        {
            Some(con) => Ty::named(con, [a]),
            None => Ty::Error,
        }
    }

    /// `Result[A, E]`.
    fn result_of(&self, a: Ty, e: Ty) -> Ty {
        match self.result_con() {
            Some(con) => Ty::named(con, [a, e]),
            None => Ty::Error,
        }
    }

    fn result_con(&self) -> Option<crate::ty::TyConId> {
        self.program
            .prelude_def("Result")
            .and_then(|d| self.ty_table.con(d))
    }

    fn option_con(&self) -> Option<crate::ty::TyConId> {
        self.program
            .prelude_def("Option")
            .and_then(|d| self.ty_table.con(d))
    }

    /// The type of `e!` for an operand of type `ty` (resolved at its head), or `None` when `!`
    /// does not apply to it (`[type.rules]`).
    fn divert_result(&self, ty: &Ty) -> Option<Ty> {
        match ty {
            Ty::Named(con, args)
                if Some(*con) == self.option_con() || Some(*con) == self.result_con() =>
            {
                args.first().cloned()
            }
            Ty::Prim(Prim::Bool) => Some(Ty::UNIT),
            Ty::Never => Some(Ty::Never),
            Ty::Error => Some(Ty::Error),
            _ => None,
        }
    }

    /// `e!` (`[type.rules]`).
    pub(super) fn infer_divert(&mut self, expr: ExprId, operand: ExprId) -> Ty {
        let ty = self.infer_expr(operand);
        let ty = self.ctx.shallow_resolve(&ty);
        if let Some(result) = self.divert_result(&ty) {
            return result;
        }
        if let Ty::Var(_) = ty {
            let result = self.ctx.new_var();
            self.pending_diverts.push(PendingDivert {
                expr,
                operand,
                result: result.clone(),
            });
            return result;
        }
        let found = self.ctx.resolve(&ty);
        self.diags.push(Diagnostic {
            span: Some(self.program.exprs[expr].span),
            kind: DiagnosticKind::DivertOperand { found },
        });
        Ty::Error
    }

    /// Decides the postfix `!` whose operand's type was not known where they were inferred. An
    /// operand whose type is still not determined is E3204 (`[type.rules]`).
    pub(super) fn finish_diverts(&mut self) {
        for d in std::mem::take(&mut self.pending_diverts) {
            let ty = self.exprs.get(d.operand).cloned().unwrap_or(Ty::Error);
            let ty = self.ctx.shallow_resolve(&ty);
            let span = self.program.exprs[d.expr].span;
            let result = match self.divert_result(&ty) {
                Some(result) => result,
                None => {
                    let found = self.ctx.resolve(&ty);
                    self.diags.push(Diagnostic {
                        span: Some(span),
                        kind: DiagnosticKind::DivertOperand { found },
                    });
                    Ty::Error
                }
            };
            self.coerce_at(span, &d.result, &result);
        }
    }

    /// What `e!` adds to the E of `e`: `Option.Missing`, the error of a Result, or `Bool.Unmet`;
    /// nothing for `Never` (`[type.rules]`).
    pub(super) fn divert_row(&mut self, operand: ExprId) -> Row {
        let ty = self.exprs.get(operand).cloned().unwrap_or(Ty::Error);
        let absence = self.program.absence_errors();
        match self.ctx.resolve(&ty) {
            Ty::Named(con, _) if Some(con) == self.option_con() => {
                absence.missing.map(Row::tag).unwrap_or_default()
            }
            Ty::Named(con, args) if Some(con) == self.result_con() => match args.get(1) {
                Some(e) => Row::from_elems([RowElem::Of(e.clone())]),
                None => Row::empty(),
            },
            Ty::Prim(Prim::Bool) => absence.unmet.map(Row::tag).unwrap_or_default(),
            _ => Row::empty(),
        }
    }

    /// `e?T?` and `e?` (`[type.rules]`).
    pub(super) fn infer_rejoin(
        &mut self,
        expr: ExprId,
        operand: ExprId,
        error: Option<&(Res, Span)>,
    ) -> Ty {
        let value = self.infer_expr(operand);
        match error {
            Some((Res::Def(t), _)) => {
                let t = self.ty_table.self_ty(*t).unwrap_or(Ty::Error);
                self.result_of(value, t)
            }
            // Not an error type (E2106).
            Some(_) => Ty::Error,
            None => {
                let mut seen = Seen::default();
                self.absence_seen(operand, &mut seen);
                let result = match (seen.missing, seen.unmet) {
                    (true, false) => self.option_of(value.clone()),
                    (false, true) => Ty::BOOL,
                    _ => self.ctx.new_var(),
                };
                self.rejoins.push(Rejoin {
                    expr,
                    operand,
                    value,
                    result: result.clone(),
                });
                result
            }
        }
    }

    /// Notes which of `Option.Missing` and `Bool.Unmet` the expression certainly raises, from
    /// what is known while its types are inferred: a postfix `!` on an Option or a Bool, `fail`
    /// of one of them, the E of a function type that is called. The E of anonymous functions and
    /// local fns is not raised where they are made, and what an `escape` or a `?` inside catches
    /// is not followed. It never notes an error that the solved E does not have, so a result
    /// decided from it is checked, not changed, by [`Self::check_rejoins`].
    fn absence_seen(&mut self, expr: ExprId, seen: &mut Seen) {
        let program = self.program;
        let absence = program.absence_errors();
        let note = |def: DefId, seen: &mut Seen| {
            seen.missing |= absence.missing == Some(def);
            seen.unmet |= absence.unmet == Some(def);
        };
        match &program.exprs[expr].kind {
            ExprKind::Lambda { .. } | ExprKind::Rejoin { .. } => {}
            ExprKind::Escape { arms, .. } => {
                for arm in arms {
                    if let Some(guard) = arm.guard {
                        self.absence_seen(guard, seen);
                    }
                    self.absence_seen(arm.body, seen);
                }
            }
            ExprKind::Block(block) => {
                for stmt in &block.stmts {
                    match stmt {
                        Stmt::Let { value, .. } => self.absence_seen(*value, seen),
                        Stmt::Expr(e) => self.absence_seen(*e, seen),
                        Stmt::LocalFn(_) => {}
                    }
                }
                if let Some(tail) = block.tail {
                    self.absence_seen(tail, seen);
                }
            }
            kind => {
                for child in program.child_exprs(expr) {
                    self.absence_seen(child, seen);
                }
                match kind {
                    ExprKind::Divert(operand) => {
                        let ty = self.exprs.get(*operand).cloned().unwrap_or(Ty::Error);
                        match self.ctx.resolve(&ty) {
                            Ty::Named(con, _) if Some(con) == self.option_con() => {
                                seen.missing = true;
                            }
                            Ty::Prim(Prim::Bool) => seen.unmet = true,
                            Ty::Named(con, args) if Some(con) == self.result_con() => {
                                if let Some(Ty::Named(e, _)) = args.get(1)
                                    && let Some(def) = self.ctx.error_tag(*e)
                                {
                                    note(def, seen);
                                }
                            }
                            _ => {}
                        }
                    }
                    ExprKind::Fail(inner) => {
                        let ty = self.exprs.get(*inner).cloned().unwrap_or(Ty::Error);
                        if let Ty::Named(e, _) = self.ctx.resolve(&ty)
                            && let Some(def) = self.ctx.error_tag(e)
                        {
                            note(def, seen);
                        }
                    }
                    ExprKind::Call { callee, .. } => {
                        for def in self.called_fails(*callee) {
                            note(def, seen);
                        }
                    }
                    ExprKind::Binary {
                        op: emela_resolve::hir::BinaryOp::Pipe,
                        rhs,
                        ..
                    } => {
                        // `x |> f(a)` calls `f`, and `x |> f` calls `f` (`[fn.pipe]`).
                        let callee = match &program.exprs[*rhs].kind {
                            ExprKind::Call { callee, .. } => *callee,
                            _ => *rhs,
                        };
                        for def in self.called_fails(callee) {
                            note(def, seen);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// The error tags named in the E of the function type of `callee`, as far as it is known.
    fn called_fails(&mut self, callee: ExprId) -> Vec<DefId> {
        let ty = self.exprs.get(callee).cloned().unwrap_or(Ty::Error);
        let Ty::Fn(f) = self.ctx.resolve(&ty) else {
            return Vec::new();
        };
        self.ctx
            .resolve_row(&f.fails)
            .tags()
            .map(|t| t.def)
            .collect()
    }

    /// Checks each `e?` against the solved E of `e` (`[type.rules]`): exactly one of
    /// `Option.Missing` and `Bool.Unmet` is a concrete tag of it (E3205 for neither, E3206 for
    /// both), and the operand of one that catches `Bool.Unmet` has type `()` or `Never` (E3207).
    /// The result is unified with `Option[A]` or `Bool`.
    pub(super) fn check_rejoins(&mut self) {
        let absence = self.program.absence_errors();
        for r in std::mem::take(&mut self.rejoins) {
            let span = self.program.exprs[r.expr].span;
            let row = self.expr_rows.get(r.operand).cloned().unwrap_or_default();
            let row = self.ctx.resolve_row(&row);
            let missing = row.tags().any(|t| Some(t.def) == absence.missing);
            let unmet = row.tags().any(|t| Some(t.def) == absence.unmet);
            let actual = match (missing, unmet) {
                (true, false) => self.option_of(r.value.clone()),
                (false, true) => {
                    let value = self.ctx.shallow_resolve(&r.value);
                    match value {
                        Ty::Prim(Prim::Unit) | Ty::Never | Ty::Error => {}
                        // Nothing else decides it: the operand ends in `()`.
                        Ty::Var(_) => self.coerce_at(span, &Ty::UNIT, &value),
                        _ => {
                            let found = self.ctx.resolve(&value);
                            self.diags.push(Diagnostic {
                                span: Some(span),
                                kind: DiagnosticKind::RejoinUnmetValue { found },
                            });
                        }
                    }
                    Ty::BOOL
                }
                (false, false) => {
                    let errors = row
                        .tags()
                        .map(|t| {
                            self.ty_table
                                .cons
                                .tag_name(t.def)
                                .cloned()
                                .unwrap_or_else(|| self.program.defs[t.def].name.clone())
                        })
                        .collect::<Vec<SmolStr>>();
                    self.diags.push(Diagnostic {
                        span: Some(span),
                        kind: DiagnosticKind::RejoinNothing { errors },
                    });
                    Ty::Error
                }
                (true, true) => {
                    self.diags.push(Diagnostic {
                        span: Some(span),
                        kind: DiagnosticKind::RejoinAmbiguous,
                    });
                    Ty::Error
                }
            };
            self.coerce_at(span, &r.result, &actual);
        }
    }

    /// E3202 at a call that instantiates a type parameter written as the second type argument
    /// of `Result` in the callee's signature with a type that is not an error (`[error.fail]`,
    /// `[api.result]`): `Err(5)`, or `mk(1)` for `fn mk[E](x: Int) -> Result[Int, E]`. A type
    /// written as `Result[Int, String]` is reported where it is written instead
    /// (`decl/lower.rs`).
    pub(super) fn check_result_errors(&mut self) {
        let Some(result) = self.result_con() else {
            return;
        };
        let program = self.program;
        let calls: Vec<(ExprId, ExprId)> = self
            .exprs
            .iter()
            .filter_map(|(expr, _)| match &program.exprs[expr].kind {
                ExprKind::Call { callee, .. } => Some((expr, *callee)),
                ExprKind::Binary {
                    op: emela_resolve::hir::BinaryOp::Pipe,
                    rhs,
                    ..
                } => match &program.exprs[*rhs].kind {
                    ExprKind::Call { callee, .. } => Some((expr, *callee)),
                    _ => Some((expr, *rhs)),
                },
                _ => None,
            })
            .collect();
        for (call, callee) in calls {
            let ExprKind::Path(Res::Def(def)) = program.exprs[callee].kind else {
                continue;
            };
            let (Some(sig), Some(args)) = (self.sigs.get(def), self.type_args.get(callee)) else {
                continue;
            };
            let mut params = Vec::new();
            sig.scheme.ty.visit(&mut |t| {
                if let Ty::Named(con, a) = t
                    && *con == result
                    && let Some(Ty::Bound(i)) = a.get(1)
                {
                    params.push(*i as usize);
                }
            });
            let args = args.clone();
            for i in params {
                let Some(arg) = args.get(i) else { continue };
                let arg = self.ctx.resolve(arg);
                if !self.may_be_error(&arg) {
                    self.diags.push(Diagnostic {
                        span: Some(program.exprs[call].span),
                        kind: DiagnosticKind::ResultNotError { found: arg },
                    });
                    break;
                }
            }
        }
    }

    /// Whether `ty` can stand for one error type: an error type, a type parameter, a type
    /// variable, or a broken type.
    pub(super) fn may_be_error(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Named(con, _) => self.ctx.error_tag(*con).is_some(),
            Ty::Bound(_) | Ty::Var(_) | Ty::Never | Ty::Error => true,
            _ => false,
        }
    }
}
