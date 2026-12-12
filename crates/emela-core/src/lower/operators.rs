//! Postfix `!` and `?` (Experimental `option-error-operators`, `[error.escape]`): each is lowered
//! to the `match` and `fail`, or the `escape`, that it stands for. Nothing of them is left for the
//! targets.

use emela_resolve::hir::{DefId, ExprId, Res, Span};
use emela_types::{Prim, Ty};

use crate::ir::{Arm, Expr, Lit, Pat, TypeId};

use super::Lowerer;

impl<'a> Lowerer<'a> {
    /// The constructor of `def`, a constructor of the Prelude (`Ok`) or an error of the core.
    fn ctor_of(&self, def: Option<DefId>) -> Option<crate::ir::CtorRef> {
        self.ctors.get(def?).copied()
    }

    /// `e!`: `Some(v) -> v`, `None -> fail Option.Missing`; `Ok(v) -> v`, `Err(e) -> fail e`;
    /// `True -> ()`, `False -> fail Bool.Unmet`. On `Never`, `e` itself.
    pub(super) fn divert(&mut self, operand: ExprId, span: Span) -> Expr {
        let hir = self.hir;
        let absence = hir.absence_errors();
        let ty = self.expr_ty(operand).clone();
        let scrutinee = self.expr(operand);
        let arms = match &ty {
            Ty::Named(_, args) if self.is_prelude(&ty, "Option") => {
                let (Some(some), Some(none), Some(missing)) = (
                    self.ctor_of(hir.prelude_def("Some")),
                    self.ctor_of(hir.prelude_def("None")),
                    self.ctor_of(absence.missing),
                ) else {
                    return self.unsupported("postfix `!` without the core", span);
                };
                let a = self.ty(&args[0]);
                let v = self.module.local("v", a);
                self.note_failure_shown(absence.missing);
                vec![
                    arm(
                        Pat::Ctor {
                            ctor: some,
                            fields: vec![Pat::Bind(v)],
                        },
                        Expr::Var(v),
                    ),
                    arm(
                        Pat::Ctor {
                            ctor: none,
                            fields: Vec::new(),
                        },
                        fail_ctor(missing),
                    ),
                ]
            }
            Ty::Named(_, args) if self.is_prelude(&ty, "Result") => {
                let (Some(ok), Some(err)) = (
                    self.ctor_of(hir.prelude_def("Ok")),
                    self.ctor_of(hir.prelude_def("Err")),
                ) else {
                    return self.unsupported("postfix `!` without the core", span);
                };
                let a = self.ty(&args[0]);
                let e_ty = self.ty(&args[1]);
                if let Ty::Named(con, _) = &args[1] {
                    self.note_failure_shown(Some(self.types.ty_table.def(*con)));
                }
                let v = self.module.local("v", a);
                let e = self.module.local("e", e_ty);
                vec![
                    arm(
                        Pat::Ctor {
                            ctor: ok,
                            fields: vec![Pat::Bind(v)],
                        },
                        Expr::Var(v),
                    ),
                    arm(
                        Pat::Ctor {
                            ctor: err,
                            fields: vec![Pat::Bind(e)],
                        },
                        Expr::Fail(Box::new(Expr::Var(e))),
                    ),
                ]
            }
            Ty::Prim(Prim::Bool) => {
                let Some(unmet) = self.ctor_of(absence.unmet) else {
                    return self.unsupported("postfix `!` without the core", span);
                };
                self.note_failure_shown(absence.unmet);
                vec![
                    arm(Pat::Lit(Lit::Bool(true)), Expr::Lit(Lit::Unit)),
                    arm(Pat::Lit(Lit::Bool(false)), fail_ctor(unmet)),
                ]
            }
            _ => return scrutinee,
        };
        Expr::Match {
            scrutinee: Box::new(scrutinee),
            arms,
        }
    }

