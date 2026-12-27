//! Calls of functions, constructors and capability operations.

use emela_resolve::hir::{Arg, ExprId, ExprKind, LocalKind, Res, Span};

use super::{BodyInfer, methods};
use crate::FnTy;
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::ty::{Row, Ty};

impl BodyInfer<'_> {
    /// Reorders the arguments by parameter position, then checks types (spec 6.2). `expr` is
    /// where the reordered arguments are recorded (the call or the pipe expression).
    pub(super) fn infer_call(
        &mut self,
        expr: ExprId,
        callee: ExprId,
        args: &[Arg],
        span: Span,
    ) -> Ty {
        let program = self.program;
        let sigs = self.sigs;

        // A local fn called by its name takes named arguments (`[fn.args]`). Its labels are
        // recorded at its declaration, which comes before every call to it.
        let local_labels = match &program.exprs[callee].kind {
            ExprKind::Path(Res::Local(local)) => self
                .local_fns
                .get(*local)
                .map(|info| (&program.locals[*local].name, info.labels.clone())),
            _ => None,
        };
        let (callee_name, labels) = match (&program.exprs[callee].kind, &local_labels) {
            (ExprKind::Path(Res::Def(def)), _) => (
                Some(&program.defs[*def].name),
                sigs.get(*def).map(|sig| sig.labels.as_slice()),
            ),
            (_, Some((name, labels))) => (Some(*name), Some(labels.as_slice())),
            _ => (None, None),
        };
        // A handler member is opened by calling it (`Files.Open(p)`, `fs.Open(p)`).
        self.member_callees.insert(callee);
        // `x.f(a)` may be a method call (`[type.rules]`).
        let callee_ty = match &program.exprs[callee].kind {
            ExprKind::Field { base, name } => {
                let base_ty = self.infer_expr(*base);
                match self.infer_dot(callee, *base, &base_ty, name, true) {
                    methods::Dot::Method(def) => {
                        return self.infer_method_call(
                            expr, callee, *base, &base_ty, def, name, args, span,
                        );
                    }
                    methods::Dot::Value(ty) => {
                        self.exprs.insert(callee, ty.clone());
                        ty
                    }
                }
            }
            _ => self.infer_expr(callee),
        };
        if self.is_not_for_source(&callee_ty, args) {
            self.report_for_source(callee, &callee_ty, args);
            return Ty::Error;
        }
        // Capability operations (`log.info(...)`) and handler members opened through a capability
        // (`fs.Open(...)`) use the parameter names of the declared operation or member as labels.
        let through_cap = self
            .ops
            .get(callee)
            .or_else(|| self.member_opens.get(callee))
            .copied();
        let (callee_name, labels) = match (callee_name, through_cap) {
            (None, Some(def)) => (
                Some(&program.defs[def].name),
                sigs.get(def).map(|sig| sig.labels.as_slice()),
            ),
            _ => (callee_name, labels),
        };

        let f: FnTy = match self.ctx.shallow_resolve(&callee_ty) {
            // A function of a quantified type takes the sets of its arguments, as a capability
            // parameter does (`[type.rules]`): each call puts a fresh set variable in their place.
            // The callee's type is recorded opened, so that its R names them.
            Ty::Fn(f) if f.quantifies() => {
                let mut vars: Vec<(u32, crate::ty::RowVar)> = Vec::new();
                let opened = Ty::Fn(f.clone()).open_quant(&mut |i, _| {
                    let v = self.ctx.new_row_var();
                    vars.push((i, v));
                    Row::var(v)
                });
                let opened = match opened {
                    Ty::Fn(mut f_open) => {
                        let mut quant_tags: rustc_hash::FxHashMap<u32, Vec<crate::ty::Tag>> =
                            rustc_hash::FxHashMap::default();
                        for p in &f.params {
                            self.collect_quant_tags(p, &mut quant_tags);
                        }
                        for (i, v) in vars {
                            if let Some(tags) = quant_tags.get(&i)
                                && !tags.is_empty()
                                && f_open.uses.contains(&crate::ty::RowElem::Var(v))
                            {
                                let mut next = Row::empty();
                                for e in f_open.uses.elems() {
                                    if *e == crate::ty::RowElem::Var(v) {
                                        for t in tags {
                                            next.extend(&self.retag_row(
                                                &Row::var(v),
                                                super::Retag::Effect(t.clone()),
                                            ));
                                        }
                                    } else {
                                        next.insert(e.clone());
                                    }
                                }
                                f_open.uses = next;
                            }
                        }
                        Ty::Fn(f_open)
                    }
                    other => other,
                };
                self.exprs.insert(callee, opened.clone());
                match opened {
                    Ty::Fn(f) => *f,
                    _ => unreachable!("a function type stays one"),
                }
            }
            Ty::Fn(f) => *f,
            Ty::Error => {
                for arg in args {
                    self.infer_expr(arg.value);
                }
                return Ty::Error;
            }
            _ => {
                let params: Vec<Ty> = (0..args.len()).map(|_| self.ctx.new_var()).collect();
                let ret = self.ctx.new_var();
                let fails = Row::var(self.ctx.new_row_var());
                let uses = Row::var(self.ctx.new_row_var());
                let expected =
                    Ty::func_sets(params.clone(), ret.clone(), fails.clone(), uses.clone());
                let callee_span = program.exprs[callee].span;
                self.coerce_at(callee_span, &expected, &callee_ty);
                FnTy {
                    params,
                    ret,
                    fails,
                    uses,
                }
            }
        };

        self.callee_uses = Some(f.uses.clone());
        let slots = self.check_args(callee_name, labels, &f.params, args, span);
        self.calls.insert(expr, slots);

        f.ret
    }

    /// Whether this is the call that a `for` makes of its right side, of type `ty`, and it is not
    /// known to be a function that takes a capability of `Yield` (`[fn.loop]`).
    fn is_not_for_source(&mut self, ty: &Ty, args: &[Arg]) -> bool {
        let program = self.program;
        let [arg] = args else { return false };
        let ExprKind::Path(Res::Local(local)) = program.exprs[arg.value].kind else {
            return false;
        };
        if program.locals[local].kind != LocalKind::ForSource {
            return false;
        }
        match self.ctx.shallow_resolve(ty) {
            Ty::Var(v) => self.ctx.is_int_var(v),
            Ty::Never => false,
            Ty::Fn(f) => match f.params.as_slice() {
                [param] => match self.ctx.shallow_resolve(param) {
                    Ty::Var(v) => self.ctx.is_int_var(v),
                    Ty::Error => false,
                    Ty::Cap(tags, _) => {
                        let yield_ = program.std_def("Generator", "Yield");
                        !tags.iter().any(|t| Some(t.def) == yield_)
                    }
                    _ => true,
                },
                _ => true,
            },
            _ => true,
        }
    }

    /// Reports the right side of a `for`. The body is checked with the elements of a List, and else
    /// with an unknown type, so that nothing more is reported for the same mistake. A right side with an error of its own is not reported.
    fn report_for_source(&mut self, source: ExprId, ty: &Ty, args: &[Arg]) {
        let found = self.ctx.resolve_for_report(ty);
        let value = match &found {
            Ty::List(a) => (**a).clone(),
            _ => Ty::Error,
        };
        for arg in args {
            let out = self.infer_expr(arg.value);
            if let Ty::Cap(tags, _) = self.ctx.shallow_resolve(&out) {
                for given in tags.iter().filter_map(|t| t.args.first()) {
                    let _ = self.ctx.unify(given, &value);
                }
            }
        }
        if !matches!(found, Ty::Error) {
            self.diags.push(Diagnostic {
                span: Some(self.program.exprs[source].span),
                kind: DiagnosticKind::ForSource { found },
            });
        }
    }
}
