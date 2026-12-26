//! Postfix `!` and `?` (Experimental `option-error-operators`, `[error.escape]`,
//! `[type.rules]`).
//!
//! - `e!` diverts the absence held by an Option or a Result into `fails`. Its type comes from
//!   the type of `e`. When that is still a type variable where `e!` is inferred, the result is a
//!   fresh type variable, decided once the definition's types are inferred
//!   ([`BodyInfer::finish_diverts`]).
//! - `e?T?` is `Result[A, T]`, and `e?` is `Option[A]`, both known from the type `A` of `e`.
//!   Whether `e?` catches anything is known only once E is solved after the types of the whole
//!   group are inferred (`body/errors.rs`), and is checked then ([`BodyInfer::check_rejoins`]).

use emela_resolve::hir::{ExprId, ExprKind, Res, Span};
use smol_str::SmolStr;

use super::BodyInfer;
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::ty::{Row, RowElem, Ty};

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
}

impl BodyInfer<'_> {
    /// `Option[A]`.
    fn option_of(&self, a: Ty) -> Ty {
        match self.option_con() {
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

    /// What `e!` adds to the E of `e`: `Option.Missing` or the error of a Result; nothing for
    /// `Never` (`[type.rules]`).
    pub(super) fn divert_row(&mut self, operand: ExprId) -> Row {
        let ty = self.exprs.get(operand).cloned().unwrap_or(Ty::Error);
        match self.ctx.resolve(&ty) {
            Ty::Named(con, _) if Some(con) == self.option_con() => self
                .program
                .option_missing()
                .map(Row::tag)
                .unwrap_or_default(),
            Ty::Named(con, args) if Some(con) == self.result_con() => match args.get(1) {
                Some(e) => Row::from_elems([RowElem::Of(e.clone())]),
                None => Row::empty(),
            },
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
                self.rejoins.push(Rejoin { expr, operand });
                self.option_of(value)
            }
        }
    }

    /// Checks each `e?` against the solved E of `e` (`[type.rules]`): `Option.Missing` is a
    /// concrete tag of it (otherwise E3205). An `e?` with E3205 keeps the type `Option[A]` it was
    /// given where it was inferred, so where the context expects another type, E3001 is reported
    /// there too.
    pub(super) fn check_rejoins(&mut self) {
        let missing = self.program.option_missing();
        for r in std::mem::take(&mut self.rejoins) {
            let row = self.expr_rows.get(r.operand).cloned().unwrap_or_default();
            let row = self.ctx.resolve_row(&row);
            if row.tags().any(|t| Some(t.def) == missing) {
                continue;
            }
            // A `break` in the operand is no error (`[fn.loop]`).
            let break_ = self.program.std_def("Generator", "Break");
            let errors = row
                .tags()
                .filter(|t| Some(t.def) != break_)
                .map(|t| {
                    self.ty_table
                        .cons
                        .tag_name(t.def)
                        .cloned()
                        .unwrap_or_else(|| self.program.defs[t.def].name.clone())
                })
                .collect::<Vec<SmolStr>>();
            self.diags.push(Diagnostic {
                span: Some(self.program.exprs[r.expr].span),
                kind: DiagnosticKind::RejoinNothing { errors },
            });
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