    /// `e?T?`: `Ok(e) escape { T(..) -> Err(T(..)) }`. `e?`: `Some(e) escape { Option.Missing ->
    /// None }`, or `{ e; True } escape { Bool.Unmet -> False }`, as the type the checker gave it
    /// says.
    pub(super) fn rejoin(
        &mut self,
        id: ExprId,
        operand: ExprId,
        error: Option<&(Res, Span)>,
        span: Span,
    ) -> Expr {
        let hir = self.hir;
        let absence = hir.absence_errors();
        let value_ty = self.expr_ty(operand).clone();
        let a = self.ty(&value_ty);
        let (body, arm_) = match error {
            Some((Res::Def(t), _)) => {
                let (Some(ok), Some(err), Some(caught)) = (
                    self.ctor_of(hir.prelude_def("Ok")),
                    self.ctor_of(hir.prelude_def("Err")),
                    self.ctor_of(Some(*t)),
                ) else {
                    return self.unsupported("postfix `?T?` without the core", span);
                };
                let t_ty = match self.types.ty_table.self_ty(*t) {
                    Some(ty) => self.ty(&ty),
                    None => return self.unsupported("postfix `?T?` on this error", span),
                };
                let field_tys: Vec<TypeId> = self.module.variant(caught).tys.clone();
                let fields: Vec<_> = field_tys
                    .iter()
                    .map(|&ty| self.module.local("f", ty))
                    .collect();
                let value = Expr::Ctor {
                    ctor: caught,
                    ty_args: Vec::new(),
                    args: fields.iter().map(|&f| Expr::Var(f)).collect(),
                };
                let body = Expr::Ctor {
                    ctor: ok,
                    ty_args: vec![a, t_ty],
                    args: vec![self.expr(operand)],
                };
                let caught = arm(
                    Pat::Ctor {
                        ctor: caught,
                        fields: fields.into_iter().map(Pat::Bind).collect(),
                    },
                    Expr::Ctor {
                        ctor: err,
                        ty_args: vec![a, t_ty],
                        args: vec![value],
                    },
                );
                (body, caught)
            }
            Some(_) => return self.unsupported("postfix `?T?` on this name", span),
            None if matches!(self.expr_ty(id), Ty::Prim(Prim::Bool)) => {
                let Some(unmet) = self.ctor_of(absence.unmet) else {
                    return self.unsupported("postfix `?` without the core", span);
                };
                let done = self.module.local("done", a);
                let body = Expr::Let {
                    var: done,
                    value: Box::new(self.expr(operand)),
                    body: Box::new(Expr::Lit(Lit::Bool(true))),
                };
                let caught = arm(
                    Pat::Ctor {
                        ctor: unmet,
                        fields: Vec::new(),
                    },
                    Expr::Lit(Lit::Bool(false)),
                );
                (body, caught)
            }
            None => {
                let (Some(some), Some(none), Some(missing)) = (
                    self.ctor_of(hir.prelude_def("Some")),
                    self.ctor_of(hir.prelude_def("None")),
                    self.ctor_of(absence.missing),
                ) else {
                    return self.unsupported("postfix `?` without the core", span);
                };
                let body = Expr::Ctor {
                    ctor: some,
                    ty_args: vec![a],
                    args: vec![self.expr(operand)],
                };
                let caught = arm(
                    Pat::Ctor {
                        ctor: missing,
                        fields: Vec::new(),
                    },
                    Expr::Ctor {
                        ctor: none,
                        ty_args: vec![a],
                        args: Vec::new(),
                    },
                );
                (body, caught)
            }
        };
        Expr::Escape {
            body: Box::new(body),
            arms: vec![arm_],
        }
    }

    /// Whether `ty` is the Prelude's type `name`.
    fn is_prelude(&self, ty: &Ty, name: &str) -> bool {
        match ty {
            Ty::Named(con, _) => self.hir.prelude_def(name) == Some(self.types.ty_table.def(*con)),
            _ => false,
        }
    }
}

fn arm(pat: Pat, body: Expr) -> Arm {
    Arm {
        pat,
        guard: None,
        body,
    }
}

/// `fail C` for an error `C` without fields.
fn fail_ctor(ctor: crate::ir::CtorRef) -> Expr {
    Expr::Fail(Box::new(Expr::Ctor {
        ctor,
        ty_args: Vec::new(),
        args: Vec::new(),
    }))
}
