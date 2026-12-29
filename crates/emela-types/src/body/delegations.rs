//! Fns of impls and handlers written `fn name by e` (`[trait.impl]`, `[effect.handler]`).
//!
//! The body is one call with e as the callee ([`Program::delegations`]), in one of three forms:
//!
//! - a method reference: e is `recv.f`, where the method call `recv.f(...)` finds a function. It
//!   is that method call, without `self` as an argument.
//! - an operation: e is `x.op`, where x is a capability value. It is the operation call.
//! - a function value: any other e. It is a call of the value of e, whose type is checked against
//!   the function type of the declaration.
//!
//! E and R then flow as for any call, and the checks of the body apply to them. So the function
//! type that a function value is checked against leaves both open: an error or an effect beyond the
//! declaration is reported once, where the body raises it.
//!
//! [`Program::delegations`]: emela_resolve::hir::Program::delegations

use emela_resolve::hir::{Arg, Delegation, ExprId, ExprKind, LocalId, LocalKind, Res, Span};
use smol_str::SmolStr;

use super::{BodyInfer, methods};
use crate::FnTy;
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::ty::{Row, Ty};

impl BodyInfer<'_> {
    /// Infers the body `expr` of an fn written `by e`, with e as `callee`, and the parameters of
    /// the declaration as `args`. The type of the declaration is in `delegated`; without it (the
    /// declaration is reported) only the receiver or the value is inferred.
    pub(super) fn infer_delegation(
        &mut self,
        expr: ExprId,
        delegation: Delegation,
        callee: ExprId,
        args: &[Arg],
        span: Span,
    ) -> Ty {
        let program = self.program;
        let declared = self.delegated.remove(&expr);
        // A trait function without `self` gives e none to use, whatever the form is.
        if let Some(local) = delegation.self_local
            && !delegation.takes_self
        {
            self.set_local(local, Ty::Error);
            if declared.is_some() {
                self.report_delegated_self(callee, local, args);
            }
        }
        let callee_ty = if let ExprKind::Field { base, name } = &program.exprs[callee].kind {
            let base_ty = self.infer_expr(*base);
            if declared.is_none() {
                self.exprs.insert(callee, Ty::Error);
                return Ty::Error;
            }
            match self.infer_dot(callee, *base, &base_ty, name, true) {
                methods::Dot::Method(def) => {
                    let args = &args[usize::from(delegation.takes_self)..];
                    return self
                        .infer_method_call(expr, callee, *base, &base_ty, def, name, args, span);
                }
                methods::Dot::Value(ty) => {
                    self.exprs.insert(callee, ty.clone());
                    Some(ty)
                }
            }
        } else {
            None
        };
        let Some(declared) = declared else {
            self.infer_expr(callee);
            return Ty::Error;
        };
        // An error about `recv.f` is reported; `self` in it could be that of a method reference.
        if let Some(ty) = &callee_ty
            && matches!(*self.ctx.shallow_resolve(ty), Ty::Error)
        {
            return Ty::Error;
        }
        // An anonymous function still needs the expected type of its parameters.
        if let Some(local) = delegation.self_local
            && delegation.takes_self
            && self.report_delegated_self(callee, local, args)
            && !matches!(program.exprs[callee].kind, ExprKind::Lambda { .. })
        {
            if callee_ty.is_none() {
                self.infer_expr(callee);
            }
            return Ty::Error;
        }
        if self.ops.get(callee).is_some()
            && let Some(ty) = &callee_ty
        {
            return self.infer_value_call(expr, callee, ty.clone(), None, None, args, span);
        }

        let FnTy { params, ret, .. } = declared;
        let expected = Ty::func_sets(
            params,
            ret.clone(),
            Row::var(self.ctx.new_row_var()),
            Row::var(self.ctx.new_row_var()),
        );
        let callee_ty = match (callee_ty, &program.exprs[callee].kind) {
            (Some(ty), _) => Some(ty),
            // These take the expected type inside, and have it.
            (
                None,
                ExprKind::Block(_)
                | ExprKind::If { .. }
                | ExprKind::Match { .. }
                | ExprKind::Lambda { .. }
                | ExprKind::With { .. },
            ) => {
                self.check_expr(callee, &expected);
                None
            }
            (None, _) => Some(self.infer_expr(callee)),
        };
        // The quantified sets of the type of e are opened as at a call, and recorded so: the R of
        // the call is that of the type of e, and has the sets of the arguments.
        if let Some(ty) = callee_ty {
            let ty = self.open_callee(callee, ty);
            self.coerce_at(span, &expected, &ty);
        }
        for arg in args {
            self.infer_expr(arg.value);
        }
        let slots = args.iter().map(|arg| Some(arg.value)).collect();
        self.calls.insert(expr, slots);
        ret
    }

    /// Reports each `self` in e (`callee`) where it cannot be used (E2108): each use of `local`,
    /// and a parameter `self` of an anonymous function. Returns whether there was one.
    /// `args` have the names of the parameters of the trait function.
    fn report_delegated_self(&mut self, callee: ExprId, local: LocalId, args: &[Arg]) -> bool {
        let program = self.program;
        let params: Vec<SmolStr> = args
            .iter()
            .filter_map(|arg| match program.exprs[arg.value].kind {
                ExprKind::Path(Res::Local(l)) => Some(program.locals[l].name.clone()),
                _ => None,
            })
            .collect();
        let name = match self.current.map(|def| program.defs[def].name.clone()) {
            Some(name) => name,
            None => return false,
        };
        let mut spans = Vec::new();
        let mut stack = vec![callee];
        while let Some(e) = stack.pop() {
            match &program.exprs[e].kind {
                ExprKind::Path(Res::Local(l)) if *l == local => spans.push(program.exprs[e].span),
                ExprKind::Lambda { params, .. } => spans.extend(
                    params
                        .iter()
                        .map(|p| &program.locals[p.local])
                        .filter(|l| l.kind == LocalKind::SelfParam)
                        .map(|l| l.span),
                ),
                _ => {}
            }
            stack.extend(program.child_exprs(e).into_iter().rev());
        }
        let found = !spans.is_empty();
        self.diags.extend(spans.into_iter().map(|span| Diagnostic {
            span: Some(span),
            kind: DiagnosticKind::SelfInDelegation {
                name: name.clone(),
                params: params.clone(),
            },
        }));
        found
    }
}
